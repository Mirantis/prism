//! Inbound Message Service
//!
//! Owns what happens to a message a person sends over the chat socket: it is
//! stored under the id the client chose, confirmed, and then answered — in the
//! order messages arrived, one turn at a time for the agent. It also owns what
//! every client is told about each conversation's work: queued, running with the
//! step it is on, or idle.
//!
//! **Stored before anything else.** A message is written the moment it is
//! accepted, and only then scheduled. The queue therefore holds rows that already
//! exist, so nothing can lose a message that has been confirmed — not a client
//! going away, and not a queue that drains with nobody connected. A resend of the
//! same id finds its row and is confirmed again without a second answer.
//!
//! **One turn at a time.** A message for a conversation whose turn is running is
//! handed to that turn, which reads it at its next step. A message for another
//! conversation waits until the running turn ends, and every client sees it as
//! queued. The waiting is what "Prism is stopped" means while a person holds the
//! computer: the turn that asked for help is still running. A person's message waits
//! ahead of the turns that another agent's message in a group started.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use diesel::prelude::*;
use futures::FutureExt;
use futures::future::{BoxFuture, Shared};
use indexmap::IndexMap;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::oneshot;

use crate::config::CONFIG;
use crate::db::models::{ConversationMessage, MessageRole, MessageTrigger};
use crate::db::schema::conversation_messages::dsl as m;
use crate::db::schema::conversation_threads::dsl as t;
use crate::db::sql_types::DbDateTime;
use crate::lib::log_redaction::err_json;
use crate::lib::telemetry::{agent_props, track_event};
use crate::prompts::agent_message_prompt::{AgentMessageColumns, agent_message_origin};
use crate::prompts::context_builder::with_sender_tag;
use crate::prompts::task_notification_prompt::task_notification_origin;
use crate::protocol::chat_protocol::{
    AgentMessageKind, NackCode, StreamEvent, TURN_FAILED, TurnEventPayload, TurnOutcome, TurnState,
    TurnStep, turn_error,
};
use crate::services::channel_adapter_interface::ChannelName;
use crate::services::conversation_engine_service::{
    CONVERSATION_ENGINE_SERVICE, ChatInput, ChatMetadata, ChatTurnEnd, ChatWork, StoredMessage,
    UserMessageInput, chat_work_for,
};
use crate::services::conversation_service::CONVERSATION_SERVICE;
use crate::services::conversation_thread_activity_service::{
    CONVERSATION_THREAD_ACTIVITY_SERVICE, ThreadMark,
};
use crate::services::event_stream_service::EVENT_STREAM_SERVICE;
use crate::services::extensions::hooks::{PromptOutcome, prompt_submit};
use crate::services::groups::group_threads::{active_group, is_group_thread};
use crate::services::message_delivery_service::MESSAGE_DELIVERY_SERVICE;
use crate::services::pending_work_service::{PENDING_WORK_SERVICE, PendingWorkKind};
use crate::services::web_chat_label::web_chat_label;
use crate::services::web_thread::is_web_thread;
use crate::support::after_accept::{AcceptGate, spawn_after_accept, within_gate};
use crate::types::{AgentMessageOrigin, PromptSource, ResumedReply, TaskNotificationOrigin};
use crate::{log_error, log_info};

/// Who sent a message, as the Mirantis Agent Platform sign-in named the connection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InboundSender {
    /// A stable id, which tells one person's messages from another's.
    pub id: String,
    /// A name to show.
    pub name: String,
}

#[derive(Debug, Clone)]
pub struct InboundMessage {
    /// The client's id for the message, which becomes the row's.
    pub id: String,
    pub thread_id: String,
    pub content: String,
    pub attachment_ids: Vec<String>,
    /// Who sent it, as the Mirantis Agent Platform sign-in named the connection: a stable id,
    /// which tells one person's messages from another's, and a name to show. The
    /// sign-in gives an email, or a user id, which serves as both today.
    pub sender: Option<InboundSender>,
    /// Set when another agent of the project sent it, and `sender` is then `None`.
    pub agent_message: Option<AgentMessageOrigin>,
    /// The runtime wrote it in the person's name, so it leaves a waiting question card open.
    pub runtime_written: bool,
    /// Set on the runtime's report that a coding task ended, which only a stored row carries.
    pub task_notification: Option<TaskNotificationOrigin>,
    /// What the `prompt-submit` hooks of the extensions and the plugins added to a
    /// message its sender screened before it reached this service, such as a question
    /// card's answer.
    pub extension_context: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Acceptance {
    pub message: ConversationMessage,
    pub queued: bool,
    pub duplicate: bool,
    /// Holds back the work the message started (its turn, its title) until the
    /// caller drops it, so a confirmation the caller sends first goes out before
    /// anything that work sends.
    gate: Option<AcceptGate>,
}

impl Acceptance {
    /// The acceptance of a message another service stored. `gate` holds back the work
    /// the message started.
    pub(crate) fn gated(
        message: ConversationMessage,
        queued: bool,
        duplicate: bool,
        gate: AcceptGate,
    ) -> Self {
        Self {
            message,
            queued,
            duplicate,
            gate: Some(gate),
        }
    }

