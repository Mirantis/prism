//! Extension triggers: outside events that start agent work. Prism owns the
//! schedule, the cursor and the ids it has seen, and keeps them in `runtime_state`,
//! so a restart polls where the last process stopped. The new events of one poll or
//! one webhook request become one runtime report in the owner's latest web
//! conversation, which the agent answers. The report's id comes from the events, so
//! a report a restart cut short is not stored twice.

use std::collections::VecDeque;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::conversation_host::{deliver_report, web_conversation};
use super::extension_service::{EXTENSION_SERVICE, LoadedExtension, extension_props};
use super::extension_tools::missing;
use super::host::triggers;
use crate::config::CONFIG;
use crate::lib::telemetry::track_event;
use crate::prompts::task_notification_prompt::render_extension_report;
use crate::services::runtime_state_service::RUNTIME_STATE_SERVICE;
use crate::services::web_turn::resolve_web_thread;
use crate::{log_info, log_warn};

/// How often the scheduler looks for a trigger that is due.
const TICK: Duration = Duration::from_secs(15);

/// How many event ids a trigger remembers.
const SEEN_IDS: usize = 100;

/// The most events one report carries; the rest of a batch is dropped.
const MAX_EVENTS: usize = 20;

/// The longest request one event may carry.
const MAX_REQUEST_CHARS: usize = 2000;

/// What Prism keeps for one trigger.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct TriggerState {
    cursor: Option<String>,
    /// Epoch milliseconds of the next poll; 0 polls at once.
    next_poll_at: i64,
    seen: VecDeque<String>,
}

fn state_key(extension: &str, trigger: &str) -> String {
    format!("extension-trigger:{extension}:{trigger}")
}

async fn read_state(extension: &str, trigger: &str) -> TriggerState {
    let stored = RUNTIME_STATE_SERVICE
        .get(&state_key(extension, trigger))
        .await
        .ok()
        .flatten();
    stored
        .and_then(|value| serde_json::from_str(&value).ok())
        .unwrap_or_default()
}

async fn write_state(extension: &str, trigger: &str, state: &TriggerState) -> anyhow::Result<()> {
    RUNTIME_STATE_SERVICE
        .set(
            &state_key(extension, trigger),
            &serde_json::to_string(state)?,
        )
        .await
}

/// Starts the scheduler that polls every due trigger of the enabled extensions.
pub fn start() {
    tokio::spawn(async {
        loop {
            poll_due().await;
            tokio::time::sleep(TICK).await;
        }
    });
}

pub(crate) async fn poll_due() {
    let now = crate::support::now_ms();
    for extension in EXTENSION_SERVICE.enabled_extensions() {
        for trigger in &extension.details.triggers {
            let Some(interval) = trigger.interval_seconds else {
                continue;
            };
            let mut state = read_state(extension.key(), &trigger.name).await;
            if state.next_poll_at > now {
                continue;
            }
            let result = poll(&extension, &trigger.name, state.cursor.clone()).await;
            state.next_poll_at = now + i64::try_from(interval).unwrap_or(i64::MAX / 2) * 1000;
            let outcome = match result {
                Ok(batch) => {
                    let events = accept(&extension, &trigger.name, &mut state, batch.events).await;
                    if events.is_ok() {
                        state.cursor = batch.cursor.or(state.cursor);
                    }
                    events
                }
                Err(err) => Err(err),
            };
            track_run(&extension, "poll", &outcome);
            if let Err(err) = write_state(extension.key(), &trigger.name, &state).await {
                log_warn!(
                    "[Extensions] could not keep the state of trigger {}: {err:#}",
                    trigger.name
                );
            }
        }
    }
}

async fn poll(
    extension: &LoadedExtension,
    trigger: &str,
    cursor: Option<String>,
) -> Result<triggers::Batch, String> {
    let polled = extension
        .run(None, |instance, _| {
            Box::pin(async move {
                let guest = instance
                    .bindings
                    .prism_extension_triggers()
                    .map_err(missing)?;
                guest
                    .call_poll(&mut instance.store, trigger, cursor.as_deref())
                    .await
            })
        })
        .await?;
    polled.map_err(|err| err.message)
}

/// Why a webhook request was not accepted.
#[derive(Debug)]
pub enum WebhookRefusal {
    /// No enabled extension has a webhook trigger by that name.
    NotFound,
    /// The extension refused the request; the text is its reason.
    Unauthorized(String),
    Failed(String),
}

/// Hands a request that arrived at a webhook trigger's URL to its extension, and
/// reports the events it reads. Answers how many new events there were.
pub async fn receive_webhook(
    extension_key: &str,
    trigger: &str,
    request: triggers::WebhookRequest,
) -> Result<usize, WebhookRefusal> {
    let extension = EXTENSION_SERVICE
        .enabled_extensions()
        .into_iter()
        .find(|extension| extension.key() == extension_key)
        .filter(|extension| {
            extension
                .details
                .triggers
                .iter()
                .any(|declared| declared.name == trigger && declared.webhook)
        })
        .ok_or(WebhookRefusal::NotFound)?;
    let events = verify(&extension, trigger, &request).await;
    let events = match events {
        Ok(events) => events,
        Err(refusal) => {
            track_run(&extension, "webhook", &Err(String::new()));
            return Err(refusal);
        }
    };
    let mut state = read_state(extension.key(), trigger).await;
    let outcome = accept(&extension, trigger, &mut state, events).await;
    track_run(&extension, "webhook", &outcome);
    write_state(extension.key(), trigger, &state)
        .await
        .map_err(|err| WebhookRefusal::Failed(format!("{err:#}")))?;
    outcome.map_err(WebhookRefusal::Failed)
}

