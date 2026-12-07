//! The uncommitted changes in a thread's workspace, for the `/diff` command: the
//! tracked changes against `HEAD`, staged or not, and each untracked file as an
//! addition, all within the workspace folder. Git runs in the execution
//! environment that serves the workspace, so the diff shows what the agent's own
//! commands see.

use serde::Serialize;

use crate::lib::execution_environments::capture::{CaptureResult, capture_in_dir};

const TIMEOUT_MS: u64 = 10_000;
/// The bytes of patch in one answer, tracked and untracked together.
const PATCH_LIMIT: usize = 1024 * 1024;
/// The bytes of a file list from git, which names each file once.
const LIST_LIMIT: usize = 256 * 1024;
/// The untracked files shown; the rest are left out and the diff reports itself
/// truncated.
const UNTRACKED_LIMIT: usize = 100;

#[derive(Debug, thiserror::Error)]
pub enum DiffError {
    #[error("{0} is not in a git repository.")]
    NotAGitRepository(String),
    #[error("{0}")]
    Git(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangedFile {
    pub path: String,
    pub additions: usize,
    pub deletions: usize,
    pub untracked: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceDiff {
    pub workspace_root: String,
    pub files: Vec<ChangedFile>,
    /// The unified diff of the files in `files`, in that order.
    pub patch: String,
    /// A file or part of the patch was left out to keep the answer bounded.
    pub truncated: bool,
}

pub async fn workspace_diff(workspace_root: &str) -> Result<WorkspaceDiff, DiffError> {
    let inside = git(
        workspace_root,
        &["rev-parse", "--is-inside-work-tree"],
        LIST_LIMIT,
    )
    .await;
    if inside.exit_code != Some(0) {
        return Err(DiffError::NotAGitRepository(workspace_root.to_string()));
    }
    let base = base(workspace_root).await?;
    // `--relative` keeps the tracked changes to this folder, as `ls-files` does the
    // untracked ones, and names them from it.
    let tracked = ["diff", &base, "--relative", "--no-renames", "--no-ext-diff"];

    let listed = succeeded(
        git(
            workspace_root,
            &[&tracked[..], &["--numstat", "-z"]].concat(),
            LIST_LIMIT,
        )
        .await,
    )?;
    let mut files = numstat_files(&listed, false);
    let tracked_patch = git(
        workspace_root,
        &[&tracked[..], &["--no-color"]].concat(),
        PATCH_LIMIT,
    )
    .await;
    let mut truncated = tracked_patch.stdout_truncated;
    let mut patch = succeeded(tracked_patch)?;

    let others = succeeded(
        git(
            workspace_root,
            &["ls-files", "--others", "--exclude-standard", "-z"],
            LIST_LIMIT,
        )
        .await,
    )?;
    // A nested repository is listed as its folder, `sub/`, and has no diff of its own.
    let untracked: Vec<String> = others
        .split('\0')
        .filter(|p| !p.is_empty() && !p.ends_with('/'))
        .map(str::to_string)
        .collect();
    truncated |= untracked.len() > UNTRACKED_LIMIT;
    let untracked = &untracked[..untracked.len().min(UNTRACKED_LIMIT)];
    if untracked.is_empty() {
        return Ok(WorkspaceDiff {
            workspace_root: workspace_root.to_string(),
            files,
            patch,
            truncated,
        });
    }
    let counts =
        each_untracked(workspace_root, &["--numstat", "-z"], untracked, LIST_LIMIT).await?;
    files.extend(numstat_files(&counts.stdout, true));
    let room = PATCH_LIMIT.saturating_sub(patch.len());
    if room == 0 {
        truncated = true;
    } else {
        let run = each_untracked(workspace_root, &["--no-color"], untracked, room).await?;
        truncated |= run.stdout_truncated;
        patch.push_str(&run.stdout);
    }
    Ok(WorkspaceDiff {
        workspace_root: workspace_root.to_string(),
        files,
        patch,
        truncated,
    })
}

/// `HEAD`, or the empty tree in a repository with no commit yet.
async fn base(dir: &str) -> Result<String, DiffError> {
    let head = git(
        dir,
        &["rev-parse", "--verify", "--quiet", "HEAD"],
        LIST_LIMIT,
    )
    .await;
    if head.exit_code == Some(0) {
        return Ok("HEAD".to_string());
    }
    let empty = git(dir, &["hash-object", "-t", "tree", "/dev/null"], LIST_LIMIT).await;
    Ok(succeeded(empty)?.trim().to_string())
}

async fn git(dir: &str, args: &[&str], limit: usize) -> CaptureResult {
    let mut all = vec!["-c".to_string(), "core.quotepath=off".to_string()];
    all.extend(args.iter().map(|a| a.to_string()));
    capture_in_dir(dir, "git", &all, TIMEOUT_MS, limit).await
}

/// `git diff --no-index <options> -- /dev/null <file>` for each untracked file, in
/// one process, which in a container is one `docker exec`. The files are the
/// script's arguments. Each diff exits 1, as the files differ, and above 1 when it
/// fails, so the script exits with the last failing status, or 0. Git can also
/// write a warning, such as a `core.autocrlf` line-ending note, and still print
/// the diff, so stderr alone is not a failure.
async fn each_untracked(
    dir: &str,
    options: &[&str],
    files: &[String],
    limit: usize,
) -> Result<CaptureResult, DiffError> {
    let script = format!(
        r#"s=0; for f; do git diff --no-index --no-ext-diff {} -- /dev/null "$f"; r=$?; [ "$r" -gt 1 ] && s=$r; done; exit $s"#,
        options.join(" ")
    );
    let mut args = vec!["-c".to_string(), script, "sh".to_string()];
    args.extend(files.iter().cloned());
    let run = capture_in_dir(dir, "sh", &args, TIMEOUT_MS, limit).await;
    if run.error.is_some() || run.timed_out || run.exit_code != Some(0) {
        return Err(DiffError::Git(failure(&run)));
    }
    Ok(run)
}

fn succeeded(run: CaptureResult) -> Result<String, DiffError> {
    if run.exit_code == Some(0) {
        return Ok(run.stdout);
    }
    Err(DiffError::Git(failure(&run)))
}

fn failure(run: &CaptureResult) -> String {
    match &run.error {
        Some(err) => err.to_string(),
        None if run.timed_out => format!("git timed out after {} seconds.", TIMEOUT_MS / 1000),
        None => run.stderr.trim().to_string(),
    }
}

/// The files of `--numstat -z` output with their added and removed lines. A record
/// is `<added>\t<removed>\t<path>`, or, for a file `--no-index` compares with
/// `/dev/null`, `<added>\t<removed>\t` followed by the two paths as their own
/// fields. A binary file counts `-` and is shown with no lines.
fn numstat_files(out: &str, untracked: bool) -> Vec<ChangedFile> {
    let mut fields = out.split('\0');
    let mut files = Vec::new();
    while let Some(record) = fields.next() {
        let mut parts = record.splitn(3, '\t');
        let (Some(added), Some(removed), Some(path)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let path = if path.is_empty() {
            fields.next();
            fields.next().unwrap_or_default()
        } else {
            path
        };
        files.push(ChangedFile {
            path: path.to_string(),
            additions: added.parse().unwrap_or(0),
            deletions: removed.parse().unwrap_or(0),
            untracked,
        });
    }
    files
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_counts_of_each_file() {
        // Recorded from git 2.50: a tracked change, a binary file, then an
        // untracked file compared with /dev/null.
        let tracked = "3\t1\twe\"ird name.txt\0-\t-\tlogo.png\0";
        let untracked = "2\t0\t\0/dev/null\0new.txt\0";
        let file = |path: &str, additions, deletions, untracked| ChangedFile {
            path: path.into(),
            additions,
            deletions,
            untracked,
        };
        assert_eq!(
            numstat_files(tracked, false),
            vec![
                file("we\"ird name.txt", 3, 1, false),
                file("logo.png", 0, 0, false)
            ]
        );
        assert_eq!(
            numstat_files(untracked, true),
            vec![file("new.txt", 2, 0, true)]
        );
    }

    fn sh(root: &str, script: &str) {
        let status = std::process::Command::new("sh")
            .args(["-c", script])
            .current_dir(root)
            .status()
            .unwrap();
        assert!(status.success());
    }

    const COMMIT: &str = "git -c user.email=a@example.com -c user.name=a commit -q";

    #[tokio::test]
    async fn shows_tracked_and_untracked_changes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_str().unwrap();
        sh(
            root,
            &format!(
                "git init -q && {COMMIT} --allow-empty -m init \
                && printf 'one\\n' > kept.txt && git add kept.txt && {COMMIT} -m kept \
                && printf 'one\\ntwo\\n' > kept.txt && printf 'x\\n' > 'we\"ird.txt' \
                && mkdir nested && (cd nested && git init -q)"
            ),
        );

        let diff = workspace_diff(root).await.unwrap();
        let names: Vec<_> = diff
            .files
            .iter()
            .map(|f| (f.path.as_str(), f.additions, f.deletions, f.untracked))
            .collect();
        assert_eq!(
            names,
            vec![("kept.txt", 1, 0, false), ("we\"ird.txt", 1, 0, true)]
        );
        assert!(diff.patch.contains("+two"));
        assert!(diff.patch.contains("+x"));
        assert!(!diff.truncated);
    }

    #[tokio::test]
    async fn shows_the_files_of_a_repository_with_no_commit() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_str().unwrap();
        sh(
            root,
            "git init -q && printf 'a\\n' > staged.txt && git add staged.txt && printf 'b\\n' > new.txt",
        );

        let diff = workspace_diff(root).await.unwrap();
        let names: Vec<_> = diff
            .files
            .iter()
            .map(|f| (f.path.as_str(), f.untracked))
            .collect();
        assert_eq!(names, vec![("staged.txt", false), ("new.txt", true)]);
    }

    #[tokio::test]
    async fn keeps_to_the_workspace_folder() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_str().unwrap();
        sh(
            root,
            &format!(
                "git init -q && mkdir app web && printf '1\\n' > app/a.txt && printf '1\\n' > web/other.txt \
                && git add . && {COMMIT} -m init \
                && printf '2\\n' >> app/a.txt && printf '2\\n' >> web/other.txt \
                && printf 'n\\n' > app/new.txt && printf 'n\\n' > web/new.txt"
            ),
        );

        let diff = workspace_diff(&format!("{root}/app")).await.unwrap();
        let names: Vec<_> = diff.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(names, vec!["a.txt", "new.txt"]);
        assert!(!diff.patch.contains("other.txt"));
    }

    #[tokio::test]
    async fn bounds_the_whole_patch() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_str().unwrap();
        // Three untracked files of 600 KB each: together past the limit.
        sh(
            root,
            "git init -q && for n in 1 2 3; do head -c 600000 /dev/zero | tr '\\0' 'a' | fold -w 100 > big$n.txt; done",
        );

        let diff = workspace_diff(root).await.unwrap();
        assert_eq!(diff.files.len(), 3);
        assert!(diff.patch.len() <= PATCH_LIMIT);
        assert!(diff.truncated);
    }