    /// Let the work the message started run now, for a caller that has nothing to
    /// confirm first.
    pub fn release_turn(&mut self) {
        self.gate = None;
    }
}

/// A refusal the client can act on, with the code it is sent under.
#[derive(Debug, Clone, thiserror::Error)]
#[error("{message}")]
pub struct InboundMessageError {
    pub code: NackCode,
    pub message: String,
}

impl InboundMessageError {
    pub fn new(code: NackCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

/// The refusal of a message that arrives before the agent is loaded.
pub const STARTING: &str = "The agent is still starting. Try again shortly.";

/// How often a conversation that has to become idle is stopped again.
const STOP_AGAIN: Duration = Duration::from_millis(20);

/// How a turn ended, as every client is told it.
#[derive(Debug, Clone)]
struct TurnEnding {
    outcome: TurnOutcome,
    error: Option<String>,
}

/// How a turn ended, as every client is told it.
fn outcome_of(ended: &ChatTurnEnd) -> TurnEnding {
    if ended.cancelled {
        return TurnEnding {
            outcome: TurnOutcome::Cancelled,
            error: None,
        };
    }
    match &ended.error {
        None => TurnEnding {
            outcome: TurnOutcome::Completed,
            error: None,
        },
        Some(error) => TurnEnding {
            outcome: TurnOutcome::Failed,
            error: Some(turn_error(error).to_string()),
        },
    }
}

/// How a message's sender is stored: a person's id as the external id and the
/// name for display, or the other agent's origin, which only this service sets.
struct SenderInput {
    metadata: ChatMetadata,
    agent_message: Option<AgentMessageOrigin>,
    task_notification: Option<TaskNotificationOrigin>,
}

fn sender_input(message: &InboundMessage) -> SenderInput {
    let metadata = ChatMetadata {
        channel: Some(ChannelName::Websocket),
        ..ChatMetadata::default()
    };
    if let Some(agent_message) = &message.agent_message {
        return SenderInput {
            metadata,
            agent_message: Some(agent_message.clone()),
            task_notification: None,
        };
    }
    if let Some(task_notification) = &message.task_notification {
        return SenderInput {
            metadata,
            agent_message: None,
            task_notification: Some(task_notification.clone()),
        };
    }
    let metadata = match &message.sender {
        Some(sender) => ChatMetadata {
            sender_external_id: Some(sender.id.clone()),
            sender_name: Some(sender.name.clone()),
            ..metadata
        },
        None => metadata,
    };
    SenderInput {
        metadata,
        agent_message: None,
        task_notification: None,
    }
}

/// What the engine stores for a message.
fn engine_input(
    message: &InboundMessage,
    agent_id: String,
    extension_context: Option<String>,
) -> UserMessageInput {
    let sender = sender_input(message);
    UserMessageInput {
        agent_id,
        user_id: CONFIG.owner_user_id(),
        message: message.content.clone(),
        attachment_ids: Some(message.attachment_ids.clone()),
        metadata: Some(sender.metadata),
        agent_message: sender.agent_message,
        runtime_written: message.runtime_written,
        task_notification: sender.task_notification,
        generated_ui_press: false,
        extension_context,
    }
}

/// One event per message received, a person's or another agent's, whether or not it came before.
fn track_received(message: &InboundMessage, duplicate: bool) {
    let mut props = agent_props();
    props.insert("thread.id".to_string(), message.thread_id.clone());
    let owner = CONFIG.owner_user_id();
    if let Some(origin) = &message.agent_message {
        props.insert(
            "agent_message.kind".to_string(),
            origin.kind.as_str().to_string(),
        );
        props.insert("agent_message.duplicate".to_string(), duplicate.to_string());
        props.insert(
            "agent_message.attachments".to_string(),
            message.attachment_ids.len().to_string(),
        );
        track_event("agent message received", Some(&owner), Some(props));
        return;
    }
    props.insert("chat.duplicate".to_string(), duplicate.to_string());
    props.insert(
        "chat.attachments".to_string(),
        message.attachment_ids.len().to_string(),
    );
    track_event("chat message received", Some(&owner), Some(props));
}

/// The origin columns of a stored message.
/// A stored row as the queue holds it. The row keeps who sent it; the turn reads the sender from there.
fn stored_inbound(message: &ConversationMessage) -> InboundMessage {
    InboundMessage {
        id: message.id.clone(),
        thread_id: message.thread_id.clone(),
        content: message.content.clone(),
        attachment_ids: Vec::new(),
        sender: None,
        agent_message: origin_of(message),
        runtime_written: false,
        task_notification: task_notification_origin(&message.id, Some(message.triggered_by)),
        extension_context: None,
    }
}

fn origin_of(message: &ConversationMessage) -> Option<AgentMessageOrigin> {
    agent_message_origin(&AgentMessageColumns {
        triggered_by: Some(message.triggered_by.as_str().to_string()),
        trigger_name: message.trigger_name.clone(),
        sender_external_id: message.sender_external_id.clone(),
        sender_name: message.sender_name.clone(),
        external_message_id: message.external_message_id.clone(),
    })
}

/// Whether an error is the database refusing a second row with the same id.
fn is_unique_violation(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        matches!(
            cause.downcast_ref::<diesel::result::Error>(),
            Some(diesel::result::Error::DatabaseError(
                diesel::result::DatabaseErrorKind::UniqueViolation,
                _
            ))
        )
    })
}

/// A stored message waiting for its turn.
#[derive(Debug, Clone)]
struct Waiting {
    message: InboundMessage,
    title_set: Option<String>,
    /// Set when the turn continues one a restart interrupted.
    resumed: Option<ResumedReply>,
    /// What the `prompt-submit` hooks of the extensions and the plugins added to the
    /// message.
    context: Option<String>,
    /// Another agent of a group asks for the turn, so a person's message goes ahead of it.
    yields: bool,
}

impl Waiting {
    /// `message` in the queue, with nothing else known of it.
    fn of(message: InboundMessage) -> Self {
        Self {
            title_set: None,
            resumed: None,
            context: None,
            yields: message
                .agent_message
                .as_ref()
                .is_some_and(|origin| origin.kind == AgentMessageKind::Group),
            message,
        }
    }

