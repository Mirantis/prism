//! Worktree routes, for `prism --worktree`.
//!
//! - `POST /agents/worktrees`: body `{ cwd, name }`, opens the worktree `name` of the
//!   repository that holds `cwd`; answers `{ name, path, branch, created }`.
//! - `POST /agents/worktrees/remove`: body `{ path, discardChanges? }`, removes the worktree
//!   and its branch; answers `{ removed: true }`, or 409 `{ error }` naming the
//!   changes when it has some and `discardChanges` is not `true`.

use axum::Router;
use axum::response::Response;
use axum::routing::post;
use serde_json::{Value, json};

use crate::lib::log_redaction::err_json;
use crate::log_error;
use crate::services::worktree_service::{WorktreeError, open_worktree, remove_worktree};
use crate::support::http::{JsonBody, error_json, json};

pub fn router() -> Router {
    Router::new()
        .route("/agents/worktrees", post(open))
        .route("/agents/worktrees/remove", post(remove))
}

fn string_field<'a>(body: &'a JsonBody, key: &str) -> Option<&'a str> {
    match body.field(key) {
        Some(Value::String(value)) if !value.is_empty() => Some(value),
        _ => None,
    }
}

/// POST /agents/worktrees
async fn open(body: JsonBody) -> Response {
    let Some(cwd) = string_field(&body, "cwd") else {
        return error_json(400, "missing required field 'cwd'");
    };
    let Some(name) = string_field(&body, "name") else {
        return error_json(400, "missing required field 'name'");
    };
    match open_worktree(cwd, name).await {
        Ok(worktree) => json(200, worktree),
        Err(err) => error_response(err),
    }
}

/// POST /agents/worktrees/remove
async fn remove(body: JsonBody) -> Response {
    let Some(path) = string_field(&body, "path") else {
        return error_json(400, "missing required field 'path'");
    };
    let discard_changes = body.field("discardChanges") == Some(&Value::Bool(true));
    match remove_worktree(path, discard_changes).await {
        Ok(()) => json(200, json!({ "removed": true })),
        Err(err) => error_response(err),
    }
}

fn error_response(err: WorktreeError) -> Response {
    match err {
        WorktreeError::Changed(_) => error_json(409, err.to_string()),
        WorktreeError::Git(_) => {
            let message = err.to_string();
            log_error!(
                json!({ "err": err_json(&err.into()) }),
                "[Worktrees] git failed"
            );
            error_json(500, message)
        }
        WorktreeError::InvalidName
        | WorktreeError::NotAGitRepository(_)
        | WorktreeError::NotAPrismWorktree(_) => error_json(400, err.to_string()),
    }
}
