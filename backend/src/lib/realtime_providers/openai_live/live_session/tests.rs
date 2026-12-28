//! Protocol tests against a real local WebSocket server, with frames shaped as a
//! gpt-live-1.1 session sent them.

use std::sync::Arc;

use base64::Engine;

use parking_lot::Mutex;
use serde_json::{Value, json};

use super::*;
use crate::lib::realtime_providers::openai_realtime::realtime_session::tests::{
    MockServer, eventually,
};
use crate::services::meeting::realtime_usage::RealtimePurpose;

pub(crate) fn spend() -> RealtimeSpend {
    RealtimeSpend {
        purpose: RealtimePurpose::VoiceChat,
        request_id: "call-1".into(),
        thread_id: None,
    }
}

fn tool(name: &str) -> RealtimeFunctionTool {
    RealtimeFunctionTool {
        name: name.into(),
        description: format!("The {name} tool."),
        parameters: json!({ "type": "object", "properties": {} }),
    }
}

/// Wait for the client's `session.start`, then answer it the way the server does.
pub(crate) async fn start_session(server: &MockServer) {
    eventually("session.start", || {
        server.sent().iter().any(|f| f["type"] == "session.start")
    })
    .await;
    server.emit(json!({
        "type": "session.started",
        "client_event_id": null,
        "session": { "id": "live_1", "model": "gpt-live-1.1", "status": "active" },
    }));
}

struct Harness {
    session: Arc<LiveSession>,
    server: MockServer,
    events: Arc<Mutex<Vec<LiveSessionEvent>>>,
}

impl Harness {
    fn of_type(&self, kind: &str) -> Vec<Value> {
        self.server
            .sent()
            .into_iter()
            .filter(|f| f["type"] == kind)
            .collect()
    }

    fn types(&self) -> Vec<String> {
        self.server
            .sent()
            .iter()
            .map(|f| f["type"].as_str().unwrap_or_default().to_string())
            .collect()
    }

    fn function_calls(&self) -> Vec<RealtimeFunctionCall> {
        self.events
            .lock()
            .iter()
            .filter_map(|e| match e {
                LiveSessionEvent::FunctionCall(call) => Some(call.clone()),
                _ => None,
            })
            .collect()
    }

    fn backend(&self, delegation: &str, event: Value) {
        self.server.emit(json!({
            "type": "response.event",
            "delegation_id": delegation,
            "event": event,
        }));
    }

    fn call(&self, delegation: &str, call_id: &str, name: &str) {
        self.backend(
            delegation,
            json!({
                "type": "response.output_item.done",
                "item": { "type": "function_call", "call_id": call_id, "name": name, "arguments": "{}", "status": "completed" },
            }),
        );
    }

    fn complete(&self, delegation: &str) {
        self.backend(
            delegation,
            json!({
                "type": "response.completed",
                "response": { "status": "completed", "usage": { "input_tokens": 785, "output_tokens": 14, "total_tokens": 799 } },
            }),
        );
    }

    async fn handled(&self, count: usize) {
        eventually("the session handled the frames", || {
            self.session.frame_counts().1 >= count
        })
        .await;
    }
}

async fn harness_with(options: LiveSessionOptions) -> Harness {
    let server = MockServer::start().await;
    let session = LiveSession::new(LiveSessionOptions {
        endpoint_override: Some(server.endpoint()),
        ..options
    });
    let events = Arc::new(Mutex::new(Vec::new()));
    let record = events.clone();
    session.on(Arc::new(move |event| record.lock().push(event.clone())));
    let connecting = {
        let session = session.clone();
        tokio::spawn(async move { session.connect().await })
    };
    start_session(&server).await;
    connecting.await.unwrap().unwrap();
    Harness {
        session,
        server,
        events,
    }
}

fn options() -> LiveSessionOptions {
    LiveSessionOptions {
        instructions: "You are Emma.".into(),
        tools: vec![tool("get_time")],
        voice: Some("cedar".into()),
        opening_context: None,
        endpoint_override: None,
        spend: spend(),
    }
}

async fn harness() -> Harness {
    harness_with(options()).await
}

/// The stretch `given` places a piece in that is 200 ms long, ends at `end_ms` on the
/// session's timeline and arrives as soon as one can.
fn placed(given: &mut GivenAudio, start: Instant, end_ms: f64) -> (f64, f64) {
    let arrives = start + Duration::from_secs_f64((end_ms + PIECE_ARRIVES_MS) / 1_000.0);
    let (from, to) = given.said_in(end_ms - 200.0, end_ms, arrives);
    (from.round(), to.round())
}