    /// A person wrote the message.
    fn is_persons(&self) -> bool {
        !self.yields
            && self.message.agent_message.is_none()
            && self.message.task_notification.is_none()
    }
}

/// A conversation with work queued or running.
#[derive(Debug, Clone)]
pub struct TurnSummary {
    pub thread_id: String,
    /// `Queued` or `Running`; an idle conversation is not listed.
    pub state: TurnState,
    /// The step of a running turn, once a tool call started one.
    pub step: Option<TurnStep>,
}

/// What every client was last told about a thread.
#[derive(Debug, Clone)]
struct Announced {
    state: TurnState,
    /// Told only while `state` is `Running`.
    step: Option<TurnStep>,
}

/// An acceptance in flight, which every other copy of one send waits for: the
/// stored acceptance, or `None` when the first copy failed.
type AcceptanceInFlight = Shared<BoxFuture<'static, Option<Acceptance>>>;

/// Takes an acceptance off the in-flight list once its first copy is done, also
/// when that copy stops part-way.
struct InFlightEntry {
    id: String,
}

impl Drop for InFlightEntry {
    fn drop(&mut self) {
        INBOUND_MESSAGE_SERVICE.accepting.lock().remove(&self.id);
    }
}

pub struct InboundMessageService {
    /// Acceptances in flight, by message id, so two copies of one send share one row.
    accepting: Mutex<HashMap<String, AcceptanceInFlight>>,
    waiting: Mutex<VecDeque<Waiting>>,
    /// The thread of the turn this service is running, if one is. Locked before
    /// `waiting` wherever both are read together.
    running_thread_id: Mutex<Option<String>>,
    /// How a thread's last turn ended, told once with the `idle` that follows it.
    outcomes: Mutex<HashMap<String, TurnEnding>>,
    /// The state each thread was last announced in. Idle threads are not kept.
    announced: Mutex<IndexMap<String, Announced>>,
}

impl InboundMessageService {
    /// Subscribes here, at construction, rather than by the gateway: the turn state
    /// is this service's to announce. The boot touches the service so the
    /// subscriptions are in place before the first turn.
    pub fn new() -> Self {
        CONVERSATION_THREAD_ACTIVITY_SERVICE
            .events
            .on_change(|change| INBOUND_MESSAGE_SERVICE.announce(&change.thread_id));
        // Every exchange the engine runs, whoever started it, so the `idle` after it says how it ended.
        CONVERSATION_ENGINE_SERVICE.events.on_turn_ended(|ended| {
            INBOUND_MESSAGE_SERVICE
                .outcomes
                .lock()
                .insert(ended.thread_id.clone(), outcome_of(ended));
        });
        CONVERSATION_ENGINE_SERVICE
            .events
            .on_step_changed(|changed| {
                INBOUND_MESSAGE_SERVICE.announce_step(&changed.thread_id, changed.step.clone());
            });
        Self {
            accepting: Mutex::new(HashMap::new()),
            waiting: Mutex::new(VecDeque::new()),
            running_thread_id: Mutex::new(None),
            outcomes: Mutex::new(HashMap::new()),
            announced: Mutex::new(IndexMap::new()),
        }
    }

