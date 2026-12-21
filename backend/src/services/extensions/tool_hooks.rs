//! The hooks around every tool call, in text chat and in voice: the extensions' and
//! the installed Agent Plugins'. Before a call, a tool policy, a `before-tool` hook
//! or a plugin's `PreToolUse` handler may refuse it. After it, every result filter
//! sees each text of the result, its error included, and may replace it. Then each
//! `after-tool` hook sees the filtered result and may replace it or add context to
//! it, and each plugin's `PostToolUse` handler sees the result the model reads and
//! may add context. All of them run before the result is stored. The checks read the
//! extensions and plugins when the call starts, and the result hooks read them when
//! the result arrives. An extension's hook fails closed; a plugin's handler that
//! fails answers nothing (`plugin_hook_service`). The call's stop ends each of them.

use std::future::Future;
use std::sync::Arc;

use futures::future::join_all;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use super::details::Hook;
use super::extension_service::{EXTENSION_SERVICE, LoadedExtension, extension_props};
use super::extension_tools::missing;
use super::hooks::{bounded, hook_source};
use super::host::{hooks, tool_policy};
use super::tool_profiles::{Profile, ProfileName, profile_of, profile_result};
use crate::ai::{AbortError, JsonObject, Tool, ToolExecuteFunction, ToolExecutionOptions, ToolSet};
use crate::config::CONFIG;
use crate::lib::telemetry::track_event;
use crate::log_warn;
use crate::prompts::task_notification_prompt::{render_extension_context, render_plugin_context};
use crate::services::plugin_hook_service::{
    self as plugin_hooks, HookSession, PluginHandler, ToolUse,
};
use crate::services::plugin_hooks_config::HookEvent;
use crate::support::js::stringify;
use crate::types::PromptSource;

/// Why a call ended when a stop came before its tool ran. The error reads as an
/// abort (`is_abort_error`), and the run's record marks the call `not_run`.
#[derive(Debug, Clone, Copy)]
pub struct StoppedBeforeTool;

impl std::fmt::Display for StoppedBeforeTool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("The call was stopped before its tool ran")
    }
}

/// Whether `error` ended a call before its tool ran.
pub fn stopped_before_tool(error: &anyhow::Error) -> bool {
    error.downcast_ref::<StoppedBeforeTool>().is_some()
}

/// What the hooks are told about the run a call belongs to.
#[derive(Debug, Clone)]
pub struct ToolHookRun {
    /// Empty for a run outside a conversation.
    pub conversation_id: String,
    /// The session the plugins' handlers are told: the conversation, or for a run
    /// outside one, the run. Trade: a sub-agent's run is a session of its own rather
    /// than its caller's.
    pub session_id: String,
    pub source: PromptSource,
    /// The root the run's file tools resolve a relative path from.
    pub workspace_root: Option<String>,
}

impl ToolHookRun {
    pub fn new(
        conversation_id: Option<String>,
        source: PromptSource,
        workspace_root: Option<String>,
    ) -> Self {
        let conversation_id = conversation_id.unwrap_or_default();
        let session_id = match conversation_id.as_str() {
            "" => format!("run-{}", uuid::Uuid::new_v4()),
            id => id.to_string(),
        };
        ToolHookRun {
            conversation_id,
            session_id,
            source,
            workspace_root,
        }
    }

    /// The plugins' session of the run.
    pub fn session(&self) -> HookSession {
        HookSession::new(&self.session_id, self.workspace_root.as_deref())
    }
}

/// The error that stands in for a result a filter or hook could not check.
const WITHHELD: &str = "The result was withheld: the extension that filters tool results failed.";

/// `tools` with both hooks: the checks before each call, and the result hooks on
/// each result.
pub fn with_tool_hooks(tools: ToolSet, run: ToolHookRun) -> ToolSet {
    with_tool_checks(with_result_hooks(tools, run.clone()), run)
}

/// `tool`, as `name`, with both hooks, for a call whose result goes to code, not to
/// the model: a workflow's code step calling a tool, running a command or posting.
/// The `after-tool` hooks still see the result and may replace it, and the plugins'
/// `PostToolUse` handlers still see it. The context any of them adds is left out,
/// because no model reads the result.
pub fn with_tool_hooks_on(name: &str, tool: Tool, run: ToolHookRun) -> Tool {
    let mut tools = ToolSet::new();
    tools.insert(name.to_string(), tool);
    let tools = wrap_each(tools, &run, Reader::Code, filtered);
    wrap_each(tools, &run, Reader::Code, checked)
        .swap_remove(name)
        .expect("the hooks keep the tool")
}

/// `tools` with every enabled tool policy, `before-tool` hook and plugin
/// `PreToolUse` handler asked before each call.
pub fn with_tool_checks(tools: ToolSet, run: ToolHookRun) -> ToolSet {
    wrap_each(tools, &run, Reader::Model, checked)
}

/// `tools` with every enabled result filter, `after-tool` hook and plugin
/// `PostToolUse` handler applied to each result.
pub fn with_result_hooks(tools: ToolSet, run: ToolHookRun) -> ToolSet {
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

    /// The call in its portable shape, when it has one.
    fn profile(&self, input: &Value) -> Option<Profile> {
        profile_of(
            self.metadata.as_ref(),
            input,
            self.run.workspace_root.as_deref(),
        )
    }

    /// The call as the plugins' handlers see it.
    fn tool_use<'a>(&'a self, input: &'a Value, call_id: &'a str) -> ToolUse<'a> {
        ToolUse {
            id: call_id,
            name: &self.name,
            input,
        }
    }

    /// The call as the hooks see it, with the name of its profile.
    fn hook_call(&self, input: &Value, call_id: &str) -> (hooks::ToolCall, Option<ProfileName>) {
        let profile = self.profile(input);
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
            let stop = options.abort_signal.clone();
            if let Some(refusal) =
                refusal(&site, &input, &options.tool_call_id, stop.as_ref()).await
            {
                return Err(anyhow::anyhow!(refusal));
            }
            // A stop kills a pending handler, which then gives no answer, so a
            // stopped call ends here, before the tool acts.
            if stop.as_ref().is_some_and(CancellationToken::is_cancelled) {
                return Err(anyhow::Error::new(AbortError::operation()).context(StoppedBeforeTool));
            }
            execute(input, options).await
        })
    })
}

