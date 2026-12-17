//! A turn that calls `show_ui`, through the engine's real paths: the UI is a
//! message of its own, after the text of the step that called it.

use std::sync::Arc;

use diesel::prelude::*;
use futures::StreamExt;
use serde_json::{Value, json};

use crate::db::models::NewMessageAttachment;
use crate::db::models::{ConversationMessage, MessageRole};
use crate::db::schema::{agent_workspaces, message_attachments};
use crate::services::channel_adapter_interface::ChannelName;
use crate::services::conversation_engine_service::{
    CONVERSATION_ENGINE_SERVICE, ChatInput, ChatMetadata,
};
use crate::services::conversation_service::CONVERSATION_SERVICE;
use crate::services::question_cards::question_card_service::tests::{
    THREAD, USER, agent, agent_id, called, message_sent, reasoned, reasoning_sent, reasoning_texts,
    rows, tools_of, watch_socket,
};
use crate::types::{InvokeRequest, InvokeStep, ToolCallRecord};

use super::generated_ui_schema::is_generated_ui;

fn model(steps: Vec<InvokeStep>) {
    *crate::services::conversation_engine_service::testing::INVOKE.write() =
        Some(Arc::new(move |_: InvokeRequest| {
            futures::stream::iter(steps.clone().into_iter().map(Ok)).boxed()
        }));
}

fn spec() -> Value {
    json!({
        "root": "card",
        "elements": {
            "card": { "type": "Card", "props": { "title": "Deploys" }, "children": ["table"] },
            "table": { "type": "Table", "props": { "columns": ["Day", "Count"], "rows": [["Mon", "3"]] } }
        }
    })
}

fn shown(success: bool) -> ToolCallRecord {
    serde_json::from_value(json!({
        "tool": "show_ui",
        "input": spec().to_string(),
        "output": "",
        "success": success,
        "timestamp": "2025-01-01"
    }))
    .unwrap()
}

fn step(text: &str, tool_calls: Vec<ToolCallRecord>) -> InvokeStep {
    InvokeStep {
        text: text.into(),
        tool_calls,
        ..InvokeStep::default()
    }
}

async fn chat() {
    Box::pin(CONVERSATION_ENGINE_SERVICE.chat(ChatInput {
        agent_id: agent_id(),
        user_id: USER.into(),
        message: "How did deploys go?".into(),
        thread_id: Some(THREAD.into()),
        metadata: Some(ChatMetadata {
            channel: Some(ChannelName::Websocket),
            ..ChatMetadata::default()
        }),
        ..ChatInput::default()
    }))
    .await
    .unwrap();
}

async fn set_verbose(verbose: bool) {
    crate::db::run(move |conn| {
        diesel::update(agent_workspaces::table)
            .set(agent_workspaces::verbose.eq(verbose))
            .execute(conn)?;
        Ok(())
    })
    .await
    .unwrap();
}

/// The agent's rows, as (shown to clients, is the UI, content).
fn agent_rows(all: Vec<ConversationMessage>) -> Vec<(bool, bool, String)> {
    all.into_iter()
        .filter(|row| row.role == MessageRole::Agent)
        .map(|row| {
            (
                !row.internal_step,
                is_generated_ui(row.blocks.as_ref()),
                row.content,
            )
        })
        .collect()
}

#[tokio::test]
#[serial_test::serial]
async fn in_verbose_mode_the_ui_shows_after_the_text_of_its_step_and_before_later_text() {
    let _db = agent().await;
    set_verbose(true).await;
    model(vec![
        step("Here is the week.", vec![shown(true)]),
        step("Monday was the busiest.", vec![]),
    ]);
    chat().await;
    let stored = rows(THREAD).await;
    // The text that introduces the UI shows in place, so it is no step to fold.
    assert!(stored.iter().all(|row| !row.step));
    let rows = agent_rows(stored);
    assert_eq!(
        rows,
        vec![
            (true, false, "Here is the week.".to_string()),
            (
                true,
                true,
                "**Deploys**\n\n| Day | Count |\n| --- | --- |\n| Mon | 3 |".to_string()
            ),
            (true, false, "Monday was the busiest.".to_string()),
        ]
    );
}

