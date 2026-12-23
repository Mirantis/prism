//! `prism`, the Prism Agent terminal UI.
//!
//! The CLI does not know, and is not told, the user id or the agent id: the
//! runtime owns both. Display preferences come from `~/.prism/settings.json`.

mod acp;
mod api;
mod app;
mod attachments;
mod clipboard;
mod commands;
mod config;
mod editor;
mod event;
mod extension_cli;
mod extension_source;
mod images;
mod launch;
mod markdown;
mod panels;
mod program_resume;
mod protocol;
#[cfg(test)]
mod protocol_contract;
mod relative_time;
mod replace_file;
mod runtime_host;
mod shell_command;
mod status_report;
mod term;
mod theming;
mod tls;
mod transcript;
mod ui;
mod update_cli;
mod util;
mod worktree;
mod ws_client;

use std::future::Future;
use std::time::Duration;

use tokio::sync::mpsc;
use tokio::time::{Instant, sleep_until};

use crate::api::ApiClient;
use crate::images::graphics::{
    PROBE, TerminalGraphics, graphics_from, parse_probe_replies, typed_during_probe,
};
use crate::launch::{
    Launch, LaunchArgs, parse_launch_args, parse_worktree_arg, resolve_continue_launch,
    resolve_thread_launch,
};
use crate::program_resume::{ResumeRecord, ResumeReporting};
use crate::protocol::ThreadMode;
use crate::term::terminal::{self, Reader, TermInput};

/// The version this binary reports: the release tag it was built as, else a dev version.
fn version() -> String {
    option_env!("PRISM_VERSION")
        .map(str::to_string)
        .or_else(|| std::env::var("PRISM_VERSION").ok())
        .unwrap_or_else(|| "0.0.0-dev".into())
}

const HELP: &str = "prism — Prism Agent terminal UI (connects to prism-server at $PRISM_HTTP_URL, default http://127.0.0.1:3003).
  update         Check for a newer Prism release and install it.
  acp            Serve the Agent Client Protocol on stdio, for an editor to start.
  extension list List the installed extensions.
  extension install <file.wasm | https URL>
                 Install an extension, or update the installed one with the same id. An https
                 URL is downloaded on this machine first.
  extension uninstall|enable|disable <id>
                 Remove, turn on or turn off an installed extension.
  --resume       Pick a previous conversation to resume instead of starting fresh.
                 An agent in single-thread mode always opens its one conversation.
  --resume <id>  Open the conversation with this id.
  --continue     Open the most recently active conversation started in this directory.
  -w, --worktree [name]
                 Work in the git worktree .prism/worktrees/<name> of this repository, on branch
                 worktree-<name>, created when it does not exist. On exit, a worktree this
                 session created is removed when it has no changes, and only if you confirm
                 when it has some. One another open prism session uses is kept. Not with an
                 agent that keeps one conversation.
A terminal with program resume (OSC 7577) reopens the conversation after it restarts.";

/// Long enough for a terminal across an SSH connection; a local one answers within milliseconds.
const PROBE_TIMEOUT: Duration = Duration::from_millis(1500);
/// How much longer to wait for the rest of the answers once some have arrived by the deadline.
const LATE_REPLY: Duration = Duration::from_millis(3000);

fn main() {
    // Taken before any thread or command starts, so that no process the CLI starts inherits it.
    let resume_token = program_resume::take_resume_token();
    let args: Vec<String> = std::env::args().skip(1).collect();
    // `--version` and `--help` answer before anything else, so the binary can be smoke-tested without a TTY.
    if args.iter().any(|a| a == "--version" || a == "-v") {
        println!("{}", version());
        return;
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{HELP}");
        return;
    }
    tls::install_provider();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let code = match args.first().map(String::as_str) {
        Some("update") => runtime.block_on(update_cli::run_update_command()),
        Some("acp") => runtime.block_on(acp::run_acp_command(&version())),
        Some("extension") => runtime.block_on(extension_cli::run_extension_command(&args[1..])),
        _ => runtime.block_on(chat(
            parse_launch_args(&args),
            parse_worktree_arg(&args),
            resume_token,
        )),
    };
    std::process::exit(code);
}

