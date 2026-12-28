//! A voice chat's words and tool calls, stored as turns of the conversation it continues.
//!
//! The person's utterances become USER rows. The agent's speech becomes AGENT replies,
//! and each tool call becomes a hidden step of the reply that follows it, as a concise
//! text turn stores it, so clients fold the call's work the same way and a later text
//! turn replays it. Captions of the words in progress go to the calling client only.

use std::collections::{HashSet, VecDeque};
use std::sync::Arc;

use async_trait::async_trait;
use serde::Serialize;
use tokio::sync::{mpsc, oneshot, watch};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::ai::messages::{ModelMessage, UserContent, UserContentPart};
use crate::db::models::{MessageRole, MessageTrigger};
use crate::lib::forwarded_sender::ForwardedSender;
use crate::lib::realtime_providers::speaker_timeline::Participant;
use crate::lib::realtime_providers::voice_transcript::VoiceTranscript;
use crate::prompts::context_builder::{
    SteeringMessage, build_steering_message, without_sender_tag,
};
use crate::prompts::voice_chat_prompt::{typed_during_call, typed_in_group_during_call};
use crate::services::attachment_service::ATTACHMENT_SERVICE;
use crate::services::channel_adapter_interface::{ChannelContext, ChannelName};
use crate::services::compaction_service::COMPACTION_SERVICE;
use crate::services::conversation_service::{CONVERSATION_SERVICE, MessageInput, hidden_step_id};
use crate::services::groups::group_threads::{active_group, is_group_thread};
use crate::services::inbound_message_service::{INBOUND_MESSAGE_SERVICE, find_message};
use crate::services::message_delivery_service::{MESSAGE_DELIVERY_SERVICE, PublishOptions};
use crate::services::pending_work_service::{PENDING_WORK_SERVICE, PendingWorkKind};
use crate::services::thread_title_service::THREAD_TITLE_SERVICE;
use crate::services::thread_turn_service::{PendingMessage, THREAD_TURN_SERVICE};
use crate::services::voice::voice_chat_tools::CallRecorder;
use crate::types::ToolCallRecord;
use crate::{log_info, log_warn};

/// Who a caption is of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptionRole {
    User,
    Agent,
}

/// The words of an utterance in progress. `heard` counts the characters (Unicode scalar
/// values) of an agent caption the person has heard; the rest is still to be spoken.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct VoiceCaption {
    pub role: CaptionRole,
    /// Whose words a user caption holds on a group's call, by the call server's id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub participant: Option<String>,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub heard: Option<usize>,
}

/// Where captions go.
pub type CaptionSink = Arc<dyn Fn(VoiceCaption) + Send + Sync>;

/// One row of the conversation, in the order it is stored.
#[derive(Debug, Clone, PartialEq)]
pub enum TurnRow {
    /// What was heard on the call. `by` is who said it on a group's call.
    Heard {
        by: Option<Participant>,
        text: String,
    },
    /// A tool call, a hidden step of the reply `reply`.
    Step { reply: Uuid, call: ToolCallRecord },
    /// The agent's words. `reply` is the id its steps were stored under; empty `text`
    /// ends steps no words followed.
    Reply { reply: Option<Uuid>, text: String },
}

/// Writes rows to the conversation.
#[async_trait]
pub trait TurnStore: Send + Sync {
    async fn store(&self, row: TurnRow) -> anyhow::Result<()>;
}

/// Stores a call's rows in its thread, and shows them on the web chat channel only, as
/// the reply to a message typed there would be.
pub struct ConversationTurns {
    pub agent_id: String,
    pub user_id: String,
    pub thread_id: String,
    /// The request the call spends on, which names a thread the call starts.
    pub request_id: String,
    /// The person on the call, whose words are stored as theirs.
    pub sender: Option<ForwardedSender>,
}

#[async_trait]
impl TurnStore for ConversationTurns {
    async fn store(&self, row: TurnRow) -> anyhow::Result<()> {
        match row {
            // Stored as the words of the person whose call this is (`sender`).
            TurnRow::Heard { by: Some(_), .. } => {
                anyhow::bail!("words of a group's call belong to the group")
            }
            TurnRow::Heard { by: None, text } => {
                let mut input =
                    MessageInput::new(&text, MessageRole::User, MessageTrigger::UserInput);
                input.sender_external_id = self.sender.as_ref().map(|sender| sender.id.clone());
                input.sender_name = self.sender.as_ref().map(|sender| sender.name.clone());
                let added = CONVERSATION_SERVICE
                    .add_message(&self.thread_id, input)
                    .await?;
                if let Some(title) = &added.title_set {
                    THREAD_TITLE_SERVICE.on_first_message(
                        &self.agent_id,
                        &self.user_id,
                        &self.thread_id,
                        &self.request_id,
                        &text,
                        title,
                    );
                }
                MESSAGE_DELIVERY_SERVICE
                    .show_in_conversation(&self.user_id, &added.message)
                    .await
            }
            TurnRow::Step { reply, call } => {
                let mut input =
                    MessageInput::new("", MessageRole::Agent, MessageTrigger::UserInput);
                input.id = Some(hidden_step_id(reply));
                input.tool_calls = Some(serde_json::to_value(vec![call])?);
                input.internal_step = Some(true);
                CONVERSATION_SERVICE
                    .add_message(&self.thread_id, input)
                    .await?;
                Ok(())
            }
            TurnRow::Reply { reply, text } => {
                MESSAGE_DELIVERY_SERVICE
                    .publish(
                        &self.user_id,
                        &self.thread_id,
                        &text,
                        MessageTrigger::UserInput,
                        PublishOptions {
                            reply_id: reply,
                            channel_context: Some(ChannelContext {
                                channel: ChannelName::Websocket,
                                channel_id: None,
                                channel_thread_id: None,
                                thread_id: self.thread_id.clone(),
                                include_feedback: None,
                            }),
                            ..Default::default()
                        },
                    )
                    .await?;
                Ok(())
            }
        }
    }
}

/// The rows the call's parts make. A call's record pairs with the start the transcript
/// placed in spoken order, so a step is stored after the words said before it, even
/// when the call finishes before those words are released.
#[derive(Debug, Default)]
struct TurnPlan {
    /// The reply whose steps are stored and whose words are not.
    reply: Option<Uuid>,
    /// Calls the transcript has placed whose record has not arrived.
    owed: usize,
    /// Records that arrived before the transcript placed their call.
    records: VecDeque<ToolCallRecord>,
}

impl TurnPlan {
    fn heard(&mut self, by: Option<Participant>, text: String) -> Vec<TurnRow> {
        let mut rows: Vec<TurnRow> = self.close().into_iter().collect();
        rows.push(TurnRow::Heard { by, text });
        rows
    }