    /// Store a message and schedule its answer. Resolves once the message is stored,
    /// which is when the client may stop offering to send it again. A second copy
    /// while the first is being stored waits for it, then gets the answer any
    /// resend gets: the same check against the stored row. Refusals fail with
    /// `InboundMessageError`.
    pub async fn accept(&'static self, message: InboundMessage) -> anyhow::Result<Acceptance> {
        let (accepted, gate) = within_gate(self.accept_ungated(message)).await;
        let mut accepted = accepted?;
        accepted.gate = Some(gate);
        Ok(accepted)
    }

    async fn accept_ungated(&'static self, message: InboundMessage) -> anyhow::Result<Acceptance> {
        loop {
            let in_flight = self.accepting.lock().get(&message.id).cloned();
            if let Some(in_flight) = in_flight {
                match in_flight.await {
                    Some(first) => return self.accept_duplicate(first.message, message).await,
                    // The first copy failed: this one tries again on its own.
                    None => continue,
                }
            }

            let (done, outcome) = oneshot::channel::<Acceptance>();
            {
                let mut accepting = self.accepting.lock();
                if accepting.contains_key(&message.id) {
                    continue;
                }
                accepting.insert(message.id.clone(), outcome.map(Result::ok).boxed().shared());
            }
            let _entry = InFlightEntry {
                id: message.id.clone(),
            };
            let accepted = self.accept_once(message).await;
            if let Ok(acceptance) = &accepted {
                let _ = done.send(acceptance.clone());
            }
            return accepted;
        }
    }

    /// Stop the conversation's work: its running turn, whoever started it, and its
    /// messages still waiting. Those stay in history, unanswered, as after any cancel.
    /// Answers whether there was anything to stop. A client stops only this agent's
    /// web conversations (`InboundMessageError` otherwise).
    pub async fn cancel(&self, thread_id: &str) -> anyhow::Result<bool> {
        let Some(agent_id) = CONFIG.agent_id().filter(|id| !id.is_empty()) else {
            return Err(InboundMessageError::new(NackCode::Unavailable, STARTING).into());
        };
        // A client stops only the conversations it can write in.
        self.check_thread(thread_id, &agent_id).await?;
        Ok(self.stop(thread_id))
    }

    /// `cancel` for the runtime itself, on any conversation.
    pub(crate) fn stop(&self, thread_id: &str) -> bool {
        let dropped: Vec<Waiting> = {
            let mut waiting = self.waiting.lock();
            let mut dropped = Vec::new();
            for index in (0..waiting.len()).rev() {
                if waiting[index].message.thread_id == thread_id {
                    dropped.extend(waiting.remove(index));
                }
            }
            dropped
        };
        // Stopped, so no longer owed an answer.
        let keys: Vec<String> = dropped
            .iter()
            .flat_map(|w| match &w.resumed {
                Some(resumed) => resumed.message_ids.clone(),
                None => vec![w.message.id.clone()],
            })
            .collect();
        PENDING_WORK_SERVICE.end(PendingWorkKind::Chat, keys);
        let stopped = CONVERSATION_ENGINE_SERVICE.cancel(thread_id);
        if !dropped.is_empty() {
            self.announce(thread_id);
        }
        stopped || !dropped.is_empty()
    }

    /// Stop the conversation's work, and return once every client was told that it is idle.
    /// A turn that is only starting takes no stop yet, so the stop repeats until none is left.
    pub(crate) async fn stop_until_idle(&self, thread_id: &str) {
        loop {
            self.stop(thread_id);
            // `announce` holds the stream until its event is out.
            if !EVENT_STREAM_SERVICE.exclusive(|| self.has_work(thread_id)) {
                return;
            }
            tokio::time::sleep(STOP_AGAIN).await;
        }
    }

    /// Continue a reply a restart interrupted, in its turn: it waits like any
    /// message, behind the ones accepted before it.
    pub fn resume(&'static self, message: &ConversationMessage, resumed: ResumedReply) {
        let waiting = Waiting {
            resumed: Some(resumed),
            ..Waiting::of(stored_inbound(message))
        };
        tokio::spawn(async move {
            self.schedule_stored(waiting).await;
        });
    }

    /// Answer a message the runtime stored itself, such as a task notification: a
    /// turn running on its thread reads it at its next step, and otherwise it waits
    /// like any message, behind the ones accepted before it.
    pub fn answer_stored(&'static self, message: &ConversationMessage) {
        let waiting = Waiting::of(stored_inbound(message));
        tokio::spawn(async move {
            self.schedule_stored(waiting).await;
        });
    }

