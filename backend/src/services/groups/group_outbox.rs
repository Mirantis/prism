//! What the agent wrote in a group and the group does not have yet.
//!
//! A post is a `group_outbox` row, written in one transaction with the message it is for,
//! so a restart loses neither. The posts of one group go out one at a time, in the order
//! they were written, and a post that fails holds back the ones after it until it is
//! answered or refused. The delivery service answers a post it already has with the
//! message's place, so a post that may have arrived is sent again.

use std::collections::HashMap;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use chrono::Utc;
use diesel::prelude::*;
use diesel::sqlite::SqliteConnection;
use parking_lot::Mutex;
use serde_json::{Value, json};

use crate::config::CONFIG;
use crate::db::models::{ConversationMessage, GroupPost, NewGroupMessage, NewGroupPost};
use crate::db::schema::conversation_messages::dsl as m;
use crate::db::schema::group_messages::dsl as gm;
use crate::db::schema::group_outbox::dsl as o;
use crate::db::sql_types::DbDateTime;
use crate::lib::log_redaction::err_json;
use crate::lib::spend_context::current_spend_context;
use crate::lib::telemetry::{agent_props, track_event};
use crate::services::conversation_service::{CONVERSATION_SERVICE, MessageInput};
use crate::services::generated_ui::generated_ui_schema::is_generated_ui;
use crate::services::groups::group_mentions::mentions_in;
use crate::services::groups::group_names::shown_name;
use crate::services::groups::group_people::names_of_people;
use crate::services::groups::group_service::{GROUP_SERVICE, agents_of, show};
use crate::services::groups::group_text::PostArguments;
use crate::services::groups::group_tools::{ToolOutcome, post_group_message};
use crate::services::message_delivery_service::PublishOptions;
use crate::services::pending_work_service::PENDING_WORK_SERVICE;
use crate::support::js;
use crate::{log_error, log_info, log_warn};

/// How long a failed post waits, and how that grows.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Delays {
    /// After the first failure. Each further one doubles it.
    first: Duration,
    longest: Duration,
    /// While the platform does not give the agent the tool.
    missing_tool: Duration,
    /// How long a post keeps failing before it is dropped, so it does not hold back the ones
    /// after it for ever.
    give_up: Duration,
}

const DELAYS: Delays = Delays {
    first: Duration::from_secs(1),
    longest: Duration::from_secs(5 * 60),
    missing_tool: Duration::from_secs(5 * 60),
    give_up: Duration::from_secs(24 * 60 * 60),
};

fn delays() -> Delays {
    #[cfg(test)]
    if let Some(delays) = *testing::DELAYS.lock() {
        return delays;
    }
    DELAYS
}

impl Delays {
    /// The wait after `failures` failures in a row.
    fn after(&self, failures: u32) -> Duration {
        let doublings = failures.saturating_sub(1).min(16);
        self.first.saturating_mul(1 << doublings).min(self.longest)
    }
}

/// Whether a message the agent publishes in a group's conversation goes to the group: a
/// finished text or a generated UI. A step stays in the conversation, and so does a card,
/// which asks a person there for something.
pub fn is_group_post(content: &str, options: &PublishOptions) -> bool {
    let blocks = options.blocks.clone().map(Value::Array);
    let card = blocks.is_some() && !is_generated_ui(blocks.as_ref());
    !options.step && !options.unfinished && !card && !js::trim(content).is_empty()
}

/// Store a message of the agent with its post to the group. It answers the message whose
/// turn is running.
pub async fn store_with_post(
    thread_id: &str,
    mut input: MessageInput,
    group_id: &str,
) -> anyhow::Result<ConversationMessage> {
    let id = input
        .id
        .get_or_insert_with(|| uuid::Uuid::new_v4().to_string())
        .clone();
    let group = group_id.to_string();
    let answers = current_spend_context().map(|context| context.request_id);
    let (added, ()) = CONVERSATION_SERVICE
        .add_message_with(thread_id, input, move |conn| {
            insert_post(conn, group, id, answers)
        })
        .await?;
    Ok(added.message)
}