/// Remove this pane's resume record, for a launch that ends before the app runs.
fn clear_resume_record(token: Option<&str>) {
    if let Some(token) = token {
        program_resume::report(&ResumeRecord::Clear, token);
    }
}

/// Print why the launch cannot open a conversation, and exit with an error. A
/// terminal that resumed this command would run it again, so the record is cleared.
fn fail(message: &str, token: Option<&str>) -> i32 {
    restore_terminal();
    clear_resume_record(token);
    eprintln!("{message}");
    1
}

fn current_dir() -> String {
    std::env::current_dir()
        .map(|p| p.display().to_string())
        .unwrap_or_default()
}

/// Put the terminal back the way the shell had it.
fn restore_terminal() {
    terminal::disable_raw();
    terminal::write(terminal::SHOW_CURSOR);
    terminal::write(&theming::terminal_colors::restore());
}

/// Run a launch step that can wait for the runtime. It runs in cooked mode, where
/// Ctrl+C stops it, and a Ctrl+C in the wait is a user exit, so it clears the record.
async fn in_cooked_mode<T>(
    interactive: bool,
    resume_token: &Option<String>,
    step: impl Future<Output = T>,
) -> T {
    if interactive {
        terminal::disable_raw();
    }
    program_resume::clear_on_interrupt(resume_token.clone());
    let result = step.await;
    program_resume::clear_on_interrupt(None);
    if interactive {
        terminal::enable_raw();
    }
    result
}

