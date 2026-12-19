//! The conversation hooks: when a conversation starts, when a message arrives and
//! when a turn ends. Each call asks every enabled extension that declares the hook,
//! and runs the handlers the installed Agent Plugins declare for the matching event,
//! all at the same time. An extension enabled or a plugin installed mid-conversation
//! applies from its next hook. The answers combine in the order the extensions and
//! the plugins are listed, extensions first.

use std::sync::Arc;

use futures::future::join_all;
use indexmap::IndexMap;
use tokio_util::sync::CancellationToken;

use super::conversation_host::MAX_REPORT_CHARS;
use super::details::Hook;
use super::extension_service::{EXTENSION_SERVICE, LoadedExtension, extension_props};
use super::extension_tools::missing;
use super::host::hooks;
use crate::config::CONFIG;
use crate::lib::telemetry::track_event;
use crate::log_warn;
use crate::prompts::task_notification_prompt::{
    render_extension_context, render_extension_report, render_plugin_context, render_plugin_report,
};
use crate::services::plugin_hook_service::{
    self as plugin_hooks, HookSession, PluginHandler, PromptAnswer,
};
use crate::services::plugin_hooks_config::HookEvent;
use crate::types::PromptSource;

/// The source of a turn as the hooks interface names it.
pub fn hook_source(source: PromptSource) -> hooks::Source {
    match source {
        PromptSource::Person => hooks::Source::Person,
        PromptSource::Agent => hooks::Source::Agent,
        PromptSource::Task => hooks::Source::Task,
    }
}

/// The enabled extensions that declare `hook`.
pub fn declaring(hook: Hook) -> Vec<Arc<LoadedExtension>> {
    EXTENSION_SERVICE
        .enabled_extensions()
        .into_iter()
        .filter(|extension| extension.details.declares(hook))
        .collect()
}

/// Text an extension returned, or `Err` when it is longer than the model may read.
pub fn bounded(text: String) -> Result<String, String> {
    if text.chars().count() > MAX_REPORT_CHARS {
        return Err(format!(
            "the text is longer than {MAX_REPORT_CHARS} characters"
        ));
    }
    Ok(text)
}

/// The answer of the `prompt-submit` hooks to one message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PromptOutcome {
    /// The message goes on. `context` is what the extensions added, as the model
    /// reads it.
    Pass { context: Option<String> },
    /// The message is not stored. The text is what the sender reads.
    Refused(String),
}

/// Asks the `prompt-submit` hooks and the plugins' `UserPromptSubmit` handlers about
/// `text`, a message from the person or from another agent. An extension's hook that
/// fails refuses the message with a fixed reason, since its failure can quote the
/// message, and the log gets the failure. A plugin's handler that fails answers
/// nothing (`plugin_hook_service`).
pub async fn prompt_submit(
    conversation_id: &str,
    text: &str,
    source: PromptSource,
) -> PromptOutcome {
    let extensions = declaring(Hook::PromptSubmit);
    let plugins = plugin_hooks::handlers(HookEvent::UserPromptSubmit).await;
    if extensions.is_empty() && plugins.is_empty() {
        return PromptOutcome::Pass { context: None };
    }
    let (by_extensions, by_plugins) = tokio::join!(
        extensions_prompt_submit(&extensions, conversation_id, text, source),
        plugins_prompt_submit(&plugins, conversation_id, text),
    );
    let mut contexts = Vec::new();
    for outcome in [by_extensions, by_plugins] {
        match outcome {
            PromptOutcome::Refused(reason) => return PromptOutcome::Refused(reason),
            PromptOutcome::Pass { context } => contexts.extend(context),
        }
    }
    PromptOutcome::Pass {
        context: (!contexts.is_empty()).then(|| contexts.join("\n\n")),
    }
}

async fn plugins_prompt_submit(
    plugins: &[PluginHandler],
    conversation_id: &str,
    text: &str,
) -> PromptOutcome {
    if plugins.is_empty() {
        return PromptOutcome::Pass { context: None };
    }
    let session = HookSession::of_conversation(conversation_id).await;
    match plugin_hooks::user_prompt_submit(plugins, &session, text).await {
        PromptAnswer::Denied { plugin_id, reason } => PromptOutcome::Refused(format!(
            "The plugin {plugin_id} refused this message: {reason}"
        )),
        PromptAnswer::Pass { contexts } => PromptOutcome::Pass {
            context: plugin_contexts(contexts),
        },
    }
}