fn insert_post(
    conn: &mut SqliteConnection,
    group_id: String,
    message_id: String,
    answers: Option<String>,
) -> anyhow::Result<()> {
    // The request of a turn that no group message started names none.
    let reply_to: Option<String> = gm::group_messages
        .filter(gm::message_id.eq(answers.unwrap_or_default()))
        .filter(gm::group_id.eq(&group_id))
        .select(gm::message_id)
        .first(conn)
        .optional()?;
    diesel::insert_into(gm::group_messages)
        .values(&NewGroupMessage {
            message_id: message_id.clone(),
            group_id: group_id.clone(),
            seq: None,
            mentions: json!([]).into(),
            everyone: false,
            acted: true,
        })
        .execute(conn)?;
    diesel::insert_into(o::group_outbox)
        .values(&NewGroupPost {
            group_id,
            message_id,
            reply_to,
            created_at: DbDateTime::now(),
        })
        .execute(conn)?;
    Ok(())
}

/// The attempts at one post in this process. A restart counts anew, so a post that waited
/// while the runtime was down is tried for the whole time too.
#[derive(Default)]
struct Attempts {
    /// The failures in a row.
    failed: u32,
    since: Option<Instant>,
}

impl Attempts {
    /// One more failed attempt.
    fn fail(&mut self) {
        self.failed += 1;
        self.since.get_or_insert_with(Instant::now);
    }

    /// Whether the post has failed for as long as it may.
    fn over(&self) -> bool {
        self.since
            .is_some_and(|since| since.elapsed() >= delays().give_up)
    }
}

/// What to do after one attempt.
enum Next {
    /// The post is done, so the next one follows.
    Done,
    /// Try again after a while.
    Wait(Duration),
}

/// Lets the posts of the group it names go out again, when their task ends before every
/// post is out, as it does after a panic.
struct SendingEntry(Option<String>);

impl SendingEntry {
    /// Every post is out, and the entry with them.
    fn finished(&mut self) {
        self.0 = None;
    }
}

impl Drop for SendingEntry {
    fn drop(&mut self) {
        if let Some(group_id) = self.0.take() {
            GROUP_OUTBOX.sending.lock().remove(&group_id);
        }
    }
}

pub struct GroupOutbox {
    /// The groups whose posts are going out. `true` when one was added meanwhile.
    sending: Mutex<HashMap<String, bool>>,
}

impl GroupOutbox {
    fn new() -> Self {
        Self {
            sending: Mutex::new(HashMap::new()),
        }
    }

    /// Send the posts a restart left.
    pub async fn resume(&'static self) -> anyhow::Result<()> {
        let groups: Vec<String> =
            crate::db::run(|conn| Ok(o::group_outbox.select(o::group_id).distinct().load(conn)?))
                .await?;
        for group_id in groups {
            self.send_soon(&group_id);
        }
        Ok(())
    }

    /// Send the posts of `group_id` that wait, in the background.
    pub fn send_soon(&'static self, group_id: &str) {
        let mut sending = self.sending.lock();
        if let Some(more) = sending.get_mut(group_id) {
            *more = true;
            return;
        }
        sending.insert(group_id.to_string(), false);
        let group_id = group_id.to_string();
        let mut entry = SendingEntry(Some(group_id.clone()));
        tokio::spawn(async move {
            if self.send_all(&group_id).await {
                entry.finished();
            }
        });
    }

    /// Whether the group's posts are all out. The next `send_soon` then starts again.
    fn finished(&self, group_id: &str) -> bool {
        let mut sending = self.sending.lock();
        match sending.get_mut(group_id) {
            Some(more) if *more => {
                *more = false;
                false
            }
            _ => {
                sending.remove(group_id);
                true
            }
        }
    }

