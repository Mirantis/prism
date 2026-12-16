//! The model's reasoning on the messages a chat client shows, read from each row's
//! stored model messages. A reply shows the reasoning of the hidden steps of its turn
//! first, then its own, in the order the steps ran.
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

impl ConversationService {
    /// Adds a `reasoning` block to each agent message for each step of it that
    /// reasoned in readable text, after the message's own blocks.
    pub async fn show_reasoning(
        &self,
        messages: impl IntoIterator<Item = &mut ConversationMessage>,
    ) -> anyhow::Result<()> {
        let mut agents: Vec<&mut ConversationMessage> = messages
            .into_iter()
            .filter(|message| message.role == MessageRole::Agent)
            .collect();
        if agents.is_empty() {
            return Ok(());
        }
        let ids: Vec<String> = agents.iter().map(|message| message.id.clone()).collect();
        let rows = crate::db::run(move |conn| {
            let mut rows = Vec::new();
            // Each id adds one level of `OR`, and SQLite caps an expression at depth 1000.
            for ids in ids.chunks(REPLIES_PER_QUERY) {
                let mut query = mm::message_model_messages
                    .inner_join(m::conversation_messages)
                    .select((mm::message_id, mm::messages))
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
                rows.extend(
                    query
                        .order((m::created_at.asc(), m::id.asc()))
                        .load::<(String, Value)>(conn)?,
                );
            }
            Ok(rows)
        })
        .await?;

        let mut shown: HashMap<String, Vec<Value>> = HashMap::new();
        for (row_id, stored) in rows {
            // Only assistant messages hold reasoning, so the tool results and their
            // pictures are not parsed. A row a newer build wrote shows no reasoning.
            let Value::Array(stored) = stored else {
                continue;
            };
            let stored: Vec<ModelMessage> = stored
                .into_iter()
                .filter(|message| message["role"] == "assistant")
                .filter_map(|message| serde_json::from_value(message).ok())
                .collect();
            let owner = step_reply(&row_id).unwrap_or(&row_id).to_string();
            for block in reasoning_blocks(&stored) {
                shown
                    .entry(owner.clone())
                    .or_default()
                    .push(serde_json::to_value(block)?);
            }
        }
        for message in agents.iter_mut() {
            let Some(reasoning) = shown.remove(&message.id) else {
                continue;
            };
            let mut blocks = match message.blocks.take() {
                Some(Value::Array(own)) => own,
                _ => Vec::new(),
            };
            blocks.extend(reasoning);
            message.blocks = Some(Value::Array(blocks));
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "reasoning_tests.rs"]
mod tests;
