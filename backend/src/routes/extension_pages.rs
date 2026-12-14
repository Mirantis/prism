//! The web UI pages that extensions draw.
//!
//! - `GET  /agents/extensions/{id}/pages/{page}`: 200 `{ ui }`, the page drawn now.
//! - `POST /agents/extensions/{id}/pages/{page}/press`, body `{ elementId }`: 204
//!   once the extension has handled the press.
//!
//! Both answer 404 when no enabled extension declares the page, 422 `{ error }`
//! when the extension failed, and 422 `{ error, issues }` when the page it drew
//! breaks the catalog's rules.

use axum::Router;
use axum::extract::Path;
use axum::response::Response;
use axum::routing::{get, post};
use serde_json::{Value, json};

use crate::services::extensions::extension_service::EXTENSION_SERVICE;
use crate::services::extensions::page_service::{PAGE_SERVICE, PageError};
use crate::support::http::{JsonBody, empty, error_json, json};

pub fn router() -> Router {
    Router::new()
        .route("/agents/extensions/{id}/pages/{page}", get(render))
        .route("/agents/extensions/{id}/pages/{page}/press", post(press))
}

async fn render(Path((id, page)): Path<(String, String)>) -> Response {
    EXTENSION_SERVICE.refresh_throttled().await;
    match PAGE_SERVICE.render(&id, &page).await {
        Ok(ui) => json(200, json!({ "ui": ui })),
        Err(err) => page_error(err),
    }
}

async fn press(Path((id, page)): Path<(String, String)>, body: JsonBody) -> Response {
    let Some(element_id) = body.field("elementId").and_then(Value::as_str) else {
        return error_json(400, "Name the button you pressed in elementId.");
    };
    EXTENSION_SERVICE.refresh_throttled().await;
    match PAGE_SERVICE.press(&id, &page, element_id).await {
        Ok(()) => empty(204),
        Err(err) => page_error(err),
    }
}

fn page_error(err: PageError) -> Response {
    match err {
        PageError::NotFound => error_json(404, "No enabled extension has this page."),
        PageError::Failed(message) => error_json(422, message),
        PageError::Invalid(issues) => json(
            422,
            json!({ "error": "The extension drew a page that breaks the UI catalog's rules.", "issues": issues }),
        ),
    }
}
