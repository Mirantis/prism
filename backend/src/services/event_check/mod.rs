//! The check of a task triggered by event: a command or an MCP tool call that
//! lists the current items, each a JSON object with an `id`. The runtime runs it
//! with no model call, and the task's instruction runs only for ids it has not
//! seen (`seen_items`).

pub mod check_timing;
pub mod command_check;
pub mod items;
pub mod jq_filter;
pub mod mcp_tool_check;
pub mod outside_actions;
pub mod seen_items;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

pub use items::CheckItem;

/// `cron_tasks.trigger` of a task that runs on a schedule.
pub const SCHEDULED_TRIGGER: &str = "scheduled";
/// `cron_tasks.trigger` of a task triggered by event.
pub const EVENT_TRIGGER: &str = "event";

/// A check as the agent gives it: a command, or an MCP tool by the name in its
/// tool list with the tool's arguments and a jq expression.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CheckInput {
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub mcp_tool: Option<String>,
    #[serde(default)]
    pub arguments: Option<Value>,
    #[serde(default)]
    pub jq: Option<String>,
}

/// How a task triggered by event lists its items, as `cron_tasks.eventCheck` stores it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum EventCheck {
    /// A shell command that prints one item per line.
    #[serde(rename_all = "camelCase")]
    Command { command: String },
    /// A call to a read-only MCP tool, whose JSON result `jq` turns into items.
    #[serde(rename_all = "camelCase")]
    McpTool {
        /// `platform`, or `<plugin id>/<server name>`.
        server: String,
        /// The tool's name as its server gives it.
        tool: String,
        arguments: Value,
        jq: String,
    },
}

impl EventCheck {
    /// The check `input` describes, or why it cannot be one.
    pub async fn from_input(input: CheckInput) -> Result<EventCheck, String> {
        let present = |value: &Option<String>| {
            value
                .as_deref()
                .map(crate::support::js::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
        };
        match (present(&input.command), present(&input.mcp_tool)) {
            (Some(command), None) => {
                if input.arguments.is_some() || input.jq.is_some() {
                    return Err("arguments and jq go with mcpTool, not with command".to_string());
                }
                Ok(EventCheck::Command { command })
            }
            (None, Some(name)) => {
                let jq = present(&input.jq).ok_or("An mcpTool check needs jq")?;
                jq_filter::compiles(&jq)?;
                let found = mcp_tool_check::resolve(&name)
                    .await
                    .ok_or_else(|| format!("No MCP tool is named \"{name}\""))?;
                mcp_tool_check::check_allowed(&found.server, &found.tool).await?;
                Ok(EventCheck::McpTool {
                    server: found.server,
                    tool: found.tool,
                    arguments: input
                        .arguments
                        .unwrap_or_else(|| Value::Object(Default::default())),
                    jq,
                })
            }
            _ => Err("A check is a command or an mcpTool, one of the two".to_string()),
        }
    }

    /// `command` or `mcp_tool`, for telemetry.
    pub fn kind(&self) -> &'static str {
        match self {
            EventCheck::Command { .. } => "command",
            EventCheck::McpTool { .. } => "mcp_tool",
        }
    }

    /// The stored check; `None` for a row without one.
    pub fn from_stored(stored: Option<&str>) -> Option<EventCheck> {
        serde_json::from_str(stored?).ok()
    }

    pub fn stored(&self) -> String {
        serde_json::to_string(self).expect("an event check serializes")
    }

    /// Run the check once. The error is the reason it failed, for the agent and the user.
    pub async fn run(&self, abort: Option<CancellationToken>) -> Result<Vec<CheckItem>, String> {
        match self {
            EventCheck::Command { command } => command_check::run(command, abort).await,
            EventCheck::McpTool {
                server,
                tool,
                arguments,
                jq,
            } => mcp_tool_check::run(server, tool, arguments, jq, abort).await,
        }
    }
}
