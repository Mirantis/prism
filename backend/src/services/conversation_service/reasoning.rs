//! The model's reasoning on the messages a chat client shows, read from each row's
//! stored model messages. A reply shows the reasoning of the hidden steps of its turn
//! first, then its own, in the order the steps ran.
use diesel::connection::DefaultLoadingMode;
use diesel::sql_types::Text;
use serde_json::value::RawValue;

use super::*;
use crate::ai::{AssistantContent, AssistantContentPart, AssistantModelMessage, ModelMessage};
use crate::protocol::chat_protocol::ReasoningBlock;

/// The replies one query reads the reasoning of.
const REPLIES_PER_QUERY: usize = 200;

/// One block for each assistant message that reasoned in readable text. A part with
/// no text, such as encrypted or redacted reasoning, adds nothing: its data sits in
/// `provider_options`, which a client never sees.
pub(crate) fn reasoning_blocks(messages: &[ModelMessage]) -> Vec<ReasoningBlock> {
    messages
        .iter()
        .filter_map(|message| match message {
            ModelMessage::Assistant(AssistantModelMessage {
                content: AssistantContent::Parts(parts),
                ..
            }) => Some(parts),
            _ => None,
        })
        .filter_map(|parts| {
            let texts: Vec<&str> = parts
                .iter()
                .filter_map(|part| match part {
                    AssistantContentPart::Reasoning(reasoning) => Some(reasoning.text.trim()),
                    _ => None,
                })
                .filter(|text| !text.is_empty())
                .collect();
            (!texts.is_empty()).then(|| ReasoningBlock {
                text: texts.join("\n\n"),
            })
        })
        .collect()
}

/// The assistant messages of a row's stored model messages. Each message is read for
/// its role first, so the tool results and their pictures are scanned and never built.
fn assistant_messages(stored: &str) -> serde_json::Result<Vec<ModelMessage>> {
    #[derive(serde::Deserialize)]
    struct Role<'a> {
        role: &'a str,
    }
    let mut assistant = Vec::new();
    for message in serde_json::from_str::<Vec<&RawValue>>(stored)? {
        if serde_json::from_str::<Role>(message.get())?.role == "assistant" {
            assistant.push(serde_json::from_str(message.get())?);
        }
    }
    Ok(assistant)
}

impl ConversationService {
    /// Adds a `reasoning` block to each agent message for each step of it that
    /// reasoned in readable text, after the message's own blocks. A failed read is
    /// logged, and the messages then show no reasoning.
    pub async fn show_reasoning(
        &self,
        messages: impl IntoIterator<Item = &mut ConversationMessage>,
    ) {
        let mut agents: Vec<&mut ConversationMessage> = messages
            .into_iter()
            .filter(|message| message.role == MessageRole::Agent)
            .collect();
        if agents.is_empty() {
            return;
        }
        let ids = agents.iter().map(|message| message.id.clone()).collect();
        let mut shown = match read_reasoning(ids).await {
            Ok(shown) => shown,
            Err(err) => {
                log_warn!(
                    json!({ "err": err_json(&err) }),
                    "[ConversationService] could not read the reasoning of the messages"
                );
                return;
            }
        };
        let mut names: HashMap<String, HashMap<String, String>> = HashMap::new();
        for message in agents.iter_mut() {
            let Some(reasoning) = shown.remove(&message.id) else {
                continue;
            };
            let mut blocks = match message.blocks.take() {
                Some(Value::Array(own)) => own,
                _ => Vec::new(),
            };
            let mut reasoning = json!(reasoning);
            if is_group_thread(&message.thread_id) && may_hold_a_tag(&reasoning.to_string()) {
                if !names.contains_key(&message.thread_id) {
                    let found = names_by_id(&message.thread_id).await.unwrap_or_else(|err| {
                        log_warn!(
                            json!({ "err": err_json(&err) }),
                            "[ConversationService] could not read who writes in a group"
                        );
                        HashMap::new()
                    });
                    names.insert(message.thread_id.clone(), found);
                }
                name_people_in(&mut reasoning, &names[&message.thread_id]);
            }
            if let Value::Array(reasoning) = reasoning {
                blocks.extend(reasoning);
            }
            message.blocks = Some(Value::Array(blocks));
        }
    }
}

/// The reasoning blocks of each of the replies `ids`, in the order their steps ran.
/// The query reads the rows unsorted, so SQLite holds one stored row at a time, and
/// only the reasoning text of each row is kept and sorted.
async fn read_reasoning(ids: Vec<String>) -> anyhow::Result<HashMap<String, Vec<ReasoningBlock>>> {
    crate::db::read(move |conn| {
        let mut found: Vec<(DateTime<Utc>, String, Vec<ReasoningBlock>)> = Vec::new();
        // Each id adds one level of `OR`, and SQLite caps an expression at depth 1000.
        for ids in ids.chunks(REPLIES_PER_QUERY) {
            let mut query = mm::message_model_messages
                .inner_join(m::conversation_messages)
                .select((mm::message_id, m::created_at, mm::messages.cast::<Text>()))
                .filter(mm::message_id.eq_any(ids.to_vec()))
                .into_boxed();
            // The hidden steps' ids start with `step-<reply id>-`. A range serves that
            // prefix from the primary key, since `-` and `.` are adjacent in ASCII.
            for id in ids {
                query = query.or_filter(
                    mm::message_id
                        .gt(format!("step-{id}-"))
                        .and(mm::message_id.lt(format!("step-{id}."))),
                );
            }
            let rows = query
                .load_iter::<(String, DateTime<Utc>, String), DefaultLoadingMode>(conn)?;
            for row in rows {
                let (row_id, created_at, stored) = row?;
                let blocks = match assistant_messages(&stored) {
                    Ok(assistant) => reasoning_blocks(&assistant),
                    Err(err) => {
                        log_warn!(
                            json!({ "messageId": row_id, "err": err_json(&anyhow::Error::from(err)) }),
                            "[ConversationService] could not read a row's reasoning"
                        );
                        continue;
                    }
                };
                if !blocks.is_empty() {
                    found.push((created_at, row_id, blocks));
                }
            }
        }
        found.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
        let mut shown: HashMap<String, Vec<ReasoningBlock>> = HashMap::new();
        for (_, row_id, blocks) in found {
            let owner = step_reply(&row_id).unwrap_or(&row_id).to_string();
            shown.entry(owner).or_default().extend(blocks);
        }
        Ok(shown)
    })
    .await
}

#[cfg(test)]
#[path = "reasoning_tests.rs"]
mod tests;