/// The contexts plugins added, each as the model reads it, in one text.
fn plugin_contexts(contexts: Vec<(String, String)>) -> Option<String> {
    let rendered: Vec<String> = contexts
        .iter()
        .map(|(plugin_id, context)| render_plugin_context(plugin_id, context))
        .collect();
    (!rendered.is_empty()).then(|| rendered.join("\n\n"))
}

async fn extensions_prompt_submit(
    extensions: &[Arc<LoadedExtension>],
    conversation_id: &str,
    text: &str,
    source: PromptSource,
) -> PromptOutcome {
    if extensions.is_empty() {
        return PromptOutcome::Pass { context: None };
    }
    let source = hook_source(source);
    let answers = join_all(extensions.iter().map(|extension| async move {
        extension
            .run(None, |instance, _| {
                Box::pin(async move {
                    let guest = instance.bindings.prism_extension_hooks().map_err(missing)?;
                    guest
                        .call_prompt_submit(&mut instance.store, conversation_id, text, source)
                        .await
                })
            })
            .await
    }))
    .await;

    let mut contexts = Vec::new();
    for (extension, answer) in extensions.iter().zip(answers) {
        let key = extension.key();
        let refusal = match answer {
            Ok(hooks::PromptDecision::Pass) => continue,
            Ok(hooks::PromptDecision::AddContext(context)) => match bounded(context) {
                Ok(context) if context.trim().is_empty() => continue,
                Ok(context) => {
                    contexts.push(render_extension_context(key, &context));
                    continue;
                }
                Err(failure) => Err(failure),
            },
            Ok(hooks::PromptDecision::Refuse(reason)) => Ok(reason),
            Err(failure) => Err(failure),
        };
        let mut props = extension_props(&extension.details);
        props.insert("message.source".into(), source_name(source).into());
        props.insert("hook.failed".into(), refusal.is_err().to_string());
        track_event(
            "extension prompt refused",
            Some(&CONFIG.owner_user_id()),
            Some(props),
        );
        return PromptOutcome::Refused(match refusal {
            Ok(reason) => format!("The extension {key} refused this message: {reason}"),
            Err(failure) => {
                log_warn!(
                    "[Extensions] The prompt-submit hook of {} failed: {}",
                    key,
                    failure
                );
                format!("The extension {key} could not check this message.")
            }
        });
    }
    PromptOutcome::Pass {
        context: (!contexts.is_empty()).then(|| contexts.join("\n\n")),
    }
}

/// The id of the row that holds what the `conversation-start` hooks and the plugins'
/// `SessionStart` handlers added to the conversation `conversation_id`. A
/// conversation has one.
pub fn conversation_start_id(conversation_id: &str) -> String {
    format!("extension-conversation-start-{conversation_id}")
}

/// What the `conversation-start` hooks and the plugins' `SessionStart` handlers add
/// before the first model request of a new conversation, as the model reads it. A
/// hook that fails adds nothing, and `stop` kills the plugins' handlers.
pub async fn conversation_start(
    conversation_id: &str,
    stop: Option<&CancellationToken>,
) -> Option<String> {
    let extensions = declaring(Hook::ConversationStart);
    let plugins = plugin_hooks::handlers(HookEvent::SessionStart).await;
    let (by_extensions, by_plugins) = tokio::join!(
        extensions_conversation_start(&extensions, conversation_id),
        async {
            if plugins.is_empty() {
                return None;
            }
            let session = HookSession::of_conversation(conversation_id).await;
            plugin_contexts(plugin_hooks::session_start(&plugins, &session, stop).await)
        },
    );
    let contexts: Vec<String> = [by_extensions, by_plugins].into_iter().flatten().collect();
    (!contexts.is_empty()).then(|| contexts.join("\n\n"))
}

/// What the plugins' `SessionStart` handlers add before the first model request of
/// a run outside a conversation, whose session is `session`, as the model reads it.
/// Extensions have no such hook: theirs is a conversation's. `stop` kills the
/// handlers.
pub async fn run_start(session: &HookSession, stop: Option<&CancellationToken>) -> Option<String> {
    let plugins = plugin_hooks::handlers(HookEvent::SessionStart).await;
    if plugins.is_empty() {
        return None;
    }
    plugin_contexts(plugin_hooks::session_start(&plugins, session, stop).await)
}

