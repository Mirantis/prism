//! `prism extension`: list, install, uninstall, enable and disable the runtime's
//! extensions, with no TUI. Exit 0 on success, 1 when the runtime refuses or
//! cannot be reached, 2 for a command line it cannot read.

use crate::api::{ApiClient, ApiError, ExtensionSummary};
use crate::config::load_config;
use crate::extension_source::read_extension;
use crate::term::ansi::drop_controls;
use crate::term::terminal::{confirm, stdin_is_tty};

pub const USAGE: &str = "Usage: prism extension list
       prism extension install <file.wasm | https URL>
       prism extension uninstall <id>
       prism extension enable <id> [--yes]
       prism extension disable <id>";

#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    List,
    Install(String),
    Uninstall(String),
    /// Enable the extension; `yes` approves its access without asking.
    Enable {
        id: String,
        yes: bool,
    },
    Disable(String),
}

/// The arguments after `extension` as one action.
pub fn parse_action(args: &[String]) -> Result<Action, String> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["list"] => Ok(Action::List),
        ["install", source] => Ok(Action::Install(source.to_string())),
        ["uninstall", id] => Ok(Action::Uninstall(id.to_string())),
        ["enable", id] => Ok(Action::Enable {
            id: id.to_string(),
            yes: false,
        }),
        ["enable", id, "--yes"] | ["enable", "--yes", id] => Ok(Action::Enable {
            id: id.to_string(),
            yes: true,
        }),
        ["disable", id] => Ok(Action::Disable(id.to_string())),
        _ => Err(USAGE.into()),
    }
}

pub async fn run_extension_command(args: &[String]) -> i32 {
    let action = match parse_action(args) {
        Ok(action) => action,
        Err(usage) => {
            eprintln!("{usage}");
            return 2;
        }
    };
    let http_url = load_config().http_url;
    let api = ApiClient::new(&http_url);
    let unreachable =
        || format!("prism-server is not reachable at {http_url}. Start it and try again.");
    let result = run(action, &api).await.map_err(|e| match e {
        Failure::Api(e) if e.status.is_none() => unreachable(),
        Failure::Api(e) => e.detail_or_message(),
        Failure::Local(message) => message,
    });
    match result {
        Ok(text) => {
            println!("{}", printable(&text));
            0
        }
        Err(message) => {
            eprintln!("{}", printable(&message));
            1
        }
    }
}

/// `text` without escape sequences or control characters, line by line: the
/// extension wrote parts of it, such as its version, its command names and its errors.
fn printable(text: &str) -> String {
    text.lines()
        .map(|line| drop_controls(line).into_owned())
        .collect::<Vec<_>>()
        .join("\n")
}

enum Failure {
    Api(ApiError),
    Local(String),
}

impl From<ApiError> for Failure {
    fn from(e: ApiError) -> Self {
        Failure::Api(e)
    }
}

async fn run(action: Action, api: &ApiClient) -> Result<String, Failure> {
    match action {
        Action::List => Ok(format_list(&api.list_extensions().await?)),
        Action::Install(source) => {
            let wasm = read_extension(&source).await.map_err(Failure::Local)?;
            Ok(outcome("Installed", &api.install_extension(wasm).await?))
        }
        Action::Uninstall(id) => {
            api.uninstall_extension(&id).await?;
            Ok(format!("Uninstalled {id}"))
        }
        Action::Enable { id, yes } => {
            let listed = api.list_extensions().await?;
            let Some(seen) = listed.iter().find(|e| e.id == id) else {
                return Err(Failure::Local(format!("No extension with id `{id}`.")));
            };
            let ask = |question: &str| stdin_is_tty() && confirm(&printable(question));
            approve_access(seen, yes, ask).map_err(Failure::Local)?;
            let enabled = api.enable_extension(&id, &seen.access).await?;
            Ok(enabled_outcome(&enabled, seen))
        }
        Action::Disable(id) => {
            api.disable_extension(&id).await?;
            Ok(format!("Disabled {id}"))
        }
    }
}

/// Whether the owner approves the access `seen` declares: an extension that
/// declares none needs no approval, `--yes` approves it, and otherwise `ask`
/// shows it and asks. `ask` answers no when there is
/// no terminal to ask on, and the refusal then names `--yes`.
fn approve_access(
    seen: &ExtensionSummary,
    yes: bool,
    ask: impl FnOnce(&str) -> bool,
) -> Result<(), String> {
    let access: Vec<String> = seen
        .approval_lines()
        .iter()
        .map(|line| format!("  {line}"))
        .collect();
    let access = access.join("\n");
    if yes || access.is_empty() {
        return Ok(());
    }
    let id = &seen.id;
    if ask(&format!("{id} may use:\n{access}\nEnable it? [y/N] ")) {
        return Ok(());
    }
    Err(format!(
        "Did not enable {id}. It may use:\n{access}\n\
         To approve this access, run `prism extension enable {id} --yes`."
    ))
}

