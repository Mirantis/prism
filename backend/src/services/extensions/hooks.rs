//! The conversation hooks: when a conversation starts, when a message arrives and
//! when a turn ends. Each call asks every enabled extension that declares the hook
//! at the same time, so an extension enabled mid-conversation applies from its next
//! hook. Their answers combine in the order the extensions are listed.

use std::sync::Arc;

use futures::future::join_all;
use indexmap::IndexMap;

use super::conversation_host::MAX_REPORT_CHARS;
use super::details::Hook;
use super::extension_service::{EXTENSION_SERVICE, LoadedExtension, extension_props};
use super::extension_tools::missing;
use super::host::hooks;
use crate::config::CONFIG;
use crate::lib::telemetry::track_event;
use crate::log_warn;
use crate::prompts::task_notification_prompt::render_extension_context;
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

/// Asks the `prompt-submit` hooks about `text`, a message from the person or from
/// another agent. A hook that fails refuses the message with a fixed reason, since
/// its failure can quote the message, and the log gets the failure.
pub async fn prompt_submit(
    conversation_id: &str,
    text: &str,
    source: PromptSource,
) -> PromptOutcome {
    let extensions = declaring(Hook::PromptSubmit);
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

/// The id of the row that holds what the `conversation-start` hooks added to the
/// conversation `conversation_id`. A conversation has one.
pub fn conversation_start_id(conversation_id: &str) -> String {
    format!("extension-conversation-start-{conversation_id}")
}

/// What the `conversation-start` hooks add before the first model request of a new
/// conversation, as the model reads it. A hook that fails adds nothing.
pub async fn conversation_start(conversation_id: &str) -> Option<String> {
    let extensions = declaring(Hook::ConversationStart);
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

/// A reason a `turn-end` hook gave for the agent to continue.
#[derive(Debug, Clone)]
pub struct Continuation {
    pub extension_id: String,
    pub reason: String,
    props: IndexMap<String, String>,
}

impl Continuation {
    /// Counts the continuation. The caller calls it once the report is stored.
    pub fn track(&self) {
        track_event(
            "extension turn continued",
            Some(&CONFIG.owner_user_id()),
            Some(self.props.clone()),
        );
    }
}

/// The reasons the `turn-end` hooks give for the agent to continue. The caller
/// continues with every reason. A hook that fails gives none.
pub async fn turn_end(
    conversation_id: &str,
    source: PromptSource,
    continuation: bool,
) -> Vec<Continuation> {
    let extensions = declaring(Hook::TurnEnd);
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
                extension_id: extension.key().to_string(),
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
