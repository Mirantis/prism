//! The group chats this agent is in: their agents, their conversations, and what happens
//! to a message of one.
//!
//! A message arrives twice when a person wrote it: on that person's own connection, and
//! as the delivery service's copy. The copy is history, stored as `relayed`. The person's
//! own makes the row theirs, whichever came first, and only then the agent decides
//! whether it acts (`group_addressing`). Another agent's message comes from the delivery
//! service alone. A message the agent does not act on is stored without a turn. Both copies
//! have to say the same: the runtime never puts words or names from one into the other.
//!
//! A message is owed a decision from before it is stored until the agent has decided
//! (`PendingWorkKind::GroupMessage`), so a restart in between decides it at the next boot.
//! `group_messages.acted` changes in the transaction that records the turn as owed, so a
//! message starts one turn at most.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use chrono::{DateTime, Utc};
use diesel::prelude::*;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::config::CONFIG;
use crate::db::models::{
    ConversationMessage, Group, GroupMessage, MessageRole, MessageTrigger, NewGroup,
    NewGroupMessage, ThreadSource,
};
use crate::db::schema::conversation_messages::dsl as m;
use crate::db::schema::conversation_threads::dsl as t;
use crate::db::schema::group_messages::dsl as gm;
use crate::db::schema::groups::dsl as g;
use crate::db::sql_types::DbDateTime;
use crate::lib::forwarded_sender::clean_sender;
use crate::lib::log_redaction::err_json;
use crate::lib::spend_context::{SpendContext, SpendSource, SpendSourceKind, with_spend_context};
use crate::lib::telemetry::{agent_props, track_event};
use crate::prompts::agent_message_prompt::{AgentMessageColumns, agent_message_origin};
use crate::prompts::group_prompt::{GROUPS_LISTED, GroupChat, GroupListing, join_names};
use crate::prompts::relayed_message_prompt::RELAYED_TRIGGER_NAME;
use crate::protocol::chat_protocol::{AgentMessageKind, GroupRow, NackCode};
use crate::services::compaction_service::COMPACTION_SERVICE;
use crate::services::conversation_engine_service::extension_context_id;
use crate::services::conversation_service::{
    CONVERSATION_SERVICE, LiveThread, MessageInput, insert_hidden_after,
};
use crate::services::extensions::hooks::{PromptOutcome, prompt_submit};
use crate::services::goal_service::GOAL_SERVICE;
use crate::services::groups::group_addressing::{Addressed, addressed};
use crate::services::groups::group_names::shown_name;
use crate::services::groups::group_threads::{self, active_group, group_thread_key};
use crate::services::groups::group_tools::{ToolOutcome, report_group_verdict};
use crate::services::inbound_message_service::{
    Acceptance, INBOUND_MESSAGE_SERVICE, InboundMessage, InboundMessageError, InboundSender,
    STARTING, find_message,
};
use crate::services::message_delivery_service::MESSAGE_DELIVERY_SERVICE;
use crate::services::pending_work_service::{
    PENDING_WORK_SERVICE, PendingWorkItem, PendingWorkKind,
};
use crate::services::question_cards::question_card_service::{ClosedInChat, QUESTION_CARD_SERVICE};
use crate::services::thread_reply_classifier_service::{
    ClassifyInput, THREAD_REPLY_CLASSIFIER_SERVICE, THREAD_TRANSCRIPT_LINES, ThreadAction,
    ThreadAuthor, ThreadAuthorKind, ThreadLine, ThreadSurface, load_gate_agent,
};
use crate::services::thread_turn_service::THREAD_TURN_SERVICE;
use crate::services::voice::voice_chat_service::VOICE_CHAT_SERVICE;
use crate::support::after_accept::{spawn_after_accept, within_gate};
use crate::support::js;
use crate::types::PromptSource;
use crate::{log_error, log_info, log_warn};

/// The refusal of a person's message to a group the agent is not in.
const NOT_IN_GROUP: &str = "This agent is not in that group.";

/// The refusal of a message on a connection that names nobody.
const NO_SENDER: &str = "This connection does not say who you are, so it cannot write in a group.";

/// How long a removal or a deletion waits for the group's stopped work to end, under the
/// time the delivery service gives one call.
const STOP_WAIT: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 4 });

/// The waits before the second and each later report of one verdict.
const VERDICT_WAITS: [Duration; 3] = [
    Duration::from_secs(1),
    Duration::from_secs(3),
    Duration::from_secs(5),
];

/// An agent of a group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupAgent {
    pub id: String,
    pub name: String,
}

/// A group as the delivery service describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupMembers {
    pub id: String,
    pub name: Option<String>,
    /// This agent's id among `members`.
    pub you: String,
    pub members: Vec<GroupAgent>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupAuthorKind {
    Person,
    Agent,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupAuthor {
    pub kind: GroupAuthorKind,
    pub id: String,
    pub name: String,
}

/// A message the delivery service brought.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeliveredGroupMessage {
    pub id: String,
    pub seq: i64,
    pub author: GroupAuthor,
    pub text: String,
    pub mentions: Vec<String>,
    pub everyone: bool,
    pub created_at: DateTime<Utc>,
}

/// A message on its author's own connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SentGroupMessage {
    pub id: String,
    pub group_id: String,
    pub seq: i64,
    pub text: String,
    pub mentions: Vec<String>,
    pub everyone: bool,
    /// Who the connection says wrote it. A message without is refused.
    pub sender: Option<InboundSender>,
}

impl DeliveredGroupMessage {
    fn said(&self) -> Said<'_> {
        Said {
            text: &self.text,
            mentions: &self.mentions,
            everyone: self.everyone,
        }
    }
}