#[test]
fn places_a_piece_in_the_audio_given_after_a_stretch_without_any() {
    let start = Instant::now();
    let mut given = GivenAudio::default();
    given.give(2_000.0, start + Duration::from_secs(2));
    // A word is stamped 500 ms after it was said.
    assert_eq!(placed(&mut given, start, 1_800.0), (1_100.0, 1_300.0));
    // Nothing is given for 3 s, and the last words before them arrive meanwhile.
    assert_eq!(placed(&mut given, start, 2_400.0), (1_700.0, 1_900.0));
    // The session filled the 3 s, so its timeline is 3 s ahead from here on.
    given.give(2_000.0, start + Duration::from_secs(7));
    assert_eq!(placed(&mut given, start, 6_800.0), (3_100.0, 3_300.0));
}

#[test]
fn forgets_an_odd_stamp_once_enough_pieces_follow_it() {
    let start = Instant::now();
    let mut given = GivenAudio::default();
    given.give(60_000.0, start + Duration::from_secs(60));
    // Stamped 5 s after the audio there is.
    given.said_in(65_000.0, 65_200.0, start + Duration::from_secs(60));
    let ends_ms = |nth: usize| 60_100.0 + 100.0 * nth as f64;
    for nth in 1..PIECES_KEPT {
        let (_, to) = placed(&mut given, start, ends_ms(nth));
        assert!(to < ends_ms(nth) - 5_000.0, "{to}");
    }
    let last = ends_ms(PIECES_KEPT);
    assert_eq!(
        placed(&mut given, start, last),
        (last - 700.0, last - 500.0)
    );
}

#[tokio::test]
async fn starts_the_session_with_the_voice_model_its_backend_and_the_agents_tools() {
    let h = harness_with(LiveSessionOptions {
        opening_context: Some("Context: the user is Sam.".into()),
        ..options()
    })
    .await;
    let start = &h.of_type("session.start")[0]["session"];
    assert_eq!(start["model"], CONFIG.openai_live_model.as_str());
    assert_eq!(
        start["instructions"],
        format!("You are Emma.\n\n{DELEGATION_RULE}")
    );
    assert_eq!(
        start["audio"],
        json!({ "format": { "type": "audio/pcm", "rate": 24000 }, "output": { "voice": "cedar" } })
    );
    let backend = &start["delegation"];
    assert_eq!(backend["type"], "responses");
    assert_eq!(
        backend["responses"]["model"],
        CONFIG.openai_live_backend_model.as_str()
    );
    assert_eq!(backend["responses"]["instructions"], "You are Emma.");
    assert_eq!(
        backend["responses"]["tools"],
        json!([{ "type": "function", "name": "get_time", "description": "The get_time tool.", "parameters": { "type": "object", "properties": {} }, "strict": false }])
    );
    assert_eq!(
        start["input"],
        json!([{ "role": "user", "content": [{ "type": "input_text", "text": "Context: the user is Sam." }] }])
    );
}

