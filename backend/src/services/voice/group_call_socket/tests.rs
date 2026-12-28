//! A group's voice call over a real socket on the agent-messages listener, with a voice model
//! that is a fake: it records what it is given, and the test says what it hears and says.

use std::sync::atomic::AtomicUsize;

use async_trait::async_trait;
use http::HeaderValue;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::{Error as WsError, Message as WsMessage};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

use super::*;
use crate::ai::{Tool, ToolSet, execute_fn, json_schema};
use crate::config::NameVoices;
use crate::lib::llm_providers::llm_provider::ImageLimit;
use crate::lib::realtime_providers::dictation::{Dictation, DictationOptions};
use crate::lib::realtime_providers::get_realtime_provider::testing::PROVIDER;
use crate::lib::realtime_providers::openai_realtime::realtime_session::tests::eventually;
use crate::lib::realtime_providers::realtime_provider::RealtimeProvider;
use crate::lib::realtime_providers::speaker_timeline::{Participant, ParticipantKind};
use crate::lib::realtime_providers::voice_session::{
    EffectiveMode, RecordingSegment, VoiceSession, VoiceSessionOptions, VoiceSessionStats,
};
use crate::lib::realtime_providers::voice_transcript::VoiceTranscript;
use crate::prompts::voice_chat_prompt::speaking_now;
use crate::routes::agent_messages::testing::TOKEN_ID;
use crate::server::{create_agent_messages_app, create_app};
use crate::services::computer::agent_computer::ModelChannel;
use crate::services::conversation_service::CONVERSATION_SERVICE;
use crate::services::groups::group_service::{
    DeliveredGroupMessage, Delivery, GroupAuthor, GroupAuthorKind,
};
use crate::services::groups::tests::{GROUP, SUSAN, World, sent, thread};
use crate::services::meeting::meeting_provider_interface::SpeakerReading;
use crate::services::meeting::tool_bridge::testing::TOOLS;
use crate::services::question_cards::question_card_service::tests::rows;
use crate::services::thread_turn_service::THREAD_TURN_SERVICE;
use crate::services::voice::group_call;
use crate::services::voice::voice_session_lock::VOICE_SESSION_LOCK;
use crate::support::http::serve;

pub(crate) const CALL: &str = "4c1f7d5e-90ab-4b7e-9c33-6a5b4c3d2e1f";
const TOKEN: &str = "3c1f0a9e-7b2d-4e8f-9a61-5d4c3b2a1f0e";
const ADA: &str = "user-ada";
const PETER: &str = "agent-peter";

/// The voice model of every call while it is set. `release`, when set, holds a session's start.
pub(crate) struct FakeVoice {
    sessions: parking_lot::Mutex<Vec<Arc<FakeSession>>>,
    transcribes: AtomicBool,
    release: parking_lot::Mutex<Option<Arc<Notify>>>,
}

/// One voice session: everything it was given, in order.
pub(crate) struct FakeSession {
    pub options: VoiceSessionOptions,
    pub given: parking_lot::Mutex<Vec<String>>,
    stopped: AtomicBool,
    release: Option<Arc<Notify>>,
}

/// Puts the fake in place, with one tool for the agent, until it is dropped.
pub(crate) struct Voice(pub &'static FakeVoice);

impl Voice {
    pub fn set() -> Self {
        let voice: &'static FakeVoice = Box::leak(Box::new(FakeVoice {
            sessions: Default::default(),
            transcribes: AtomicBool::new(true),
            release: Default::default(),
        }));
        *PROVIDER.write() = Some(voice);
        let mut tools = ToolSet::new();
        tools.insert(
            "build_status".into(),
            Tool {
                description: Some("Read the status of the build".into()),
                input_schema: json_schema(json!({ "type": "object" })),
                execute: Some(execute_fn(|_, _| async { Ok(json!("green")) })),
                ..Default::default()
            },
        );
        *TOOLS.write() = Some(tools);
        Voice(voice)
    }

    /// The session opened last.
    pub fn session(&self) -> Arc<FakeSession> {
        self.0.sessions.lock().last().cloned().expect("a session")
    }

    fn opened(&self) -> usize {
        self.0.sessions.lock().len()
    }
}