impl SentGroupMessage {
    fn said(&self) -> Said<'_> {
        Said {
            text: &self.text,
            mentions: &self.mentions,
            everyone: self.everyone,
        }
    }
}

/// What the runtime did with a delivery.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delivery {
    Accepted,
    /// The message was here already.
    Duplicate,
    /// The agent is not in the group, or there is nothing to do.
    Ignored,
    /// The runtime has no such group.
    UnknownGroup,
}

/// A group in `GET /agents/groups`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupSummary {
    pub id: String,
    pub name: Option<String>,
    pub thread_id: String,
    pub members: Vec<GroupAgent>,
}

/// The agents of a stored group.
pub fn agents_of(group: &Group) -> Vec<GroupAgent> {
    serde_json::from_value(group.members.clone()).unwrap_or_default()
}

/// The agent's name as a prompt has it, or its id when the name has nothing to show.
pub fn name_of(agent: &GroupAgent) -> String {
    let name = shown_name(&agent.name);
    if name.is_empty() {
        shown_name(&agent.id)
    } else {
        name
    }
}

/// The group's name, or its agents' names when it has none, as a prompt and a title have
/// it.
fn title_of(group: &Group) -> String {
    let named = group.name.as_deref().map(shown_name);
    named.filter(|name| !name.is_empty()).unwrap_or_else(|| {
        let names: Vec<String> = agents_of(group).iter().map(name_of).collect();
        join_names(&names)
    })
}

/// The names of the group's agents without this one.
fn others_of(group: &Group) -> Vec<String> {
    agents_of(group)
        .iter()
        .filter(|agent| agent.id != group.you)
        .map(name_of)
        .collect()
}

fn columns(message: &ConversationMessage) -> AgentMessageColumns {
    AgentMessageColumns {
        triggered_by: Some(message.triggered_by.as_str().to_string()),
        trigger_name: message.trigger_name.clone(),
        sender_external_id: message.sender_external_id.clone(),
        sender_name: message.sender_name.clone(),
        external_message_id: message.external_message_id.clone(),
    }
}

/// Whether the row is a person's words that only the delivery service brought.
fn is_relayed(message: &ConversationMessage) -> bool {
    message.triggered_by == MessageTrigger::UserInput
        && message.trigger_name.as_deref() == Some(RELAYED_TRIGGER_NAME)
}

/// Whether the row is a person's message from their own connection.
fn is_persons_own(message: &ConversationMessage) -> bool {
    message.role == MessageRole::User
        && message.triggered_by == MessageTrigger::UserInput
        && message.trigger_name.is_none()
}

/// What a message says and whom it names, which its two copies share.
struct Said<'a> {
    text: &'a str,
    mentions: &'a [String],
    everyone: bool,
}

impl Said<'_> {
    /// Whether the stored message says the same. The order of the names means nothing, nor
    /// does white space around the text.
    fn is_of(&self, message: &ConversationMessage, row: &GroupMessage) -> bool {
        let ids = |mentions: &[String]| -> HashSet<String> {
            mentions.iter().map(|id| id.to_lowercase()).collect()
        };
        let stored: Vec<String> = serde_json::from_value(row.mentions.clone()).unwrap_or_default();
        js::trim(self.text) == js::trim(&message.content)
            && self.everyone == row.everyone
            && ids(self.mentions) == ids(&stored)
    }
}

/// Show a stored message to every client. A failure is logged: the message is safe, and
/// what follows from it does not wait for the clients, who read it in the history.
pub(super) async fn show(message: &ConversationMessage) {
    let shown = MESSAGE_DELIVERY_SERVICE
        .show_in_conversation(&CONFIG.owner_user_id(), message)
        .await;
    #[cfg(test)]
    let shown = shown.and(testing::shown());
    if let Err(error) = shown {
        log_error!(
            json!({ "err": err_json(&error), "messageId": message.id }),
            "[Groups] Could not show a message to the clients"
        );
    }
}

/// Whether `sender` is the person who wrote the row, which both have to name.
fn is_from(message: &ConversationMessage, sender: &InboundSender) -> bool {
    message.sender_external_id.as_deref() == Some(sender.id.as_str())
}

fn not_in_group() -> anyhow::Error {
    InboundMessageError::new(NackCode::UnknownThread, NOT_IN_GROUP).into()
}

fn id_conflict() -> anyhow::Error {
    InboundMessageError::new(
        NackCode::IdConflict,
        "That message id is already taken by another message.",
    )
    .into()
}

/// The decision on `message_id` is made.
fn decided(message_id: &str) {
    PENDING_WORK_SERVICE.end(PendingWorkKind::GroupMessage, message_id);
}

/// One event per message the agent decided on.
fn track_decision(message: &ConversationMessage, addressed: Addressed, acts: bool) {
    let mut props = agent_props();
    if let Some(group_id) = active_group(&message.thread_id) {
        props.insert("group.id".to_string(), group_id);
    }
    let from_agent = message.triggered_by == MessageTrigger::AgentMessage;
    props.insert(
        "group.author".to_string(),
        if from_agent { "agent" } else { "person" }.to_string(),
    );
    props.insert(
        "group.addressed".to_string(),
        addressed.as_str().to_string(),
    );
    props.insert("group.acts".to_string(), acts.to_string());
    track_event(
        "group message received",
        Some(&CONFIG.owner_user_id()),
        Some(props),
    );
}

/// A group the agent is in no more.
struct Left {
    group: Group,
    /// It left with this call, and not before.
    now: bool,
}

pub struct GroupService {
    /// Held while a message is looked up and stored, so the two copies of one message
    /// make one row whichever comes first.
    storing: tokio::sync::Mutex<()>,
}

impl GroupService {
    fn new() -> Self {
        Self {
            storing: tokio::sync::Mutex::new(()),
        }
    }

