//! Whether a run of a task triggered by event did something outside the runtime,
//! so that running its items again could do it twice.

use super::mcp_tool_check;
use crate::types::ToolCallRecord;

/// Built-in tools that only read: the runtime's own state, the conversation's
/// attachments, the workspace's files or output, or a web page. A call to one does
/// nothing a second run would repeat. Every other built-in counts as an action:
/// `send_message`, `shell_exec` (a `curl` can post), the agent's config, the
/// meeting tools, the computer tools and the subagent `Task` among them.
const READ_ONLY_TOOLS: [&str; 15] = [
    "memory_search",
    "list_scheduled_tasks",
    "get_goal",
    "skill",
    "ui_reference",
    "list_message_targets",
    "view_file",
    "hydrate_attachment",
    "search_conversations",
    "web_fetch",
    "shell_read_file",
    "shell_stdout",
    "coding_agent_status",
    "read_meeting_chat",
    "meeting_status",
];

/// Whether the run's tool calls may have acted outside the runtime: any call to a
/// tool not known to only read. An MCP tool only reads when its server marks it
/// `readOnlyHint: true`, as for a check. A call that failed counts too, since a
/// tool can fail after it acted (a timeout after the post went out). A call a stop
/// ended before its tool ran (`not_run`) did nothing.
pub async fn acted_outside(calls: &[ToolCallRecord]) -> bool {
    for call in calls {
        if call.not_run || READ_ONLY_TOOLS.contains(&call.tool.as_str()) {
            continue;
        }
        if !mcp_tool_check::marked_read_only(&call.tool).await {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(tool: &str, success: bool) -> ToolCallRecord {
        ToolCallRecord {
            tool: tool.to_string(),
            input: "{}".to_string(),
            output: String::new(),
            success,
            timestamp: String::new(),
            rendered: false,
            truncated: None,
            not_run: false,
        }
    }

    #[tokio::test]
    async fn reads_alone_are_no_action() {
        assert!(!acted_outside(&[]).await);
        assert!(
            !acted_outside(&[
                call("web_fetch", true),
                call("search_conversations", true),
                call("memory_search", false),
            ])
            .await
        );
    }

    #[tokio::test]
    async fn a_post_a_command_or_an_unmarked_mcp_tool_is_an_action() {
        assert!(acted_outside(&[call("web_fetch", true), call("send_message", true)]).await);
        assert!(acted_outside(&[call("shell_exec", true)]).await);
        assert!(acted_outside(&[call("shell_exec", false)]).await);
        assert!(acted_outside(&[call("github__create_comment", true)]).await);
    }

    /// A send a stop ended before it ran did nothing, so the run's items can run again.
    #[tokio::test]
    async fn a_call_stopped_before_its_tool_ran_is_no_action() {
        let stopped = ToolCallRecord {
            not_run: true,
            ..call("send_message", false)
        };
        assert!(!acted_outside(&[call("web_fetch", true), stopped.clone()]).await);
        assert!(acted_outside(&[stopped, call("send_message", false)]).await);
    }
}