    /// Send the group's posts until none is left. False when a shutdown came first.
    async fn send_all(&self, group_id: &str) -> bool {
        let stopping = PENDING_WORK_SERVICE.shutdown_signal();
        let mut attempts = Attempts::default();
        loop {
            let attempt = async {
                let Some(post) = next_post(group_id).await? else {
                    return Ok(None);
                };
                self.send(&post, &mut attempts).await.map(Some)
            };
            // A post that a shutdown interrupts stays, and the next boot sends it.
            let attempted = tokio::select! {
                _ = stopping.cancelled() => return false,
                attempted = attempt => attempted,
            };
            let wait = match attempted {
                Ok(None) if self.finished(group_id) => return true,
                Ok(None) => continue,
                Ok(Some(Next::Done)) => {
                    attempts = Attempts::default();
                    continue;
                }
                Ok(Some(Next::Wait(wait))) => wait,
                Err(error) => {
                    log_error!(
                        json!({ "err": err_json(&error), "groupId": group_id }),
                        "[Groups] Could not read or finish a post"
                    );
                    attempts.fail();
                    delays().after(attempts.failed)
                }
            };
            tokio::select! {
                _ = stopping.cancelled() => return false,
                _ = tokio::time::sleep(wait) => {}
            }
        }
    }

    /// One attempt at `post`, after the failed ones in `attempts`.
    async fn send(&self, post: &GroupPost, attempts: &mut Attempts) -> anyhow::Result<Next> {
        let Some(arguments) = arguments_of(post).await? else {
            // Its group or its message was deleted meanwhile.
            drop_post(post.id).await?;
            return Ok(Next::Done);
        };
        match post_group_message(&arguments).await {
            ToolOutcome::Answered(seq) => {
                self.answered(post, seq).await?;
                track_post(post, "posted");
                Ok(Next::Done)
            }
            ToolOutcome::Refused(reason) => {
                log_warn!(
                    json!({ "groupId": post.group_id, "messageId": post.message_id, "reason": reason }),
                    "[Groups] A post was refused"
                );
                drop_post(post.id).await?;
                track_post(post, "refused");
                Ok(Next::Done)
            }
            ToolOutcome::Missing => {
                log_info!(
                    json!({ "groupId": post.group_id }),
                    "[Groups] The platform gives the agent no tool to post to a group yet"
                );
                attempts.fail();
                self.wait_or_give_up(post, attempts, delays().missing_tool)
                    .await
            }
            ToolOutcome::Failed(error) => {
                log_warn!(
                    json!({ "err": err_json(&error), "groupId": post.group_id, "messageId": post.message_id }),
                    "[Groups] A post failed"
                );
                attempts.fail();
                self.wait_or_give_up(post, attempts, delays().after(attempts.failed))
                    .await
            }
        }
    }

    /// Try `post` again after `wait`, or drop it when it has failed for too long.
    async fn wait_or_give_up(
        &self,
        post: &GroupPost,
        attempts: &Attempts,
        wait: Duration,
    ) -> anyhow::Result<Next> {
        if !attempts.over() {
            return Ok(Next::Wait(wait));
        }
        log_warn!(
            json!({ "groupId": post.group_id, "messageId": post.message_id }),
            "[Groups] Gave up on a post"
        );
        drop_post(post.id).await?;
        track_post(post, "expired");
        Ok(Next::Done)
    }

    /// The group has the message at `seq`: every open client learns its place.
    async fn answered(&self, post: &GroupPost, seq: i64) -> anyhow::Result<()> {
        let (id, message_id) = (post.id, post.message_id.clone());
        let message = crate::db::run(move |conn| {
            conn.immediate_transaction(|conn| {
                diesel::update(gm::group_messages.find(&message_id))
                    .set(gm::seq.eq(Some(seq)))
                    .execute(conn)?;
                diesel::delete(o::group_outbox.find(id)).execute(conn)?;
                Ok(m::conversation_messages
                    .find(&message_id)
                    .select(ConversationMessage::as_select())
                    .first(conn)
                    .optional()?)
            })
        })
        .await?;
        if let Some(message) = message {
            show(&message).await;
        }
        Ok(())
    }
}

/// The oldest post of the group.
async fn next_post(group_id: &str) -> anyhow::Result<Option<GroupPost>> {
    let group = group_id.to_string();
    crate::db::run(move |conn| {
        Ok(o::group_outbox
            .filter(o::group_id.eq(group))
            .order(o::id.asc())
            .select(GroupPost::as_select())
            .first(conn)
            .optional()?)
    })
    .await
}

