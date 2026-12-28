//! Conversation Engine Service
//!
//! Handles chat conversations with the personal agent.
//! Invokes the LLM directly (no queue, no HTTP hop) and delivers
//! responses via the local `MessageDeliveryService`.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock};

use diesel::prelude::*;
use futures::future::{BoxFuture, try_join_all};
use futures::{FutureExt, StreamExt};
use indexmap::IndexMap;
use parking_lot::{Mutex, RwLock};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::ai::{GenerateTextOptions, Instructions, ModelMessage};
use crate::db::models::{ConversationMessage, MessageRole, MessageTrigger};
use crate::db::schema::conversation_messages::dsl as m;
use crate::invoke::invoke_stream;
use crate::lib::classification::get_gate_request;
use crate::lib::forwarded_sender::ForwardedSender;
use crate::lib::log_redaction::err_json;
use crate::lib::model_call::{ModelCallMeta, call_model};
use crate::lib::spend_context::{SpendContext, SpendSource, SpendSourceKind, with_spend_context};
use crate::lib::telemetry::{is_telemetry_enabled, langfuse_telemetry, track_event};
use crate::lib::tool_lifecycle::{
    ToolLifecycleEvent, ToolLifecycleEventType, ToolLifecycleListener,
};
use crate::prompts::agent_message_prompt::{agent_message_columns, render_agent_message};
use crate::prompts::context_builder::{ConversationMessage as HistoryRow, SteeringMessage};
use crate::prompts::relayed_message_prompt::RELAYED_TRIGGER_NAME;
use crate::prompts::resume_prompt::RESUMED_REPLY_NOTICE;
use crate::prompts::task_notification_prompt::TASK_NOTIFICATION_TRIGGER;
use crate::protocol::chat_protocol::TurnStep;
use crate::services::agent_workspace_service::AGENT_WORKSPACE_SERVICE;
use crate::services::attachment_service::ATTACHMENT_SERVICE;
use crate::services::channel_adapter_interface::{ChannelContext, ChannelName};
use crate::services::conversation_service::{
    AddedMessage, CONVERSATION_SERVICE, MessageInput, hidden_step_id, insert_hidden_after,
};
use crate::services::conversation_thread_activity_service::CONVERSATION_THREAD_ACTIVITY_SERVICE;
use crate::services::extensions::hooks::{Continuation, PromptOutcome, prompt_submit, turn_end};
use crate::services::generated_ui::generated_ui_schema::{
    ParsedSpec, SHOW_UI_TOOL_NAME, image_attachment_ids, parse_spec,
};
use crate::services::generated_ui::generated_ui_service::{
    GENERATED_UI_SERVICE, PRESS_TRIGGER_NAME,
};
use crate::services::groups::group_service::GROUP_SERVICE;
use crate::services::groups::group_threads::is_group_thread;
use crate::services::inline_image_placement::{
    PlacedImages, PlacementContext, place_inline_images,
};
use crate::services::llm_call_service::LlmCallPurpose;
use crate::services::message_delivery_service::{MESSAGE_DELIVERY_SERVICE, PublishOptions};
use crate::services::pending_work_service::{PENDING_WORK_SERVICE, PendingWorkKind};
use crate::services::question_cards::question_card_schema::ASK_QUESTIONS_TOOL_NAME;
use crate::services::question_cards::question_card_service::QUESTION_CARD_SERVICE;
use crate::services::thread_title_service::THREAD_TITLE_SERVICE;
use crate::services::thread_turn_service::{PendingMessage, THREAD_TURN_SERVICE, ThreadClaim};
use crate::support::{js, now_ms};
use crate::types::{
    AgentMessageOrigin, AnsweringMessages, HistoryReadListener, InvokeError, InvokeErrorType,
    InvokeMode, InvokeRequest, InvokeStep, PromptSource, ResumedReply, SteeringSource,
    StoredMessages, TaskNotificationOrigin, ToolCallRecord,
};
use crate::{log_error, log_info};

// ============================================================================
// Feedback gate tuning (channel-agnostic)
// ============================================================================

/// Per-thread cadence: prompt for feedback on the 1st user turn, then every
/// Nth user turn thereafter. Counts USER messages (one per turn), so multi-
/// step responses don't throw the rhythm off.
pub const FEEDBACK_CADENCE_N: i64 = 3;

/// The system prompt of the feedback-worthiness gate.
const FEEDBACK_GATE_PROMPT: &str = "You decide whether to ask the user to rate an agent's reply with thumbs up or down. A rating is useful only when the user can judge the substance of the reply.

Answer WORTHY for a substantive reply: an analysis, explanation, plan, code, investigation summary or recommendation, or anything else the user can find helpful or not.

Answer SKIP when a rating would be noise: a short acknowledgement (\"Done.\", \"On it.\"), a question back to the user, an error or a refusal, a trivial lookup or confirmation, or a progress update with no new conclusion.

Answer with one word: WORTHY or SKIP.";

// ============================================================================
// Turn steering
// ============================================================================

/// Aggregate of one `invoke_stream` pass, published as it streamed.
struct StreamedTurn {
    text: String,
    tool_calls: Vec<ToolCallRecord>,
    agent_message: Option<ConversationMessage>,
    /// Set when the turn ended on an error step, whose text is the published reply.
    error: Option<InvokeError>,
    /// The model's stream ended on its own, not by an abort, so the reply is the whole answer.
    completed: bool,
    /// The invocation stopped on its own signal: the chat's stop, or a stop of the
    /// computer it used.
    stopped: bool,
    images: TurnImages,
}

/// How the images and files of a turn's replies were shown.
#[derive(Debug, Clone, Copy, Default)]
struct TurnImages {
    inline: usize,
    /// Image references that show no image.
    missed: usize,
    /// Files delivered under a reply rather than in its text.
    attached: usize,
}

// ============================================================================
// Types
// ============================================================================

/// The shared-channel label of a thread, read again before each turn of an exchange.
pub type ChannelLabelFor =
    Arc<dyn Fn(String) -> BoxFuture<'static, anyhow::Result<Option<String>>> + Send + Sync>;

/// Where a chat message came from and how its reply is routed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatMetadata {
    /// The `name` of the adapter the message came through; the reply goes back there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<ChannelName>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_id: Option<String>,
    /// The channel's own thread the message was posted in, where the reply goes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_thread_id: Option<String>,
    /// The shared channel the message was posted in, as the system prompt names
    /// it. Set only for a message in a channel that several people read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_label: Option<String>,
    /// The sender's id in the originating channel, stored as-is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sender_external_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sender_name: Option<String>,
}

/// A message the caller already stored, by `accept_user_message`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StoredMessage {
    pub id: String,
    pub title_set: Option<String>,
}

#[derive(Clone, Default)]
pub struct ChatInput {
    pub user_id: String,
    pub agent_id: String,
    pub message: String,
    pub thread_id: Option<String>,
    /// Ids of already-stored attachments to link to this user message.
    pub attachment_ids: Option<Vec<String>>,
    /// Per-turn runtime notices injected into the system prompt (see `InvokeRequest`).
    pub runtime_notices: Option<Vec<String>>,
    /// Cancelling this token stops the in-flight LLM generation mid-turn.
    pub abort_signal: Option<CancellationToken>,
    pub on_tool_event: Option<ToolLifecycleListener>,
    /// Only hand this message to a turn already running on its thread; never start
    /// one. When no turn is live, nothing is stored and nothing is invoked, and the
    /// response comes back with `steered: Some(false)` — for transports that keep their
    /// own queue (the WS gateway) and want to fall back to it.
    pub steer_only: Option<bool>,
    /// The message is already stored, by `accept_user_message`, and this call only
    /// runs or steers the turn for it. A transport that must confirm a message the
    /// moment it is safe — before any turn, and whatever happens to the turn — stores
    /// first and hands the row over here.
    pub stored: Option<StoredMessage>,
    /// The exchange continues one a restart interrupted. `message` is the newest message it owes an answer.
    pub resumed: Option<ResumedReply>,
    /// Set when another agent of the project sent the message. It is stored as that
    /// agent's, and the model reads it as a colleague's request. Only the runtime's
    /// own agent-message route sets it: `metadata` can come from a request body.
    pub agent_message: Option<AgentMessageOrigin>,
    /// The runtime wrote this message in the person's name, so it leaves a waiting
    /// question card open. Only the runtime's own callers set it: `metadata` can
    /// come from a request body.
    pub runtime_written: bool,
    /// Set when the runtime wrote the message to report that a coding task the agent
    /// started in this conversation ended. `message` is the rendered notification,
    /// stored hidden from clients. Only `TASK_NOTIFICATION_SERVICE` sets it.
    pub task_notification: Option<TaskNotificationOrigin>,
    /// The shared-channel label of the thread, read again before each turn of the
    /// exchange, so a follow-up turn sees a person who first wrote during the turn
    /// before it. Takes precedence over `metadata.channel_label`.
    pub channel_label_for: Option<ChannelLabelFor>,
    pub metadata: Option<ChatMetadata>,
    /// What the extensions' `prompt-submit` hooks and the plugins' `UserPromptSubmit`
    /// handlers added to a message the caller stored, as the model reads it.
    pub extension_context: Option<String>,
}

/// The parts of a chat input that `accept_user_message` stores.
#[derive(Debug, Clone, Default)]
pub struct UserMessageInput {
    pub agent_id: String,
    pub user_id: String,
    pub message: String,
    pub attachment_ids: Option<Vec<String>>,
    pub metadata: Option<ChatMetadata>,
    pub agent_message: Option<AgentMessageOrigin>,
    /// See `ChatInput::runtime_written`.
    pub runtime_written: bool,
    /// See `ChatInput::task_notification`.
    pub task_notification: Option<TaskNotificationOrigin>,
    /// The message is the press of a generated UI button, which a channel that
    /// reads its history live merges from the stored rows.
    pub generated_ui_press: bool,
    /// What the extensions' `prompt-submit` hooks and the plugins' `UserPromptSubmit`
    /// handlers added, stored as a hidden row right after the message.
    pub extension_context: Option<String>,
}

/// The id of the row that holds what the `prompt-submit` hooks added to the
/// message `message_id`.
pub fn extension_context_id(message_id: &str) -> String {
    format!("extension-context-{message_id}")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatResponse {
    pub thread_id: String,
    /// Id of the agent message this call published, when it published one. Absent
    /// when there is nothing to point at: the turn was canceled before producing
    /// output, or this message was handed to a turn already running (`steered`) and
    /// that turn publishes the reply under its own call.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
    pub content: String,
    pub tool_calls: Vec<ToolCallRecord>,
    pub duration_ms: i64,
    /// The title just assigned to the thread from this message, else null.
    pub title_set: Option<String>,
    /// True when this message was handed to a turn already running on the thread
    /// rather than answered by a turn of its own — no LLM call was made here, and
    /// the reply streams out of that other turn (see `THREAD_TURN_SERVICE`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steered: Option<bool>,
    /// Why an extension refused the message, which the sender reads. Nothing was
    /// stored or answered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refused: Option<String>,
}

/// How an exchange on a thread ended, emitted as `turn_ended` before the thread stops working.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatTurnEnd {
    pub thread_id: String,
    pub cancelled: bool,
    /// Set when the agent could not answer: the exchange ended on an error reply, or failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<InvokeError>,
}

/// The step a chat turn is on changed. Emitted as `step_changed`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatStepChanged {
    pub thread_id: String,
    /// The step a tool call started, or `None` when the turn ended. A coalesced
    /// follow-up turn starts without a step, and work that keeps the thread running
    /// after the chat, such as a goal, reports none.
    pub step: Option<TurnStep>,
}

/// The message of chat work whose row is not stored yet.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatWorkMessage {
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachment_ids: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_message: Option<AgentMessageOrigin>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub runtime_written: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_notification: Option<TaskNotificationOrigin>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub generated_ui_press: bool,
    /// What the `prompt-submit` hooks added, which is stored with the message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extension_context: Option<String>,
}

/// A message owed an answer, as `pending_work` holds it: where its thread is and
/// how its reply is delivered.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatWork {
    pub thread_id: String,
    pub agent_id: String,
    pub user_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<ChatMetadata>,
    /// The message itself until its row is stored, so the boot stores it when a
    /// restart came first. `accept_user_message` writes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<ChatWorkMessage>,
    /// The tool calls the turn has made that no stored message holds yet: a step's
    /// calls are stored with the next text step. A resumed exchange stores them
    /// before its first turn, so that turn reads them as its own tool results.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unsaved: Option<Vec<ToolCallRecord>>,
    /// What the steps that made `unsaved` added to the model's conversation, so the
    /// resumed turn's history holds what the model read. The row is written again after
    /// every step, with the pictures those steps hold.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unsaved_messages: Option<StoredMessages>,
    /// The files the turn shared that no delivered reply holds yet: they go out with
    /// the turn's last reply. A resumed exchange's first reply delivers them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unsent_attachment_ids: Option<Vec<String>>,
}

/// What `pending_work` holds from before a message is stored until the exchange
/// that answers it ends. The row holds the message, so a restart before the
/// insert lands stores it at boot.
pub fn chat_work_for(input: &UserMessageInput, thread_id: &str) -> ChatWork {
    ChatWork {
        thread_id: thread_id.to_string(),
        agent_id: input.agent_id.clone(),
        user_id: input.user_id.clone(),
        metadata: input.metadata.clone(),
        message: Some(ChatWorkMessage {
            message: input.message.clone(),
            attachment_ids: input.attachment_ids.clone(),
            agent_message: input.agent_message.clone(),
            runtime_written: input.runtime_written,
            task_notification: input.task_notification.clone(),
            generated_ui_press: input.generated_ui_press,
            extension_context: input.extension_context.clone(),
        }),
        ..ChatWork::default()
    }
}