#[tokio::test]
async fn fails_to_start_when_the_server_refuses_the_session() {
    let server = MockServer::start().await;
    let session = LiveSession::new(LiveSessionOptions {
        endpoint_override: Some(server.endpoint()),
        ..options()
    });
    let connecting = {
        let session = session.clone();
        tokio::spawn(async move { session.connect().await })
    };
    eventually("session.start", || {
        server.sent().iter().any(|f| f["type"] == "session.start")
    })
    .await;
    server.emit(json!({
        "type": "error",
        "error": { "type": "invalid_request_error", "code": "invalid_value", "message": "Invalid voice." },
    }));
    let err = connecting.await.unwrap().unwrap_err();
    assert_eq!(
        err.to_string(),
        "Live session failed to start: Invalid voice."
    );
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn continues_the_backend_once_every_call_of_its_response_has_an_output() {
    let h = harness().await;
    h.call("d1", "call_a", "get_time");
    h.call("d1", "call_b", "get_weather");
    h.complete("d1");
    h.handled(4).await;
    assert_eq!(
        h.function_calls()
            .iter()
            .map(|c| c.name.as_str())
            .collect::<Vec<_>>(),
        ["get_time", "get_weather"]
    );

    h.session.send_function_output("call_a", "14:05");
    eventually("the first output", || {
        h.of_type("response.item.create").len() == 1
    })
    .await;
    assert!(h.of_type("response.create").is_empty());

    h.session.send_function_output("call_b", "sunny");
    eventually("the continuation", || {
        h.of_type("response.create").len() == 1
    })
    .await;
    let outputs = h.of_type("response.item.create");
    assert_eq!(
        outputs[1]["item"],
        json!({ "type": "function_call_output", "call_id": "call_b", "output": "sunny" })
    );
    assert_eq!(
        h.types().last().map(String::as_str),
        Some("response.create")
    );
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn continues_the_backend_once_the_computer_held_for_a_sign_in_is_released() {
    let h = harness().await;
    h.call("d1", "call_a", "get_time");
    h.complete("d1");
    h.handled(3).await;

    INFERENCE_GATE.hold();
    h.session
        .send_function_output_unless_held("call_a", "14:05", true);
    // A frame sent after the output arrives after anything the output sent.
    h.session.send_context("marker");
    eventually("the marker", || {
        !h.of_type("session.thinking.append").is_empty()
    })
    .await;
    let held_creates = h.of_type("response.create").len();
    INFERENCE_GATE.free();
    eventually("the continuation", || {
        !h.of_type("response.create").is_empty()
    })
    .await;
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert_eq!(held_creates, 0);
    assert_eq!(h.of_type("response.create").len(), 1);
    assert_eq!(h.of_type("response.item.create").len(), 1);
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn continues_when_the_outputs_arrive_before_the_response_completes() {
    let h = harness().await;
    h.call("d1", "call_a", "get_time");
    h.handled(2).await;
    h.session.send_function_output("call_a", "14:05");
    eventually("the output", || {
        h.of_type("response.item.create").len() == 1
    })
    .await;
    assert!(h.of_type("response.create").is_empty());

    h.complete("d1");
    eventually("the continuation", || {
        h.of_type("response.create").len() == 1
    })
    .await;
}

#[tokio::test]
async fn reports_a_response_done_when_the_backend_answered_without_a_tool() {
    let h = harness().await;
    h.complete("d1");
    h.handled(2).await;
    assert!(
        h.events
            .lock()
            .iter()
            .any(|e| matches!(e, LiveSessionEvent::ResponseDone))
    );
    assert!(h.of_type("response.create").is_empty());
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn hands_a_picture_to_the_backend_after_the_outputs_its_call_waits_for() {
    let h = harness().await;
    h.call("d1", "call_a", "computer_screenshot");
    h.complete("d1");
    h.handled(3).await;

    assert_eq!(
        h.session.send_screen_picture(vec![
            json!({ "type": "input_image", "image_url": "data:image/png;base64,AAAA" }),
        ]),
        Some(false)
    );
    h.session
        .send_function_output("call_a", "Captured the screen.");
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
    assert_eq!(
        h.types().last().map(String::as_str),
        Some("response.create")
    );
}

/// A picture of `base64_bytes` bytes of base64, as a tool shows it.
fn picture(base64_bytes: usize) -> Vec<Value> {
    vec![
        json!({ "type": "input_text", "text": "This is the image your view_file call returned." }),
        json!({ "type": "input_image", "image_url": format!("data:image/png;base64,{}", "A".repeat(base64_bytes)) }),
    ]
}

/// The backend's input holds 4,194,304 bytes per session, its own answers included.
#[tokio::test]
async fn refuses_a_picture_that_does_not_fit_beside_the_backends_input() {
    let h = harness().await;
    assert!(
        h.session
            .send_screen_picture(picture(MAX_IMAGE_BASE64_BYTES))
            .is_some()
    );
    h.complete("d1");
    // The backend's own answer counts too.
    h.backend(
        "d1",
        json!({ "type": "response.output_item.done", "item": { "type": "message", "content": [{ "type": "output_text", "text": "A chart." }] } }),
    );
    h.handled(3).await;

    assert_eq!(
        h.session.send_screen_picture(picture(UNSEEN_INPUT_BYTES)),
        None
    );
    assert!(h.session.send_screen_picture(picture(1_024)).is_some());
    eventually("both pictures", || {
        h.of_type("response.item.create").len() == 2
    })
    .await;
}

fn words(text: &str) -> Vec<Value> {
    vec![json!({ "type": "input_text", "text": text })]
}

/// Send a frame of our own and wait for it, so every frame sent before it has arrived.
async fn settle(h: &Harness) {
    h.session.send_context("settled");
    eventually("the marker", || {
        h.of_type("session.thinking.append")
            .iter()
            .any(|f| f["content"] == "settled")
    })
    .await;
}

fn notices(h: &Harness, kind: &str) -> Vec<Value> {
    h.of_type(kind)
        .into_iter()
        .filter(|f| f["content"] != "settled")
        .map(|f| f["content"].clone())
        .collect()
}

/// The backend's input also holds 128 items per session, the voice model's requests and
/// the backend's own answers included.
#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn refuses_a_message_once_the_backends_input_holds_its_items() {
    let h = harness().await;
    // One delegation: the voice model's request, and the backend's answer.
    h.backend(
        "d1",
        json!({ "type": "response.output_item.done", "item": { "type": "message", "content": [{ "type": "output_text", "text": "Done." }] } }),
    );
    h.complete("d1");
    h.handled(3).await;
    let room = BACKEND_INPUT_ITEMS - UNSEEN_INPUT_ITEMS - 2;
    for n in 0..room {
        assert!(
            h.session
                .send_screen_picture(words(&format!("note {n}")))
                .is_some(),
            "item {n}"
        );
    }

    assert_eq!(h.session.send_screen_picture(words("one too many")), None);
    settle(&h).await;
    assert_eq!(
        h.session.backend_input().1,
        BACKEND_INPUT_ITEMS - UNSEEN_INPUT_ITEMS
    );
    assert_eq!(h.session.backend_input().2, 1);
    assert_eq!(
        notices(&h, "session.instructions.append"),
        vec![json!(NO_ROOM_FOR_REQUESTS)]
    );
    assert!(notices(&h, "session.thinking.append").is_empty());
}

/// A spoken request reaches the backend without passing the session, so the voice model is
/// told once the requests and answers alone fill the input.
#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn tells_the_voice_model_when_spoken_requests_fill_the_backends_input() {
    let h = harness().await;
    let delegations = (BACKEND_INPUT_ITEMS - UNSEEN_INPUT_ITEMS) / 2;
    for n in 0..delegations {
        h.backend(
            &format!("d{n}"),
            json!({ "type": "response.output_item.done", "item": { "type": "message", "content": [{ "type": "output_text", "text": "Done." }] } }),
        );
    }
    h.handled(1 + delegations).await;
    settle(&h).await;

    assert_eq!(
        h.session.backend_input().1,
        BACKEND_INPUT_ITEMS - UNSEEN_INPUT_ITEMS
    );
    assert_eq!(
        notices(&h, "session.instructions.append"),
        vec![json!(NO_ROOM_FOR_REQUESTS)]
    );
}

/// A running call's output always goes to the backend, so the room for it is kept before a
/// picture is taken.
#[tokio::test]
async fn keeps_room_for_the_output_a_running_call_owes() {
    let h = harness().await;
    h.call("d1", "call_a", "computer_screenshot");
    h.handled(2).await;
    // The request and the call are in the input, and the call owes its output.
    let room = BACKEND_INPUT_ITEMS - UNSEEN_INPUT_ITEMS - 3;
    for n in 0..room {
        assert_eq!(
            h.session.send_screen_picture(words(&format!("held {n}"))),
            Some(false),
            "item {n}"
        );
    }
    assert_eq!(h.session.send_screen_picture(words("one too many")), None);

    h.session
        .send_function_output("call_a", "Captured the screen.");
    h.complete("d1");
    eventually("the continuation", || {
        h.of_type("response.create").len() == 1
    })
    .await;
    let items = h.of_type("response.item.create");
    assert_eq!(items[0]["item"]["type"], "function_call_output");
    assert_eq!(items.len(), room + 1);
    assert_eq!(
        h.session.backend_input().1,
        BACKEND_INPUT_ITEMS - UNSEEN_INPUT_ITEMS
    );
}

/// The voice model hears once that its backend has no room for pictures, and once that it
/// has none for requests, so it tells the person rather than trying again.
#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn tells_the_voice_model_once_when_the_backend_has_no_room() {
    let h = harness().await;
    assert!(
        h.session
            .send_screen_picture(picture(MAX_IMAGE_BASE64_BYTES))
            .is_some()
    );

    for _ in 0..2 {
        assert_eq!(
            h.session.send_screen_picture(picture(UNSEEN_INPUT_BYTES)),
            None
        );
    }
    for _ in 0..2 {
        assert!(
            !h.session
                .ask_backend(words(&"x".repeat(UNSEEN_INPUT_BYTES)), false)
        );
    }
    settle(&h).await;

    assert_eq!(
        notices(&h, "session.thinking.append"),
        vec![json!(NO_ROOM_FOR_PICTURES)]
    );
    assert_eq!(
        notices(&h, "session.instructions.append"),
        vec![json!(NO_ROOM_FOR_REQUESTS)]
    );
    assert!(h.of_type("response.create").is_empty());
    assert_eq!(h.session.backend_input().2, 4);
}

/// A secure takeover holds the inference gate, and the agent decides nothing while it does.
#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn tells_the_voice_model_of_a_full_input_as_context_while_the_gate_is_held() {
    let h = harness().await;
    // 58 answered requests, one more answer, a call and its output fill the room.
    let answer = json!({ "type": "response.output_item.done", "item": { "type": "message", "content": [{ "type": "output_text", "text": "Done." }] } });
    for n in 0..58 {
        h.backend(&format!("d{n}"), answer.clone());
    }
    h.backend("d0", answer);
    h.call("d58", "call_a", "computer_click");
    h.handled(1 + 58 + 1 + 1).await;

    INFERENCE_GATE.hold();
    h.session.send_function_output("call_a", "Clicked.");
    settle(&h).await;
    INFERENCE_GATE.free();

    assert_eq!(
        h.session.backend_input().1,
        BACKEND_INPUT_ITEMS - UNSEEN_INPUT_ITEMS
    );
    assert_eq!(
        notices(&h, "session.thinking.append"),
        vec![json!(NO_ROOM_FOR_REQUESTS)]
    );
    assert!(notices(&h, "session.instructions.append").is_empty());
}

