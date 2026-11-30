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
    let worktree = open_worktree(&root, "feature").await.unwrap();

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
    let first = open_worktree(&root, "again").await.unwrap();
    let second = open_worktree(&first.path, "again").await.unwrap();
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
async fn starts_from_the_launch_directorys_commit_without_origin_head() {
    let (_dir, root) = repo();
    let root_path = Path::new(&root);
    let first = git_in(root_path, &["rev-parse", "HEAD"]);
    std::fs::write(root_path.join("second.txt"), "").unwrap();
    git_in(root_path, &["add", "second.txt"]);
    git_in(root_path, &["commit", "-q", "-m", "second"]);
    let linked = format!("{root}-linked");
    git_in(
        root_path,
        &["worktree", "add", "-q", "--detach", &linked, "HEAD~1"],
    );

    let worktree = open_worktree(&linked, "from-linked").await.unwrap();
    assert_eq!(
        git_in(Path::new(&worktree.path), &["rev-parse", "HEAD"]),
        first
    );
    std::fs::remove_dir_all(&linked).unwrap();
}

#[cfg(unix)]
#[tokio::test]
#[serial_test::serial]
async fn removes_the_new_worktree_when_the_copy_fails() {
    use std::os::unix::fs::PermissionsExt;

    let (_dir, root) = repo();
    let include = Path::new(&root).join(".worktreeinclude");
    std::fs::set_permissions(&include, std::fs::Permissions::from_mode(0o000)).unwrap();
    assert!(matches!(
        open_worktree(&root, "unreadable").await,
        Err(WorktreeError::Git(_))
    ));
    assert!(
        !Path::new(&root)
            .join(".prism/worktrees/unreadable")
            .exists()
    );
    assert_eq!(
        git_in(
            Path::new(&root),
            &["branch", "--list", "worktree-unreadable"]
        ),
        ""
    );

    std::fs::set_permissions(&include, std::fs::Permissions::from_mode(0o644)).unwrap();
    let worktree = open_worktree(&root, "unreadable").await.unwrap();
    assert!(worktree.created);
    assert!(Path::new(&worktree.path).join(".env").exists());
}

#[tokio::test]
#[serial_test::serial]
async fn refuses_a_bad_name_and_a_directory_outside_git() {
    let (_dir, root) = repo();
    for name in ["../escape", "-flag", "a/b", ""] {
        assert!(matches!(
            open_worktree(&root, name).await,
            Err(WorktreeError::InvalidName)
        ));
    }
    let plain = tempfile::Builder::new()
        .prefix("worktree-plain-")
        .tempdir()
        .unwrap();
    let plain = plain.path().to_string_lossy().into_owned();
    assert!(matches!(
        open_worktree(&plain, "x").await,
        Err(WorktreeError::NotAGitRepository(_))
    ));
}

