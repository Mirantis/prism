//! The git worktrees `prism --worktree` opens: `<repo>/.prism/worktrees/<name>` on
//! branch `worktree-<name>`, created from `origin/HEAD` (else the launch directory's
//! `HEAD`) with no upstream, and reused when it already exists. Every git command runs in the execution environment that serves
//! the repository, as the thread's own shell does.

use indexmap::IndexMap;
use serde::Serialize;

use crate::config::CONFIG;
use crate::lib::execution_environments::capture::{CaptureOptions, CaptureResult, capture_program};
use crate::lib::execution_environments::get_execution_environment::{
    files_for, get_execution_environment_for,
};
use crate::lib::telemetry::{agent_props, track_event};

/// Where a repository keeps its worktrees, relative to its main worktree.
const WORKTREES_DIR: &str = ".prism/worktrees";
const BRANCH_PREFIX: &str = "worktree-";
/// Patterns of the gitignored files a new worktree gets a copy of, at the repository root.
const INCLUDE_FILE: &str = ".worktreeinclude";
const MAX_NAME_LENGTH: usize = 64;
/// A checkout or a copy of a large `.worktreeinclude` set takes minutes on a big repository.
const TIMEOUT_MS: u64 = 10 * 60 * 1000;
const OUTPUT_LIMIT: usize = 1024 * 1024;

/// Copies every file that matches `.worktreeinclude` and is gitignored, keeping its
/// relative path. `$1` is the new worktree and `$2` its git directory, which holds the
/// file lists and the archive. Each stage exits on its own failure; `git check-ignore`
/// exits 1 when no path matches.
const COPY_INCLUDED: &str = r#"list="$2/worktreeinclude.list"
matched="$2/worktreeinclude.matched"
archive="$2/worktreeinclude.tar"
trap 'rm -f "$list" "$matched" "$archive"' EXIT
git ls-files -z --others --ignored --exclude-from=.worktreeinclude > "$list" || exit
git check-ignore -z --stdin < "$list" > "$matched"
status=$?
[ "$status" -le 1 ] || exit "$status"
[ -s "$matched" ] || exit 0
tar -cf "$archive" --null -T "$matched" || exit
tar -xf "$archive" -C "$1""#;

#[derive(Debug, thiserror::Error)]
pub enum WorktreeError {
    #[error(
        "A worktree name has 1 to 64 letters, digits, '-' or '_', and starts with a letter or digit."
    )]
    InvalidName,
    #[error("{0} is not in a git repository.")]
    NotAGitRepository(String),
    #[error("{0} is not a worktree that prism opened.")]
    NotAPrismWorktree(String),
    #[error("The worktree has {} uncommitted file(s) and {} commit(s) on no other branch.", .0.uncommitted_files, .0.new_commits)]
    Changed(WorktreeChanges),
    #[error("{0}")]
    Git(String),
}

