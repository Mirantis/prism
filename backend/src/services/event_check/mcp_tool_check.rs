//! An MCP tool check: a call to one of the agent's read-only MCP tools, with fixed
//! arguments, whose JSON result a jq expression turns into items.
//!
//! A server is `platform` for the platform's endpoint, or `<plugin id>/<server name>`
//! for a server an installed plugin declares.

use std::time::Duration;

use serde_json::Value;
use tokio_util::sync::CancellationToken;

use super::items::{CheckItem, items_from_values};
use super::jq_filter::run_jq;
use crate::ai::{Tool, ToolExecutionOptions, ToolSet};
use crate::config::CONFIG;
use crate::lib::mcp_client::{MCPConnectionConfig, get_mcp_tools};
use crate::lib::tool_names::to_model_tool_name;
use crate::services::plugin_mcp_service::{PLUGIN_MCP_SERVICE, qualify_tool_name};

const PLATFORM_SERVER: &str = "platform";

/// How long one call of a tool may take.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(60);

/// The tool gave no answer within its time limit.
#[derive(Debug)]
pub struct CallTimedOut(Duration);

impl std::fmt::Display for CallTimedOut {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "The tool did not answer within {} seconds",
            self.0.as_secs()
        )
    }
}

impl std::error::Error for CallTimedOut {}

/// An MCP tool found by the name the agent knows it by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpToolRef {
    pub server: String,
    pub tool: String,
}

async fn platform_tools() -> ToolSet {
    match CONFIG
        .nexus_mcp_url
        .as_deref()
        .filter(|url| !url.is_empty())
    {
        Some(url) => {
            get_mcp_tools(MCPConnectionConfig {
                url: url.to_string(),
            })
            .await
        }
        None => ToolSet::new(),
    }
}

/// The tool's name as its server gives it.
fn server_tool_name(name: &str, tool: &Tool) -> String {
    tool.metadata
        .as_ref()
        .and_then(|metadata| metadata.get("toolName"))
        .and_then(Value::as_str)
        .unwrap_or(name)
        .to_string()
}

/// The MCP tool the agent calls `name` in its tool list.
pub async fn resolve(name: &str) -> Option<McpToolRef> {
    resolve_tool(name).await.map(|(found, _, _)| found)
}

/// Whether `name` names the platform tool at `key`: by the key itself or by the
/// name a turn shows the model for it.
fn names_platform_tool(key: &str, name: &str) -> bool {
    key == name || to_model_tool_name(key) == name
}

/// [`resolve`], with the name a turn shows the model for the tool (the name its
/// extension hooks know it by) and the tool, from one listing of the tools.
pub async fn resolve_tool(name: &str) -> Option<(McpToolRef, String, Tool)> {
    for (key, tool) in platform_tools().await {
        if names_platform_tool(&key, name) {
            let found = McpToolRef {
                server: PLATFORM_SERVER.to_string(),
                tool: server_tool_name(&key, &tool),
            };
            return Some((found, to_model_tool_name(&key), tool));
        }
    }
    let plugin_tools = PLUGIN_MCP_SERVICE.get_tools().await;
    let (key, tool) = plugin_tools.iter().find(|(key, _)| key.as_str() == name)?;
    let tool_name = server_tool_name(key, tool);
    PLUGIN_MCP_SERVICE
        .configured_servers()
        .into_iter()
        .find(|configured| {
            qualify_tool_name(&configured.plugin_id, configured.server.name(), &tool_name) == *key
        })
        .map(|configured| {
            let found = McpToolRef {
                server: format!("{}/{}", configured.plugin_id, configured.server.name()),
                tool: tool_name,
            };
            // A plugin tool's key is already the name the model is shown.
            (found, key.clone(), tool.clone())
        })
}