    fn tool_started(&mut self) -> Vec<TurnRow> {
        self.owed += 1;
        self.steps()
    }

    fn called(&mut self, record: ToolCallRecord) -> Vec<TurnRow> {
        self.records.push_back(record);
        self.steps()
    }

    fn said(&mut self, text: String) -> Vec<TurnRow> {
        vec![TurnRow::Reply {
            reply: self.reply.take(),
            text,
        }]
    }

    /// The call ended: every record left is a step, then the steps get their reply.
    fn finish(&mut self) -> Vec<TurnRow> {
        self.owed = self.records.len();
        let mut rows = self.steps();
        rows.extend(self.close());
        rows
    }

    fn steps(&mut self) -> Vec<TurnRow> {
        let mut rows = Vec::new();
        while self.owed > 0
            && let Some(call) = self.records.pop_front()
        {
            self.owed -= 1;
            let reply = *self.reply.get_or_insert_with(Uuid::new_v4);
            rows.push(TurnRow::Step { reply, call });
        }
        rows
    }

    fn close(&mut self) -> Option<TurnRow> {
        self.reply.take().map(|reply| TurnRow::Reply {
            reply: Some(reply),
            text: String::new(),
        })
    }
}

enum Part {
    Heard(Option<Participant>, String),
    ToolStarted,
    Said(String),
    Told(u64),
    Called(ToolCallRecord),
    Caption(VoiceCaption),
    Finish(oneshot::Sender<()>),
}

/// The transcript and the call recorder of one voice chat. Parts are stored one at a time
/// in the order they arrive, once the call has its thread, and captions are sent in that
/// order, so a caption emptied after its words are told is emptied once their message is
/// stored. While the rows wait for the thread, a caption with words is sent at once.
pub struct VoiceTurns {
    parts: mpsc::UnboundedSender<Part>,
    /// The last message mark the agent has answered.
    answered: watch::Receiver<u64>,
}

/// The store task's state: the plan of the rows not stored yet, and the message marks told.
struct Storing {
    store: Arc<dyn TurnStore>,
    captions: CaptionSink,
    answers: watch::Sender<u64>,
    plan: TurnPlan,
    finished: bool,
    /// The last message mark told, until a reply of the agent's is stored after it.
    told: Option<u64>,
}

impl Storing {
    /// Store the parts that waited for the thread, oldest first.
    async fn take_all(&mut self, waiting: &mut VecDeque<Part>) {
        while let Some(part) = waiting.pop_front() {
            self.take(part).await;
        }
    }

    async fn take(&mut self, part: Part) {
        let answering = matches!(part, Part::Said(_));
        let rows = match part {
            // An empty caption that waited for the thread follows the rows before it.
            Part::Caption(caption) => {
                (self.captions)(caption);
                return;
            }
            // A call that ran past the end of the call is a step of its own reply.
            Part::Called(record) if self.finished => {
                self.plan.called(record);
                self.plan.finish()
            }
            _ if self.finished => return,
            Part::Heard(by, text) => self.plan.heard(by, text),
            Part::ToolStarted => self.plan.tool_started(),
            Part::Said(text) => self.plan.said(text),
            Part::Called(record) => self.plan.called(record),
            Part::Told(mark) => {
                self.told = Some(self.told.map_or(mark, |last: u64| last.max(mark)));
                return;
            }
            Part::Finish(done) => {
                store_all(&*self.store, self.plan.finish()).await;
                let _ = done.send(());
                self.finished = true;
                return;
            }
        };
        let replied = store_all(&*self.store, rows).await;
        if answering
            && replied
            && let Some(mark) = self.told.take()
        {
            self.answers.send_if_modified(|answered| {
                let later = mark > *answered;
                *answered = (*answered).max(mark);
                later
            });
        }
    }
}

/// Waits until the call has its thread, or until nothing can give it the thread.
async fn thread_taken(taken: &mut Option<watch::Receiver<bool>>) {
    if let Some(taken) = taken {
        let _ = taken.wait_for(|taken| *taken).await;
    }
}

impl VoiceTurns {
    /// `taken`, when given, turns true once the call has its thread. Rows wait for it, or
    /// for the end of the call.
    pub fn new(
        store: Arc<dyn TurnStore>,
        captions: CaptionSink,
        mut taken: Option<watch::Receiver<bool>>,
    ) -> Arc<Self> {
        let (parts, mut arriving) = mpsc::unbounded_channel::<Part>();
        let (answers, answered) = watch::channel(0u64);
        tokio::spawn(async move {
            let mut storing = Storing {
                store,
                captions: captions.clone(),
                answers,
                plan: TurnPlan::default(),
                finished: false,
                told: None,
            };
            let mut open = taken.is_none();
            let mut waiting = VecDeque::new();
            loop {
                let part = tokio::select! {
                    biased;
                    () = thread_taken(&mut taken), if !open => {
                        open = true;
                        storing.take_all(&mut waiting).await;
                        continue;
                    }
                    part = arriving.recv() => match part {
                        Some(part) => part,
                        // A call dropped without its end still stores what it said.
                        None => {
                            storing.take_all(&mut waiting).await;
                            break;
                        }
                    },
                };
                if let Part::Caption(caption) = part {
                    // While the rows wait, a caption still shows the words in progress,
                    // and the empty caption sent after told words waits with their rows.
                    // A newer caption of the same speaker replaces the empty one waiting.
                    if !open && caption.text.is_empty() {
                        waiting.push_back(Part::Caption(caption));
                    } else {
                        if !open {
                            waiting.retain(|part| {
                                !matches!(part, Part::Caption(queued) if queued.role == caption.role && queued.participant == caption.participant)
                            });
                        }
                        captions(caption);
                    }
                    continue;
                }
                if !open {
                    if !matches!(part, Part::Finish(_)) {
                        waiting.push_back(part);
                        continue;
                    }
                    open = true;
                    storing.take_all(&mut waiting).await;
                }
                storing.take(part).await;
            }
        });
        Arc::new(VoiceTurns { parts, answered })
    }

    /// The last message mark the agent has answered, by a reply stored after it.
    pub fn answered(&self) -> watch::Receiver<u64> {
        self.answered.clone()
    }

    /// The recorder the voice chat's tools report each call to.
    pub fn recorder(self: &Arc<Self>) -> CallRecorder {
        let parts = self.parts.clone();
        Arc::new(move |record| {
            let _ = parts.send(Part::Called(record));
        })
    }