    /// Start a turn on a message another service stored and owes an answer, or hand it to
    /// the turn running on its thread. With `yields`, it waits behind the messages of
    /// people. Answers whether it waits.
    pub(crate) async fn schedule_message(
        &'static self,
        message: InboundMessage,
        context: Option<String>,
        yields: bool,
    ) -> bool {
        self.schedule_stored(Waiting {
            context,
            yields,
            ..Waiting::of(message)
        })
        .await
    }

    /// Every conversation with work queued or running, for a client that just connected.
    pub fn turns(&self) -> Vec<TurnSummary> {
        self.announced
            .lock()
            .iter()
            .map(|(thread_id, announced)| TurnSummary {
                thread_id: thread_id.clone(),
                state: announced.state,
                step: announced.step.clone(),
            })
            .collect()
    }

    async fn accept_once(&'static self, inbound: InboundMessage) -> anyhow::Result<Acceptance> {
        let Some(agent_id) = CONFIG.agent_id().filter(|id| !id.is_empty()) else {
            return Err(InboundMessageError::new(NackCode::Unavailable, STARTING).into());
        };
        self.check_thread(&inbound.thread_id, &agent_id).await?;
        // A message to a group comes through `GROUP_SERVICE`, which knows whom it names.
        // What the runtime writes for a person there, such as a card's answer, comes here.
        if is_group_thread(&inbound.thread_id) && !inbound.runtime_written {
            return Err(unknown_thread());
        }

        if let Some(existing) = find_message(&inbound.id).await? {
            return self.accept_duplicate(existing, inbound).await;
        }

        // The `prompt-submit` hooks of the extensions and the plugins see a message
        // before it is stored. A
        // message the runtime wrote is not a request, so they do not see it here: one
        // that holds the person's words, a card's answer, was screened by its sender.
        let context = if inbound.runtime_written || inbound.task_notification.is_some() {
            inbound.extension_context.clone()
        } else {
            let source = match &inbound.agent_message {
                Some(_) => PromptSource::Agent,
                None => PromptSource::Person,
            };
            match prompt_submit(&inbound.thread_id, &inbound.content, source).await {
                PromptOutcome::Pass { context } => context,
                PromptOutcome::Refused(reason) => {
                    return Err(InboundMessageError::new(NackCode::Refused, reason).into());
                }
            }
        };

        let stored = CONVERSATION_ENGINE_SERVICE
            .accept_user_message(
                &engine_input(&inbound, agent_id, context.clone()),
                &inbound.thread_id,
                Some(&inbound.id),
            )
            .await;
        let stored = match stored {
            Ok(stored) => stored,
            Err(error) => {
                // Another process wrote the id between the lookup and the insert. There
                // is one process per agent, so this is a restart racing a resend.
                if is_unique_violation(&error)
                    && let Some(raced) = find_message(&inbound.id).await?
                {
                    return self.accept_duplicate(raced, inbound).await;
                }
                return Err(error);
            }
        };

        track_received(&inbound, false);

        let queued = self
            .schedule_stored(Waiting {
                title_set: stored.title_set,
                context,
                ..Waiting::of(inbound)
            })
            .await;
        Ok(Acceptance {
            message: stored.message,
            queued,
            duplicate: false,
            gate: None,
        })
    }

    /// The id is already a row. A person's message in the same conversation is the
    /// same message sent again, and is confirmed again. So is another agent's
    /// message delivered again, from the same sender with the same message id, in
    /// the conversation that holds it: the newest conversation can be another one
    /// by then. Anything else is refused: the id is the client's choice, and must
    /// not attach to an agent's reply, to another sender's message or to another
    /// conversation. The client then offers to send it again.
    ///
    /// A confirmed message whose turn never ran — the process stopped between the
    /// store and the turn — is scheduled now, as the row holds it: the history
    /// shows the row, so the turn answers its words and its sender. One with an
    /// answer after it, or with work under way on its thread, is left alone:
    /// answering it twice is worse.
    async fn accept_duplicate(
        &'static self,
        existing: ConversationMessage,
        received: InboundMessage,
    ) -> anyhow::Result<Acceptance> {
        let from_agent = received.agent_message.is_some();
        let same_kind = existing.role == MessageRole::User
            && (existing.triggered_by == MessageTrigger::AgentMessage) == from_agent;
        let stored = origin_of(&existing);
        let same_sender = match &received.agent_message {
            None => true,
            Some(origin) => stored.as_ref().is_some_and(|stored| {
                stored.sender_id == origin.sender_id && stored.message_id == origin.message_id
            }),
        };
        if !same_kind || !same_sender || (!from_agent && existing.thread_id != received.thread_id) {
            return Err(InboundMessageError::new(
                NackCode::IdConflict,
                "That message id is already taken by another message.",
            )
            .into());
        }
        let inbound = InboundMessage {
            thread_id: existing.thread_id.clone(),
            content: existing.content.clone(),
            agent_message: stored.or(received.agent_message.clone()),
            ..received
        };

        track_received(&inbound, true);

        let mut queued = self.is_queued(&inbound.thread_id);
        if !self.has_work(&inbound.thread_id)
            && !self.has_answer(&existing).await?
            && self.turn_reads_thread(&existing).await?
        {
            log_info!(
                "Message {} was stored but never answered; scheduling it now",
                existing.id
            );
            queued = self.schedule_stored(Waiting::of(inbound)).await;
        }
        // Shown again: if the first attempt failed after storing the row, no client
        // has seen it yet. Clients replace a message they already have.
        MESSAGE_DELIVERY_SERVICE
            .show_in_conversation(&CONFIG.owner_user_id(), &existing)
            .await?;
        Ok(Acceptance {
            message: existing,
            queued,
            duplicate: true,
            gate: None,
        })
    }