/// The attachments that chat work holds: the uploads of a message not linked yet,
/// and the files a turn shared that no reply delivered. The orphan sweep keeps them.
pub async fn attachments_held_by_chat_work() -> anyhow::Result<Vec<String>> {
    let rows = PENDING_WORK_SERVICE.rows(PendingWorkKind::Chat).await?;
    Ok(rows
        .into_iter()
        .filter_map(|row| serde_json::from_value::<ChatWork>(row.payload).ok())
        .flat_map(|work| {
            work.message
                .and_then(|message| message.attachment_ids)
                .unwrap_or_default()
                .into_iter()
                .chain(work.unsent_attachment_ids.unwrap_or_default())
        })
        .collect())
}

/// How many times the extensions' `turn-end` hooks and the plugins' `Stop` handlers
/// may continue one exchange.
const MAX_HOOK_CONTINUATIONS: usize = 3;

/// How the id of a report that a `turn-end` hook asked for starts.
const REPORT_ID_PREFIX: &str = "extension-continue-";

/// The id of a report that asks for the `number`th continuation of its exchange.
fn report_id(number: usize) -> String {
    format!("{REPORT_ID_PREFIX}{number}-{}", Uuid::new_v4())
}

/// Which continuation of its exchange the report `id` asks for, or `None` when `id`
/// names no report.
fn report_number(id: &str) -> Option<usize> {
    let (number, _) = id.strip_prefix(REPORT_ID_PREFIX)?.split_once('-')?;
    number.parse().ok()
}

/// How much of an unsaved tool call the pending-work row keeps: the newest calls, each cut.
const UNSAVED_MAX_CALLS: usize = 20;
const UNSAVED_MAX_CHARS: usize = 4_000;

fn cut(text: &str) -> String {
    if crate::support::js::len16(text) <= UNSAVED_MAX_CHARS {
        return text.to_string();
    }
    format!(
        "{}…",
        crate::support::js::slice16(text, 0, UNSAVED_MAX_CHARS)
    )
}

/// A message as a turn's prompt holds it: another agent's inside the tag that names that agent.
fn prompt_text(text: &str, origin: Option<&AgentMessageOrigin>) -> String {
    match origin {
        Some(origin) => render_agent_message(origin, text),
        None => text.to_string(),
    }
}

/// Who wrote the messages a turn answers: the person when any of them is theirs,
/// else other agents when any is theirs, else the runtime.
fn prompt_source_of<'a>(messages: impl IntoIterator<Item = &'a PendingMessage>) -> PromptSource {
    let messages: Vec<&PendingMessage> = messages.into_iter().collect();
    if messages
        .iter()
        .any(|m| m.agent_message.is_none() && m.task_notification.is_none())
    {
        return PromptSource::Person;
    }
    if messages.iter().any(|m| m.agent_message.is_some()) {
        PromptSource::Agent
    } else {
        PromptSource::Task
    }
}

/// A call's input with each long string in it cut, so it stays JSON and replays
/// with its arguments. Fails when a long input is not JSON.
fn cut_input(input: &str) -> anyhow::Result<String> {
    if crate::support::js::len16(input) <= UNSAVED_MAX_CHARS {
        return Ok(input.to_string());
    }
    let parsed: Value = serde_json::from_str(input)?;
    Ok(crate::support::js::stringify(&cut_strings(parsed)))
}

fn cut_strings(value: Value) -> Value {
    match value {
        Value::String(text) => Value::String(cut(&text)),
        Value::Array(items) => Value::Array(items.into_iter().map(cut_strings).collect()),
        Value::Object(entries) => Value::Object(
            entries
                .into_iter()
                .map(|(key, field)| (key, cut_strings(field)))
                .collect(),
        ),
        other => other,
    }
}

/// After each step: the tool calls no stored message holds yet, what their steps added
/// to the model's conversation, and the files no delivered reply holds yet.
type OnUnsaved =
    Arc<dyn Fn(Vec<ToolCallRecord>, Option<StoredMessages>, Vec<String>) + Send + Sync>;

/// One model invocation of an exchange.
struct StreamTurnParams {
    reply_id: Uuid,
    user_id: String,
    agent_id: String,
    thread_id: String,
    workspace_root: Option<String>,
    /// The user text this turn answers; also the feedback gate's input.
    prompt: String,
    /// Restate `prompt` as the trailing user message (coalesced follow-up).
    append_prompt: bool,
    /// Who wrote the messages the turn answers. Only a turn that answers the person may be rated.
    prompt_source: PromptSource,
    appended_message_ids: Vec<String>,
    /// Snapshot taken once inside the lock; gates intermediate delivery.
    verbose: bool,
    channel_context: Option<ChannelContext>,
    metadata: Option<ChatMetadata>,
    runtime_notices: Option<Vec<String>>,
    abort_signal: Option<CancellationToken>,
    on_tool_event: Option<ToolLifecycleListener>,
    on_unsaved: OnUnsaved,
    /// Files an interrupted turn shared, which this turn's reply delivers.
    unsent_attachment_ids: Option<Vec<String>>,
    /// Drained at every step boundary, so a message handed to the turn reaches
    /// the model on the next step.
    steering: SteeringSource,
    /// A handed-over message the history holds is answered from there.
    on_history_read: HistoryReadListener,
    /// The messages the current turn answers.
    answering: AnsweringMessages,
    prompt_message_id: Option<String>,
}

/// Receives each `turn_ended` event.
pub type TurnEndedListener = Arc<dyn Fn(&ChatTurnEnd) + Send + Sync>;

/// Receives each `step_changed` event.
pub type StepChangedListener = Arc<dyn Fn(&ChatStepChanged) + Send + Sync>;

/// The `turn_ended` events, an exchange on a thread ended, and the `step_changed`
/// events, the step of a chat turn changed.
#[derive(Default)]
pub struct ConversationEngineEvents {
    turn_ended: RwLock<Vec<TurnEndedListener>>,
    step_changed: RwLock<Vec<StepChangedListener>>,
}

impl ConversationEngineEvents {
    /// Call `listener` with every exchange that ends from now on.
    pub fn on_turn_ended(&self, listener: impl Fn(&ChatTurnEnd) + Send + Sync + 'static) {
        self.turn_ended.write().push(Arc::new(listener));
    }

    /// Hand `ended` to every listener, synchronously and in subscription order.
    pub fn emit_turn_ended(&self, ended: &ChatTurnEnd) {
        let listeners = self.turn_ended.read().clone();
        for listener in listeners {
            listener(ended);
        }
    }

    /// Call `listener` with every change of a chat turn's step from now on.
    pub(crate) fn on_step_changed(
        &self,
        listener: impl Fn(&ChatStepChanged) + Send + Sync + 'static,
    ) {
        self.step_changed.write().push(Arc::new(listener));
    }

    /// Hand `changed` to every listener, synchronously and in subscription order.
    fn emit_step_changed(&self, changed: &ChatStepChanged) {
        let listeners = self.step_changed.read().clone();
        for listener in listeners {
            listener(changed);
        }
    }
}

/// Reports a chat turn's step ended when the turn ends, however it ends.
struct StepEnded(String);

impl Drop for StepEnded {
    fn drop(&mut self) {
        CONVERSATION_ENGINE_SERVICE
            .events
            .emit_step_changed(&ChatStepChanged {
                thread_id: std::mem::take(&mut self.0),
                step: None,
            });
    }
}

/// The turn's tool listener: `caller`'s, and a `step_changed` event at the first
/// tool call of each step. The parallel calls of a step report it once.
fn step_reporter(thread_id: &str, caller: Option<ToolLifecycleListener>) -> ToolLifecycleListener {
    let thread_id = thread_id.to_string();
    let reported = AtomicUsize::new(0);
    Arc::new(move |event: ToolLifecycleEvent| {
        if event.kind == ToolLifecycleEventType::Started
            && reported.fetch_max(event.step, Ordering::SeqCst) < event.step
        {
            CONVERSATION_ENGINE_SERVICE
                .events
                .emit_step_changed(&ChatStepChanged {
                    thread_id: thread_id.clone(),
                    step: Some(TurnStep {
                        index: event.step,
                        tool: event.tool_name.clone(),
                    }),
                });
        }
        if let Some(caller) = &caller {
            caller(event);
        }
    })
}

// ============================================================================
// Conversation Engine Service
// ============================================================================

/// One way to stop an exchange: its abort token, and its claim, which stops
/// taking hand-overs at the stop.
struct Canceller {
    token: CancellationToken,
    claim: ThreadClaim,
}

impl Canceller {
    fn abort(&self) {
        self.token.cancel();
        self.claim.close();
    }
}

/// The messages an exchange owes an answer, and the rows its turns read.
#[derive(Default)]
struct Exchange {
    /// Every message this exchange answers. Each is owed an answer until the
    /// exchange ends, and a restart before then continues the exchange.
    owed: Vec<String>,
    /// The messages the current turn answers.
    turn_ids: Vec<String>,
    /// The rows this exchange's turns read as history, each with the files it held
    /// then. A message handed over that is among them reached the model there, so
    /// the turn answers it without injecting it again — even one offered after the
    /// read, as the chat socket does with a message it stored first. A row read
    /// before its files were linked to it has not: steering still sends those.
    read: HashMap<String, HashSet<String>>,
}

type SharedExchange = Arc<Mutex<Exchange>>;

/// Count `handed` as owed by the exchange and answered by the current turn.
fn take(exchange: &SharedExchange, handed: Vec<PendingMessage>) -> Vec<PendingMessage> {
    let mut exchange = exchange.lock();
    for message in &handed {
        exchange.owed.push(message.id.clone());
        exchange.turn_ids.push(message.id.clone());
    }
    handed
}

/// Whether the turn read `handed` as history, with every one of its files.
fn is_read(read: &HashMap<String, HashSet<String>>, handed: &PendingMessage) -> bool {
    read.get(&handed.id)
        .is_some_and(|files| handed.attachment_ids.iter().all(|id| files.contains(id)))
}

fn unread(exchange: &SharedExchange, handed: Vec<PendingMessage>) -> Vec<PendingMessage> {
    let exchange = exchange.lock();
    handed
        .into_iter()
        .filter(|message| !is_read(&exchange.read, message))
        .collect()
}

/// The chat work `pending_work` keeps, as JSON.
fn work_json(work: &ChatWork) -> Value {
    serde_json::to_value(work).expect("chat work serializes")
}

fn pending_call(call: ToolCallRecord) -> ToolCallRecord {
    ToolCallRecord {
        input: cut_input(&call.input).unwrap_or_else(|_| call.input.clone()),
        output: cut(&call.output),
        ..call
    }
}

/// A step can commit before the pending-work update. Skip the committed prefix
/// on restart, including when only some of the buffered steps made it to disk.
async fn store_resumed_steps(
    thread_id: &str,
    reply_id: Uuid,
    resumed: &ResumedReply,
) -> anyhow::Result<()> {
    let mut calls = resumed.unsaved.as_slice();
    if calls.is_empty() {
        return Ok(());
    }
    let thread = thread_id.to_owned();
    let ids = resumed.message_ids.clone();
    let rows = crate::db::run(move |conn| {
        let start = m::conversation_messages
            .filter(m::id.eq_any(ids))
            .order(m::created_at.asc())
            .select(m::created_at)
            .first::<chrono::DateTime<chrono::Utc>>(conn)?;
        Ok(m::conversation_messages
            .filter(m::thread_id.eq(thread))
            .filter(m::role.eq(MessageRole::Agent))
            .filter(m::created_at.gt(crate::db::sql_types::DbDateTime(start)))
            .filter(m::tool_calls.is_not_null())
            .order((m::created_at.asc(), m::id.asc()))
            .select((m::id, m::tool_calls))
            .load::<(String, Option<Value>)>(conn)?)
    })
    .await?;
    let mut messages = resumed.unsaved_messages.clone();
    for (id, value) in rows {
        let saved: Vec<_> = crate::types::stored_tool_calls(value.as_ref())
            .into_iter()
            .map(pending_call)
            .collect();
        if saved.is_empty() || !calls.starts_with(&saved) {
            continue;
        }
        if let Some(pending) = &mut messages {
            let stored = CONVERSATION_SERVICE
                .get_stored_messages(vec![id.clone()])
                .await?;
            if let Some(step) = stored.get(&id) {
                // A match includes the provider's original tool call ids.
                if !pending.messages.starts_with(&step.messages) {
                    continue;
                }
                pending.messages.drain(..step.messages.len());
                pending.steered.retain(|id| !step.steered.contains(id));
            } else {
                messages = None;
            }
        }
        calls = &calls[saved.len()..];
        if calls.is_empty() {
            return Ok(());
        }
    }

    let mut row = MessageInput::new("", MessageRole::Agent, MessageTrigger::UserInput);
    row.id = Some(hidden_step_id(reply_id));
    row.tool_calls = Some(serde_json::to_value(calls)?);
    row.model_messages = messages;
    row.internal_step = Some(true);
    CONVERSATION_SERVICE.add_message(thread_id, row).await?;
    Ok(())
}

