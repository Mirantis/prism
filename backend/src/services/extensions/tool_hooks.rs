//! Extension hooks around every tool call, in text chat and in voice. Before a call,
//! a tool policy or a `before-tool` hook may refuse it. After it, every result filter
//! sees each text of the result, its error included, and may replace it. Then each
//! `after-tool` hook sees the filtered result and may replace it or add context to it.
//! Both run before the result is stored. The checks read the enabled extensions when
//! the call starts, and the result hooks read them when the result arrives. Both fail
//! closed.

use std::sync::Arc;

use futures::future::join_all;
use serde_json::{Value, json};

use super::details::Hook;
use super::extension_service::{EXTENSION_SERVICE, LoadedExtension, extension_props};
use super::extension_tools::missing;
use super::hooks::{bounded, hook_source};
use super::host::{hooks, tool_policy};
use super::tool_profiles::{ProfileName, profile_of, profile_result};
use crate::ai::{JsonObject, Tool, ToolExecuteFunction, ToolExecutionOptions, ToolSet};
use crate::config::CONFIG;
use crate::lib::telemetry::track_event;
use crate::log_warn;
use crate::prompts::task_notification_prompt::render_extension_context;
use crate::support::js::stringify;
use crate::types::PromptSource;

/// What the hooks are told about the run a call belongs to.
#[derive(Debug, Clone)]
pub struct ToolHookRun {
    pub conversation_id: String,
    pub source: PromptSource,
    /// The root the run's file tools resolve a relative path from.
    pub workspace_root: Option<String>,
}

/// The error that stands in for a result a filter or hook could not check.
const WITHHELD: &str = "The result was withheld: the extension that filters tool results failed.";

/// `tools` with both hooks: the checks before each call, and the result hooks on
/// each result.
pub fn with_extension_hooks(tools: ToolSet, run: ToolHookRun) -> ToolSet {
    with_extension_tool_policy(with_extension_result_filter(tools, run.clone()), run)
}

/// `tool`, as `name`, with both hooks, for a call whose result goes to code, not to
/// the model: a workflow's code step calling a tool, running a command or posting.
/// The `after-tool` hooks still see the result and may replace it. The context they
/// add is left out, because no model reads it.
pub fn with_extension_hooks_on(name: &str, tool: Tool, run: ToolHookRun) -> Tool {
    let mut tools = ToolSet::new();
    tools.insert(name.to_string(), tool);
    let tools = wrap_each(tools, &run, Reader::Code, filtered);
    wrap_each(tools, &run, Reader::Code, checked)
        .swap_remove(name)
        .expect("the hooks keep the tool")
}

/// `tools` with every enabled tool policy and `before-tool` hook asked before each
/// call.
pub fn with_extension_tool_policy(tools: ToolSet, run: ToolHookRun) -> ToolSet {
    wrap_each(tools, &run, Reader::Model, checked)
}

/// `tools` with every enabled result filter and `after-tool` hook applied to each
/// result.
pub fn with_extension_result_filter(tools: ToolSet, run: ToolHookRun) -> ToolSet {
    wrap_each(tools, &run, Reader::Model, filtered)
}

/// Who reads a call's result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reader {
    Model,
    Code,
}

/// The tool a wrapper wraps, and the run its calls belong to.
struct Site {
    name: String,
    /// The tool's metadata, which names an MCP tool as its server does and the
    /// profile of a built-in tool's calls.
    metadata: Option<JsonObject>,
    run: ToolHookRun,
    reader: Reader,
}

impl Site {
    fn policy_call(&self, input: &Value) -> tool_policy::ToolCall {
        tool_policy::ToolCall {
            tool: self.name.clone(),
            arguments: input.to_string(),
            conversation_id: self.run.conversation_id.clone(),
            source: match self.run.source {
                PromptSource::Person => tool_policy::PromptSource::Person,
                PromptSource::Agent => tool_policy::PromptSource::Agent,
                PromptSource::Task => tool_policy::PromptSource::Task,
            },
        }
    }

    /// The call as the hooks see it, with the name of its profile.
    fn hook_call(&self, input: &Value, call_id: &str) -> (hooks::ToolCall, Option<ProfileName>) {
        let profile = profile_of(
            self.metadata.as_ref(),
            input,
            self.run.workspace_root.as_deref(),
        );
        let call = hooks::ToolCall {
            call_id: call_id.to_string(),
            tool: self.name.clone(),
            arguments: input.to_string(),
            conversation_id: self.run.conversation_id.clone(),
            source: hook_source(self.run.source),
            profile: profile.as_ref().map(|profile| hooks::ToolProfile {
                name: profile.name.as_str().to_string(),
                input: profile.input.to_string(),
                result: None,
            }),
        };
        (call, profile.map(|profile| profile.name))
    }
}