    /// Record the conversation of every stored group. Runs at boot, before anything is
    /// published.
    pub async fn load(&self) -> anyhow::Result<()> {
        let groups: Vec<Group> =
            crate::db::run(|conn| Ok(g::groups.select(Group::as_select()).load(conn)?)).await?;
        for group in groups {
            group_threads::record(&group.thread_id, &group.id, !group.removed);
        }
        Ok(())
    }

    /// The stored group, also one the agent was removed from.
    pub async fn find(&self, group_id: &str) -> anyhow::Result<Option<Group>> {
        let id = group_id.to_string();
        crate::db::run(move |conn| {
            Ok(g::groups
                .find(id)
                .select(Group::as_select())
                .first(conn)
                .optional()?)
        })
        .await
    }

    /// The groups the agent is in, oldest first.
    async fn active(&self) -> anyhow::Result<Vec<Group>> {
        crate::db::run(|conn| {
            Ok(g::groups
                .filter(g::removed.eq(false))
                .order((g::created_at.asc(), g::id.asc()))
                .select(Group::as_select())
                .load(conn)?)
        })
        .await
    }

    /// The groups the agent is in, for a client.
    pub async fn list(&self) -> anyhow::Result<Vec<GroupSummary>> {
        let groups = self.active().await?;
        Ok(groups
            .into_iter()
            .map(|group| GroupSummary {
                members: agents_of(&group),
                id: group.id,
                name: group.name,
                thread_id: group.thread_id,
            })
            .collect())
    }

    /// The group whose conversation `thread_id` holds, for a turn's prompt.
    pub async fn chat_of(&self, thread_id: &str) -> anyhow::Result<Option<GroupChat>> {
        if !group_threads::is_group_thread(thread_id) {
            return Ok(None);
        }
        let id = thread_id.to_string();
        let group = crate::db::run(move |conn| {
            Ok(g::groups
                .filter(g::thread_id.eq(id))
                .select(Group::as_select())
                .first(conn)
                .optional()?)
        })
        .await?;
        Ok(group.map(|group| GroupChat {
            title: title_of(&group),
            others: others_of(&group),
        }))
    }

    /// The groups with the latest messages, for the prompt of the agent's own
    /// conversation. They are compared by day and listed in name order, so a group's
    /// messages change the list once a day at most.
    pub async fn listings(&self) -> anyhow::Result<Vec<GroupListing>> {
        let groups = self.active().await?;
        if groups.is_empty() {
            return Ok(Vec::new());
        }
        let threads: Vec<String> = groups.iter().map(|group| group.thread_id.clone()).collect();
        let last: Vec<Option<DateTime<Utc>>> = crate::db::run(move |conn| {
            threads
                .iter()
                .map(|thread_id| {
                    Ok(m::conversation_messages
                        .filter(m::thread_id.eq(thread_id))
                        .filter(m::internal_step.eq(false))
                        .order(m::created_at.desc())
                        .select(m::created_at)
                        .first(conn)
                        .optional()?)
                })
                .collect()
        })
        .await?;
        let mut listings: Vec<GroupListing> = groups
            .iter()
            .zip(last)
            .map(|(group, last_message_at)| GroupListing {
                title: title_of(group),
                others: others_of(group),
                last_message_at,
            })
            .collect();
        listings.sort_by_key(|listing| {
            std::cmp::Reverse(listing.last_message_at.map(|at| at.date_naive()))
        });
        listings.truncate(GROUPS_LISTED);
        listings.sort_by(|a, b| a.title.cmp(&b.title));
        Ok(listings)
    }

    /// Take the messages a turn answers out of the compacted part of the conversation, so
    /// the turn reads them word for word. For a turn that starts and has the conversation
    /// to itself: before that, a compaction can fold them again.
    pub async fn unfold(&self, ids: Vec<String>) -> anyhow::Result<()> {
        crate::db::run(move |conn| {
            diesel::update(m::conversation_messages.filter(m::id.eq_any(ids)))
                .filter(m::is_compacted.eq(true))
                .set(m::is_compacted.eq(false))
                .execute(conn)?;
            Ok(())
        })
        .await
    }

    /// What the rows of group messages have more than any other row, by row id. A row
    /// that is no group message, such as a step or a card, is not in the answer.
    pub async fn rows(&self, ids: Vec<String>) -> anyhow::Result<HashMap<String, GroupRow>> {
        type Row = (String, Option<i64>, MessageTrigger, Option<String>);
        let rows: Vec<Row> = crate::db::run(move |conn| {
            Ok(gm::group_messages
                .inner_join(m::conversation_messages)
                .filter(gm::message_id.eq_any(ids))
                .select((gm::message_id, gm::seq, m::triggered_by, m::trigger_name))
                .load(conn)?)
        })
        .await?;
        Ok(rows
            .into_iter()
            .map(|(id, seq, triggered_by, trigger_name)| {
                let relayed = triggered_by == MessageTrigger::UserInput
                    && trigger_name.as_deref() == Some(RELAYED_TRIGGER_NAME);
                let row = GroupRow {
                    group_message_id: id.clone(),
                    group_seq: seq,
                    relayed,
                };
                (id, row)
            })
            .collect())
    }

