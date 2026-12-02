//! A command check: a shell command in the agent's workspace that prints one item
//! per line.

use tokio_util::sync::CancellationToken;

use super::items::{CheckItem, items_from_lines};
use crate::lib::execution_environments::capture::{CaptureOptions, capture_shell};
use crate::lib::execution_environments::get_execution_environment::get_execution_environment;
use crate::lib::execution_environments::workspace::resolve_workspace;
use crate::support::js;

const COMMAND_TIMEOUT_MS: u64 = 60_000;
const COMMAND_OUTPUT_LIMIT_BYTES: usize = 512 * 1024;

/// Run `command` once in the agent's default workspace, as `shell_exec` runs one.
pub async fn run(
    command: &str,
    abort: Option<CancellationToken>,
) -> Result<Vec<CheckItem>, String> {
    let environment = get_execution_environment();
    let run = capture_shell(
        environment.as_ref(),
        command,
        CaptureOptions {
            cwd: resolve_workspace(None),
            env: environment.base_env(),
            timeout_ms: COMMAND_TIMEOUT_MS,
            limit_bytes: COMMAND_OUTPUT_LIMIT_BYTES,
            abort_signal: abort,
        },
    )
    .await;
    if let Some(error) = &run.error {
        return Err(format!("The command did not start: {error}"));
    }
    if run.timed_out {
        return Err(format!(
            "The command ran longer than {} seconds",
            COMMAND_TIMEOUT_MS / 1000
        ));
    }
    if run.aborted {
        return Err("The command was stopped".to_string());
    }
    if run.exit_code != Some(0) {
        let stderr = js::slice16(js::trim(&run.stderr), 0, 500);
        return Err(match run.exit_code {
            Some(code) => format!("The command exited with code {code}: {stderr}"),
            None => format!("The command was killed: {stderr}"),
        });
    }
    if run.stdout_truncated {
        return Err(format!(
            "The command printed more than {} KB; limit it to the newest items",
            COMMAND_OUTPUT_LIMIT_BYTES / 1024
        ));
    }
    items_from_lines(&run.stdout)
}
