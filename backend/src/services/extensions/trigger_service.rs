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

use super::extension_service::{EXTENSION_SERVICE, LoadedExtension, extension_props};
use super::extension_tools::missing;
use super::host::triggers;
use crate::config::CONFIG;
use crate::lib::telemetry::track_event;
use crate::prompts::task_notification_prompt::render_extension_report;
use crate::services::runtime_state_service::RUNTIME_STATE_SERVICE;
use crate::services::task_notification_service::TASK_NOTIFICATION_SERVICE;
use crate::services::web_turn::{resolve_web_thread, web_conversation};
use crate::{log_info, log_warn};

/// How often the scheduler looks for a trigger that is due.
const TICK: Duration = Duration::from_secs(15);

/// How many event ids a trigger remembers.
const SEEN_IDS: usize = 100;

/// The most events one report carries. A poll that returned more keeps its cursor,
/// so the next poll returns the rest, as long as `seen` can hold every event of
/// that poll (see `holds_cursor`).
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

fn state_prefix(extension: &str) -> String {
    format!("extension-trigger:{extension}:")
}

fn state_key(extension: &str, trigger: &str) -> String {
    format!("{}{trigger}", state_prefix(extension))
}

/// The stored state of the trigger. A row that does not parse starts the trigger
/// over, and the log says so; a failed read is an error, so the caller skips the
/// trigger instead of polling from the start.
async fn read_state(extension: &str, trigger: &str) -> anyhow::Result<TriggerState> {
    let Some(stored) = RUNTIME_STATE_SERVICE
        .get(&state_key(extension, trigger))
        .await?
    else {
        return Ok(TriggerState::default());
    };
    Ok(serde_json::from_str(&stored).unwrap_or_else(|err| {
        log_warn!("[Extensions] the state of trigger {trigger} of {extension} does not parse, so it starts over: {err}");
        TriggerState::default()
    }))
}

/// Removes the state of every trigger of the extension `extension_id`.
pub async fn forget(extension_id: &str) -> anyhow::Result<()> {
    RUNTIME_STATE_SERVICE
        .delete_prefix(&state_prefix(extension_id))
        .await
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
            let mut state = match read_state(extension.key(), &trigger.name).await {
                Ok(state) => state,
                Err(err) => {
                    log_warn!(
                        "[Extensions] could not read the state of trigger {}: {err:#}",
                        trigger.name
                    );
                    continue;
                }
            };
            if state.next_poll_at > now {
                continue;
            }
            let result = poll(&extension, &trigger.name, state.cursor.clone()).await;
            let interval_ms = i64::try_from(interval.saturating_mul(1000)).unwrap_or(i64::MAX);
            state.next_poll_at = now.saturating_add(interval_ms);
            let outcome = match result {
                Ok(batch) => {
                    let polled = batch.events.len();
                    let accepted =
                        accept(&extension, &trigger.name, &mut state, batch.events).await;
                    if let Ok(accepted) = &accepted
                        && !holds_cursor(polled, accepted)
                    {
                        if accepted.dropped > 0 {
                            log_warn!(
                                "[Extensions] trigger {} of {} returned {polled} events in one poll, more than the {SEEN_IDS} it can remember, so {} event(s) were dropped",
                                trigger.name,
                                extension.key(),
                                accepted.dropped
                            );
                        }
                        state.cursor = batch.cursor.or(state.cursor);
                    }
                    accepted.map(|accepted| accepted.reported)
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

/// Whether a poll of `polled` events keeps its cursor, so the next poll returns the
/// events past `MAX_EVENTS` again. Only while `seen` can hold every event of the
/// poll: otherwise the events reported first drop out of `seen`, are reported again,
/// and the trigger never gets past that poll. Such a poll moves on and drops the rest.
fn holds_cursor(polled: usize, accepted: &Accepted) -> bool {
    accepted.dropped > 0 && polled <= SEEN_IDS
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
/// reports the events it reads. Answers how many new events it reported and how
/// many it dropped past the limit of one report.
pub async fn receive_webhook(
    extension_key: &str,
    trigger: &str,
    request: triggers::WebhookRequest,
) -> Result<Accepted, WebhookRefusal> {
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
    let mut state = read_state(extension.key(), trigger)
        .await
        .map_err(|err| WebhookRefusal::Failed(format!("{err:#}")))?;
    let outcome = accept(&extension, trigger, &mut state, events).await;
    track_run(
        &extension,
        "webhook",
        &outcome
            .as_ref()
            .map(|accepted| accepted.reported)
            .map_err(Clone::clone),
    );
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

/// What one batch of events gave.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Accepted {
    /// The new events reported.
    pub reported: usize,
    /// The new events past `MAX_EVENTS`, left for a later batch.
    pub dropped: usize,
}

/// Reports the first `MAX_EVENTS` of `events` that `state` has not seen, and
/// remembers them.
async fn accept(
    extension: &LoadedExtension,
    trigger: &str,
    state: &mut TriggerState,
    events: Vec<triggers::Event>,
) -> Result<Accepted, String> {
    let mut fresh: Vec<triggers::Event> = events
        .into_iter()
        .filter(|event| !state.seen.contains(&event.id))
        .collect();
    let dropped = fresh.len().saturating_sub(MAX_EVENTS);
    fresh.truncate(MAX_EVENTS);
    if fresh.is_empty() {
        return Ok(Accepted {
            reported: 0,
            dropped,
        });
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
    Ok(Accepted {
        reported: fresh.len(),
        dropped,
    })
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
    TASK_NOTIFICATION_SERVICE
        .deliver(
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
    fn holds_the_cursor_only_while_seen_can_hold_the_poll() {
        let rest = |dropped| Accepted {
            reported: MAX_EVENTS,
            dropped,
        };
        assert!(!holds_cursor(MAX_EVENTS, &rest(0)), "nothing left to fetch");
        assert!(holds_cursor(SEEN_IDS, &rest(SEEN_IDS - MAX_EVENTS)));
        assert!(
            !holds_cursor(SEEN_IDS + 1, &rest(SEEN_IDS + 1 - MAX_EVENTS)),
            "a poll larger than `seen` would report its first events again"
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
