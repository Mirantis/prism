//! POST /agents/extensions/{id}/triggers/{name}: the URL of an extension's webhook
//! trigger, on the webhook listener (`WEBHOOK_PORT`) beside the webhook
//! subscriptions. The extension checks the request and reads its events; the
//! runtime reports the new ones to the agent.
//!
//! - 202 `{ events }`: the number of new events.
//! - 401: the extension refused the request.
//! - 404: no enabled extension has a webhook trigger by that name.

use axum::Router;
use axum::extract::Path;
use axum::http::{Extensions, HeaderMap};
use axum::response::Response;
use axum::routing::post;
use serde_json::json;

use crate::lib::raw_body::get_raw_body;
use crate::services::extensions::host::triggers;
use crate::services::extensions::trigger_service::{WebhookRefusal, receive_webhook};
use crate::support::http::{error_json, json};

pub fn router() -> Router {
    Router::new().route("/agents/extensions/{id}/triggers/{name}", post(receive))
}

async fn receive(
    Path((id, name)): Path<(String, String)>,
    headers: HeaderMap,
    extensions: Extensions,
) -> Response {
    let request = triggers::WebhookRequest {
        headers: headers
            .iter()
            .map(|(name, value)| triggers::Header {
                name: name.to_string(),
                value: String::from_utf8_lossy(value.as_bytes()).into_owned(),
            })
            .collect(),
        body: get_raw_body(&extensions)
            .map(|body| body.to_vec())
            .unwrap_or_default(),
    };
    match receive_webhook(&id, &name, request).await {
        Ok(events) => json(202, json!({ "events": events })),
        Err(WebhookRefusal::NotFound) => error_json(404, "No such trigger"),
        Err(WebhookRefusal::Unauthorized(reason)) => error_json(401, reason),
        Err(WebhookRefusal::Failed(reason)) => error_json(500, reason),
    }
}
