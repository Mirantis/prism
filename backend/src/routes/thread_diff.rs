//! `GET /agents/threads/{threadId}/diff`: the uncommitted changes in the folder the
//! thread's commands run in, for the `/diff` command. Answers `WorkspaceDiff`, or 409
//! `{ error }` when the folder is not in a git repository.

use axum::Router;
use axum::extract::Path;
use axum::response::Response;
use axum::routing::get;

use super::threads::{answer, owned_thread};
use crate::lib::execution_environments::workspace::resolve_workspace;
use crate::services::workspace_diff_service::{DiffError, workspace_diff};
use crate::support::http::{error_json, json};

pub fn router() -> Router {
    Router::new().route("/agents/threads/{threadId}/diff", get(thread_diff))
}

/// GET /agents/threads/{threadId}/diff
async fn thread_diff(Path(requested): Path<String>) -> Response {
    let result = async {
        let thread = match owned_thread(&requested).await? {
            Ok(thread) => thread,
            Err(response) => return Ok(response),
        };
        let root = resolve_workspace(thread.workspace_root.as_deref());
        Ok(match workspace_diff(&root).await {
            Ok(diff) => json(200, diff),
            Err(err @ DiffError::NotAGitRepository(_)) => error_json(409, err.to_string()),
            Err(DiffError::Git(message)) => return Err(anyhow::anyhow!(message)),
        })
    }
    .await;
    answer(result, "GET /agents/threads/:threadId/diff failed")
}
