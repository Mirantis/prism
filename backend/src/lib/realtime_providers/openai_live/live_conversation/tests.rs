use std::sync::Arc;

use base64::Engine;

use futures::FutureExt;
use parking_lot::Mutex;
use serde_json::{Value, json};

use super::*;
use crate::lib::realtime_providers::openai_live::live_session::tests::{spend, start_session};
use crate::lib::realtime_providers::openai_realtime::realtime_session::tests::{
    MockServer, eventually,
};
use crate::lib::realtime_providers::speaker_timeline::{Participant, ParticipantKind};
use crate::lib::realtime_providers::voice_session::{
    GroupVoices, RealtimeFunctionTool, ResponseMode,
};
use crate::lib::realtime_providers::voice_tools::HELD_FOR_SIGN_IN;
use crate::lib::realtime_providers::voice_transcript::VoiceTranscript;
use crate::services::meeting::audio_playback::PlaybackSink;
use crate::services::meeting::meeting_provider_interface::SpeakerDetails;
use crate::services::meeting::resampler::REALTIME_SAMPLE_RATE;
use crate::services::meeting::transcript_log;
use crate::services::voice::realtime_tools::{PreparedTools, ToolRun};

struct NullSink;

impl PlaybackSink for NullSink {
    fn write(&self, _chunk: Bytes) -> anyhow::Result<()> {
        Ok(())
    }
}

