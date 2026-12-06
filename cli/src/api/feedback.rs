//! Feedback to the Prism team, for `/feedback`.

use reqwest::Method;
use serde_json::{Value, json};

use super::{ApiClient, ApiResult};

impl ApiClient {
    /// Whether feedback can reach the Prism team. `false` when the runtime did not say.
    pub async fn feedback_available(&self) -> bool {
        self.get("/agents/feedback")
            .await
            .is_ok_and(|body| body.get("available").and_then(Value::as_bool) == Some(true))
    }

    /// Send `text` as feedback of `kind` (`feedback`, `feature_request` or `problem`).
    pub async fn send_feedback(&self, kind: &str, text: &str) -> ApiResult<()> {
        self.request(
            Method::POST,
            "/agents/feedback",
            Some(json!({ "kind": kind, "text": text })),
        )
        .await?;
        Ok(())
    }
}
