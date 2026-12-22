//! The single owner of the per-thread-vs-default workspace fallback: returns the
//! given thread workspace root when it is a directory this deployment has,
//! otherwise the environment's own root. Every shell-tool invocation resolves its
//! cwd through here, as do the attachment and share-file tools, so the fallback
//! lives in exactly one place and a relative path means the same file to all of them.
//!
//! A client on another machine records its own directory as the thread's root.
//! That path stays on the thread, which is how the client finds the conversation
//! again, but the thread's commands run in the environment's root.

use std::collections::HashSet;
use std::io::ErrorKind;
use std::sync::LazyLock;

use parking_lot::Mutex;
use serde_json::json;

use super::execution_environment::ExecutionEnvironmentName;
use super::get_execution_environment::get_execution_environment;
use crate::log_warn;

/// Said once per path: a turn resolves its workspace many times.
static REPORTED: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

pub fn resolve_workspace(workspace_root: Option<&str>) -> String {
    let default_root = || get_execution_environment().workspace_root();
    let Some(root) = thread_root(workspace_root) else {
        return default_root();
    };
    if has_directory(&root) {
        return root;
    }
    let fallback = default_root();
    report_missing(&root, &fallback);
    fallback
}

/// The runtime notice for a thread whose directory this machine does not have, so the
/// agent knows where its commands run. The same text every turn, so it keeps the
/// prompt cache.
pub fn fallback_notice(workspace_root: Option<&str>) -> Option<String> {
    let root = thread_root(workspace_root)?;
    if has_directory(&root) {
        return None;
    }
    let workspace = get_execution_environment().workspace_root();
    Some(format!(
        "This conversation started in `{root}`, which is not on this machine. Your shell commands, file tools and coding tasks run in your workspace, `{workspace}`, instead."
    ))
}

fn thread_root(workspace_root: Option<&str>) -> Option<String> {
    workspace_root
        .map(str::trim)
        .filter(|root| !root.is_empty())
        .map(path_resolve)
}

/// Whether this deployment has `root`. A path the container serves is taken as
/// present: checking it costs a `docker exec` on every call, and the roots a client
/// records are paths on the client's machine. Only a path that does not exist falls
/// back; a root that cannot be read stays, and its commands fail naming it.
fn has_directory(root: &str) -> bool {
    let environment = get_execution_environment();
    if environment.id() != ExecutionEnvironmentName::Local && environment.serves_path(root) {
        return true;
    }
    !std::fs::metadata(root).is_err_and(|error| error.kind() == ErrorKind::NotFound)
}

/// A warning, because the runtime cannot tell a client on another machine from a
/// local directory that was renamed or removed, and in the second case a relative
/// command now acts on the agent's workspace instead of failing.
fn report_missing(root: &str, fallback: &str) {
    if !REPORTED.lock().insert(root.to_string()) {
        return;
    }
    log_warn!(
        json!({ "workspaceRoot": root, "cwd": fallback }),
        "[Workspace] the thread's directory is not on this machine; its commands run in the agent's workspace"
    );
}

pub(crate) use crate::support::path::resolve as path_resolve;

#[cfg(test)]
mod tests {
    //! These cases stand a fake in for the deployment's environment, so they run
    //! serialized with every case that reads or swaps it.

    use std::sync::Arc;

    use super::*;
    use crate::lib::coding_agents::testing::FakeEnvironment;
    use crate::lib::execution_environments::get_execution_environment::set_execution_environment_for_tests;

    const AGENT_ROOT: &str = "/agent/workspace";

    struct Restore;

    impl Drop for Restore {
        fn drop(&mut self) {
            set_execution_environment_for_tests(None);
        }
    }

    fn local_environment() -> Restore {
        set_execution_environment_for_tests(Some(
            FakeEnvironment {
                workspace_root: AGENT_ROOT.to_string(),
                ..Default::default()
            }
            .arc(),
        ));
        Restore
    }

    const CONTAINER_ROOT: &str = "/prism/workspace";

    /// The container serves only its own `/prism` tree; every other path is the host's.
    fn docker_environment() -> Restore {
        set_execution_environment_for_tests(Some(
            FakeEnvironment {
                id: ExecutionEnvironmentName::Docker,
                workspace_root: CONTAINER_ROOT.to_string(),
                serves_path: Arc::new(|path| path == "/prism" || path.starts_with("/prism/")),
                ..Default::default()
            }
            .arc(),
        ));
        Restore
    }

    #[test]
    #[serial_test::serial]
    fn keeps_a_thread_root_that_exists() {
        let _restore = local_environment();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_string_lossy().into_owned();

        assert_eq!(resolve_workspace(Some(&root)), path_resolve(&root));
    }

    #[test]
    #[serial_test::serial]
    fn runs_in_the_agent_workspace_when_the_thread_root_is_not_on_this_machine() {
        let _restore = local_environment();
        let dir = tempfile::tempdir().unwrap();
        let elsewhere = format!("{}/Users/someone/dev/example-product", dir.path().display());

        assert_eq!(resolve_workspace(Some(&elsewhere)), AGENT_ROOT);
    }

    #[test]
    #[serial_test::serial]
    fn keeps_a_thread_root_that_exists_but_cannot_be_read_as_a_directory() {
        let _restore = local_environment();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("not-a-directory");
        std::fs::write(&file, "").unwrap();
        let below_a_file = format!("{}/example-product", file.display());

        assert_eq!(resolve_workspace(Some(&below_a_file)), below_a_file);
    }

    #[test]
    #[serial_test::serial]
    fn tells_the_agent_where_its_commands_run_when_the_thread_root_is_missing() {
        let _restore = local_environment();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_string_lossy().into_owned();
        let elsewhere = format!("{root}/Users/someone/dev/example-product");

        assert_eq!(fallback_notice(Some(&root)), None);
        assert_eq!(fallback_notice(None), None);
        let notice = fallback_notice(Some(&elsewhere)).unwrap();
        assert!(notice.contains(&format!("`{elsewhere}`")), "{notice}");
        assert!(notice.contains(&format!("`{AGENT_ROOT}`")), "{notice}");
    }

    #[test]
    #[serial_test::serial]
    fn uses_the_agent_workspace_without_a_thread_root() {
        let _restore = local_environment();

        assert_eq!(resolve_workspace(None), AGENT_ROOT);
        assert_eq!(resolve_workspace(Some("   ")), AGENT_ROOT);
    }

    #[test]
    #[serial_test::serial]
    fn in_a_container_keeps_a_path_the_container_serves_without_checking_the_host() {
        let _restore = docker_environment();
        let served = format!("{CONTAINER_ROOT}/example-product");
        assert!(!std::path::Path::new(&served).exists());

        assert_eq!(resolve_workspace(Some(&served)), served);
    }

    #[test]
    #[serial_test::serial]
    fn in_a_container_checks_any_other_path_on_the_host() {
        let _restore = docker_environment();
        let dir = tempfile::tempdir().unwrap();
        let on_host = dir.path().to_string_lossy().into_owned();
        let elsewhere = format!("{on_host}/Users/someone/dev/example-product");

        assert_eq!(resolve_workspace(Some(&on_host)), path_resolve(&on_host));
        assert_eq!(resolve_workspace(Some(&elsewhere)), CONTAINER_ROOT);
    }
}
