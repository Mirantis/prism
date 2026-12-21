//! How much of each coding agent's subscription is used, as the provider counts
//! it for the login saved in the CLI's home.
//!
//! A reading is kept for five minutes, for the login it was made with, so the
//! provider is asked at most once in five minutes per login, and callers that
//! arrive during a read take its answer. The home's login is read on every call:
//! after a sign-out, or a sign-in to another account, the next call reads again.

use std::collections::HashMap;
use std::future::Future;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::config::{CodingAgentName, SUBSCRIPTION_CODING_AGENTS};
use crate::lib::coding_agents::subscription_switch::uses_subscription;
use crate::lib::coding_agents::{claude_code, codex};
use crate::lib::execution_environments::execution_environment::ExecutionEnvironment;
use crate::lib::execution_environments::get_execution_environment::get_execution_environment;
use crate::lib::log_redaction::err_json;
use crate::log_warn;

/// How long a reading stays current.
const FRESH_FOR: Duration = Duration::from_secs(5 * 60);

/// How long one read may take, the login's file and the provider's answer together.
const READ_TIMEOUT: Duration = Duration::from_secs(10);

static HTTP: LazyLock<reqwest::Client> = LazyLock::new(reqwest::Client::new);

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodingAgentUsage {
    pub agent: CodingAgentName,
    /// The highest percentage of the plan's limits used, rounded down.
    pub used_percent: u8,
}

struct Reading {
    at: Instant,
    /// The login the reading was made with: a hash of the request's credentials.
    login: [u8; 32],
    used_percent: Option<u8>,
}

pub struct CodingAgentUsageService {
    readings: HashMap<CodingAgentName, tokio::sync::Mutex<Option<Reading>>>,
}

pub static CODING_AGENT_USAGE_SERVICE: LazyLock<CodingAgentUsageService> =
    LazyLock::new(CodingAgentUsageService::new);

impl CodingAgentUsageService {
    fn new() -> Self {
        CodingAgentUsageService {
            readings: SUBSCRIPTION_CODING_AGENTS
                .into_iter()
                .map(|agent| (agent, tokio::sync::Mutex::new(None)))
                .collect(),
        }
    }

    /// The usage of each coding agent that runs on a subscription, when its
    /// provider reports one.
    pub async fn list(&self) -> Vec<CodingAgentUsage> {
        let readings = futures::future::join_all(
            SUBSCRIPTION_CODING_AGENTS
                .into_iter()
                .filter(|agent| uses_subscription(*agent))
                .map(|agent| async move { (agent, self.used_percent(agent).await) }),
        )
        .await;
        readings
            .into_iter()
            .filter_map(|(agent, used_percent)| {
                used_percent.map(|used_percent| CodingAgentUsage {
                    agent,
                    used_percent,
                })
            })
            .collect()
    }

    async fn used_percent(&self, agent: CodingAgentName) -> Option<u8> {
        let environment = get_execution_environment();
        self.used_percent_with(agent, &*environment, |request| ask(agent, request))
            .await
    }

    /// The reading for the login in `environment`'s home, from the cache while it
    /// is current for that login, else from `send`, which sends the request and
    /// reads the percentage from the answer.
    async fn used_percent_with<F, Fut>(
        &self,
        agent: CodingAgentName,
        environment: &dyn ExecutionEnvironment,
        send: F,
    ) -> Option<u8>
    where
        F: FnOnce(reqwest::Request) -> Fut,
        Fut: Future<Output = anyhow::Result<Option<f64>>>,
    {
        // Held across the read, so a caller that arrives meanwhile takes its answer
        // when the login is the same, and reads again when it is not.
        let mut reading = self.readings.get(&agent)?.lock().await;
        let deadline = tokio::time::Instant::now() + READ_TIMEOUT;
        let request =
            match tokio::time::timeout_at(deadline, usage_request(environment, agent)).await {
                Ok(Some(request)) => request,
                // No subscription login, so no usage, and nothing to keep.
                Ok(None) => return None,
                Err(_) => {
                    log_warn!(
                        json!({ "agent": agent }),
                        "[CodingAgents] Could not read the subscription login in time"
                    );
                    return None;
                }
            };
        let login = login_of(&request);
        if let Some(current) = reading
            .as_ref()
            .filter(|r| r.login == login && r.at.elapsed() < FRESH_FOR)
        {
            return current.used_percent;
        }
        let read = tokio::time::timeout_at(deadline, send(request))
            .await
            .unwrap_or_else(|_| Err(anyhow::anyhow!("the usage read timed out")));
        let used_percent = match read {
            Ok(percent) => percent.map(|percent| percent.clamp(0.0, 100.0).floor() as u8),
            Err(err) => {
                log_warn!(
                    json!({ "err": err_json(&err), "agent": agent }),
                    "[CodingAgents] Could not read the subscription usage"
                );
                None
            }
        };
        *reading = Some(Reading {
            at: Instant::now(),
            login,
            used_percent,
        });
        used_percent
    }
}

