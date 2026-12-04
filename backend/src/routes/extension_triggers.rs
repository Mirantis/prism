//! POST /agents/extensions/{id}/triggers/{name}: the URL of an extension's webhook
//! trigger, on the webhook listener (`WEBHOOK_PORT`) beside the webhook
//! subscriptions. The extension checks the request and reads its events; the
//! runtime reports the new ones to the agent.
//!
//! The listener does not parse this route's body: the extension receives the bytes
//! as they were sent, whatever their content type.
//!
//! - 202 `{ events, dropped }`: the number of new events reported, and the number
//!   past the limit of one report.
//! - 401: the extension refused the request.
//! - 404: no enabled extension has a webhook trigger by that name.
//! - 413: the body is larger than `WEBHOOK_BODY_LIMIT_BYTES`.

use axum::Router;
use axum::body::Body;
use axum::extract::Path;
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::post;
use serde_json::json;

use crate::routes::webhook::WEBHOOK_BODY_LIMIT_BYTES;
use crate::services::extensions::host::triggers;
use crate::services::extensions::trigger_service::{WebhookRefusal, receive_webhook};
use crate::support::http::{error_json, json};

pub fn router() -> Router {
    Router::new().route("/agents/extensions/{id}/triggers/{name}", post(receive))
}

async fn receive(
    Path((id, name)): Path<(String, String)>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let Ok(body) = axum::body::to_bytes(body, WEBHOOK_BODY_LIMIT_BYTES).await else {
        return error_json(413, "The body is too large");
    };
    let request = triggers::WebhookRequest {
        headers: headers
            .iter()
            .map(|(name, value)| triggers::Header {
                name: name.to_string(),
                value: String::from_utf8_lossy(value.as_bytes()).into_owned(),
            })
            .collect(),
        body: body.to_vec(),
    };
    match receive_webhook(&id, &name, request).await {
        Ok(accepted) => json(
            202,
            json!({ "events": accepted.reported, "dropped": accepted.dropped }),
        ),
        Err(WebhookRefusal::NotFound) => error_json(404, "No such trigger"),
        Err(WebhookRefusal::Unauthorized(reason)) => error_json(401, reason),
        Err(WebhookRefusal::Failed(reason)) => error_json(500, reason),
    }
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use http::header::{CONTENT_LENGTH, CONTENT_TYPE};

    use crate::services::webhook_receiver_service::create_webhook_app;
    use crate::support::http::testing::send;

    fn post(uri: &str, content_type: &str, body: &str) -> http::Request<Body> {
        http::Request::builder()
            .method("POST")
            .uri(uri)
            .header(CONTENT_TYPE, content_type)
            .header(CONTENT_LENGTH, body.len().to_string())
            .body(Body::from(body.to_string()))
            .unwrap()
    }

    #[tokio::test]
    async fn the_listener_leaves_a_trigger_body_unparsed() {
        // No test installs this extension, so the serial tests that enable
        // `feed-trigger` cannot turn the 404 into a refused signature.
        let trigger = "/agents/extensions/no-such-extension/triggers/push";
        let response = send(
            create_webhook_app(),
            post(trigger, "application/json", "{not json"),
        )
        .await;
        assert_eq!(
            response.status, 404,
            "the route answers, not the JSON parser"
        );

        let subscription = "/agents/webhooks/alerts";
        let response = send(
            create_webhook_app(),
            post(subscription, "application/json", "{not json"),
        )
        .await;
        assert_eq!(response.status, 400);
    }
}