#[tokio::test]
#[serial_test::serial]
async fn removes_an_unchanged_worktree_and_its_branch() {
    let (_dir, root) = repo();
    let worktree = open_worktree(&root, "clean").await.unwrap();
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
    let worktree = open_worktree(&root, "busy").await.unwrap();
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
async fn counts_the_branch_commits_after_head_moves_off_the_branch() {
    let (_dir, root) = repo();
    let worktree = open_worktree(&root, "moved").await.unwrap();
    let path = Path::new(&worktree.path);
    std::fs::write(path.join("committed.txt"), "").unwrap();
    git_in(path, &["add", "committed.txt"]);
    git_in(path, &["commit", "-q", "-m", "work"]);
    let unchanged = WorktreeChanges {
        uncommitted_files: 0,
        new_commits: 1,
    };

    // A new branch from the base, then a detached HEAD at the base.
    for switch in [
        &["switch", "-q", "-c", "fix", "HEAD~1"][..],
        &["switch", "-q", "--detach", "HEAD"][..],
    ] {
        git_in(path, switch);
        match remove_worktree(&worktree.path, false).await {
            Err(WorktreeError::Changed(changes)) => assert_eq!(changes, unchanged),
            other => panic!("expected Changed, got {other:?}"),
        }
    }
    assert!(path.exists());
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

#[tokio::test]
#[serial_test::serial]
async fn counts_untracked_files_that_the_status_settings_hide() {
    let (_dir, root) = repo();
    git_in(
        Path::new(&root),
        &["config", "status.showUntrackedFiles", "no"],
    );
    let worktree = open_worktree(&root, "hidden").await.unwrap();
    std::fs::write(Path::new(&worktree.path).join("draft.txt"), "").unwrap();

    match remove_worktree(&worktree.path, false).await {
        Err(WorktreeError::Changed(changes)) => assert_eq!(
            changes,
            WorktreeChanges {
                uncommitted_files: 1,
                new_commits: 0
            }
        ),
        other => panic!("expected Changed, got {other:?}"),
    }
}

#[tokio::test]
#[serial_test::serial]
async fn a_branch_from_origin_head_has_no_upstream() {
    let (_dir, root) = repo();
    let root_path = Path::new(&root);
    git_in(root_path, &["remote", "add", "origin", &root]);
    git_in(root_path, &["fetch", "-q", "origin"]);
    git_in(root_path, &["remote", "set-head", "origin", "-a"]);

    let worktree = open_worktree(&root, "untracked").await.unwrap();
    let upstream = std::process::Command::new("git")
        .args(["config", "--get", "branch.worktree-untracked.merge"])
        .current_dir(&worktree.path)
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&upstream.stdout), "");
    assert_eq!(
        git_in(Path::new(&worktree.path), &["rev-parse", "HEAD"]),
        git_in(root_path, &["rev-parse", "origin/HEAD"])
    );
}

#[tokio::test]
#[serial_test::serial]
async fn opens_a_worktree_again_after_its_directory_was_deleted() {
    let (_dir, root) = repo();
    let first = open_worktree(&root, "deleted").await.unwrap();
    std::fs::remove_dir_all(&first.path).unwrap();

    let second = open_worktree(&root, "deleted").await.unwrap();
    assert_eq!(second, first);
    let path = Path::new(&second.path);
    assert_eq!(
        git_in(path, &["branch", "--show-current"]).trim(),
        "worktree-deleted"
    );
    assert!(path.join(".env").exists());
}

#[tokio::test]
#[serial_test::serial]
async fn refuses_a_deleted_worktree_whose_branch_is_checked_out_elsewhere() {
    let (_dir, root) = repo();
    let first = open_worktree(&root, "moved").await.unwrap();
    git_in(Path::new(&first.path), &["switch", "-q", "--detach"]);
    let other = tempfile::tempdir().unwrap();
    let elsewhere = other.path().join("elsewhere");
    git_in(
        Path::new(&root),
        &[
            "worktree",
            "add",
            "-q",
            &elsewhere.to_string_lossy(),
            "worktree-moved",
        ],
    );
    std::fs::remove_dir_all(&first.path).unwrap();

    assert!(matches!(
        open_worktree(&root, "moved").await,
        Err(WorktreeError::Git(_))
    ));
    let list = git_in(Path::new(&root), &["worktree", "list", "--porcelain"]);
    assert_eq!(list.matches("branch refs/heads/worktree-moved").count(), 1);
}

#[test]
fn lists_the_worktrees_git_can_prune() {
    let porcelain = "worktree /repo\nHEAD abc\nbranch refs/heads/main\n\n\
        worktree /repo/.prism/worktrees/gone\nHEAD def\nbranch refs/heads/worktree-gone\n\
        prunable gitdir file points to non-existent location\n\n\
        worktree /repo/.prism/worktrees/here\nHEAD def\ndetached\n";
    assert_eq!(
        listed_worktrees(porcelain),
        vec![
            Listed {
                path: "/repo".into(),
                prunable: false
            },
            Listed {
                path: "/repo/.prism/worktrees/gone".into(),
                prunable: true
            },
            Listed {
                path: "/repo/.prism/worktrees/here".into(),
                prunable: false
            },
        ]
    );
}