async fn chat(
    launch: LaunchArgs,
    worktree: Option<Option<String>>,
    resume_token: Option<String>,
) -> i32 {
    let cfg = config::load_config();
    if let LaunchArgs::Invalid(message) = launch {
        return fail(message, resume_token.as_deref());
    }
    let interactive = terminal::stdin_is_tty();
    // Raw mode from the start keeps a Ctrl+C typed during boot a key press rather than a SIGINT.
    if interactive {
        terminal::enable_raw();
        let default_hook = std::panic::take_hook();
        // A panic in a spawned task would leave the TUI drawing with raw mode off, so any panic ends it.
        std::panic::set_hook(Box::new(move |info| {
            restore_terminal();
            default_hook(info);
            std::process::exit(101);
        }));
    }
    #[cfg(unix)]
    for kind in [
        tokio::signal::unix::SignalKind::terminate(),
        tokio::signal::unix::SignalKind::hangup(),
        tokio::signal::unix::SignalKind::interrupt(),
    ] {
        if let Ok(mut signal) = tokio::signal::unix::signal(kind) {
            tokio::spawn(async move {
                signal.recv().await;
                if kind == tokio::signal::unix::SignalKind::interrupt() {
                    program_resume::on_interrupt();
                }
                restore_terminal();
                std::process::exit(128 + kind.as_raw_value());
            });
        }
    }

    let (term_tx, mut term_rx) = mpsc::unbounded_channel::<TermInput>();
    let reader = interactive.then(|| Reader::start(term_tx));
    // The terminal answers the graphics probe as input, so it runs before the chat reads stdin.
    let (graphics, typed_early) = if interactive && terminal::stdout_is_tty() {
        detect_terminal_graphics(&mut term_rx).await
    } else {
        (TerminalGraphics::TEXT, String::new())
    };

    let api = ApiClient::new(&cfg.http_url);
    let on_wait = || eprintln!("Waiting for the Prism runtime at {}…", cfg.http_url);
    // Entered first, so the conversation, `--continue` and the resume record all
    // take the worktree as this session's directory.
    let worktree = match worktree {
        Some(name) => {
            let entered = worktree::enter(name.as_deref(), &api, on_wait);
            match in_cooked_mode(interactive, &resume_token, entered).await {
                Ok(worktree) => Some(worktree),
                Err(message) => return fail(&message, resume_token.as_deref()),
            }
        }
        None => None,
    };

    // The resume command carries no environment, so the CLI reports one only when
    // PRISM_HTTP_URL is unset or names the address of the settings file.
    let resume_reporting = resume_token
        .clone()
        .filter(|_| !cfg.http_url_from_env)
        .map(|token| ResumeReporting {
            token,
            command: program_resume::own_command(),
            cwd: current_dir(),
        });

    let mut sessions = None;
    let mut thread = None;
    let mut runtime = None;
    match launch {
        LaunchArgs::Pick => {
            // Fetched before the first frame, so a CLI with nothing to resume exits cleanly. An agent
            // in single-thread mode has nothing to pick: the CLI opens its one conversation.
            runtime = api.runtime_info().await;
            if runtime.is_none_or(|r| r.thread_mode != ThreadMode::Single) {
                // A runtime that does not answer has nothing to resume either.
                let list = match runtime {
                    Some(_) => api.list_threads(None).await.unwrap_or_default(),
                    None => Vec::new(),
                };
                if list.is_empty() {
                    restore_terminal();
                    println!("No sessions to resume.");
                    return 0;
                }
                sessions = Some((list, current_dir()));
            }
        }
        LaunchArgs::Thread(_) | LaunchArgs::Continue => {
            let cwd = current_dir();
            let (opened, info) = in_cooked_mode(interactive, &resume_token, async {
                match &launch {
                    LaunchArgs::Thread(id) => resolve_thread_launch(id, &api, on_wait).await,
                    _ => resolve_continue_launch(&cwd, &api, on_wait).await,
                }
            })
            .await;
            runtime = Some(info);
            match opened {
                Launch::Exit(message) => {
                    let code = fail(&message, resume_token.as_deref());
                    // The session never started, so a worktree it created goes with it.
                    if let Some(worktree) = worktree {
                        worktree::leave(worktree, &api, false).await;
                    }
                    return code;
                }
                Launch::Thread(opened) => thread = Some(opened),
                Launch::Session => {}
            }
        }
        LaunchArgs::New | LaunchArgs::Invalid(_) => {}
    }

    let opts = app::Options {
        cfg,
        version: version(),
        graphics,
        resume: sessions,
        thread,
        runtime,
        resume_reporting,
        typed_early,
        interactive,
    };
    let code = app::run(opts, reader, term_rx).await;
    terminal::disable_raw();
    // The app returns only after a user exit; a signal ends the process and keeps the worktree.
    if let Some(worktree) = worktree {
        worktree::leave(worktree, &api, interactive).await;
    }
    code
}

/// Ask the terminal what it can draw. A terminal that has begun to answer by the
/// deadline gets a little longer to finish, so its answers are not typed.
async fn detect_terminal_graphics(
    input: &mut mpsc::UnboundedReceiver<TermInput>,
) -> (TerminalGraphics, String) {
    terminal::write(PROBE);
    let mut received = String::new();
    let mut deadline = Instant::now() + PROBE_TIMEOUT;
    let mut extended = false;
    loop {
        tokio::select! {
            got = input.recv() => match got {
                Some(TermInput::Text(text)) => {
                    received.push_str(&text);
                    if parse_probe_replies(&received).complete {
                        break;
                    }
                }
                Some(TermInput::Resize) => {}
                None => break,
            },
            _ = sleep_until(deadline) => {
                if !extended && received.contains('\x1b') {
                    extended = true;
                    deadline = Instant::now() + LATE_REPLY;
                    continue;
                }
                break;
            }
        }
    }
    let replies = parse_probe_replies(&received);
    (graphics_from(&replies), typed_during_probe(&replies))
}
