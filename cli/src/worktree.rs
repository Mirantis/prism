//! `prism --worktree [name]`: the session runs in a git worktree of the launch
//! directory's repository, which the runtime opens. A user exit removes a worktree
//! this session created when it has no changes, and asks first when it has some.
//! Each session holds a lease on the worktree, so an exit keeps one that another
//! open session is still using.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::api::{ApiClient, OpenedWorktree};
use crate::launch::{once, until_answered};
use crate::protocol::ThreadMode;

/// The worktree this session works in, the session's lease on it, and the directory
/// the session started in.
pub struct Worktree {
    opened: OpenedWorktree,
    lease: Option<Lease>,
    launch_dir: PathBuf,
}

/// Open the worktree and make it this process's working directory, so the session's
/// conversation is rooted in it. The error is the message to exit with.
pub async fn enter(
    name: Option<&str>,
    api: &ApiClient,
    on_wait: impl FnMut(),
) -> Result<Worktree, String> {
    let mut wait = once(on_wait);
    // The one conversation keeps the directory it started in.
    if until_answered(|| api.thread_mode(), &mut wait).await == ThreadMode::Single {
        return Err("An agent with one conversation cannot use --worktree.".to_string());
    }
    let launch_dir = std::env::current_dir()
        .map_err(|err| format!("Cannot read the working directory: {err}"))?;
    let cwd = launch_dir.display().to_string();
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
    // Without a lease the session still runs; another session's exit just cannot see it.
    let lease = leases_dir(Path::new(&opened.path)).and_then(|dir| Lease::take(&dir).ok());
    Ok(Worktree {
        opened,
        lease,
        launch_dir,
    })
}

fn generated_name() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..8].to_string()
}

/// Remove the worktree after a user exit. A worktree this session did not create,
/// one another open session uses, or one the agent may still be working in, is kept.
/// One with changes is removed only when the user says so, and kept when nobody can
/// answer.
pub async fn leave(worktree: Worktree, api: &ApiClient, interactive: bool) {
    let Worktree {
        opened,
        lease,
        launch_dir,
    } = worktree;
    // Released first: a lock left open would stop the removal on Windows.
    let own = lease.map(Lease::release);
    let OpenedWorktree {
        path,
        branch,
        created,
    } = &opened;
    if !created {
        return println!("Kept worktree {path} on branch {branch}, which this session reused.");
    }
    // Its changes may be the other session's, so this session neither asks nor removes.
    let in_use =
        || leases_dir(Path::new(path)).is_some_and(|dir| held_by_another(&dir, own.as_deref()));
    let kept_in_use =
        || println!("Kept worktree {path} on branch {branch}: another prism session is using it.");
    if in_use() {
        return kept_in_use();
    }
    if api.agent_is_working().await == Some(true) {
        return println!("Kept worktree {path} on branch {branch}: the agent is still working.");
    }
    // Windows does not delete a directory that is a process's working directory.
    let _ = std::env::set_current_dir(&launch_dir);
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
        // A session may have started in the worktree while the question was open.
        if in_use() {
            return kept_in_use();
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

/// Where the sessions' leases live: a directory in the worktree's own git directory,
/// so it never shows as a change and goes when the worktree is removed.
fn leases_dir(worktree: &Path) -> Option<PathBuf> {
    let dot_git = worktree.join(".git");
    let git_dir = if dot_git.is_dir() {
        dot_git
    } else {
        let pointer = fs::read_to_string(&dot_git).ok()?;
        let target = pointer.trim().strip_prefix("gitdir:")?.trim();
        worktree.join(target)
    };
    Some(git_dir.join("prism-sessions"))
}

/// A session's hold on the worktree: an exclusive lock on its own file. The system
/// drops the lock when the process ends, so a session that died holds nothing.
struct Lease {
    file: File,
    path: PathBuf,
}

impl Lease {
    fn take(dir: &Path) -> std::io::Result<Self> {
        fs::create_dir_all(dir)?;
        let path = dir.join(format!("{}.lock", std::process::id()));
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)?;
        file.try_lock().map_err(std::io::Error::from)?;
        Ok(Self { file, path })
    }

    /// Unlock and delete the lease file; the path names it for [`held_by_another`].
    fn release(self) -> PathBuf {
        let Self { file, path } = self;
        drop(file);
        let _ = fs::remove_file(&path);
        path
    }
}

/// Whether a session other than `own` holds a lease in `dir`. A lease file nobody
/// has locked was left by a session that ended without an exit, and is deleted.
fn held_by_another(dir: &Path, own: Option<&Path>) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    let mut held = false;
    for path in entries.flatten().map(|entry| entry.path()) {
        if Some(path.as_path()) == own {
            continue;
        }
        let Ok(file) = OpenOptions::new().write(true).open(&path) else {
            continue;
        };
        match file.try_lock() {
            Err(TryLockError::WouldBlock) => held = true,
            Err(TryLockError::Error(_)) => {}
            Ok(()) => {
                drop(file);
                let _ = fs::remove_file(&path);
            }
        }
    }
    held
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leases_live_in_the_worktree_git_directory() {
        let root = tempfile::tempdir().unwrap();
        let worktree = root.path().join("wt");
        fs::create_dir(&worktree).unwrap();
        fs::write(worktree.join(".git"), "gitdir: ../repo/.git/worktrees/wt\n").unwrap();
        assert_eq!(
            leases_dir(&worktree),
            Some(worktree.join("../repo/.git/worktrees/wt/prism-sessions"))
        );
        fs::write(worktree.join(".git"), "not a pointer").unwrap();
        assert_eq!(leases_dir(&worktree), None);
        fs::remove_file(worktree.join(".git")).unwrap();
        fs::create_dir(worktree.join(".git")).unwrap();
        assert_eq!(
            leases_dir(&worktree),
            Some(worktree.join(".git/prism-sessions"))
        );
    }

    #[test]
    fn another_open_session_holds_the_worktree() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path().join("prism-sessions");
        let mine = Lease::take(&dir).unwrap();
        // Another session: its own file, locked through its own handle.
        let theirs = dir.join("other.lock");
        let other = File::create(&theirs).unwrap();
        other.try_lock().unwrap();
        let own = mine.release();
        assert!(!own.exists());
        assert!(held_by_another(&dir, Some(&own)));
        // The other session exits: its lock goes, and so does its stale file.
        drop(other);
        assert!(!held_by_another(&dir, Some(&own)));
        assert!(!theirs.exists());
    }

    #[test]
    fn the_session_own_lease_is_not_another() {
        let dir = tempfile::tempdir().unwrap();
        let lease = Lease::take(dir.path()).unwrap();
        assert!(!held_by_another(dir.path(), Some(&lease.path)));
        assert!(lease.path.exists());
        assert!(!held_by_another(&dir.path().join("missing"), None));
    }
}
