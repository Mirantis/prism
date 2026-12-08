//! Telemetry Notice Routes
//!
//! GET  /agents/telemetry/notice — `{ show }`: true while product telemetry goes
//!      to the Prism team and no client has shown the notice yet.
//! POST /agents/telemetry/notice/seen — records that a client showed the notice; 204.

use axum::Router;
use axum::response::Response;
use axum::routing::{get, post};
use chrono::Utc;
use serde::Serialize;
use serde_json::json;

use crate::lib::log_redaction::err_json;
use crate::lib::telemetry::reaches_prism_team;
use crate::log_error;
use crate::services::runtime_state_service::{RUNTIME_STATE_SERVICE, TELEMETRY_NOTICE_SEEN};
use crate::support::http::{empty, error_json, json};
use crate::support::iso;

pub fn router() -> Router {
    Router::new()
        .route("/agents/telemetry/notice", get(get_notice))
        .route("/agents/telemetry/notice/seen", post(mark_seen))
}

/// The body of `GET /agents/telemetry/notice`.
#[derive(Debug, Clone, Serialize)]
pub struct TelemetryNoticeBody {
    pub show: bool,
}

/// GET /agents/telemetry/notice
async fn get_notice() -> Response {
    match should_show(reaches_prism_team()).await {
        Ok(show) => json(200, TelemetryNoticeBody { show }),
        Err(err) => {
            log_error!(
                json!({ "err": err_json(&err) }),
                "[Telemetry] Failed to read the notice state"
            );
            error_json(500, err.to_string())
        }
    }
}

/// An operator's own collector needs no notice from Prism, so only telemetry to
/// the Prism team shows one.
async fn should_show(reaches_team: bool) -> anyhow::Result<bool> {
    if !reaches_team {
        return Ok(false);
    }
    Ok(RUNTIME_STATE_SERVICE
        .get(TELEMETRY_NOTICE_SEEN)
        .await?
        .is_none())
}

/// POST /agents/telemetry/notice/seen
async fn mark_seen() -> Response {
    match RUNTIME_STATE_SERVICE
        .set(TELEMETRY_NOTICE_SEEN, &iso(&Utc::now()))
        .await
    {
        Ok(()) => empty(204),
        Err(err) => {
            log_error!(
                json!({ "err": err_json(&err) }),
                "[Telemetry] Failed to record the notice as seen"
            );
            error_json(500, err.to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::testing::test_db;
    use crate::support::http::testing::call;

    #[tokio::test]
    #[serial_test::serial]
    async fn shows_the_notice_for_the_prism_team_until_a_client_has_shown_it() {
        let _db = test_db();
        assert!(should_show(true).await.unwrap());

        let res = call(router(), "POST", "/agents/telemetry/notice/seen", None).await;
        assert_eq!(res.status, 204);
        assert!(!should_show(true).await.unwrap());
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn shows_no_notice_for_an_operators_own_collector() {
        let _db = test_db();
        assert!(!should_show(false).await.unwrap());
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn answers_with_the_notice_state() {
        let _db = test_db();
        let res = call(router(), "GET", "/agents/telemetry/notice", None).await;
        assert_eq!(res.status, 200);
        assert_eq!(res.json(), json!({ "show": false }));
    }
}