/// The tool's failed result reports an image that does not fit, and the screen's next
/// picture may still fit.
#[tokio::test]
async fn leaves_a_tools_image_that_does_not_fit_to_the_tools_result() {
    let h = harness().await;
    assert!(
        h.session
            .send_tool_image(picture(MAX_IMAGE_BASE64_BYTES))
            .is_some()
    );
    assert_eq!(h.session.send_tool_image(picture(UNSEEN_INPUT_BYTES)), None);
    settle(&h).await;
    assert!(notices(&h, "session.thinking.append").is_empty());

    assert_eq!(
        h.session.send_screen_picture(picture(UNSEEN_INPUT_BYTES)),
        None
    );
    eventually("the notice", || {
        !notices(&h, "session.thinking.append").is_empty()
    })
    .await;
    assert_eq!(
        notices(&h, "session.thinking.append"),
        vec![json!(NO_ROOM_FOR_PICTURES)]
    );
    assert_eq!(h.session.backend_input().2, 2);
}

#[tokio::test]
async fn plays_recorded_audio_to_the_voice_model_in_short_frames() {
    let h = harness().await;
    h.session.replay_audio(&[1; REPLAY_CHUNK_BYTES * 2 + 10]);
    eventually("the frames", || {
        h.of_type("session.input_audio.append").len() == 3
    })
    .await;
    let lengths: Vec<usize> = h
        .of_type("session.input_audio.append")
        .iter()
        .map(|f| {
            base64::engine::general_purpose::STANDARD
                .decode(f["audio"].as_str().unwrap())
                .unwrap()
                .len()
        })
        .collect();
    assert_eq!(lengths, [REPLAY_CHUNK_BYTES, REPLAY_CHUNK_BYTES, 10]);
}

