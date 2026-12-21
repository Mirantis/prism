//! The coding agents, what each runs on, and how much of each subscription is
//! used, for `/usage`.

use serde::Deserialize;

use super::{ApiClient, ApiError, ApiResult};

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct CodingAgentAccount {
    pub plan: String,
}

/// One coding agent, as `GET /agents/coding-agents` lists it.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct CodingAgent {
    pub agent: String,
    pub name: String,
    /// The CLI is installed where the agent runs its commands.
    pub available: bool,
    /// Tasks run on the person's subscription, not on the deployment's models.
    pub subscription: bool,
    pub account: Option<CodingAgentAccount>,
}

/// How much of a coding agent's subscription is used.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodingAgentUsage {
    pub agent: String,
    /// The highest percentage of the plan's limits used, rounded down.
    pub used_percent: u8,
}

#[derive(Deserialize)]
struct Agents<T> {
    agents: Vec<T>,
}

impl ApiClient {
    pub async fn coding_agents(&self) -> ApiResult<Vec<CodingAgent>> {
        self.agents("/agents/coding-agents").await
    }

    /// One entry for each coding agent whose usage the runtime knows.
    pub async fn coding_agent_usage(&self) -> ApiResult<Vec<CodingAgentUsage>> {
        self.agents("/agents/coding-agents/usage").await
    }

    async fn agents<T: serde::de::DeserializeOwned>(&self, path: &str) -> ApiResult<Vec<T>> {
        let body = self.get(path).await?;
        serde_json::from_value::<Agents<T>>(body)
            .map(|list| list.agents)
            .map_err(|e| ApiError::local(e.to_string()))
    }
}