    /// Create or update a group and its conversation.
    pub async fn set_members(&self, described: GroupMembers) -> anyhow::Result<Delivery> {
        let _storing = self.storing.lock().await;
        let agent_id = CONFIG.agent_id().unwrap_or_default();
        let key = group_thread_key(&described.id);
        let thread = CONVERSATION_SERVICE
            .get_or_create_thread_by_external_id(
                &CONFIG.owner_user_id(),
                &agent_id,
                &key,
                Some(LiveThread {
                    source: ThreadSource::Database,
                    channel_id: key.clone(),
                }),
            )
            .await?;
        let (thread_id, now) = (thread.id.clone(), DbDateTime::now());
        let row = NewGroup {
            id: described.id.clone(),
            name: described.name.clone(),
            you: described.you.clone(),
            members: json!(described.members).into(),
            removed: false,
            thread_id: thread_id.clone(),
            created_at: now,
            updated_at: now,
        };
        let created = crate::db::run(move |conn| {
            conn.immediate_transaction(|conn| {
                let known: i64 = g::groups.find(&row.id).count().get_result(conn)?;
                let group = diesel::insert_into(g::groups)
                    .values(&row)
                    .on_conflict(g::id)
                    .do_update()
                    .set((
                        g::name.eq(&row.name),
                        g::you.eq(&row.you),
                        g::members.eq(&row.members),
                        g::removed.eq(false),
                        g::updated_at.eq(row.updated_at),
                    ))
                    .returning(Group::as_returning())
                    .get_result(conn)?;
                // The conversation search names a conversation by its title.
                diesel::update(t::conversation_threads.find(&row.thread_id))
                    .set((
                        t::title.eq(title_of(&group)),
                        t::title_is_placeholder.eq(false),
                    ))
                    .execute(conn)?;
                Ok(known == 0)
            })
        })
        .await?;
        group_threads::record(&thread_id, &described.id, true);
        if created {
            track_membership("group joined", &described.id);
        }
        Ok(Delivery::Accepted)
    }

    /// The agent was removed from a group. Its conversation stays, and its work there
    /// stops. Fails when that takes too long, and the delivery service then asks again.
    pub async fn remove(&self, group_id: &str) -> anyhow::Result<Delivery> {
        let Some(left) = self.leave(group_id).await? else {
            return Ok(Delivery::Ignored);
        };
        if left.now {
            track_membership("group left", group_id);
        }
        self.stop_work(&left.group).await?;
        Ok(if left.now {
            Delivery::Accepted
        } else {
            Delivery::Ignored
        })
    }

    /// Delete a group and its conversation, once the work there has ended. Fails when that
    /// takes too long, and the delivery service then asks again.
    pub async fn delete(&self, group_id: &str) -> anyhow::Result<Delivery> {
        let Some(Left { group, .. }) = self.leave(group_id).await? else {
            return Ok(Delivery::Ignored);
        };
        self.stop_work(&group).await?;
        let _storing = self.storing.lock().await;
        // The group, its messages and its posts go with the conversation.
        crate::db::run(move |conn| {
            diesel::delete(t::conversation_threads.find(group.thread_id)).execute(conn)?;
            Ok(())
        })
        .await?;
        track_membership("group deleted", group_id);
        Ok(Delivery::Accepted)
    }

    /// Record that the agent is in the group no more, so nothing new starts there. `None`
    /// for an unknown group. The record outlasts a restart, and asking again finds it.
    async fn leave(&self, group_id: &str) -> anyhow::Result<Option<Left>> {
        let _storing = self.storing.lock().await;
        let Some(group) = self.find(group_id).await? else {
            return Ok(None);
        };
        let now = !group.removed;
        if now {
            let id = group.id.clone();
            crate::db::run(move |conn| {
                diesel::update(g::groups.find(id))
                    .set((g::removed.eq(true), g::updated_at.eq(DbDateTime::now())))
                    .execute(conn)?;
                Ok(())
            })
            .await?;
        }
        group_threads::record(&group.thread_id, &group.id, false);
        Ok(Some(Left { group, now }))
    }

    /// End the group's voice call here, and stop the turns of its conversation, the running
    /// one and the waiting ones, and its goal. Returns once every client was told that the
    /// conversation is idle, and fails when that takes longer than `STOP_WAIT`.
    async fn stop_work(&self, group: &Group) -> anyhow::Result<()> {
        let thread_id = group.thread_id.as_str();
        if let Some(goal) = GOAL_SERVICE.get_goal_for_thread(thread_id).await? {
            GOAL_SERVICE.stop_goal(&goal.id).await?;
        }
        COMPACTION_SERVICE.cancel_idle(thread_id);
        let ended = async {
            // A call holds the conversation until it ends.
            VOICE_CHAT_SERVICE.leave_group_call(thread_id).await;
            INBOUND_MESSAGE_SERVICE.stop_until_idle(thread_id).await;
            // A compaction holds the conversation without a turn.
            THREAD_TURN_SERVICE.run(thread_id, async {}).await;
        };
        tokio::time::timeout(STOP_WAIT, ended)
            .await
            .map_err(|_| anyhow::anyhow!("the work in the group has not ended"))
    }

    /// Store a message the delivery service brought, and act on it when it is another
    /// agent's and for this one. `history` marks one the agent only reads.
    pub async fn receive(
        &'static self,
        group_id: &str,
        delivered: DeliveredGroupMessage,
        history: bool,
    ) -> anyhow::Result<Delivery> {
        let Some(group) = self.find(group_id).await? else {
            return Ok(Delivery::UnknownGroup);
        };
        if group.removed {
            return Ok(Delivery::Ignored);
        }
        let from_agent = delivered.author.kind == GroupAuthorKind::Agent;
        let own = from_agent && delivered.author.id == group.you;
        let addressed = addressed(&group.you, own, &delivered.mentions, delivered.everyone);
        let decides =
            from_agent && !history && matches!(addressed, Addressed::Named | Addressed::Nobody);

        let message = {
            let _storing = self.storing.lock().await;
            // The agent left the group while the message waited.
            if active_group(&group.thread_id).is_none() {
                return Ok(Delivery::Ignored);
            }
            if let Some(existing) = find_message(&delivered.id).await? {
                return self.place(existing, &group, &delivered, own).await;
            }
            if decides {
                PENDING_WORK_SERVICE
                    .begin(PendingWorkKind::GroupMessage, &delivered.id, json!({}))
                    .await?;
            }
            let row = GroupMessage {
                message_id: delivered.id.clone(),
                group_id: group.id.clone(),
                seq: Some(delivered.seq),
                mentions: json!(delivered.mentions),
                everyone: delivered.everyone,
                acted: own,
            };
            let mut input = delivered_input(&delivered, own);
            input.unanswered = addressed != Addressed::Named || !decides;
            match store(&group.thread_id, input, row, None).await {
                Ok(message) => message,
                Err(error) => {
                    decided(&delivered.id);
                    return Err(error);
                }
            }
        };
        show(&message).await;
        if from_agent && !own && !history {
            self.decide(message, addressed).await;
        }
        Ok(Delivery::Accepted)
    }