/// `tools` with each tool's `execute` replaced by `wrap` of it.
fn wrap_each(
    tools: ToolSet,
    run: &ToolHookRun,
    reader: Reader,
    wrap: fn(Arc<Site>, ToolExecuteFunction) -> ToolExecuteFunction,
) -> ToolSet {
    tools
        .into_iter()
        .map(|(name, mut tool)| {
            if let Some(execute) = tool.execute.take() {
                let site = Site {
                    name: name.clone(),
                    metadata: tool.metadata.clone(),
                    run: run.clone(),
                    reader,
                };
                tool.execute = Some(wrap(Arc::new(site), execute));
            }
            (name, tool)
        })
        .collect()
}

fn checked(site: Arc<Site>, execute: ToolExecuteFunction) -> ToolExecuteFunction {
    Arc::new(move |input: Value, options: ToolExecutionOptions| {
        let site = site.clone();
        let execute = execute.clone();
        Box::pin(async move {
            if let Some(refusal) = refusal(&site, &input, &options.tool_call_id).await {
                return Err(anyhow::anyhow!(refusal));
            }
            execute(input, options).await
        })
    })
}

/// Why the first extension that refuses the call refuses it, or `None` when every
/// one passes it. The extensions are asked at the same time.
async fn refusal(site: &Site, input: &Value, call_id: &str) -> Option<String> {
    let extensions: Vec<Arc<LoadedExtension>> = EXTENSION_SERVICE
        .enabled_extensions()
        .into_iter()
        .filter(|extension| {
            extension.details.tool_policy || extension.details.declares(Hook::BeforeTool)
        })
        .collect();
    if extensions.is_empty() {
        return None;
    }
    let policy_call = site.policy_call(input);
    let (hook_call, _) = site.hook_call(input, call_id);
    let answers = join_all(
        extensions
            .iter()
            .map(|extension| decide(extension, &policy_call, &hook_call)),
    )
    .await;
    let (extension, reason) = extensions
        .iter()
        .zip(answers)
        .find_map(|(extension, reason)| Some((extension, reason?)))?;
    track_event(
        "extension tool refused",
        Some(&CONFIG.owner_user_id()),
        Some(extension_props(&extension.details)),
    );
    Some(format!(
        "The extension {} refused this call: {reason}",
        extension.key()
    ))
}

/// Why `extension` refuses the call, through its tool policy or its `before-tool`
/// hook, or `None` when it passes it.
async fn decide(
    extension: &LoadedExtension,
    policy_call: &tool_policy::ToolCall,
    hook_call: &hooks::ToolCall,
) -> Option<String> {
    if extension.details.tool_policy {
        let check = extension
            .run(None, |instance, _| {
                Box::pin(async move {
                    let guest = instance
                        .bindings
                        .prism_extension_tool_policy()
                        .map_err(missing)?;
                    guest.call_check(&mut instance.store, policy_call).await
                })
            })
            .await;
        match check {
            Ok(tool_policy::Decision::Pass) => {}
            Ok(tool_policy::Decision::Refuse(reason)) => return Some(reason),
            Err(failure) => return Some(format!("its tool policy failed: {failure}")),
        }
    }
    if !extension.details.declares(Hook::BeforeTool) {
        return None;
    }
    let decision = extension
        .run(None, |instance, _| {
            Box::pin(async move {
                let guest = instance.bindings.prism_extension_hooks().map_err(missing)?;
                guest.call_before_tool(&mut instance.store, hook_call).await
            })
        })
        .await;
    match decision {
        Ok(hooks::ToolDecision::Pass) => None,
        Ok(hooks::ToolDecision::Refuse(reason)) => Some(reason),
        Err(failure) => Some(format!("its before-tool hook failed: {failure}")),
    }
}

fn filtered(site: Arc<Site>, execute: ToolExecuteFunction) -> ToolExecuteFunction {
    Arc::new(move |input: Value, options: ToolExecutionOptions| {
        let site = site.clone();
        let execute = execute.clone();
        Box::pin(async move {
            let (arguments, call_id) = (input.clone(), options.tool_call_id.clone());
            let result = execute(input, options).await;
            let extensions: Vec<Arc<LoadedExtension>> = EXTENSION_SERVICE
                .enabled_extensions()
                .into_iter()
                .filter(|extension| {
                    extension.details.result_filter || extension.details.declares(Hook::AfterTool)
                })
                .collect();
            if extensions.is_empty() {
                return result;
            }
            after(&site, &extensions, &arguments, &call_id, result)
                .await
                .unwrap_or_else(|Withheld| Err(anyhow::anyhow!(WITHHELD)))
        })
    })
}

/// A filter or hook failed, so the result is withheld.
struct Withheld;

/// Logs why `hook` of `extension` failed on a result, which is then withheld.
fn withheld(extension: &LoadedExtension, hook: &str, failure: impl std::fmt::Display) -> Withheld {
    log_warn!(
        "[Extensions] The {} of {} failed, so the tool result was withheld: {}",
        hook,
        extension.key(),
        failure
    );
    Withheld
}

