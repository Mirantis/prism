//! `prism --worktree [name]`: the session runs in a git worktree of the launch
//! directory's repository, which the runtime opens. A user exit removes a worktree
//! this session created when it has no changes, and asks first when it has some.

use std::io::Write;

use crate::api::{ApiClient, OpenedWorktree};
use crate::launch::{once, until_answered};
use crate::protocol::ThreadMode;

/// Open the worktree and make it this process's working directory, so the session's
/// conversation is rooted in it. The error is the message to exit with.
pub async fn enter(
    name: Option<&str>,
    api: &ApiClient,
    on_wait: impl FnMut(),
) -> Result<OpenedWorktree, String> {
    let mut wait = once(on_wait);
    // The one conversation keeps the directory it started in.
    if until_answered(|| api.thread_mode(), &mut wait).await == ThreadMode::Single {
        return Err("An agent with one conversation cannot use --worktree.".to_string());
    }
    let cwd = std::env::current_dir()
        .map_err(|err| format!("Cannot read the working directory: {err}"))?
        .display()
        .to_string();
    // Named once, so a request asked again opens the same worktree.
    let name = name.map_or_else(generated_name, str::to_string);
    // A request that got no answer is asked again; any answer ends the wait.
    let opened = until_answered(
        || async {
            match api.open_worktree(&cwd, &name).await {
                Err(err) if err.status.is_none() => None,
                answer => Some(answer),
            }
        },
        &mut wait,
    )
    .await
    .map_err(|err| err.detail_or_message())?;
    std::env::set_current_dir(&opened.path)
        .map_err(|err| format!("Cannot enter {}: {err}", opened.path))?;
    Ok(opened)
}

fn generated_name() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..8].to_string()
}

/// Remove the worktree after a user exit. A worktree this session did not create,
/// or one the agent may still be working in, is kept. One with changes is removed
/// only when the user says so, and kept when nobody can answer.
pub async fn leave(worktree: &OpenedWorktree, api: &ApiClient, interactive: bool) {
    let OpenedWorktree { path, branch, .. } = worktree;
    if !worktree.created {
        return println!("Kept worktree {path} on branch {branch}, which this session reused.");
    }
    if api.agent_is_working().await == Some(true) {
        return println!("Kept worktree {path} on branch {branch}: the agent is still working.");
    }
    let mut removed = api.remove_worktree(path, false).await;
    if let Err(err) = &removed
        && err.status == Some(409)
    {
        println!("{}", err.detail_or_message());
        if !interactive
            || !confirm(&format!(
                "Remove worktree {path} and branch {branch}? [y/N] "
            ))
        {
            return println!("Kept worktree {path} on branch {branch}.");
        }
        removed = api.remove_worktree(path, true).await;
    }
    match removed {
        Ok(()) => println!("Removed worktree {path} and branch {branch}."),
        Err(err) => eprintln!(
            "Could not remove worktree {path}: {}",
            err.detail_or_message()
        ),
    }
}

/// Ask a yes/no question on the terminal. Only a "y" or "yes" is a yes.
fn confirm(question: &str) -> bool {
    print!("{question}");
    let _ = std::io::stdout().flush();
    let mut answer = String::new();
    if std::io::stdin().read_line(&mut answer).is_err() {
        return false;
    }
    matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes")
}