    /// The delivery service has a message the runtime holds already: take its place in
    /// the group. A copy that differs from what the runtime holds changes nothing. `own`
    /// marks the agent's own message, whose text the group can have in part.
    async fn place(
        &self,
        existing: ConversationMessage,
        group: &Group,
        delivered: &DeliveredGroupMessage,
        own: bool,
    ) -> anyhow::Result<Delivery> {
        let row = message_and_row(&existing.id)
            .await?
            .map(|(_, row)| row)
            .filter(|row| row.group_id == group.id);
        let same = row.as_ref().is_some_and(|row| {
            if existing.role == MessageRole::Agent {
                return own;
            }
            let from_agent = existing.triggered_by == MessageTrigger::AgentMessage;
            from_agent == (delivered.author.kind == GroupAuthorKind::Agent)
                && existing.sender_external_id.is_some()
                && existing.sender_external_id == clean_sender(Some(&delivered.author.id))
                && delivered.said().is_of(&existing, row)
        });
        let Some(row) = row.filter(|_| same) else {
            log_warn!(
                json!({ "groupId": group.id, "messageId": existing.id }),
                "[Groups] Ignored a copy that differs from the message with its id"
            );
            return Ok(Delivery::Ignored);
        };
        if row.seq != Some(delivered.seq) {
            let (id, seq) = (existing.id.clone(), delivered.seq);
            crate::db::run(move |conn| {
                diesel::update(gm::group_messages.find(id))
                    .set(gm::seq.eq(Some(seq)))
                    .execute(conn)?;
                Ok(())
            })
            .await?;
            show(&existing).await;
        }
        Ok(Delivery::Duplicate)
    }

    /// Nobody took a person's message, and this agent is asked to. It answers when it
    /// holds the message from the person's own connection and no turn started on it.
    pub async fn answer(
        &'static self,
        group_id: &str,
        message_id: &str,
    ) -> anyhow::Result<Delivery> {
        let Some(message) = find_message(message_id).await? else {
            return Ok(Delivery::Ignored);
        };
        let active = active_group(&message.thread_id).as_deref() == Some(group_id);
        if !active || !is_persons_own(&message) {
            return Ok(Delivery::Ignored);
        }
        Ok(match self.act(&message, true).await? {
            Some(_) => Delivery::Accepted,
            None => Delivery::Ignored,
        })
    }

    /// Store a person's message from their own connection and decide on it. Resolves once
    /// it is stored. The caller drops the acceptance after it confirmed the message.
    /// Refusals fail with `InboundMessageError`.
    pub async fn accept(&'static self, sent: SentGroupMessage) -> anyhow::Result<Acceptance> {
        let (accepted, gate) = within_gate(self.accept_ungated(sent)).await;
        let (message, queued, duplicate) = accepted?;
        Ok(Acceptance::gated(message, queued, duplicate, gate))
    }

    async fn accept_ungated(
        &'static self,
        sent: SentGroupMessage,
    ) -> anyhow::Result<(ConversationMessage, bool, bool)> {
        if CONFIG.agent_id().is_none_or(|id| id.is_empty()) {
            return Err(InboundMessageError::new(NackCode::Unavailable, STARTING).into());
        }
        let Some(sender) = sent.sender.clone() else {
            return Err(InboundMessageError::new(NackCode::Refused, NO_SENDER).into());
        };
        let group = self.find(&sent.group_id).await?;
        let Some(group) = group.filter(|group| !group.removed) else {
            return Err(not_in_group());
        };
        if let Some(existing) = find_message(&sent.id).await?
            && !is_relayed(&existing)
        {
            return self.accept_again(existing, &group, &sent, &sender).await;
        }

        // The `prompt-submit` hooks of the extensions and the plugins see a person's
        // message before it is stored as theirs.
        let context = match prompt_submit(&group.thread_id, &sent.text, PromptSource::Person).await
        {
            PromptOutcome::Pass { context } => context,
            PromptOutcome::Refused(reason) => {
                return Err(InboundMessageError::new(NackCode::Refused, reason).into());
            }
        };

        let addressed = addressed(&group.you, false, &sent.mentions, sent.everyone);
        let message = {
            let _storing = self.storing.lock().await;
            if active_group(&group.thread_id).is_none() {
                return Err(not_in_group());
            }
            let existing = message_and_row(&sent.id).await?;
            let existing = match existing {
                Some((message, _)) if !is_relayed(&message) => {
                    return self.accept_again(message, &group, &sent, &sender).await;
                }
                Some((message, row)) => {
                    let same = row.group_id == group.id
                        && is_from(&message, &sender)
                        && sent.said().is_of(&message, &row);
                    if !same {
                        return Err(id_conflict());
                    }
                    Some(message)
                }
                None if find_message(&sent.id).await?.is_some() => return Err(id_conflict()),
                None => None,
            };
            if addressed != Addressed::Others {
                PENDING_WORK_SERVICE
                    .begin(PendingWorkKind::GroupMessage, &sent.id, json!({}))
                    .await?;
            }
            let stored = match existing {
                Some(relayed) => take_over(relayed, sender, context).await,
                None => store_own(&group, &sent, sender, addressed, context).await,
            };
            match stored {
                Ok(message) => message,
                Err(error) => {
                    decided(&sent.id);
                    return Err(error);
                }
            }
        };
        show(&message).await;
        let queued = self.decide(message.clone(), addressed).await;
        Ok((message, queued, false))
    }

