//! What a thread's context holds and the uncommitted changes in its folder, for
//! `/context` and `/diff`.

use serde::{Deserialize, Serialize};

use super::{ApiClient, ApiError, ApiResult, encode_component};

/// One part of the context, as `GET /agents/threads/:id/context` names it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextCategory {
    pub id: String,
    pub label: String,
    pub tokens: i64,
}

/// What fills a thread's context.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextBreakdown {
    pub model_id: String,
    pub window_tokens: Option<i64>,
    pub used_tokens: i64,
    pub measured: bool,
    pub categories: Vec<ContextCategory>,
    pub free_tokens: Option<i64>,
    pub compaction_threshold_percent: Option<i64>,
    pub mcp_tools: usize,
    pub deferred_tools: usize,
    pub skills: usize,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangedFile {
    pub path: String,
    pub additions: usize,
    pub deletions: usize,
    pub untracked: bool,
}

/// The uncommitted changes in a thread's folder.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceDiff {
    pub workspace_root: String,
    pub files: Vec<ChangedFile>,
    pub patch: String,
    pub truncated: bool,
}

impl ApiClient {
    pub async fn thread_context(&self, thread_id: &str) -> ApiResult<ContextBreakdown> {
        self.thread_report(thread_id, "context").await
    }

    pub async fn thread_diff(&self, thread_id: &str) -> ApiResult<WorkspaceDiff> {
        self.thread_report(thread_id, "diff").await
    }

    async fn thread_report<T: serde::de::DeserializeOwned>(
        &self,
        thread_id: &str,
        report: &str,
    ) -> ApiResult<T> {
        let path = format!("/agents/threads/{}/{report}", encode_component(thread_id));
        let body = self.get(&path).await?;
        serde_json::from_value(body).map_err(|e| ApiError::local(e.to_string()))
    }
}