    /// A turn reads the thread that holds the message. Single-thread mode hides every other
    /// web thread and answers in the one conversation, which does not hold it.
    async fn turn_reads_thread(&self, message: &ConversationMessage) -> anyhow::Result<bool> {
        if CONVERSATION_SERVICE
            .writable_thread_id(&message.thread_id)
            .await?
            == message.thread_id
        {
            return Ok(true);
        }
        log_info!(
            "Not answering message {}: single-thread mode hides thread {}",
            message.id,
            message.thread_id
        );
        Ok(false)
    }

    /// What `pending_work` holds for `message` until its answer ends, as `accept` writes it.
    pub fn pending_work_for(&self, message: &InboundMessage) -> ChatWork {
        chat_work_for(
            &engine_input(
                message,
                CONFIG.agent_id().unwrap_or_default(),
                message.extension_context.clone(),
            ),
            &message.thread_id,
        )
    }

    /// Whether a conversation has work queued.
    pub(crate) fn is_queued(&self, thread_id: &str) -> bool {
        self.announced
            .lock()
            .get(thread_id)
            .is_some_and(|announced| announced.state == TurnState::Queued)
    }

    /// A client writes in, stops and answers cards of this agent's web conversations that
    /// clients may see, and the conversations of the groups the agent is in.
    pub async fn check_thread(&self, thread_id: &str, agent_id: &str) -> anyhow::Result<()> {
        let filter = CONVERSATION_SERVICE
            .client_thread_filter(agent_id, &CONFIG.owner_user_id())
            .await?;
        let id = thread_id.to_string();
        let thread = crate::db::run(move |conn| {
            Ok(t::conversation_threads
                .filter(t::id.eq(id))
                .select(crate::db::models::ConversationThread::as_select())
                .first(conn)
                .optional()?)
        })
        .await?;
        let known = thread.is_some_and(|thread| {
            let writable =
                is_web_thread(thread.thread_source, thread.external_thread_id.as_deref())
                    || active_group(&thread.id).is_some();
            writable && filter.allows(&thread) && thread.agent_id == agent_id
        });
        if !known {
            return Err(unknown_thread());
        }
        Ok(())
    }

    async fn has_answer(&self, message: &ConversationMessage) -> anyhow::Result<bool> {
        let (thread_id, created_at) = (message.thread_id.clone(), message.created_at);
        let reply = crate::db::run(move |conn| {
            Ok(m::conversation_messages
                .filter(m::thread_id.eq(thread_id))
                .filter(m::role.eq(MessageRole::Agent))
                .filter(m::internal_step.eq(false))
                .filter(m::created_at.gt(DbDateTime(created_at)))
                .select(m::id)
                .first::<String>(conn)
                .optional()?)
        })
        .await?;
        Ok(reply.is_some())
    }

    fn has_work(&self, thread_id: &str) -> bool {
        self.announced.lock().contains_key(thread_id)
            || self.running_thread_id.lock().as_deref() == Some(thread_id)
    }

    /// Schedule a message that is already stored, and never fail: from here the
    /// client is told the message is safe, and a failure that reached it would say
    /// the opposite. Offering it to a running turn needs the database; when that
    /// fails, the message waits its turn instead of being offered.
    async fn schedule_stored(&'static self, waiting: Waiting) -> bool {
        match self.schedule(waiting.clone()).await {
            Ok(queued) => queued,
            Err(error) => {
                log_error!(
                    "Could not offer message {} to the running turn; queueing it: {}",
                    waiting.message.id,
                    error
                );
                self.run_or_queue(waiting)
            }
        }
    }