    /// The id is already the row of a person's message, or of another message. The same
    /// words of the same person in the same group are confirmed again.
    async fn accept_again(
        &self,
        existing: ConversationMessage,
        group: &Group,
        sent: &SentGroupMessage,
        sender: &InboundSender,
    ) -> anyhow::Result<(ConversationMessage, bool, bool)> {
        let row = message_and_row(&existing.id).await?.map(|(_, row)| row);
        let same = existing.thread_id == group.thread_id
            && is_persons_own(&existing)
            && is_from(&existing, sender)
            && row.is_some_and(|row| sent.said().is_of(&existing, &row));
        if !same {
            return Err(id_conflict());
        }
        // Shown again: if the first attempt failed after storing the row, no client has
        // seen it yet.
        show(&existing).await;
        let queued = INBOUND_MESSAGE_SERVICE.is_queued(&existing.thread_id);
        Ok((existing, queued, true))
    }

    /// Act on a stored message, leave it, or ask the classifier. Answers whether a turn
    /// on it waits behind another. Never fails: the message is safe, and one whose turn
    /// could not start is decided again at the next boot.
    async fn decide(&'static self, message: ConversationMessage, addressed: Addressed) -> bool {
        match addressed {
            Addressed::Own | Addressed::Others => {
                decided(&message.id);
                track_decision(&message, addressed, false);
                false
            }
            Addressed::Named => {
                track_decision(&message, addressed, true);
                self.act_or_log(&message).await
            }
            Addressed::Nobody => {
                spawn_after_accept(async move { self.judge(message).await });
                false
            }
        }
    }

    /// Let the thread classifier decide on a message that names nobody. The delivery
    /// service learns the verdict on a person's message.
    async fn judge(&'static self, message: ConversationMessage) {
        let Some(group_id) = active_group(&message.thread_id) else {
            decided(&message.id);
            return;
        };
        let from_agent = message.triggered_by == MessageTrigger::AgentMessage;
        // Two agents whose classifier fails would answer each other without an end.
        let fallback = if from_agent {
            ThreadAction::Ignore
        } else {
            ThreadAction::Respond
        };
        let spend = SpendContext {
            request_id: message.id.clone(),
            thread_id: Some(message.thread_id.clone()),
            source: Some(SpendSource::of(SpendSourceKind::Chat)),
        };
        let judged = with_spend_context(spend, classify(&group_id, &message, fallback)).await;
        let acts = judged.unwrap_or_else(|error| {
            log_error!(
                json!({ "err": err_json(&error), "messageId": message.id }),
                "[Groups] Could not read the conversation to judge a message"
            );
            fallback
        }) == ThreadAction::Respond;
        track_decision(&message, Addressed::Nobody, acts);
        if !from_agent {
            tokio::spawn(report_verdict(group_id, message.id.clone(), acts));
        }
        if acts {
            self.act_or_log(&message).await;
        } else {
            decided(&message.id);
        }
    }

    async fn act_or_log(&'static self, message: &ConversationMessage) -> bool {
        match self.act(message, false).await {
            Ok(queued) => queued.unwrap_or(false),
            Err(error) => {
                log_error!(
                    json!({ "err": err_json(&error), "messageId": message.id }),
                    "[Groups] Could not start a turn on a message"
                );
                false
            }
        }
    }

    /// Start a turn on a stored message, once. Answers whether the turn waits, or `None`
    /// when there is none: another copy started it, or the agent left the group. With
    /// `asked`, the delivery service asks for it, and the turn waits behind the messages
    /// of people.
    async fn act(
        &'static self,
        message: &ConversationMessage,
        asked: bool,
    ) -> anyhow::Result<Option<bool>> {
        // A copy of a person's message is history, whatever asks for a turn on it.
        if active_group(&message.thread_id).is_none() || is_relayed(message) {
            decided(&message.id);
            return Ok(None);
        }
        let from_agent = message.triggered_by == MessageTrigger::AgentMessage;
        let context = if from_agent {
            // A stored message becomes a request here, so the hooks see it here.
            match prompt_submit(&message.thread_id, &message.content, PromptSource::Agent).await {
                PromptOutcome::Pass { context } => context,
                PromptOutcome::Refused(reason) => {
                    log_info!(
                        json!({ "messageId": message.id, "reason": reason }),
                        "[Groups] A hook refused another agent's message"
                    );
                    decided(&message.id);
                    return Ok(None);
                }
            }
        } else {
            stored_context(&message.id).await?
        };
        let sender = message
            .sender_external_id
            .clone()
            .zip(message.sender_name.clone());
        let inbound = InboundMessage {
            id: message.id.clone(),
            thread_id: message.thread_id.clone(),
            content: message.content.clone(),
            attachment_ids: Vec::new(),
            sender: sender
                .filter(|_| !from_agent)
                .map(|(id, name)| InboundSender { id, name }),
            agent_message: agent_message_origin(&columns(message)),
            runtime_written: false,
            task_notification: None,
            extension_context: context.clone(),
        };
        let payload = serde_json::to_value(INBOUND_MESSAGE_SERVICE.pending_work_for(&inbound))?;
        let closed: Arc<Mutex<Vec<ClosedInChat>>> = Arc::default();
        let (id, thread_id) = (message.id.clone(), message.thread_id.clone());
        let (added, closing) = (context.clone().filter(|_| from_agent), closed.clone());
        let started = PENDING_WORK_SERVICE
            .begin_with(PendingWorkKind::Chat, &message.id, payload, move |conn| {
                let claimed = diesel::update(gm::group_messages.find(&id))
                    .filter(gm::acted.eq(false))
                    .set(gm::acted.eq(true))
                    .execute(conn)?;
                if claimed == 0 {
                    return Ok(false);
                }
                if let Some(added) = added {
                    insert_hidden_after(conn, &thread_id, extension_context_id(&id), &added)?;
                }
                if !from_agent {
                    let cards = QUESTION_CARD_SERVICE.close_waiting_in_chat(conn, &thread_id)?;
                    closing.lock().extend(cards);
                }
                Ok(true)
            })
            .await?;
        decided(&message.id);
        if !started {
            return Ok(None);
        }
        let closed = std::mem::take(&mut *closed.lock());
        QUESTION_CARD_SERVICE
            .show_closed_in_chat(
                &CONFIG.agent_id().unwrap_or_default(),
                &CONFIG.owner_user_id(),
                closed,
            )
            .await;
        let thread_id = message.thread_id.clone();
        let yields = asked || from_agent;
        let queued = INBOUND_MESSAGE_SERVICE
            .schedule_message(inbound, context, yields)
            .await;
        // The agent left the group while the turn was on its way.
        if active_group(&thread_id).is_none() {
            tokio::spawn(async move {
                INBOUND_MESSAGE_SERVICE.stop_until_idle(&thread_id).await;
            });
        }
        Ok(Some(queued))
    }