    #[tokio::test]
    async fn keeps_untracked_files_that_git_warns_about() {
        for (autocrlf, content) in [("input", "a\\r\\nb\\r\\n"), ("true", "a\\nb\\n")] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().to_str().unwrap();
            sh(
                root,
                &format!(
                    "git init -q && git config core.autocrlf {autocrlf} \
                    && printf '{content}' > new.txt"
                ),
            );

            let diff = workspace_diff(root).await.unwrap();
            let names: Vec<_> = diff
                .files
                .iter()
                .map(|f| (f.path.as_str(), f.additions, f.deletions, f.untracked))
                .collect();
            assert_eq!(names, vec![("new.txt", 2, 0, true)], "{autocrlf}");
            assert!(diff.patch.contains("+++ b/new.txt"), "{autocrlf}");
        }
    }

    #[tokio::test]
    async fn reports_a_failed_untracked_diff() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_str().unwrap();
        sh(root, "git init -q && printf 'x\\n' > new.txt");

        // An option git refuses exits 129, above the 1 of a file that differs.
        let files = ["new.txt".to_string()];
        let err = each_untracked(root, &["--no-such-option"], &files, LIST_LIMIT)
            .await
            .unwrap_err();
        assert!(matches!(err, DiffError::Git(msg) if !msg.is_empty()));
    }

    #[tokio::test]
    async fn refuses_a_directory_outside_git() {
        let dir = tempfile::tempdir().unwrap();
        let err = workspace_diff(dir.path().to_str().unwrap())
            .await
            .unwrap_err();
        assert!(matches!(err, DiffError::NotAGitRepository(_)));
    }
}