    /// Hand the message to the turn running on its thread, run it, or queue it.
    /// Answers whether it was queued.
    async fn schedule(&'static self, waiting: Waiting) -> anyhow::Result<bool> {
        if self.running_thread_id.lock().is_some() {
            // A turn is under way. One on this message's own thread reads it at its
            // next step, which is how a correction mid-answer steers the work.
            let mut input = self.chat_input(&waiting).await?;
            input.steer_only = Some(true);
            let offered = CONVERSATION_ENGINE_SERVICE.chat(input).await?;
            if offered.steered == Some(true) {
                return Ok(false);
            }
            // The running turn can end while the offer awaits its thread lookup. It
            // has already looked for the next message by then, so nothing would run
            // this one: it runs now.
        }
        Ok(self.run_or_queue(waiting))
    }

    /// Run the message now when no turn is running, else queue it behind the
    /// running one, a person's ahead of the ones that yield. Answers whether it was
    /// queued.
    fn run_or_queue(&'static self, waiting: Waiting) -> bool {
        let thread_id = waiting.message.thread_id.clone();
        let to_run = {
            let mut running = self.running_thread_id.lock();
            if running.is_some() {
                let mut queue = self.waiting.lock();
                let at = if waiting.is_persons() {
                    queue.iter().position(|other| other.yields)
                } else {
                    None
                };
                let at = at.unwrap_or(queue.len());
                queue.insert(at, waiting);
                None
            } else {
                *running = Some(thread_id.clone());
                Some(waiting)
            }
        };
        match to_run {
            Some(waiting) => {
                self.start(waiting);
                false
            }
            None => {
                self.announce(&thread_id);
                true
            }
        }
    }

    /// Start the turn of a message this service has just made the running one.
    fn start(&'static self, waiting: Waiting) {
        let thread_id = waiting.message.thread_id.clone();
        self.announce(&thread_id);
        // Held until the outcome is recorded, so the `idle` every client sees carries
        // how the turn ended rather than arriving before it is known.
        let end_hold =
            CONVERSATION_THREAD_ACTIVITY_SERVICE.begin_thread(&thread_id, &CONFIG.owner_user_id());
        spawn_after_accept(async move { self.run(waiting, end_hold).await });
    }

    /// Answer one message, then the next one waiting. Never fails.
    async fn run(&'static self, waiting: Waiting, end_hold: ThreadMark) {
        let thread_id = waiting.message.thread_id.clone();
        let result = async {
            let input = self.chat_input(&waiting).await?;
            CONVERSATION_ENGINE_SERVICE.chat(input).await
        }
        .await;
        if let Err(error) = result {
            // Through the serializer, which redacts; every client gets a sentence
            // instead, since an error can carry request content or internals.
            log_error!(
                json!({ "err": err_json(&error), "threadId": thread_id }),
                "Turn failed"
            );
            self.outcomes.lock().insert(
                thread_id.clone(),
                TurnEnding {
                    outcome: TurnOutcome::Failed,
                    error: Some(TURN_FAILED.to_string()),
                },
            );
        }
        *self.running_thread_id.lock() = None;
        end_hold.end();
        // A turn that ended without the activity changing still owes its `idle`.
        self.announce(&thread_id);

        let next = {
            let mut running = self.running_thread_id.lock();
            if running.is_some() {
                None
            } else {
                let next = self.waiting.lock().pop_front();
                if let Some(next) = &next {
                    *running = Some(next.message.thread_id.clone());
                }
                next
            }
        };
        if let Some(next) = next {
            self.start(next);
        }
    }

    /// The chat input that answers a waiting message.
    async fn chat_input(&self, waiting: &Waiting) -> anyhow::Result<ChatInput> {
        let message = &waiting.message;
        let channel_label = web_chat_label(&message.thread_id).await?;
        let sender = sender_input(message);
        // Tagged the way a turn with the channel instructions renders the stored row,
        // so a message handed to a running turn reads the same there as later.
        let text = if channel_label.is_some() {
            with_sender_tag(
                &message.content,
                message.sender.as_ref().map(|s| s.id.as_str()),
                message.sender.as_ref().map(|s| s.name.as_str()),
            )
        } else {
            message.content.clone()
        };
        Ok(ChatInput {
            agent_id: CONFIG.agent_id().unwrap_or_default(),
            user_id: CONFIG.owner_user_id(),
            message: text,
            thread_id: Some(message.thread_id.clone()),
            attachment_ids: Some(message.attachment_ids.clone()),
            stored: Some(StoredMessage {
                id: message.id.clone(),
                title_set: waiting.title_set.clone(),
            }),
            resumed: waiting.resumed.clone(),
            metadata: Some(sender.metadata),
            agent_message: sender.agent_message,
            task_notification: sender.task_notification,
            channel_label_for: Some(Arc::new(|thread_id: String| {
                async move { web_chat_label(&thread_id).await }.boxed()
            })),
            extension_context: waiting.context.clone(),
            ..ChatInput::default()
        })
    }

