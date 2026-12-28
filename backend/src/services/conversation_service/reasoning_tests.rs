use serde_json::json;

use super::*;
use crate::services::channel_adapter_interface::{ChannelAdapter, DeliverableMessage};
use crate::services::event_stream_service::EVENT_STREAM_SERVICE;
use crate::services::question_cards::question_card_service::tests::{
    THREAD, USER, agent, agent_id,
};
use crate::services::websocket_adapter_service::WEB_SOCKET_ADAPTER_SERVICE;

const CIPHERTEXT: &str = "gAAAAABpZ2VuY3J5cHRlZC1yZWFzb25pbmc";

fn messages(value: Value) -> Vec<ModelMessage> {
    serde_json::from_value(value).unwrap()
}

/// What one step stores: its reasoning parts, then a call and its result.
fn step(reasoning: Value, call_id: &str) -> StoredMessages {
    let mut content = reasoning.as_array().cloned().unwrap_or_default();
    content.push(json!({
        "type": "tool-call", "toolCallId": call_id, "toolName": "shell_exec", "input": {},
    }));
    StoredMessages {
        messages: messages(json!([
            { "role": "assistant", "content": content },
            { "role": "tool", "content": [{
                "type": "tool-result", "toolCallId": call_id, "toolName": "shell_exec",
                "output": { "type": "text", "value": "ok" },
            }] },
        ])),
        steered: Vec::new(),
    }
}

fn thinking(text: &str) -> Value {
    json!([{ "type": "reasoning", "text": text,
        "providerOptions": { "anthropic": { "signature": "c2lnbmF0dXJl" } } }])
}

/// Reasoning with no readable text: OpenAI's encrypted item and Bedrock's redacted block.
fn encrypted() -> Value {
    json!([
        { "type": "reasoning", "text": "",
            "providerOptions": { "openai": { "itemId": "rs_1", "reasoningEncryptedContent": CIPHERTEXT } } },
        { "type": "reasoning", "text": "",
            "providerOptions": { "bedrock": { "redactedData": CIPHERTEXT } } },
    ])
}

async fn add(id: &str, role: MessageRole, internal: bool, stored: Option<StoredMessages>) {
    let mut row = MessageInput::new(String::new(), role, MessageTrigger::UserInput);
    row.id = Some(id.into());
    row.internal_step = Some(internal);
    row.model_messages = stored;
    CONVERSATION_SERVICE.add_message(THREAD, row).await.unwrap();
}