impl WorktreeError {
    /// The `reason` a failure reports to telemetry.
    fn reason(&self) -> &'static str {
        match self {
            WorktreeError::InvalidName => "invalid_name",
            WorktreeError::NotAGitRepository(_) => "not_a_git_repository",
            WorktreeError::NotAPrismWorktree(_) => "not_a_prism_worktree",
            WorktreeError::Changed(_) => "changed",
            WorktreeError::Git(_) => "git",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Worktree {
    pub name: String,
    pub path: String,
    pub branch: String,
    /// False when the worktree already existed and was reused.
    pub created: bool,
}

/// What removing a worktree would lose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorktreeChanges {
    /// Entries of `git status`: modified, staged and untracked files that are not ignored.
    pub uncommitted_files: usize,
    /// Commits that only this worktree's branch reaches: no other branch and no remote.
    pub new_commits: usize,
}

impl WorktreeChanges {
    pub fn any(&self) -> bool {
        self.uncommitted_files > 0 || self.new_commits > 0
    }
}

/// Open the worktree `name` of the repository that holds `cwd`: the existing one, or a
/// new one with its `.worktreeinclude` files copied in.
pub async fn open_worktree(cwd: &str, name: &str) -> Result<Worktree, WorktreeError> {
    let result = open(cwd, name).await;
    match &result {
        Ok(worktree) if worktree.created => track("worktree created", agent_props()),
        Ok(_) => {}
        Err(err) => track_failure("worktree create failed", err),
    }
    result
}

/// Remove the worktree at `path` and its branch. A worktree with changes is kept
/// and reported as `Changed`, unless `discard_changes` is set.
pub async fn remove_worktree(path: &str, discard_changes: bool) -> Result<(), WorktreeError> {
    let result = remove(path, discard_changes).await;
    match &result {
        Ok(()) => {
            let mut props = agent_props();
            props.insert(
                "worktree.discarded_changes".to_string(),
                discard_changes.to_string(),
            );
            track("worktree removed", props);
        }
        Err(err) => track_failure("worktree remove failed", err),
    }
    result
}

async fn remove(path: &str, discard_changes: bool) -> Result<(), WorktreeError> {
    let repo = main_worktree(path).await?;
    let name = path.rsplit('/').next().unwrap_or_default();
    let listed = registered_worktrees(&repo).await?;
    if path != worktree_path(&repo, name) || !listed.iter().any(|w| w.path == path) {
        return Err(WorktreeError::NotAPrismWorktree(path.to_string()));
    }
    let branch = format!("{BRANCH_PREFIX}{name}");
    if !discard_changes {
        let changes = worktree_changes(path, &branch).await?;
        if changes.any() {
            return Err(WorktreeError::Changed(changes));
        }
    }
    // Forced, because the copied `.worktreeinclude` files are untracked.
    succeeded(git(&repo, &["worktree", "remove", "--force", path]).await)?;
    // A branch that is gone, or checked out in another worktree, stays as it is.
    let _ = git(&repo, &["branch", "-D", &branch]).await;
    Ok(())
}

fn track(event: &str, props: IndexMap<String, String>) {
    track_event(event, Some(&CONFIG.owner_user_id()), Some(props));
}

fn track_failure(event: &str, err: &WorktreeError) {
    let mut props = agent_props();
    props.insert("reason".to_string(), err.reason().to_string());
    track(event, props);
}

async fn open(cwd: &str, name: &str) -> Result<Worktree, WorktreeError> {
    if !is_valid_name(name) {
        return Err(WorktreeError::InvalidName);
    }
    let name = name.to_string();
    let repo = main_worktree(cwd).await?;
    let path = worktree_path(&repo, &name);
    let branch = format!("{BRANCH_PREFIX}{name}");
    let worktree = |created| Worktree {
        name: name.clone(),
        path: path.clone(),
        branch: branch.clone(),
        created,
    };
    let registered = registered_worktrees(&repo)
        .await?
        .into_iter()
        .find(|w| w.path == path);
    if registered.as_ref().is_some_and(|w| !w.prunable) {
        return Ok(worktree(false));
    }

    exclude_worktrees_dir(&repo).await?;
    let has_branch = git(
        &repo,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("refs/heads/{branch}"),
        ],
    )
    .await
    .exit_code
        == Some(0);
    // A worktree whose directory was deleted is still registered. Removing that
    // registration lets the plain `worktree add` below keep git's check that the
    // branch is not checked out in another worktree.
    if registered.is_some() {
        succeeded(git(&repo, &["worktree", "remove", "--force", &path]).await)?;
    }
    let mut add = vec!["worktree", "add"];
    let base;
    if has_branch {
        add.extend([path.as_str(), branch.as_str()]);
    } else {
        base = base_commit(&repo, cwd).await?;
        // Without `--no-track`, a branch from `origin/HEAD` would push to and pull from
        // the default branch.
        add.extend(["--no-track", "-b", &branch, &path, &base]);
    }
    succeeded(git(&repo, &add).await)?;
    // A worktree without its files is not reused: the next launch creates it again.
    if let Err(err) = copy_included_files(&repo, &path).await {
        let _ = git(&repo, &["worktree", "remove", "--force", &path]).await;
        if !has_branch {
            let _ = git(&repo, &["branch", "-D", &branch]).await;
        }
        return Err(err);
    }
    Ok(worktree(true))
}

fn is_valid_name(name: &str) -> bool {
    name.len() <= MAX_NAME_LENGTH
        && name
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// `origin/HEAD` when it is set, else the commit checked out in `cwd`.
async fn base_commit(repo: &str, cwd: &str) -> Result<String, WorktreeError> {
    let origin_head = git(
        repo,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            "refs/remotes/origin/HEAD",
        ],
    )
    .await;
    if origin_head.exit_code == Some(0) {
        return Ok("origin/HEAD".to_string());
    }
    let head = succeeded(git(cwd, &["rev-parse", "--verify", "HEAD"]).await)?;
    Ok(head.trim().to_string())
}

fn worktree_path(repo: &str, name: &str) -> String {
    format!("{repo}/{WORKTREES_DIR}/{name}")
}

/// The repository's main worktree, which `git worktree list` names first.
async fn main_worktree(dir: &str) -> Result<String, WorktreeError> {
    let run = git(dir, &["worktree", "list", "--porcelain"]).await;
    if run.exit_code != Some(0) {
        return Err(WorktreeError::NotAGitRepository(dir.to_string()));
    }
    listed_worktrees(&run.stdout)
        .into_iter()
        .next()
        .map(|w| w.path)
        .ok_or_else(|| WorktreeError::NotAGitRepository(dir.to_string()))
}