#[tokio::test]
async fn sends_context_and_instructions_to_the_voice_model() {
    let h = harness().await;
    h.session.send_context("The user likes tea.");
    h.session.send_instruction("Greet the user now.");
    eventually("both appends", || {
        h.of_type("session.instructions.append").len() == 1
    })
    .await;
    assert_eq!(
        h.of_type("session.thinking.append")[0],
        json!({ "type": "session.thinking.append", "delegation_id": null, "content": "The user likes tea." })
    );
    assert_eq!(
        h.of_type("session.instructions.append")[0]["content"],
        "Greet the user now."
    );
}

#[tokio::test]
async fn replaces_the_backends_tools_mid_call() {
    let h = harness().await;
    h.session
        .set_tools(vec![tool("get_time"), tool("load_tools")]);
    eventually("the update", || !h.of_type("session.update").is_empty()).await;
    let update = &h.of_type("session.update")[0]["session"]["delegation"];
    assert_eq!(update["type"], "responses");
    assert_eq!(update["responses"]["tools"][1]["name"], "load_tools");
}

#[tokio::test]
async fn reports_a_close_the_server_caused() {
    let h = harness().await;
    h.server.drop_from_server();
    eventually("the close", || {
        h.events
            .lock()
            .iter()
            .any(|e| matches!(e, LiveSessionEvent::Closed { .. }))
    })
    .await;
    assert!(!h.session.is_open());
}