/// Why the first extension or plugin that refuses the call refuses it, or `None`
/// when every one passes it. They are asked at the same time. `stop` ends the
/// extensions' checks and kills the plugins' handlers.
async fn refusal(
    site: &Site,
    input: &Value,
    call_id: &str,
    stop: Option<&CancellationToken>,
) -> Option<String> {
    let extensions: Vec<Arc<LoadedExtension>> = EXTENSION_SERVICE
        .enabled_extensions()
        .into_iter()
        .filter(|extension| {
            extension.details.tool_policy || extension.details.declares(Hook::BeforeTool)
        })
        .collect();
    let plugins = plugin_hooks::handlers(HookEvent::PreToolUse).await;
    let (by_extensions, by_plugins) = tokio::join!(
        unless_stopped(stop, extension_refusal(site, &extensions, input, call_id)),
        plugin_refusal(site, &plugins, input, call_id, stop),
    );
    by_extensions.flatten().or(by_plugins)
}

/// `work`'s output, or `None` when `stop` fires first, which drops `work`.
async fn unless_stopped<T>(
    stop: Option<&CancellationToken>,
    work: impl Future<Output = T>,
) -> Option<T> {
    match stop {
        Some(stop) => stop.run_until_cancelled(work).await,
        None => Some(work.await),
    }
}

async fn plugin_refusal(
    site: &Site,
    plugins: &[PluginHandler],
    input: &Value,
    call_id: &str,
    stop: Option<&CancellationToken>,
) -> Option<String> {
    if plugins.is_empty() {
        return None;
    }
    let profile = site
        .profile(input)
        .map(|profile| json!({ "name": profile.name.as_str(), "input": profile.input }));
    let call = site.tool_use(input, call_id);
    let (plugin_id, reason) =
        plugin_hooks::pre_tool_use(plugins, &site.run.session(), call, profile, stop).await?;
    Some(format!(
        "The plugin {plugin_id} refused this call: {reason}"
    ))
}

async fn extension_refusal(
    site: &Site,
    extensions: &[Arc<LoadedExtension>],
    input: &Value,
    call_id: &str,
) -> Option<String> {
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
            let stop = options.abort_signal.clone();
            let result = execute(input, options).await;
            let extensions: Vec<Arc<LoadedExtension>> = EXTENSION_SERVICE
                .enabled_extensions()
                .into_iter()
                .filter(|extension| {
                    extension.details.result_filter || extension.details.declares(Hook::AfterTool)
                })
                .collect();
            let plugins = plugin_hooks::handlers(HookEvent::PostToolUse).await;
            if extensions.is_empty() && plugins.is_empty() {
                return result;
            }
            let after = after(&site, &extensions, &arguments, &call_id, result);
            let (result, mut contexts) = match unless_stopped(stop.as_ref(), after).await {
                Some(Ok(after)) => after,
                Some(Err(Withheld)) => return Err(anyhow::anyhow!(WITHHELD)),
                // A stop ends the filters, and the call ends as stopped.
                None => return Err(anyhow::Error::new(AbortError::operation())),
            };
            if !plugins.is_empty() {
                let call = site.tool_use(&arguments, &call_id);
                contexts.extend(after_plugins(&site, &plugins, call, &result, stop.as_ref()).await);
            }
            match site.reader {
                Reader::Model => with_contexts(result, &contexts),
                Reader::Code => result,
            }
        })
    })
}

/// The context the plugins' `PostToolUse` handlers add after `result`, the result
/// the extensions' filters and hooks left, each as the model reads it. `stop` kills
/// the handlers.
async fn after_plugins(
    site: &Site,
    plugins: &[PluginHandler],
    call: ToolUse<'_>,
    result: &anyhow::Result<Value>,
    stop: Option<&CancellationToken>,
) -> Vec<String> {
    let shown = result.as_ref().map_err(|err| err.to_string());
    let native = match &shown {
        Ok(output) => (*output).clone(),
        Err(message) => Value::String(message.clone()),
    };
    // A result the profile cannot describe leaves out the whole profile.
    let profile = site.profile(call.input).and_then(|profile| {
        let result = profile_result(profile.name, shown.as_deref().map_err(String::as_str))?;
        Some(json!({ "name": profile.name.as_str(), "input": profile.input, "result": result }))
    });
    plugin_hooks::post_tool_use(plugins, &site.run.session(), call, &native, profile, stop)
        .await
        .iter()
        .map(|(plugin_id, context)| render_plugin_context(plugin_id, context))
        .collect()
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
/// hook in list order, so no hook reads text that a filter removes, with the context
/// the hooks add.
async fn after(
    site: &Site,
    extensions: &[Arc<LoadedExtension>],
    input: &Value,
    call_id: &str,
    mut result: anyhow::Result<Value>,
) -> Result<(anyhow::Result<Value>, Vec<String>), Withheld> {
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
        return Ok((result, Vec::new()));
    }
    let (call, profile) = site.hook_call(input, call_id);
    let mut contexts = Vec::new();
    for extension in hooked {
        result = after_tool(extension, &call, profile, result, &mut contexts).await?;
    }
    Ok((result, contexts))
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