/// Kept as a turn goes on the row of the first message it answers, which stays
/// until the turn's reply is out. A restart stores what the turn did before the
/// resumed turn reads its history, and delivers the files it shared.
fn record_unsaved(work: &ChatWork, key: &str) -> OnUnsaved {
    let (work, key) = (work.clone(), key.to_string());
    Arc::new(
        move |calls: Vec<ToolCallRecord>,
              messages: Option<StoredMessages>,
              attachment_ids: Vec<String>| {
            let skip = calls.len().saturating_sub(UNSAVED_MAX_CALLS);
            let unsaved: Vec<ToolCallRecord> =
                calls.into_iter().skip(skip).map(pending_call).collect();
            let mut kept = work.clone();
            if !unsaved.is_empty() {
                kept.unsaved = Some(unsaved);
            }
            // Keep the exact copy only when the whole call list fits. A large
            // screenshot or document falls back to the bounded tool records.
            kept.unsaved_messages = messages.filter(|record| {
                skip == 0
                    && serde_json::to_vec(record)
                        .is_ok_and(|bytes| bytes.len() <= UNSAVED_MAX_CALLS * UNSAVED_MAX_CHARS)
            });
            if !attachment_ids.is_empty() {
                kept.unsent_attachment_ids = Some(attachment_ids);
            }
            PENDING_WORK_SERVICE.update(PendingWorkKind::Chat, &key, work_json(&kept));
        },
    )
}

/// A response with no turn of its own.
fn no_turn(
    thread_id: String,
    started: i64,
    title_set: Option<String>,
    steered: bool,
) -> ChatResponse {
    ChatResponse {
        thread_id,
        message_id: None,
        content: String::new(),
        tool_calls: Vec::new(),
        duration_ms: now_ms() - started,
        title_set,
        steered: Some(steered),
        refused: None,
    }
}

fn non_empty<T: Clone>(items: &[T]) -> Option<Vec<T>> {
    (!items.is_empty()).then(|| items.to_vec())
}

pub struct ConversationEngineService {
    pub events: ConversationEngineEvents,
    /// How to stop each exchange running on a thread, whoever started it. A person
    /// can stop the agent from any client, and a turn the runtime began itself — the
    /// continuation after a computer help request — is theirs to stop too.
    cancellers: Mutex<HashMap<String, HashMap<u64, Canceller>>>,
    next_canceller: AtomicU64,
}

impl ConversationEngineService {
    pub fn new() -> Self {
        Self {
            events: ConversationEngineEvents::default(),
            cancellers: Mutex::new(HashMap::new()),
            next_canceller: AtomicU64::new(0),
        }
    }

    /// Stop every exchange on a thread. Answers whether there was one to stop.
    ///
    /// A turn cancelled this way does not start another for messages still waiting
    /// on it; those stay in history, as after any cancel.
    pub fn cancel(&self, thread_id: &str) -> bool {
        let cancellers = self.cancellers.lock();
        let Some(running) = cancellers.get(thread_id).filter(|set| !set.is_empty()) else {
            return false;
        };
        for canceller in running.values() {
            canceller.abort();
        }
        true
    }

    /// Hold a way to stop an exchange on `thread_id`, under the id
    /// `unregister_canceller` takes.
    fn register_canceller(&self, thread_id: &str, canceller: Canceller) -> u64 {
        let id = self.next_canceller.fetch_add(1, Ordering::Relaxed);
        self.cancellers
            .lock()
            .entry(thread_id.to_string())
            .or_default()
            .insert(id, canceller);
        id
    }

    fn unregister_canceller(&self, thread_id: &str, id: u64) {
        let mut cancellers = self.cancellers.lock();
        if let Some(set) = cancellers.get_mut(thread_id) {
            set.remove(&id);
            if set.is_empty() {
                cancellers.remove(thread_id);
            }
        }
    }

    /// Single place deciding whether to ask the user for 👍/👎 feedback on the
    /// current turn. Gates run cheap→expensive; all must pass:
    ///
    /// 1. Telemetry enabled. Feedback clicks are emitted via `track_event`, which
    ///    is a no-op when `OTEL_EXPORTER_OTLP_ENDPOINT` is unset. Showing buttons
    ///    in that state would silently drop the rating and waste a classifier call.
    /// 2. Per-thread cadence: show on the 1st user turn, then every Nth turn.
    ///    Counts the person's messages (one per turn) rather than AGENT messages
    ///    (one per text-producing step), so multi-step responses don't throw the
    ///    cadence off. Another agent's message and a hidden row the runtime wrote
    ///    for the model are not the person's. The current turn's user message has
    ///    already been stored by the caller, so `user_count` is 1 on the very
    ///    first turn — hence `(n - 1) % N == 0`.
    /// 3. Classifier judgment: the configured classification model rates
    ///    whether the reply is substantive enough that a thumbs-up/down signal
    ///    would be meaningful (see `is_response_worthy_of_feedback`). Fail-closed —
    ///    if the classifier errors out we hide the buttons and log, rather than
    ///    spamming the user with feedback prompts during a provider outage.
    ///
    /// Channel-agnostic: adapters decide whether to render the prompt.
    async fn should_show_feedback(
        &self,
        thread_id: &str,
        user_message: &str,
        terminal_text: Option<&str>,
        user_id: &str,
        abort_signal: Option<&CancellationToken>,
    ) -> anyhow::Result<bool> {
        if !is_telemetry_enabled() {
            return Ok(false);
        }
        let Some(terminal_text) = terminal_text.filter(|text| !text.is_empty()) else {
            return Ok(false);
        };

        let id = thread_id.to_string();
        let user_count: i64 = crate::db::run(move |conn| {
            Ok(m::conversation_messages
                .filter(m::thread_id.eq(id))
                .filter(m::role.eq(MessageRole::User))
                .filter(m::triggered_by.eq(MessageTrigger::UserInput))
                // Without a copy the runtime has not received from its author.
                .filter(
                    m::trigger_name
                        .is_null()
                        .or(m::trigger_name.ne(RELAYED_TRIGGER_NAME)),
                )
                .filter(m::internal_step.eq(false))
                .count()
                .get_result(conn)?)
        })
        .await?;
        if user_count == 0 || (user_count - 1) % FEEDBACK_CADENCE_N != 0 {
            return Ok(false);
        }

        Ok(self
            .is_response_worthy_of_feedback(
                thread_id,
                user_message,
                terminal_text,
                user_id,
                abort_signal,
            )
            .await)
    }

    /// Binary classifier: is `agent_response` a substantive reply where a user
    /// thumbs-up/down carries useful signal? Returns `false` (fail-closed) on any
    /// classifier error — a broken/unroutable classifier should not cause us to
    /// show feedback on every reply. The verdict is logged as
    /// `[Feedback:Gate] Decision: <text> (worthy=<bool>)`.
    async fn is_response_worthy_of_feedback(
        &self,
        thread_id: &str,
        user_message: &str,
        agent_response: &str,
        user_id: &str,
        abort_signal: Option<&CancellationToken>,
    ) -> bool {
        let result = async {
            let gate = get_gate_request()?;
            let mut params = GenerateTextOptions::new(gate.model);
            params.provider_options = Some(gate.provider_options);
            params.system = Some(Instructions::from(FEEDBACK_GATE_PROMPT));
            params.messages = Some(vec![ModelMessage::user(format!(
                "## User message\n{user_message}\n\n## Agent reply\n{agent_response}"
            ))]);
            // 16 is the OpenAI Responses API minimum (a cap — the verdict is one word).
            params.max_output_tokens = Some(16);
            params.temperature = gate.sampling_params.temperature;
            params.abort_signal = abort_signal.cloned();
            let identifiers: IndexMap<String, String> =
                [("userId".to_string(), user_id.to_string())]
                    .into_iter()
                    .collect();
            let telemetry = langfuse_telemetry("feedback-worthiness-gate", Some(identifiers), None);
            params.telemetry = telemetry.experimental_telemetry;
            if let Some(context) = telemetry.runtime_context {
                for (key, value) in context {
                    params.runtime_context.insert(key, Value::String(value));
                }
            }
            let mut meta = ModelCallMeta::new(LlmCallPurpose::FeedbackGate);
            meta.thread_id = Some(thread_id.to_string());
            call_model(meta, params).await
        }
        .await;
        match result {
            Ok(result) => {
                let text = result.text();
                let verdict = js::trim(&text);
                let worthy = verdict.to_uppercase().starts_with("WORTHY");
                log_info!("[Feedback:Gate] Decision: {} (worthy={})", verdict, worthy);
                worthy
            }
            Err(error) => {
                log_error!(
                    json!({ "err": err_json(&error) }),
                    "[Feedback:Gate] Gate call failed, suppressing feedback"
                );
                false
            }
        }
    }