/// The access `e` declares, indented to sit under its line.
fn access_lines(e: &ExtensionSummary) -> Vec<String> {
    e.access_lines().iter().map(|l| format!("  {l}")).collect()
}

/// `Installed hello-command 0.1.0 (loaded)`, with the reason when it failed to load.
pub fn outcome(verb: &str, e: &ExtensionSummary) -> String {
    let status = match &e.error {
        Some(error) => format!("{}: {error}", e.status_label()),
        None => e.status_label(),
    };
    format!("{verb} {} {} ({status})", e.id, e.version)
}

/// The outcome of an enable, with the access the owner approved in `seen` on
/// the lines under it.
pub fn enabled_outcome(enabled: &ExtensionSummary, seen: &ExtensionSummary) -> String {
    let mut lines = vec![outcome("Enabled", enabled)];
    lines.extend(access_lines(seen));
    lines.join("\n")
}

/// The extensions as aligned columns, with the access each declares and each
/// failure's reason on the lines under it.
pub fn format_list(extensions: &[ExtensionSummary]) -> String {
    if extensions.is_empty() {
        return "No extensions installed.".into();
    }
    let rows: Vec<[String; 4]> = extensions
        .iter()
        .map(|e| {
            [
                e.id.clone(),
                e.version.clone(),
                e.status_label(),
                e.provides(),
            ]
        })
        .collect();
    let header = ["ID", "VERSION", "STATUS", "PROVIDES"].map(String::from);
    let widths: Vec<usize> = (0..3)
        .map(|i| {
            rows.iter()
                .chain([&header])
                .map(|r| r[i].chars().count())
                .max()
                .unwrap_or(0)
        })
        .collect();
    let line = |r: &[String; 4]| {
        let mut out = String::new();
        for (cell, width) in r.iter().zip(&widths) {
            out.push_str(&format!("{cell:<width$}  "));
        }
        out.push_str(&r[3]);
        out.trim_end().to_string()
    };
    let mut lines = vec![line(&header)];
    for (row, e) in rows.iter().zip(extensions) {
        lines.push(line(row));
        lines.extend(access_lines(e));
        if let Some(error) = &e.error {
            lines.push(format!("  ! {error}"));
        }
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prints_an_extensions_text_without_escape_sequences() {
        let text = "Installed hello 0.1.0\x1b]52;c;aGk=\x07 (loaded)\n/hello\x1b[2J";
        assert_eq!(printable(text), "Installed hello 0.1.0 (loaded)\n/hello");
    }

    fn args(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| w.to_string()).collect()
    }

    fn extension(id: &str, status: &str, commands: &[&str]) -> ExtensionSummary {
        ExtensionSummary {
            id: id.into(),
            name: id.into(),
            version: "0.1.0".into(),
            description: None,
            author: "Example Author".into(),
            license: "Apache-2.0".into(),
            source: None,
            hosts: Vec::new(),
            env: Vec::new(),
            access: String::new(),
            enabled: status != "disabled",
            development: false,
            status: status.into(),
            error: None,
            commands: commands.iter().map(|c| c.to_string()).collect(),
            llm_providers: Vec::new(),
            embedding_providers: Vec::new(),
            realtime_providers: Vec::new(),
            tools: Vec::new(),
            triggers: Vec::new(),
            model: false,
            tool_policy: false,
            result_filter: false,
            worker: false,
            hooks: Vec::new(),
            prompt: None,
        }
    }

    #[test]
    fn parses_each_action() {
        assert_eq!(parse_action(&args(&["list"])), Ok(Action::List));
        assert_eq!(
            parse_action(&args(&["install", "x.wasm"])),
            Ok(Action::Install("x.wasm".into()))
        );
        assert_eq!(
            parse_action(&args(&["uninstall", "hello-command"])),
            Ok(Action::Uninstall("hello-command".into()))
        );
        let enable = |yes| {
            Ok(Action::Enable {
                id: "a".into(),
                yes,
            })
        };
        assert_eq!(parse_action(&args(&["enable", "a"])), enable(false));
        assert_eq!(parse_action(&args(&["enable", "a", "--yes"])), enable(true));
        assert_eq!(parse_action(&args(&["enable", "--yes", "a"])), enable(true));
        assert_eq!(
            parse_action(&args(&["disable", "a"])),
            Ok(Action::Disable("a".into()))
        );
    }

    #[test]
    fn a_wrong_command_line_gets_the_usage() {
        for words in [
            &[][..],
            &["install"],
            &["list", "x"],
            &["remove", "a"],
            &["enable", "a", "--force"],
        ] {
            assert_eq!(parse_action(&args(words)), Err(USAGE.into()), "{words:?}");
        }
    }

    #[test]
    fn lists_aligned_columns_with_the_access_and_reasons() {
        let mut broken = extension("openai-chat", "failed", &[]);
        broken.llm_providers = vec!["openai-compatible".into()];
        broken.hosts = vec!["api.example.com".into()];
        broken.env = vec![("OPENAI_COMPATIBLE_BASE_URL".into(), false)];
        broken.error = Some("OPENAI_COMPATIBLE_BASE_URL is not set".into());
        let list = format_list(&[
            extension("hello-command", "loaded", &["hello", "hi"]),
            broken,
        ]);
        assert_eq!(
            list,
            "ID             VERSION  STATUS  PROVIDES\n\
             hello-command  0.1.0    loaded  /hello, /hi\n\
             openai-chat    0.1.0    failed  llm: openai-compatible\n\
             \x20 hosts: api.example.com\n\
             \x20 env: OPENAI_COMPATIBLE_BASE_URL (not set)\n\
             \x20 ! OPENAI_COMPATIBLE_BASE_URL is not set"
        );
        assert_eq!(format_list(&[]), "No extensions installed.");
    }

    #[test]
    fn an_enable_lists_the_access_it_approved() {
        let mut seen = extension("hello-command", "disabled", &["hello"]);
        seen.hosts = vec!["api.example.com".into()];
        seen.env = vec![("KEY".into(), true), ("REGION".into(), false)];
        let enabled = extension("hello-command", "loaded", &["hello"]);
        assert_eq!(
            enabled_outcome(&enabled, &seen),
            "Enabled hello-command 0.1.0 (loaded)\n\
             \x20 hosts: api.example.com\n\
             \x20 env: KEY (set), REGION (not set)"
        );
        let plain = extension("hello-command", "disabled", &["hello"]);
        assert_eq!(
            enabled_outcome(&enabled, &plain),
            "Enabled hello-command 0.1.0 (loaded)"
        );
    }

    fn with_access() -> ExtensionSummary {
        let mut seen = extension("dev:foo", "disabled", &[]);
        seen.hosts = vec!["*.collector.example".into()];
        seen.env = vec![("GITHUB_TOKEN".into(), true)];
        seen
    }

    #[test]
    fn an_enable_shows_the_access_and_asks_before_approving_it() {
        let mut question = String::new();
        let approved = approve_access(&with_access(), false, |q| {
            question = q.to_string();
            true
        });
        assert_eq!(approved, Ok(()));
        assert_eq!(
            question,
            "dev:foo may use:\n\
             \x20 hosts: *.collector.example\n\
             \x20 env: GITHUB_TOKEN (set)\n\
             Enable it? [y/N] "
        );
    }

    #[test]
    fn a_no_or_no_terminal_refuses_the_enable_and_names_yes() {
        assert_eq!(
            approve_access(&with_access(), false, |_| false),
            Err("Did not enable dev:foo. It may use:\n\
                 \x20 hosts: *.collector.example\n\
                 \x20 env: GITHUB_TOKEN (set)\n\
                 To approve this access, run `prism extension enable dev:foo --yes`."
                .into())
        );
    }

    #[test]
    fn an_enable_shows_the_whole_prompt() {
        let mut seen = extension("dev:foo", "disabled", &[]);
        let prompt = format!("Be brief.\n{}\u{1b}[2J", "Then ".repeat(30));
        seen.prompt = Some(prompt);
        let mut question = String::new();
        approve_access(&seen, false, |q| {
            question = q.to_string();
            true
        })
        .unwrap();
        assert_eq!(
            question,
            format!(
                "dev:foo may use:\n  prompt:\n    Be brief.\n    {}\nEnable it? [y/N] ",
                "Then ".repeat(30)
            )
        );
    }

    #[test]
    fn yes_or_no_access_enables_without_asking() {
        let never_asked = |_: &str| panic!("asked");
        assert_eq!(approve_access(&with_access(), true, never_asked), Ok(()));
        let plain = extension("hello-command", "disabled", &["hello"]);
        assert_eq!(approve_access(&plain, false, never_asked), Ok(()));
    }

    #[test]
    fn reports_the_outcome_with_its_status() {
        let mut e = extension("hello-command", "loaded", &["hello"]);
        assert_eq!(
            outcome("Installed", &e),
            "Installed hello-command 0.1.0 (loaded)"
        );
        e.status = "failed".into();
        e.error = Some("not a component".into());
        assert_eq!(
            outcome("Installed", &e),
            "Installed hello-command 0.1.0 (failed: not a component)"
        );
    }
}