async fn extensions_conversation_start(
    extensions: &[Arc<LoadedExtension>],
    conversation_id: &str,
) -> Option<String> {
    if extensions.is_empty() {
        return None;
    }
    let answers = join_all(extensions.iter().map(|extension| async move {
        extension
            .run(None, |instance, _| {
                Box::pin(async move {
                    let guest = instance.bindings.prism_extension_hooks().map_err(missing)?;
                    guest
                        .call_conversation_start(&mut instance.store, conversation_id)
                        .await
                })
            })
            .await
    }))
    .await;

    let contexts: Vec<String> = extensions
        .iter()
        .zip(answers)
        .filter_map(|(extension, answer)| {
            let context = kept(extension, "conversation-start", answer)?;
            Some(render_extension_context(extension.key(), &context))
        })
        .collect();
    (!contexts.is_empty()).then(|| contexts.join("\n\n"))
}

/// Who gave a reason to continue, by id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Continuer {
    Extension(String),
    Plugin(String),
}

/// A reason a `turn-end` hook or a plugin's `Stop` handler gave for the agent to
/// continue.
#[derive(Debug, Clone)]
pub struct Continuation {
    pub by: Continuer,
    pub reason: String,
    props: IndexMap<String, String>,
}

impl Continuation {
    /// The report the conversation stores, as the model reads it.
    pub fn report(&self) -> String {
        match &self.by {
            Continuer::Extension(id) => render_extension_report(id, &self.reason),
            Continuer::Plugin(id) => render_plugin_report(id, &self.reason),
        }
    }

    /// Counts the continuation. The caller calls it once the report is stored.
    pub fn track(&self) {
        let event = match self.by {
            Continuer::Extension(_) => "extension turn continued",
            Continuer::Plugin(_) => "plugin turn continued",
        };
        track_event(
            event,
            Some(&CONFIG.owner_user_id()),
            Some(self.props.clone()),
        );
    }
}

/// The reasons the `turn-end` hooks and the plugins' `Stop` handlers give for the
/// agent to continue, extensions first. The caller continues with every reason. A
/// hook that fails gives none, and `stop` kills the plugins' handlers.
pub async fn turn_end(
    conversation_id: &str,
    source: PromptSource,
    continuation: bool,
    stop: Option<&CancellationToken>,
) -> Vec<Continuation> {
    let extensions = declaring(Hook::TurnEnd);
    let plugins = plugin_hooks::handlers(HookEvent::Stop).await;
    let (by_extensions, by_plugins) = tokio::join!(
        extensions_turn_end(&extensions, conversation_id, source, continuation),
        async {
            if plugins.is_empty() {
                return Vec::new();
            }
            let session = HookSession::of_conversation(conversation_id).await;
            plugin_hooks::stop(&plugins, &session, continuation, stop).await
        },
    );
    let by_plugins = by_plugins
        .into_iter()
        .map(|(plugin_id, reason)| Continuation {
            props: plugin_hooks::plugin_props(&plugin_id),
            by: Continuer::Plugin(plugin_id),
            reason,
        });
    by_extensions.into_iter().chain(by_plugins).collect()
}

async fn extensions_turn_end(
    extensions: &[Arc<LoadedExtension>],
    conversation_id: &str,
    source: PromptSource,
    continuation: bool,
) -> Vec<Continuation> {
    if extensions.is_empty() {
        return Vec::new();
    }
    let source = hook_source(source);
    let answers = join_all(extensions.iter().map(|extension| async move {
        extension
            .run(None, |instance, _| {
                Box::pin(async move {
                    let guest = instance.bindings.prism_extension_hooks().map_err(missing)?;
                    guest
                        .call_turn_end(&mut instance.store, conversation_id, source, continuation)
                        .await
                })
            })
            .await
    }))
    .await;

    extensions
        .iter()
        .zip(answers)
        .filter_map(|(extension, answer)| {
            Some(Continuation {
                by: Continuer::Extension(extension.key().to_string()),
                reason: kept(extension, "turn-end", answer)?,
                props: extension_props(&extension.details),
            })
        })
        .collect()
}

/// The text a hook returned, when it returned some within the limit. A failure is
/// logged and gives `None`.
fn kept(
    extension: &LoadedExtension,
    hook: &str,
    answer: Result<Option<String>, String>,
) -> Option<String> {
    let failure = match answer.map(|text| text.map(bounded)) {
        Ok(None) => return None,
        Ok(Some(Ok(text))) => return (!text.trim().is_empty()).then_some(text),
        Ok(Some(Err(failure))) | Err(failure) => failure,
    };
    log_warn!(
        "[Extensions] The {} hook of {} failed: {}",
        hook,
        extension.key(),
        failure
    );
    None
}

fn source_name(source: hooks::Source) -> &'static str {
    match source {
        hooks::Source::Person => "person",
        hooks::Source::Agent => "agent",
        hooks::Source::Task => "task",
    }
}