impl Drop for Voice {
    fn drop(&mut self) {
        *PROVIDER.write() = None;
        *TOOLS.write() = None;
    }
}

impl RealtimeProvider for FakeVoice {
    fn is_configured(&self) -> bool {
        true
    }
    fn model_id(&self) -> &str {
        "fake-voice"
    }
    /// Not `auto`, for which a model reads the agent's name.
    fn voice(&self) -> &str {
        "one"
    }
    fn name_voices(&self) -> NameVoices {
        NameVoices {
            default: "one",
            man: "two",
        }
    }
    fn image_limit(&self) -> ImageLimit {
        ImageLimit::NoImages
    }
    fn transcribes(&self) -> bool {
        self.transcribes.load(Ordering::SeqCst)
    }
    fn open_voice(&self, options: VoiceSessionOptions) -> anyhow::Result<Arc<dyn VoiceSession>> {
        let session = Arc::new(FakeSession {
            options,
            given: Default::default(),
            stopped: AtomicBool::new(false),
            release: self.release.lock().clone(),
        });
        self.sessions.lock().push(session.clone());
        Ok(session)
    }
    fn open_dictation(&self, _options: DictationOptions) -> Arc<dyn Dictation> {
        unreachable!("no test dictates")
    }
}

impl FakeSession {
    fn transcript(&self) -> Arc<dyn VoiceTranscript> {
        self.options.transcript.clone().expect("a transcript")
    }

    pub fn given(&self) -> Vec<String> {
        self.given.lock().clone()
    }

    pub fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }
}

impl ModelChannel for FakeSession {
    fn show_image(&self, _image_url: &str, _text: &str) -> bool {
        false
    }
    fn notify(&self, text: &str) {
        self.given.lock().push(text.to_string());
    }
}

#[async_trait]
impl VoiceSession for FakeSession {
    async fn start(&self) -> anyhow::Result<()> {
        if let Some(release) = &self.release {
            release.notified().await;
        }
        Ok(())
    }
    fn push_audio(&self, pcm: &[u8]) {
        self.given.lock().push(format!("sound {}", pcm[0]));
    }
    fn show_recording(&self, _segments: &[RecordingSegment], _note: &str) -> bool {
        false
    }
    fn stop_speaking(&self) {}
    fn speak_now(&self) {
        self.given.lock().push("speak now".to_string());
    }
    fn set_participant_count(&self, _count: Option<i64>) {}
    fn set_audible(&self, _audible: bool) {}
    fn set_current_speaker(&self, _reading: Option<SpeakerReading>) {}
    fn set_speaking(&self, speaking: Vec<Arc<Participant>>) {
        let group = self.options.group.as_ref().expect("a group's call");
        self.notify(&speaking_now(&speaking, &group.signed_in));
    }
    fn current_speaker(&self) -> Option<SpeakerReading> {
        None
    }
    fn answering_speaker(&self) -> Option<SpeakerReading> {
        None
    }
    fn roster(&self) -> Vec<String> {
        Vec::new()
    }
    fn set_participant_names(&self, _names: &[String]) {}
    fn response_mode(&self) -> Option<EffectiveMode> {
        None
    }
    fn statistics(&self) -> VoiceSessionStats {
        VoiceSessionStats::default()
    }
    fn is_open(&self) -> bool {
        !self.is_stopped()
    }
    fn told(&self, mark: u64) {
        self.transcript().told(mark);
    }
    fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
    }
}

/// The token id the listener expects, until the guard goes. The tests run on one thread, as
/// the listener does.
pub(crate) struct Expected;

impl Expected {
    pub fn set() -> Self {
        TOKEN_ID.set(Some(TOKEN.to_string()));
        Expected
    }
}