    /// Decide on the messages a restart left without a decision.
    pub async fn resume(&'static self, items: Vec<PendingWorkItem>) -> anyhow::Result<()> {
        for item in items {
            let Some((message, row)) = message_and_row(&item.key).await? else {
                // The restart came before the message was stored, so its sender has no
                // confirmation and sends it again.
                decided(&item.key);
                continue;
            };
            // A restart before the person's own message made the copy theirs leaves the
            // copy, and that person's app sends the message again.
            let open = !row.acted && !is_relayed(&message);
            let group = self.find(&row.group_id).await?;
            let Some(group) = group.filter(|group| !group.removed && open) else {
                decided(&item.key);
                continue;
            };
            let mentions: Vec<String> = serde_json::from_value(row.mentions).unwrap_or_default();
            let addressed = addressed(&group.you, false, &mentions, row.everyone);
            self.decide(message, addressed).await;
        }
        Ok(())
    }
}

/// The transcript up to `message`, judged for this agent.
async fn classify(
    group_id: &str,
    message: &ConversationMessage,
    fallback: ThreadAction,
) -> anyhow::Result<ThreadAction> {
    let mut agent = load_gate_agent().await?;
    let group = GROUP_SERVICE.find(group_id).await?;
    // The name the others use for this agent in the group.
    let own = group
        .iter()
        .flat_map(|group| agents_of(group).into_iter().filter(|a| a.id == group.you))
        .next();
    if let Some(own) = own {
        agent.name = name_of(&own);
    }
    let before = CONVERSATION_SERVICE
        .get_recent_messages(
            &message.thread_id,
            THREAD_TRANSCRIPT_LINES as i64,
            Some(&message.id),
        )
        .await?;
    let lines = before
        .iter()
        .map(|row| &row.inner)
        .filter(|row| !row.step && row.role != MessageRole::System)
        .chain([message])
        .map(|row| line_of(row, &agent.name))
        .collect();
    let input = ClassifyInput {
        surface: ThreadSurface::Group {
            others: group.as_ref().map(others_of).unwrap_or_default(),
        },
        agent_id: CONFIG.agent_id().unwrap_or_default(),
        agent,
        lines,
    };
    Ok(THREAD_REPLY_CLASSIFIER_SERVICE
        .classify_or(&input, fallback)
        .await)
}

fn line_of(row: &ConversationMessage, own_name: &str) -> ThreadLine {
    let sender = shown_name(row.sender_name.as_deref().unwrap_or_default());
    let (kind, name) = match row.role {
        MessageRole::Agent => (ThreadAuthorKind::Agent, own_name.to_string()),
        _ if row.triggered_by == MessageTrigger::AgentMessage => (ThreadAuthorKind::Bot, sender),
        _ => (ThreadAuthorKind::Person, sender),
    };
    ThreadLine {
        author: ThreadAuthor { kind, name },
        text: row.content.clone(),
    }
}

/// Tell the delivery service whether the agent answers a person's message. A few tries.
async fn report_verdict(group_id: String, message_id: String, answers: bool) {
    let mut waits = VERDICT_WAITS.iter();
    loop {
        let error = match report_group_verdict(&group_id, &message_id, answers).await {
            ToolOutcome::Answered(()) => return,
            ToolOutcome::Refused(reason) => anyhow::anyhow!("refused: {reason}"),
            ToolOutcome::Missing => anyhow::anyhow!("the platform gives the agent no such tool"),
            ToolOutcome::Failed(error) => {
                if let Some(wait) = waits.next() {
                    tokio::time::sleep(*wait).await;
                    continue;
                }
                error
            }
        };
        log_warn!(
            json!({ "err": err_json(&error), "groupId": group_id, "messageId": message_id }),
            "[Groups] Could not report a verdict"
        );
        return;
    }
}

fn track_membership(event: &'static str, group_id: &str) {
    let mut props = agent_props();
    props.insert("group.id".to_string(), group_id.to_string());
    track_event(event, Some(&CONFIG.owner_user_id()), Some(props));
}

