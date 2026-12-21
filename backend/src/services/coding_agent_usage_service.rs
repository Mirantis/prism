//! How much of each coding agent's subscription is used, as the provider counts
//! it for the login saved in the CLI's home.
//!
//! A reading is kept for five minutes, so the provider is asked at most once in
//! five minutes per coding agent, and callers that arrive during a read take its
//! answer.

use std::collections::HashMap;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::json;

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

static HTTP: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .timeout(READ_TIMEOUT)
        .build()
        .expect("the usage HTTP client builds")
});

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CodingAgentUsage {
    pub agent: CodingAgentName,
    /// The highest percentage of the plan's limits used, rounded down.
    pub used_percent: u8,
}

struct Reading {
    at: Instant,
    used_percent: Option<u8>,
}

pub struct CodingAgentUsageService {
    readings: HashMap<CodingAgentName, tokio::sync::Mutex<Option<Reading>>>,
}

pub static CODING_AGENT_USAGE_SERVICE: LazyLock<CodingAgentUsageService> =
    LazyLock::new(|| CodingAgentUsageService {
        readings: SUBSCRIPTION_CODING_AGENTS
            .into_iter()
            .map(|agent| (agent, tokio::sync::Mutex::new(None)))
            .collect(),
    });

impl CodingAgentUsageService {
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
        let mut reading = self.readings.get(&agent)?.lock().await;
        if let Some(current) = reading.as_ref().filter(|r| r.at.elapsed() < FRESH_FOR) {
            return current.used_percent;
        }
        let environment = get_execution_environment();
        let read = tokio::time::timeout(READ_TIMEOUT, read_used_percent(&*environment, agent))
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
            used_percent,
        });
        used_percent
    }
}

/// The provider's answer for the home's login. `None` when the home holds no
/// subscription login, or holds one whose token has expired: the CLI refreshes
/// it on its next task.
async fn read_used_percent(
    environment: &dyn ExecutionEnvironment,
    agent: CodingAgentName,
) -> anyhow::Result<Option<f64>> {
    let (request, used_percent): (_, fn(&str) -> anyhow::Result<Option<f64>>) = match agent {
        CodingAgentName::ClaudeCode => (
            claude_code::subscription_usage::usage_request(environment, &HTTP).await,
            claude_code::subscription_usage::used_percent,
        ),
        CodingAgentName::Codex => (
            codex::subscription_usage::usage_request(environment, &HTTP).await,
            codex::subscription_usage::used_percent,
        ),
        CodingAgentName::Agy => return Ok(None),
    };
    let Some(request) = request else {
        return Ok(None);
    };
    let response = request.send().await?;
    if response.status() == reqwest::StatusCode::UNAUTHORIZED {
        return Ok(None);
    }
    let body = response.error_for_status()?.text().await?;
    used_percent(&body)
}