    /// Answer a chat message: store it, then run its exchange — the first turn and
    /// any coalesced follow-ups — on the thread, or hand it to the turn that already
    /// owns the thread (`steered`).
    pub async fn chat(&self, input: ChatInput) -> anyhow::Result<ChatResponse> {
        let start_time = now_ms();
        let agent_id = input.agent_id.clone();
        let user_id = input.user_id.clone();
        let message = input.message.clone();
        let metadata = input.metadata.clone();
        let agent_origin = input.agent_message.clone();

        // Get or create the thread, capturing its persisted workspace root so shell
        // tools run with the thread's cwd (falling back to the global root when
        // unset — see resolve_workspace).
        let requested = input.thread_id.clone().filter(|id| !id.is_empty());
        let (thread_id, workspace_root) = match requested {
            Some(requested) => {
                let thread_id = CONVERSATION_SERVICE.writable_thread_id(&requested).await?;
                let root = CONVERSATION_SERVICE
                    .get_thread_workspace_root(&thread_id)
                    .await?;
                (thread_id, root)
            }
            None => {
                let thread = CONVERSATION_SERVICE
                    .get_or_create_latest_thread(&agent_id, &user_id)
                    .await?;
                (thread.id, thread.workspace_root)
            }
        };

        // The extensions' `prompt-submit` hooks and the plugins' `UserPromptSubmit`
        // handlers see a message from the person or from another agent before anything
        // stores it. A caller that stored the message
        // asked them first and passes on what they added.
        let screened = input.stored.is_none()
            && input.resumed.is_none()
            && !input.runtime_written
            && input.task_notification.is_none();
        let extension_context = if screened {
            let source = match &agent_origin {
                Some(_) => PromptSource::Agent,
                None => PromptSource::Person,
            };
            match prompt_submit(&thread_id, &message, source).await {
                PromptOutcome::Pass { context } => context,
                PromptOutcome::Refused(reason) => {
                    return Ok(ChatResponse {
                        steered: None,
                        refused: Some(reason),
                        ..no_turn(thread_id, start_time, None, false)
                    });
                }
            }
        } else {
            input.extension_context.clone()
        };

        // A turn may already own this thread — the user sent this while the agent was
        // working. Hand it over instead of starting a second turn: that turn picks
        // the message up at its next step boundary, so the user can redirect work in
        // flight. Queuing a turn of its own would instead leave the history ending on
        // the running turn's replies, which the provider rejects as assistant prefill
        // (see thread_turn_service.rs).
        //
        // Otherwise this call takes the thread, and does so here — synchronously,
        // before it stores anything or waits for the mutex. Hand-over and claim are
        // one act, so a message arriving during our own setup finds the thread taken
        // and is handed to us instead of starting a turn that would race us. Files
        // travel as ids: whoever takes the message loads their bytes on its own side.
        //
        // Transports with their own queue (the WS gateway) ask steer-only: hand over
        // to a turn that owns the thread, but never take the thread themselves. When
        // nothing owns it, nothing is stored and nothing is invoked, so they queue the
        // message exactly as before.
        // Held as one value so a failed store can name it again and withdraw it. The
        // id is chosen now, before the store, because a hand-over happens first.
        let message_id = input
            .stored
            .as_ref()
            .map_or_else(|| Uuid::new_v4().to_string(), |stored| stored.id.clone());
        let pending = PendingMessage {
            id: message_id.clone(),
            text: message.clone(),
            attachment_ids: input.attachment_ids.clone().unwrap_or_default(),
            agent_message: agent_origin.clone(),
            task_notification: input.task_notification.clone(),
            sender: input.metadata.as_ref().and_then(|metadata| {
                Some(ForwardedSender {
                    id: metadata.sender_external_id.clone()?,
                    name: metadata.sender_name.clone()?,
                })
            }),
            context: extension_context.clone(),
        };
        let steer_only = input.steer_only == Some(true);
        // A reply a restart interrupted is never handed over: what its exchange stores
        // and delivers first belongs to that exchange alone, so it waits for the thread.
        let claim = if steer_only {
            None
        } else if let Some(resumed) = &input.resumed {
            let request_id = resumed.message_ids.first().map_or("", String::as_str);
            Some(
                THREAD_TURN_SERVICE
                    .claim_when_free(&thread_id, request_id)
                    .await,
            )
        } else {
            THREAD_TURN_SERVICE.claim_or_offer(&thread_id, pending.clone())
        };

        if steer_only
            && (input.resumed.is_some() || !THREAD_TURN_SERVICE.offer(&thread_id, pending.clone()))
        {
            return Ok(no_turn(
                thread_id,
                start_time,
                input
                    .stored
                    .as_ref()
                    .and_then(|stored| stored.title_set.clone()),
                false,
            ));
        }

        // Store the message now rather than after taking the mutex, so its row keeps
        // its arrival order relative to messages handed to other turns. On the owning
        // path the wait lands inside `claim.run()`, where a failed write releases the
        // thread instead of leaving it taken forever. A message the caller already
        // stored is not written again.
        let stored: JoinHandle<anyhow::Result<Option<String>>> = match &input.stored {
            Some(stored) => {
                let title_set = stored.title_set.clone();
                tokio::spawn(async move { Ok(title_set) })
            }
            None => {
                let user_message = UserMessageInput {
                    agent_id: agent_id.clone(),
                    user_id: user_id.clone(),
                    message: message.clone(),
                    attachment_ids: input.attachment_ids.clone(),
                    metadata: metadata.clone(),
                    agent_message: agent_origin.clone(),
                    runtime_written: input.runtime_written,
                    task_notification: input.task_notification.clone(),
                    generated_ui_press: false,
                    extension_context,
                };
                let (thread_id, message_id) = (thread_id.clone(), message_id.clone());
                tokio::spawn(async move {
                    Ok(CONVERSATION_ENGINE_SERVICE
                        .accept_user_message(&user_message, &thread_id, Some(&message_id))
                        .await?
                        .title_set)
                })
            }
        };
        let stored = async move {
            stored
                .await
                .map_err(|error| anyhow::anyhow!("storing the message stopped: {error}"))?
        };

        let Some(claim) = claim else {
            let title_set = match stored.await {
                Ok(title_set) => title_set,
                Err(error) => {
                    // The message is already in the owning turn's inbox — it had to go
                    // there in the same act as the decision. Now the write has failed,
                    // so take it back: left there, the turn would answer text that never
                    // became history, and the next turn would read a reply to nothing.
                    if !THREAD_TURN_SERVICE.withdraw(&thread_id, &pending) {
                        log_error!(
                            "Thread {}: storing a handed-over message failed after the running turn took it; its reply will have no user message in history",
                            thread_id
                        );
                    }
                    return Err(error);
                }
            };
            log_info!(
                "Handed the message to the turn that owns thread {} ({} message(s) pending) instead of starting a new one",
                thread_id,
                THREAD_TURN_SERVICE.pending_count(&thread_id)
            );
            return Ok(no_turn(thread_id, start_time, title_set, true));
        };

        // Build the channel context for delivery — it scopes the response to the
        // originating channel. `channel_id` and `channel_thread_id` may be unset (a
        // direct message), and the adapter then routes to the user's own conversation.
        let channel_context = metadata
            .as_ref()
            .and_then(|metadata| metadata.channel.map(|channel| (channel, metadata)))
            .map(|(channel, metadata)| ChannelContext {
                channel,
                channel_id: metadata.channel_id.clone(),
                channel_thread_id: metadata.channel_thread_id.clone(),
                thread_id: thread_id.clone(),
                include_feedback: None,
            });

        let mut response_texts: Vec<String> = Vec::new();
        let mut all_tool_calls: Vec<ToolCallRecord> = Vec::new();
        let mut agent_message: Option<ConversationMessage> = None;
        let mut turn_error: Option<InvokeError> = None;
        let mut verbose = false;
        let mut images = TurnImages::default();
        let mut title_set: Option<String> = None;
        let initially_owed = match &input.resumed {
            Some(resumed) => resumed.message_ids.clone(),
            None => vec![message_id.clone()],
        };
        let exchange: SharedExchange = Arc::new(Mutex::new(Exchange {
            owed: initially_owed.clone(),
            turn_ids: initially_owed,
            read: HashMap::new(),
        }));
        // The messages a turn answered in full: its stream ended on its own, so its
        // reply goes out even when a shutdown starts during the delivery.
        let mut answered: Vec<String> = Vec::new();
        let work = ChatWork {
            thread_id: thread_id.clone(),
            agent_id: agent_id.clone(),
            user_id: user_id.clone(),
            metadata: metadata.clone(),
            ..ChatWork::default()
        };
        let mut unsent_attachment_ids = input
            .resumed
            .as_ref()
            .map(|resumed| resumed.unsent_attachment_ids.clone())
            .unwrap_or_default();

        // Hold the thread for the whole exchange — the first turn and any coalesced
        // follow-ups — so a background goal turn can't interleave between them.
        // A `create_goal` call made during this turn kicks its loop fire-and-forget;
        // that loop's first turn queues behind this and runs once we release.
        //
        // The thread is working from here, and a turn that waits for the mutex is part of
        // that work. invoke_stream marks the thread too, which covers turns that do not
        // come through the engine.
        let end_activity = CONVERSATION_THREAD_ACTIVITY_SERVICE.begin_thread(&thread_id, &user_id);
        let controller = CancellationToken::new();
        // A cancelled exchange takes no more hand-overs, so a message sent after the
        // stop gets a turn of its own. A shutdown stops the exchange too. Its messages
        // stay owed, so the next boot continues it.
        let shutdown = PENDING_WORK_SERVICE.shutdown_signal();
        let stopped_already = input
            .abort_signal
            .as_ref()
            .is_some_and(|s| s.is_cancelled())
            || shutdown.is_cancelled();
        if stopped_already {
            controller.cancel();
            claim.close();
        }
        let stopper = (!stopped_already).then(|| {
            let (controller, claim) = (controller.clone(), claim.clone());
            let (abort_signal, shutdown) = (input.abort_signal.clone(), shutdown.clone());
            tokio::spawn(async move {
                let aborted = async {
                    match abort_signal {
                        Some(signal) => signal.cancelled().await,
                        None => std::future::pending().await,
                    }
                };
                tokio::select! {
                    _ = controller.cancelled() => {}
                    _ = aborted => controller.cancel(),
                    _ = shutdown.cancelled() => controller.cancel(),
                }
                claim.close();
            })
        });
        let canceller = self.register_canceller(
            &thread_id,
            Canceller {
                token: controller.clone(),
                claim: claim.clone(),
            },
        );
        let abort_signal = controller.clone();
        let mut store_failed = false;

        let ran = claim
            .run(async {
                let turns = async {
                    title_set = match stored.await {
                        Ok(title_set) => title_set,
                        Err(error) => {
                            store_failed = true;
                            return Err(error);
                        }
                    };

                    let mut reply_id = Uuid::new_v4();
                    if let Some(resumed) = &input.resumed {
                        if let Some(first) = resumed.message_ids.first()
                            && let Some(id) = CONVERSATION_SERVICE
                                .pending_reply_id(&thread_id, first)
                                .await?
                        {
                            reply_id = id;
                        }
                        store_resumed_steps(&thread_id, reply_id, resumed).await?;
                        // The first row takes every owed file before the others give theirs up.
                        let owed = exchange.lock().owed.clone();
                        if let Some(first) = owed.first() {
                            record_unsaved(&work, first)(
                                Vec::new(),
                                None,
                                unsent_attachment_ids.clone(),
                            );
                        }
                        PENDING_WORK_SERVICE.flush().await;
                        for key in owed.iter().skip(1) {
                            PENDING_WORK_SERVICE.update(
                                PendingWorkKind::Chat,
                                key,
                                work_json(&work),
                            );
                        }
                        // The notice is the history's last message, stored like the recalled
                        // memories: every later turn replays it, so the cached prefix holds.
                        let mut notice = MessageInput::new(
                            RESUMED_REPLY_NOTICE,
                            MessageRole::User,
                            MessageTrigger::UserInput,
                        );
                        notice.internal_step = Some(true);
                        CONVERSATION_SERVICE.add_message(&thread_id, notice).await?;
                    }

                    // Snapshot the verbose flag once inside the lock and thread it through
                    // the whole exchange (InvokeRequest → context → delivery gating in
                    // stream_turn), so prompt construction and delivery never diverge if it
                    // is toggled mid-turn — including across any coalesced follow-up.
                    verbose = AGENT_WORKSPACE_SERVICE.get_agent().await?.verbose;

                    let mut prompt = prompt_text(&message, agent_origin.as_ref());
                    let mut append_prompt = false;
                    // Feedback is the person's to give, on a reply to something they asked.
                    let mut prompt_source = prompt_source_of([&pending]);
                    let mut appended_message_ids: Vec<String> = Vec::new();
                    // A resumed exchange stores rows after its message on purpose, and its
                    // history ends on the resume notice.
                    let mut prompt_message_id = input.resumed.is_none().then(|| message_id.clone());
                    // Notices describe events from preparing *this* message (e.g. an
                    // attachment that failed to download), so they belong to the first
                    // turn only — repeating them in a follow-up would re-report stale events.
                    let mut runtime_notices = input.runtime_notices.clone();
                    // The model calls of a turn are spent on the first message it answers.
                    // A message steered into the turn joins that message's request.
                    let mut request_id = exchange.lock().owed.first().cloned().unwrap_or_default();
                    // How often the hooks continued this exchange, and whether the turn
                    // answers what a `turn-end` hook asked. A report that a restart left
                    // owed says both in its id.
                    let mut continuations = input
                        .resumed
                        .iter()
                        .flat_map(|resumed| &resumed.message_ids)
                        .filter_map(|id| report_number(id))
                        .max()
                        .unwrap_or(0);
                    let mut continuation = continuations > 0;

                    loop {
                        let turn_metadata = match &input.channel_label_for {
                            Some(label_for) => Some(ChatMetadata {
                                channel_label: label_for(thread_id.clone()).await?,
                                ..metadata.clone().unwrap_or_default()
                            }),
                            None => metadata.clone(),
                        };
                        let first_turn_id = exchange.lock().turn_ids.first().cloned();
                        let on_unsaved: OnUnsaved = match &first_turn_id {
                            Some(key) => record_unsaved(&work, key),
                            None => Arc::new(
                                |_: Vec<ToolCallRecord>,
                                 _: Option<StoredMessages>,
                                 _: Vec<String>| {},
                            ),
                        };
                        // Drained at every step boundary, so a message handed to us —
                        // even one that arrived while we were still storing or waiting for
                        // the mutex — reaches the model on the next step.
                        let steering: SteeringSource = {
                            let (claim, exchange) = (claim.clone(), Arc::clone(&exchange));
                            Arc::new(move || {
                                let handed = claim.drain(None).unwrap_or_default();
                                let handed = unread(&exchange, take(&exchange, handed));
                                async move {
                                    match CONVERSATION_ENGINE_SERVICE.load_steering(handed).await {
                                        Ok(messages) => messages,
                                        Err(error) => {
                                            log_error!(
                                                json!({ "err": err_json(&error) }),
                                                "Could not read the files of a mid-turn message"
                                            );
                                            Vec::new()
                                        }
                                    }
                                }
                                .boxed()
                            })
                        };
                        // A handed-over message the history holds is answered from there.
                        let on_history_read: HistoryReadListener = {
                            let (claim, exchange) = (claim.clone(), Arc::clone(&exchange));
                            Arc::new(move |rows: &[HistoryRow]| {
                                let read = {
                                    let mut state = exchange.lock();
                                    for row in rows {
                                        let files = row
                                            .attachments
                                            .iter()
                                            .flatten()
                                            .map(|attachment| attachment.id.clone())
                                            .collect();
                                        state.read.insert(row.id.clone(), files);
                                    }
                                    state.read.clone()
                                };
                                let selected = |handed: &PendingMessage| is_read(&read, handed);
                                take(&exchange, claim.drain(Some(&selected)).unwrap_or_default());
                            })
                        };
                        let answering: AnsweringMessages = {
                            let exchange = Arc::clone(&exchange);
                            Arc::new(move || exchange.lock().turn_ids.clone())
                        };
                        let spend = SpendContext {
                            request_id: request_id.clone(),
                            thread_id: Some(thread_id.clone()),
                            source: Some(SpendSource::of(SpendSourceKind::Chat)),
                        };
                        // Boxed, so the turn's future does not grow the exchange's.
                        let streamed = with_spend_context(
                            spend,
                            self.stream_turn(StreamTurnParams {
                                reply_id,
                                user_id: user_id.clone(),
                                agent_id: agent_id.clone(),
                                thread_id: thread_id.clone(),
                                workspace_root: workspace_root.clone(),
                                prompt: prompt.clone(),
                                append_prompt,
                                prompt_source,
                                appended_message_ids: appended_message_ids.clone(),
                                verbose,
                                channel_context: channel_context.clone(),
                                metadata: turn_metadata,
                                runtime_notices: runtime_notices.clone(),
                                abort_signal: Some(abort_signal.clone()),
                                on_tool_event: input.on_tool_event.clone(),
                                on_unsaved,
                                unsent_attachment_ids: Some(std::mem::take(
                                    &mut unsent_attachment_ids,
                                )),
                                steering,
                                on_history_read,
                                answering,
                                prompt_message_id: prompt_message_id.clone(),
                            })
                            .boxed(),
                        )
                        .await?;

                        if !streamed.text.is_empty() {
                            response_texts.push(streamed.text);
                        }
                        images.inline += streamed.images.inline;
                        images.missed += streamed.images.missed;
                        images.attached += streamed.images.attached;
                        all_tool_calls.extend(streamed.tool_calls);
                        if streamed.agent_message.is_some() {
                            agent_message = streamed.agent_message;
                        }
                        turn_error = streamed.error;
                        {
                            let mut state = exchange.lock();
                            let turn_ids = std::mem::take(&mut state.turn_ids);
                            if streamed.completed {
                                answered.extend(turn_ids);
                            }
                        }

                        // A cancelled turn must not auto-start another one — the user
                        // asked to stop. Anything still pending is cleared when the claim
                        // releases, and stays in history for the next turn.
                        if abort_signal.is_cancelled() {
                            break;
                        }

                        // A turn that ended normally asks the extensions' `turn-end`
                        // hooks and the plugins' `Stop` handlers whether the agent goes
                        // on. Their reasons are stored as the runtime's reports, so the
                        // follow-up below answers them and a restart before then does too.
                        let continued = if streamed.completed
                            && !streamed.stopped
                            && turn_error.is_none()
                            && continuations < MAX_HOOK_CONTINUATIONS
                        {
                            let reasons = turn_end(
                                &thread_id,
                                prompt_source,
                                continuation,
                                Some(&abort_signal),
                            )
                            .await;
                            // A stop while the hooks answer ends the exchange as well.
                            if abort_signal.is_cancelled() {
                                break;
                            }
                            self.store_continuations(
                                &thread_id,
                                &agent_id,
                                &user_id,
                                metadata.as_ref(),
                                continuations + 1,
                                reasons,
                            )
                            .await?
                        } else {
                            Vec::new()
                        };
                        continuation = !continued.is_empty();
                        continuations += usize::from(continuation);
                        let continued_ids: Vec<String> =
                            continued.iter().map(|report| report.id.clone()).collect();

                        // Messages that landed after the last step boundary never reached
                        // the model. Answer them in ONE coalesced follow-up rather than a
                        // turn each, restating them as the trailing user message (see
                        // `append_prompt`).
                        //
                        // An empty inbox ends the exchange and releases the thread in the
                        // same synchronous act, so no message can be handed to a claim
                        // that is about to end — the next one starts a turn of its own.
                        // A continuation keeps the thread for the follow-up.
                        //
                        // A message the turn read as history it has answered. An inbox that
                        // held only those is asked again, so the claim releases when
                        // nothing else waits.
                        let handed = if continuation {
                            let mut handed = take(&exchange, claim.drain(None).unwrap_or_default());
                            handed.extend(take(&exchange, continued));
                            handed
                        } else {
                            let mut handed = take(&exchange, claim.drain_or_release()?);
                            while !handed.is_empty() && unread(&exchange, handed.clone()).is_empty()
                            {
                                handed = take(&exchange, claim.drain_or_release()?);
                            }
                            handed
                        };
                        let leftover = unread(&exchange, handed);
                        if leftover.is_empty() {
                            break;
                        }

                        // Text only: any files these carried are already linked to their
                        // stored message rows, so the follow-up's context build picks
                        // them up.
                        prompt = leftover
                            .iter()
                            .map(|p| prompt_text(&p.text, p.agent_message.as_ref()))
                            .collect::<Vec<_>>()
                            .join("\n\n");
                        // A report a `turn-end` hook asked for is stored after the reply,
                        // so the follow-up's history ends on it. Only a message stored
                        // before the reply is restated.
                        append_prompt = leftover.iter().any(|p| !continued_ids.contains(&p.id));
                        prompt_source = prompt_source_of(&leftover);
                        appended_message_ids = leftover.iter().map(|p| p.id.clone()).collect();
                        reply_id = Uuid::new_v4();
                        request_id = leftover[0].id.clone();
                        claim.record_request(&request_id);
                        prompt_message_id = None;
                        runtime_notices = None;
                    }
                    Ok::<(), anyhow::Error>(())
                }
                .await;
                // A cancel or a failure ends the exchange with messages no turn took.
                // They stay in history unanswered, as after any cancel, and are owed
                // nothing.
                take(&exchange, claim.end());
                turns
            })
            .await;

        match &ran {
            Ok(()) => self.events.emit_turn_ended(&ChatTurnEnd {
                thread_id: thread_id.clone(),
                cancelled: abort_signal.is_cancelled(),
                error: turn_error.clone(),
            }),
            // A failure, such as a reply that cannot be stored, leaves the user
            // without an answer.
            Err(_) => self.events.emit_turn_ended(&ChatTurnEnd {
                thread_id: thread_id.clone(),
                cancelled: abort_signal.is_cancelled(),
                error: Some(turn_error.clone().unwrap_or(InvokeError {
                    kind: InvokeErrorType::Generic,
                    detail: None,
                })),
            }),
        }
        // A shutdown keeps the rows of the messages no turn answered in full, and the
        // next boot answers them. Any other end removes the rows, except the row of a
        // message that could not be stored. The next boot stores and answers that
        // message, so a caller who sent it again gets two replies.
        let owed = exchange.lock().owed.clone();
        PENDING_WORK_SERVICE.finish(
            PendingWorkKind::Chat,
            if shutdown.is_cancelled() {
                answered
            } else {
                owed.into_iter()
                    .filter(|id| !(store_failed && *id == message_id))
                    .collect()
            },
        );
        self.unregister_canceller(&thread_id, canceller);
        if let Some(stopper) = stopper {
            stopper.abort();
        }
        end_activity.end();
        ran?;

        let response = response_texts.join("\n\n");

        let mut props = IndexMap::new();
        props.insert("agent.id".to_string(), agent_id.clone());
        props.insert("thread.id".to_string(), thread_id.clone());
        props.insert(
            "channel.type".to_string(),
            metadata
                .as_ref()
                .and_then(|metadata| metadata.channel)
                .map_or("api", |channel| channel.as_str())
                .to_string(),
        );
        props.insert(
            "chat.duration_ms".to_string(),
            (now_ms() - start_time).to_string(),
        );
        props.insert(
            "chat.tool_calls".to_string(),
            all_tool_calls.len().to_string(),
        );
        props.insert(
            "chat.response_chars".to_string(),
            js::len16(&response).to_string(),
        );
        props.insert("chat.verbose".to_string(), verbose.to_string());
        props.insert("chat.inline_images".to_string(), images.inline.to_string());
        props.insert(
            "chat.inline_image_misses".to_string(),
            images.missed.to_string(),
        );
        props.insert(
            "chat.attached_files".to_string(),
            images.attached.to_string(),
        );
        track_event("chat message handled", Some(&user_id), Some(props));

        Ok(ChatResponse {
            thread_id,
            // Absent when the turn was cancelled before producing anything, so no
            // message was published.
            message_id: agent_message.map(|message| message.id),
            content: response,
            tool_calls: all_tool_calls,
            duration_ms: now_ms() - start_time,
            title_set,
            steered: None,
            refused: None,
        })
    }