    /// Store what is left, once the session has stopped and told the transcript the rest.
    pub async fn finish(&self) {
        let (done, stored) = oneshot::channel();
        if self.parts.send(Part::Finish(done)).is_ok() {
            let _ = stored.await;
        }
    }

    fn send(&self, part: Part) {
        let _ = self.parts.send(part);
    }
}

/// A row that fails to store is logged and skipped, so the rows after it still land.
/// Answers whether a reply with words was stored.
async fn store_all(store: &dyn TurnStore, rows: Vec<TurnRow>) -> bool {
    let mut replied = false;
    for row in rows {
        let reply = matches!(&row, TurnRow::Reply { text, .. } if !text.is_empty());
        match store.store(row).await {
            Ok(()) => replied |= reply,
            Err(error) => log_warn!("[VoiceChat] Could not store a turn of the call: {error:#}"),
        }
    }
    replied
}

impl VoiceTranscript for VoiceTurns {
    fn listening(&self, by: Option<&Participant>, text: &str) {
        self.send(Part::Caption(VoiceCaption {
            role: CaptionRole::User,
            participant: by.map(|by| by.id.clone()),
            text: text.to_string(),
            heard: None,
        }));
    }

    fn speaking(&self, text: &str, heard: usize) {
        self.send(Part::Caption(VoiceCaption {
            role: CaptionRole::Agent,
            participant: None,
            text: text.to_string(),
            heard: Some(heard),
        }));
    }

    fn heard(&self, by: Option<&Participant>, text: &str) {
        self.send(Part::Heard(by.cloned(), text.to_string()));
    }

    fn tool_started(&self) {
        self.send(Part::ToolStarted);
    }

    fn said(&self, text: &str) {
        self.send(Part::Said(text.to_string()));
    }

    fn told(&self, mark: u64) {
        self.send(Part::Told(mark));
    }
}

/// Gives messages to the call, as the model reads them, marks where in the call they were
/// given, and asks it to answer them. Answers false when the call took none: the session has
/// ended, or the messages do not fit in what the call can take.
pub type CallInbox = Arc<dyn Fn(&[String], u64) -> bool + Send + Sync>;

/// Whose conversation a call continues, for the messages typed into it during the call.
#[derive(Debug, Clone)]
pub enum TypedIn {
    /// The agent's own conversation with the person who started the call, when known.
    Conversation { caller: Option<ForwardedSender> },
    /// A group's. Each message there names its author.
    Group,
}

/// The call's turn on its thread. It holds the thread's claim, so a message a person sends
/// to the thread while the call runs is handed to the call and answered by voice, and a
/// message from another agent or the runtime waits for a text turn after the call. It holds the thread's mutex
/// until the call ends, so a turn that waits for the thread reads the call's last words.
pub struct ThreadHold {
    closing: CancellationToken,
    releasing: CancellationToken,
    closed: CancellationToken,
    task: Option<tokio::task::JoinHandle<()>>,
}

impl ThreadHold {
    /// Claim `thread_id` for `request_id` once no other turn holds it, and give each
    /// message to `inbox`. A message counts as answered once `answered` reaches its mark.
    /// `taken` turns true once the call has the thread's mutex.
    pub fn take(
        thread_id: String,
        request_id: String,
        typed_in: TypedIn,
        inbox: CallInbox,
        answered: watch::Receiver<u64>,
        taken: watch::Sender<bool>,
    ) -> Self {
        let closing = CancellationToken::new();
        let releasing = CancellationToken::new();
        let closed = CancellationToken::new();
        let task = tokio::spawn(hold(
            thread_id,
            request_id,
            typed_in,
            inbox,
            answered,
            HoldSignals {
                closing: closing.clone(),
                releasing: releasing.clone(),
                closed: closed.clone(),
                has_thread: taken,
            },
        ));
        ThreadHold {
            closing,
            releasing,
            closed,
            task: Some(task),
        }
    }

    /// Stop giving messages to the call, before its session stops. A message sent after
    /// this gets a text turn once the hold is released.
    pub async fn close(&self) {
        self.closing.cancel();
        self.closed.cancelled().await;
    }

    /// Give the thread back. A message the call did not take gets a text turn.
    pub async fn release(mut self) {
        self.closing.cancel();
        self.releasing.cancel();
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
    }
}

impl Drop for ThreadHold {
    fn drop(&mut self) {
        self.closing.cancel();
        self.releasing.cancel();
    }
}

/// How `ThreadHold` steers its task: `closing` stops the hand-overs, `releasing` gives the
/// thread back, and the task cancels `closed` once it gives the call no more messages and
/// sets `has_thread` once it has the thread's mutex.
struct HoldSignals {
    closing: CancellationToken,
    releasing: CancellationToken,
    closed: CancellationToken,
    has_thread: watch::Sender<bool>,
}

/// The hold's task. The hand-overs are told while the claim waits for the thread's mutex
/// too, since another turn can still be leaving it.
async fn hold(
    thread_id: String,
    request_id: String,
    typed_in: TypedIn,
    inbox: CallInbox,
    mut answered: watch::Receiver<u64>,
    signals: HoldSignals,
) {
    let HoldSignals {
        closing,
        releasing,
        closed,
        has_thread,
    } = signals;
    let closed = closed.drop_guard();
    let Some(claim) = THREAD_TURN_SERVICE
        .claim_when_free_unless(&thread_id, &request_id, closing.cancelled())
        .await
    else {
        return;
    };
    // The call is the thread's turn, so an idle compaction waits for the next idle time.
    COMPACTION_SERVICE.cancel_idle(&thread_id);
    let mut held = Box::pin(claim.run(async {
        has_thread.send_replace(true);
        releasing.cancelled().await;
        Ok(())
    }));
    let mut done = false;
    let mut untold = Vec::new();
    // Messages the session took, by the mark they were given at.
    let mut told: Vec<(u64, Vec<PendingMessage>)> = Vec::new();
    let mut marks = 0;
    // Each id is given to the call or kept for a turn after it once, so a message sent again
    // under its id is dropped.
    let mut given: HashSet<String> = HashSet::new();
    loop {
        tokio::select! {
            biased;
            _ = closing.cancelled() => break,
            _ = claim.handed_over() => {
                let mut messages = claim.drain(Some(&written_by_a_person)).unwrap_or_default();
                messages.retain(|message| given.insert(message.id.clone()));
                if messages.is_empty() {
                    continue;
                }
                marks += 1;
                let (taken, refused) = tell(&inbox, messages, marks, &typed_in).await;
                untold.extend(refused);
                if !taken.is_empty() {
                    told.push((marks, taken));
                }
                settle_answered(&mut told, *answered.borrow_and_update());
            }
            Ok(()) = answered.changed(), if !told.is_empty() => {
                settle_answered(&mut told, *answered.borrow_and_update());
            }
            result = &mut held, if !done => {
                done = true;
                if let Err(error) = result {
                    log_warn!("[VoiceChat] The call's turn on its thread failed: {error:#}");
                }
            }
        }
    }
    // A message sent from now on takes the thread for a turn of its own, which runs once
    // this hold leaves the mutex.
    claim.close();
    let mut rest = claim.drain(None).unwrap_or_default();
    rest.retain(|message| given.insert(message.id.clone()));
    untold.extend(rest);
    drop(closed);
    tokio::select! {
        biased;
        _ = &mut held, if !done => {}
        // Still waiting for the mutex: nothing of the call needs it any more.
        _ = releasing.cancelled() => {}
    }
    drop(held);
    let mut rest = claim.end();
    rest.retain(|message| given.insert(message.id.clone()));
    untold.extend(rest);
    // The call stored its last rows before the release, so nothing more is answered.
    settle_answered(&mut told, *answered.borrow());
    untold.extend(told.into_iter().flat_map(|(_, messages)| messages));
    tokio::spawn(answer_after_call(untold));
}