impl Drop for Expected {
    fn drop(&mut self) {
        TOKEN_ID.set(None);
    }
}

pub(crate) async fn listen(app: axum::Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(serve(
        listener,
        app,
        tokio_util::sync::CancellationToken::new(),
    ));
    format!("ws://127.0.0.1:{port}/agents/calls")
}

/// The call server's side of the socket.
pub(crate) struct Server {
    ws: WebSocketStream<MaybeTlsStream<TcpStream>>,
    frames: Vec<Value>,
    sound: Arc<AtomicUsize>,
    closed: bool,
}

async fn connect(url: &str, headers: &[(&'static str, &str)]) -> Result<Server, WsError> {
    let mut request = url.into_client_request().unwrap();
    for (name, value) in headers {
        request
            .headers_mut()
            .insert(*name, HeaderValue::from_str(value).unwrap());
    }
    let (ws, _) = tokio_tungstenite::connect_async(request).await?;
    Ok(Server {
        ws,
        frames: Vec::new(),
        sound: Arc::default(),
        closed: false,
    })
}

impl Server {
    async fn open(url: &str) -> Self {
        connect(url, &[("x-forwarded-token-id", TOKEN)])
            .await
            .expect("the handshake succeeds")
    }

    /// A call that is live with these on it.
    pub async fn live(url: &str, participants: Value) -> Self {
        let mut server = Self::open(url).await;
        server.send("voice_start", start(participants)).await;
        let live = server.next("voice_state").await;
        assert_eq!(live, json!({ "state": "live", "desktop": false }));
        server
    }

    pub async fn send(&mut self, kind: &str, payload: Value) {
        let frame = json!({ "type": kind, "payload": payload });
        self.ws
            .send(WsMessage::Text(frame.to_string().into()))
            .await
            .unwrap();
    }

    pub async fn sound(&mut self, sample: u8) {
        self.ws
            .send(WsMessage::Binary(vec![sample; 960].into()))
            .await
            .unwrap();
    }

    async fn read(&mut self) {
        let next = tokio::time::timeout(Duration::from_secs(5), self.ws.next())
            .await
            .expect("a frame in time");
        match next {
            Some(Ok(WsMessage::Text(text))) => {
                self.frames.push(serde_json::from_str(&text).unwrap())
            }
            Some(Ok(WsMessage::Binary(_))) => {
                self.sound.fetch_add(1, Ordering::SeqCst);
            }
            Some(Ok(WsMessage::Close(_))) | Some(Err(_)) | None => self.closed = true,
            Some(Ok(_)) => {}
        }
    }

    /// The payload of the next frame of a kind. It takes the frame.
    async fn next(&mut self, kind: &str) -> Value {
        loop {
            if let Some(at) = self.frames.iter().position(|frame| frame["type"] == kind) {
                return self.frames.remove(at)["payload"].clone();
            }
            assert!(!self.closed, "closed before a {kind}");
            self.read().await;
        }
    }

    /// Every frame up to the close.
    pub async fn rest(&mut self) -> Vec<Value> {
        while !self.closed {
            self.read().await;
        }
        std::mem::take(&mut self.frames)
    }
}

fn ada() -> Value {
    json!({ "id": ADA, "kind": "person", "name": "Ada" })
}

fn ben() -> Value {
    json!({ "id": "user-ben", "kind": "person", "name": "Ben" })
}

fn peter() -> Value {
    json!({ "id": PETER, "kind": "agent", "name": "Peter" })
}

fn start(participants: Value) -> Value {
    json!({ "groupId": GROUP, "callId": CALL, "screenShare": true, "participants": participants })
}

fn participant(id: &str, name: &str, kind: ParticipantKind) -> Participant {
    Participant {
        id: id.into(),
        name: name.into(),
        kind,
    }
}

async fn idle() {
    eventually("the voice is free", || {
        VOICE_SESSION_LOCK.holder().is_none()
    })
    .await;
}

#[tokio::test]
#[serial_test::serial]
async fn takes_the_call_server_alone_and_on_its_own_port_alone() {
    let url = listen(create_agent_messages_app()).await;
    let status = async |headers: &[(&'static str, &str)]| match connect(&url, headers).await {
        Err(WsError::Http(response)) => response.status().as_u16(),
        Err(other) => panic!("{other}"),
        Ok(_) => 101,
    };
    assert_eq!(status(&[("x-forwarded-token-id", TOKEN)]).await, 503);
    let _expected = Expected::set();
    assert_eq!(status(&[]).await, 401);
    assert_eq!(status(&[("x-forwarded-token-id", "another")]).await, 401);
    for person in ["x-forwarded-user", "x-forwarded-user-id"] {
        let headers = [("x-forwarded-token-id", TOKEN), (person, ADA)];
        assert_eq!(status(&headers).await, 403);
    }
    assert_eq!(status(&[("x-forwarded-token-id", TOKEN)]).await, 101);

    let api = listen(create_app()).await;
    let refused = connect(&api, &[("x-forwarded-token-id", TOKEN)]).await;
    assert!(refused.is_err());
}

#[tokio::test]
#[serial_test::serial]
async fn refuses_a_call_it_cannot_be_on_and_closes_the_socket() {
    let _world = World::new().await;
    let _expected = Expected::set();
    let voice = Voice::set();
    let url = listen(create_agent_messages_app()).await;
    let mut elsewhere = start(json!([ada()]));
    elsewhere["groupId"] = json!(CALL);
    let mut nameless = start(json!([ada()]));
    nameless["callId"] = json!("call");
    let caller = json!([{ "id": "me", "kind": "caller" }]);
    for (payload, error) in [
        (elsewhere, "This agent is not in that group."),
        (nameless, "callId must be a uuid"),
        (
            start(caller),
            "a participant's kind must be \"person\" or \"agent\"",
        ),
        (
            json!({ "groupId": GROUP, "callId": CALL }),
            "participants must be a list of at most 32 people and agents",
        ),
    ] {
        let mut server = Server::open(&url).await;
        server.send("voice_start", payload).await;
        assert_eq!(
            server.rest().await,
            [json!({ "type": "voice_error", "payload": { "error": error } })]
        );
    }

    // A model that does not say what it heard leaves the group without the words.
    voice.0.transcribes.store(false, Ordering::SeqCst);
    let mut server = Server::open(&url).await;
    server.send("voice_start", start(json!([ada()]))).await;
    let refused = server.rest().await;
    assert_eq!(refused.len(), 1);
    assert_eq!(refused[0]["type"], "voice_error");
    voice.0.transcribes.store(true, Ordering::SeqCst);
    assert_eq!(voice.opened(), 0);

    GROUP_SERVICE.remove(GROUP).await.unwrap();
    let mut server = Server::open(&url).await;
    server.send("voice_start", start(json!([ada()]))).await;
    assert_eq!(
        server.next("voice_error").await["error"],
        "This agent is not in that group."
    );
    assert_eq!(voice.opened(), 0);
    assert!(VOICE_SESSION_LOCK.holder().is_none());
}

#[tokio::test]
#[serial_test::serial]
async fn a_second_call_is_refused_and_leaves_the_first_one_running() {
    let _world = World::new().await;
    let _expected = Expected::set();
    let voice = Voice::set();
    let url = listen(create_agent_messages_app()).await;
    let mut first = Server::live(&url, json!([ada()])).await;
    let mut second = Server::open(&url).await;
    second.send("voice_start", start(json!([ben()]))).await;
    // Sent without waiting for `live`. It belongs to no call.
    second.sound(9).await;
    assert_eq!(
        second.rest().await,
        [
            json!({ "type": "voice_error", "payload": { "error": "There is already a voice chat running. End that one first." } })
        ]
    );
    drop(second);
    first.sound(1).await;
    let session = voice.session();
    eventually("the sound", || session.given() == ["sound 1"]).await;
    assert_eq!(voice.opened(), 1);
    assert!(!session.is_stopped());
    first.send("voice_stop", json!({})).await;
    assert_eq!(
        first.rest().await,
        [json!({ "type": "voice_state", "payload": { "state": "ended" } })]
    );
    idle().await;
}

#[tokio::test]
#[serial_test::serial]
async fn carries_two_people_and_sends_what_was_said_without_storing_it() {
    let _world = World::new().await;
    let _expected = Expected::set();
    let voice = Voice::set();
    let url = listen(create_agent_messages_app()).await;
    let mut server = Server::live(&url, json!([ada(), ben()])).await;
    let session = voice.session();

    let prompt = &session.options.instructions;
    assert!(prompt.contains("You are on a voice call of the group chat \"Launch\""));
    assert!(prompt.contains("People: \"Ada\", \"Ben\"."));
    let declared = session.options.tools.declarations();
    let declared: Vec<&str> = declared.iter().map(|tool| tool.name.as_str()).collect();
    assert_eq!(declared, ["build_status"]);

    for (speaking, sample) in [
        (json!([ADA]), 1),
        (json!(["user-ben", "nobody"]), 2),
        (json!([]), 3),
    ] {
        server
            .send("voice_speaking", json!({ "speaking": speaking }))
            .await;
        server.sound(sample).await;
    }
    eventually("the sound", || session.given().len() == 6).await;
    assert_eq!(
        session.given(),
        [
            "Speaking now: \"Ada\", a person who is not signed in.",
            "sound 1",
            "Speaking now: \"Ben\", a person who is not signed in, and someone you were not told of.",
            "sound 2",
            "Speaking now: nobody. A voice you hear before you are told who speaks is one you were not told of.",
            "sound 3",
        ]
    );

    let transcript = session.transcript();
    let ben = participant("user-ben", "Ben", ParticipantKind::Person);
    transcript.listening(Some(&ben), "Is the bui");
    transcript.listening(None, "Hm");
    transcript.heard(Some(&ben), "Is the build green?");
    transcript.heard(Some(&Participant::unknown()), "Hm.");
    transcript.heard(None, "Psst.");
    transcript.speaking("Yes, since noon.", 4);
    transcript.said("Yes, since noon.");
    for caption in [
        json!({ "role": "user", "participant": "user-ben", "text": "Is the bui" }),
        json!({ "role": "user", "participant": "", "text": "Hm" }),
        json!({ "role": "agent", "text": "Yes, since noon.", "heard": 4 }),
    ] {
        assert_eq!(server.next("voice_transcript").await, caption);
    }
    // Words without a named speaker are never anybody's, and never the owner's.
    for (participant, text) in [
        (json!("user-ben"), "Is the build green?"),
        (json!(""), "Hm."),
        (json!(""), "Psst."),
        (json!(null), "Yes, since noon."),
    ] {
        let said = server.next("voice_said").await;
        assert_eq!(said["participant"], participant);
        assert_eq!(said["text"], text);
        let id = said["id"].as_str().unwrap();
        assert!(crate::protocol::chat_protocol::is_uuid_v4(id));
    }
    assert!(rows(&thread().await).await.is_empty());

    // The agent's speech goes out as it is played, and what is left is dropped on a clear.
    let sound = server.sound.clone();
    session.options.sink.write(vec![1u8; 960].into()).unwrap();
    session.options.sink.clear().unwrap();
    server.next("voice_clear").await;
    assert_eq!(sound.load(Ordering::SeqCst), 1);
    server.ws.close(None).await.unwrap();
    idle().await;
}

#[tokio::test]
#[serial_test::serial]
async fn keeps_the_agents_steps_under_the_id_of_its_words() {
    let _world = World::new().await;
    let _expected = Expected::set();
    let voice = Voice::set();
    let url = listen(create_agent_messages_app()).await;
    let mut server = Server::live(&url, json!([ada()])).await;
    let session = voice.session();
    let transcript = session.transcript();

    transcript.tool_started();
    let tools = session.options.tools.clone();
    let run = tools.execute("build_status", "{}", None).await;
    assert_eq!(run.output, "green");
    assert_eq!(
        server.next("voice_working").await,
        json!({ "working": true })
    );
    assert_eq!(
        server.next("voice_working").await,
        json!({ "working": false })
    );
    transcript.said("The build is green.");
    let said = server.next("voice_said").await;
    let id = said["id"].as_str().unwrap().to_string();
    let thread_id = thread().await;
    let stored = rows(&thread_id).await;
    assert_eq!(stored.len(), 1);
    assert!(stored[0].id.starts_with(&format!("step-{id}-")));
    assert!(stored[0].internal_step);

    // The words come back as a message of the group, and have the step with them.
    let delivered = DeliveredGroupMessage {
        id: id.clone(),
        seq: 7,
        author: GroupAuthor {
            kind: GroupAuthorKind::Agent,
            id: SUSAN.into(),
            name: "Susan".into(),
        },
        text: "The build is green.".into(),
        mentions: Vec::new(),
        everyone: false,
        created_at: chrono::Utc::now(),
    };
    let taken = GROUP_SERVICE.receive(GROUP, delivered, true).await.unwrap();
    assert_eq!(taken, Delivery::Accepted);
    let read = CONVERSATION_SERVICE
        .with_hidden_step_tool_calls(&thread_id, rows(&thread_id).await)
        .await
        .unwrap();
    let words = read.iter().find(|row| row.id == id).unwrap();
    assert_eq!(words.role, crate::db::models::MessageRole::Agent);
    assert_eq!(words.content, "The build is green.");
    assert_eq!(
        words.tool_calls.as_ref().unwrap()[0]["tool"],
        "build_status"
    );

    // The last words leave before the call's end is told.
    transcript.said("Bye.");
    server.send("voice_stop", json!({})).await;
    let last = server.rest().await;
    let kinds: Vec<&str> = last
        .iter()
        .filter_map(|frame| frame["type"].as_str())
        .collect();
    assert_eq!(kinds, ["voice_said", "voice_state"]);
    assert_eq!(last[0]["payload"]["text"], "Bye.");
    idle().await;
}

#[tokio::test]
#[serial_test::serial]
async fn follows_who_joins_and_leaves_another_agent_included() {
    let _world = World::new().await;
    let _expected = Expected::set();
    let voice = Voice::set();
    let release = Arc::new(Notify::new());
    *voice.0.release.lock() = Some(release.clone());
    let url = listen(create_agent_messages_app()).await;
    let mut server = Server::open(&url).await;
    server.send("voice_start", start(json!([ada()]))).await;
    eventually("the session", || voice.opened() == 1).await;
    // Peter joins while this agent still starts.
    server
        .send(
            "voice_participants",
            json!({ "participants": [ada(), peter()] }),
        )
        .await;
    release.notify_one();
    server.next("voice_state").await;
    let session = voice.session();
    eventually("the first change", || session.given().len() == 1).await;
    server
        .send("voice_speaking", json!({ "speaking": [PETER] }))
        .await;
    // A list it cannot read changes nothing, and neither does the same list again.
    for participants in [json!("everyone"), json!([peter(), ada()])] {
        server
            .send(
                "voice_participants",
                json!({ "participants": participants }),
            )
            .await;
    }
    server
        .send("voice_participants", json!({ "participants": [peter()] }))
        .await;
    eventually("the notes", || session.given().len() == 3).await;
    assert_eq!(
        session.given(),
        [
            "Joined this call: \"Peter\", another agent. On it now besides you: \"Ada\", a person who is not signed in; \"Peter\", another agent.",
            "Speaking now: \"Peter\", another agent.",
            "Left this call: \"Ada\", a person who is not signed in. On it now besides you: \"Peter\", another agent.",
        ]
    );
    let peter = participant(PETER, "Peter", ParticipantKind::Agent);
    session.transcript().heard(Some(&peter), "I take it.");
    assert_eq!(server.next("voice_said").await["participant"], PETER);
    server.ws.close(None).await.unwrap();
    idle().await;
}

#[tokio::test]
#[serial_test::serial]
async fn counts_the_words_of_whoever_is_signed_in_before_or_during_the_call() {
    let _world = World::new().await;
    let _expected = Expected::set();
    let voice = Voice::set();
    let url = listen(create_agent_messages_app()).await;
    const ADAS: u64 = 9_001;
    const ADAS_PHONE: u64 = 9_002;
    const BENS: u64 = 9_003;
    group_call::sign_in(ADAS, ADA, GROUP, CALL);
    // Ben is on another call of the group's, which is over.
    group_call::sign_in(BENS, "user-ben", GROUP, GROUP);
    let mut server = Server::live(&url, json!([ada(), ben(), peter()])).await;
    let session = voice.session();
    eventually("the first sign-in", || session.given().len() == 1).await;

    let changed = || VOICE_CHAT_SERVICE.sign_ins_changed();
    group_call::sign_in(BENS, "user-ben", GROUP, CALL);
    changed();
    // An agent's id gives nobody its place, and a second device changes nothing.
    group_call::sign_in(9_004, PETER, GROUP, CALL);
    group_call::sign_in(ADAS_PHONE, ADA, GROUP, CALL);
    changed();
    assert!(group_call::socket_closed(ADAS));
    changed();
    server
        .send("voice_speaking", json!({ "speaking": [ADA, PETER] }))
        .await;
    eventually("who speaks", || session.given().len() == 3).await;
    group_call::sign_out(ADAS_PHONE, CALL);
    changed();
    group_call::sign_out(ADAS_PHONE, GROUP);
    changed();
    assert_eq!(
        session.given(),
        [
            "Signed in to this call now: \"Ada\".",
            "Signed in to this call now: \"Ben\".",
            "Speaking now: \"Ada\", a person who is signed in, and \"Peter\", another agent.",
            "Not signed in to this call any more: \"Ada\".",
        ]
    );
    for socket in [BENS, 9_004] {
        group_call::socket_closed(socket);
    }
    server.ws.close(None).await.unwrap();
    idle().await;
}

#[tokio::test]
#[serial_test::serial]
async fn answers_a_typed_message_by_voice() {
    let world = World::new().await;
    let turns = world.hold_turns();
    let _expected = Expected::set();
    let voice = Voice::set();
    let url = listen(create_agent_messages_app()).await;
    let mut server = Server::live(&url, json!([ada()])).await;
    let session = voice.session();
    let id = uuid::Uuid::new_v4().to_string();
    GROUP_SERVICE
        .accept(sent(&id, 3, "@Susan is the build green?", &[SUSAN]))
        .await
        .unwrap();
    eventually("the message", || session.given().len() == 2).await;
    assert_eq!(
        session.given(),
        [
            "\"Ada\", signed in to you, typed this in the group chat during the call: @Susan is the build green?",
            "speak now",
        ]
    );
    session.transcript().said("Yes, it is.");
    assert_eq!(server.next("voice_said").await["text"], "Yes, it is.");
    server.send("voice_stop", json!({})).await;
    server.rest().await;
    idle().await;
    // The call answered it, so no text turn does.
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(turns.available_permits(), 0);
    assert!(!THREAD_TURN_SERVICE.is_claimed(&thread().await));
}

#[tokio::test]
#[serial_test::serial]
async fn ends_when_the_socket_is_lost_or_silent() {
    let _world = World::new().await;
    let _expected = Expected::set();
    let voice = Voice::set();
    let url = listen(create_agent_messages_app()).await;

    // Lost without a close.
    let server = Server::live(&url, json!([ada()])).await;
    drop(server);
    idle().await;
    assert!(voice.session().is_stopped());

    // Sound keeps the call for longer than the limit, and then nothing comes.
    let mut server = Server::live(&url, json!([ada()])).await;
    for _ in 0..12 {
        server.sound(0).await;
        tokio::time::sleep(SILENCE / 6).await;
    }
    assert!(!voice.session().is_stopped());
    assert_eq!(
        server.rest().await,
        [
            json!({ "type": "voice_error", "payload": { "error": "the call server went silent" } }),
            json!({ "type": "voice_state", "payload": { "state": "ended" } }),
        ]
    );
    idle().await;

    // A socket that starts no call.
    let mut server = Server::open(&url).await;
    assert_eq!(
        server.next("voice_error").await["error"],
        "The call server did not start the call."
    );

    // The model's session ends on its own.
    let mut server = Server::live(&url, json!([ada()])).await;
    voice.session().options.on_session_lost.clone().unwrap()("the model went away".into());
    assert_eq!(
        server.next("voice_error").await["error"],
        "the model went away"
    );
    assert_eq!(server.rest().await.last().unwrap()["type"], "voice_state");
    idle().await;
}

#[tokio::test]
#[serial_test::serial]
async fn a_slow_start_has_its_time_and_ends_with_a_stop_or_a_lost_socket() {
    let _world = World::new().await;
    let _expected = Expected::set();
    let voice = Voice::set();
    let release = Arc::new(Notify::new());
    *voice.0.release.lock() = Some(release.clone());
    let url = listen(create_agent_messages_app()).await;
    for (nth, stops) in [true, false].into_iter().enumerate() {
        let mut server = Server::open(&url).await;
        server.send("voice_start", start(json!([ada()]))).await;
        eventually("the session", || voice.opened() == nth + 1).await;
        // The call server drops a socket that answers no ping, also one that still starts.
        server
            .ws
            .send(WsMessage::Ping(b"here".as_slice().into()))
            .await
            .unwrap();
        let pong = tokio::time::timeout(Duration::from_secs(5), server.ws.next()).await;
        assert!(matches!(pong, Ok(Some(Ok(WsMessage::Pong(data)))) if data == "here"));
        tokio::time::sleep(SILENCE * 2).await;
        assert!(server.frames.is_empty() && !voice.session().is_stopped());
        if stops {
            server.send("voice_stop", json!({})).await;
        } else {
            server.ws.close(None).await.unwrap();
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        release.notify_one();
        idle().await;
        assert!(voice.session().is_stopped());
    }
}

#[tokio::test]
#[serial_test::serial]
async fn says_why_a_call_ended_while_it_started() {
    let _world = World::new().await;
    let _expected = Expected::set();
    let voice = Voice::set();
    let release = Arc::new(Notify::new());
    *voice.0.release.lock() = Some(release.clone());
    let url = listen(create_agent_messages_app()).await;
    let mut server = Server::open(&url).await;
    server.send("voice_start", start(json!([ada()]))).await;
    eventually("the session", || voice.opened() == 1).await;
    GROUP_SERVICE.remove(GROUP).await.unwrap();
    release.notify_one();
    let error = "Could not start the voice chat: the agent left the group";
    assert_eq!(
        server.rest().await,
        [json!({ "type": "voice_error", "payload": { "error": error } })]
    );
    assert!(voice.session().is_stopped());
    idle().await;
}

#[tokio::test]
#[serial_test::serial]
async fn ends_when_the_agent_leaves_the_group() {
    let _world = World::new().await;
    let _expected = Expected::set();
    let voice = Voice::set();
    let url = listen(create_agent_messages_app()).await;
    let mut server = Server::live(&url, json!([ada()])).await;
    let removed = GROUP_SERVICE.remove(GROUP).await.unwrap();
    assert_eq!(removed, Delivery::Accepted);
    assert!(voice.session().is_stopped());
    assert_eq!(
        server.rest().await,
        [json!({ "type": "voice_state", "payload": { "state": "ended" } })]
    );
    idle().await;
}