fn reasoning_of(message: &ConversationMessage) -> Vec<String> {
    message
        .blocks
        .iter()
        .filter_map(Value::as_array)
        .flatten()
        .filter(|block| block["type"] == "reasoning")
        .map(|block| block["text"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn shows_the_readable_reasoning_of_each_assistant_message_once() {
    let read = messages(json!([
        { "role": "user", "content": "Is the build green?" },
        { "role": "assistant", "content": [
            { "type": "reasoning", "text": "Check CI first.\n" },
            { "type": "reasoning", "text": "  " },
            { "type": "reasoning", "text": "Then the deploy." },
            { "type": "text", "text": "Looking." },
        ] },
        { "role": "assistant", "content": "plain text" },
        { "role": "assistant", "content": [{ "type": "text", "text": "Green." }] },
    ]));
    assert_eq!(
        reasoning_blocks(&read),
        [ReasoningBlock {
            text: "Check CI first.\n\nThen the deploy.".into()
        }]
    );
    assert_eq!(
        serde_json::to_value(&reasoning_blocks(&read)[0]).unwrap(),
        json!({ "type": "reasoning", "text": "Check CI first.\n\nThen the deploy." })
    );
}

#[test]
fn encrypted_and_redacted_reasoning_shows_no_block() {
    assert!(reasoning_blocks(&step(encrypted(), "c1").messages).is_empty());
    let signed = reasoning_blocks(&step(thinking("Read the log."), "c1").messages);
    let wire = serde_json::to_string(&signed).unwrap();
    assert_eq!(wire, r#"[{"type":"reasoning","text":"Read the log."}]"#);
}

#[tokio::test]
#[serial_test::serial]
async fn a_reply_shows_its_hidden_steps_reasoning_before_its_own_on_reload() {
    let _db = agent().await;
    let reply = "8a7c3e1f-2b4d-4e6f-9a1b-3c5d7e9f1a2b";
    let next = "1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e";
    add("ask", MessageRole::User, false, None).await;
    let first = format!("step-{reply}-aaaaaaaaaaaa");
    let second = format!("step-{reply}-bbbbbbbbbbbb");
    add(
        &first,
        MessageRole::Agent,
        true,
        Some(step(thinking("Find the log."), "c1")),
    )
    .await;
    add(
        &second,
        MessageRole::Agent,
        true,
        Some(step(encrypted(), "c2")),
    )
    .await;
    let mut own = step(thinking("The log says it passed."), "c3");
    own.messages.truncate(1);
    add(reply, MessageRole::Agent, false, Some(own)).await;
    add("ask-2", MessageRole::User, false, None).await;
    let later = format!("step-{next}-cccccccccccc");
    add(
        &later,
        MessageRole::Agent,
        true,
        Some(step(thinking("Another turn."), "c4")),
    )
    .await;
    add(next, MessageRole::Agent, false, None).await;

    let thread = CONVERSATION_SERVICE
        .get_thread(USER, &agent_id(), THREAD, None)
        .await
        .unwrap()
        .unwrap();
    let wire = serde_json::to_string(&thread).unwrap();
    assert!(!wire.contains(CIPHERTEXT) && !wire.contains("c2lnbmF0dXJl"));
    let shown = |id: &str| {
        thread
            .messages
            .iter()
            .find(|message| message.id == id)
            .unwrap()
            .inner
            .clone()
    };
    assert_eq!(
        reasoning_of(&shown(reply)),
        ["Find the log.", "The log says it passed."]
    );
    assert_eq!(reasoning_of(&shown(next)), ["Another turn."]);
    assert_eq!(shown("ask").blocks, None);

    // The transcripts other channels read stay as they were.
    let recent = CONVERSATION_SERVICE
        .get_recent_messages(THREAD, 10, None)
        .await
        .unwrap();
    assert!(
        recent
            .iter()
            .all(|message| reasoning_of(message).is_empty())
    );
}

#[tokio::test]
#[serial_test::serial]
async fn the_chat_socket_delivers_a_message_with_its_reasoning_after_its_own_blocks() {
    let _db = agent().await;
    let reply = "3c4d5e6f-7a8b-4c9d-0e1f-2a3b4c5d6e7f";
    add(
        &format!("step-{reply}-dddddddddddd"),
        MessageRole::Agent,
        true,
        Some(step(thinking("Open the card."), "c1")),
    )
    .await;
    add(reply, MessageRole::Agent, false, None).await;
    let mut row = CONVERSATION_SERVICE
        .get_thread(USER, &agent_id(), THREAD, None)
        .await
        .unwrap()
        .unwrap()
        .messages
        .into_iter()
        .find(|message| message.id == reply)
        .unwrap()
        .inner
        .inner;
    row.blocks = Some(json!([{ "type": "card" }]));
    let seq = EVENT_STREAM_SERVICE
        .seq_of(crate::services::event_stream_service::StreamView::WithoutGroups);

    WEB_SOCKET_ADAPTER_SERVICE
        .deliver(USER, &DeliverableMessage::bare(row), None)
        .await
        .unwrap();

    let events = EVENT_STREAM_SERVICE
        .replay_after(
            crate::services::event_stream_service::StreamView::WithoutGroups,
            &EVENT_STREAM_SERVICE
                .stream_id_of(crate::services::event_stream_service::StreamView::WithoutGroups),
            seq,
        )
        .unwrap();
    let sent = events
        .iter()
        .map(|entry| serde_json::from_str::<Value>(&entry.frame).unwrap())
        .find(|frame| frame["type"] == "message" && frame["payload"]["id"] == reply)
        .unwrap();
    assert_eq!(
        sent["payload"]["blocks"],
        json!([
            { "type": "card" },
            { "type": "reasoning", "text": "Open the card." },
        ])
    );
}

#[tokio::test]
#[serial_test::serial]
async fn reads_the_reasoning_of_a_whole_long_history() {
    let _db = agent().await;
    let rows: Vec<NewConversationMessage> = (0..1200)
        .map(|i| {
            let mut row = NewConversationMessage::new(
                THREAD,
                MessageRole::Agent,
                format!("reply {i}"),
                MessageTrigger::UserInput,
            );
            row.created_at = DbDateTime(Utc::now() - chrono::Duration::seconds(2000 - i));
            row
        })
        .collect();
    let last = rows.last().unwrap().id.clone();
    crate::db::run(move |conn| {
        diesel::insert_into(m::conversation_messages)
            .values(&rows)
            .execute(conn)?;
        Ok(())
    })
    .await
    .unwrap();
    add(
        &format!("step-{last}-eeeeeeeeeeee"),
        MessageRole::Agent,
        true,
        Some(step(thinking("The last one."), "c1")),
    )
    .await;

    let thread = CONVERSATION_SERVICE
        .get_thread(USER, &agent_id(), THREAD, None)
        .await
        .unwrap()
        .unwrap();
    let reply = thread.messages.iter().find(|m| m.id == last).unwrap();
    assert_eq!(reasoning_of(reply), ["The last one."]);
}

/// Replaces a row's stored model messages with the text `stored`, which need not be
/// JSON.
async fn store_raw(id: &str, stored: &str) {
    let (id, stored) = (id.to_string(), stored.to_string());
    crate::db::run(move |conn| {
        diesel::sql_query("UPDATE message_model_messages SET messages = ? WHERE messageId = ?")
            .bind::<diesel::sql_types::Text, _>(stored)
            .bind::<diesel::sql_types::Text, _>(id)
            .execute(conn)?;
        Ok(())
    })
    .await
    .unwrap();
}

#[tokio::test]
#[serial_test::serial]
async fn a_row_that_cannot_be_read_leaves_the_page_without_its_reasoning() {
    let _db = agent().await;
    let broken = "4d5e6f7a-8b9c-4d0e-1f2a-3b4c5d6e7f8a";
    let kept = "5e6f7a8b-9c0d-4e1f-2a3b-4c5d6e7f8a9b";
    add(
        broken,
        MessageRole::Agent,
        false,
        Some(step(thinking("Lost."), "c1")),
    )
    .await;
    store_raw(broken, "[{\"role\":\"assistant\",").await;
    add(
        kept,
        MessageRole::Agent,
        false,
        Some(step(thinking("Kept."), "c2")),
    )
    .await;
    // Only an assistant message is built, so a tool result of any shape is read past.
    let stored = json!([
        { "role": "assistant", "content": [{ "type": "reasoning", "text": "Kept." }] },
        { "role": "tool", "content": [{ "type": "from-another-build" }] },
    ]);
    store_raw(kept, &stored.to_string()).await;

    let thread = CONVERSATION_SERVICE
        .get_thread(USER, &agent_id(), THREAD, None)
        .await
        .unwrap()
        .unwrap();
    let shown = |id: &str| {
        let message = thread.messages.iter().find(|m| m.id == id).unwrap();
        reasoning_of(&message.inner)
    };
    assert!(shown(broken).is_empty());
    assert_eq!(shown(kept), ["Kept."]);
}