    /// Store an incoming user message and do the per-message side work that belongs
    /// to it whether or not it gets a turn of its own: naming a new thread, linking
    /// any uploaded files, and showing it on every client of a channel that shows
    /// the whole conversation.
    ///
    /// The one place a user message is written. The chat socket calls it directly,
    /// before any turn, so it can confirm the message the moment it is stored; every
    /// other caller reaches it through `chat()`. `id`, when given, becomes the row's
    /// id — see `MessageInput::id`.
    pub async fn accept_user_message(
        &self,
        input: &UserMessageInput,
        thread_id: &str,
        id: Option<&str>,
    ) -> anyhow::Result<AddedMessage> {
        let message_id = id.map_or_else(|| Uuid::new_v4().to_string(), str::to_string);

        // Owed an answer from before it is stored until the exchange that answers it
        // ends, so no restart in between loses it.
        PENDING_WORK_SERVICE
            .begin(
                PendingWorkKind::Chat,
                &message_id,
                work_json(&chat_work_for(input, thread_id)),
            )
            .await?;

        // The message text arrives already prefixed with the sender's mention
        // marker when the channel adapter wants the agent to see it in conversation
        // history.
        let context = input
            .extension_context
            .clone()
            .map(|context| (extension_context_id(&message_id), context));
        let mut row =
            MessageInput::new(&input.message, MessageRole::User, MessageTrigger::UserInput);
        row.id = Some(message_id);
        match &input.agent_message {
            _ if input.task_notification.is_some() => {
                // Hidden: no client shows it. Its row's id is the task's, so the
                // origin needs no column of its own.
                row.triggered_by = TASK_NOTIFICATION_TRIGGER;
                row.internal_step = Some(true);
            }
            Some(origin) => {
                let columns = agent_message_columns(origin);
                row.triggered_by = MessageTrigger::AgentMessage;
                row.trigger_name = columns.trigger_name;
                row.sender_external_id = columns.sender_external_id;
                row.sender_name = columns.sender_name;
                row.external_message_id = columns.external_message_id;
            }
            None => {
                row.sender_external_id = input
                    .metadata
                    .as_ref()
                    .and_then(|metadata| metadata.sender_external_id.clone());
                row.sender_name = input
                    .metadata
                    .as_ref()
                    .and_then(|metadata| metadata.sender_name.clone());
                if input.generated_ui_press {
                    row.trigger_name = Some(PRESS_TRIGGER_NAME.to_string());
                }
            }
        }
        // A reply the person typed stands in for the answers to any card still waiting.
        // The reply and the card's new status commit together, and clients see the card after that.
        // The context the `prompt-submit` hooks added commits with the message too.
        let typed = input.agent_message.is_none()
            && input.task_notification.is_none()
            && !input.runtime_written;
        let thread = thread_id.to_string();
        let (added, closed_cards) = CONVERSATION_SERVICE
            .add_message_with(thread_id, row, move |conn| {
                if let Some((id, context)) = context {
                    insert_hidden_after(conn, &thread, id, &context)?;
                }
                if !typed {
                    return Ok(Vec::new());
                }
                QUESTION_CARD_SERVICE.close_waiting_in_chat(conn, &thread)
            })
            .await?;
        QUESTION_CARD_SERVICE
            .show_closed_in_chat(&input.agent_id, &input.user_id, closed_cards)
            .await;

        // The message named the thread: announce the placeholder title and
        // kick off the cheap-model upgrade (fire-and-forget, never blocks the
        // turn). Channel-agnostic — transports subscribe to the title service.
        //
        // Skipped for a channel that posts only the agent's replies: its threads are
        // keyed by an externalThreadId, which the web Recents and CLI resume picker
        // never show, so a generated title would cost a model call and a DB write
        // nobody sees.
        let origin = input
            .metadata
            .as_ref()
            .and_then(|metadata| metadata.channel)
            .and_then(|channel| MESSAGE_DELIVERY_SERVICE.get_adapter(channel.as_str()));
        if let Some(title) = &added.title_set
            && origin
                .as_ref()
                .is_none_or(|origin| origin.shows_whole_conversation())
        {
            // A message handed to the turn that holds the thread joins that turn's
            // request. The request is read here, once, before the hand-over. A message
            // that the request then does not answer, because it lands after the turn's
            // last step or as the turn ends, keeps its title on that request.
            let request_id = THREAD_TURN_SERVICE
                .request_of(thread_id)
                .unwrap_or_else(|| added.message.id.clone());
            THREAD_TITLE_SERVICE.on_first_message(
                &input.agent_id,
                &input.user_id,
                thread_id,
                &request_id,
                &input.message,
                title,
            );
        }

        // Link any uploaded files (pre-send uploads, files a channel downloaded) to
        // the message that carries them so the context builder can expose them.
        if let Some(attachment_ids) = input.attachment_ids.as_ref().filter(|ids| !ids.is_empty()) {
            ATTACHMENT_SERVICE
                .link_to_message(attachment_ids, &added.message.id, thread_id)
                .await?;
        }

        // A channel that shows the whole conversation gets the person's own words
        // on every device — the sender's included, which reads the copy as the
        // confirmation that it was stored. Any other channel shows the message
        // itself.
        if input.task_notification.is_none()
            && origin
                .as_ref()
                .is_some_and(|origin| origin.shows_whole_conversation())
        {
            MESSAGE_DELIVERY_SERVICE
                .show_in_conversation(&input.user_id, &added.message)
                .await?;
        }

        Ok(added)
    }

    /// Store each reason the `turn-end` hooks and the plugins' `Stop` handlers gave as
    /// the runtime's report, for the `number`th continuation of the exchange. A report
    /// is owed an answer from the moment it is stored, as any message is.
    async fn store_continuations(
        &self,
        thread_id: &str,
        agent_id: &str,
        user_id: &str,
        metadata: Option<&ChatMetadata>,
        number: usize,
        reasons: Vec<Continuation>,
    ) -> anyhow::Result<Vec<PendingMessage>> {
        let mut stored = Vec::new();
        for continuation in reasons {
            let id = report_id(number);
            let origin = TaskNotificationOrigin {
                task_id: id.clone(),
            };
            let text = continuation.report();
            let input = UserMessageInput {
                agent_id: agent_id.to_string(),
                user_id: user_id.to_string(),
                message: text.clone(),
                metadata: metadata.cloned(),
                task_notification: Some(origin.clone()),
                ..UserMessageInput::default()
            };
            self.accept_user_message(&input, thread_id, Some(&id))
                .await?;
            continuation.track();
            stored.push(PendingMessage {
                id,
                text,
                attachment_ids: Vec::new(),
                agent_message: None,
                task_notification: Some(origin),
                sender: None,
                context: None,
            });
        }
        Ok(stored)
    }

    /// Load attachment metadata for messages handed to a running turn, so the
    /// turn can fold them in as full user turns — a screenshot shared mid-work
    /// reaches the model as a stub on the next step, exactly as it would had it
    /// been sent at the turn's start.
    ///
    /// Runs on the consumer side because `offer()` is synchronous: the ids are
    /// queued without an await, and only whoever takes them pays for the read.
    ///
    /// The context the `prompt-submit` hooks added follows its message, under the id
    /// of its own row, so history replays it inside the step that read it.
    async fn load_steering(
        &self,
        pending: Vec<PendingMessage>,
    ) -> anyhow::Result<Vec<SteeringMessage>> {
        let loaded = try_join_all(pending.into_iter().map(|p| async move {
            let attachments = if p.attachment_ids.is_empty() {
                None
            } else {
                Some(
                    ATTACHMENT_SERVICE
                        .get_meta_by_ids(&p.attachment_ids)
                        .await?,
                )
            };
            let context = p.context.map(|text| SteeringMessage {
                id: extension_context_id(&p.id),
                text,
                attachments: None,
                agent_message: None,
            });
            let message = SteeringMessage {
                id: p.id,
                text: p.text,
                attachments,
                agent_message: p.agent_message,
            };
            Ok::<Vec<SteeringMessage>, anyhow::Error>(
                std::iter::once(message).chain(context).collect(),
            )
        }))
        .await?;
        Ok(loaded.into_iter().flatten().collect())
    }

