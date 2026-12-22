//! How `prism` starts: the conversation the launch flags name, resolved against
//! the runtime before the first frame, so an error prints and exits like any
//! command-line error.

use std::future::Future;
use std::time::Duration;

use chrono::DateTime;

use crate::api::{ApiClient, RuntimeInfo};
use crate::event::Opened;
use crate::protocol::{ThreadMode, ThreadSummary};

/// What the command line asks for. Arguments it does not know are left alone.
#[derive(Debug, PartialEq, Eq)]
pub enum LaunchArgs {
    New,
    Pick,
    Thread(String),
    Continue,
    Invalid(&'static str),
}

pub fn parse_launch_args(args: &[String]) -> LaunchArgs {
    let resume_at = args.iter().position(|a| a == "--resume");
    let continues = args.iter().any(|a| a == "--continue");
    if resume_at.is_some() && continues {
        return LaunchArgs::Invalid("Use --resume or --continue, not both.");
    }
    // A resumed conversation runs in the directory it started in, not in a worktree.
    if resume_at.is_some() && parse_worktree_arg(args).is_some() {
        return LaunchArgs::Invalid("Use --resume or --worktree, not both.");
    }
    if continues {
        return LaunchArgs::Continue;
    }
    let Some(at) = resume_at else {
        return LaunchArgs::New;
    };
    match args.get(at + 1) {
        Some(id) if !id.starts_with('-') => LaunchArgs::Thread(id.clone()),
        _ => LaunchArgs::Pick,
    }
}

/// `-w`/`--worktree [name]`: `Some(None)` for the flag without a name.
pub fn parse_worktree_arg(args: &[String]) -> Option<Option<String>> {
    let at = args.iter().position(|a| a == "--worktree" || a == "-w")?;
    Some(
        args.get(at + 1)
            .filter(|name| !name.starts_with('-'))
            .cloned(),
    )
}

/// What to open at start: a named thread; the session's own conversation, which is
/// the agent's one conversation in single-thread mode; or an error to exit with.
pub enum Launch {
    Thread(Opened),
    Session,
    Exit(String),
}

/// How long to wait before asking a runtime that did not answer again.
const RUNTIME_RETRY: Duration = Duration::from_secs(2);

/// Ask until the runtime answers. A terminal that restores its tabs can start
/// `prism` before the runtime it connects to, so a missing answer is not an error.
/// `on_wait` runs once, before the first wait of the launch.
pub async fn until_answered<T, F: Future<Output = Option<T>>>(
    mut ask: impl FnMut() -> F,
    on_wait: &mut impl FnMut(),
) -> T {
    loop {
        if let Some(answer) = ask().await {
            return answer;
        }
        on_wait();
        tokio::time::sleep(RUNTIME_RETRY).await;
    }
}

/// `f`, run on its first call only: one wait notice for a launch that asks several questions.
pub fn once(mut f: impl FnMut()) -> impl FnMut() {
    let mut called = false;
    move || {
        if !called {
            called = true;
            f();
        }
    }
}

/// The conversation `--resume <id>` names, or the error when the runtime has none
/// with that id, and what the runtime said about itself. An agent in single-thread
/// mode opens its one conversation, as a bare `--resume` does.
pub async fn resolve_thread_launch(
    id: &str,
    api: &ApiClient,
    on_wait: impl FnMut(),
) -> (Launch, RuntimeInfo) {
    let mut wait = once(on_wait);
    let runtime = until_answered(|| api.runtime_info(), &mut wait).await;
    let launch = if runtime.thread_mode == ThreadMode::Single {
        Launch::Session
    } else if until_answered(|| api.thread_exists(id), &mut wait).await {
        Launch::Thread(Opened {
            thread_id: id.to_string(),
            existing: true,
            context_usage: None,
        })
    } else {
        Launch::Exit(format!("No conversation with id {id}."))
    };
    (launch, runtime)
}

/// The conversation `--continue` opens: the most recently updated one started in
/// `cwd`, or the error when there is none, and what the runtime said about itself. An
/// agent in single-thread mode opens its one conversation, and an agent on another
/// machine its most recently updated one, since its conversations have no folder on
/// this machine.
///
/// The runtime lists the 50 newest conversations by creation time, so a list with
/// more than 50 can miss an older one updated since. That is the trade for a lookup
/// that needs no other runtime route.
pub async fn resolve_continue_launch(
    cwd: &str,
    api: &ApiClient,
    on_wait: impl FnMut(),
) -> (Launch, RuntimeInfo) {
    let mut wait = once(on_wait);
    let runtime = until_answered(|| api.runtime_info(), &mut wait).await;
    (latest_launch(cwd, runtime, api, &mut wait).await, runtime)
}

async fn latest_launch(
    cwd: &str,
    runtime: RuntimeInfo,
    api: &ApiClient,
    wait: &mut impl FnMut(),
) -> Launch {
    if runtime.thread_mode == ThreadMode::Single {
        return Launch::Session;
    }
    if !runtime.on_this_machine {
        let sessions = until_answered(|| api.list_threads(None), wait).await;
        let Some(latest) = latest_updated(sessions) else {
            return Launch::Exit("No conversation to continue.".to_string());
        };
        return continue_in(latest);
    }
    let sessions = until_answered(|| api.list_threads(Some(cwd)), wait).await;
    // A runtime older than the `workspaceRoot` query lists every directory's threads.
    let here: Vec<ThreadSummary> = sessions
        .into_iter()
        .filter(|s| s.workspace_root.as_deref() == Some(cwd))
        .collect();
    let Some(latest) = latest_updated(here) else {
        return Launch::Exit(format!("No conversation to continue in {cwd}."));
    };
    continue_in(latest)
}

fn continue_in(latest: ThreadSummary) -> Launch {
    Launch::Thread(Opened {
        thread_id: latest.id,
        existing: true,
        context_usage: latest.context_usage,
    })
}

/// The most recently updated conversation, the first listed on a tie. A time that
/// does not parse is never later than another, as `Date.parse` gives NaN.
pub fn latest_updated(sessions: Vec<ThreadSummary>) -> Option<ThreadSummary> {
    let time = |s: &ThreadSummary| DateTime::parse_from_rfc3339(&s.updated_at).ok();
    let mut latest: Option<ThreadSummary> = None;
    for session in sessions {
        let later = match &latest {
            None => true,
            Some(l) => matches!((time(&session), time(l)), (Some(s), Some(l)) if s > l),
        };
        if later {
            latest = Some(session);
        }
    }
    latest
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    fn summary(id: &str, updated_at: &str) -> ThreadSummary {
        ThreadSummary {
            id: id.into(),
            title: None,
            updated_at: updated_at.into(),
            workspace_root: Some("/work".into()),
            branch: None,
            context_usage: None,
        }
    }

    #[test]
    fn reads_the_launch_flags() {
        assert_eq!(parse_launch_args(&args(&[])), LaunchArgs::New);
        assert_eq!(parse_launch_args(&args(&["--resume"])), LaunchArgs::Pick);
        assert_eq!(
            parse_launch_args(&args(&["--resume", "--x"])),
            LaunchArgs::Pick
        );
        assert_eq!(
            parse_launch_args(&args(&["--resume", "t1"])),
            LaunchArgs::Thread("t1".into())
        );
        assert_eq!(
            parse_launch_args(&args(&["--continue"])),
            LaunchArgs::Continue
        );
        assert!(matches!(
            parse_launch_args(&args(&["--resume", "t1", "--continue"])),
            LaunchArgs::Invalid(_)
        ));
        assert!(matches!(
            parse_launch_args(&args(&["--resume", "-w", "x"])),
            LaunchArgs::Invalid(_)
        ));
        assert_eq!(
            parse_launch_args(&args(&["--continue", "--worktree", "x"])),
            LaunchArgs::Continue
        );
    }

    #[test]
    fn reads_the_worktree_flag() {
        assert_eq!(parse_worktree_arg(&args(&[])), None);
        assert_eq!(parse_worktree_arg(&args(&["-w"])), Some(None));
        assert_eq!(
            parse_worktree_arg(&args(&["--worktree", "--continue"])),
            Some(None)
        );
        assert_eq!(
            parse_worktree_arg(&args(&["-w", "feature"])),
            Some(Some("feature".into()))
        );
    }

    #[test]
    fn picks_the_most_recently_updated_conversation() {
        let latest = latest_updated(vec![
            summary("a", "2026-11-01T10:00:00.000Z"),
            summary("b", "2026-11-02T10:00:00.000Z"),
            summary("c", "2026-11-02T10:00:00.000Z"),
            summary("d", "not a time"),
        ]);
        assert_eq!(latest.unwrap().id, "b");
        assert!(latest_updated(Vec::new()).is_none());
    }
}
