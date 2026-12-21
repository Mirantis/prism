//! How much of the Claude plan the login saved in the CLI's home has used, from
//! the account's usage endpoint that the CLI's own usage screen reads.

use serde::Deserialize;

use crate::lib::execution_environments::execution_environment::ExecutionEnvironment;

const USAGE_URL: &str = "https://api.anthropic.com/api/oauth/usage";

/// The beta header the account's OAuth endpoints require.
const OAUTH_BETA: &str = "oauth-2025-04-20";

#[derive(Deserialize)]
struct SavedCredentials {
    #[serde(rename = "claudeAiOauth")]
    oauth: Option<SavedOauth>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedOauth {
    access_token: String,
}

/// The usage request for the login in `<claude home>/.credentials.json`, or `None`
/// when the home holds no claude.ai login.
pub async fn usage_request(
    environment: &dyn ExecutionEnvironment,
    client: &reqwest::Client,
) -> Option<reqwest::RequestBuilder> {
    let path = format!("{}/.credentials.json", environment.paths().claude_home);
    let text = environment
        .files()
        .read_text(&path, Some(64 * 1024))
        .await
        .ok()?;
    let oauth = serde_json::from_str::<SavedCredentials>(&text)
        .ok()?
        .oauth?;
    Some(
        client
            .get(USAGE_URL)
            .bearer_auth(oauth.access_token)
            .header("anthropic-beta", OAUTH_BETA),
    )
}

/// The plan's limits a task can reach: the five-hour session and the week, which
/// count every model, and the week's own limits for Opus and for Sonnet, the
/// models tasks run on. A task on a model whose limit is reached fails even when
/// the other limits have room.
#[derive(Deserialize)]
struct PlanUsage {
    five_hour: Option<UsageWindow>,
    seven_day: Option<UsageWindow>,
    seven_day_opus: Option<UsageWindow>,
    seven_day_sonnet: Option<UsageWindow>,
}

#[derive(Deserialize)]
struct UsageWindow {
    utilization: Option<f64>,
}

/// The highest percentage of a limit used, from the endpoint's answer.
pub fn used_percent(body: &str) -> anyhow::Result<Option<f64>> {
    let usage: PlanUsage = serde_json::from_str(body)?;
    Ok([
        usage.five_hour,
        usage.seven_day,
        usage.seven_day_opus,
        usage.seven_day_sonnet,
    ]
    .into_iter()
    .flatten()
    .filter_map(|window| window.utilization)
    .reduce(f64::max))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::lib::coding_agents::testing::{FakeEnvironment, FakeFiles};

    fn home_holding(credentials: &'static str) -> FakeEnvironment {
        FakeEnvironment {
            files: FakeFiles {
                read_text: Some(Arc::new(move |path| {
                    assert!(path.ends_with("/.credentials.json"), "{path}");
                    Ok(credentials.to_string())
                })),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn asks_with_the_saved_claude_ai_token() {
        let environment = home_holding(
            r#"{"claudeAiOauth":{"accessToken":"sk-ant-oat01-example","refreshToken":"sk-ant-ort01-example","expiresAt":1766400000000,"scopes":["user:inference","user:profile"],"subscriptionType":"max"}}"#,
        );
        let request = usage_request(&environment, &reqwest::Client::new())
            .await
            .unwrap()
            .build()
            .unwrap();
        assert_eq!(request.url().as_str(), USAGE_URL);
        assert_eq!(
            request.headers()["authorization"],
            "Bearer sk-ant-oat01-example"
        );
        assert_eq!(request.headers()["anthropic-beta"], OAUTH_BETA);
    }

    #[tokio::test]
    async fn asks_nothing_without_a_claude_ai_login() {
        let environment = home_holding(r#"{"mcpOAuth":{}}"#);
        assert!(
            usage_request(&environment, &reqwest::Client::new())
                .await
                .is_none()
        );
        let missing = FakeEnvironment {
            files: FakeFiles {
                read_text: Some(Arc::new(|_| anyhow::bail!("ENOENT"))),
                ..Default::default()
            },
            ..Default::default()
        };
        assert!(
            usage_request(&missing, &reqwest::Client::new())
                .await
                .is_none()
        );
    }

    #[test]
    fn reads_the_higher_of_the_session_and_the_week() {
        let body = r#"{"five_hour":{"utilization":16.0,"resets_at":"2026-12-21T15:00:00.000000+00:00"},"seven_day":{"utilization":9.0,"resets_at":"2026-12-24T08:00:00.000000+00:00"},"seven_day_oauth_apps":null,"seven_day_opus":null,"extra_usage":{"is_enabled":false,"utilization":null}}"#;
        assert_eq!(used_percent(body).unwrap(), Some(16.0));
    }

    #[test]
    fn counts_a_reached_opus_or_sonnet_limit() {
        let body = r#"{"five_hour":{"utilization":16.0,"resets_at":"2026-12-21T15:00:00.000000+00:00"},"seven_day":{"utilization":9.0,"resets_at":"2026-12-24T08:00:00.000000+00:00"},"seven_day_oauth_apps":null,"seven_day_opus":{"utilization":100.0,"resets_at":null},"extra_usage":{"is_enabled":false,"utilization":null}}"#;
        assert_eq!(used_percent(body).unwrap(), Some(100.0));
        let body = r#"{"five_hour":{"utilization":16.0},"seven_day":{"utilization":9.0},"seven_day_opus":null,"seven_day_sonnet":{"utilization":41.0}}"#;
        assert_eq!(used_percent(body).unwrap(), Some(41.0));
    }

    #[test]
    fn leaves_out_the_limits_tasks_do_not_reach() {
        let body = r#"{"five_hour":{"utilization":16.0},"seven_day":{"utilization":9.0},"seven_day_oauth_apps":{"utilization":80.0},"extra_usage":{"is_enabled":true,"utilization":90.0}}"#;
        assert_eq!(used_percent(body).unwrap(), Some(16.0));
    }

    #[test]
    fn reads_no_percentage_when_the_plan_reports_no_limit() {
        assert_eq!(
            used_percent(r#"{"five_hour":null,"seven_day":null}"#).unwrap(),
            None
        );
    }
}
