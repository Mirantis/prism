//! The conversation over a real local WebSocket server, so the frames that put the
//! agent's voice in the room are checked as they go over the wire.

use base64::Engine;
use futures::FutureExt;
use serde_json::{Value, json};

use super::*;
use crate::lib::realtime_providers::openai_realtime::realtime_session::set_transcription_model_for_test;
use crate::lib::realtime_providers::openai_realtime::realtime_session::tests::{
    MockServer, eventually, settle, sync,
};
use crate::lib::realtime_providers::speaker_timeline::{Participant, ParticipantKind};
use crate::lib::realtime_providers::voice_session::{
    GroupVoices, RealtimeFunctionTool, ResponseMode,
};
use crate::lib::realtime_providers::voice_transcript::VoiceTranscript;
use crate::services::meeting::audio_playback::PlaybackSink;
use crate::services::meeting::meeting_provider_interface::SpeakerDetails;
use crate::services::meeting::realtime_usage::{RealtimePurpose, RealtimeSpend};
use crate::services::meeting::resampler::{MEETING_SAMPLE_RATE, REALTIME_SAMPLE_RATE};
use crate::services::meeting::transcript_log;
use crate::services::voice::realtime_tools::{PreparedTools, ToolRun};

struct NullSink;

impl PlaybackSink for NullSink {
    fn write(&self, _chunk: Bytes) -> anyhow::Result<()> {
        Ok(())
    }
}

fn no_tools() -> PreparedTools {
    PreparedTools {
        declarations: Arc::new(|| Arc::new(Vec::new())),
        count: 0,
        execute: Arc::new(|_name: String, _args: String, _channel| {
            async { ToolRun::default() }.boxed()
        }),
        catalog: None,
    }
}

fn options(sample_rate: u32) -> VoiceSessionOptions {
    VoiceSessionOptions {
        on_response_finished: None,
        instructions: "You are Emma.".into(),
        opening_context: None,
        tools: no_tools(),
        sink: Arc::new(NullSink),
        sample_rate,
        // Named, so every utterance goes to the gate rather than being answered outright.
        response_mode: ResponseMode::Addressed,
        agent_name: "Emma".into(),
        group: None,
        voice: None,
        spend: RealtimeSpend {
            purpose: RealtimePurpose::Meeting,
            request_id: "call-1".into(),
            thread_id: None,
        },
        on_session_lost: None,
        transcript: None,
    }
}

struct Harness {
    conversation: Arc<VoiceConversation>,
    server: MockServer,
    lost: Arc<Mutex<Vec<String>>>,
}

impl Harness {
    /// Wait until every frame in flight either way has arrived and been handled, then
    /// give the tasks those frames started a turn to run.
    async fn settle(&self) {
        sync(&self.conversation.session, &self.server).await;
        settle().await;
    }

    fn sent(&self) -> Vec<Value> {
        self.server.sent()
    }

    fn of_type(&self, kind: &str) -> Vec<Value> {
        self.sent()
            .into_iter()
            .filter(|f| f["type"] == kind)
            .collect()
    }

    /// Requests the conversation made for itself — the ones that put the agent's voice
    /// in the room.
    fn spoken_requests(&self) -> Vec<Value> {
        self.sent()
            .into_iter()
            .filter(|f| f["type"] == "response.create" && f.get("response").is_none())
            .collect()
    }

    fn probes(&self) -> Vec<Value> {
        self.sent()
            .into_iter()
            .filter(|f| f["type"] == "response.create" && f.get("response").is_some())
            .collect()
    }

    /// Answer the newest probe the client has sent, the way the server would.
    async fn answer_gate(&self, verdict: &str) {
        let probe = self.probes().pop().expect("the gate was asked");
        let metadata = probe["response"]["metadata"].clone();
        self.server.emit(json!({ "type": "response.created", "response": { "id": "r-gate", "metadata": metadata } }));
        self.server.emit(json!({
            "type": "response.done",
            "response": { "id": "r-gate", "status": "completed", "output": [{ "content": [{ "text": verdict }] }] },
        }));
        self.settle().await;
    }

    fn commit(&self, item_id: &str) {
        self.server
            .emit(json!({ "type": "input_audio_buffer.committed", "item_id": item_id }));
    }

    fn commit_after(&self, previous: Option<&str>, item_id: &str) {
        self.server.emit(json!({
            "type": "input_audio_buffer.committed",
            "previous_item_id": previous,
            "item_id": item_id,
        }));
    }

    fn speech_stopped(&self, item_id: &str, at_ms: i64) {
        self.server.emit(json!({
            "type": "input_audio_buffer.speech_stopped",
            "audio_end_ms": at_ms,
            "item_id": item_id,
        }));
    }

    fn speech_started(&self, at_ms: i64) {
        self.server
            .emit(json!({ "type": "input_audio_buffer.speech_started", "audio_start_ms": at_ms }));
    }

    /// `speaking` can be heard for `ms`, in the frames a call sends.
    fn hear(&self, speaking: &[Arc<Participant>], ms: usize) {
        self.conversation.set_speaking(speaking.to_vec());
        for _ in 0..ms / 20 {
            self.conversation.push_audio(&[0u8; 960]);
        }
    }

    /// Two seconds of an answer arrive as `item_id` of `response_id`.
    async fn answer_arrives(&self, response_id: &str, item_id: &str) {
        self.server
            .emit(json!({ "type": "response.created", "response": { "id": response_id } }));
        self.server.emit(json!({
            "type": "response.output_audio.delta",
            "response_id": response_id,
            "item_id": item_id,
            "delta": base64::engine::general_purpose::STANDARD.encode(vec![0u8; 96_000]),
        }));
        self.settle().await;
    }

    fn transcribe(&self, item_id: &str, text: &str) {
        self.server.emit(json!({
            "type": "conversation.item.input_audio_transcription.completed",
            "item_id": item_id,
            "transcript": text,
        }));
    }
}

async fn harness_with(sample_rate: u32, change: impl FnOnce(&mut VoiceSessionOptions)) -> Harness {
    let server = MockServer::start().await;
    let lost = Arc::new(Mutex::new(Vec::new()));
    let mut options = options(sample_rate);
    let endpoint = Some(server.endpoint());
    let record = lost.clone();
    options.on_session_lost = Some(Arc::new(move |reason: String| record.lock().push(reason)));
    change(&mut options);
    let conversation = VoiceConversation::new(options, endpoint).unwrap();
    conversation.start().await.unwrap();
    sync(&conversation.session, &server).await;
    Harness {
        conversation,
        server,
        lost,
    }
}

async fn harness() -> Harness {
    harness_with(MEETING_SAMPLE_RATE, |_| {}).await
}