async fn drop_post(id: i64) -> anyhow::Result<()> {
    crate::db::run(move |conn| {
        diesel::delete(o::group_outbox.find(id)).execute(conn)?;
        Ok(())
    })
    .await
}

/// The arguments of `post`, with the names in its text read against the agents the group
/// has now. `None` when the group or the message is gone.
async fn arguments_of(post: &GroupPost) -> anyhow::Result<Option<PostArguments>> {
    let id = post.message_id.clone();
    let text: Option<String> = crate::db::run(move |conn| {
        Ok(m::conversation_messages
            .find(id)
            .select(m::content)
            .first(conn)
            .optional()?)
    })
    .await?;
    let (Some(text), Some(group)) = (text, GROUP_SERVICE.find(&post.group_id).await?) else {
        return Ok(None);
    };
    // The model knows an agent by the name the prompt shows.
    let agents: Vec<(String, String)> = agents_of(&group)
        .into_iter()
        .flat_map(|agent| {
            let shown = shown_name(&agent.name);
            [(agent.id.clone(), agent.name), (agent.id, shown)]
        })
        .collect();
    let people = names_of_people(&group).await?;
    let mentions = mentions_in(&text, &agents, &people, &group.you);
    let arguments = PostArguments {
        group_id: post.group_id.clone(),
        id: post.message_id.clone(),
        reply_to: post.reply_to.clone().unwrap_or_default(),
        text,
        mentions: mentions.agents,
        everyone: mentions.everyone,
    };
    Ok(Some(arguments.fitted()))
}

/// One event per message the agent wrote in a group, once its post ends.
fn track_post(post: &GroupPost, outcome: &str) {
    let mut props = agent_props();
    props.insert("group.id".to_string(), post.group_id.clone());
    props.insert("group.outcome".to_string(), outcome.to_string());
    let took = (Utc::now() - post.created_at).num_milliseconds();
    props.insert("group.elapsed_ms".to_string(), took.to_string());
    track_event(
        "group message posted",
        Some(&CONFIG.owner_user_id()),
        Some(props),
    );
}

pub static GROUP_OUTBOX: LazyLock<GroupOutbox> = LazyLock::new(GroupOutbox::new);

/// What tests set in place of the waits between attempts.
#[cfg(test)]
pub(crate) mod testing {
    use std::time::Duration;

    use super::{Delays, GROUP_OUTBOX};

    /// Whether a task still sends posts, or shows the last one's place.
    pub(crate) fn is_sending() -> bool {
        !GROUP_OUTBOX.sending.lock().is_empty()
    }

    pub(crate) static DELAYS: parking_lot::Mutex<Option<Delays>> = parking_lot::Mutex::new(None);

    /// Waits of a few milliseconds, and `give_up` for a post that fails.
    pub(crate) fn quick(give_up: Duration) -> Delays {
        Delays {
            first: Duration::from_millis(5),
            longest: Duration::from_millis(20),
            missing_tool: Duration::from_millis(5),
            give_up,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_longer_after_each_failure_up_to_five_minutes() {
        let waits: Vec<u64> = (1..=10)
            .map(|failures| DELAYS.after(failures).as_secs())
            .collect();
        assert_eq!(waits, [1, 2, 4, 8, 16, 32, 64, 128, 256, 300]);
        assert_eq!(DELAYS.after(u32::MAX).as_secs(), 300);
    }

    #[test]
    fn posts_finished_words_and_generated_uis_alone() {
        let with = |change: fn(&mut PublishOptions)| {
            let mut options = PublishOptions::default();
            change(&mut options);
            options
        };
        assert!(is_group_post("Done.", &with(|_| {})));
        assert!(!is_group_post(" \n", &with(|_| {})));
        assert!(!is_group_post("Looking", &with(|o| o.step = true)));
        assert!(!is_group_post("Failed", &with(|o| o.unfinished = true)));
        assert!(!is_group_post(
            "Which one?",
            &with(|o| o.blocks = Some(vec![json!({ "type": "question_card" })]))
        ));
        assert!(is_group_post(
            "**Deploys**",
            &with(|o| o.blocks = Some(vec![json!({ "type": "generated_ui" })]))
        ));
    }
}