/// End the record of each told message the agent has answered.
fn settle_answered(told: &mut Vec<(u64, Vec<PendingMessage>)>, answered: u64) {
    told.retain_mut(|(mark, messages)| {
        if *mark > answered {
            return true;
        }
        tokio::spawn(settle_told(
            std::mem::take(messages)
                .into_iter()
                .map(|message| message.id)
                .collect(),
        ));
        false
    });
}

/// Give messages to the call. Answers the messages the session took, then those it did not.
async fn tell(
    inbox: &CallInbox,
    messages: Vec<PendingMessage>,
    mark: u64,
    typed_in: &TypedIn,
) -> (Vec<PendingMessage>, Vec<PendingMessage>) {
    if messages.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let mut spoken = Vec::with_capacity(messages.len());
    for message in &messages {
        spoken.push(spoken_form(message, typed_in).await);
    }
    if !inbox(&spoken, mark) {
        return (Vec::new(), messages);
    }
    log_info!(
        "[VoiceChat] Handed {} message(s) to the call",
        messages.len()
    );
    (messages, Vec::new())
}

/// The call answered these messages, so none is owed after a restart. The sender records a
/// message as owed before it stores its row, so the record is ended once the row exists.
async fn settle_told(ids: Vec<String>) {
    let mut stored = Vec::new();
    for id in ids {
        if stored_row(&id).await.is_some() {
            stored.push(id);
        }
    }
    if !stored.is_empty() {
        PENDING_WORK_SERVICE.finish(PendingWorkKind::Chat, stored);
    }
}

/// A handed-over message's row, once its sender has stored it, which happens after the
/// hand-over. `None` when it is not stored within two seconds.
async fn stored_row(id: &str) -> Option<crate::db::models::ConversationMessage> {
    for _ in 0..20 {
        match find_message(id).await {
            Ok(Some(row)) => return Some(row),
            Ok(None) => tokio::time::sleep(std::time::Duration::from_millis(100)).await,
            Err(error) => {
                log_warn!("[VoiceChat] Could not read message {id}: {error:#}");
                return None;
            }
        }
    }
    None
}