#[tokio::test]
#[serial_test::serial]
async fn in_verbose_mode_an_earlier_steps_text_before_a_textless_ui_step_is_a_step() {
    let _db = agent().await;
    set_verbose(true).await;
    model(vec![
        step("Let me pull the numbers.", vec![]),
        step("", vec![shown(true)]),
        step("Monday was the busiest.", vec![]),
    ]);
    chat().await;
    let marks: Vec<(String, bool)> = rows(THREAD)
        .await
        .into_iter()
        .filter(|row| row.role == MessageRole::Agent)
        .map(|row| (row.content, row.step))
        .collect();
    assert_eq!(marks.len(), 4);
    assert_eq!(marks[0], ("Let me pull the numbers.".to_string(), true));
    assert_eq!(marks[1], (String::new(), false), "the UI step's hidden row");
    assert!(!marks[2].1, "the UI is no step");
    assert_eq!(marks[3], ("Monday was the busiest.".to_string(), false));
}

#[tokio::test]
#[serial_test::serial]
async fn in_concise_mode_the_person_sees_the_text_before_the_ui_the_ui_and_the_final_reply() {
    let _db = agent().await;
    model(vec![
        step("Let me draw it.", vec![shown(true)]),
        step("Monday was the busiest.", vec![]),
    ]);
    chat().await;
    let shown_rows: Vec<(bool, bool, String)> = agent_rows(rows(THREAD).await)
        .into_iter()
        .filter(|(visible, _, _)| *visible)
        .collect();
    assert_eq!(shown_rows.len(), 3);
    assert_eq!(shown_rows[0].2, "Let me draw it.");
    assert!(shown_rows[1].1, "the UI comes after its text");
    assert_eq!(shown_rows[2].2, "Monday was the busiest.");
}

#[tokio::test]
#[serial_test::serial]
async fn in_concise_mode_the_text_before_the_ui_shows_when_the_last_step_is_empty() {
    let _db = agent().await;
    model(vec![
        step(
            "Wednesday frees the most time. Here are the three slots.",
            vec![shown(true)],
        ),
        step("", vec![]),
    ]);
    chat().await;
    let shown_rows: Vec<(bool, bool, String)> = agent_rows(rows(THREAD).await)
        .into_iter()
        .filter(|(visible, _, _)| *visible)
        .collect();
    assert_eq!(shown_rows.len(), 2);
    assert_eq!(
        shown_rows[0].2,
        "Wednesday frees the most time. Here are the three slots."
    );
    assert!(shown_rows[1].1, "the UI comes after its text");
}

#[tokio::test]
#[serial_test::serial]
async fn a_file_shared_earlier_goes_out_when_the_turn_ends_on_the_ui() {
    let _db = agent().await;
    let mut file = NewMessageAttachment::new("report.csv", "text/csv", 3, "text", "agent");
    file.id = "att-report".into();
    file.thread_id = Some(THREAD.into());
    file.data = Some(b"a,b".to_vec());
    crate::db::run(move |conn| {
        diesel::insert_into(message_attachments::table)
            .values(&file)
            .execute(conn)?;
        Ok(())
    })
    .await
    .unwrap();
    let shared: ToolCallRecord = serde_json::from_value(json!({
        "tool": "share_file",
        "input": "{\"path\":\"report.csv\"}",
        "output": "",
        "success": true,
        "timestamp": "2025-01-01"
    }))
    .unwrap();
    model(vec![
        InvokeStep {
            attachment_ids: Some(vec!["att-report".into()]),
            ..step("", vec![shared])
        },
        step("Here is the report.", vec![shown(true)]),
        step("", vec![]),
    ]);
    chat().await;
    let all = rows(THREAD).await;
    let linked: Option<String> = crate::db::run(|conn| {
        Ok(message_attachments::table
            .find("att-report")
            .select(message_attachments::message_id)
            .first::<Option<String>>(conn)?)
    })
    .await
    .unwrap();
    let holder = all
        .iter()
        .find(|row| Some(&row.id) == linked.as_ref())
        .expect("the file is linked to a message");
    assert_eq!(holder.role, MessageRole::Agent);
    assert!(!holder.internal_step, "the person sees the file");
}

