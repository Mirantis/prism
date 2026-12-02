use std::sync::Arc;

use futures::FutureExt;
use parking_lot::Mutex;
use serde_json::{Value, json};

use super::*;
use crate::lib::realtime_providers::openai_live::live_session::tests::{spend, start_session};
use crate::lib::realtime_providers::openai_realtime::realtime_session::tests::{
    MockServer, eventually,
};
use crate::lib::realtime_providers::voice_session::{RealtimeFunctionTool, ResponseMode};
use crate::services::meeting::audio_playback::PlaybackSink;
use crate::services::meeting::meeting_provider_interface::SpeakerDetails;
use crate::services::meeting::resampler::REALTIME_SAMPLE_RATE;
use crate::services::voice::realtime_tools::PreparedTools;

struct NullSink;

impl PlaybackSink for NullSink {
    fn write(&self, _chunk: Bytes) -> anyhow::Result<()> {
        Ok(())
    }
}

/// One tool, `get_time`, that records its calls and answers `14:05`.
fn clock_tool(calls: Arc<Mutex<Vec<String>>>) -> PreparedTools {
    let declarations = Arc::new(vec![RealtimeFunctionTool {
        name: "get_time".into(),
        description: "The time.".into(),
        parameters: json!({ "type": "object", "properties": {} }),
    }]);
    PreparedTools {
        declarations: Arc::new(move || declarations.clone()),
        count: 1,
        execute: Arc::new(move |name: String, _args: String| {
            calls.lock().push(name);
            async { "14:05".to_string() }.boxed()
        }),
        catalog: None,
    }
}

struct Harness {
    conversation: Arc<LiveConversation>,
    server: MockServer,
    calls: Arc<Mutex<Vec<String>>>,
    lost: Arc<Mutex<Vec<String>>>,
}

impl Harness {
    fn of_type(&self, kind: &str) -> Vec<Value> {
        self.server
            .sent()
            .into_iter()
            .filter(|f| f["type"] == kind)
            .collect()
    }

    async fn handled(&self, count: usize) {
        eventually("the session handled the frames", || {
            self.conversation.session.frame_counts().1 >= count
        })
        .await;
    }
}

async fn harness() -> Harness {
    let server = MockServer::start().await;
    let calls = Arc::new(Mutex::new(Vec::new()));
    let lost = Arc::new(Mutex::new(Vec::new()));
    let record = lost.clone();
    let conversation = LiveConversation::new(
        VoiceSessionOptions {
            on_response_finished: None,
            instructions: "You are Emma.".into(),
            opening_context: None,
            tools: clock_tool(calls.clone()),
            sink: Arc::new(NullSink),
            sample_rate: REALTIME_SAMPLE_RATE,
            response_mode: ResponseMode::Auto,
            agent_name: "Emma".into(),
            voice: None,
            spend: spend(),
            on_session_lost: Some(Arc::new(move |reason: String| record.lock().push(reason))),
        },
        Some(server.endpoint()),
    )
    .unwrap();
    let starting = {
        let conversation = conversation.clone();
        tokio::spawn(async move { conversation.start().await })
    };
    start_session(&server).await;
    starting.await.unwrap().unwrap();
    Harness {
        conversation,
        server,
        calls,
        lost,
    }
}

fn reading(name: &str) -> SpeakerReading {
    SpeakerReading {
        id: format!("devices/{name}"),
        is_self: false,
        who: SpeakerDetails::Person { name: name.into() },
    }
}

#[tokio::test]
async fn runs_the_agents_tool_for_the_backend_and_continues_it() {
    let h = harness().await;
    h.server.emit(json!({
        "type": "response.event",
        "delegation_id": "d1",
        "event": {
            "type": "response.output_item.done",
            "item": { "type": "function_call", "call_id": "call_a", "name": "get_time", "arguments": "{}" },
        },
    }));
    h.server.emit(json!({
        "type": "response.event",
        "delegation_id": "d1",
        "event": { "type": "response.completed", "response": { "status": "completed" } },
    }));
    eventually("the continuation", || {
        h.of_type("response.create").len() == 1
    })
    .await;
    assert_eq!(*h.calls.lock(), ["get_time"]);
    assert_eq!(
        h.of_type("response.item.create")[0]["item"],
        json!({ "type": "function_call_output", "call_id": "call_a", "output": "14:05" })
    );
    assert_eq!(h.conversation.statistics().tool_calls, 1);
}