/// The tool `server` serves as `tool`, if it is connected now.
async fn find(server: &str, tool: &str) -> Option<Tool> {
    if server == PLATFORM_SERVER {
        return platform_tools().await.get(tool).cloned();
    }
    let (plugin_id, server_name) = server.split_once('/')?;
    PLUGIN_MCP_SERVICE
        .get_tools()
        .await
        .get(&qualify_tool_name(plugin_id, server_name, tool))
        .cloned()
}

/// Why the tool may not be a check: its server does not mark it read-only. The MCP
/// spec's defaults, `readOnlyHint: false` and `destructiveHint: true`, apply to a
/// tool with no annotations, so only an explicit `readOnlyHint: true` passes. The
/// trade: a server that sends no hints offers no checks, and a command check
/// (which `schedule_task`'s risk gate reviews) takes their place.
pub fn refusal(tool: &Tool) -> Option<String> {
    let read_only = tool
        .metadata
        .as_ref()
        .and_then(|metadata| metadata.get("annotations"))
        .and_then(|annotations| annotations.get("readOnlyHint"))
        .and_then(Value::as_bool)
        == Some(true);
    (!read_only).then(|| {
        "Its server does not mark this tool read-only (readOnlyHint), so it cannot be a check. Use a tool marked read-only, or a command check.".to_string()
    })
}

/// Whether the tool may be a check: it is connected and its server marks it read-only.
pub async fn check_allowed(server: &str, tool: &str) -> Result<(), String> {
    let found = find(server, tool)
        .await
        .ok_or_else(|| not_available(server, tool))?;
    match refusal(&found) {
        Some(refusal) => Err(refusal),
        None => Ok(()),
    }
}

/// Whether the agent's tool `name` is an MCP tool its server marks read-only.
pub async fn marked_read_only(name: &str) -> bool {
    match resolve(name).await {
        Some(found) => check_allowed(&found.server, &found.tool).await.is_ok(),
        None => false,
    }
}

fn not_available(server: &str, tool: &str) -> String {
    format!("The MCP tool \"{tool}\" of \"{server}\" is not available")
}

/// The JSON a tool result holds: its `structuredContent`, else its text content
/// parsed. `Err(None)` is a result with text that is not JSON.
fn result_value(result: &Value) -> Result<Value, Option<String>> {
    if result.get("isError").and_then(Value::as_bool) == Some(true) {
        let text = text_content(result);
        return Err(Some(format!(
            "The tool returned an error: {}",
            crate::support::js::slice16(&text, 0, 500)
        )));
    }
    if let Some(structured) = result.get("structuredContent").filter(|v| !v.is_null()) {
        return Ok(structured.clone());
    }
    serde_json::from_str(&text_content(result)).map_err(|_| None)
}

/// [`result_value`] for a check, which a jq expression reads.
fn result_json(result: &Value) -> Result<Value, String> {
    result_value(result).map_err(|error| {
        error.unwrap_or_else(|| {
            "The tool's result is not JSON, so a jq expression cannot read it. Use a command check instead."
                .to_string()
        })
    })
}

/// [`result_value`] for a script, which reads text as well: the text of a result
/// that is not JSON.
pub fn result_or_text(result: &Value) -> Result<Value, String> {
    match result_value(result) {
        Ok(value) => Ok(value),
        Err(Some(error)) => Err(error),
        Err(None) => Ok(Value::String(text_content(result))),
    }
}