/// `result` after every result filter of `extensions`, then after each `after-tool`
/// hook in list order, so no hook reads text that a filter removes.
async fn after(
    site: &Site,
    extensions: &[Arc<LoadedExtension>],
    input: &Value,
    call_id: &str,
    mut result: anyhow::Result<Value>,
) -> Result<anyhow::Result<Value>, Withheld> {
    for extension in extensions
        .iter()
        .filter(|extension| extension.details.result_filter)
    {
        let filter = Filter {
            extension,
            tool: &site.name,
            conversation_id: &site.run.conversation_id,
        };
        result = match result {
            Ok(output) => Ok(filter.output(output).await?),
            Err(err) => Err(filter.error(err).await?),
        };
    }
    let hooked: Vec<&Arc<LoadedExtension>> = extensions
        .iter()
        .filter(|extension| extension.details.declares(Hook::AfterTool))
        .collect();
    if hooked.is_empty() {
        return Ok(result);
    }
    let (call, profile) = site.hook_call(input, call_id);
    let mut contexts = Vec::new();
    for extension in hooked {
        result = after_tool(extension, &call, profile, result, &mut contexts).await?;
    }
    Ok(match site.reader {
        Reader::Model => with_contexts(result, &contexts),
        Reader::Code => result,
    })
}

/// `result` after the `after-tool` hook of `extension`. Context the hook adds goes to
/// `contexts`.
async fn after_tool(
    extension: &LoadedExtension,
    call: &hooks::ToolCall,
    profile: Option<ProfileName>,
    result: anyhow::Result<Value>,
    contexts: &mut Vec<String>,
) -> Result<anyhow::Result<Value>, Withheld> {
    let shown = result.as_ref().map_err(|err| err.to_string());
    let (text, is_error) = match &shown {
        Ok(output) => (stringify(output), false),
        Err(message) => (stringify(&Value::String(message.clone())), true),
    };
    let mut call = call.clone();
    // A result the profile cannot describe leaves out the whole profile.
    call.profile = match (call.profile.take(), profile) {
        (Some(mut portable), Some(name)) => {
            profile_result(name, shown.as_deref().map_err(String::as_str)).map(|result| {
                portable.result = Some(result.to_string());
                portable
            })
        }
        _ => None,
    };
    let action = extension
        .run(None, |instance, _| {
            let (call, text) = (&call, text.as_str());
            Box::pin(async move {
                let guest = instance.bindings.prism_extension_hooks().map_err(missing)?;
                guest
                    .call_after_tool(&mut instance.store, call, text, is_error)
                    .await
            })
        })
        .await
        .map_err(|failure| withheld(extension, "after-tool hook", failure))?;
    match action {
        hooks::ResultAction::Pass => Ok(result),
        hooks::ResultAction::AddContext(context) => {
            let context = bounded(context)
                .map_err(|failure| withheld(extension, "after-tool hook", failure))?;
            if !context.trim().is_empty() {
                contexts.push(render_extension_context(extension.key(), &context));
            }
            Ok(result)
        }
        hooks::ResultAction::Replace(replacement) => {
            let replacement: Value = serde_json::from_str(&replacement).map_err(|err| {
                withheld(
                    extension,
                    "after-tool hook",
                    format!("its replacement is not JSON: {err}"),
                )
            })?;
            if !is_error {
                return Ok(Ok(replacement));
            }
            let message = match replacement {
                Value::String(message) => message,
                other => stringify(&other),
            };
            Ok(Err(anyhow::anyhow!(message)))
        }
    }
}

/// `result` with `contexts` after it: after a text result, as a text part after an
/// MCP result's parts, or in the `extensionContext` field of another object. Trade:
/// a tool that renders its own result for the model, such as one that shows an
/// image, shows only the fields it knows.
fn with_contexts(result: anyhow::Result<Value>, contexts: &[String]) -> anyhow::Result<Value> {
    if contexts.is_empty() {
        return result;
    }
    let context = contexts.join("\n\n");
    let output = match result {
        Ok(output) => output,
        Err(err) => return Err(anyhow::anyhow!("{err}\n\n{context}")),
    };
    Ok(match output {
        Value::String(text) => Value::String(format!("{text}\n\n{context}")),
        Value::Object(mut object) => {
            match object.get_mut("content") {
                Some(Value::Array(parts)) => parts.push(json!({ "type": "text", "text": context })),
                _ => {
                    object.insert("extensionContext".into(), Value::String(context));
                }
            }
            Value::Object(object)
        }
        other => Value::String(format!("{}\n\n{context}", stringify(&other))),
    })
}

/// One extension's result filter, for one call of `tool`.
struct Filter<'a> {
    extension: &'a LoadedExtension,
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

    /// `err` with its message filtered; the same error when the filter left it as it was.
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

    /// `text` after the filter.
    async fn text(&self, text: &str) -> Result<String, Withheld> {
        let (tool, conversation_id) = (self.tool, self.conversation_id);
        let filtered = self
            .extension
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
            .map_err(|failure| withheld(self.extension, "result filter", failure))?;
        Ok(filtered.unwrap_or_else(|| text.to_string()))
    }
}