/// A worktree that `git worktree list` names.
#[derive(Debug, PartialEq, Eq)]
struct Listed {
    path: String,
    /// Its directory is gone, but git still has it registered.
    prunable: bool,
}

async fn registered_worktrees(repo: &str) -> Result<Vec<Listed>, WorktreeError> {
    let run = succeeded(git(repo, &["worktree", "list", "--porcelain"]).await)?;
    Ok(listed_worktrees(&run))
}

fn listed_worktrees(porcelain: &str) -> Vec<Listed> {
    let mut listed: Vec<Listed> = Vec::new();
    for line in porcelain.lines() {
        if let Some(path) = line.strip_prefix("worktree ") {
            listed.push(Listed {
                path: path.to_string(),
                prunable: false,
            });
        } else if line.starts_with("prunable")
            && let Some(last) = listed.last_mut()
        {
            last.prunable = true;
        }
    }
    listed
}

/// Keep the worktrees out of the main worktree's `git status`, in the repository's
/// local exclude file, which is never committed.
async fn exclude_worktrees_dir(repo: &str) -> Result<(), WorktreeError> {
    let exclude = succeeded(
        git(
            repo,
            &[
                "rev-parse",
                "--path-format=absolute",
                "--git-path",
                "info/exclude",
            ],
        )
        .await,
    )?;
    let exclude = exclude.trim();
    let pattern = format!("/{WORKTREES_DIR}/");
    let files = files_for(exclude);
    let current = files.read_text(exclude, None).await.unwrap_or_default();
    if current.lines().any(|line| line.trim() == pattern) {
        return Ok(());
    }
    let separator = if current.is_empty() || current.ends_with('\n') {
        ""
    } else {
        "\n"
    };
    let parent = exclude.rsplit_once('/').map(|(dir, _)| dir).unwrap_or(".");
    let write = async {
        files.mkdir(parent).await?;
        files
            .write_text(exclude, &format!("{current}{separator}{pattern}\n"), None)
            .await
    };
    write
        .await
        .map_err(|err| WorktreeError::Git(err.to_string()))
}

async fn copy_included_files(repo: &str, worktree: &str) -> Result<(), WorktreeError> {
    let include = format!("{repo}/{INCLUDE_FILE}");
    if files_for(&include).stat(&include).await.is_err() {
        return Ok(());
    }
    let git_dir = succeeded(git(worktree, &["rev-parse", "--absolute-git-dir"]).await)?;
    let args = ["-c", COPY_INCLUDED, "sh", worktree, git_dir.trim()].map(str::to_string);
    succeeded(run(repo, "sh", &args).await).map(|_| ())
}

async fn worktree_changes(path: &str, branch: &str) -> Result<WorktreeChanges, WorktreeError> {
    // Explicit, so a `status.showUntrackedFiles=no` or a submodule setting cannot hide
    // a file the removal would delete.
    let status = succeeded(
        git(
            path,
            &[
                "status",
                "--porcelain",
                "--untracked-files=normal",
                "--ignore-submodules=none",
            ],
        )
        .await,
    )?;
    // From both refs: the branch keeps its commits when `HEAD` has moved off it.
    let commits = succeeded(
        git(
            path,
            &[
                "rev-list",
                "--count",
                "--ignore-missing",
                "HEAD",
                &format!("refs/heads/{branch}"),
                "--not",
                &format!("--exclude={branch}"),
                "--branches",
                "--remotes",
            ],
        )
        .await,
    )?;
    Ok(WorktreeChanges {
        uncommitted_files: status.lines().filter(|line| !line.is_empty()).count(),
        new_commits: commits.trim().parse().unwrap_or(0),
    })
}

async fn git(dir: &str, args: &[&str]) -> CaptureResult {
    let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
    run(dir, "git", &args).await
}

async fn run(dir: &str, program: &str, args: &[String]) -> CaptureResult {
    let environment = get_execution_environment_for(Some(dir));
    capture_program(
        environment.as_ref(),
        program,
        args,
        CaptureOptions {
            cwd: dir.to_string(),
            env: environment.base_env(),
            timeout_ms: TIMEOUT_MS,
            limit_bytes: OUTPUT_LIMIT,
            abort_signal: None,
        },
    )
    .await
}

/// The command's stdout, or its stderr as the error.
fn succeeded(run: CaptureResult) -> Result<String, WorktreeError> {
    if run.exit_code == Some(0) {
        return Ok(run.stdout);
    }
    let message = match &run.error {
        Some(err) => err.to_string(),
        None if run.timed_out => format!("Timed out after {} minutes.", TIMEOUT_MS / 60_000),
        None => run.stderr.trim().to_string(),
    };
    Err(WorktreeError::Git(message))
}

#[cfg(test)]
mod tests;