async fn verify(
    extension: &LoadedExtension,
    trigger: &str,
    request: &triggers::WebhookRequest,
) -> Result<Vec<triggers::Event>, WebhookRefusal> {
    let verified = extension
        .run(None, |instance, _| {
            Box::pin(async move {
                let guest = instance
                    .bindings
                    .prism_extension_triggers()
                    .map_err(missing)?;
                guest
                    .call_verify(&mut instance.store, trigger, request)
                    .await
            })
        })
        .await
        .map_err(WebhookRefusal::Failed)?;
    verified.map_err(|err| WebhookRefusal::Unauthorized(err.message))
}

/// Reports the events of `events` that `state` has not seen, and remembers them.
/// Answers how many were new.
async fn accept(
    extension: &LoadedExtension,
    trigger: &str,
    state: &mut TriggerState,
    events: Vec<triggers::Event>,
) -> Result<usize, String> {
    let fresh: Vec<triggers::Event> = events
        .into_iter()
        .filter(|event| !state.seen.contains(&event.id))
        .take(MAX_EVENTS)
        .collect();
    if fresh.is_empty() {
        return Ok(0);
    }
    report(extension, trigger, &fresh).await?;
    for event in &fresh {
        state.seen.push_back(event.id.clone());
    }
    while state.seen.len() > SEEN_IDS {
        state.seen.pop_front();
    }
    log_info!(
        "[Extensions] trigger {trigger} of {} reported {} event(s)",
        extension.key(),
        fresh.len()
    );
    Ok(fresh.len())
}

/// Stores the events as one runtime report in the owner's latest web conversation.
async fn report(
    extension: &LoadedExtension,
    trigger: &str,
    events: &[triggers::Event],
) -> Result<(), String> {
    let agent_id = CONFIG.agent_id().ok_or("the agent is not initialized")?;
    let thread_id = resolve_web_thread(&agent_id, None)
        .await
        .map_err(|err| format!("{err:#}"))?
        .ok_or("the owner has no conversation")?;
    deliver_report(
        &web_conversation(&thread_id),
        &report_id(extension.key(), trigger, events),
        &render_extension_report(extension.key(), &report_text(trigger, events)),
    )
    .await
    .map_err(|err| format!("{err:#}"))
}

/// The id of the report of `events`: the same events give the same id, so a report
/// stored before a restart is not stored again.
fn report_id(extension: &str, trigger: &str, events: &[triggers::Event]) -> String {
    let mut digest = Sha256::new();
    digest.update(extension.as_bytes());
    digest.update([0]);
    digest.update(trigger.as_bytes());
    for event in events {
        digest.update([0]);
        digest.update(event.id.as_bytes());
    }
    format!(
        "extension-trigger-{}",
        hex::encode(&digest.finalize()[..16])
    )
}

fn report_text(trigger: &str, events: &[triggers::Event]) -> String {
    let mut text = format!(
        "The trigger `{trigger}` reports {} new event(s).",
        events.len()
    );
    for (index, event) in events.iter().enumerate() {
        let request: String = event.request.chars().take(MAX_REQUEST_CHARS).collect();
        text.push_str(&format!("\n\n{}. {request}", index + 1));
    }
    text
}

/// The one emitter of `extension trigger run`.
fn track_run(extension: &LoadedExtension, kind: &str, outcome: &Result<usize, String>) {
    let mut props = extension_props(&extension.details);
    props.insert("trigger.kind".into(), kind.into());
    let status = if outcome.is_ok() { "success" } else { "error" };
    props.insert("trigger.status".into(), status.into());
    props.insert(
        "trigger.events".into(),
        outcome.as_ref().map_or(0, |count| *count).to_string(),
    );
    track_event(
        "extension trigger run",
        Some(&CONFIG.owner_user_id()),
        Some(props),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(id: &str) -> triggers::Event {
        triggers::Event {
            id: id.into(),
            request: format!("Look at {id}."),
        }
    }

    #[test]
    fn names_a_report_by_its_events() {
        let first = report_id("feed-trigger", "feed", &[event("a"), event("b")]);
        assert_eq!(
            first,
            report_id("feed-trigger", "feed", &[event("a"), event("b")])
        );
        assert_ne!(first, report_id("feed-trigger", "feed", &[event("a")]));
        assert_ne!(
            first,
            report_id("feed-trigger", "push", &[event("a"), event("b")])
        );
    }

    #[test]
    fn lists_each_event_request() {
        assert_eq!(
            report_text("feed", &[event("a"), event("b")]),
            "The trigger `feed` reports 2 new event(s).\n\n1. Look at a.\n\n2. Look at b."
        );
    }
}