/// A group's call with these others on it, of whom only Ada can be signed in.
fn group(names: &[&str]) -> Option<GroupVoices> {
    Some(GroupVoices {
        names: names.iter().map(|name| name.to_string()).collect(),
        signed_in: Arc::new(|who| who.id == "user-ada"),
    })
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

fn ben() -> Arc<Participant> {
    someone("user-ben", "Ben", ParticipantKind::Person)
}

fn peter() -> Arc<Participant> {
    someone("agent-peter", "Peter", ParticipantKind::Agent)
}

fn reading(name: &str) -> SpeakerReading {
    SpeakerReading {
        id: format!("devices/{name}"),
        is_self: false,
        who: SpeakerDetails::Person { name: name.into() },
    }
}

const OPENING: &str =
    "\n\nContext:\n<recent-memories>\n- Paused the deploy (decision)\n</recent-memories>";

#[tokio::test]
async fn sends_the_opening_context_once_as_a_user_item_after_the_configuration() {
    let h = harness_with(MEETING_SAMPLE_RATE, |o| {
        o.opening_context = Some(OPENING.into())
    })
    .await;
    eventually("the opening context", || {
        h.sent()
            .iter()
            .any(|f| f["type"] == "conversation.item.create")
    })
    .await;
    // A second copy would follow at once; it is given the time to.
    h.settle().await;
    let types: Vec<String> = h
        .sent()
        .iter()
        .map(|f| f["type"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        types
            .iter()
            .filter(|t| *t == "conversation.item.create")
            .count(),
        1
    );
    let item = types
        .iter()
        .position(|t| t == "conversation.item.create")
        .unwrap();
    let update = types.iter().position(|t| t == "session.update").unwrap();
    assert!(item > update);
    assert_eq!(
        h.of_type("conversation.item.create")[0],
        json!({
            "type": "conversation.item.create",
            "item": { "type": "message", "role": "user", "content": [{ "type": "input_text", "text": OPENING }] },
        })
    );
    h.conversation.stop();
}

#[tokio::test]
async fn sends_no_item_when_there_is_nothing_to_open_with() {
    let h = harness().await;
    assert!(h.of_type("conversation.item.create").is_empty());
    h.conversation.stop();
}

#[tokio::test]
async fn appends_the_tool_catalog_to_the_instructions() {
    let h = harness_with(MEETING_SAMPLE_RATE, |o| {
        o.tools.catalog = Some("# Tool Catalog\n- gh__create_issue".into())
    })
    .await;
    assert_eq!(
        h.of_type("session.update")[0]["session"]["instructions"],
        "You are Emma.\n\n# Tool Catalog\n- gh__create_issue"
    );
    h.conversation.stop();
}

#[tokio::test]
async fn reports_a_close_the_server_initiated() {
    let h = harness().await;
    h.server.drop_from_server();
    settle().await;
    settle().await;
    let lost = h.lost.lock().clone();
    assert_eq!(lost.len(), 1);
    assert!(lost[0].contains("server gone"));
}

#[tokio::test]
async fn says_nothing_about_a_close_it_asked_for_itself() {
    let h = harness().await;
    h.conversation.stop();
    settle().await;
    settle().await;
    assert!(h.lost.lock().is_empty());
}

#[tokio::test]
async fn reports_a_close_only_once() {
    let h = harness().await;
    h.server.drop_from_server();
    settle().await;
    h.conversation.stop();
    settle().await;
    assert_eq!(h.lost.lock().len(), 1);
}

#[tokio::test]
async fn hints_the_transcriber_when_the_log_will_carry_the_words() {
    transcript_log::set_full_for_test(Some(true));
    set_transcription_model_for_test(Some("gpt-live-transcribe"));
    let h = harness().await;
    let names: Vec<String> = ["Emma", "Mario Sarcher", "Lee"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    h.conversation.set_participant_names(&names);
    let keywords = || {
        h.of_type("session.update").pop().unwrap()["session"]["audio"]["input"]
            ["transcription"]["keywords"]
            .clone()
    };
    // The agent's own name leads.
    eventually("the roster's keywords", || {
        keywords() == json!(["Emma", "Lee", "Mario Sarcher"])
    })
    .await;

    // Re-sending an unchanged roster would mutate a live session every poll.
    let before = h.sent().len();
    h.conversation.set_participant_names(&names);
    h.settle().await;
    assert_eq!(h.sent().len(), before);
    transcript_log::set_full_for_test(None);
    set_transcription_model_for_test(None);
    h.conversation.stop();
}

#[tokio::test]
async fn knows_from_the_start_the_others_it_was_given() {
    transcript_log::set_full_for_test(Some(true));
    set_transcription_model_for_test(Some("gpt-live-transcribe"));
    let h = harness_with(MEETING_SAMPLE_RATE, |o| {
        o.group = group(&["Susan", "Jordan"]);
    })
    .await;
    assert_eq!(
        h.of_type("session.update")[0]["session"]["audio"]["input"]["transcription"]["keywords"],
        json!(["Emma", "Jordan", "Susan"])
    );
    assert_eq!(h.conversation.roster(), vec!["Jordan", "Susan"]);
    // The instructions name them, so the model gets no note.
    assert!(h.of_type("conversation.item.create").is_empty());
    transcript_log::set_full_for_test(None);
    set_transcription_model_for_test(None);
    h.conversation.stop();
}

#[tokio::test]
async fn follows_the_others_of_a_groups_call() {
    transcript_log::set_full_for_test(Some(true));
    set_transcription_model_for_test(Some("gpt-live-transcribe"));
    let h = harness_with(MEETING_SAMPLE_RATE, |o| {
        o.group = group(&[]);
    })
    .await;
    let names = ["Susan".to_string(), "Jordan".to_string()];
    h.conversation.set_others(&names, "Joined this call.");
    eventually("the note", || {
        !h.of_type("conversation.item.create").is_empty()
    })
    .await;
    let note = &h.of_type("conversation.item.create")[0];
    assert_eq!(note["item"]["content"][0]["text"], "Joined this call.");
    let keywords = h.of_type("session.update").pop().unwrap();
    assert_eq!(
        keywords["session"]["audio"]["input"]["transcription"]["keywords"],
        json!(["Emma", "Jordan", "Susan"])
    );
    assert_eq!(h.conversation.roster(), vec!["Jordan", "Susan"]);
    h.conversation.set_others(&[], "Left this call.");
    assert!(h.conversation.roster().is_empty());
    transcript_log::set_full_for_test(None);
    set_transcription_model_for_test(None);
    h.conversation.stop();
}

#[tokio::test]
async fn says_of_each_speaker_on_a_groups_call_whether_they_are_signed_in() {
    let h = harness_with(REALTIME_SAMPLE_RATE, |o| {
        o.group = group(&["Ada", "Ben", "Peter"]);
    })
    .await;
    let mut from = 0;
    let mut previous = None;
    for (item_id, speaker) in [("u1", ada()), ("u2", ben()), ("u3", peter())] {
        h.server
            .emit(json!({ "type": "input_audio_buffer.speech_started", "audio_start_ms": from }));
        h.conversation.set_speaking(vec![speaker]);
        h.conversation.push_audio(&vec![0u8; 48_000]);
        from += 1_000;
        h.speech_stopped(item_id, from);
        h.commit_after(previous, item_id);
        previous = Some(item_id);
        h.settle().await;
        h.conversation.set_speaking(Vec::new());
    }
    let notes: Vec<Value> = h
        .of_type("conversation.item.create")
        .iter()
        .map(|f| f["item"]["content"][0]["text"].clone())
        .collect();
    assert_eq!(
        notes,
        [
            "Speaking now: \"Ada\", a person who is signed in.",
            "Speaking now: \"Ben\", a person who is not signed in.",
            "Speaking now: \"Peter\", another agent.",
        ]
    );
    h.conversation.stop();
}

#[tokio::test]
async fn names_someone_who_is_not_signed_in_for_the_shortest_word() {
    let h = harness_with(REALTIME_SAMPLE_RATE, |o| o.group = group(&["Ada", "Ben"])).await;
    let mut told = Vec::new();
    for (item_id, short, long) in [("u1", ben(), ada()), ("u2", ada(), ben())] {
        // 100 ms of one, too little for an utterance of its own, then a second of the other.
        h.conversation.set_speaking(vec![short]);
        h.conversation.push_audio(&vec![0u8; 4_800]);
        h.conversation.set_speaking(vec![long]);
        h.conversation.push_audio(&vec![0u8; 48_000]);
        h.conversation.set_speaking(Vec::new());
        h.commit_after(None, item_id);
        h.settle().await;
        let notes = h.of_type("conversation.item.create");
        let note = notes.last().unwrap()["item"]["content"][0]["text"].clone();
        told.push(note.as_str().unwrap().to_string());
    }
    let signed_in = "\"Ada\", a person who is signed in";
    let not = "\"Ben\", a person who is not signed in";
    assert_eq!(
        told,
        [
            format!("Speaking now: {not}, and {signed_in}."),
            format!("Speaking now: {not}."),
        ]
    );
    h.conversation.stop();
}

#[tokio::test]
async fn names_nobody_for_an_utterance_nobody_can_be_heard_in() {
    let h = harness_with(REALTIME_SAMPLE_RATE, |o| o.group = group(&["Ada", "Ben"])).await;
    // "Hmm", and a quiet "yes" right after it that the call server names nobody for.
    h.conversation.set_speaking(vec![ada()]);
    h.conversation.push_audio(&[0u8; 24_000]);
    h.conversation.set_speaking(Vec::new());
    h.commit_after(None, "u1");
    h.settle().await;
    h.conversation.push_audio(&[0u8; 24_000]);
    h.commit_after(Some("u1"), "u2");
    h.settle().await;
    let notes: Vec<Value> = h
        .of_type("conversation.item.create")
        .iter()
        .map(|f| f["item"]["content"][0]["text"].clone())
        .collect();
    assert_eq!(
        notes,
        [
            "Speaking now: \"Ada\", a person who is signed in.",
            "Speaking now: someone you were not told of.",
        ]
    );
    h.conversation.stop();
}

#[tokio::test]
async fn sends_no_transcriber_config_at_all_when_nothing_will_read_it() {
    transcript_log::set_full_for_test(Some(false));
    let h = harness().await;
    h.conversation
        .set_participant_names(&["Emma".into(), "Mario Sarcher".into()]);
    h.settle().await;
    assert!(
        !serde_json::to_string(&h.of_type("session.update"))
            .unwrap()
            .contains("transcription")
    );
    transcript_log::set_full_for_test(None);
    h.conversation.stop();
}

#[tokio::test]
async fn tells_the_model_who_is_in_the_room_either_way() {
    let h = harness().await;
    h.conversation
        .set_participant_names(&["Emma".into(), "Mario Sarcher".into(), "Lee".into()]);
    h.settle().await;
    let context = h.of_type("conversation.item.create");
    assert_eq!(
        context[0]["item"]["content"][0]["text"],
        "The people in the call with you are now: Lee, Mario Sarcher. The audio is still one mixed channel, so you cannot hear which of them is speaking — call `meeting_speaker` when you need to know who you are answering or who just spoke. Never guess at a name."
    );
    assert_eq!(h.conversation.roster(), vec!["Lee", "Mario Sarcher"]);
    h.conversation.stop();
}

#[tokio::test]
async fn ignores_a_reordering_of_the_same_people() {
    let h = harness().await;
    h.conversation
        .set_participant_names(&["Emma".into(), "Mario Sarcher".into(), "Lee".into()]);
    h.settle().await;
    let before = h.sent().len();
    h.conversation
        .set_participant_names(&["Lee".into(), "Emma".into(), "Mario Sarcher".into()]);
    h.settle().await;
    assert_eq!(h.sent().len(), before);
    h.conversation.stop();
}

#[tokio::test]
async fn does_not_tell_the_model_it_is_alone_when_the_scrape_found_only_itself() {
    let h = harness().await;
    h.conversation.set_participant_names(&["Emma".into()]);
    h.settle().await;
    assert!(h.of_type("conversation.item.create").is_empty());
    h.conversation.stop();
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn asks_about_the_utterance_that_just_closed_and_answers_when_told_to() {
    let h = harness().await;
    h.commit("item-1");
    h.settle().await;
    let probe = h.probes().pop().unwrap();
    assert_eq!(probe["response"]["conversation"], "none");
    let referenced: Vec<String> = probe["response"]["input"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(referenced.last().map(String::as_str), Some("item-1"));
    assert!(referenced.len() <= 12);
    assert!(h.spoken_requests().is_empty());

    h.answer_gate("YES").await;
    assert_eq!(h.spoken_requests().len(), 1);
    h.conversation.stop();
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn stays_quiet_when_the_utterance_was_not_for_the_agent() {
    let h = harness().await;
    h.commit("item-2");
    h.settle().await;
    h.answer_gate("NO").await;
    assert!(h.spoken_requests().is_empty());
    let stats = h.conversation.statistics();
    assert_eq!((stats.gate_calls, stats.gate_failed), (1, 0));
    h.conversation.stop();
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn answers_an_utterance_once_even_if_the_turn_closes_twice() {
    let h = harness().await;
    h.commit("item-3");
    h.settle().await;
    h.answer_gate("YES").await;
    let probes = h.probes().len();
    h.commit("item-3");
    h.settle().await;
    assert_eq!(h.spoken_requests().len(), 1);
    assert_eq!(h.probes().len(), probes);
    h.conversation.stop();
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn drops_a_verdict_once_a_later_utterance_has_closed() {
    let h = harness().await;
    h.commit("item-first");
    h.settle().await;
    let first = h.probes()[0].clone();
    h.commit("item-second");
    h.settle().await;
    // Answer the first probe only.
    h.server.emit(json!({ "type": "response.created", "response": { "id": "r-1", "metadata": first["response"]["metadata"] } }));
    h.server.emit(json!({ "type": "response.done", "response": { "id": "r-1", "status": "completed", "output": [{ "content": [{ "text": "YES" }] }] } }));
    eventually("the superseded verdict", || {
        h.conversation.statistics().gate_superseded == 1
    })
    .await;
    h.settle().await;
    assert!(h.spoken_requests().is_empty());
    h.conversation.stop();
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn does_not_let_a_duplicated_commit_rewind_the_supersession_guard() {
    let h = harness().await;
    h.commit("item-a");
    h.settle().await;
    let first = h.probes()[0].clone();
    h.commit("item-b");
    h.settle().await;
    h.commit("item-a");
    h.settle().await;
    h.server.emit(json!({ "type": "response.created", "response": { "id": "r-a", "metadata": first["response"]["metadata"] } }));
    h.server.emit(json!({ "type": "response.done", "response": { "id": "r-a", "status": "completed", "output": [{ "content": [{ "text": "YES" }] }] } }));
    eventually("the superseded verdict", || {
        h.conversation.statistics().gate_superseded == 1
    })
    .await;
    h.settle().await;
    assert!(h.spoken_requests().is_empty());
    h.conversation.stop();
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn counts_a_verdict_that_never_came_so_a_deaf_agent_is_visible() {
    let h = harness().await;
    h.commit("item-4");
    h.settle().await;
    h.server.drop_from_server();
    h.settle().await;
    assert!(h.spoken_requests().is_empty());
    let stats = h.conversation.statistics();
    assert_eq!((stats.gate_calls, stats.gate_failed), (1, 1));
}

#[tokio::test]
async fn reports_the_human_the_platform_named() {
    let h = harness().await;
    h.conversation
        .set_current_speaker(Some(reading("Mario Sarcher")));
    assert_eq!(
        h.conversation.current_speaker().map(|r| r.who),
        Some(SpeakerDetails::Person {
            name: "Mario Sarcher".into()
        })
    );
    h.conversation.stop();
}

#[tokio::test]
async fn reports_nobody_while_the_agent_itself_is_the_one_being_captioned() {
    let h = harness().await;
    h.conversation
        .set_current_speaker(Some(reading("Mario Sarcher")));
    h.conversation.set_current_speaker(Some(SpeakerReading {
        id: "devices/9".into(),
        is_self: true,
        who: SpeakerDetails::Person {
            name: "Iris".into(),
        },
    }));
    assert_eq!(h.conversation.current_speaker(), None);
    h.conversation.stop();
}

#[tokio::test]
async fn keeps_the_last_speaker_when_a_read_comes_back_empty() {
    let h = harness().await;
    h.conversation
        .set_current_speaker(Some(reading("Emma Lee")));
    h.conversation.set_current_speaker(None);
    assert!(h.conversation.current_speaker().is_some());
    h.conversation.stop();
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn counts_how_often_a_closed_utterance_had_a_speaker_attached() {
    let h = harness().await;
    h.conversation
        .set_current_speaker(Some(reading("Emma Lee")));
    h.commit("item-40");
    h.settle().await;
    let stats = h.conversation.statistics();
    assert_eq!(
        (stats.attributed_utterances, stats.unattributed_utterances),
        (1, 0)
    );
    h.conversation.stop();
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn counts_an_unattributed_utterance_when_the_platform_said_nothing() {
    let h = harness().await;
    h.commit("item-41");
    h.settle().await;
    let stats = h.conversation.statistics();
    assert_eq!(
        (stats.attributed_utterances, stats.unattributed_utterances),
        (0, 1)
    );
    h.conversation.stop();
}

fn appended_lengths(h: &Harness) -> Vec<usize> {
    h.of_type("input_audio_buffer.append")
        .iter()
        .map(|f| crate::support::js::decode_base64_lenient(f["audio"].as_str().unwrap()).len())
        .collect()
}

#[tokio::test]
async fn halves_the_rate_of_what_the_caller_pushes() {
    let h = harness().await;
    h.conversation.push_audio(&[0u8; 960]);
    eventually("the appended audio", || !appended_lengths(&h).is_empty()).await;
    assert_eq!(appended_lengths(&h), vec![480]);
    h.conversation.stop();
}

#[tokio::test]
async fn sends_what_the_caller_pushes_untouched_when_the_transport_speaks_24khz() {
    let h = harness_with(REALTIME_SAMPLE_RATE, |_| {}).await;
    h.conversation.push_audio(&[0u8; 480]);
    eventually("the appended audio", || !appended_lengths(&h).is_empty()).await;
    assert_eq!(appended_lengths(&h), vec![480]);
    h.conversation.stop();
}

#[tokio::test]
async fn refuses_a_rate_it_has_no_converter_for() {
    let endpoint = Some(RealtimeEndpoint {
        url: "ws://127.0.0.1:1".into(),
        ..Default::default()
    });
    let err = VoiceConversation::new(options(16_000), endpoint)
        .err()
        .unwrap();
    assert!(err.to_string().contains("16000"));
}

#[tokio::test]
async fn sends_nothing_after_the_conversation_stops() {
    let h = harness().await;
    h.conversation.stop();
    h.settle().await;
    h.conversation.push_audio(&[0u8; 960]);
    h.settle().await;
    assert!(appended_lengths(&h).is_empty());
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn declares_what_a_load_tools_call_loaded_before_it_sends_the_calls_output() {
    let declaration = |name: &str| RealtimeFunctionTool {
        name: name.into(),
        description: name.into(),
        parameters: json!({}),
    };
    let current = Arc::new(Mutex::new(Arc::new(vec![declaration("load_tools")])));
    let read = current.clone();
    let write = current.clone();
    let tools = PreparedTools {
        declarations: Arc::new(move || read.lock().clone()),
        count: 2,
        catalog: Some("# Tool Catalog\n- gh__create_issue".into()),
        execute: Arc::new(move |_name: String, _args: String, _channel| {
            *write.lock() = Arc::new(vec![
                declaration("gh__create_issue"),
                declaration("load_tools"),
            ]);
            async { ToolRun::succeeded("Loaded gh__create_issue.".to_string()) }.boxed()
        }),
    };
    let h = harness_with(MEETING_SAMPLE_RATE, |o| o.tools = tools).await;
    h.server.emit(json!({
        "type": "response.function_call_arguments.done",
        "call_id": "call-1",
        "name": "load_tools",
        "arguments": "{\"names\":[\"gh__create_issue\"]}",
    }));
    eventually("the call's output", || {
        h.sent().iter().any(|f| {
            f["type"] == "conversation.item.create" && f["item"]["type"] == "function_call_output"
        })
    })
    .await;
    let sent = h.sent();
    let update = sent
        .iter()
        .position(|f| {
            f["type"] == "session.update"
                && f["session"]["tools"].as_array().map(Vec::len) == Some(2)
        })
        .expect("the loaded tool was declared");
    let output = sent
        .iter()
        .position(|f| {
            f["type"] == "conversation.item.create" && f["item"]["type"] == "function_call_output"
        })
        .expect("the output was sent");
    assert!(output > update);
    let names: Vec<&str> = sent[update]["session"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, vec!["gh__create_issue", "load_tools"]);
    h.conversation.stop();
}

#[tokio::test]
async fn closes_without_reporting_a_lost_session_and_answers_nothing_after() {
    let h = harness_with(MEETING_SAMPLE_RATE, |o| {
        o.response_mode = ResponseMode::Open
    })
    .await;
    h.conversation.stop();
    h.settle().await;
    assert!(h.lost.lock().is_empty());
    h.commit("item-late");
    h.settle().await;
    assert!(h.spoken_requests().is_empty());
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn runs_a_tool_inside_the_sessions_spend_context() {
    use crate::lib::spend_context::{
        SpendContext, SpendSource, SpendSourceKind, current_spend_context,
    };

    let seen: Arc<Mutex<Option<Option<SpendContext>>>> = Arc::default();
    let record = seen.clone();
    let tools = PreparedTools {
        declarations: Arc::new(|| {
            Arc::new(vec![RealtimeFunctionTool {
                name: "code".into(),
                description: "code".into(),
                parameters: json!({}),
            }])
        }),
        count: 1,
        catalog: None,
        execute: Arc::new(move |_name: String, _args: String, _channel| {
            let record = record.clone();
            async move {
                *record.lock() = Some(current_spend_context());
                ToolRun::succeeded("done".to_string())
            }
            .boxed()
        }),
    };
    let h = harness_with(MEETING_SAMPLE_RATE, |o| {
        o.tools = tools;
        o.spend = RealtimeSpend {
            purpose: RealtimePurpose::Meeting,
            request_id: "call-7".into(),
            thread_id: Some("thread-7".into()),
        };
    })
    .await;
    h.server.emit(json!({
        "type": "response.function_call_arguments.done",
        "call_id": "c1",
        "name": "code",
        "arguments": "{}",
    }));
    eventually("the tool ran", || seen.lock().is_some()).await;
    assert_eq!(
        seen.lock().clone().unwrap(),
        Some(SpendContext {
            request_id: "call-7".into(),
            thread_id: Some("thread-7".into()),
            source: Some(SpendSource::of(SpendSourceKind::Meeting)),
        })
    );
}

/// What a transcript was told, in order, captions left out.
#[derive(Default)]
struct Told(Mutex<Vec<String>>);

impl VoiceTranscript for Told {
    fn listening(&self, _by: Option<&Participant>, _text: &str) {}
    fn speaking(&self, _text: &str, _heard: usize) {}
    fn heard(&self, by: Option<&Participant>, text: &str) {
        let by = by.map(|by| format!("{}: ", by.name)).unwrap_or_default();
        self.0.lock().push(format!("heard {by}{text}"));
    }
    fn tool_started(&self) {
        self.0.lock().push("tool".into());
    }
    fn said(&self, text: &str) {
        self.0.lock().push(format!("said {text}"));
    }
    fn told(&self, mark: u64) {
        self.0.lock().push(format!("told {mark}"));
    }
}

#[tokio::test]
async fn tells_the_transcript_who_said_each_utterance() {
    let told = Arc::new(Told::default());
    let transcript: Arc<dyn VoiceTranscript> = told.clone();
    let h = harness_with(REALTIME_SAMPLE_RATE, |o| {
        o.transcript = Some(transcript);
        o.group = group(&["Ada", "Peter"]);
    })
    .await;
    // One second each: Ada, Peter, nobody, Ada.
    for speaking in [vec![ada()], vec![peter()], vec![], vec![ada()]] {
        h.conversation.set_speaking(speaking);
        h.conversation.push_audio(&[0u8; 48_000]);
    }
    for (item_id, from, to, text) in [
        ("u1", 100, Some(900), "Is it done?"),
        ("u2", 950, Some(2_500), "Yes."),
        // Cut by the hang-up, so the detector never says where it ends.
        ("u3", 3_100, None, "Bye."),
    ] {
        h.server
            .emit(json!({ "type": "input_audio_buffer.speech_started", "audio_start_ms": from }));
        if let Some(to) = to {
            h.speech_stopped(item_id, to);
        }
        h.commit(item_id);
        h.transcribe(item_id, text);
        if item_id == "u2" {
            // The runtime closed this one as well, in the silence after it.
            h.server.emit(json!({
                "type": "error",
                "error": { "code": "input_audio_buffer_commit_empty", "message": "buffer too small" },
            }));
        }
    }
    h.settle().await;
    assert_eq!(
        *told.0.lock(),
        [
            "heard Ada: Is it done?",
            "heard Peter: Yes.",
            "heard Ada: Bye."
        ]
    );
    h.conversation.stop();
}

#[tokio::test]
async fn gives_whoever_starts_to_speak_an_utterance_of_their_own() {
    let told = Arc::new(Told::default());
    let transcript: Arc<dyn VoiceTranscript> = told.clone();
    let h = harness_with(REALTIME_SAMPLE_RATE, |o| {
        o.transcript = Some(transcript);
        o.group = group(&["Ada", "Peter"]);
    })
    .await;
    let before = h.sent().len();
    for (speaking, ms) in [
        (vec![ada()], 1_000),
        // Peter starts before Ada has finished.
        (vec![ada(), peter()], 400),
        (vec![peter()], 1_000),
        // A sound at Ada's end, too short for a word.
        (vec![ada()], 100),
        (vec![peter()], 1_000),
        (vec![ada()], 1_000),
    ] {
        h.conversation.set_speaking(speaking);
        h.conversation.push_audio(&vec![0u8; 48 * ms]);
    }
    h.settle().await;
    let frames: Vec<String> = h.sent()[before..]
        .iter()
        .map(|f| f["type"].as_str().unwrap())
        .map(|kind| kind.replace("input_audio_buffer.", ""))
        .collect();
    let expected = [
        &["append"][..],
        &["commit", "append", "append"],
        &["commit", "append", "append"],
        &["commit", "append"],
    ];
    assert_eq!(frames, expected.concat());

    // What the server makes of it, as one speech. The turn detector closes the second one
    // itself, right before the runtime does.
    h.server
        .emit(json!({ "type": "input_audio_buffer.speech_started", "audio_start_ms": 0 }));
    h.commit_after(None, "u1");
    h.speech_stopped("u2", 2_380);
    h.commit_after(Some("u1"), "u2");
    h.server.emit(json!({
        "type": "error",
        "error": { "code": "input_audio_buffer_commit_empty", "message": "buffer too small" },
    }));
    h.commit_after(Some("u2"), "u3");
    h.speech_stopped("u4", 4_450);
    h.commit_after(Some("u3"), "u4");
    for (item_id, text) in [
        ("u1", "Is it done?"),
        ("u2", "Yes, since this morning."),
        ("u3", "Shall I send it?"),
        ("u4", "Please do."),
    ] {
        h.transcribe(item_id, text);
    }
    h.settle().await;
    assert_eq!(
        *told.0.lock(),
        [
            "heard Ada: Is it done?",
            "heard Peter: Yes, since this morning.",
            "heard Peter: Shall I send it?",
            "heard Ada: Please do.",
        ]
    );
    h.conversation.stop();
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn puts_who_speaks_in_front_of_each_utterance_before_it_asks_about_it() {
    let h = harness_with(REALTIME_SAMPLE_RATE, |o| o.group = group(&["Ada", "Peter"])).await;
    let before = h.sent().len();
    let mut from = 0;
    let mut previous = None;
    for (item_id, speaking) in [
        ("u1", &[(vec![ada()], 1_000)][..]),
        // Each of them long enough to be named.
        ("u2", &[(vec![ada(), peter()], 400), (vec![peter()], 1_000)]),
        ("u3", &[(vec![ada()], 100), (vec![peter()], 1_000)]),
    ] {
        h.server
            .emit(json!({ "type": "input_audio_buffer.speech_started", "audio_start_ms": from }));
        for (speaking, ms) in speaking {
            h.conversation.set_speaking(speaking.clone());
            h.conversation.push_audio(&vec![0u8; 48 * ms]);
            from += *ms as i64;
        }
        h.speech_stopped(item_id, from);
        h.commit_after(previous, item_id);
        previous = Some(item_id);
        h.settle().await;
        h.conversation.set_speaking(Vec::new());
    }
    let asked: Vec<Value> = h.sent()[before..]
        .iter()
        .filter(|f| {
            !f["type"]
                .as_str()
                .unwrap()
                .starts_with("input_audio_buffer")
        })
        .cloned()
        .collect();
    let notes = [
        ("root", "Speaking now: \"Ada\", a person who is signed in."),
        (
            "u1",
            "Speaking now: \"Ada\", a person who is signed in, and \"Peter\", another agent.",
        ),
        ("u2", "Speaking now: \"Peter\", another agent."),
    ];
    assert_eq!(asked.len(), 6);
    for (pair, (after, text)) in asked.chunks(2).zip(notes) {
        let (note, gate) = (&pair[0], &pair[1]);
        assert_eq!(note["type"], "conversation.item.create");
        assert_eq!(note["previous_item_id"], after);
        assert_eq!(note["item"]["content"][0]["text"], text);
        assert_eq!(gate["type"], "response.create");
    }
    h.conversation.stop();
}

#[tokio::test]
async fn closes_an_utterance_the_turn_detector_leaves_open() {
    let h = harness_with(REALTIME_SAMPLE_RATE, |o| o.group = group(&["Ada", "Peter"])).await;
    let say = |speaking: Vec<Arc<Participant>>, seconds: usize| {
        h.conversation.set_speaking(speaking);
        for _ in 0..seconds * 50 {
            h.conversation.push_audio(&[0u8; 960]);
        }
    };
    let commits = || h.of_type("input_audio_buffer.commit").len();
    h.server
        .emit(json!({ "type": "input_audio_buffer.speech_started", "audio_start_ms": 0 }));
    h.settle().await;
    say(vec![ada()], 1);
    say(Vec::new(), 4);
    h.settle().await;
    assert_eq!(commits(), 0);
    say(Vec::new(), 30);
    h.settle().await;
    assert_eq!(commits(), 1);

    // One the detector closes in time.
    h.commit_after(None, "u1");
    say(vec![peter()], 1);
    h.speech_stopped("u2", 36_000);
    h.commit_after(Some("u1"), "u2");
    h.settle().await;
    say(Vec::new(), 30);
    h.settle().await;
    assert_eq!(commits(), 1);
    h.conversation.stop();
}

/// A sink that counts the bytes it is given.
#[derive(Default)]
struct Played(Mutex<usize>);

impl PlaybackSink for Played {
    fn write(&self, chunk: Bytes) -> anyhow::Result<()> {
        *self.0.lock() += chunk.len();
        Ok(())
    }
}

/// A group's call that has asked for an answer, and what it plays.
async fn answering_a_group(
    change: impl FnOnce(&mut VoiceSessionOptions),
) -> (Harness, Arc<Played>) {
    let played = Arc::new(Played::default());
    let sink = played.clone();
    let h = harness_with(REALTIME_SAMPLE_RATE, |o| {
        o.group = group(&["Ada", "Peter"]);
        o.sink = sink;
        change(o);
    })
    .await;
    h.conversation.speak_now();
    h.settle().await;
    assert_eq!(h.spoken_requests().len(), 1);
    (h, played)
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn gives_an_answer_up_for_somebodys_words_and_answers_when_their_utterance_closes() {
    for speaker in [peter(), ada(), Participant::unknown()] {
        let (h, played) = answering_a_group(|_| {}).await;
        h.speech_started(0);
        h.settle().await;
        h.hear(&[speaker], 1_000);
        h.answer_arrives("r-1", "a-1").await;
        assert_eq!(h.of_type("response.cancel").len(), 1);
        let cut = h.of_type("conversation.item.truncate");
        assert_eq!((cut.len(), &cut[0]["audio_end_ms"]), (1, &json!(0)));

        // The agent owes the answer, so the model is not asked whether it was addressed.
        h.hear(&[], 600);
        h.settle().await;
        assert_eq!(h.spoken_requests().len(), 1);
        h.speech_stopped("u1", 1_000);
        h.commit_after(None, "u1");
        h.settle().await;
        h.hear(&[], 20);
        h.settle().await;
        assert_eq!((h.spoken_requests().len(), h.probes().len()), (2, 0));
        assert_eq!(*played.0.lock(), 0);
        h.answer_arrives("r-2", "a-2").await;
        assert!(*played.0.lock() > 0);

        // It owes one answer, not two.
        h.commit_after(Some("u1"), "u2");
        h.settle().await;
        assert_eq!((h.spoken_requests().len(), h.probes().len()), (2, 1));
        h.conversation.stop();
    }
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn asks_again_once_when_people_talk_over_each_other() {
    let (h, played) = answering_a_group(|_| {}).await;
    let requests = || (h.spoken_requests().len(), h.probes().len());
    let mut previous = None;
    for (item_id, from) in [("u1", 0), ("u2", 1_000), ("u3", 2_000)] {
        h.speech_started(from);
        h.settle().await;
        h.hear(&[peter(), ada()], 1_000);
        if item_id == "u1" {
            h.answer_arrives("r-1", "a-1").await;
        }
        h.speech_stopped(item_id, from + 1_000);
        h.commit_after(previous, item_id);
        previous = Some(item_id);
        h.settle().await;
        assert_eq!(requests(), (1, 0));
    }
    h.hear(&[], 480);
    h.settle().await;
    assert_eq!(requests(), (1, 0));
    h.hear(&[], 3_000);
    h.settle().await;
    assert_eq!(requests(), (2, 0));
    assert_eq!(*played.0.lock(), 0);
    h.conversation.stop();
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn asks_again_after_a_secure_sign_in_and_not_after_a_stop() {
    for stops in [false, true] {
        let (h, _) = answering_a_group(|_| {}).await;
        h.speech_started(0);
        h.settle().await;
        h.hear(&[peter()], 1_000);
        h.answer_arrives("r-1", "a-1").await;
        h.speech_stopped("u1", 1_000);
        if stops {
            h.conversation.stop_speaking();
        } else {
            INFERENCE_GATE.hold();
        }
        h.commit_after(None, "u1");
        h.settle().await;
        h.hear(&[], 1_000);
        INFERENCE_GATE.free();
        h.settle().await;
        // After a stop, the model is asked again whether an utterance is for the agent.
        let probes = usize::from(stops);
        assert_eq!((h.spoken_requests().len(), h.probes().len()), (1, probes));
        h.hear(&[], 1_000);
        h.settle().await;
        let asked = if stops { 1 } else { 2 };
        assert_eq!(
            (h.spoken_requests().len(), h.probes().len()),
            (asked, probes)
        );
        h.conversation.stop();
    }
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn a_breath_in_a_new_speech_does_not_undo_the_pause_for_it() {
    let (h, _) = answering_a_group(|_| {}).await;
    h.speech_started(0);
    h.settle().await;
    h.hear(&[ada()], 100);
    h.hear(&[], 500);
    h.answer_arrives("r-1", "a-1").await;
    // The turn detector closes the short sound, and hears the next speech start itself.
    h.speech_stopped("u1", 100);
    h.commit_after(None, "u1");
    h.speech_started(600);
    h.settle().await;
    h.hear(&[ada()], 60);
    h.hear(&[], 20);
    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    assert_eq!(h.conversation.statistics().interruptions, 1);
    h.conversation.stop();
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn interrupts_an_answer_that_started_in_an_open_speech() {
    let (h, played) = answering_a_group(|_| {}).await;
    // The turn detector takes a short sound for speech, and does not say that it ends.
    h.speech_started(0);
    h.settle().await;
    h.hear(&[ada()], 100);
    h.hear(&[], 500);
    h.answer_arrives("r-1", "a-1").await;
    assert!(*played.0.lock() > 0);

    // Another short sound, and then words.
    let grace = std::time::Duration::from_millis(600);
    h.hear(&[ada()], 60);
    h.hear(&[], 20);
    tokio::time::sleep(grace).await;
    assert_eq!(h.conversation.statistics().interruptions, 0);
    h.hear(&[ada()], 60);
    tokio::time::sleep(grace).await;
    assert_eq!(h.conversation.statistics().interruptions, 1);
    h.conversation.stop();
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn does_not_start_an_answer_in_a_pause_between_two_sentences() {
    // The answer arrives in the pause.
    let (h, played) = answering_a_group(|_| {}).await;
    h.speech_started(0);
    h.settle().await;
    h.hear(&[peter()], 1_000);
    h.hear(&[], 300);
    h.answer_arrives("r-1", "a-1").await;
    h.hear(&[peter()], 1_000);
    assert_eq!(*played.0.lock(), 0);
    assert_eq!(h.conversation.statistics().interruptions, 1);
    h.conversation.stop();

    // The answer arrives before it, with the first sound, ahead of the turn detector.
    let (h, played) = answering_a_group(|_| {}).await;
    h.hear(&[peter()], 100);
    h.answer_arrives("r-1", "a-1").await;
    h.hear(&[], 300);
    h.hear(&[peter()], 100);
    assert_eq!(h.conversation.statistics().interruptions, 0);
    h.speech_started(400);
    h.settle().await;
    h.hear(&[peter()], 1_000);
    assert_eq!(*played.0.lock(), 0);
    assert_eq!(h.conversation.statistics().interruptions, 1);
    h.conversation.stop();
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn plays_an_answer_that_waited_for_a_short_sound() {
    let (h, played) = answering_a_group(|_| {}).await;
    h.hear(&[ada()], 100);
    h.answer_arrives("r-1", "a-1").await;
    // What the turn detector makes of the sound does not end the wait.
    h.speech_started(0);
    h.speech_stopped("u1", 100);
    h.settle().await;
    h.hear(&[], 480);
    // Longer than somebody has to talk over an answer to interrupt it.
    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    assert_eq!(*played.0.lock(), 0);
    h.hear(&[], 40);
    assert!(*played.0.lock() > 0);
    assert_eq!(h.conversation.statistics().interruptions, 0);
    h.conversation.stop();
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn does_not_wait_for_ever_for_a_noise() {
    let (h, played) = answering_a_group(|_| {}).await;
    h.hear(&[ada()], 1_000);
    h.answer_arrives("r-1", "a-1").await;
    h.hear(&[ada()], 1_400);
    assert_eq!(*played.0.lock(), 0);
    h.hear(&[ada()], 100);
    assert!(*played.0.lock() > 0);
    h.conversation.stop();

    // Somebody who has just begun is no noise, however long ago the last utterance closed.
    let (h, played) = answering_a_group(|_| {}).await;
    h.hear(&[], 5_000);
    h.hear(&[ada()], 100);
    h.answer_arrives("r-1", "a-1").await;
    h.hear(&[ada()], 1_300);
    assert_eq!(*played.0.lock(), 0);
    h.conversation.stop();

    // Nor to ask again for an answer.
    let (h, _) = answering_a_group(|_| {}).await;
    h.speech_started(0);
    h.settle().await;
    h.hear(&[ada()], 1_000);
    h.answer_arrives("r-1", "a-1").await;
    h.speech_stopped("u1", 1_000);
    h.commit_after(None, "u1");
    h.settle().await;
    h.hear(&[ada()], 1_400);
    h.settle().await;
    assert_eq!(h.spoken_requests().len(), 1);
    h.hear(&[ada()], 100);
    h.settle().await;
    assert_eq!(h.spoken_requests().len(), 2);
    h.conversation.stop();
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn gives_up_the_answer_to_a_tool_call_as_well_and_lets_a_running_tool_ask_for_it() {
    let release = Arc::new(tokio::sync::Notify::new());
    let waits = release.clone();
    let (h, played) = answering_a_group(move |o| {
        o.tools.execute = Arc::new(move |_name: String, _args: String, _channel| {
            let waits = waits.clone();
            async move {
                waits.notified().await;
                ToolRun::succeeded("It is done.".to_string())
            }
            .boxed()
        });
    })
    .await;
    h.server
        .emit(json!({ "type": "response.created", "response": { "id": "r-1" } }));
    h.server.emit(json!({
        "type": "response.function_call_arguments.done",
        "response_id": "r-1",
        "call_id": "c-1",
        "name": "check",
        "arguments": "{}",
    }));
    h.speech_started(0);
    h.settle().await;
    h.hear(&[peter()], 1_000);
    // "Let me check." The tool still runs, so the agent owes nothing.
    h.answer_arrives("r-1", "a-1").await;
    assert_eq!(h.conversation.statistics().interruptions, 1);
    h.commit_after(None, "u1");
    h.settle().await;
    assert_eq!((h.spoken_requests().len(), h.probes().len()), (1, 1));
    h.answer_gate("NO").await;

    release.notify_one();
    eventually("the answer asked for by the tool", || {
        h.spoken_requests().len() == 2
    })
    .await;
    h.speech_started(1_000);
    h.settle().await;
    h.hear(&[peter()], 1_000);
    h.answer_arrives("r-2", "a-2").await;
    assert_eq!(h.conversation.statistics().interruptions, 2);
    h.commit_after(Some("u1"), "u2");
    h.settle().await;
    h.hear(&[], 520);
    h.settle().await;
    assert_eq!((h.spoken_requests().len(), h.probes().len()), (3, 1));
    assert_eq!(*played.0.lock(), 0);
    h.conversation.stop();
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn starts_an_answer_at_once_on_a_call_with_one_person() {
    let (h, played) = answering_a_group(|o| o.group = None).await;
    h.speech_started(0);
    h.settle().await;
    h.hear(&[ada()], 1_000);
    h.answer_arrives("r-1", "a-1").await;
    assert!(*played.0.lock() > 0);
    h.conversation.stop();
}

#[tokio::test]
async fn takes_no_silence_for_the_last_words_of_a_groups_call() {
    let told = Arc::new(Told::default());
    let transcript: Arc<dyn VoiceTranscript> = told.clone();
    let h = harness_with(REALTIME_SAMPLE_RATE, |o| {
        o.transcript = Some(transcript);
        o.group = group(&["Ada", "Peter"]);
    })
    .await;
    h.server
        .emit(json!({ "type": "input_audio_buffer.speech_started", "audio_start_ms": 0 }));
    h.settle().await;
    h.conversation.set_speaking(vec![ada()]);
    h.conversation.push_audio(&[0u8; 48_000]);
    h.conversation.set_speaking(vec![peter()]);
    h.commit_after(None, "u1");
    h.transcribe("u1", "Delete it.");
    h.conversation.set_speaking(Vec::new());
    h.conversation.push_audio(&[0u8; 48_000]);
    h.settle().await;
    // The detector still hears the first speech, which the runtime closed when Peter joined.
    h.conversation.hang_up().await;
    assert_eq!(h.of_type("input_audio_buffer.commit").len(), 1);
    assert_eq!(*told.0.lock(), ["heard Ada: Delete it."]);
}

#[tokio::test]
async fn names_nobody_on_a_call_with_one_person() {
    let h = harness().await;
    h.conversation.push_audio(&[0u8; 48_000]);
    h.commit_after(None, "u1");
    h.settle().await;
    assert!(h.of_type("conversation.item.create").is_empty());
    h.conversation.stop();
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn does_not_count_a_response_asked_for_before_a_message_as_its_answer() {
    let told = Arc::new(Told::default());
    let transcript: Arc<dyn VoiceTranscript> = told.clone();
    let h = harness_with(MEETING_SAMPLE_RATE, |o| {
        o.response_mode = ResponseMode::Open;
        o.transcript = Some(transcript);
    })
    .await;
    h.commit("u1");
    h.server.emit(json!({
        "type": "conversation.item.input_audio_transcription.completed",
        "item_id": "u1",
        "transcript": "What time is it?",
    }));
    h.settle().await;
    // The answer to the question is asked for; a message arrives before it starts.
    h.conversation.told(1);
    h.server.emit(json!({
        "type": "response.output_audio_transcript.delta",
        "item_id": "a1",
        "response_id": "r-1",
        "delta": "It is two.",
    }));
    h.server.emit(json!({
        "type": "response.done",
        "response": { "id": "r-1", "status": "completed", "output": [] },
    }));
    h.settle().await;
    assert_eq!(
        *told.0.lock(),
        ["heard What time is it?", "said It is two.", "told 1"]
    );
    h.conversation.stop();
}

#[tokio::test]
async fn counts_the_response_to_a_typed_message_as_its_answer() {
    let told = Arc::new(Told::default());
    let transcript: Arc<dyn VoiceTranscript> = told.clone();
    let h = harness_with(MEETING_SAMPLE_RATE, |o| {
        o.response_mode = ResponseMode::Open;
        o.transcript = Some(transcript);
    })
    .await;
    assert!(h.conversation.ask(&["What is next?".to_string()], Some(1)));
    h.server.emit(json!({
        "type": "response.output_audio_transcript.delta",
        "item_id": "a1",
        "response_id": "r-1",
        "delta": "The review.",
    }));
    h.server.emit(json!({
        "type": "response.done",
        "response": { "id": "r-1", "status": "completed", "output": [] },
    }));
    h.settle().await;
    assert_eq!(*told.0.lock(), ["told 1", "said The review."]);
    h.conversation.stop();
}

#[tokio::test]
async fn refuses_typed_messages_once_the_call_has_ended() {
    let h = harness_with(MEETING_SAMPLE_RATE, |o| {
        o.response_mode = ResponseMode::Open
    })
    .await;
    h.conversation.stop();
    let sent = h.server.sent().len();
    assert!(!h.conversation.ask(&["What is next?".to_string()], None));
    h.settle().await;
    assert_eq!(h.server.sent().len(), sent);
}

#[tokio::test]
async fn transcribes_a_kept_call_and_tells_the_answer_after_the_question() {
    let told = Arc::new(Told::default());
    let transcript: Arc<dyn VoiceTranscript> = told.clone();
    let h = harness_with(MEETING_SAMPLE_RATE, |o| {
        o.response_mode = ResponseMode::Open;
        o.transcript = Some(transcript);
    })
    .await;
    let opening = h.of_type("session.update");
    assert!(
        !opening[0]["session"]["audio"]["input"]["transcription"].is_null(),
        "a kept call asks for transcription"
    );
    h.commit("u1");
    h.server.emit(json!({
        "type": "response.output_audio_transcript.delta",
        "item_id": "a1",
        "response_id": "r-1",
        "delta": "It is two.",
    }));
    h.server.emit(json!({
        "type": "response.done",
        "response": { "id": "r-1", "status": "completed", "output": [] },
    }));
    h.settle().await;
    // The answer waits for the question's words.
    assert!(told.0.lock().is_empty());
    h.server.emit(json!({
        "type": "conversation.item.input_audio_transcription.completed",
        "item_id": "u1",
        "transcript": "What time is it?",
    }));
    h.settle().await;
    assert_eq!(
        *told.0.lock(),
        ["heard What time is it?", "said It is two."]
    );
    h.conversation.stop();
}

#[tokio::test]
async fn keeps_only_the_heard_words_of_an_answer_cut_by_other_means_than_speech() {
    let told = Arc::new(Told::default());
    let transcript: Arc<dyn VoiceTranscript> = told.clone();
    let h = harness_with(MEETING_SAMPLE_RATE, |o| {
        o.response_mode = ResponseMode::Open;
        o.transcript = Some(transcript);
    })
    .await;
    h.commit("u1");
    h.server.emit(json!({
        "type": "conversation.item.input_audio_transcription.completed",
        "item_id": "u1",
        "transcript": "What time is it?",
    }));
    h.server.emit(json!({
        "type": "response.output_audio.delta",
        "item_id": "a1",
        "response_id": "r-1",
        // Two seconds of audio, about half of which plays before the cut.
        "delta": base64::engine::general_purpose::STANDARD.encode(vec![0u8; 96_000]),
    }));
    h.server.emit(json!({
        "type": "response.output_audio_transcript.delta",
        "item_id": "a1",
        "response_id": "r-1",
        "delta": "It is two o'clock in the afternoon.",
    }));
    h.settle().await;
    tokio::time::sleep(std::time::Duration::from_millis(1_000)).await;
    // A screen recording starting takes the floor before the answer is heard in full.
    h.conversation.stop_speaking();
    h.commit("u2");
    h.server.emit(json!({
        "type": "conversation.item.input_audio_transcription.completed",
        "item_id": "u2",
        "transcript": "Look at my screen.",
    }));
    h.settle().await;
    let told = told.0.lock().clone();
    assert_eq!(
        told.first().map(String::as_str),
        Some("heard What time is it?")
    );
    assert_eq!(
        told.last().map(String::as_str),
        Some("heard Look at my screen.")
    );
    // The answer keeps the words played before the cut, and is not held back for its end.
    assert_eq!(told.len(), 3, "{told:?}");
    let answer = told[1].as_str();
    assert!(answer.starts_with("said It"), "{told:?}");
    assert!("said It is two o'clock in the afternoon.".starts_with(answer));
    assert_ne!(answer, "said It is two o'clock in the afternoon.");
    h.conversation.stop();
}

#[tokio::test]
async fn keeps_the_persons_last_words_transcribed_after_the_hang_up() {
    let told = Arc::new(Told::default());
    let transcript: Arc<dyn VoiceTranscript> = told.clone();
    let h = harness_with(MEETING_SAMPLE_RATE, |o| {
        o.response_mode = ResponseMode::Open;
        o.transcript = Some(transcript);
    })
    .await;
    h.commit("u1");
    h.settle().await;
    let conversation = h.conversation.clone();
    let hanging_up = tokio::spawn(async move { conversation.hang_up().await });
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    h.server.emit(json!({
        "type": "conversation.item.input_audio_transcription.completed",
        "item_id": "u1",
        "transcript": "And the date?",
    }));
    hanging_up.await.unwrap();
    assert_eq!(*told.0.lock(), ["heard And the date?"]);
}

#[tokio::test]
async fn closes_and_keeps_an_utterance_the_turn_detector_had_not_closed_at_the_hang_up() {
    let told = Arc::new(Told::default());
    let transcript: Arc<dyn VoiceTranscript> = told.clone();
    let h = harness_with(MEETING_SAMPLE_RATE, |o| {
        o.response_mode = ResponseMode::Open;
        o.transcript = Some(transcript);
    })
    .await;
    h.server
        .emit(json!({ "type": "input_audio_buffer.speech_started" }));
    h.settle().await;
    let conversation = h.conversation.clone();
    let hanging_up = tokio::spawn(async move { conversation.hang_up().await });
    eventually("the commit", || {
        !h.of_type("input_audio_buffer.commit").is_empty()
    })
    .await;
    // Another request fails meanwhile. The call goes on waiting for the words.
    h.server.emit(json!({
        "type": "error",
        "error": { "type": "invalid_request_error", "message": "Item not found." },
    }));
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    h.commit("u1");
    h.server.emit(json!({
        "type": "conversation.item.input_audio_transcription.completed",
        "item_id": "u1",
        "transcript": "Yes, do that. Bye.",
    }));
    hanging_up.await.unwrap();
    assert_eq!(*told.0.lock(), ["heard Yes, do that. Bye."]);
}

#[tokio::test]
async fn hands_the_computer_back_after_the_answer_not_after_a_tool_call() {
    let finished = Arc::new(Mutex::new(0));
    let counted = finished.clone();
    let h = harness_with(MEETING_SAMPLE_RATE, move |o| {
        o.response_mode = ResponseMode::Open;
        o.on_response_finished = Some(Arc::new(move || {
            let counted = counted.clone();
            Box::new(move || *counted.lock() += 1) as Box<dyn FnOnce() + Send>
        }));
    })
    .await;
    h.server.emit(json!({
        "type": "response.done",
        "response": { "id": "r-1", "status": "completed", "output": [{ "type": "function_call", "call_id": "c-1" }] },
    }));
    h.settle().await;
    assert_eq!(*finished.lock(), 0);
    h.server.emit(json!({
        "type": "response.done",
        "response": { "id": "r-2", "status": "completed", "output": [{ "type": "message" }] },
    }));
    h.settle().await;
    eventually("the answer finished", || *finished.lock() == 1).await;
    h.conversation.stop();
}

#[tokio::test]
async fn hands_the_computer_back_after_a_cancelled_tool_call() {
    let finished = Arc::new(Mutex::new(0));
    let counted = finished.clone();
    let h = harness_with(MEETING_SAMPLE_RATE, move |o| {
        o.response_mode = ResponseMode::Open;
        o.on_response_finished = Some(Arc::new(move || {
            let counted = counted.clone();
            Box::new(move || *counted.lock() += 1) as Box<dyn FnOnce() + Send>
        }));
    })
    .await;
    // A cancelled response ends the chain, so no answer to the call follows it.
    h.server.emit(json!({
        "type": "response.done",
        "response": { "id": "r-1", "status": "cancelled", "output": [{ "type": "function_call", "call_id": "c-1" }] },
    }));
    h.settle().await;
    eventually("the cancelled answer finished", || *finished.lock() == 1).await;
    h.conversation.stop();
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn hands_the_computer_back_when_the_api_refuses_the_answer_to_a_tool_call() {
    let finished = Arc::new(Mutex::new(0));
    let counted = finished.clone();
    let h = harness_with(MEETING_SAMPLE_RATE, move |o| {
        o.response_mode = ResponseMode::Open;
        o.on_response_finished = Some(Arc::new(move || {
            let counted = counted.clone();
            Box::new(move || *counted.lock() += 1) as Box<dyn FnOnce() + Send>
        }));
    })
    .await;
    h.server.emit(json!({
        "type": "response.function_call_arguments.done",
        "call_id": "c-1",
        "name": "computer_move",
        "arguments": "{}",
    }));
    h.server.emit(json!({
        "type": "response.done",
        "response": { "id": "r-1", "status": "completed", "output": [{ "type": "function_call", "call_id": "c-1" }] },
    }));
    eventually("the follow-up request", || {
        h.sent().iter().any(|f| f["type"] == "response.create")
    })
    .await;
    let follow_up = h
        .sent()
        .iter()
        .rev()
        .find(|f| f["type"] == "response.create")
        .and_then(|f| f["event_id"].as_str().map(str::to_string))
        .expect("the follow-up has an event id");
    h.server.emit(json!({
        "type": "error",
        "error": { "type": "server_error", "message": "Something else failed." },
    }));
    h.settle().await;
    assert_eq!(*finished.lock(), 0);
    h.server.emit(json!({
        "type": "error",
        "error": { "type": "server_error", "message": "The server had an error.", "event_id": follow_up },
    }));
    eventually("the computer given back", || *finished.lock() == 1).await;
    h.conversation.stop();
}

#[tokio::test]
async fn hands_the_computer_back_when_someone_talks_over_the_answer_to_a_tool_call() {
    let finished = Arc::new(Mutex::new(0));
    let counted = finished.clone();
    let h = harness_with(MEETING_SAMPLE_RATE, move |o| {
        o.response_mode = ResponseMode::Open;
        o.on_response_finished = Some(Arc::new(move || {
            let counted = counted.clone();
            Box::new(move || *counted.lock() += 1) as Box<dyn FnOnce() + Send>
        }));
    })
    .await;
    h.server.emit(json!({
        "type": "response.done",
        "response": { "id": "r-1", "status": "completed", "output": [{ "type": "function_call", "call_id": "c-1" }] },
    }));
    h.server
        .emit(json!({ "type": "response.created", "response": { "id": "r-2" } }));
    h.server.emit(json!({
        "type": "response.output_audio.delta",
        "response_id": "r-2",
        "item_id": "a-2",
        "delta": base64::engine::general_purpose::STANDARD.encode(vec![0u8; 96_000]),
    }));
    h.settle().await;
    assert_eq!(*finished.lock(), 0);
    h.server
        .emit(json!({ "type": "input_audio_buffer.speech_started" }));
    eventually("the interrupted answer finished", || *finished.lock() == 1).await;
    h.conversation.stop();
}

#[tokio::test]
#[serial_test::serial(inference_gate)]
async fn keeps_the_computer_when_someone_talks_over_an_answer_whose_call_still_runs() {
    let finished = Arc::new(Mutex::new(0));
    let counted = finished.clone();
    let release = Arc::new(tokio::sync::Notify::new());
    let waits = release.clone();
    let h = harness_with(MEETING_SAMPLE_RATE, move |o| {
        o.response_mode = ResponseMode::Open;
        o.tools.execute = Arc::new(move |_name: String, _args: String, _channel| {
            let waits = waits.clone();
            async move {
                waits.notified().await;
                ToolRun::succeeded("Clicked.".to_string())
            }
            .boxed()
        });
        o.on_response_finished = Some(Arc::new(move || {
            let counted = counted.clone();
            Box::new(move || *counted.lock() += 1) as Box<dyn FnOnce() + Send>
        }));
    })
    .await;
    h.server
        .emit(json!({ "type": "response.created", "response": { "id": "r-1" } }));
    h.server.emit(json!({
        "type": "response.output_audio.delta",
        "response_id": "r-1",
        "item_id": "a-1",
        "delta": base64::engine::general_purpose::STANDARD.encode(vec![0u8; 96_000]),
    }));
    h.server.emit(json!({
        "type": "response.function_call_arguments.done",
        "response_id": "r-1",
        "call_id": "c-1",
        "name": "computer_click",
        "arguments": "{}",
    }));
    h.settle().await;
    h.server
        .emit(json!({ "type": "input_audio_buffer.speech_started" }));
    eventually("the talk-over", || {
        h.conversation.statistics().interruptions == 1
    })
    .await;
    release.notify_one();
    eventually("the call's output", || {
        h.sent().iter().any(|f| {
            f["type"] == "conversation.item.create" && f["item"]["type"] == "function_call_output"
        })
    })
    .await;
    h.settle().await;
    assert_eq!(*finished.lock(), 0);
    h.conversation.stop();
}