#[tokio::test]
#[serial_test::serial]
async fn a_turn_that_ends_on_the_ui_keeps_its_call_and_shows_nothing_empty() {
    let _db = agent().await;
    set_verbose(true).await;
    model(vec![step("", vec![shown(true)])]);
    chat().await;
    let all = rows(THREAD).await;
    let agent: Vec<&ConversationMessage> = all
        .iter()
        .filter(|row| row.role == MessageRole::Agent)
        .collect();
    assert_eq!(agent.len(), 2);
    assert!(agent[0].internal_step, "the call's row is hidden");
    assert!(
        is_generated_ui(agent[1].blocks.as_ref()),
        "the UI follows its call"
    );
    assert!(
        agent[0]
            .tool_calls
            .as_ref()
            .unwrap()
            .to_string()
            .contains("show_ui")
    );
}

#[tokio::test]
#[serial_test::serial]
async fn a_failed_call_shows_no_ui() {
    let _db = agent().await;
    model(vec![
        step("", vec![shown(false)]),
        step("Here it is in words.", vec![]),
    ]);
    chat().await;
    assert!(
        !rows(THREAD)
            .await
            .iter()
            .any(|row| is_generated_ui(row.blocks.as_ref()))
    );
}

/// The model looks at the numbers, then shows a UI with no text.
fn model_shows_after_reasoning() {
    model(vec![
        reasoned(
            "",
            "Count the deploys first.",
            called("shell_exec", json!({})),
        ),
        reasoned("", "A table reads best.", called("show_ui", spec())),
    ]);
}

/// The id of the turn's UI.
async fn ui_id() -> String {
    rows(THREAD)
        .await
        .into_iter()
        .find(|row| is_generated_ui(row.blocks.as_ref()))
        .unwrap()
        .id
}

#[tokio::test]
#[serial_test::serial]
async fn a_ui_that_ends_a_textless_turn_shows_its_thinking_after_a_reload() {
    let _db = agent().await;
    model_shows_after_reasoning();
    chat().await;
    let id = ui_id().await;

    let thread = CONVERSATION_SERVICE
        .get_thread(USER, &agent_id(), THREAD, None)
        .await
        .unwrap()
        .unwrap();
    let shown = thread.messages.iter().find(|m| m.id == id).unwrap();
    assert_eq!(
        reasoning_texts(shown.blocks.as_ref().unwrap()),
        ["Count the deploys first.", "A table reads best."]
    );
}

#[tokio::test]
#[serial_test::serial]
async fn a_ui_that_ends_a_textless_turn_shows_its_thinking_live() {
    let _db = agent().await;
    let seq = watch_socket();
    model_shows_after_reasoning();
    chat().await;

    let id = ui_id().await;
    assert_eq!(
        reasoning_sent(seq, &id),
        ["Count the deploys first.", "A table reads best."]
    );
    assert_eq!(tools_of(&message_sent(seq, &id)), ["shell_exec", "show_ui"]);
}

#[tokio::test]
#[serial_test::serial]
async fn the_reply_after_a_ui_keeps_its_own_id_and_thinking() {
    let _db = agent().await;
    model(vec![
        reasoned("", "A table reads best.", called("show_ui", spec())),
        reasoned(
            "Monday was the busiest.",
            "Name the peak.",
            called("memory_write", json!({})),
        ),
    ]);
    chat().await;
    let thread = CONVERSATION_SERVICE
        .get_thread(USER, &agent_id(), THREAD, None)
        .await
        .unwrap()
        .unwrap();
    let reply = thread
        .messages
        .iter()
        .find(|m| m.content == "Monday was the busiest.")
        .unwrap();
    assert_ne!(reply.id, ui_id().await);
    assert_eq!(
        reasoning_texts(reply.blocks.as_ref().unwrap()),
        ["Name the peak."]
    );
}