    /// Drive one model invocation to completion, publishing each text-bearing step
    /// as it arrives, and return what the whole invocation produced.
    ///
    /// "One invocation" is the unit, not the whole exchange: `invoke_stream` runs the
    /// model until it stops (up to `STEP_LIMIT` steps, plus the early-stopping
    /// summary), and this drains that stream to its end. An exchange calls this
    /// again for each coalesced follow-up.
    ///
    /// A one-step buffer lets us tag the LAST text step with the feedback decision —
    /// we can't know a step was last until the next step (or the stream end) arrives.
    async fn stream_turn(&self, mut params: StreamTurnParams) -> anyhow::Result<StreamedTurn> {
        let user_id = &params.user_id;
        let agent_id = &params.agent_id;
        let thread_id = &params.thread_id;
        let prompt = &params.prompt;
        let channel_context = &params.channel_context;
        let metadata = &params.metadata;

        let mut agent_message: Option<ConversationMessage> = None;
        // Each tool-only step that ran after the buffered text step. They are stored once
        // that step is, so history replays every step in the order it ran.
        let mut held_steps: Vec<InvokeStep> = Vec::new();
        let mut buffered_step: Option<InvokeStep> = None;
        let mut buffered_tool_calls: Vec<ToolCallRecord> = Vec::new();
        let mut response_texts: Vec<String> = Vec::new();
        let mut all_tool_calls: Vec<ToolCallRecord> = Vec::new();
        // Files the agent shared (share_file) accrue across steps. A delivered step
        // takes the images its text places; the rest ride out on the final delivered
        // message, so they appear alongside the answer.
        let mut all_attachment_ids: Vec<String> =
            params.unsent_attachment_ids.clone().unwrap_or_default();
        let mut images = TurnImages::default();
        // In verbose mode a step's images are read when the step arrives, not when
        // the next text step flushes it, so a later step that rewrites or deletes
        // the file does not change what this step's text describes.
        let mut buffered_placed: Option<PlacedImages> = None;
        let mut error: Option<InvokeError> = None;
        // Whether the row holds calls or files that this turn's reply takes over.
        let mut owes = !all_attachment_ids.is_empty();
        // Whether the turn posted a UI or a question card as a message of its own.
        let mut shown_alone = false;

        // A stop of the computer the turn used stops the invocation without the chat's
        // own signal, so the turn reads this to know it was stopped before `turn-end`.
        let stopped = CancellationToken::new();
        let request = InvokeRequest {
            user_id: user_id.clone(),
            agent_id: agent_id.clone(),
            mode: InvokeMode::Chat,
            prompt: prompt.clone(),
            prompt_source: Some(params.prompt_source),
            append_prompt: params.append_prompt,
            appended_message_ids: Some(params.appended_message_ids.clone()),
            prompt_message_id: params.prompt_message_id.clone(),
            thread_id: Some(thread_id.clone()),
            workspace_root: params.workspace_root.clone(),
            verbose: Some(params.verbose),
            channel_label: metadata.as_ref().and_then(|m| m.channel_label.clone()),
            origin_channel: metadata.as_ref().and_then(|m| m.channel),
            origin_channel_id: metadata.as_ref().and_then(|m| m.channel_id.clone()),
            runtime_notices: params.runtime_notices.clone(),
            abort_signal: params.abort_signal.clone(),
            stopped: Some(stopped.clone()),
            on_tool_event: Some(step_reporter(thread_id, params.on_tool_event.clone())),
            steering: Some(Arc::clone(&params.steering)),
            on_history_read: Some(Arc::clone(&params.on_history_read)),
            answering: Some(Arc::clone(&params.answering)),
            ..InvokeRequest::default()
        };
        let _step_ended = StepEnded(thread_id.clone());
        QUESTION_CARD_SERVICE.open_turn(thread_id);
        let _cards = TurnCardsClosed(thread_id.clone());
        if is_group_thread(thread_id) {
            GROUP_SERVICE.unfold((params.answering)()).await?;
        }
        let mut steps = stream_of(request);
        while let Some(step) = steps.next().await {
            let step = step?;
            all_tool_calls.extend(step.tool_calls.iter().cloned());
            if let Some(attachment_ids) = &step.attachment_ids {
                all_attachment_ids.extend(attachment_ids.iter().cloned());
            }
            error = step.error.clone();

            if !step.text.is_empty() {
                response_texts.push(step.text.clone());

                // Flush the previously buffered step now that we know it wasn't last:
                // no feedback gate.
                if let Some(buffered) = &buffered_step {
                    let stored = store_step(
                        &params,
                        buffered,
                        buffered_placed.take(),
                        &buffered_tool_calls,
                        &mut all_attachment_ids,
                        &mut images,
                    )
                    .await?;
                    agent_message = Some(stored);
                    if params.verbose {
                        params.reply_id = Uuid::new_v4();
                    }
                    store_held_steps(
                        thread_id,
                        params.reply_id,
                        &mut held_steps,
                        &mut agent_message,
                    )
                    .await?;
                }

                buffered_step = Some(step.clone());
                buffered_placed = if params.verbose {
                    Some(
                        place(
                            thread_id,
                            params.workspace_root.as_deref(),
                            &all_attachment_ids,
                            &step.text,
                        )
                        .await,
                    )
                } else {
                    None
                };
                buffered_tool_calls = step.tool_calls.clone();
            } else if !step.tool_calls.is_empty() {
                held_steps.push(step.clone());
            }
            let shown: Vec<ParsedSpec> = step
                .tool_calls
                .iter()
                .filter(|call| call.tool == SHOW_UI_TOOL_NAME && call.success)
                .filter_map(|call| serde_json::from_str::<Value>(&call.input).ok())
                .filter_map(|input| parse_spec(&input).ok())
                .collect();
            let asked = step
                .tool_calls
                .iter()
                .any(|call| call.tool == ASK_QUESTIONS_TOOL_NAME && call.success);
            // A call whose result a hook turned into a failure accepted a card nobody sees.
            for call_id in failed_calls(&step, ASK_QUESTIONS_TOOL_NAME) {
                QUESTION_CARD_SERVICE.drop_reserved(thread_id, &call_id);
            }
            if !shown.is_empty() || asked {
                // A step that called a tool is not the turn's last, so its text goes out
                // now and the UI or card shows after it, in concise mode too. The text of
                // the step that shows it introduces it; an earlier step's text is a verbose
                // step.
                if let Some(buffered) = buffered_step.take() {
                    let published = publish_step(
                        &params,
                        &buffered,
                        buffered_placed.take(),
                        &buffered_tool_calls,
                        &mut all_attachment_ids,
                        &mut images,
                        params.verbose && step.text.is_empty(),
                    )
                    .await?;
                    buffered_tool_calls.clear();
                    agent_message = Some(published);
                    params.reply_id = Uuid::new_v4();
                }
                // The hidden steps go in before the UI or card that shows them, this step's
                // own included, under the reply id that the UI or card then takes.
                store_held_steps(
                    thread_id,
                    params.reply_id,
                    &mut held_steps,
                    &mut agent_message,
                )
                .await?;
                // This step's calls are on the row stored last: its text, or its hidden row.
                let asked_in = agent_message.as_ref().map(|row| row.id.clone());
                let mut reply_id = Some(params.reply_id);
                for spec in shown {
                    let images_of = image_attachment_ids(&spec.elements);
                    all_attachment_ids.retain(|id| !images_of.contains(id));
                    let published = GENERATED_UI_SERVICE
                        .publish(
                            agent_id,
                            user_id,
                            thread_id,
                            channel_context.clone(),
                            spec,
                            reply_id.take(),
                        )
                        .await?;
                    agent_message = Some(published);
                    shown_alone = true;
                }
                if asked {
                    match QUESTION_CARD_SERVICE
                        .publish_reserved(thread_id, reply_id.take())
                        .await
                    {
                        Ok(Some(card)) => {
                            agent_message = Some(card);
                            shown_alone = true;
                        }
                        Ok(None) => {}
                        Err(err) => {
                            if let Some(row) = asked_in {
                                fail_ask(&row, &err).await;
                            }
                            return Err(err);
                        }
                    }
                }
                params.reply_id = Uuid::new_v4();
            }
            // With no text step buffered, a tool-only step's row goes in now.
            if buffered_step.is_none() {
                store_held_steps(
                    thread_id,
                    params.reply_id,
                    &mut held_steps,
                    &mut agent_message,
                )
                .await?;
            }
            if !step.tool_calls.is_empty() || !step.text.is_empty() {
                let unsaved: Vec<ToolCallRecord> = buffered_tool_calls
                    .iter()
                    .chain(held_steps.iter().flat_map(|held| held.tool_calls.iter()))
                    .cloned()
                    .collect();
                let messages = (!unsaved.is_empty())
                    .then(|| StoredMessages::of_steps(buffered_step.iter().chain(&held_steps)))
                    .flatten();
                owes = !unsaved.is_empty() || !all_attachment_ids.is_empty();
                (params.on_unsaved)(unsaved, messages, all_attachment_ids.clone());
            }
        }

        // Read before the delivery: an abort that lands during it stops no answer.
        let completed = !params
            .abort_signal
            .as_ref()
            .is_some_and(|signal| signal.is_cancelled());
        let response = response_texts.join("\n\n");

        // A turn a shutdown stopped delivers nothing. Its row keeps what the turn did,
        // and the next boot continues the turn from there.
        if !completed && PENDING_WORK_SERVICE.shutdown_signal().is_cancelled() {
            return Ok(StreamedTurn {
                text: response,
                tool_calls: all_tool_calls,
                agent_message,
                error,
                completed,
                stopped: stopped.is_cancelled(),
                images,
            });
        }

        // The stream is done. The buffered step (if any) is the LAST text step:
        // attach the feedback decision here.
        if let Some(buffered) = &buffered_step {
            let include_feedback = params.prompt_source == PromptSource::Person
                && self
                    .should_show_feedback(
                        thread_id,
                        prompt,
                        Some(&buffered.text),
                        user_id,
                        params.abort_signal.as_ref(),
                    )
                    .await?;
            let placed = match buffered_placed.take() {
                Some(placed) => placed,
                None => {
                    place(
                        thread_id,
                        params.workspace_root.as_deref(),
                        &all_attachment_ids,
                        &buffered.text,
                    )
                    .await
                }
            };
            let placed = deliver(placed, &mut all_attachment_ids, &mut images);
            let attachment_ids: Vec<String> = placed
                .attachment_ids
                .iter()
                .chain(all_attachment_ids.iter())
                .cloned()
                .collect();
            images.attached += all_attachment_ids.len();
            agent_message = Some(
                MESSAGE_DELIVERY_SERVICE
                    .publish(
                        user_id,
                        thread_id,
                        &placed.content,
                        MessageTrigger::UserInput,
                        PublishOptions {
                            reply_id: Some(params.reply_id),
                            unfinished: error.is_some() || !completed || stopped.is_cancelled(),
                            tool_calls: non_empty(&buffered_tool_calls),
                            attachment_ids: non_empty(&attachment_ids),
                            model_messages: buffered.stored.clone(),
                            channel_context: channel_context.clone().map(|context| {
                                ChannelContext {
                                    include_feedback: Some(include_feedback),
                                    ..context
                                }
                            }),
                            ..PublishOptions::default()
                        },
                    )
                    .await?,
            );
            // Calls made after the last text have no later reply in this turn.
            params.reply_id = Uuid::new_v4();
            let reply = agent_message.clone();
            store_held_steps(
                thread_id,
                params.reply_id,
                &mut held_steps,
                &mut agent_message,
            )
            .await?;
            agent_message = reply;
        }

        // The turn ended on a UI or a card: the files it still owes go out, and nothing
        // empty shows. Its later calls are hidden step rows already.
        if shown_alone && buffered_step.is_none() && !all_attachment_ids.is_empty() {
            images.attached += all_attachment_ids.len();
            agent_message = Some(
                MESSAGE_DELIVERY_SERVICE
                    .publish(
                        user_id,
                        thread_id,
                        "",
                        MessageTrigger::UserInput,
                        PublishOptions {
                            reply_id: Some(params.reply_id),
                            attachment_ids: non_empty(&all_attachment_ids),
                            channel_context: channel_context.clone(),
                            ..PublishOptions::default()
                        },
                    )
                    .await?,
            );
        }

        // A question card is the turn's whole reply: its hidden step rows keep the calls
        // for the model.
        let asked = all_tool_calls
            .iter()
            .any(|call| call.tool == ASK_QUESTIONS_TOOL_NAME && call.success);

        // A turn with no text step shows an empty reply when it called tools or shared
        // files. Clients show the hidden steps' calls on it.
        if response_texts.is_empty()
            && !shown_alone
            && ((!asked && !all_tool_calls.is_empty()) || !all_attachment_ids.is_empty())
        {
            images.attached += all_attachment_ids.len();
            agent_message = Some(
                MESSAGE_DELIVERY_SERVICE
                    .publish(
                        user_id,
                        thread_id,
                        &response,
                        MessageTrigger::UserInput,
                        PublishOptions {
                            reply_id: Some(params.reply_id),
                            attachment_ids: non_empty(&all_attachment_ids),
                            channel_context: channel_context.clone(),
                            ..PublishOptions::default()
                        },
                    )
                    .await?,
            );
        }
        // The stored rows hold the turn's calls and files now.
        if owes {
            (params.on_unsaved)(Vec::new(), None, Vec::new());
        }

        Ok(StreamedTurn {
            text: response,
            tool_calls: all_tool_calls,
            agent_message,
            error,
            completed,
            stopped: stopped.is_cancelled(),
            images,
        })
    }
}

/// Ends the turn's part in its thread's question cards when the turn ends.
struct TurnCardsClosed(String);

impl Drop for TurnCardsClosed {
    fn drop(&mut self) {
        QUESTION_CARD_SERVICE.close_turn(&self.0);
    }
}

