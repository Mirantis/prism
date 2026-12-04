//! The tools enabled extensions declare, as tools the model calls. A tool is named
//! `ext__<extension>__<tool>` and returns the MCP result shape, so its images reach
//! the model as files and the tool search defers it like an MCP tool.

use std::sync::Arc;
use std::time::Instant;

use base64::Engine;
use serde_json::{Value, json};

use super::extension_service::{EXTENSION_SERVICE, LoadedExtension, extension_props};
use super::host::tools;
use crate::ai::mcp::mcp_to_model_output;
use crate::ai::{Tool, ToolSet, dynamic_tool, execute_fn, json_schema, to_model_output_fn};
use crate::config::CONFIG;
use crate::lib::telemetry::track_event;
use crate::log_warn;
use crate::services::task_notification_service::TaskNotificationTarget;

/// The prefix of every extension tool's name.
pub const EXTENSION_TOOL_PREFIX: &str = "ext__";

/// The model's name for `tool` of the extension keyed `key`. A development key's
/// `:` is not a name character.
pub fn extension_tool_name(key: &str, tool: &str) -> String {
    format!("{EXTENSION_TOOL_PREFIX}{}__{tool}", key.replace(':', "-"))
}

/// The tools of every enabled extension, in claim order and then in the order each
/// extension declares them, so the tools block is the same from turn to turn.
/// `conversation` is the conversation the calls run in, when the run has one. Two
/// keys can give the same name (`dev:x` and `dev-x`); the extension that claims it
/// first keeps it, and the log names the tool left out.
pub fn extension_tools(conversation: Option<TaskNotificationTarget>) -> ToolSet {
    let mut tools = ToolSet::new();
    for extension in EXTENSION_SERVICE.enabled_extensions() {
        for declared in &extension.details.tools {
            let name = extension_tool_name(extension.key(), &declared.name);
            if tools.contains_key(&name) {
                log_warn!(
                    "[Extensions] the tool {} of {} is left out: another extension's tool has the name {name}",
                    declared.name,
                    extension.key()
                );
                continue;
            }
            let tool = model_tool(
                extension.clone(),
                declared.name.clone(),
                declared.description.clone(),
                declared.parameters.clone(),
                conversation.clone(),
            );
            tools.insert(name, tool);
        }
    }
    tools
}

fn model_tool(
    extension: Arc<LoadedExtension>,
    tool: String,
    description: String,
    parameters: Value,
    conversation: Option<TaskNotificationTarget>,
) -> Tool {
    let execute = execute_fn(move |input: Value, options| {
        let extension = extension.clone();
        let tool = tool.clone();
        let conversation = conversation.clone();
        async move {
            // A disable, an uninstall or an update during the turn ends this tool.
            let current = EXTENSION_SERVICE
                .enabled_extensions()
                .into_iter()
                .any(|enabled| Arc::ptr_eq(&enabled, &extension));
            if !current {
                anyhow::bail!(
                    "The extension {} was disabled, removed or updated; this tool is no longer available.",
                    extension.key()
                );
            }
            let context = tools::CallContext {
                conversation_id: conversation
                    .as_ref()
                    .map(|target| target.thread_id.clone())
                    .unwrap_or_default(),
                call_id: options.tool_call_id.clone(),
            };
            let result = call_tool(&extension, &tool, input.to_string(), context, conversation)
                .await
                .map_err(anyhow::Error::msg)?;
            Ok(mcp_result(result))
        }
    });
    dynamic_tool(Tool {
        description: Some(description),
        input_schema: json_schema(parameters),
        execute: Some(execute),
        to_model_output: Some(to_model_output_fn(|options| async move {
            Ok(mcp_to_model_output(&options.output))
        })),
        ..Tool::default()
    })
}

/// The result in the MCP shape: the text, then each image.
fn mcp_result(result: tools::ToolResult) -> Value {
    let mut content = vec![json!({ "type": "text", "text": result.text })];
    content.extend(result.images.into_iter().map(|image| {
        json!({
            "type": "image",
            "data": base64::engine::general_purpose::STANDARD.encode(&image.data),
            "mimeType": image.media_type,
        })
    }));
    json!({ "content": content })
}

/// Runs `tool` in a fresh instance of `extension`, within the call deadline.
async fn call_tool(
    extension: &LoadedExtension,
    tool: &str,
    arguments: String,
    context: tools::CallContext,
    conversation: Option<TaskNotificationTarget>,
) -> Result<tools::ToolResult, String> {
    let started = Instant::now();
    let result = run_tool(extension, tool, &arguments, &context, conversation).await;
    let mut props = extension_props(&extension.details);
    let status = if result.is_ok() { "success" } else { "error" };
    props.insert("tool.status".into(), status.into());
    props.insert(
        "tool.elapsed_ms".into(),
        started.elapsed().as_millis().to_string(),
    );
    track_event(
        "extension tool run",
        Some(&CONFIG.owner_user_id()),
        Some(props),
    );
    result
}

async fn run_tool(
    extension: &LoadedExtension,
    tool: &str,
    arguments: &str,
    context: &tools::CallContext,
    conversation: Option<TaskNotificationTarget>,
) -> Result<tools::ToolResult, String> {
    let called = extension
        .run(conversation, |instance, _| {
            Box::pin(async move {
                let guest = instance.bindings.prism_extension_tools().map_err(missing)?;
                guest
                    .call_call(&mut instance.store, tool, arguments, context)
                    .await
            })
        })
        .await?;
    called.map_err(|err| err.message)
}

/// An export the details declare that the component lacks, as a failed call.
pub fn missing(err: anyhow::Error) -> wasmtime::Error {
    wasmtime::format_err!("{err:#}")
}
