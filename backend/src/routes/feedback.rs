//! Feedback routes, for the `/feedback` command of the web and terminal UIs.
//!
//! - `GET /agents/feedback`: `{ available }`, whether feedback can reach the
//!   Prism team, so a client offers the command only then.
//! - `POST /agents/feedback`: body `{ kind, text }`, the person's own text; answers
//!   `{ sent: true }`, 409 `{ error }` when feedback is off, or 502 `{ error }` when
//!   the collector did not take it.

use axum::Router;
use axum::response::Response;
use axum::routing::get;
use serde_json::{Value, json};

use crate::config::CONFIG;
use crate::services::feedback_service::{
    FEEDBACK_KINDS, FEEDBACK_TEXT_LIMIT, FeedbackSource, feedback_available, send_feedback,
};
use crate::support::http::{JsonBody, error_json, json};
use crate::support::js::{len16, trim};

pub fn router() -> Router {
    Router::new().route("/agents/feedback", get(availability).post(send))
}

/// GET /agents/feedback
async fn availability() -> Response {
    json(200, json!({ "available": feedback_available() }))
}

/// POST /agents/feedback
async fn send(body: JsonBody) -> Response {
    let Some(kind) = body
        .field("kind")
        .and_then(Value::as_str)
        .filter(|kind| FEEDBACK_KINDS.contains(kind))
    else {
        return error_json(
            400,
            format!("'kind' is one of {}.", FEEDBACK_KINDS.join(", ")),
        );
    };
    let text = trim(body.field("text").and_then(Value::as_str).unwrap_or(""));
    if text.is_empty() {
        return error_json(400, "Write what you want to tell the Prism team.");
    }
    if len16(text) > FEEDBACK_TEXT_LIMIT {
        return error_json(
            400,
            format!("Feedback is at most {FEEDBACK_TEXT_LIMIT} characters."),
        );
    }
    if !feedback_available() {
        return error_json(409, "Feedback to the Prism team is off in this install.");
    }
    if !send_feedback(&CONFIG.owner_user_id(), kind, text, FeedbackSource::Form).await {
        return error_json(
            502,
            "Not sent: the feedback did not reach the Prism team. Try again later.",
        );
    }
    json(200, json!({ "sent": true }))
}