/// The ids of the step's `tool` calls whose result the model reads as a failure.
fn failed_calls(step: &InvokeStep, tool: &str) -> Vec<String> {
    use crate::ai::messages::{ModelMessage, ToolContentPart};
    use crate::ai::provider::ToolResultOutput;
    let Some(stored) = &step.stored else {
        return Vec::new();
    };
    stored
        .messages
        .iter()
        .filter_map(|message| match message {
            ModelMessage::Tool(message) => Some(&message.content),
            _ => None,
        })
        .flatten()
        .filter_map(|part| match part {
            ToolContentPart::ToolResult(result) if result.tool_name == tool => Some(result),
            _ => None,
        })
        .filter(|result| {
            matches!(
                result.output,
                ToolResultOutput::ErrorText { .. }
                    | ToolResultOutput::ErrorJson { .. }
                    | ToolResultOutput::ExecutionDenied { .. }
            )
        })
        .map(|result| result.tool_call_id.clone())
        .collect()
}

/// Records on the stored row `row` that its `ask_questions` call failed with `err`, so
/// the history does not say the questions went out. The turn fails either way.
async fn fail_ask(row: &str, err: &anyhow::Error) {
    let error = format!("The questions could not be posted: {err}");
    if let Err(stored) = CONVERSATION_SERVICE
        .fail_tool_calls(row, ASK_QUESTIONS_TOOL_NAME, &error)
        .await
    {
        log_error!(
            json!({ "messageId": row, "err": err_json(&stored) }),
            "[ConversationEngine] could not record the failed question card"
        );
    }
}

/// Store each tool-only step in order and keep the last as the turn's message.
async fn store_held_steps(
    thread_id: &str,
    reply_id: Uuid,
    held_steps: &mut Vec<InvokeStep>,
    agent_message: &mut Option<ConversationMessage>,
) -> anyhow::Result<()> {
    for held in std::mem::take(held_steps) {
        let mut row =
            MessageInput::new(String::new(), MessageRole::Agent, MessageTrigger::UserInput);
        row.id = Some(hidden_step_id(reply_id));
        row.tool_calls = Some(serde_json::to_value(&held.tool_calls)?);
        row.internal_step = Some(true);
        row.model_messages = held.stored;
        let stored = CONVERSATION_SERVICE
            .add_message(thread_id, row)
            .await?
            .message;
        *agent_message = Some(stored);
    }
    Ok(())
}

/// Stores a text step that is not the turn's last: delivered in verbose mode, and
/// in concise mode kept as an internal step that client history hides while the
/// model's history still replays it (tool rounds must survive for the model).
async fn store_step(
    params: &StreamTurnParams,
    step: &InvokeStep,
    placed: Option<PlacedImages>,
    tool_calls: &[ToolCallRecord],
    all_attachment_ids: &mut Vec<String>,
    images: &mut TurnImages,
) -> anyhow::Result<ConversationMessage> {
    if params.verbose {
        return publish_step(
            params,
            step,
            placed,
            tool_calls,
            all_attachment_ids,
            images,
            // A verbose turn's step: clients fold it above the reply.
            true,
        )
        .await;
    }
    let mut row = MessageInput::new(
        step.text.clone(),
        MessageRole::Agent,
        MessageTrigger::UserInput,
    );
    row.id = Some(hidden_step_id(params.reply_id));
    row.tool_calls = non_empty(tool_calls)
        .map(serde_json::to_value)
        .transpose()?;
    row.internal_step = Some(true);
    row.model_messages = step.stored.clone();
    Ok(CONVERSATION_SERVICE
        .add_message(&params.thread_id, row)
        .await?
        .message)
}

/// Delivers a text step that is not the turn's last, with the images its text places
/// and no feedback buttons. `is_step` sets the message's `step` mark, which clients fold.
async fn publish_step(
    params: &StreamTurnParams,
    step: &InvokeStep,
    placed: Option<PlacedImages>,
    tool_calls: &[ToolCallRecord],
    all_attachment_ids: &mut Vec<String>,
    images: &mut TurnImages,
    is_step: bool,
) -> anyhow::Result<ConversationMessage> {
    let placed = match placed {
        Some(placed) => placed,
        None => {
            place(
                &params.thread_id,
                params.workspace_root.as_deref(),
                all_attachment_ids,
                &step.text,
            )
            .await
        }
    };
    let placed = deliver(placed, all_attachment_ids, images);
    MESSAGE_DELIVERY_SERVICE
        .publish(
            &params.user_id,
            &params.thread_id,
            &placed.content,
            MessageTrigger::UserInput,
            PublishOptions {
                reply_id: Some(params.reply_id),
                tool_calls: non_empty(tool_calls),
                attachment_ids: non_empty(&placed.attachment_ids),
                step: is_step,
                model_messages: step.stored.clone(),
                channel_context: params
                    .channel_context
                    .clone()
                    .map(|context| ChannelContext {
                        include_feedback: Some(false),
                        ..context
                    }),
                ..PublishOptions::default()
            },
        )
        .await
}

/// The images `text` places, read from the run's workspace, with the files this
/// turn shared that no message holds yet.
async fn place(
    thread_id: &str,
    workspace_root: Option<&str>,
    shared: &[String],
    text: &str,
) -> PlacedImages {
    place_inline_images(
        text,
        &PlacementContext {
            thread_id,
            workspace_root,
            shared,
        },
    )
    .await
}

/// A delivered step takes the images it placed out of the files still owed.
fn deliver(placed: PlacedImages, owed: &mut Vec<String>, images: &mut TurnImages) -> PlacedImages {
    owed.retain(|id| !placed.attachment_ids.contains(id));
    images.inline += placed.attachment_ids.len();
    images.missed += placed.missed;
    placed
}

impl Default for ConversationEngineService {
    fn default() -> Self {
        Self::new()
    }
}

pub static CONVERSATION_ENGINE_SERVICE: LazyLock<ConversationEngineService> =
    LazyLock::new(ConversationEngineService::new);

/// The steps of one invocation: `invoke_stream`, or what a test put in its place.
fn stream_of(
    request: InvokeRequest,
) -> futures::stream::BoxStream<'static, anyhow::Result<InvokeStep>> {
    #[cfg(test)]
    if let Some(invoke) = testing::INVOKE.read().clone() {
        return invoke(request);
    }
    invoke_stream(request)
}

#[cfg(test)]
mod prompt_source_tests {
    use super::*;

    fn pending(agent: bool, task: bool) -> PendingMessage {
        PendingMessage {
            id: "m".into(),
            text: "t".into(),
            attachment_ids: Vec::new(),
            agent_message: agent.then(|| AgentMessageOrigin {
                kind: crate::protocol::chat_protocol::AgentMessageKind::Message,
                sender_id: "a".into(),
                sender_name: "A".into(),
                message_id: "x".into(),
            }),
            task_notification: task.then(|| TaskNotificationOrigin {
                task_id: "task-1".into(),
            }),
            sender: None,
            context: None,
        }
    }

    #[test]
    fn names_the_person_when_any_message_is_theirs_else_agents_else_the_runtime() {
        assert_eq!(
            prompt_source_of(&[pending(false, false)]),
            PromptSource::Person
        );
        assert_eq!(
            prompt_source_of(&[pending(false, true), pending(false, false)]),
            PromptSource::Person
        );
        assert_eq!(
            prompt_source_of(&[pending(false, true), pending(true, false)]),
            PromptSource::Agent
        );
        assert_eq!(
            prompt_source_of(&[pending(false, true)]),
            PromptSource::Task
        );
    }
}

/// What tests set in place of the model.
#[cfg(test)]
pub(crate) mod testing {
    use std::sync::Arc;

    use futures::stream::BoxStream;
    use parking_lot::RwLock;

    use crate::types::{InvokeRequest, InvokeStep};

    /// Runs one invocation in place of `invoke_stream`.
    pub(crate) type Invoke =
        Arc<dyn Fn(InvokeRequest) -> BoxStream<'static, anyhow::Result<InvokeStep>> + Send + Sync>;

    pub(crate) static INVOKE: RwLock<Option<Invoke>> = RwLock::new(None);
}

#[cfg(test)]
mod extension_context_tests {
    use super::*;
    use crate::services::question_cards::question_card_service::tests::{
        THREAD, USER, agent, agent_id, rows,
    };

    /// The context the `prompt-submit` hooks added commits with its message, so no
    /// history read sees the message without it. The pending-work row keeps it too,
    /// so a boot that stores the message after a restart stores the context.
    #[tokio::test]
    #[serial_test::serial]
    async fn stores_the_hooks_context_with_its_message_and_keeps_it_for_a_restart() {
        let _db = agent().await;
        let input = UserMessageInput {
            agent_id: agent_id(),
            user_id: USER.into(),
            message: "Deploy the web app.".into(),
            extension_context: Some("Deploys run on Tuesdays.".into()),
            ..UserMessageInput::default()
        };
        let work: ChatWork =
            serde_json::from_value(work_json(&chat_work_for(&input, THREAD))).unwrap();
        assert_eq!(
            work.message.unwrap().extension_context.as_deref(),
            Some("Deploys run on Tuesdays.")
        );

        let added = CONVERSATION_ENGINE_SERVICE
            .accept_user_message(&input, THREAD, None)
            .await
            .unwrap();
        let stored: Vec<(String, String, bool)> = rows(THREAD)
            .await
            .into_iter()
            .map(|row| (row.id, row.content, row.internal_step))
            .collect();
        assert_eq!(
            stored,
            vec![
                (
                    added.message.id.clone(),
                    "Deploy the web app.".into(),
                    false
                ),
                (
                    extension_context_id(&added.message.id),
                    "Deploys run on Tuesdays.".into(),
                    true
                ),
            ]
        );
    }
}

#[cfg(test)]
mod spend_tests {
    use std::sync::Arc;

    use futures::StreamExt;

    use super::*;
    use crate::lib::spend_context::current_spend_context;
    use crate::services::question_cards::question_card_service::tests::{
        THREAD, USER, agent, agent_id, rows,
    };
    use crate::types::{InvokeRequest, InvokeStep};

    #[tokio::test]
    #[serial_test::serial]
    async fn spends_the_model_calls_of_a_turn_on_the_message_it_answers() {
        let _db = agent().await;
        let seen: Arc<parking_lot::Mutex<Vec<Option<SpendContext>>>> = Arc::default();
        let record = seen.clone();
        *testing::INVOKE.write() = Some(Arc::new(move |_: InvokeRequest| {
            record.lock().push(current_spend_context());
            futures::stream::iter(vec![Ok(InvokeStep {
                text: "ok".into(),
                ..InvokeStep::default()
            })])
            .boxed()
        }));

        Box::pin(CONVERSATION_ENGINE_SERVICE.chat(ChatInput {
            agent_id: agent_id(),
            user_id: USER.into(),
            message: "hi".into(),
            thread_id: Some(THREAD.into()),
            ..ChatInput::default()
        }))
        .await
        .unwrap();

        let stored = rows(THREAD)
            .await
            .into_iter()
            .find(|row| row.role == crate::db::models::MessageRole::User)
            .unwrap();
        assert_eq!(
            *seen.lock(),
            vec![Some(SpendContext {
                request_id: stored.id,
                thread_id: Some(THREAD.into()),
                source: Some(SpendSource::of(SpendSourceKind::Chat)),
            })]
        );
    }
}

#[cfg(test)]
mod step_row_tests {
    use std::sync::Arc;

    use futures::StreamExt;
    use serde_json::{Value, json};

    use super::*;
    use crate::db::models::MessageRole;
    use crate::services::question_cards::question_card_service::tests::{
        THREAD, USER, agent, agent_id, rows,
    };
    use crate::types::{InvokeRequest, InvokeStep};

    fn step(text: &str, tools: &[&str]) -> anyhow::Result<InvokeStep> {
        Ok(InvokeStep {
            text: text.into(),
            tool_calls: tools
                .iter()
                .map(|tool| ToolCallRecord {
                    tool: (*tool).into(),
                    input: "{}".into(),
                    output: "ok".into(),
                    success: true,
                    timestamp: "2026-01-01T00:00:00.000Z".into(),
                    rendered: true,
                    truncated: None,
                    not_run: false,
                })
                .collect(),
            ..InvokeStep::default()
        })
    }

    #[derive(Clone, Copy)]
    enum Arrival {
        DelayedInsert,
        ReadFromHistory,
        DuringFinalAnswer,
    }