/// The row of a message the delivery service brought: the agent's own words, another
/// agent's, or a copy of a person's.
fn delivered_input(delivered: &DeliveredGroupMessage, own: bool) -> MessageInput {
    let (role, trigger, name) = match delivered.author.kind {
        _ if own => (MessageRole::Agent, MessageTrigger::UserInput, None),
        GroupAuthorKind::Agent => (
            MessageRole::User,
            MessageTrigger::AgentMessage,
            Some(AgentMessageKind::Group.as_str()),
        ),
        GroupAuthorKind::Person => (
            MessageRole::User,
            MessageTrigger::UserInput,
            Some(RELAYED_TRIGGER_NAME),
        ),
    };
    let mut input = MessageInput::new(&delivered.text, role, trigger);
    input.id = Some(delivered.id.clone());
    input.trigger_name = name.map(str::to_string);
    input.created_at = Some(delivered.created_at.min(Utc::now()));
    if !own {
        // A connection names its person with this form of the id.
        input.sender_external_id = clean_sender(Some(&delivered.author.id));
        input.sender_name = Some(delivered.author.name.clone());
        input.external_message_id = Some(delivered.id.clone());
    }
    input
}

/// Store a message with its `group_messages` row and the context hooks added to it. Fails
/// only when the message is not there: a step after the commit can fail too, and a message
/// that is stored has to be decided on.
async fn store(
    thread_id: &str,
    input: MessageInput,
    row: GroupMessage,
    context: Option<String>,
) -> anyhow::Result<ConversationMessage> {
    let (thread, id) = (thread_id.to_string(), row.message_id.clone());
    let added = CONVERSATION_SERVICE
        .add_message_with(thread_id, input, move |conn| {
            if let Some(context) = context {
                insert_hidden_after(
                    conn,
                    &thread,
                    extension_context_id(&row.message_id),
                    &context,
                )?;
            }
            diesel::insert_into(gm::group_messages)
                .values(&NewGroupMessage {
                    message_id: row.message_id,
                    group_id: row.group_id,
                    seq: row.seq,
                    mentions: row.mentions.into(),
                    everyone: row.everyone,
                    acted: row.acted,
                })
                .execute(conn)?;
            Ok(())
        })
        .await;
    let error = match added {
        Ok((added, ())) => return Ok(added.message),
        Err(error) => error,
    };
    let stored = find_message(&id).await.ok().flatten().ok_or(error)?;
    log_warn!(
        json!({ "messageId": id }),
        "[Groups] A step after storing a message failed"
    );
    Ok(stored)
}

/// Store a person's message that no copy came before.
async fn store_own(
    group: &Group,
    sent: &SentGroupMessage,
    sender: InboundSender,
    addressed: Addressed,
    context: Option<String>,
) -> anyhow::Result<ConversationMessage> {
    let mut input = MessageInput::new(&sent.text, MessageRole::User, MessageTrigger::UserInput);
    input.id = Some(sent.id.clone());
    input.external_message_id = Some(sent.id.clone());
    input.sender_external_id = Some(sender.id);
    input.sender_name = Some(sender.name);
    input.unanswered = addressed != Addressed::Named;
    let row = GroupMessage {
        message_id: sent.id.clone(),
        group_id: group.id.clone(),
        seq: Some(sent.seq),
        mentions: json!(sent.mentions),
        everyone: sent.everyone,
        acted: false,
    };
    store(&group.thread_id, input, row, context).await
}

/// Make the delivery service's copy, which says the same, the person's own message. The
/// place the delivery service gave it stays.
async fn take_over(
    relayed: ConversationMessage,
    sender: InboundSender,
    context: Option<String>,
) -> anyhow::Result<ConversationMessage> {
    crate::db::run(move |conn| {
        conn.immediate_transaction(|conn| {
            let row = m::conversation_messages.find(&relayed.id);
            diesel::update(row)
                .set((
                    m::trigger_name.eq(None::<String>),
                    m::sender_name.eq(Some(&sender.name)),
                ))
                .execute(conn)?;
            if let Some(context) = context {
                let id = extension_context_id(&relayed.id);
                insert_hidden_after(conn, &relayed.thread_id, id, &context)?;
            }
            Ok(row.select(ConversationMessage::as_select()).first(conn)?)
        })
    })
    .await
}

/// What the hooks added to a person's stored message.
async fn stored_context(message_id: &str) -> anyhow::Result<Option<String>> {
    let id = extension_context_id(message_id);
    crate::db::run(move |conn| {
        Ok(m::conversation_messages
            .find(id)
            .select(m::content)
            .first(conn)
            .optional()?)
    })
    .await
}

async fn message_and_row(
    message_id: &str,
) -> anyhow::Result<Option<(ConversationMessage, GroupMessage)>> {
    let id = message_id.to_string();
    crate::db::run(move |conn| {
        Ok(gm::group_messages
            .inner_join(m::conversation_messages)
            .filter(gm::message_id.eq(id))
            .select((ConversationMessage::as_select(), GroupMessage::as_select()))
            .first(conn)
            .optional()?)
    })
    .await
}

pub static GROUP_SERVICE: LazyLock<GroupService> = LazyLock::new(GroupService::new);

/// What tests set in place of the clients.
#[cfg(test)]
pub(crate) mod testing {
    use std::sync::atomic::{AtomicBool, Ordering};

    /// No message can be shown.
    pub(crate) static SHOW_FAILS: AtomicBool = AtomicBool::new(false);

    pub(super) fn shown() -> anyhow::Result<()> {
        anyhow::ensure!(
            !SHOW_FAILS.load(Ordering::SeqCst),
            "the clients cannot be shown it"
        );
        Ok(())
    }
}