    /// Tell every client the thread's state, when it differs from what they were last told.
    fn announce(&self, thread_id: &str) {
        // Under the stream's lock, so two announcements of one thread reach the
        // stream in the order their states were read.
        EVENT_STREAM_SERVICE.exclusive(|| {
            let state = self.state_of(thread_id);
            let payload = {
                let mut announced = self.announced.lock();
                let before = announced
                    .get(thread_id)
                    .map_or(TurnState::Idle, |announced| announced.state);
                if state == before {
                    return;
                }
                if state == TurnState::Idle {
                    announced.shift_remove(thread_id);
                } else {
                    announced.insert(thread_id.to_string(), Announced { state, step: None });
                }

                let mut payload = TurnEventPayload {
                    thread_id: thread_id.to_string(),
                    state,
                    outcome: None,
                    error: None,
                    step: None,
                    group_id: None,
                };
                let mut outcomes = self.outcomes.lock();
                if state == TurnState::Idle && before == TurnState::Running {
                    let ended = outcomes.get(thread_id).cloned().unwrap_or(TurnEnding {
                        outcome: TurnOutcome::Completed,
                        error: None,
                    });
                    payload.outcome = Some(ended.outcome);
                    payload.error = ended.error.filter(|error| !error.is_empty());
                }
                if state == TurnState::Idle {
                    outcomes.remove(thread_id);
                }
                payload
            };
            EVENT_STREAM_SERVICE.publish(StreamEvent::Turn(payload));
        });
    }

    /// Tell every client the step a running turn is on, when the thread is announced
    /// running and the step differs from what they were told. `None` says the turn's
    /// step ended: a `running` event without `step`.
    fn announce_step(&self, thread_id: &str, step: Option<TurnStep>) {
        EVENT_STREAM_SERVICE.exclusive(|| {
            {
                let mut announced = self.announced.lock();
                let Some(running) = announced
                    .get_mut(thread_id)
                    .filter(|announced| announced.state == TurnState::Running)
                else {
                    return;
                };
                if running.step == step {
                    return;
                }
                running.step = step.clone();
            }
            EVENT_STREAM_SERVICE.publish(StreamEvent::Turn(TurnEventPayload {
                thread_id: thread_id.to_string(),
                state: TurnState::Running,
                outcome: None,
                error: None,
                step,
                group_id: None,
            }));
        });
    }

    fn state_of(&self, thread_id: &str) -> TurnState {
        if CONVERSATION_THREAD_ACTIVITY_SERVICE
            .working_thread_ids()
            .iter()
            .any(|id| id == thread_id)
        {
            return TurnState::Running;
        }
        if self.running_thread_id.lock().as_deref() == Some(thread_id) {
            return TurnState::Running;
        }
        if self
            .waiting
            .lock()
            .iter()
            .any(|w| w.message.thread_id == thread_id)
        {
            return TurnState::Queued;
        }
        TurnState::Idle
    }

    /// Forget everything, as a restart would. For tests.
    pub fn reset_for_tests(&self) {
        self.accepting.lock().clear();
        self.waiting.lock().clear();
        *self.running_thread_id.lock() = None;
        self.outcomes.lock().clear();
        self.announced.lock().clear();
    }
}

impl Default for InboundMessageService {
    fn default() -> Self {
        Self::new()
    }
}

/// The refusal of a conversation that takes no message from a client.
fn unknown_thread() -> anyhow::Error {
    InboundMessageError::new(NackCode::UnknownThread, "That conversation does not exist.").into()
}

/// The stored message with this id, if there is one.
pub(crate) async fn find_message(id: &str) -> anyhow::Result<Option<ConversationMessage>> {
    let id = id.to_string();
    crate::db::run(move |conn| {
        Ok(m::conversation_messages
            .filter(m::id.eq(id))
            .select(ConversationMessage::as_select())
            .first(conn)
            .optional()?)
    })
    .await
}

pub static INBOUND_MESSAGE_SERVICE: LazyLock<InboundMessageService> =
    LazyLock::new(InboundMessageService::new);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_another_agents_message_in_a_group_waits_behind_people() {
        let from = |kind: Option<AgentMessageKind>| {
            Waiting::of(InboundMessage {
                id: "m1".into(),
                thread_id: "t1".into(),
                content: "hi".into(),
                attachment_ids: Vec::new(),
                sender: None,
                agent_message: kind.map(|kind| AgentMessageOrigin {
                    kind,
                    sender_id: "agent-peter".into(),
                    sender_name: "Peter".into(),
                    message_id: "m1".into(),
                }),
                runtime_written: false,
                task_notification: None,
                extension_context: None,
            })
        };
        assert!(from(Some(AgentMessageKind::Group)).yields);
        assert!(!from(Some(AgentMessageKind::Message)).yields);
        assert!(!from(Some(AgentMessageKind::Ask)).yields);
        assert!(!from(None).yields);
    }
}
