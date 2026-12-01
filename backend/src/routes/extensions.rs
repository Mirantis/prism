//! Prism Extensions: list, install, enable, disable and uninstall, and the slash
//! commands that enabled extensions provide.
//!
//! - `GET    /agents/extensions`: every extension, installed and in development.
//! - `POST   /agents/extensions`: install or update; the body is the `.wasm` file
//!   (`Content-Type: application/wasm`).
//! - `POST   /agents/extensions/{id}/enable`, body `{ access }`: the summary's
//!   `access` the owner saw; 409 when the extension declares other access now.
//! - `POST   /agents/extensions/{id}/disable`.
//! - `DELETE /agents/extensions/{id}`.
//! - `GET    /agents/extensions/commands`: the commands the clients offer.
//! - `POST   /agents/extensions/commands/{name}/run`, body `{ arguments, threadId? }`:
//!   200 `{ kind: "reply", text }`, or 202 `{ kind: "prompt", threadId }` once the
//!   prompt's turn has started.

use axum::Router;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::{delete, get, post};
use serde::Serialize;
use serde_json::Value;

use crate::config::CONFIG;
use crate::services::extensions::extension_service::{
    ChangeError, CommandError, CommandRun, EXTENSION_SERVICE, MAX_EXTENSION_BYTES,
};
use crate::services::web_turn::{resolve_web_thread, start_extension_turn};
use crate::support::http::{JsonBody, empty, error_json, json};

pub fn router() -> Router {
    Router::new()
        .route(
            "/agents/extensions",
            get(list)
                .post(install)
                .layer(DefaultBodyLimit::max(MAX_EXTENSION_BYTES + 1024)),
        )
        .route("/agents/extensions/commands", get(list_commands))
        .route("/agents/extensions/commands/{name}/run", post(run_command))
        .route("/agents/extensions/{id}/enable", post(enable))
        .route("/agents/extensions/{id}/disable", post(disable))
        .route("/agents/extensions/{id}", delete(uninstall))
}

async fn list() -> Response {
    EXTENSION_SERVICE.refresh().await;
    json(200, EXTENSION_SERVICE.summaries())
}

async fn install(headers: HeaderMap, body: Bytes) -> Response {
    let content_type = headers
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    if !content_type.starts_with("application/wasm") {
        return error_json(
            415,
            "Send the extension's .wasm file with Content-Type: application/wasm.",
        );
    }
    match EXTENSION_SERVICE.install(body.to_vec()).await {
        Ok(summary) => json(201, summary),
        Err(err) => change_error(err),
    }
}

async fn enable(Path(id): Path<String>, body: JsonBody) -> Response {
    let Some(access) = body.field("access").and_then(Value::as_str) else {
        return error_json(
            400,
            "Send the `access` of the extension's summary, which enabling approves.",
        );
    };
    match EXTENSION_SERVICE.enable(&id, access).await {
        Ok(summary) => json(200, summary),
        Err(err) => change_error(err),
    }
}

async fn disable(Path(id): Path<String>) -> Response {
    match EXTENSION_SERVICE.disable(&id).await {
        Ok(summary) => json(200, summary),
        Err(err) => change_error(err),
    }
}

async fn uninstall(Path(id): Path<String>) -> Response {
    match EXTENSION_SERVICE.uninstall(&id).await {
        Ok(()) => empty(204),
        Err(err) => change_error(err),
    }
}

fn change_error(err: ChangeError) -> Response {
    match err {
        ChangeError::Invalid(message) => error_json(400, message),
        ChangeError::NotFound(message) => error_json(404, message),
        ChangeError::Conflict(message) => error_json(409, message),
        ChangeError::Failed(err) => error_json(500, format!("{err:#}")),
    }
}

async fn list_commands() -> Response {
    EXTENSION_SERVICE.refresh().await;
    json(200, EXTENSION_SERVICE.commands())
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum RunResponse {
    Reply {
        text: String,
    },
    #[serde(rename_all = "camelCase")]
    Prompt {
        thread_id: String,
    },
}

async fn run_command(Path(name): Path<String>, body: JsonBody) -> Response {
    let Some(agent_id) = CONFIG.agent_id().filter(|id| !id.is_empty()) else {
        return error_json(503, "Agent not initialized (agentId unset)");
    };
    let requested = body.field("threadId").and_then(Value::as_str);
    let thread_id = match resolve_web_thread(&agent_id, requested).await {
        Ok(Some(thread_id)) => thread_id,
        Ok(None) => return error_json(404, "Thread not found"),
        Err(err) => return error_json(500, format!("{err:#}")),
    };
    let arguments = body
        .field("arguments")
        .and_then(Value::as_str)
        .unwrap_or_default();
    EXTENSION_SERVICE.refresh().await;
    match EXTENSION_SERVICE
        .run_command(&name, arguments, &thread_id)
        .await
    {
        Ok(CommandRun::Reply(text)) => json(200, RunResponse::Reply { text }),
        Ok(CommandRun::Prompt(notification)) => {
            match start_extension_turn(agent_id, thread_id.clone(), &notification).await {
                Ok(()) => json(202, RunResponse::Prompt { thread_id }),
                Err(err) => error_json(500, format!("{err:#}")),
            }
        }
        Err(CommandError::NotFound(message)) => error_json(404, message),
        Err(CommandError::Failed(message)) => error_json(422, message),
    }
}