/// One tool, `get_time`, that records its calls and answers `14:05`, once `release` is
/// notified when there is one.
fn clock_tool(
    calls: Arc<Mutex<Vec<String>>>,
    release: Option<Arc<tokio::sync::Notify>>,
) -> PreparedTools {
    let declarations = Arc::new(vec![RealtimeFunctionTool {
        name: "get_time".into(),
        description: "The time.".into(),
        parameters: json!({ "type": "object", "properties": {} }),
    }]);
    PreparedTools {
        declarations: Arc::new(move || declarations.clone()),
        count: 1,
        execute: Arc::new(move |name: String, _args: String, _channel| {
            calls.lock().push(name);
            let release = release.clone();
            async move {
                if let Some(release) = release {
                    release.notified().await;
                }
                ToolRun::succeeded("14:05".to_string())
            }
            .boxed()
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
    harness_with(None).await
}

async fn harness_with(release: Option<Arc<tokio::sync::Notify>>) -> Harness {
    harness_keeping(release, None).await
}

async fn harness_keeping(
    release: Option<Arc<tokio::sync::Notify>>,
    transcript: Option<Arc<dyn VoiceTranscript>>,
) -> Harness {
    harness_for(release, transcript, None).await
}

/// A group's call, on which only Ada is signed in.
async fn harness_of_group(transcript: Option<Arc<dyn VoiceTranscript>>) -> Harness {
    let group = GroupVoices {
        names: vec!["Ada".into(), "Peter".into()],
        signed_in: Arc::new(|who| who.id == "user-ada"),
    };
    harness_for(None, transcript, Some(group)).await
}

async fn harness_for(
    release: Option<Arc<tokio::sync::Notify>>,
    transcript: Option<Arc<dyn VoiceTranscript>>,
    group: Option<GroupVoices>,
) -> Harness {
    let server = MockServer::start().await;
    let calls = Arc::new(Mutex::new(Vec::new()));
    let lost = Arc::new(Mutex::new(Vec::new()));
    let record = lost.clone();
    let conversation = LiveConversation::new(
        VoiceSessionOptions {
            on_response_finished: None,
            instructions: "You are Emma.".into(),
            opening_context: None,
            tools: clock_tool(calls.clone(), release),
            sink: Arc::new(NullSink),
            sample_rate: REALTIME_SAMPLE_RATE,
            response_mode: ResponseMode::Auto,
            agent_name: "Emma".into(),
            group,
            voice: None,
            spend: spend(),
            on_session_lost: Some(Arc::new(move |reason: String| record.lock().push(reason))),
            transcript,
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

fn call(server: &MockServer, delegation: &str, call_id: &str) {
    server.emit(json!({
        "type": "response.event",
        "delegation_id": delegation,
        "event": {
            "type": "response.output_item.done",
            "item": { "type": "function_call", "call_id": call_id, "name": "get_time", "arguments": "{}" },
        },
    }));
}

fn complete(server: &MockServer, delegation: &str) {
    server.emit(json!({
        "type": "response.event",
        "delegation_id": delegation,
        "event": { "type": "response.completed", "response": { "status": "completed" } },
    }));
}

fn segment(audio: &[u8]) -> RecordingSegment {
    RecordingSegment {
        label: "0:00".into(),
        images: vec!["data:image/png;base64,AAAA".into()],
        audio: Bytes::copy_from_slice(audio),
    }
}

/// `ms` of pcm16 at 24 kHz, every sample at `level` with alternating sign.
fn tone(ms: usize, level: i16) -> Vec<u8> {
    (0..ms * 24)
        .flat_map(|i| (if i % 2 == 0 { level } else { -level }).to_le_bytes())
        .collect()
}

fn reading(name: &str) -> SpeakerReading {
    SpeakerReading {
        id: format!("devices/{name}"),
        is_self: false,
        who: SpeakerDetails::Person { name: name.into() },
    }
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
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
async fn hands_typed_messages_to_the_backend_as_one_request() {
    let h = harness().await;
    let typed = ["Run date.".to_string(), "Then uptime.".to_string()];
    assert!(h.conversation.ask_with_gate(&typed, None, false));
    eventually("the request", || !h.of_type("response.create").is_empty()).await;
    let context: Vec<Value> = h
        .of_type("session.thinking.append")
        .iter()
        .map(|frame| frame["content"].clone())
        .collect();
    assert_eq!(context, [json!("Run date."), json!("Then uptime.")]);
    assert_eq!(
        h.of_type("response.item.create")[0]["item"]["content"],
        json!([
            { "type": "input_text", "text": "Run date." },
            { "type": "input_text", "text": "Then uptime." },
        ])
    );
    assert!(h.of_type("session.instructions.append").is_empty());
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn holds_a_typed_request_until_the_running_call_has_its_output() {
    let release = Arc::new(tokio::sync::Notify::new());
    let h = harness_with(Some(release.clone())).await;
    h.server.emit(json!({
        "type": "response.event",
        "delegation_id": "d1",
        "event": {
            "type": "response.output_item.done",
            "item": { "type": "function_call", "call_id": "call_a", "name": "get_time", "arguments": "{}" },
        },
    }));
    eventually("the call", || h.calls.lock().len() == 1).await;
    assert!(
        h.conversation
            .ask_with_gate(&["Run date.".to_string()], None, false)
    );
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert!(h.of_type("response.create").is_empty());
    assert!(h.of_type("response.item.create").is_empty());

    release.notify_one();
    h.server.emit(json!({
        "type": "response.event",
        "delegation_id": "d1",
        "event": { "type": "response.completed", "response": { "status": "completed" } },
    }));
    eventually("the continuation", || {
        h.of_type("response.create").len() == 1
    })
    .await;
    let items = h.of_type("response.item.create");
    assert_eq!(items[0]["item"]["type"], "function_call_output");
    assert_eq!(items[1]["item"]["type"], "message");
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert_eq!(h.of_type("response.create").len(), 1);
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn answers_typed_requests_once_the_computer_is_released() {
    let h = harness().await;
    INFERENCE_GATE.hold();
    assert!(h.conversation.ask(&["Run date.".to_string()], None));
    assert!(h.conversation.ask(&["Then uptime.".to_string()], None));
    eventually("the requests", || {
        h.of_type("response.item.create").len() == 2
    })
    .await;
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    let held_creates = h.of_type("response.create").len();
    INFERENCE_GATE.free();
    eventually("the answer", || !h.of_type("response.create").is_empty()).await;
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    assert_eq!(held_creates, 0);
    assert_eq!(h.of_type("session.thinking.append").len(), 2);
    assert_eq!(h.of_type("response.create").len(), 1);
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn leaves_a_typed_request_held_under_a_released_computer_to_the_running_call() {
    let release = Arc::new(tokio::sync::Notify::new());
    let h = harness_with(Some(release.clone())).await;
    h.server.emit(json!({
        "type": "response.event",
        "delegation_id": "d1",
        "event": {
            "type": "response.output_item.done",
            "item": { "type": "function_call", "call_id": "call_a", "name": "get_time", "arguments": "{}" },
        },
    }));
    eventually("the call", || h.calls.lock().len() == 1).await;
    INFERENCE_GATE.hold();
    assert!(h.conversation.ask(&["Run date.".to_string()], None));
    INFERENCE_GATE.free();
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert!(h.of_type("response.create").is_empty());
    assert!(h.of_type("response.item.create").is_empty());

    release.notify_one();
    h.server.emit(json!({
        "type": "response.event",
        "delegation_id": "d1",
        "event": { "type": "response.completed", "response": { "status": "completed" } },
    }));
    eventually("the continuation", || {
        h.of_type("response.create").len() == 1
    })
    .await;
    let items = h.of_type("response.item.create");
    assert_eq!(items[0]["item"]["type"], "function_call_output");
    assert_eq!(items[1]["item"]["type"], "message");
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert_eq!(h.of_type("response.create").len(), 1);
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn answers_a_typed_request_whose_call_finished_under_a_held_computer() {
    let release = Arc::new(tokio::sync::Notify::new());
    let h = harness_with(Some(release.clone())).await;
    h.server.emit(json!({
        "type": "response.event",
        "delegation_id": "d1",
        "event": {
            "type": "response.output_item.done",
            "item": { "type": "function_call", "call_id": "call_a", "name": "get_time", "arguments": "{}" },
        },
    }));
    eventually("the call", || h.calls.lock().len() == 1).await;
    assert!(h.conversation.ask(&["Run date.".to_string()], None));
    INFERENCE_GATE.hold();
    release.notify_one();
    h.server.emit(json!({
        "type": "response.event",
        "delegation_id": "d1",
        "event": { "type": "response.completed", "response": { "status": "completed" } },
    }));
    eventually("the held items", || {
        h.of_type("response.item.create").len() == 2
    })
    .await;
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    let held_creates = h.of_type("response.create").len();
    INFERENCE_GATE.free();
    eventually("the answer", || !h.of_type("response.create").is_empty()).await;
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    assert_eq!(held_creates, 0);
    assert_eq!(h.of_type("response.create").len(), 1);
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn leaves_a_typed_request_to_the_response_whose_calls_are_answered() {
    let h = harness().await;
    h.server.emit(json!({
        "type": "response.event",
        "delegation_id": "d1",
        "event": {
            "type": "response.output_item.done",
            "item": { "type": "function_call", "call_id": "call_a", "name": "get_time", "arguments": "{}" },
        },
    }));
    eventually("the output", || {
        h.of_type("response.item.create").len() == 1
    })
    .await;
    assert!(h.conversation.ask(&["Run date.".to_string()], None));
    eventually("the request", || {
        h.of_type("response.item.create").len() == 2
    })
    .await;
    assert!(h.of_type("response.create").is_empty());

    h.server.emit(json!({
        "type": "response.event",
        "delegation_id": "d1",
        "event": { "type": "response.completed", "response": { "status": "completed" } },
    }));
    eventually("the continuation", || {
        !h.of_type("response.create").is_empty()
    })
    .await;
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert_eq!(h.of_type("response.create").len(), 1);
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn hands_typed_requests_to_the_backend_in_the_order_typed() {
    let release = Arc::new(tokio::sync::Notify::new());
    let h = harness_with(Some(release.clone())).await;
    h.server.emit(json!({
        "type": "response.event",
        "delegation_id": "d1",
        "event": {
            "type": "response.output_item.done",
            "item": { "type": "function_call", "call_id": "call_a", "name": "get_time", "arguments": "{}" },
        },
    }));
    eventually("the call", || h.calls.lock().len() == 1).await;
    assert!(h.conversation.ask(&["Run date.".to_string()], None));
    release.notify_one();
    eventually("the output", || {
        h.of_type("response.item.create").len() == 1
    })
    .await;
    assert!(h.conversation.ask(&["Then uptime.".to_string()], None));
    h.server.emit(json!({
        "type": "response.event",
        "delegation_id": "d1",
        "event": { "type": "response.completed", "response": { "status": "completed" } },
    }));
    eventually("the continuation", || {
        !h.of_type("response.create").is_empty()
    })
    .await;
    let texts: Vec<Value> = h
        .of_type("response.item.create")
        .iter()
        .skip(1)
        .map(|frame| frame["item"]["content"][0]["text"].clone())
        .collect();
    assert_eq!(texts, [json!("Run date."), json!("Then uptime.")]);
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn asks_for_no_answer_after_the_call_is_hung_up() {
    let h = harness().await;
    INFERENCE_GATE.hold();
    assert!(h.conversation.ask(&["Run date.".to_string()], None));
    h.conversation.session.close();
    INFERENCE_GATE.free();
    eventually("the close", || !h.of_type("session.close").is_empty()).await;
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert!(h.of_type("response.create").is_empty());
}

/// The tool's failed result reports its image, so the voice model hears nothing of it.
#[tokio::test]
async fn leaves_a_tools_image_that_does_not_fit_to_the_tools_result() {
    let h = harness().await;
    let image = |len: usize| format!("data:image/png;base64,{}", "A".repeat(len));
    let note = "This is the image your view_file call returned.";
    assert!(h.conversation.show_tool_image(
        &image(crate::lib::realtime_providers::openai_live::live_session::MAX_IMAGE_BASE64_BYTES),
        note
    ));
    assert!(!h.conversation.show_tool_image(&image(100_000), note));
    // The server reads frames in order, so the image and any notice are there with the marker.
    h.conversation.session.send_context("settled");
    eventually("the marker", || {
        h.of_type("session.thinking.append")
            .iter()
            .any(|f| f["content"] == "settled")
    })
    .await;
    let thinking: Vec<Value> = h
        .of_type("session.thinking.append")
        .iter()
        .map(|f| f["content"].clone())
        .collect();
    assert_eq!(thinking, vec![json!("settled")]);
    assert!(h.of_type("session.instructions.append").is_empty());
    assert_eq!(h.of_type("response.item.create").len(), 1);
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn refuses_a_typed_request_that_does_not_fit_the_backends_input() {
    let h = harness().await;
    let long = "a".repeat(4 * 1024 * 1024);
    assert!(!h.conversation.ask_with_gate(&[long], None, false));
    eventually("the notice", || {
        !h.of_type("session.instructions.append").is_empty()
    })
    .await;
    assert!(h.of_type("session.thinking.append").is_empty());
    assert!(h.of_type("response.item.create").is_empty());
    assert!(h.of_type("response.create").is_empty());
}

#[tokio::test]
async fn refuses_typed_messages_once_the_call_has_ended() {
    let h = harness().await;
    h.conversation.stop();
    assert!(
        !h.conversation
            .ask_with_gate(&["Run date.".to_string()], None, false)
    );
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert!(h.of_type("session.thinking.append").is_empty());
    assert!(h.of_type("response.item.create").is_empty());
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
async fn counts_a_failed_or_incomplete_backend_response() {
    let h = harness().await;
    h.server.emit(json!({
        "type": "response.event",
        "delegation_id": "d1",
        "event": { "type": "response.failed", "response": { "status": "failed", "error": { "code": "server_error" } } },
    }));
    h.server.emit(json!({
        "type": "response.event",
        "delegation_id": "d3",
        "event": { "type": "response.incomplete", "response": { "status": "incomplete", "incomplete_details": { "reason": "max_output_tokens" } } },
    }));
    complete(&h.server, "d2");
    h.handled(4).await;

    let stats = h.conversation.statistics();
    assert_eq!(stats.responses, 3);
    assert_eq!(stats.responses_failed, 2);
}

#[tokio::test]
async fn logs_what_the_room_said_after_the_agents_last_turn_when_the_call_ends() {
    transcript_log::set_full_for_test(Some(true));
    let h = harness().await;
    for delta in [" What", " time", " is it?"] {
        h.server
            .emit(json!({ "type": "session.input_transcript.delta", "delta": delta, "start_ms": 0, "end_ms": 200 }));
    }
    h.server
        .emit(json!({ "type": "session.output_transcript.delta", "delta": " It's", "start_ms": 900, "end_ms": 1100 }));
    h.server
        .emit(json!({ "type": "session.input_transcript.delta", "delta": " Thanks, bye.", "start_ms": 2000, "end_ms": 2200 }));
    h.handled(6).await;
    h.conversation.stop();
    transcript_log::set_full_for_test(None);

    assert_eq!(
        h.conversation.state.lock().heard_lines,
        [
            r#"transcript=" What time is it?""#,
            r#"transcript=" Thanks, bye.""#
        ]
    );
}

#[tokio::test]
async fn logs_nothing_more_when_the_call_ends_right_after_the_agent_spoke() {
    transcript_log::set_full_for_test(Some(true));
    let h = harness().await;
    h.server
        .emit(json!({ "type": "session.input_transcript.delta", "delta": " What time is it?", "start_ms": 0, "end_ms": 200 }));
    h.server
        .emit(json!({ "type": "session.output_transcript.delta", "delta": " It's two.", "start_ms": 900, "end_ms": 1100 }));
    h.handled(3).await;
    h.conversation.stop();
    transcript_log::set_full_for_test(None);

    assert_eq!(
        h.conversation.state.lock().heard_lines,
        [r#"transcript=" What time is it?""#]
    );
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
async fn ends_without_reporting_the_session_lost() {
    let h = harness().await;
    h.conversation.stop();
    eventually("session.close", || !h.of_type("session.close").is_empty()).await;
    h.server.drop_from_server();
    eventually("the socket to close", || !h.conversation.session.is_open()).await;
    assert!(h.lost.lock().is_empty());
}

/// What a transcript was told, in order.
#[derive(Default)]
struct Told(Mutex<Vec<String>>);

/// How `Told` names a participant, ahead of what they said.
fn named(by: Option<&Participant>) -> String {
    by.map(|by| format!("{}: ", by.name)).unwrap_or_default()
}

impl VoiceTranscript for Told {
    fn listening(&self, by: Option<&Participant>, text: &str) {
        self.0.lock().push(format!("listening {}{text}", named(by)));
    }
    fn speaking(&self, text: &str, heard: usize) {
        self.0.lock().push(format!("speaking {text} {heard}"));
    }
    fn heard(&self, by: Option<&Participant>, text: &str) {
        self.0.lock().push(format!("heard {}{text}", named(by)));
    }
    fn tool_started(&self) {
        self.0.lock().push("tool".into());
    }
    fn said(&self, text: &str) {
        self.0.lock().push(format!("said {text}"));
    }
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn tells_the_transcript_the_call_in_spoken_order() {
    let told = Arc::new(Told::default());
    let h = harness_keeping(None, Some(told.clone())).await;
    let audio = |ms: usize| {
        json!({
            "type": "session.output_audio.delta",
            "delta": base64::engine::general_purpose::STANDARD.encode(tone(ms, 0)),
        })
    };
    h.server
        .emit(json!({ "type": "session.input_transcript.delta", "delta": " What time", "start_ms": 0, "end_ms": 400 }));
    h.server.emit(audio(1_200));
    h.server
        .emit(json!({ "type": "session.output_transcript.delta", "delta": " One sec.", "start_ms": 1_000, "end_ms": 1_200 }));
    // The rest of the person's words arrive after the agent began.
    h.server
        .emit(json!({ "type": "session.input_transcript.delta", "delta": " is it?", "start_ms": 400, "end_ms": 800 }));
    h.server.emit(audio(300));
    call(&h.server, "d1", "call_a");
    h.server.emit(audio(1_000));
    h.server
        .emit(json!({ "type": "session.output_transcript.delta", "delta": " It is five past two.", "start_ms": 2_000, "end_ms": 2_600 }));
    h.handled(9).await;
    h.conversation.stop();
    let captions: Vec<String> = told
        .0
        .lock()
        .iter()
        .filter(|line| line.starts_with("speaking"))
        .cloned()
        .collect();
    // A caption holds the side's words not stored yet; nothing settled before the call ended.
    assert_eq!(
        captions,
        [
            "speaking One sec. 8",
            "speaking One sec. It is five past two. 29"
        ]
    );
    let told: Vec<String> = told
        .0
        .lock()
        .iter()
        .filter(|line| !line.starts_with("listening") && !line.starts_with("speaking"))
        .cloned()
        .collect();
    assert_eq!(
        told,
        [
            "heard What time is it?",
            "said One sec.",
            "tool",
            "said It is five past two."
        ]
    );
}

fn someone(id: &str, name: &str, kind: ParticipantKind) -> Arc<Participant> {
    Arc::new(Participant {
        id: id.into(),
        name: name.into(),
        kind,
    })
}

fn ada() -> Arc<Participant> {
    someone("user-ada", "Ada", ParticipantKind::Person)
}

fn peter() -> Arc<Participant> {
    someone("agent-peter", "Peter", ParticipantKind::Agent)
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn tells_the_model_who_speaks_ahead_of_their_audio_and_again_after_its_own_words() {
    let h = harness_of_group(None).await;
    let before = h.server.sent().len();
    let say = |speaking: Vec<Arc<Participant>>| {
        h.conversation.set_speaking(speaking);
        h.conversation.push_audio(&tone(400, 3_000));
    };
    say(vec![ada()]);
    say(vec![ada(), peter()]);
    // Ada has stopped, and Peter goes on.
    say(vec![peter()]);
    say(vec![peter()]);
    say(Vec::new());
    say(vec![peter()]);
    let words = json!({ "type": "session.output_transcript.delta", "delta": " Shall I?" });
    h.server.emit(words);
    h.handled(2).await;
    say(Vec::new());
    say(vec![peter()]);

    let audio = "session.input_audio.append";
    let given = || -> Vec<String> {
        let sent = h.server.sent();
        sent[before..]
            .iter()
            .map(|f| f["content"].as_str().or(f["type"].as_str()).unwrap())
            .map(|text| text.replace(audio, "audio"))
            .collect()
    };
    let person = "Speaking now: \"Ada\", a person who is signed in.";
    let both = "Speaking now: \"Ada\", a person who is signed in, and \"Peter\", another agent.";
    let agent = "Speaking now: \"Peter\", another agent.";
    let expected = [
        &[person, "audio", both, "audio"][..],
        &["audio", agent, "audio", "audio", "audio"],
        &["audio", agent, "audio"],
    ]
    .concat();
    eventually("the audio", || given().len() >= expected.len()).await;
    assert_eq!(given(), expected);
    h.conversation.stop();
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn says_of_each_speaker_on_a_groups_call_whether_they_are_signed_in() {
    let h = harness_of_group(None).await;
    let ben = someone("user-ben", "Ben", ParticipantKind::Person);
    for speaker in [ada(), ben, Participant::unknown()] {
        h.conversation.set_speaking(vec![speaker]);
        h.conversation.push_audio(&tone(400, 3_000));
    }
    let notes = || -> Vec<String> {
        h.server
            .sent()
            .iter()
            .filter_map(|f| f["content"].as_str())
            .filter(|text| text.starts_with("Speaking now"))
            .map(str::to_string)
            .collect()
    };
    eventually("the notes", || notes().len() == 3).await;
    assert_eq!(
        notes(),
        [
            "Speaking now: \"Ada\", a person who is signed in.",
            "Speaking now: \"Ben\", a person who is not signed in.",
            "Speaking now: someone you were not told of.",
        ]
    );
    h.conversation.stop();
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn holds_nobody_for_the_speaker_after_a_pause() {
    let h = harness_of_group(None).await;
    let before = h.server.sent().len();
    h.conversation.set_speaking(vec![ada()]);
    h.conversation.push_audio(&tone(1_000, 3_000));
    h.conversation.set_speaking(Vec::new());
    h.conversation.push_audio(&tone(600, 0));
    // A quiet "yes" that the call server names nobody for.
    h.conversation.push_audio(&tone(400, 200));
    h.conversation.set_speaking(vec![ada()]);
    h.conversation.push_audio(&tone(400, 3_000));
    let given = || -> Vec<(String, String)> {
        let text = |frame: &Value, field: &str| frame[field].as_str().unwrap_or("").to_string();
        h.server.sent()[before..]
            .iter()
            .map(|f| (text(f, "type"), text(f, "content")))
            .collect()
    };
    // Context only: the model neither answers it nor stops for it.
    let note = |text: &str| ("session.thinking.append".to_string(), text.to_string());
    let audio = || ("session.input_audio.append".to_string(), String::new());
    let person = "Speaking now: \"Ada\", a person who is signed in.";
    let nobody = "Speaking now: nobody. A voice you hear before you are told who speaks is one you were not told of.";
    let expected = [
        note(person),
        audio(),
        note(nobody),
        audio(),
        audio(),
        note(person),
        audio(),
    ];
    eventually("the audio", || given().len() >= expected.len()).await;
    assert_eq!(given(), expected);
    h.conversation.stop();
}

/// A call whose words are told, once Ada, then Peter, then Ada again could be heard in the
/// audio given to the model, each for as many ms as said.
async fn call_with_peter(heard: [usize; 3]) -> (Harness, Arc<Told>) {
    let told = Arc::new(Told::default());
    let h = harness_of_group(Some(told.clone())).await;
    for (speaking, ms) in [ada(), peter(), ada()].into_iter().zip(heard) {
        h.conversation.set_speaking(vec![speaking]);
        h.conversation.push_audio(&tone(ms, 3_000));
    }
    (h, told)
}

/// Emit what the call said, each piece 200 ms long from its stamp, and end the call.
/// Answers what the transcript was told, captions left out.
async fn told_of(h: &Harness, told: &Told, pieces: &[(&str, i64)]) -> Vec<String> {
    for (delta, start) in pieces {
        h.server.emit(json!({
            "type": "session.input_transcript.delta",
            "delta": delta,
            "start_ms": start,
            "end_ms": start + 200,
        }));
    }
    h.handled(1 + pieces.len()).await;
    h.conversation.stop();
    let told = told.0.lock();
    told.iter()
        .filter(|line| !line.starts_with("listening"))
        .cloned()
        .collect()
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn tells_the_transcript_who_said_each_piece() {
    let (h, told) = call_with_peter([2_000, 2_000, 4_000]).await;
    // The model stamps a word a moment after it was said.
    let pieces = [
        (" Peter, are", 1_000),
        (" you done", 2_300),
        ("? Yes", 3_000),
        (", I am", 3_400),
        (". Thanks.", 5_000),
    ];
    assert_eq!(
        told_of(&h, &told, &pieces).await,
        [
            "heard Ada: Peter, are you done?",
            "heard Peter: Yes, I am.",
            "heard Ada: Thanks."
        ]
    );
    let captions: Vec<String> = told
        .0
        .lock()
        .iter()
        .filter(|line| line.contains("Peter: "))
        .cloned()
        .collect();
    assert_eq!(captions[0], "listening Peter: Yes");
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn gives_nobody_words_it_cannot_place() {
    let (h, told) = call_with_peter([2_000, 2_000, 0]).await;
    // Someone the call server did not name, then nobody for 3 s.
    h.conversation.set_speaking(vec![Participant::unknown()]);
    h.conversation.push_audio(&tone(1_000, 3_000));
    h.conversation.set_speaking(Vec::new());
    h.conversation.push_audio(&tone(3_000, 0));
    // A piece the model did not stamp whole.
    h.server.emit(json!({
        "type": "session.input_transcript.delta",
        "delta": " Hello.",
        "start_ms": 900,
    }));
    let pieces = [(" Yes, delete it.", 4_800), (" Go ahead.", 7_500)];
    let lines = told_of(&h, &told, &pieces).await;
    assert_eq!(
        lines,
        ["heard Unknown speaker: Hello. Yes, delete it. Go ahead."]
    );
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn finds_the_speaker_after_the_session_ran_on_without_audio() {
    // The call server sent nothing for 3 s once Ada had spoken, and the session filled them,
    // so every later stamp is 3 s further on than the audio it is about.
    let (h, told) = call_with_peter([2_000, 1_500, 100]).await;
    let pieces = [(" Are you done", 1_000), ("? Yes", 6_000)];
    assert_eq!(
        told_of(&h, &told, &pieces).await,
        ["heard Ada: Are you done?", "heard Peter: Yes"]
    );
}

#[tokio::test]
async fn reports_the_session_lost_when_the_server_ends_it() {
    let h = harness().await;
    h.server.drop_from_server();
    eventually("the loss", || !h.lost.lock().is_empty()).await;
}

/// The gate is the process's, so the test hands the held state in rather than holding it
/// under the tests running beside this one.
#[tokio::test]
async fn refuses_the_backends_calls_and_hears_silence_during_a_secure_sign_in() {
    let h = harness().await;
    let (answered, answer) = tokio::sync::oneshot::channel();
    h.conversation.tools.start_unless_held(
        true,
        "get_time".into(),
        "{}".into(),
        None,
        move |outcome| {
            let _ = answered.send(outcome.output);
        },
    );
    h.conversation.hear(&[7; 960], true);
    assert_eq!(answer.await.unwrap(), HELD_FOR_SIGN_IN);
    assert!(h.calls.lock().is_empty());
    eventually("the audio", || {
        !h.of_type("session.input_audio.append").is_empty()
    })
    .await;
    assert_eq!(
        h.of_type("session.input_audio.append")[0]["audio"],
        json!(base64::engine::general_purpose::STANDARD.encode([0u8; 960]))
    );
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn plays_a_recordings_narration_to_the_voice_model_after_the_pictures() {
    let h = harness().await;
    assert!(h.conversation.show_recording(
        &[segment(&tone(500, 3000))],
        "The user recorded their screen."
    ));
    // Half a second, replayed in 100 ms appends.
    eventually("the narration", || {
        h.of_type("session.input_audio.append").len() == 5
    })
    .await;
    let mut kinds: Vec<String> = h
        .server
        .sent()
        .iter()
        .map(|f| f["type"].as_str().unwrap().to_string())
        .filter(|kind| kind != "session.start")
        .collect();
    kinds.dedup();
    assert_eq!(
        kinds,
        [
            "response.item.create",
            "session.thinking.append",
            "session.input_audio.append"
        ]
    );
    assert_eq!(
        h.of_type("response.item.create")[0]["item"]["content"][2]["type"],
        "input_image"
    );
    assert_eq!(
        h.of_type("session.thinking.append")[0]["content"],
        NARRATION_NOTE
    );
}

/// A recording whose pictures pass the backend's room: two of the largest a tool may give.
fn oversized_segment(audio: &[u8]) -> RecordingSegment {
    let image = format!(
        "data:image/png;base64,{}",
        "A".repeat(
            crate::lib::realtime_providers::openai_live::live_session::MAX_IMAGE_BASE64_BYTES
        )
    );
    RecordingSegment {
        images: vec![image.clone(), image],
        ..segment(audio)
    }
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn tells_the_voice_model_with_the_narration_when_the_pictures_do_not_fit() {
    let h = harness().await;
    assert!(h.conversation.show_recording(
        &[oversized_segment(&tone(500, 3000))],
        "The user recorded their screen."
    ));
    eventually("the narration", || {
        h.of_type("session.input_audio.append").len() == 5
    })
    .await;
    assert!(h.of_type("response.item.create").is_empty());
    let thinking: Vec<Value> = h
        .of_type("session.thinking.append")
        .iter()
        .map(|f| f["content"].clone())
        .collect();
    assert_eq!(thinking, [json!(NARRATION_WITHOUT_PICTURES)]);
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn tells_the_voice_model_when_a_silent_recording_does_not_fit() {
    let h = harness().await;
    assert!(
        h.conversation
            .show_recording(&[oversized_segment(&[])], "The user recorded their screen.")
    );
    eventually("the notice", || {
        !h.of_type("session.instructions.append").is_empty()
    })
    .await;
    assert_eq!(
        h.of_type("session.instructions.append")[0]["content"],
        RECORDING_DID_NOT_FIT
    );
    assert!(h.of_type("response.create").is_empty());
    assert!(h.of_type("session.thinking.append").is_empty());
}

/// Once the backend's input holds all the items it can take, a shorter recording would not
/// fit either, so the voice model is told to send the person to a new call.
#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn tells_the_voice_model_to_start_a_new_call_when_the_backends_items_run_out() {
    let h = harness().await;
    // Each delegation adds the voice model's request and the backend's answer.
    for n in 0..60 {
        h.server.emit(json!({
            "type": "response.event",
            "delegation_id": format!("d{n}"),
            "event": { "type": "response.output_item.done", "item": { "type": "message", "content": [{ "type": "output_text", "text": "Done." }] } },
        }));
    }
    h.handled(61).await;

    assert!(
        h.conversation
            .show_recording(&[segment(&[])], "The user recorded their screen.")
    );
    eventually("the notice", || {
        h.of_type("session.instructions.append")
            .iter()
            .any(|f| f["content"] == RECORDING_WITHOUT_ROOM)
    })
    .await;
    assert!(
        !h.of_type("session.instructions.append")
            .iter()
            .any(|f| f["content"] == RECORDING_DID_NOT_FIT)
    );
}

/// While a secure sign-in holds the gate the voice model takes no turn, so a refused
/// recording reaches it as context, to tell the person once it speaks again.
#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn tells_the_voice_model_of_a_refused_recording_while_the_gate_is_held() {
    let h = harness().await;
    INFERENCE_GATE.hold();
    let shown = h.conversation.show_recording(
        &[oversized_segment(&tone(500, 3000))],
        "The user recorded their screen.",
    );
    INFERENCE_GATE.free();
    assert!(shown);
    eventually("the notice", || {
        !h.of_type("session.thinking.append").is_empty()
    })
    .await;
    assert_eq!(
        h.of_type("session.thinking.append")[0]["content"],
        RECORDING_DID_NOT_FIT
    );
    assert!(h.of_type("session.input_audio.append").is_empty());
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn asks_the_backend_about_a_recording_nobody_spoke_over() {
    let h = harness().await;
    // The microphone is recorded the whole time, so a silent recording still has audio:
    // a long quiet hiss and a click.
    let mut audio = tone(5_000, 30);
    audio.extend(tone(100, 8000));
    assert!(
        h.conversation
            .show_recording(&[segment(&audio)], "The user recorded their screen.")
    );
    eventually("the request", || !h.of_type("response.create").is_empty()).await;
    assert!(h.of_type("session.thinking.append").is_empty());
    assert!(h.of_type("session.input_audio.append").is_empty());
}

#[test]
fn hears_speech_only_above_the_microphones_quiet() {
    assert!(!holds_speech(&[]));
    assert!(!holds_speech(&tone(10_000, 100)));
    assert!(!holds_speech(&tone(180, 5000)));
    assert!(!holds_speech(&tone(100, 8000)));
    assert!(holds_speech(&tone(220, 500)));
    assert!(holds_speech(&tone(300, 2000)));
}

#[test]
fn hears_clicks_spread_over_a_recording_as_no_speech() {
    // A dozen keystrokes and clicks, 40 ms each, 200 ms apart over a hissing microphone:
    // 24 loud windows in all, but never 200 ms of them together.
    let mut audio = Vec::new();
    for _ in 0..12 {
        audio.extend(tone(40, 8000));
        audio.extend(tone(200, 30));
    }
    assert!(!holds_speech(&audio));
}

#[test]
fn hears_speech_across_the_dips_between_syllables() {
    // Six 40 ms syllables with 20 ms and 40 ms dips between them: 240 ms of speaking.
    let mut audio = tone(500, 30);
    for gap in [20, 40, 20, 40, 20] {
        audio.extend(tone(40, 3000));
        audio.extend(tone(gap, 30));
    }
    audio.extend(tone(40, 3000));
    audio.extend(tone(500, 30));
    assert!(holds_speech(&audio));
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn asks_about_a_silent_recording_once_the_running_call_is_answered() {
    let release = Arc::new(tokio::sync::Notify::new());
    let h = harness_with(Some(release.clone())).await;
    call(&h.server, "d1", "call_a");
    complete(&h.server, "d1");
    h.handled(3).await;
    eventually("the call to run", || h.calls.lock().len() == 1).await;

    assert!(
        h.conversation
            .show_recording(&[segment(&[])], "The user recorded their screen.")
    );
    assert!(h.of_type("response.create").is_empty());
    assert!(h.of_type("response.item.create").is_empty());

    release.notify_one();
    eventually("the continuation", || {
        h.of_type("response.create").len() == 1
    })
    .await;
    let items: Vec<String> = h
        .of_type("response.item.create")
        .iter()
        .map(|f| f["item"]["type"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(items, ["function_call_output", "message"]);
}

#[tokio::test]
async fn pins_who_the_agent_answers_when_its_backend_calls_a_tool_first() {
    let h = harness().await;
    h.conversation.set_current_speaker(Some(reading("Sam")));
    h.server
        .emit(json!({ "type": "session.input_transcript.delta", "delta": " Who am I?", "start_ms": 0, "end_ms": 200 }));
    call(&h.server, "d1", "call_a");
    h.handled(3).await;
    h.conversation.set_current_speaker(Some(reading("Ana")));
    h.server
        .emit(json!({ "type": "session.output_transcript.delta", "delta": " You are", "start_ms": 900, "end_ms": 1100 }));
    h.handled(4).await;
    assert_eq!(h.conversation.answering_speaker(), Some(reading("Sam")));
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn keeps_the_persons_last_words_that_arrive_after_the_hang_up() {
    let told = Arc::new(Told::default());
    let h = harness_keeping(None, Some(told.clone())).await;
    h.conversation.push_audio(&tone(100, 4_000));
    let conversation = h.conversation.clone();
    let hanging_up = tokio::spawn(async move { conversation.hang_up().await });
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    h.server
        .emit(json!({ "type": "session.input_transcript.delta", "delta": " And the date?", "start_ms": 0, "end_ms": 400 }));
    // Nobody hears what the agent says after the hang-up, and no tool acts for them.
    h.server
        .emit(json!({ "type": "session.output_transcript.delta", "delta": " Tomorrow.", "start_ms": 500, "end_ms": 900 }));
    call(&h.server, "d1", "call_a");
    hanging_up.await.unwrap();
    assert!(h.calls.lock().is_empty());
    let told: Vec<String> = told
        .0
        .lock()
        .iter()
        .filter(|line| !line.starts_with("listening") && !line.starts_with("speaking"))
        .cloned()
        .collect();
    assert_eq!(told, ["heard And the date?"]);
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn keeps_the_agents_words_heard_before_the_hang_up_that_arrive_after_it() {
    let told = Arc::new(Told::default());
    let h = harness_keeping(None, Some(told.clone())).await;
    let audio = |ms: usize| {
        json!({
            "type": "session.output_audio.delta",
            "delta": base64::engine::general_purpose::STANDARD.encode(tone(ms, 4_000)),
        })
    };
    h.server.emit(audio(600));
    // Words arrive 600 ms after their stamp, so by the hang-up at 1,500 ms the person had
    // heard the words stamped up to 900 ms.
    h.server
        .emit(json!({ "type": "session.output_transcript.delta", "delta": " Done,", "start_ms": 0, "end_ms": 300 }));
    h.server.emit(audio(900));
    h.handled(3).await;
    eventually("the audio played", || {
        !h.conversation.playback.is_speaking()
    })
    .await;
    let conversation = h.conversation.clone();
    let hanging_up = tokio::spawn(async move { conversation.hang_up().await });
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    h.server
        .emit(json!({ "type": "session.output_transcript.delta", "delta": " I opened the issue.", "start_ms": 500, "end_ms": 900 }));
    h.server
        .emit(json!({ "type": "session.output_transcript.delta", "delta": " Anything else?", "start_ms": 1_200, "end_ms": 1_600 }));
    hanging_up.await.unwrap();
    let told: Vec<String> = told
        .0
        .lock()
        .iter()
        .filter(|line| !line.starts_with("listening") && !line.starts_with("speaking"))
        .cloned()
        .collect();
    assert_eq!(told, ["said Done, I opened the issue."]);
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn drops_the_agents_words_whose_audio_had_not_played_at_the_hang_up() {
    let told = Arc::new(Told::default());
    let h = harness_keeping(None, Some(told.clone())).await;
    let audio = json!({
        "type": "session.output_audio.delta",
        "delta": base64::engine::general_purpose::STANDARD.encode(tone(1_500, 4_000)),
    });
    h.server.emit(audio);
    h.server
        .emit(json!({ "type": "session.output_transcript.delta", "delta": " Done.", "start_ms": 0, "end_ms": 300 }));
    h.handled(2).await;
    // The 1,500 ms of audio arrived at once and is still playing.
    h.conversation.hang_up().await;
    let told: Vec<String> = told
        .0
        .lock()
        .iter()
        .filter(|line| !line.starts_with("listening") && !line.starts_with("speaking"))
        .cloned()
        .collect();
    assert!(told.is_empty(), "{told:?}");
}
