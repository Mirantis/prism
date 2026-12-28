//! The platform's two tools for groups, which the runtime calls itself.

use serde_json::{Value, json};

use crate::ai::mcp::MCPClientError;
use crate::config::CONFIG;
use crate::lib::mcp_client::{
    MCPConnectionConfig, POST_GROUP_MESSAGE_TOOL, REPORT_GROUP_VERDICT_TOOL, call_mcp_tool,
};
use crate::services::groups::group_text::PostArguments;

/// The answers with which the delivery service refuses a call for good.
const REFUSALS: [&str; 3] = ["not-in-group", "unknown-group", "invalid"];

/// What became of one call.
#[derive(Debug)]
pub enum ToolOutcome<T> {
    Answered(T),
    /// Refused for good. The same call is never made again.
    Refused(String),
    /// The platform does not give the agent this tool.
    Missing,
    /// Failed in a way that a later call may not.
    Failed(anyhow::Error),
}

/// Post what the agent wrote. Answers the message's place in the group.
pub async fn post_group_message(arguments: &PostArguments) -> ToolOutcome<i64> {
    let result = call(POST_GROUP_MESSAGE_TOOL, json!(arguments)).await;
    outcome_of(result, |answer| answer.get("seq")?.as_i64())
}

/// Report whether this agent answers the person's message `message_id`.
pub async fn report_group_verdict(
    group_id: &str,
    message_id: &str,
    answers: bool,
) -> ToolOutcome<()> {
    let arguments = json!({ "groupId": group_id, "messageId": message_id, "answers": answers });
    let result = call(REPORT_GROUP_VERDICT_TOOL, arguments).await;
    outcome_of(result, |_| Some(()))
}

async fn call(name: &str, arguments: Value) -> anyhow::Result<Option<Value>> {
    #[cfg(test)]
    {
        let answer = testing::CALL.read().clone();
        if let Some(answer) = answer {
            return answer(name.to_string(), arguments).await;
        }
    }
    let url = CONFIG
        .nexus_mcp_url
        .clone()
        .filter(|url| !url.is_empty())
        .ok_or_else(|| anyhow::anyhow!("NEXUS_MCP_URL is not set"))?;
    call_mcp_tool(MCPConnectionConfig { url }, name, arguments).await
}

/// Reads the result of a call. `read` takes the answer out of the first line of its text.
fn outcome_of<T>(
    result: anyhow::Result<Option<Value>>,
    read: impl FnOnce(&Value) -> Option<T>,
) -> ToolOutcome<T> {
    let result = match result {
        Ok(Some(result)) => result,
        Ok(None) => return ToolOutcome::Missing,
        Err(error) => {
            return match refused_status(&error) {
                Some(status) => ToolOutcome::Refused(format!("HTTP {status}")),
                None => ToolOutcome::Failed(error),
            };
        }
    };
    let text = result["content"][0]["text"].as_str().unwrap_or_default();
    let line = text.lines().next().unwrap_or_default();
    let answer = serde_json::from_str::<Value>(line).unwrap_or_default();
    if result["isError"] == true {
        return match answer["error"].as_str() {
            Some(refusal) if REFUSALS.contains(&refusal) => {
                ToolOutcome::Refused(refusal.to_string())
            }
            _ => ToolOutcome::Failed(anyhow::anyhow!("the tool failed")),
        };
    }
    match read(&answer) {
        Some(answer) => ToolOutcome::Answered(answer),
        None => ToolOutcome::Failed(anyhow::anyhow!("the tool gave no answer that can be read")),
    }
}

/// The HTTP status of a call that is refused for good: any 4xx but those that a later call
/// may not get. An access that is missing now (401, 403) can be given later.
fn refused_status(error: &anyhow::Error) -> Option<u16> {
    let status = error
        .chain()
        .find_map(|cause| cause.downcast_ref::<MCPClientError>())?
        .status_code?;
    ((400..500).contains(&status) && ![401, 403, 408, 429].contains(&status)).then_some(status)
}

/// What tests set in place of the platform.
#[cfg(test)]
pub(crate) mod testing {
    use std::sync::Arc;

    use futures::future::BoxFuture;
    use parking_lot::RwLock;
    use serde_json::Value;

    /// Answers one call: the tool's name without a prefix, and its arguments.
    pub(crate) type Call = Arc<
        dyn Fn(String, Value) -> BoxFuture<'static, anyhow::Result<Option<Value>>> + Send + Sync,
    >;

    pub(crate) static CALL: RwLock<Option<Call>> = RwLock::new(None);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result(text: &str, is_error: bool) -> anyhow::Result<Option<Value>> {
        Ok(Some(json!({
            "content": [{ "type": "text", "text": text }],
            "isError": is_error,
        })))
    }

    fn seq(answer: &Value) -> Option<i64> {
        answer.get("seq")?.as_i64()
    }

    fn http(status: u16) -> anyhow::Result<Option<Value>> {
        Err(anyhow::Error::new(
            MCPClientError::new("refused").with_http(status, "http://platform/mcp", None),
        ))
    }

    #[test]
    fn reads_the_answer_from_the_first_line() {
        assert!(matches!(
            outcome_of(result("{\"seq\":13,\"duplicate\":false}\nmore", false), seq),
            ToolOutcome::Answered(13)
        ));
        assert!(matches!(
            outcome_of(result("stored", false), seq),
            ToolOutcome::Failed(_)
        ));
    }

    #[test]
    fn takes_each_named_refusal_and_a_4xx_as_final() {
        for refusal in REFUSALS {
            let text = json!({ "error": refusal }).to_string();
            assert!(matches!(
                outcome_of(result(&text, true), seq),
                ToolOutcome::Refused(reason) if reason == refusal
            ));
        }
        for status in [400, 404, 413] {
            assert!(
                matches!(outcome_of(http(status), seq), ToolOutcome::Refused(_)),
                "{status}"
            );
        }
    }

    #[test]
    fn tries_again_after_any_other_failure() {
        for status in [401, 403, 408, 429, 500, 502, 503] {
            assert!(
                matches!(outcome_of(http(status), seq), ToolOutcome::Failed(_)),
                "{status}"
            );
        }
        for text in ["The upstream timed out", "{\"error\":\"unavailable\"}"] {
            assert!(matches!(
                outcome_of(result(text, true), seq),
                ToolOutcome::Failed(_)
            ));
        }
        assert!(matches!(outcome_of(Ok(None), seq), ToolOutcome::Missing));
    }
}
