//! Worktree service tests, on real repositories in temp dirs.

use std::path::Path;

use super::*;

fn git_in(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "Test")
        .env("GIT_AUTHOR_EMAIL", "test@example.com")
        .env("GIT_COMMITTER_NAME", "Test")
        .env("GIT_COMMITTER_EMAIL", "test@example.com")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

/// A repository with one commit, `.env` and `node_modules/` ignored, and a
/// `.worktreeinclude` that names `.env`, `node_modules/` and a file git does not ignore.
fn repo() -> (tempfile::TempDir, String) {
    let dir = tempfile::Builder::new()
        .prefix("worktree-repo-")
        .tempdir()
        .unwrap();
    let root = std::fs::canonicalize(dir.path()).unwrap();
    git_in(&root, &["init", "-q"]);
    std::fs::write(root.join(".gitignore"), ".env\nnode_modules/\n").unwrap();
    std::fs::write(
        root.join(".worktreeinclude"),
        ".env\nnode_modules/\nnotes.txt\n",
    )
    .unwrap();
    git_in(&root, &["add", "."]);
    git_in(&root, &["commit", "-q", "-m", "init"]);
    std::fs::write(root.join(".env"), "SECRET=1\n").unwrap();
    std::fs::create_dir_all(root.join("node_modules/pkg")).unwrap();
    std::fs::write(root.join("node_modules/pkg/index.js"), "").unwrap();
    std::fs::write(root.join("notes.txt"), "").unwrap();
    let root = root.to_string_lossy().into_owned();
    (dir, root)
}

#[tokio::test]
#[serial_test::serial]
async fn opens_a_worktree_with_the_included_ignored_files() {
    let (_dir, root) = repo();
    let worktree = open_worktree(&root, Some("feature")).await.unwrap();

    let path = format!("{root}/.prism/worktrees/feature");
    assert_eq!(
        worktree,
        Worktree {
            name: "feature".into(),
            path: path.clone(),
            branch: "worktree-feature".into(),
            created: true,
        }
    );
    let path = Path::new(&path);
    assert_eq!(
        git_in(path, &["branch", "--show-current"]).trim(),
        "worktree-feature"
    );
    assert!(path.join(".env").exists());
    assert!(path.join("node_modules/pkg/index.js").exists());
    assert!(!path.join("notes.txt").exists());
    // The main worktree's status lists notes.txt alone, not the worktrees.
    assert_eq!(
        git_in(Path::new(&root), &["status", "--porcelain"]),
        "?? notes.txt\n"
    );
}

#[tokio::test]
#[serial_test::serial]
async fn opens_the_same_worktree_again_from_inside_it() {
    let (_dir, root) = repo();
    let first = open_worktree(&root, Some("again")).await.unwrap();
    let second = open_worktree(&first.path, Some("again")).await.unwrap();
    assert_eq!(
        second,
        Worktree {
            created: false,
            ..first
        }
    );
}

#[tokio::test]
#[serial_test::serial]
async fn generates_a_name_when_none_is_given() {
    let (_dir, root) = repo();
    let worktree = open_worktree(&root, None).await.unwrap();
    assert_eq!(worktree.name.len(), 8);
    assert_eq!(worktree.branch, format!("worktree-{}", worktree.name));
}

#[tokio::test]
#[serial_test::serial]
async fn refuses_a_bad_name_and_a_directory_outside_git() {
    let (_dir, root) = repo();
    for name in ["../escape", "-flag", "a/b", ""] {
        assert!(matches!(
            open_worktree(&root, Some(name)).await,
            Err(WorktreeError::InvalidName)
        ));
    }
    let plain = tempfile::Builder::new()
        .prefix("worktree-plain-")
        .tempdir()
        .unwrap();
    let plain = plain.path().to_string_lossy().into_owned();
    assert!(matches!(
        open_worktree(&plain, Some("x")).await,
        Err(WorktreeError::NotAGitRepository(_))
    ));
}

#[tokio::test]
#[serial_test::serial]
async fn removes_an_unchanged_worktree_and_its_branch() {
    let (_dir, root) = repo();
    let worktree = open_worktree(&root, Some("clean")).await.unwrap();
    remove_worktree(&worktree.path, false).await.unwrap();
    assert!(!Path::new(&worktree.path).exists());
    assert_eq!(
        git_in(Path::new(&root), &["branch", "--list", "worktree-clean"]),
        ""
    );
}

#[tokio::test]
#[serial_test::serial]
async fn keeps_a_changed_worktree_unless_told_to_discard() {
    let (_dir, root) = repo();
    let worktree = open_worktree(&root, Some("busy")).await.unwrap();
    let path = Path::new(&worktree.path);
    std::fs::write(path.join("committed.txt"), "").unwrap();
    git_in(path, &["add", "committed.txt"]);
    git_in(path, &["commit", "-q", "-m", "work"]);
    std::fs::write(path.join("draft.txt"), "").unwrap();

    match remove_worktree(&worktree.path, false).await {
        Err(WorktreeError::Changed(changes)) => assert_eq!(
            changes,
            WorktreeChanges {
                uncommitted_files: 1,
                new_commits: 1
            }
        ),
        other => panic!("expected Changed, got {other:?}"),
    }
    assert!(path.exists());

    remove_worktree(&worktree.path, true).await.unwrap();
    assert!(!path.exists());
}

#[tokio::test]
#[serial_test::serial]
async fn refuses_to_remove_a_directory_prism_did_not_open() {
    let (_dir, root) = repo();
    assert!(matches!(
        remove_worktree(&root, true).await,
        Err(WorktreeError::NotAPrismWorktree(_))
    ));
    assert!(Path::new(&root).join(".git").exists());
}