#[tokio::test]
async fn asks_the_server_to_close_the_session_and_reads_the_billed_seconds() {
    let h = harness().await;
    h.session.close();
    eventually("session.close", || !h.of_type("session.close").is_empty()).await;
    h.server.emit(json!({
        "type": "session.closed",
        "reason": "close_requested",
        "usage": { "seconds": 55 },
    }));
    eventually("the socket to close", || !h.session.is_open()).await;
    assert_eq!(h.session.seconds(), 55);
}

#[test]
fn gives_the_voice_the_start_and_end_of_instructions_over_its_limit() {
    let middle = "Prefer the staging cluster — ä rule.\n".repeat(5_000);
    let long = format!("You are Emma.\n{middle}Speak in short sentences.");
    let (voice, cut) = voice_instructions(&long);
    assert!(cut);
    assert!(voice.len() <= VOICE_INSTRUCTIONS_MAX_BYTES);
    assert!(voice.starts_with("You are Emma.\n"));
    assert!(voice.contains(VOICE_INSTRUCTIONS_CUT));
    assert!(voice.ends_with(&format!("Speak in short sentences.\n\n{DELEGATION_RULE}")));
}

#[test]
fn reports_a_cut_of_instructions_just_over_the_budget() {
    assert!(!voice_instructions("You are Emma.").1);
    let budget = VOICE_INSTRUCTIONS_MAX_BYTES
        - DELEGATION_RULE.len()
        - VOICE_INSTRUCTIONS_CUT.len()
        - "\n\n\n\n".len();
    // Cut, yet longer than the input once the cut note and the delegation rule are in.
    let just_over = "Be brief.\n".repeat(budget / 10 + 1);
    let (voice, cut) = voice_instructions(&just_over);
    assert!(cut);
    assert!(voice.len() > just_over.len());
}

mod spending {
    use std::time::Duration;

    use diesel::prelude::*;

    use super::*;
    use crate::db::models::LlmCall;
    use crate::db::schema::llm_calls::dsl as l;

    /// The test database is the process's, so this session spends on a request id of its own.
    const REQUEST_ID: &str = "live-seconds-call";

    #[tokio::test]
    #[serial_test::serial]
    async fn prices_each_reported_stretch_of_voice_once() {
        let _db = crate::db::testing::test_db();
        crate::services::memory_store::tests::ensure_agent(&CONFIG.agent_id().unwrap());
        let h = harness_with(LiveSessionOptions {
            spend: RealtimeSpend {
                request_id: REQUEST_ID.into(),
                ..spend()
            },
            ..options()
        })
        .await;
        // Cumulative totals, as `session.usage.updated` and `session.closed` report them.
        h.server
            .emit(json!({ "type": "session.usage.updated", "usage": { "seconds": 14 } }));
        h.server
            .emit(json!({ "type": "session.usage.updated", "usage": { "seconds": 29 } }));
        h.server
            .emit(json!({ "type": "session.usage.updated", "usage": { "seconds": 29 } }));
        h.server.emit(json!({ "type": "session.closed", "reason": "close_requested", "usage": { "seconds": 32 } }));
        eventually("the socket to close", || !h.session.is_open()).await;

        let mut rows: Vec<LlmCall> = Vec::new();
        for _ in 0..100 {
            rows = crate::db::run(|conn| {
                Ok(l::llm_calls
                    .filter(l::request_id.eq(REQUEST_ID))
                    .order(l::cost_micro_usd.desc())
                    .select(LlmCall::as_select())
                    .load(conn)?)
            })
            .await
            .unwrap();
            if rows.len() == 3 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let shown: Vec<(&str, Option<i64>, Option<&str>)> = rows
            .iter()
            .map(|r| (r.model.as_str(), r.cost_micro_usd, r.cost_source.as_deref()))
            .collect();
        let model = CONFIG.openai_live_model.as_str();
        assert_eq!(
            shown,
            [
                (model, Some(12_500), Some("reported")),
                (model, Some(11_667), Some("reported")),
                (model, Some(2_500), Some("reported")),
            ]
        );
        assert_eq!(h.session.seconds(), 32);
    }
}