fn text_content(result: &Value) -> String {
    result
        .get("content")
        .and_then(Value::as_array)
        .map(|parts| {
            parts
                .iter()
                .filter(|part| part.get("type").and_then(Value::as_str) == Some("text"))
                .filter_map(|part| part.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("")
        })
        .unwrap_or_default()
}

/// The id of a tool call the runtime makes itself, outside a model's turn.
pub fn runtime_call_id() -> String {
    format!("runtime-call-{}", uuid::Uuid::new_v4())
}

/// Call `found`, the tool `server` serves as `tool`, once within `CALL_TIMEOUT`, and
/// answer its raw result.
pub async fn call(
    found: &Tool,
    server: &str,
    tool: &str,
    arguments: Value,
    abort: Option<CancellationToken>,
) -> Result<Value, String> {
    let execute = found
        .execute
        .clone()
        .ok_or_else(|| not_available(server, tool))?;
    let call = execute(
        arguments,
        ToolExecutionOptions {
            tool_call_id: runtime_call_id(),
            abort_signal: abort,
            ..ToolExecutionOptions::default()
        },
    );
    answer(within(CALL_TIMEOUT, call).await)
}

/// `call`'s result, or `CallTimedOut` once `limit` has passed.
pub async fn within(
    limit: Duration,
    call: impl Future<Output = anyhow::Result<Value>>,
) -> anyhow::Result<Value> {
    tokio::time::timeout(limit, call)
        .await
        .unwrap_or_else(|_| Err(CallTimedOut(limit).into()))
}

/// A call's raw result, or why it gave none.
pub fn answer(result: anyhow::Result<Value>) -> Result<Value, String> {
    result.map_err(|err| match err.downcast_ref::<CallTimedOut>() {
        Some(timed_out) => timed_out.to_string(),
        None => format!("The tool call failed: {err}"),
    })
}

/// Call the tool once and run `jq` on its result.
pub async fn run(
    server: &str,
    tool: &str,
    arguments: &Value,
    jq: &str,
    abort: Option<CancellationToken>,
) -> Result<Vec<CheckItem>, String> {
    let found = find(server, tool)
        .await
        .ok_or_else(|| not_available(server, tool))?;
    if let Some(refusal) = refusal(&found) {
        return Err(refusal);
    }
    let result = call(&found, server, tool, arguments.clone(), abort).await?;
    let json = result_json(&result)?;
    items_from_values(run_jq(jq, &json).await?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A platform key too long for a model is shortened in a turn. A script can name
    /// the tool by either form, and both lead to the one name its hooks know.
    #[test]
    fn a_platform_tool_is_named_by_its_key_or_its_model_name() {
        let key =
            "0f8fad5b-d9cb-469f-a165-70867728950e__connector__list_open_issues_for_repository";
        let model_name = to_model_tool_name(key);
        assert_ne!(model_name, key);
        assert!(names_platform_tool(key, key));
        assert!(names_platform_tool(key, &model_name));
        assert!(!names_platform_tool(key, "list_open_issues_for_repository"));
    }

    #[test]
    fn reads_structured_content_before_text() {
        let result = json!({
            "content": [{ "type": "text", "text": "not json" }],
            "structuredContent": { "items": [] }
        });
        assert_eq!(result_json(&result).unwrap(), json!({ "items": [] }));
        let text = json!({ "content": [{ "type": "text", "text": "[{\"id\": 1}]" }] });
        assert_eq!(result_json(&text).unwrap(), json!([{ "id": 1 }]));
    }

    #[test]
    fn an_error_result_or_text_that_is_not_json_fails() {
        let error =
            json!({ "isError": true, "content": [{ "type": "text", "text": "rate limited" }] });
        assert_eq!(
            result_json(&error).unwrap_err(),
            "The tool returned an error: rate limited"
        );
        let markdown = json!({ "content": [{ "type": "text", "text": "# Pull requests" }] });
        assert!(result_json(&markdown).unwrap_err().contains("not JSON"));
    }

    #[test]
    fn accepts_only_a_tool_its_server_marks_read_only() {
        let with = |annotations: Value| Tool {
            metadata: Some(
                json!({ "annotations": annotations })
                    .as_object()
                    .unwrap()
                    .clone(),
            ),
            ..Tool::default()
        };
        assert!(refusal(&with(json!({ "readOnlyHint": false }))).is_some());
        assert!(refusal(&with(json!({ "destructiveHint": true }))).is_some());
        assert!(refusal(&with(json!({ "readOnlyHint": true }))).is_none());
        assert!(refusal(&with(json!({ "title": "List" }))).is_some());
        assert!(refusal(&Tool::default()).is_some());
    }
}
