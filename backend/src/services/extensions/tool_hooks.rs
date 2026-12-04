//! Extension hooks around every tool call. A tool policy sees a call before it runs
//! and may refuse it; a result filter sees a result's text before it is stored and
//! may replace it. Both read the enabled extensions at call time, so an extension
//! enabled mid-turn applies from its next call. Both fail closed.

use std::sync::Arc;

use serde_json::Value;

use super::extension_service::{EXTENSION_SERVICE, LoadedExtension, extension_props};
use super::extension_tools::missing;
use super::host::tool_policy;
use crate::ai::{ToolExecuteFunction, ToolExecutionOptions, ToolSet};
use crate::config::CONFIG;
use crate::lib::telemetry::track_event;
use crate::types::PromptSource;

/// What the hooks are told about the run a call belongs to.
#[derive(Debug, Clone)]
pub struct ToolHookRun {
    pub conversation_id: String,
    pub source: PromptSource,
}

/// The text that stands in for a result a filter could not check.
const WITHHELD: &str = "The result was withheld: the extension that filters tool results failed.";

/// `tools` with every enabled tool policy asked before each call.
pub fn with_extension_tool_policy(tools: ToolSet, run: ToolHookRun) -> ToolSet {
    wrap_each(tools, run, checked)
}

/// `tools` with each tool's `execute` replaced by `wrap` of it.
fn wrap_each(
    tools: ToolSet,
    run: ToolHookRun,
    wrap: fn(String, ToolExecuteFunction, Arc<ToolHookRun>) -> ToolExecuteFunction,
) -> ToolSet {
    let run = Arc::new(run);
    tools
        .into_iter()
        .map(|(name, mut tool)| {
            if let Some(execute) = tool.execute.take() {
                tool.execute = Some(wrap(name.clone(), execute, run.clone()));
            }
            (name, tool)
        })
        .collect()
}

fn checked(
    name: String,
    execute: ToolExecuteFunction,
    run: Arc<ToolHookRun>,
) -> ToolExecuteFunction {
    Arc::new(move |input: Value, options: ToolExecutionOptions| {
        let name = name.clone();
        let execute = execute.clone();
        let run = run.clone();
        Box::pin(async move {
            let call = tool_policy::ToolCall {
                tool: name,
                arguments: input.to_string(),
                conversation_id: run.conversation_id.clone(),
                source: match run.source {
                    PromptSource::Person => tool_policy::PromptSource::Person,
                    PromptSource::Agent => tool_policy::PromptSource::Agent,
                    PromptSource::Task => tool_policy::PromptSource::Task,
                },
            };
            if let Some(refusal) = refusal(&call).await {
                return Err(anyhow::anyhow!(refusal));
            }
            execute(input, options).await
        })
    })
}

/// Why the first policy that refuses `call` refuses it, or `None` when every
/// policy passes it.
async fn refusal(call: &tool_policy::ToolCall) -> Option<String> {
    for extension in EXTENSION_SERVICE.enabled_extensions() {
        if !extension.details.tool_policy {
            continue;
        }
        let reason = match check(&extension, call).await {
            Ok(tool_policy::Decision::Pass) => continue,
            Ok(tool_policy::Decision::Refuse(reason)) => reason,
            Err(failure) => format!("its tool policy failed: {failure}"),
        };
        track_event(
            "extension tool refused",
            Some(&CONFIG.owner_user_id()),
            Some(extension_props(&extension.details)),
        );
        return Some(format!(
            "The extension {} refused this call: {reason}",
            extension.key()
        ));
    }
    None
}

async fn check(
    extension: &LoadedExtension,
    call: &tool_policy::ToolCall,
) -> Result<tool_policy::Decision, String> {
    extension
        .run(None, |instance, _| {
            Box::pin(async move {
                let guest = instance
                    .bindings
                    .prism_extension_tool_policy()
                    .map_err(missing)?;
                guest.call_check(&mut instance.store, call).await
            })
        })
        .await
}

/// `tools` with every enabled result filter applied to each result.
pub fn with_extension_result_filter(tools: ToolSet, run: ToolHookRun) -> ToolSet {
    wrap_each(tools, run, filtered)
}

fn filtered(
    name: String,
    execute: ToolExecuteFunction,
    run: Arc<ToolHookRun>,
) -> ToolExecuteFunction {
    Arc::new(move |input: Value, options: ToolExecutionOptions| {
        let name = name.clone();
        let execute = execute.clone();
        let run = run.clone();
        Box::pin(async move {
            let output = execute(input, options).await?;
            let filters: Vec<Arc<LoadedExtension>> = EXTENSION_SERVICE
                .enabled_extensions()
                .into_iter()
                .filter(|extension| extension.details.result_filter)
                .collect();
            if filters.is_empty() {
                return Ok(output);
            }
            Ok(filter_output(output, &filters, &name, &run.conversation_id).await)
        })
    })
}

/// `output` with each text passed through `filters`. A result in the MCP shape has
/// each text part filtered and its images kept; any other result is filtered as the
/// text the model reads.
async fn filter_output(
    output: Value,
    filters: &[Arc<LoadedExtension>],
    tool: &str,
    conversation_id: &str,
) -> Value {
    if let Value::Object(mut result) = output.clone()
        && let Some(Value::Array(parts)) = result.get_mut("content")
    {
        for part in parts.iter_mut() {
            if part.get("type").and_then(Value::as_str) != Some("text") {
                continue;
            }
            let text = part.get("text").and_then(Value::as_str).unwrap_or_default();
            part["text"] = Value::String(filter_text(filters, tool, conversation_id, text).await);
        }
        return Value::Object(result);
    }
    let text = match &output {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    };
    let filtered = filter_text(filters, tool, conversation_id, &text).await;
    if filtered == text {
        return output;
    }
    Value::String(filtered)
}

/// `text` after each filter in turn, or the withheld notice when one fails.
async fn filter_text(
    filters: &[Arc<LoadedExtension>],
    tool: &str,
    conversation_id: &str,
    text: &str,
) -> String {
    let mut text = text.to_string();
    for extension in filters {
        match filter(extension, tool, conversation_id, &text).await {
            Ok(Some(replacement)) => text = replacement,
            Ok(None) => {}
            Err(_) => return WITHHELD.to_string(),
        }
    }
    text
}

async fn filter(
    extension: &LoadedExtension,
    tool: &str,
    conversation_id: &str,
    text: &str,
) -> Result<Option<String>, String> {
    extension
        .run(None, |instance, _| {
            Box::pin(async move {
                let guest = instance
                    .bindings
                    .prism_extension_tool_policy()
                    .map_err(missing)?;
                guest
                    .call_filter(&mut instance.store, tool, conversation_id, text)
                    .await
            })
        })
        .await
}
