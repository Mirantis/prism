//! How much of the ChatGPT plan the login saved in Codex's home has used, from
//! the usage endpoint that Codex's own status reads.

use serde::Deserialize;

use crate::lib::execution_environments::execution_environment::ExecutionEnvironment;

const USAGE_URL: &str = "https://chatgpt.com/backend-api/wham/usage";

#[derive(Deserialize)]
struct SavedLogin {
    tokens: Option<SavedTokens>,
}

#[derive(Deserialize)]
struct SavedTokens {
    access_token: String,
    account_id: Option<String>,
}

/// The usage request for the ChatGPT login in `<codex home>/auth.json`, or `None`
/// when the home holds none.
pub async fn usage_request(
    environment: &dyn ExecutionEnvironment,
    client: &reqwest::Client,
) -> Option<reqwest::RequestBuilder> {
    let path = format!("{}/auth.json", environment.paths().codex_home);
    let text = environment
        .files()
        .read_text(&path, Some(64 * 1024))
        .await
        .ok()?;
    let tokens = serde_json::from_str::<SavedLogin>(&text).ok()?.tokens?;
    let request = client.get(USAGE_URL).bearer_auth(tokens.access_token);
    Some(match tokens.account_id {
        Some(account_id) => request.header("ChatGPT-Account-Id", account_id),
        None => request,
    })
}

#[derive(Deserialize)]
struct PlanUsage {
    rate_limit: Option<RateLimit>,
}

/// The plan's limits. A plan with one limit reports no secondary window.
#[derive(Deserialize)]
struct RateLimit {
    primary_window: Option<UsageWindow>,
    secondary_window: Option<UsageWindow>,
}

#[derive(Deserialize)]
struct UsageWindow {
    used_percent: Option<f64>,
}

/// The highest percentage of a limit used, from the endpoint's answer.
pub fn used_percent(body: &str) -> anyhow::Result<Option<f64>> {
    let usage: PlanUsage = serde_json::from_str(body)?;
    Ok(usage
        .rate_limit
        .into_iter()
        .flat_map(|limit| [limit.primary_window, limit.secondary_window])
        .flatten()
        .filter_map(|window| window.used_percent)
        .reduce(f64::max))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::lib::coding_agents::testing::{FakeEnvironment, FakeFiles};

    fn home_holding(login: &'static str) -> FakeEnvironment {
        FakeEnvironment {
            files: FakeFiles {
                read_text: Some(Arc::new(move |path| {
                    assert!(path.ends_with("/auth.json"), "{path}");
                    Ok(login.to_string())
                })),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn asks_with_the_saved_chatgpt_token_for_its_account() {
        let environment = home_holding(
            r#"{"OPENAI_API_KEY":null,"tokens":{"id_token":"header.claims.signature","access_token":"access-example","refresh_token":"refresh-example","account_id":"account-example"},"last_refresh":"2026-12-20T08:00:00Z"}"#,
        );
        let request = usage_request(&environment, &reqwest::Client::new())
            .await
            .unwrap()
            .build()
            .unwrap();
        assert_eq!(request.url().as_str(), USAGE_URL);
        assert_eq!(request.headers()["authorization"], "Bearer access-example");
        assert_eq!(request.headers()["chatgpt-account-id"], "account-example");
    }

    #[tokio::test]
    async fn asks_nothing_for_an_api_key_login() {
        let environment = home_holding(r#"{"OPENAI_API_KEY":"sk-example","tokens":null}"#);
        assert!(
            usage_request(&environment, &reqwest::Client::new())
                .await
                .is_none()
        );
    }

    #[test]
    fn reads_the_higher_of_the_two_limits() {
        let body = r#"{"plan_type":"plus","rate_limit":{"allowed":true,"limit_reached":false,"primary_window":{"used_percent":16,"limit_window_seconds":18000,"reset_after_seconds":3600,"reset_at":1766336400},"secondary_window":{"used_percent":40,"limit_window_seconds":604800,"reset_after_seconds":86400,"reset_at":1766419200}},"credits":{"has_credits":false,"unlimited":false,"balance":null}}"#;
        assert_eq!(used_percent(body).unwrap(), Some(40.0));
    }

    #[test]
    fn reads_a_plan_with_one_limit() {
        let body = r#"{"plan_type":"prolite","rate_limit":{"allowed":true,"limit_reached":false,"primary_window":{"used_percent":0,"limit_window_seconds":604800,"reset_after_seconds":592244,"reset_at":1798451318},"secondary_window":null},"rate_limit_reached_type":null}"#;
        assert_eq!(used_percent(body).unwrap(), Some(0.0));
    }

    #[test]
    fn reads_no_percentage_when_the_plan_reports_no_limit() {
        assert_eq!(
            used_percent(r#"{"plan_type":"plus","rate_limit":null}"#).unwrap(),
            None
        );
    }
}