/// Which login a request asks for: a hash of its credentials, so the cache holds
/// no token.
fn login_of(request: &reqwest::Request) -> [u8; 32] {
    let mut hash = Sha256::new();
    for name in ["authorization", "chatgpt-account-id"] {
        if let Some(value) = request.headers().get(name) {
            hash.update(value.as_bytes());
        }
        hash.update([0]);
    }
    hash.finalize().into()
}

/// The usage request for the home's subscription login, or `None` when it holds
/// none.
async fn usage_request(
    environment: &dyn ExecutionEnvironment,
    agent: CodingAgentName,
) -> Option<reqwest::Request> {
    let request = match agent {
        CodingAgentName::ClaudeCode => {
            claude_code::subscription_usage::usage_request(environment, &HTTP).await
        }
        CodingAgentName::Codex => {
            codex::subscription_usage::usage_request(environment, &HTTP).await
        }
        CodingAgentName::Agy => None,
    }?;
    request.build().ok()
}

/// The provider's answer to `request`. `None` when the login's token has
/// expired: the CLI refreshes it on its next task.
async fn ask(agent: CodingAgentName, request: reqwest::Request) -> anyhow::Result<Option<f64>> {
    let used_percent: fn(&str) -> anyhow::Result<Option<f64>> = match agent {
        CodingAgentName::ClaudeCode => claude_code::subscription_usage::used_percent,
        CodingAgentName::Codex => codex::subscription_usage::used_percent,
        CodingAgentName::Agy => return Ok(None),
    };
    let response = HTTP.execute(request).await?;
    if response.status() == reqwest::StatusCode::UNAUTHORIZED {
        return Ok(None);
    }
    let body = response.error_for_status()?.text().await?;
    used_percent(&body)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::lib::coding_agents::testing::{FakeEnvironment, FakeFiles};

    const ACCOUNT_A: &str = r#"{"claudeAiOauth":{"accessToken":"sk-ant-oat01-a"}}"#;
    const ACCOUNT_B: &str = r#"{"claudeAiOauth":{"accessToken":"sk-ant-oat01-b"}}"#;

    /// A Claude home whose `.credentials.json` holds `login`, or no file while it
    /// is `None`.
    fn home(login: Arc<Mutex<Option<&'static str>>>) -> FakeEnvironment {
        FakeEnvironment {
            files: FakeFiles {
                read_text: Some(Arc::new(move |_| {
                    login
                        .lock()
                        .unwrap()
                        .map(str::to_string)
                        .ok_or_else(|| anyhow::anyhow!("ENOENT"))
                })),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    /// The provider: account A has used 16%, account B 70%.
    async fn provider(request: reqwest::Request) -> anyhow::Result<Option<f64>> {
        Ok(Some(match request.headers()["authorization"].to_str()? {
            "Bearer sk-ant-oat01-a" => 16.0,
            "Bearer sk-ant-oat01-b" => 70.0,
            other => anyhow::bail!("no account for {other}"),
        }))
    }

    #[tokio::test]
    async fn asks_the_provider_once_for_a_login_within_five_minutes() {
        let service = CodingAgentUsageService::new();
        let environment = home(Arc::new(Mutex::new(Some(ACCOUNT_A))));
        let asked = AtomicUsize::new(0);
        for _ in 0..2 {
            let percent = service
                .used_percent_with(CodingAgentName::ClaudeCode, &environment, |request| {
                    asked.fetch_add(1, Ordering::SeqCst);
                    provider(request)
                })
                .await;
            assert_eq!(percent, Some(16));
        }
        assert_eq!(asked.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn reads_again_after_a_sign_in_to_another_account() {
        let service = CodingAgentUsageService::new();
        let login = Arc::new(Mutex::new(Some(ACCOUNT_A)));
        let environment = home(login.clone());
        let read =
            || service.used_percent_with(CodingAgentName::ClaudeCode, &environment, provider);
        assert_eq!(read().await, Some(16));
        *login.lock().unwrap() = Some(ACCOUNT_B);
        assert_eq!(read().await, Some(70));
        *login.lock().unwrap() = Some(ACCOUNT_A);
        assert_eq!(read().await, Some(16));
    }

    #[tokio::test]
    async fn reads_a_login_made_after_a_signed_out_reading() {
        let service = CodingAgentUsageService::new();
        let login = Arc::new(Mutex::new(None));
        let environment = home(login.clone());
        let read =
            || service.used_percent_with(CodingAgentName::ClaudeCode, &environment, provider);
        assert_eq!(read().await, None);
        *login.lock().unwrap() = Some(ACCOUNT_B);
        assert_eq!(read().await, Some(70));
        *login.lock().unwrap() = None;
        assert_eq!(read().await, None);
    }
}
