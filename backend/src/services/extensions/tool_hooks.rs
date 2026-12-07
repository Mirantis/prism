//! Extension hooks around every tool call, in text chat and in voice. A tool policy
//! sees a call before it runs and may refuse it; a result filter sees each text of a
//! result, its error included, before it is stored and may replace it. Both read the
//! enabled extensions at call time, so an extension enabled mid-turn applies from its
//! next call. Both fail closed.

use std::sync::Arc;

use serde_json::Value;

use super::extension_service::{EXTENSION_SERVICE, LoadedExtension, extension_props};
use super::extension_tools::missing;
use super::host::tool_policy;
use crate::ai::{Tool, ToolExecuteFunction, ToolExecutionOptions, ToolSet};
use crate::config::CONFIG;
use crate::lib::telemetry::track_event;
use crate::types::PromptSource;

/// What the hooks are told about the run a call belongs to.
#[derive(Debug, Clone)]
pub struct ToolHookRun {
    pub conversation_id: String,
    pub source: PromptSource,
}

/// The error that stands in for a result a filter could not check.
const WITHHELD: &str = "The result was withheld: the extension that filters tool results failed.";

/// `tools` with both hooks: the tool policies before each call, and the result
/// filters on each result.
pub fn with_extension_hooks(tools: ToolSet, run: ToolHookRun) -> ToolSet {
    with_extension_tool_policy(with_extension_result_filter(tools, run.clone()), run)
}

/// `execute`, as the tool `name`, with both hooks: for a call made outside a turn's
/// tool set, such as a workflow's code step calling a tool or running a command.
pub fn with_extension_hooks_on(
    name: &str,
    execute: ToolExecuteFunction,
    run: ToolHookRun,
) -> ToolExecuteFunction {
    let mut tools = ToolSet::new();
    tools.insert(
        name.to_string(),
        Tool {
            execute: Some(execute),
            ..Tool::default()
        },
    );
    with_extension_hooks(tools, run)
        .swap_remove(name)
        .and_then(|tool| tool.execute)
        .expect("the hooks keep the tool's execute")
}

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
            let result = execute(input, options).await;
            let filters: Vec<Arc<LoadedExtension>> = EXTENSION_SERVICE
                .enabled_extensions()
                .into_iter()
                .filter(|extension| extension.details.result_filter)
                .collect();
            if filters.is_empty() {
                return result;
            }
            let filter = Filter {
                filters: &filters,
                tool: &name,
                conversation_id: &run.conversation_id,
            };
            let filtered = match result {
                Ok(output) => filter.output(output).await.map(Ok),
                Err(err) => filter.error(err).await.map(Err),
            };
            filtered.unwrap_or_else(|Withheld| Err(anyhow::anyhow!(WITHHELD)))
        })
    })
}

/// A filter failed, so the result is withheld.
struct Withheld;

/// The enabled result filters, for one call of `tool`.
struct Filter<'a> {
    filters: &'a [Arc<LoadedExtension>],
    tool: &'a str,
    conversation_id: &'a str,
}

impl Filter<'_> {
    /// `output` with each text the model reads filtered, in the same shape. A result
    /// in the MCP shape has each part filtered, images excepted, and its
    /// `structuredContent` too.
    async fn output(&self, output: Value) -> Result<Value, Withheld> {
        let mut result = match output {
            Value::String(text) => return Ok(Value::String(self.text(&text).await?)),
            Value::Object(result) if result.get("content").is_some_and(Value::is_array) => result,
            other => return self.json(other).await,
        };
        if let Some(Value::Array(parts)) = result.get_mut("content") {
            for part in parts.iter_mut() {
                match part.get("type").and_then(Value::as_str) {
                    Some("image") => {}
                    Some("text") => {
                        let text = part.get("text").and_then(Value::as_str).unwrap_or_default();
                        part["text"] = Value::String(self.text(text).await?);
                    }
                    _ => *part = self.json(part.take()).await?,
                }
            }
        }
        if let Some(structured) = result.get_mut("structuredContent") {
            *structured = self.json(structured.take()).await?;
        }
        Ok(Value::Object(result))
    }

    /// `err` with its message filtered; the same error when no filter changed it.
    async fn error(&self, err: anyhow::Error) -> Result<anyhow::Error, Withheld> {
        let message = err.to_string();
        let filtered = self.text(&message).await?;
        if filtered == message {
            return Ok(err);
        }
        Ok(anyhow::anyhow!(filtered))
    }

    /// `value` filtered as its JSON text, and read back. A replacement that is no
    /// longer JSON stays as the text.
    async fn json(&self, value: Value) -> Result<Value, Withheld> {
        let text = value.to_string();
        let filtered = self.text(&text).await?;
        if filtered == text {
            return Ok(value);
        }
        Ok(serde_json::from_str(&filtered).unwrap_or(Value::String(filtered)))
    }

    /// `text` after each filter in turn.
    async fn text(&self, text: &str) -> Result<String, Withheld> {
        let mut text = text.to_string();
        for extension in self.filters {
            match filter(extension, self.tool, self.conversation_id, &text).await {
                Ok(Some(replacement)) => text = replacement,
                Ok(None) => {}
                Err(_) => return Err(Withheld),
            }
        }
        Ok(text)
    }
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