    /// The input arrives between a tool-only step and its reply. A live delivery
    /// reads the reply alone, and a reload reads the whole conversation.
    async fn check_mid_turn_input(arrival: Arrival) {
        let _db = agent().await;
        *testing::INVOKE.write() = Some(Arc::new(move |request: InvokeRequest| {
            if request.append_prompt {
                return futures::stream::iter([step("Welcome.", &[])]).boxed();
            }
            futures::stream::iter([step("", &["shell_exec"])])
                .chain(futures::stream::once(async move {
                    let input = PendingMessage {
                        id: "more".into(),
                        text: "thanks".into(),
                        attachment_ids: vec![],
                        agent_message: None,
                        task_notification: None,
                        sender: None,
                        context: None,
                    };
                    assert!(THREAD_TURN_SERVICE.offer(THREAD, input.clone()));
                    let steering = request.steering.unwrap();
                    if matches!(arrival, Arrival::DelayedInsert) {
                        assert_eq!(steering().await.len(), 1);
                    }
                    let mut row =
                        MessageInput::new(input.text, MessageRole::User, MessageTrigger::UserInput);
                    row.id = Some(input.id);
                    let stored = CONVERSATION_SERVICE.add_message(THREAD, row).await?.message;
                    if matches!(arrival, Arrival::ReadFromHistory) {
                        request.on_history_read.unwrap()(&[HistoryRow::from_row(stored)]);
                        assert!(steering().await.is_empty());
                    }
                    step("Done.", &[])
                }))
                .boxed()
        }));
        let response = CONVERSATION_ENGINE_SERVICE
            .chat(ChatInput {
                agent_id: agent_id(),
                user_id: USER.into(),
                message: "Run it.".into(),
                thread_id: Some(THREAD.into()),
                ..ChatInput::default()
            })
            .await;
        *testing::INVOKE.write() = None;
        response.unwrap();
        let saved = rows(THREAD).await;
        let reply = saved.iter().find(|r| r.content == "Done.").unwrap().clone();
        let live = CONVERSATION_SERVICE
            .with_hidden_step_tool_calls(THREAD, vec![reply])
            .await
            .unwrap();
        let recent = CONVERSATION_SERVICE
            .get_recent_messages(THREAD, 10, None)
            .await
            .unwrap();
        let answer = recent.iter().find(|r| r.content == "Done.").unwrap();
        assert_eq!(answer.tool_calls, live[0].tool_calls);
        assert_eq!(answer.tool_calls.as_ref().unwrap()[0]["tool"], "shell_exec");
        assert!(!recent.iter().find(|r| r.id == "more").unwrap().step);
        let follow_up = recent.iter().find(|r| r.content == "Welcome.");
        assert_eq!(
            follow_up.is_some(),
            matches!(arrival, Arrival::DuringFinalAnswer)
        );
        assert!(follow_up.is_none_or(|r| r.tool_calls.is_none()));
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn steering_before_the_input_insert_keeps_the_earlier_calls() {
        check_mid_turn_input(Arrival::DelayedInsert).await;
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn an_input_consumed_from_history_keeps_the_earlier_calls() {
        check_mid_turn_input(Arrival::ReadFromHistory).await;
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn an_input_during_the_final_answer_leaves_the_calls_on_that_answer() {
        check_mid_turn_input(Arrival::DuringFinalAnswer).await;
    }

    /// The agent rows one chat turn over `steps` stores: text, tools and hidden flag,
    /// each dated after the one before it.
    async fn stored_rows(
        steps: Vec<anyhow::Result<InvokeStep>>,
    ) -> Vec<(String, Vec<String>, bool)> {
        let _db = agent().await;
        let steps = Arc::new(parking_lot::Mutex::new(Some(steps)));
        // Each step arrives a few milliseconds after the last, as a model call takes time.
        *testing::INVOKE.write() = Some(Arc::new(move |_: InvokeRequest| {
            futures::stream::iter(steps.lock().take().unwrap_or_default())
                .then(|step| async move {
                    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                    step
                })
                .boxed()
        }));
        let chatted = Box::pin(CONVERSATION_ENGINE_SERVICE.chat(ChatInput {
            agent_id: agent_id(),
            user_id: USER.into(),
            message: "read the receipt".into(),
            thread_id: Some(THREAD.into()),
            ..ChatInput::default()
        }))
        .await;
        *testing::INVOKE.write() = None;
        chatted.unwrap();

        let agent_rows: Vec<_> = rows(THREAD)
            .await
            .into_iter()
            .filter(|row| row.role == MessageRole::Agent)
            .collect();
        for pair in agent_rows.windows(2) {
            assert!(pair[0].created_at < pair[1].created_at, "rows share a time");
        }
        agent_rows
            .into_iter()
            .map(|row| {
                let tools = row
                    .tool_calls
                    .as_ref()
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .map(|call| call["tool"].as_str().unwrap_or_default().to_string())
                    .collect();
                (row.content, tools, row.internal_step)
            })
            .collect()
    }

    fn row(text: &str, tools: &[&str], hidden: bool) -> (String, Vec<String>, bool) {
        (
            text.into(),
            tools.iter().map(|tool| tool.to_string()).collect(),
            hidden,
        )
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn stores_each_tool_only_step_as_a_hidden_row_where_it_ran() {
        let stored = stored_rows(vec![
            step("", &["view_attachment"]),
            step("", &["shell_exec", "memory_write"]),
            step("The receipt says EUR 38.00.", &["memory_search"]),
            step("", &["computer_click"]),
            step("Saved.", &[]),
        ])
        .await;

        assert_eq!(
            stored,
            [
                row("", &["view_attachment"], true),
                row("", &["shell_exec", "memory_write"], true),
                row("The receipt says EUR 38.00.", &["memory_search"], true),
                row("", &["computer_click"], true),
                row("Saved.", &[], false),
            ]
        );
    }

    /// `step` with the record of what it added to the model's conversation.
    fn recorded(text: &str, tool: &str, call_id: &str) -> anyhow::Result<InvokeStep> {
        let mut step = step(text, &[tool])?;
        step.stored = Some(record(text, tool, call_id));
        Ok(step)
    }

    fn record(text: &str, tool: &str, call_id: &str) -> StoredMessages {
        let mut content = vec![json!({
            "type": "tool-call", "toolCallId": call_id, "toolName": tool, "input": {},
        })];
        if !text.is_empty() {
            content.insert(0, json!({ "type": "text", "text": text }));
        }
        serde_json::from_value(json!({ "messages": [
            { "role": "assistant", "content": content },
            { "role": "tool", "content": [{
                "type": "tool-result", "toolCallId": call_id, "toolName": tool,
                "output": { "type": "text", "value": "ok" },
            }] },
        ] }))
        .unwrap()
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn keeps_the_steps_no_row_holds_yet_as_the_model_read_them() {
        let _db = agent().await;
        let (reached, go_on) = (
            Arc::new(tokio::sync::Notify::new()),
            Arc::new(tokio::sync::Notify::new()),
        );
        let steps = Arc::new(parking_lot::Mutex::new(Some(vec![
            recorded("Checking the receipt.", "shell_exec", "toolu_01"),
            recorded("", "memory_write", "toolu_02"),
        ])));
        let (reached_in, go_on_in) = (Arc::clone(&reached), Arc::clone(&go_on));
        *testing::INVOKE.write() = Some(Arc::new(move |_: InvokeRequest| {
            let (reached, go_on) = (Arc::clone(&reached_in), Arc::clone(&go_on_in));
            let wait = futures::stream::once(async move {
                reached.notify_one();
                go_on.notified().await;
            })
            .filter_map(|_| async { None });
            futures::stream::iter(steps.lock().take().unwrap_or_default())
                .chain(wait)
                .boxed()
        }));
        let chatted = Box::pin(CONVERSATION_ENGINE_SERVICE.chat(ChatInput {
            agent_id: agent_id(),
            user_id: USER.into(),
            message: "read the receipt".into(),
            thread_id: Some(THREAD.into()),
            ..ChatInput::default()
        }));
        let pending = async {
            reached.notified().await;
            PENDING_WORK_SERVICE.flush().await;
            let rows = PENDING_WORK_SERVICE
                .rows(PendingWorkKind::Chat)
                .await
                .unwrap();
            go_on.notify_one();
            serde_json::from_value::<ChatWork>(rows[0].payload.clone()).unwrap()
        };
        let (chatted, work) = tokio::join!(chatted, pending);
        *testing::INVOKE.write() = None;
        chatted.unwrap();

        let mut expected = record("Checking the receipt.", "shell_exec", "toolu_01");
        expected
            .messages
            .extend(record("", "memory_write", "toolu_02").messages);
        assert_eq!(work.unsaved_messages, Some(expected));
        assert_eq!(work.unsaved.map(|calls| calls.len()), Some(2));
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn a_restart_during_the_first_save_restores_only_the_unwritten_steps() {
        let _db = agent().await;
        let asked = CONVERSATION_SERVICE
            .add_message(
                THREAD,
                MessageInput::new("Save it.", MessageRole::User, MessageTrigger::UserInput),
            )
            .await
            .unwrap()
            .message;
        let first = recorded("Checking.", "shell_exec", "toolu_01").unwrap();
        let second = recorded("", "memory_write", "toolu_02").unwrap();
        let mut row = MessageInput::new("Checking.", MessageRole::Agent, MessageTrigger::UserInput);
        row.tool_calls = Some(json!(first.tool_calls));
        row.model_messages = first.stored.clone();
        row.internal_step = Some(true);
        CONVERSATION_SERVICE.add_message(THREAD, row).await.unwrap();
        let pending = ResumedReply {
            message_ids: vec![asked.id],
            unsaved: [first.tool_calls.clone(), second.tool_calls.clone()].concat(),
            unsaved_messages: StoredMessages::of_steps([&first, &second]),
            unsent_attachment_ids: Vec::new(),
        };
        store_resumed_steps(THREAD, Uuid::new_v4(), &pending)
            .await
            .unwrap();
        store_resumed_steps(THREAD, Uuid::new_v4(), &pending)
            .await
            .unwrap();
        let saved = rows(THREAD).await;
        let ids: Vec<_> = saved
            .iter()
            .filter(|row| row.role == MessageRole::Agent)
            .map(|row| row.id.clone())
            .collect();
        assert_eq!(ids.len(), 2);
        let stored = CONVERSATION_SERVICE
            .get_stored_messages(ids.clone())
            .await
            .unwrap();
        assert_eq!(stored.get(&ids[0]), first.stored.as_ref());
        assert_eq!(stored.get(&ids[1]), second.stored.as_ref());
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn resuming_the_same_pending_steps_twice_keeps_one_copy_of_the_provider_ids() {
        let _db = agent().await;
        let asked = CONVERSATION_SERVICE
            .add_message(
                THREAD,
                MessageInput::new(
                    "read the receipt",
                    MessageRole::User,
                    MessageTrigger::UserInput,
                ),
            )
            .await
            .unwrap()
            .message;
        *testing::INVOKE.write() = Some(Arc::new(move |_: InvokeRequest| {
            futures::stream::iter(vec![step("Saved.", &[])]).boxed()
        }));
        let cut_short = record("Checking the receipt.", "shell_exec", "toolu_01");

        // Repeat the same pending payload as on a restart between insert and flush.
        for _ in 0..2 {
            CONVERSATION_ENGINE_SERVICE
                .chat(ChatInput {
                    agent_id: agent_id(),
                    user_id: USER.into(),
                    message: asked.content.clone(),
                    thread_id: Some(THREAD.into()),
                    stored: Some(StoredMessage {
                        id: asked.id.clone(),
                        title_set: None,
                    }),
                    resumed: Some(ResumedReply {
                        message_ids: vec![asked.id.clone()],
                        unsaved: step("", &["shell_exec"]).unwrap().tool_calls,
                        unsaved_messages: Some(cut_short.clone()),
                        unsent_attachment_ids: Vec::new(),
                    }),
                    ..ChatInput::default()
                })
                .await
                .unwrap();
        }
        *testing::INVOKE.write() = None;

        let saved = rows(THREAD).await;
        let mut resumed = saved.iter().filter(|row| {
            row.role == MessageRole::Agent
                && row
                    .tool_calls
                    .as_ref()
                    .and_then(Value::as_array)
                    .is_some_and(|calls| !calls.is_empty())
        });
        let resumed_row = resumed.next().unwrap();
        assert!(resumed.next().is_none());
        let stored = CONVERSATION_SERVICE
            .get_stored_messages(vec![resumed_row.id.clone()])
            .await
            .unwrap();
        assert_eq!(stored.get(&resumed_row.id), Some(&cut_short));
    }

    /// `step` with what it stored: its reasoning, its text and its one call.
    fn reasoned(text: &str, reasoning: &str, tool: Option<&str>) -> anyhow::Result<InvokeStep> {
        let mut step = step(text, tool.as_slice())?;
        let mut content = vec![json!({ "type": "reasoning", "text": reasoning })];
        if !text.is_empty() {
            content.push(json!({ "type": "text", "text": text }));
        }
        let mut messages = vec![];
        if let Some(tool) = tool {
            content.push(
                json!({ "type": "tool-call", "toolCallId": "c1", "toolName": tool, "input": {} }),
            );
            messages.push(json!({ "role": "tool", "content": [{
                "type": "tool-result", "toolCallId": "c1", "toolName": tool,
                "output": { "type": "text", "value": "ok" },
            }] }));
        }
        messages.insert(0, json!({ "role": "assistant", "content": content }));
        step.stored = Some(serde_json::from_value(json!({ "messages": messages })).unwrap());
        Ok(step)
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn a_concise_reply_shows_the_reasoning_of_each_step_of_its_turn() {
        let _db = agent().await;
        let steps = parking_lot::Mutex::new(Some(vec![
            reasoned("", "Read the receipt first.", Some("view_attachment")),
            reasoned("Saved.", "It says EUR 38.00.", None),
        ]));
        *testing::INVOKE.write() = Some(Arc::new(move |_: InvokeRequest| {
            futures::stream::iter(steps.lock().take().unwrap_or_default()).boxed()
        }));
        let chatted = Box::pin(CONVERSATION_ENGINE_SERVICE.chat(ChatInput {
            agent_id: agent_id(),
            user_id: USER.into(),
            message: "read the receipt".into(),
            thread_id: Some(THREAD.into()),
            ..ChatInput::default()
        }))
        .await;
        *testing::INVOKE.write() = None;
        chatted.unwrap();

        let thread = CONVERSATION_SERVICE
            .get_thread(USER, &agent_id(), THREAD, None)
            .await
            .unwrap()
            .unwrap();
        let reply = thread
            .messages
            .iter()
            .find(|message| message.role == MessageRole::Agent)
            .unwrap();
        assert_eq!(reply.content, "Saved.");
        assert_eq!(
            reply.blocks,
            Some(json!([
                { "type": "reasoning", "text": "Read the receipt first." },
                { "type": "reasoning", "text": "It says EUR 38.00." },
            ]))
        );
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn ends_a_turn_without_text_on_an_empty_reply_after_its_steps() {
        let stored =
            stored_rows(vec![step("", &["shell_exec"]), step("", &["memory_write"])]).await;

        assert_eq!(
            stored,
            [
                row("", &["shell_exec"], true),
                row("", &["memory_write"], true),
                row("", &[], false),
            ]
        );
    }
}