#[tokio::test]
async fn greets_by_telling_the_model_then_asking_it_to_speak() {
    let h = harness().await;
    h.conversation
        .notify("You have just been admitted to the call. Greet the participants.");
    h.conversation.speak_now();
    eventually("the instruction", || {
        !h.of_type("session.instructions.append").is_empty()
    })
    .await;
    assert_eq!(
        h.of_type("session.thinking.append")[0]["content"],
        "You have just been admitted to the call. Greet the participants."
    );
    assert_eq!(
        h.of_type("session.instructions.append")[0]["content"],
        SPEAK_NOW
    );
}

#[tokio::test]
async fn counts_the_rooms_utterances_and_pins_who_the_agent_answers() {
    let h = harness().await;
    h.conversation.set_current_speaker(Some(reading("Sam")));
    for delta in [" What", " time", " is it?"] {
        h.server
            .emit(json!({ "type": "session.input_transcript.delta", "delta": delta, "start_ms": 0, "end_ms": 200 }));
    }
    h.server
        .emit(json!({ "type": "session.output_transcript.delta", "delta": " It's", "start_ms": 900, "end_ms": 1100 }));
    h.server
        .emit(json!({ "type": "session.input_transcript.delta", "delta": " Thanks", "start_ms": 2000, "end_ms": 2200 }));
    h.handled(6).await;

    let stats = h.conversation.statistics();
    assert_eq!(stats.utterances, 2);
    assert_eq!(stats.attributed_utterances, 2);
    assert_eq!(h.conversation.answering_speaker(), Some(reading("Sam")));
    assert_eq!(h.conversation.response_mode(), None);
}

#[tokio::test]
async fn tells_the_model_who_is_in_the_call() {
    let h = harness().await;
    h.conversation
        .set_participant_names(&["Sam".into(), "Emma".into(), "Ana".into()]);
    eventually("the roster note", || {
        !h.of_type("session.thinking.append").is_empty()
    })
    .await;
    assert!(
        h.of_type("session.thinking.append")[0]["content"]
            .as_str()
            .unwrap()
            .starts_with("The people in the call with you are now: Ana, Sam.")
    );
    assert_eq!(h.conversation.roster(), ["Ana", "Sam"]);
}

#[tokio::test]
async fn ends_with_the_backends_summary_without_reporting_the_session_lost() {
    let h = harness().await;
    let ending = {
        let conversation = h.conversation.clone();
        tokio::spawn(async move {
            conversation
                .stop_with_text(StopWithTextRequest {
                    instructions: "Summarize the call.".into(),
                    deadline_ms: 5_000,
                    ..StopWithTextRequest::default()
                })
                .await
        })
    };
    eventually("the request", || !h.of_type("response.create").is_empty()).await;
    let event_id = h.of_type("response.create")[0]["event_id"].clone();
    h.server.emit(json!({
        "type": "session.delegation.created",
        "client_event_id": event_id,
        "delegation": { "id": "d-text", "type": "delegation", "target": "responses" },
    }));
    h.server.emit(json!({
        "type": "response.event",
        "delegation_id": "d-text",
        "event": { "type": "response.output_item.done", "item": { "type": "message", "content": [{ "type": "output_text", "text": "We checked the time." }] } },
    }));
    h.server.emit(json!({
        "type": "response.event",
        "delegation_id": "d-text",
        "event": { "type": "response.completed", "response": { "status": "completed" } },
    }));
    assert_eq!(
        ending.await.unwrap().as_deref(),
        Some("We checked the time.")
    );
    eventually("session.close", || !h.of_type("session.close").is_empty()).await;
    h.server.drop_from_server();
    eventually("the socket to close", || !h.conversation.session.is_open()).await;
    assert!(h.lost.lock().is_empty());
}

#[tokio::test]
async fn reports_the_session_lost_when_the_server_ends_it() {
    let h = harness().await;
    h.server.drop_from_server();
    eventually("the loss", || !h.lost.lock().is_empty()).await;
}