/// A message of a person's as the call reads it: as history shows it, with a stub per
/// file it has, marked as typed, and named when someone other than the caller wrote it.
/// The context the `prompt-submit` hooks added follows it, as it follows the message in
/// a text turn.
async fn spoken_form(message: &PendingMessage, typed_in: &TypedIn) -> String {
    let attachments = match ATTACHMENT_SERVICE
        .get_meta_by_ids(&message.attachment_ids)
        .await
    {
        Ok(attachments) => (!attachments.is_empty()).then_some(attachments),
        Err(error) => {
            log_warn!(
                "[VoiceChat] Could not read the files of message {}: {error:#}",
                message.id
            );
            None
        }
    };
    let rendered = build_steering_message(&SteeringMessage {
        id: message.id.clone(),
        text: message.text.clone(),
        attachments,
        agent_message: None,
    });
    let text = match rendered {
        ModelMessage::User(user) => match user.content {
            UserContent::Text(text) => text,
            UserContent::Parts(parts) => parts
                .iter()
                .filter_map(|part| match part {
                    UserContentPart::Text(part) => Some(part.text.as_str()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n\n"),
        },
        _ => message.text.clone(),
    };
    let sender = message.sender.as_ref();
    let typed = match typed_in {
        TypedIn::Conversation { caller } => {
            typed_during_call(&text, typist(sender, caller.as_ref()))
        }
        TypedIn::Group => match sender {
            Some(sender) => typed_in_group_during_call(
                without_sender_tag(&text, &sender.id),
                Some(&sender.name),
            ),
            None => typed_in_group_during_call(&text, None),
        },
    };
    match &message.context {
        Some(context) => format!("{typed}\n\n{context}"),
        None => typed,
    }
}

/// The name the call reads a typed message under: its sender's, when both the sender and
/// the caller are known and differ. Otherwise the call reads it as the caller's.
fn typist<'a>(
    sender: Option<&'a ForwardedSender>,
    caller: Option<&ForwardedSender>,
) -> Option<&'a str> {
    sender
        .filter(|sender| caller.is_some_and(|caller| caller.id != sender.id))
        .map(|sender| sender.name.as_str())
}

/// Whether a person wrote the message. The call's tools act for the people of the
/// conversation, so a message from another agent or a task notification waits for a text
/// turn after the call, which reads it as its sender's.
fn written_by_a_person(message: &PendingMessage) -> bool {
    message.agent_message.is_none() && message.task_notification.is_none()
}

/// Messages the call did not answer get a turn of their own, once their row is stored.
async fn answer_after_call(messages: Vec<PendingMessage>) {
    for message in messages {
        match stored_row(&message.id).await {
            // The call ended because the agent left the group.
            Some(row)
                if is_group_thread(&row.thread_id) && active_group(&row.thread_id).is_none() => {}
            Some(row) => INBOUND_MESSAGE_SERVICE.answer_stored(&row),
            None => log_warn!(
                "[VoiceChat] Message {} arrived as the call ended and was not stored",
                message.id
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lib::realtime_providers::openai_realtime::realtime_session::tests::eventually;
    use parking_lot::Mutex;

    fn call(tool: &str) -> ToolCallRecord {
        ToolCallRecord {
            tool: tool.to_string(),
            input: "{}".to_string(),
            output: "ok".to_string(),
            success: true,
            timestamp: "2026-12-16T00:00:00.000Z".to_string(),
            rendered: true,
            truncated: None,
            not_run: false,
        }
    }

    fn typed_by_the_caller(caller: Option<ForwardedSender>) -> TypedIn {
        TypedIn::Conversation { caller }
    }

    fn caller_said(text: &str) -> TurnRow {
        TurnRow::Heard {
            by: None,
            text: text.into(),
        }
    }

    fn step_reply(row: &TurnRow) -> Uuid {
        match row {
            TurnRow::Step { reply, .. } => *reply,
            other => panic!("expected a step, got {other:?}"),
        }
    }

    #[test]
    fn stores_steps_under_the_reply_that_follows_them() {
        let mut plan = TurnPlan::default();
        assert_eq!(
            plan.heard(None, "Are the PRs merged?".into()),
            vec![caller_said("Are the PRs merged?")]
        );
        assert_eq!(
            plan.said("Let me look.".into()),
            vec![TurnRow::Reply {
                reply: None,
                text: "Let me look.".into()
            }]
        );
        plan.tool_started();
        let step = plan.called(call("github_search"));
        let reply = step_reply(&step[0]);
        assert_eq!(
            plan.said("All merged.".into()),
            vec![TurnRow::Reply {
                reply: Some(reply),
                text: "All merged.".into()
            }]
        );
    }

    #[test]
    fn holds_a_record_until_the_words_before_its_call_are_stored() {
        let mut plan = TurnPlan::default();
        // The call finished before the transcript released the words said before it.
        assert_eq!(plan.called(call("memory_search")), vec![]);
        assert_eq!(
            plan.said("Checking.".into()),
            vec![TurnRow::Reply {
                reply: None,
                text: "Checking.".into()
            }]
        );
        let rows = plan.tool_started();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0],
            TurnRow::Step {
                reply: step_reply(&rows[0]),
                call: call("memory_search")
            }
        );
    }

    #[test]
    fn ends_steps_no_words_followed() {
        let mut plan = TurnPlan::default();
        plan.tool_started();
        let reply = step_reply(&plan.called(call("web_fetch"))[0]);
        assert_eq!(
            plan.heard(None, "Never mind.".into()),
            vec![
                TurnRow::Reply {
                    reply: Some(reply),
                    text: String::new()
                },
                caller_said("Never mind."),
            ]
        );
        // A record that arrives before the call ends is stored with its own empty reply.
        plan.tool_started();
        assert_eq!(plan.finish(), vec![]);
        plan.called(call("web_fetch"));
        let rows = plan.finish();
        assert_eq!(rows.len(), 2);
        assert!(matches!(rows[1], TurnRow::Reply { reply: Some(_), .. }));
    }

    struct Rows(Mutex<Vec<TurnRow>>);

    #[async_trait]
    impl TurnStore for Rows {
        async fn store(&self, row: TurnRow) -> anyhow::Result<()> {
            self.0.lock().push(row);
            Ok(())
        }
    }

    #[tokio::test]
    async fn sends_each_caption_after_the_rows_told_before_it() {
        let rows = Arc::new(Rows(Mutex::new(Vec::new())));
        // Each caption, with how many rows were stored when it was sent.
        let captions = Arc::new(Mutex::new(Vec::new()));
        let (into, stored) = (captions.clone(), rows.clone());
        let turns = VoiceTurns::new(
            rows.clone(),
            Arc::new(move |c| {
                let count = stored.0.lock().len();
                into.lock().push((c, count));
            }),
            None,
        );
        turns.listening(None, "What time");
        turns.heard(None, "What time is it?");
        turns.listening(None, "");
        turns.speaking("It is two.", 3);
        turns.said("It is two.");
        turns.speaking("", 0);
        turns.finish().await;
        assert_eq!(
            *rows.0.lock(),
            vec![
                caller_said("What time is it?"),
                TurnRow::Reply {
                    reply: None,
                    text: "It is two.".into()
                },
            ]
        );
        let sent: Vec<(String, usize)> = captions
            .lock()
            .iter()
            .map(|(caption, count)| (caption.text.clone(), *count))
            .collect();
        assert_eq!(
            sent,
            [
                ("What time".into(), 0),
                (String::new(), 1),
                ("It is two.".into(), 1),
                (String::new(), 2),
            ]
        );
    }

    #[tokio::test]
    async fn counts_a_message_answered_by_what_the_agent_says_after_it() {
        let rows = Arc::new(Rows(Mutex::new(Vec::new())));
        let turns = VoiceTurns::new(rows.clone(), Arc::new(|_| {}), None);
        let mut answered = turns.answered();
        // A reply said before the message was given does not answer it.
        turns.said("It is two.");
        turns.told(1);
        // Nor does a tool call, whose result may never be said.
        turns.tool_started();
        turns.heard(None, "Thanks.");
        eventually("the rows", || rows.0.lock().len() == 2).await;
        assert_eq!(*answered.borrow_and_update(), 0);
        turns.said("You're welcome.");
        tokio::time::timeout(std::time::Duration::from_secs(2), answered.changed())
            .await
            .expect("the answer")
            .unwrap();
        assert_eq!(*answered.borrow(), 1);
        turns.finish().await;
    }

    #[tokio::test]
    async fn stores_the_rows_once_the_call_has_its_thread() {
        let rows = Arc::new(Rows(Mutex::new(Vec::new())));
        let captions = Arc::new(Mutex::new(Vec::new()));
        let into = captions.clone();
        let (taken, taken_by_call) = watch::channel(false);
        let turns = VoiceTurns::new(
            rows.clone(),
            Arc::new(move |c: VoiceCaption| into.lock().push(c.text)),
            Some(taken_by_call),
        );
        turns.listening(None, "How far");
        turns.heard(None, "How far are you?");
        turns.said("Halfway.");
        // Captions are sent while the rows wait.
        eventually("the caption", || !captions.lock().is_empty()).await;
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        assert!(rows.0.lock().is_empty());
        taken.send_replace(true);
        eventually("the rows", || rows.0.lock().len() == 2).await;
        assert_eq!(
            *rows.0.lock(),
            vec![
                caller_said("How far are you?"),
                TurnRow::Reply {
                    reply: None,
                    text: "Halfway.".into()
                },
            ]
        );
        turns.finish().await;
    }

    #[tokio::test]
    async fn counts_an_answer_that_waited_for_the_thread_once_it_is_stored() {
        let rows = Arc::new(Rows(Mutex::new(Vec::new())));
        let (taken, taken_by_call) = watch::channel(false);
        let turns = VoiceTurns::new(rows.clone(), Arc::new(|_| {}), Some(taken_by_call));
        let mut answered = turns.answered();
        turns.told(1);
        turns.said("Use staging, then.");
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        assert_eq!(*answered.borrow_and_update(), 0);
        taken.send_replace(true);
        // Sent after the gate opened, so it is stored after the rows that waited.
        turns.heard(None, "Thanks.");
        tokio::time::timeout(std::time::Duration::from_secs(2), answered.changed())
            .await
            .expect("the answer")
            .unwrap();
        assert_eq!(*answered.borrow(), 1);
        turns.finish().await;
        assert_eq!(
            *rows.0.lock(),
            vec![
                TurnRow::Reply {
                    reply: None,
                    text: "Use staging, then.".into()
                },
                caller_said("Thanks."),
            ]
        );
    }

    #[tokio::test]
    async fn stores_the_rows_when_nothing_can_give_the_call_its_thread() {
        let rows = Arc::new(Rows(Mutex::new(Vec::new())));
        let (taken, taken_by_call) = watch::channel(false);
        let turns = VoiceTurns::new(rows.clone(), Arc::new(|_| {}), Some(taken_by_call));
        turns.heard(None, "How far are you?");
        drop(taken);
        eventually("the row", || rows.0.lock().len() == 1).await;
        turns.finish().await;
    }

    #[tokio::test]
    async fn empties_a_caption_only_once_the_rows_that_waited_are_stored() {
        let rows = Arc::new(Rows(Mutex::new(Vec::new())));
        let captions = Arc::new(Mutex::new(Vec::new()));
        let (into, stored) = (captions.clone(), rows.clone());
        let (taken, taken_by_call) = watch::channel(false);
        let turns = VoiceTurns::new(
            rows.clone(),
            Arc::new(move |c: VoiceCaption| {
                let count = stored.0.lock().len();
                into.lock().push((c.text, count));
            }),
            Some(taken_by_call),
        );
        turns.speaking("Halfway.", 8);
        turns.said("Halfway.");
        turns.speaking("", 0);
        eventually("the caption", || !captions.lock().is_empty()).await;
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        assert_eq!(*captions.lock(), [("Halfway.".to_string(), 0)]);
        taken.send_replace(true);
        eventually("the empty caption", || captions.lock().len() == 2).await;
        assert_eq!(captions.lock()[1], (String::new(), 1));
        turns.finish().await;
    }

    #[tokio::test]
    async fn keeps_a_newer_caption_when_the_rows_that_waited_are_stored() {
        let rows = Arc::new(Rows(Mutex::new(Vec::new())));
        let captions = Arc::new(Mutex::new(Vec::new()));
        let into = captions.clone();
        let (taken, taken_by_call) = watch::channel(false);
        let turns = VoiceTurns::new(
            rows.clone(),
            Arc::new(move |c: VoiceCaption| into.lock().push(c.text)),
            Some(taken_by_call),
        );
        turns.speaking("Halfway.", 8);
        turns.said("Halfway.");
        turns.speaking("", 0);
        turns.speaking("Almost done.", 4);
        eventually("the captions", || captions.lock().len() == 2).await;
        taken.send_replace(true);
        eventually("the row", || rows.0.lock().len() == 1).await;
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        assert_eq!(*captions.lock(), ["Halfway.", "Almost done."]);
        turns.finish().await;
    }

    #[tokio::test]
    async fn stores_the_rows_at_the_end_of_a_call_that_never_had_its_thread() {
        let rows = Arc::new(Rows(Mutex::new(Vec::new())));
        let (_taken, taken_by_call) = watch::channel(false);
        let turns = VoiceTurns::new(rows.clone(), Arc::new(|_| {}), Some(taken_by_call));
        turns.heard(None, "How far are you?");
        turns.said("Halfway.");
        tokio::time::timeout(std::time::Duration::from_secs(2), turns.finish())
            .await
            .expect("the end of the call stores the rows");
        assert_eq!(rows.0.lock().len(), 2);
    }

    #[tokio::test]
    async fn tells_the_call_it_has_its_thread_once_another_turn_leaves_it() {
        let (leave, left) = oneshot::channel::<()>();
        let goal = tokio::spawn(THREAD_TURN_SERVICE.run("t-taken", async {
            let _ = left.await;
        }));
        eventually("the goal turn", || {
            THREAD_TURN_SERVICE.is_tracked("t-taken")
        })
        .await;
        let (taken, mut taken_by_call) = watch::channel(false);
        let hold = ThreadHold::take(
            "t-taken".into(),
            "call-8".into(),
            typed_by_the_caller(None),
            told_into(&Arc::new(Mutex::new(Vec::new()))),
            watch::channel(0).1,
            taken,
        );
        eventually("the claim", || THREAD_TURN_SERVICE.is_claimed("t-taken")).await;
        assert!(!*taken_by_call.borrow());
        let _ = leave.send(());
        goal.await.unwrap();
        tokio::time::timeout(
            std::time::Duration::from_secs(2),
            taken_by_call.wait_for(|taken| *taken),
        )
        .await
        .expect("the thread")
        .unwrap();
        hold.release().await;
    }

    const AGENT: &str = "agent-voice";
    const USER: &str = "user-voice";

    async fn seed_thread(id: &str) {
        use crate::db::models::{NewAgentWorkspace, NewConversationThread};
        use crate::db::schema::{agent_workspaces, conversation_threads};
        use diesel::prelude::*;
        let id = id.to_string();
        crate::db::run(move |conn| {
            let mut agent = NewAgentWorkspace::new(USER, "", "", "", "", "");
            agent.id = AGENT.into();
            diesel::insert_into(agent_workspaces::table)
                .values(&agent)
                .execute(conn)?;
            let mut thread = NewConversationThread::new(AGENT, USER);
            thread.id = id;
            thread.title = Some("Releases".into());
            diesel::insert_into(conversation_threads::table)
                .values(&thread)
                .execute(conn)?;
            Ok(())
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn stores_a_call_that_a_client_reads_as_a_text_turn() {
        let _db = crate::db::testing::test_db();
        seed_thread("t-voice").await;
        let store = ConversationTurns {
            agent_id: AGENT.into(),
            user_id: USER.into(),
            thread_id: "t-voice".into(),
            request_id: "call-1".into(),
            sender: Some(ada()),
        };
        let reply = Uuid::new_v4();
        for row in [
            caller_said("Are the PRs merged?"),
            TurnRow::Step {
                reply,
                call: call("github_search"),
            },
            TurnRow::Reply {
                reply: Some(reply),
                text: "All merged.".into(),
            },
        ] {
            store.store(row).await.unwrap();
        }
        let thread = CONVERSATION_SERVICE
            .get_thread(USER, AGENT, "t-voice", None)
            .await
            .unwrap()
            .unwrap();
        let messages = serde_json::to_value(&thread.messages).unwrap();
        let messages = messages.as_array().unwrap();
        assert_eq!(messages.len(), 2, "{messages:#?}");
        assert_eq!(messages[0]["role"], "USER");
        assert_eq!(messages[0]["content"], "Are the PRs merged?");
        assert_eq!(messages[0]["senderId"], "ada@example.com");
        assert_eq!(messages[0]["senderName"], "Ada");
        assert_eq!(messages[1]["role"], "AGENT");
        assert_eq!(messages[1]["content"], "All merged.");
        assert_eq!(messages[1]["toolCalls"][0]["tool"], "github_search");
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn gives_a_message_sent_during_the_call_to_the_call() {
        let _db = crate::db::testing::test_db();
        let heard = Arc::new(Mutex::new(Vec::<String>::new()));
        let hold = ThreadHold::take(
            "t-hold".into(),
            "call-2".into(),
            typed_by_the_caller(None),
            told_into(&heard),
            watch::channel(0).1,
            watch::channel(false).0,
        );
        eventually("the claim", || THREAD_TURN_SERVICE.is_claimed("t-hold")).await;
        let typed = PendingMessage {
            id: "m-typed".into(),
            text: "Use the staging cluster.".into(),
            attachment_ids: Vec::new(),
            agent_message: None,
            task_notification: None,
            sender: None,
            context: None,
        };
        // Handed to the call, so no turn of its own starts.
        assert!(
            THREAD_TURN_SERVICE
                .claim_or_offer("t-hold", typed)
                .is_none()
        );
        eventually("the hand-over", || !heard.lock().is_empty()).await;
        assert_eq!(
            *heard.lock(),
            [typed_during_call("Use the staging cluster.", None)]
        );
        hold.release().await;
        assert!(!THREAD_TURN_SERVICE.is_claimed("t-hold"));
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn keeps_a_message_the_person_did_not_write_for_a_turn_after_the_call() {
        let _db = crate::db::testing::test_db();
        let heard = Arc::new(Mutex::new(Vec::<String>::new()));
        let hold = ThreadHold::take(
            "t-hold-other".into(),
            "call-3".into(),
            typed_by_the_caller(None),
            told_into(&heard),
            watch::channel(0).1,
            watch::channel(false).0,
        );
        eventually("the claim", || {
            THREAD_TURN_SERVICE.is_claimed("t-hold-other")
        })
        .await;
        let notice = PendingMessage {
            task_notification: Some(crate::types::TaskNotificationOrigin {
                task_id: "task-1".into(),
            }),
            ..typed("m-notice")
        };
        assert!(
            THREAD_TURN_SERVICE
                .claim_or_offer("t-hold-other", notice)
                .is_none()
        );
        assert!(
            THREAD_TURN_SERVICE
                .claim_or_offer("t-hold-other", typed("m-typed"))
                .is_none()
        );
        eventually("the hand-over", || !heard.lock().is_empty()).await;
        assert_eq!(
            *heard.lock(),
            [typed_during_call("Use the staging cluster.", None)]
        );
        // Kept for the turn after the call.
        assert_eq!(THREAD_TURN_SERVICE.pending_count("t-hold-other"), 1);
        hold.release().await;
    }

    fn typed(id: &str) -> PendingMessage {
        PendingMessage {
            id: id.into(),
            text: "Use the staging cluster.".into(),
            attachment_ids: Vec::new(),
            agent_message: None,
            task_notification: None,
            sender: None,
            context: None,
        }
    }

    fn ada() -> ForwardedSender {
        ForwardedSender {
            id: "ada@example.com".into(),
            name: "Ada".into(),
        }
    }

    fn grace() -> ForwardedSender {
        ForwardedSender {
            id: "grace@example.com".into(),
            name: "Grace".into(),
        }
    }

    fn from(id: &str, sender: ForwardedSender) -> PendingMessage {
        PendingMessage {
            sender: Some(sender),
            ..typed(id)
        }
    }

    #[test]
    fn names_the_typist_only_when_both_people_are_known_and_differ() {
        assert_eq!(typist(Some(&grace()), Some(&ada())), Some("Grace"));
        assert_eq!(typist(Some(&ada()), Some(&ada())), None);
        assert_eq!(typist(Some(&grace()), None), None);
        assert_eq!(typist(None, Some(&ada())), None);
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn names_a_message_someone_else_typed_during_the_call() {
        let _db = crate::db::testing::test_db();
        let heard = Arc::new(Mutex::new(Vec::<String>::new()));
        let hold = ThreadHold::take(
            "t-hold-two".into(),
            "call-6".into(),
            typed_by_the_caller(Some(ada())),
            told_into(&heard),
            watch::channel(0).1,
            watch::channel(false).0,
        );
        eventually("the claim", || THREAD_TURN_SERVICE.is_claimed("t-hold-two")).await;
        // One at a time, so the hand-overs keep this order.
        for (count, message) in [from("m-ada", ada()), from("m-grace", grace())]
            .into_iter()
            .enumerate()
        {
            assert!(
                THREAD_TURN_SERVICE
                    .claim_or_offer("t-hold-two", message)
                    .is_none()
            );
            eventually("the hand-over", || heard.lock().len() == count + 1).await;
        }
        assert_eq!(
            *heard.lock(),
            [
                typed_during_call("Use the staging cluster.", None),
                typed_during_call("Use the staging cluster.", Some("Grace")),
            ]
        );
        hold.release().await;
    }

    /// The context an extension's `prompt-submit` hook added reaches the call after the
    /// message, as it reaches a text turn.
    #[tokio::test]
    #[serial_test::serial]
    async fn gives_the_call_a_typed_messages_hook_context() {
        let _db = crate::db::testing::test_db();
        let heard = Arc::new(Mutex::new(Vec::<String>::new()));
        let hold = ThreadHold::take(
            "t-hold-context".into(),
            "call-context".into(),
            typed_by_the_caller(None),
            told_into(&heard),
            watch::channel(0).1,
            watch::channel(false).0,
        );
        eventually("the claim", || {
            THREAD_TURN_SERVICE.is_claimed("t-hold-context")
        })
        .await;
        let context = "<extension-context extension=\"house-rules\">\nStaging is shared.\n</extension-context>";
        let message = PendingMessage {
            context: Some(context.into()),
            ..typed("m-context")
        };
        assert!(
            THREAD_TURN_SERVICE
                .claim_or_offer("t-hold-context", message)
                .is_none()
        );
        eventually("the hand-over", || !heard.lock().is_empty()).await;
        assert_eq!(
            *heard.lock(),
            [format!(
                "{}\n\n{context}",
                typed_during_call("Use the staging cluster.", None)
            )]
        );
        hold.release().await;
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn gives_a_message_sent_again_to_the_call_once() {
        let _db = crate::db::testing::test_db();
        let heard = Arc::new(Mutex::new(Vec::<String>::new()));
        let hold = ThreadHold::take(
            "t-hold-again".into(),
            "call-7".into(),
            typed_by_the_caller(Some(ada())),
            told_into(&heard),
            watch::channel(0).1,
            watch::channel(false).0,
        );
        eventually("the claim", || {
            THREAD_TURN_SERVICE.is_claimed("t-hold-again")
        })
        .await;
        assert!(
            THREAD_TURN_SERVICE
                .claim_or_offer("t-hold-again", typed("m-again"))
                .is_none()
        );
        eventually("the hand-over", || !heard.lock().is_empty()).await;
        // Sent again under its id after a reconnect.
        assert!(
            THREAD_TURN_SERVICE
                .claim_or_offer("t-hold-again", typed("m-again"))
                .is_none()
        );
        hold.release().await;
        assert_eq!(
            *heard.lock(),
            [typed_during_call("Use the staging cluster.", None)]
        );
    }

    fn told_into(heard: &Arc<Mutex<Vec<String>>>) -> CallInbox {
        let into = heard.clone();
        Arc::new(move |messages: &[String], _mark: u64| {
            into.lock().extend(messages.iter().cloned());
            true
        })
    }

    #[tokio::test]
    async fn tells_messages_while_another_turn_leaves_the_thread_and_ends_without_it() {
        let (leave, left) = oneshot::channel::<()>();
        // A goal turn holds the thread's mutex for as long as this test wants.
        let goal = tokio::spawn(THREAD_TURN_SERVICE.run("t-busy", async {
            let _ = left.await;
        }));
        eventually("the goal turn", || THREAD_TURN_SERVICE.is_tracked("t-busy")).await;
        let heard = Arc::new(Mutex::new(Vec::new()));
        let hold = ThreadHold::take(
            "t-busy".into(),
            "call-3".into(),
            typed_by_the_caller(None),
            told_into(&heard),
            watch::channel(0).1,
            watch::channel(false).0,
        );
        eventually("the claim", || THREAD_TURN_SERVICE.is_claimed("t-busy")).await;
        assert!(
            THREAD_TURN_SERVICE
                .claim_or_offer("t-busy", typed("m-busy"))
                .is_none()
        );
        eventually("the hand-over", || !heard.lock().is_empty()).await;

        // Hang-up does not wait for the goal turn.
        tokio::time::timeout(std::time::Duration::from_secs(2), hold.release())
            .await
            .expect("the hold let go while the mutex was held");
        assert!(!THREAD_TURN_SERVICE.is_claimed("t-busy"));
        let _ = leave.send(());
        goal.await.unwrap();
    }

    #[tokio::test]
    async fn a_message_sent_once_the_call_ends_takes_a_turn_of_its_own() {
        let heard = Arc::new(Mutex::new(Vec::new()));
        let hold = ThreadHold::take(
            "t-ending".into(),
            "call-4".into(),
            typed_by_the_caller(None),
            told_into(&heard),
            watch::channel(0).1,
            watch::channel(false).0,
        );
        eventually("the claim", || THREAD_TURN_SERVICE.is_claimed("t-ending")).await;
        hold.close().await;

        let own = THREAD_TURN_SERVICE
            .claim_or_offer("t-ending", typed("m-late"))
            .expect("a turn of its own");
        assert!(heard.lock().is_empty());
        // That turn runs once the call has given the thread back.
        let ran = tokio::spawn({
            let own = own.clone();
            async move { own.run(async { Ok(()) }).await }
        });
        tokio::task::yield_now().await;
        assert!(!ran.is_finished());
        hold.release().await;
        ran.await.unwrap().unwrap();
        own.end();
    }

    #[test]
    fn keeps_the_messages_not_answered_yet_for_a_turn_after_the_call() {
        let mut told = vec![(1, vec![typed("m-1")]), (2, vec![typed("m-2")])];
        // Called outside a runtime, so the answered batch's record is left to the test.
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let _entered = runtime.enter();
        settle_answered(&mut told, 1);
        assert_eq!(told, vec![(2, vec![typed("m-2")])]);
    }

    #[tokio::test]
    async fn hands_back_the_messages_a_stopped_session_did_not_take() {
        let refused: CallInbox = Arc::new(|_: &[String], _: u64| false);
        let (taken, untold) = tell(
            &refused,
            vec![typed("m-refused")],
            1,
            &typed_by_the_caller(None),
        )
        .await;
        assert!(taken.is_empty());
        assert_eq!(untold, vec![typed("m-refused")]);
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn ends_the_record_of_a_told_message_during_the_call() {
        let _db = crate::db::testing::test_db();
        seed_thread("t-told").await;
        let added = CONVERSATION_SERVICE
            .add_message(
                "t-told",
                MessageInput::new(
                    "Use the staging cluster.",
                    MessageRole::User,
                    MessageTrigger::UserInput,
                ),
            )
            .await
            .unwrap();
        let id = added.message.id.clone();
        PENDING_WORK_SERVICE
            .begin(PendingWorkKind::Chat, &id, serde_json::json!({}))
            .await
            .unwrap();
        let owed = || async {
            PENDING_WORK_SERVICE
                .rows(PendingWorkKind::Chat)
                .await
                .unwrap()
                .len()
        };
        assert_eq!(owed().await, 1);

        let heard = Arc::new(Mutex::new(Vec::new()));
        let (answered, answers) = watch::channel(0);
        let hold = ThreadHold::take(
            "t-told".into(),
            "call-5".into(),
            typed_by_the_caller(None),
            told_into(&heard),
            answers,
            watch::channel(false).0,
        );
        eventually("the claim", || THREAD_TURN_SERVICE.is_claimed("t-told")).await;
        assert!(
            THREAD_TURN_SERVICE
                .claim_or_offer("t-told", typed(&id))
                .is_none()
        );
        eventually("the hand-over", || !heard.lock().is_empty()).await;
        // Owed until the agent answers, so a restart before then answers it as text.
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        PENDING_WORK_SERVICE.flush().await;
        assert_eq!(owed().await, 1);

        // The agent's answer ends the record while the call still runs, so a restart
        // mid-call does not answer it again.
        answered.send_replace(1);
        for _ in 0..50 {
            PENDING_WORK_SERVICE.flush().await;
            if owed().await == 0 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert_eq!(owed().await, 0);
        hold.release().await;
    }
}
