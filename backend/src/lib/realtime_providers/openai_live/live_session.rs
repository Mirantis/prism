//! The OpenAI Live API session (`/v1/live/sessions`): a full-duplex voice model that
//! decides its own turns.
//!
//! The voice model hears the call and speaks. It hands each request that needs reasoning
//! or a tool to a Responses backend model (`delegation.responses`), whose function calls
//! come back here to run as the agent's real tools. Wire protocol notes:
//! - `session.start` is the first frame and `session.started` its answer. The model is
//!   named there, not in the URL.
//! - Output audio streams in real time, silence included, and the model stops speaking
//!   by itself when someone talks over it, so there is no response to cancel or truncate.
//! - Context reaches the voice model as `session.thinking.append` (known, not said) and
//!   `session.instructions.append` (acted on now). Items and images reach the backend as
//!   `response.item.create`, and `response.create` starts or continues a backend response.
//! - The voice is billed per second, reported in `session.usage.updated`; the backend's
//!   tokens arrive with each forwarded `response.completed`.

use std::cell::Cell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use base64::Engine;
use bytes::Bytes;
use parking_lot::{Mutex, RwLock};
use serde_json::{Map, Value, json};
use tokio::sync::{mpsc, oneshot};
use tokio::task::AbortHandle;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;

use crate::config::CONFIG;
use crate::lib::inference_gate::INFERENCE_GATE;
use crate::lib::log_redaction::err_json;
use crate::lib::realtime_providers::openai_realtime::openai_endpoint::{
    RealtimeEndpoint, SocketRead, build_realtime_socket_options, connect_realtime_socket,
    handshake_status, resolve_live_endpoint, run_realtime_socket, url_host,
};
use crate::lib::realtime_providers::openai_realtime::realtime_session::RealtimeFunctionCall;
use crate::lib::realtime_providers::voice_session::RealtimeFunctionTool;
use crate::lib::realtime_providers::voice_transcript::MODEL_BYTES_PER_MS;
use crate::services::meeting::realtime_usage::{
    RealtimeSpend, record_realtime_seconds, record_realtime_usage,
};
use crate::services::meeting::resampler::REALTIME_SAMPLE_RATE;
use crate::support::js::decode_base64_lenient;
use crate::{log_error, log_info, log_warn};

/// How long the server has to answer `session.start`.
const START_TIMEOUT_MS: u64 = 10_000;

/// How long a close we asked for may wait for `session.closed` before the socket is
/// dropped anyway.
const CLOSE_TIMEOUT_MS: u64 = 5_000;

/// What OpenAI charges for a minute of a GPT-Live WebSocket session, which is always
/// active (https://developers.openai.com/api/docs/pricing). models.dev lists no price for
/// it, and the catalog prices tokens only.
const VOICE_USD_PER_MINUTE: f64 = 0.05;

/// The size of each `session.input_audio.append` a replay sends: 100 ms at 24 kHz.
const REPLAY_CHUNK_BYTES: usize = 4_800;

/// How long after a word was said the model stamps it, in ms: it writes a word down once it
/// has heard it. Measured on `gpt-live-1.2` over lines of several voices that follow each
/// other within 200 ms: this lag puts every word with its speaker, 100 ms less or more do not.
const WORD_STAMP_LAG_MS: f64 = 500.0;

/// The least time a transcript piece takes to arrive after the end it is stamped with, in
/// ms, measured in real time.
const PIECE_ARRIVES_MS: f64 = 250.0;

/// How many of the last pieces say how far the session's timeline is ahead of the audio. Of
/// any 20 in a row, measured, one arrived as soon as the soonest of its call. An odd stamp
/// counts until this many follow it.
const PIECES_KEPT: usize = 40;

/// The backend's input limits for one session: "Backend response input history is limited
/// to 128 items and 4194304 UTF-8 bytes per session."
const BACKEND_INPUT_BYTES: usize = 4 * 1024 * 1024;
const BACKEND_INPUT_ITEMS: usize = 128;

/// Room kept in the backend's input for the requests the voice model hands it, which the
/// session does not see.
const UNSEEN_INPUT_BYTES: usize = 64 * 1024;

/// Items kept free in the backend's input beyond the outputs the running calls owe: what a
/// continuation adds (reasoning, a message, the next call) and the next spoken request.
const UNSEEN_INPUT_ITEMS: usize = 8;

/// Told to the voice model the first time the backend's input has no room for a picture.
const NO_ROOM_FOR_PICTURES: &str = "Your backend has no room left in this call for pictures of the screen. When your user asks for work that needs the screen, tell them that a new call starts with room again.";

/// Told to the voice model the first time the backend's input has no room for a request.
const NO_ROOM_FOR_REQUESTS: &str = "Your backend has no room left in this call for more requests, so it cannot act on anything more. Tell your user now, and tell them to end this call and start a new one to continue.";

/// The largest image a tool can give the backend, in base64-encoded bytes. It leaves room
/// for the voice model's requests and for the call and the text that come with the image.
pub const MAX_IMAGE_BASE64_BYTES: usize = BACKEND_INPUT_BYTES - 2 * UNSEEN_INPUT_BYTES;

/// Appended to the voice model's instructions. The agent's tools are declared to the
/// backend alone, and a voice model left to judge for itself answered "I'll remember
/// that" without handing the request over.
const DELEGATION_RULE: &str = "You act through your backend, which holds every tool named above. Hand it any request that needs a tool — remembering something, running a command, looking something up, changing a setting — instead of answering it yourself. Never say you have done something until the backend has done it.";

/// The longest the voice model's instructions may be, in bytes. The Live API refuses more
/// than 16,384 tokens and fails the session; three bytes a token keeps the estimate under it.
const VOICE_INSTRUCTIONS_MAX_BYTES: usize = 16_384 * 3;

/// Stands where instructions over the budget are cut.
const VOICE_INSTRUCTIONS_CUT: &str =
    "[Part of your instructions is left out here. Your backend holds them in full.]";

#[derive(Debug, Clone)]
pub struct LiveSessionOptions {
    /// The agent's system prompt, for the voice model and its backend alike.
    pub instructions: String,
    pub tools: Vec<RealtimeFunctionTool>,
    pub voice: Option<String>,
    /// Sent in `session.start` as the session's first user message.
    pub opening_context: Option<String>,
    /// Injected in tests so they can point at a local mock server.
    pub endpoint_override: Option<RealtimeEndpoint>,
    pub spend: RealtimeSpend,
}

#[derive(Debug, Clone)]
pub enum LiveSessionEvent {
    /// Model speech, pcm16 mono at 24 kHz.
    Audio(Bytes),
    /// A piece of what the call said, as the model heard it, and where it starts on the
    /// session's audio clock in ms.
    Heard {
        text: String,
        start_ms: Option<f64>,
        /// The stretch of the audio given to the model it was said in, in ms.
        said_in: Option<(f64, f64)>,
    },
    /// A piece of what the agent said, and where it starts on the same clock. It arrives
    /// after its audio.
    Said {
        text: String,
        start_ms: Option<f64>,
    },
    FunctionCall(RealtimeFunctionCall),
    /// A backend response ended with nothing left to run.
    ResponseDone,
    /// A backend response failed or stopped incomplete, so its answer is missing or cut short.
    ResponseFailed,
    /// A protocol-level error from the API; the session stays open.
    ApiError {
        message: String,
    },
    Closed {
        reason: String,
    },
}

pub type LiveSessionListener = Arc<dyn Fn(&LiveSessionEvent) + Send + Sync>;

/// One backend response's function calls.
#[derive(Default)]
struct Delegation {
    /// Calls without an output yet.
    pending: HashSet<String>,
    /// The response completed and waits for its outputs.
    completed: bool,
}

struct SessionState {
    outbound: Option<mpsc::UnboundedSender<Message>>,
    /// Aborted when the server leaves a close unanswered.
    reader: Option<AbortHandle>,
    open: bool,
    closed: bool,
    /// Settled by `session.started`, or by an error or close that comes first.
    started: Option<oneshot::Sender<Result<(), String>>>,
    delegations: HashMap<String, Delegation>,
    /// The delegation each pending call belongs to.
    call_delegations: HashMap<String, String>,
    /// Backend items held until the open function calls have their outputs, since an
    /// item between a call and its output breaks the backend's input.
    held_items: Vec<Value>,
    /// The UTF-8 bytes of the backend's input so far: each item sent, and each item the
    /// backend's responses added.
    input_bytes: Cell<usize>,
    /// The items of the backend's input so far: those counted in `input_bytes`, and the
    /// request each delegation starts with.
    input_items: Cell<usize>,
    /// The delegations seen, each of which added the voice model's request to the input.
    delegations_seen: HashSet<String>,
    /// Messages the backend's input had no room for.
    refused: Cell<i64>,
    /// Whether the voice model was told the backend's input has no room for pictures.
    told_no_pictures: Cell<bool>,
    /// Whether the voice model was told the backend's input has no room for requests.
    told_no_requests: Cell<bool>,
    given: GivenAudio,
    /// A backend response the inference gate held back, asked for once the gate opens.
    answer_owed: bool,
    /// Whether a task waits for the gate to open to ask for `answer_owed`.
    gate_waiter: bool,
    /// `session.close` was sent: the backend starts no further response.
    closing: bool,
    tools: Vec<RealtimeFunctionTool>,
    /// The session's billed seconds so far.
    seconds: i64,
    #[cfg(test)]
    frames_sent: std::sync::atomic::AtomicUsize,
    #[cfg(test)]
    frames_handled: std::sync::atomic::AtomicUsize,
}

/// The audio given to the model, and where in it the words of a transcript piece were said.
///
/// The session stamps a piece on a timeline of its own, which runs on while it gets no audio:
/// it fills the gap with silence. A piece that arrives sooner than one can shows how far that
/// timeline is ahead of the audio given.
#[derive(Debug, Default)]
struct GivenAudio {
    /// How much there is, in ms, and when the last of it was given.
    ms: f64,
    last_at: Option<Instant>,
    /// How far ahead each of the last pieces shows the timeline to be at least, in ms.
    ahead_ms: VecDeque<f64>,
}

impl GivenAudio {
    fn give(&mut self, ms: f64, now: Instant) {
        self.ms += ms;
        self.last_at = Some(now);
    }

    /// Where the words of a piece were said that is stamped from `start_ms` to `end_ms` and
    /// arrives at `now`.
    fn said_in(&mut self, start_ms: f64, end_ms: f64, now: Instant) -> (f64, f64) {
        let since_ms = self.last_at.map_or(0.0, |at| {
            now.saturating_duration_since(at).as_secs_f64() * 1_000.0
        });
        if self.ahead_ms.len() == PIECES_KEPT {
            self.ahead_ms.pop_front();
        }
        self.ahead_ms
            .push_back(end_ms + PIECE_ARRIVES_MS - (self.ms + since_ms));
        let ahead_ms = self.ahead_ms.iter().copied().fold(0.0, f64::max);
        let earlier_ms = ahead_ms + WORD_STAMP_LAG_MS;
        (start_ms - earlier_ms, end_ms - earlier_ms)
    }
}

impl SessionState {
    fn send_audio(&mut self, pcm24k: &[u8]) {
        if !self.open || self.closed {
            return;
        }
        self.given
            .give(pcm24k.len() as f64 / MODEL_BYTES_PER_MS, Instant::now());
        self.send(json!({
            "type": "session.input_audio.append",
            "audio": base64::engine::general_purpose::STANDARD.encode(pcm24k),
        }));
    }

    fn send(&self, payload: Value) {
        if !self.open || self.closed {
            return;
        }
        let Some(outbound) = &self.outbound else {
            return;
        };
        let item = payload
            .get("item")
            .filter(|_| payload["type"] == "response.item.create");
        if let Some(item) = item {
            self.count(item);
        }
        if outbound.send(Message::text(payload.to_string())).is_ok() {
            #[cfg(test)]
            self.frames_sent
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        if item.is_some() {
            self.check_room();
        }
    }

    /// Count an item added to the backend's input, by the session or by a backend response.
    fn count(&self, item: &Value) {
        self.input_bytes
            .set(self.input_bytes.get() + item.to_string().len());
        self.input_items.set(self.input_items.get() + 1);
    }

    /// Continue the backend response that waits on `delegation_id` once every call it made
    /// has its output, handing over the items held until then. While a secure takeover of
    /// the computer holds the inference gate (`held`), the response continues once the gate
    /// opens.
    fn continue_when_answered(&mut self, delegation_id: &str, held: bool) {
        let answered = self
            .delegations
            .get(delegation_id)
            .is_some_and(|d| d.completed && d.pending.is_empty());
        if !answered {
            return;
        }
        self.delegations.remove(delegation_id);
        if self.call_delegations.is_empty() {
            for item in std::mem::take(&mut self.held_items) {
                self.send(json!({ "type": "response.item.create", "item": item }));
            }
        }
        if held {
            log_info!("[Meeting:Resp] Continuing once the secure sign-in on the computer ends");
            self.answer_owed = true;
            return;
        }
        self.request();
    }

    /// Start a backend response, which also answers one the gate held back.
    fn request(&mut self) {
        self.answer_owed = false;
        if !self.closing {
            self.send(json!({ "type": "response.create" }));
        }
    }

    /// Which limit of the backend's input `item` would pass, with what the session already
    /// gave it and the outputs its running calls still owe.
    fn room_for(&self, item: &Value) -> Result<(), NoRoom> {
        let held: usize = self.held_items.iter().map(|i| i.to_string().len()).sum();
        let bytes = self.input_bytes.get() + held + item.to_string().len();
        let items =
            self.input_items.get() + self.held_items.len() + self.call_delegations.len() + 1;
        if items + UNSEEN_INPUT_ITEMS > BACKEND_INPUT_ITEMS {
            return Err(NoRoom::Items);
        }
        if bytes + UNSEEN_INPUT_BYTES > BACKEND_INPUT_BYTES {
            return Err(NoRoom::Bytes);
        }
        Ok(())
    }

    /// Count a message the backend's input has no room for, and tell the voice model which
    /// room ran out. A refused recording is told by its caller, in words about the
    /// recording. A tool's image refused for its bytes is reported by the tool's failed
    /// result. A request refused for its bytes is told as no room for requests, although a
    /// shorter one may still fit: only a long typed message near the end of the input meets
    /// that case.
    fn refuse(&self, room: NoRoom, refused: Refused) {
        self.refused.set(self.refused.get() + 1);
        match (room, refused) {
            (_, Refused::Recording) | (NoRoom::Bytes, Refused::ToolImage) => {}
            (NoRoom::Bytes, Refused::Screen) => self.tell_no_pictures(),
            _ => self.tell_no_requests(),
        }
    }

    /// Once the room kept for what the session has to send is all that is left of the
    /// backend's input, it takes no further request. A spoken request never passes
    /// `room_for`, so this is what tells the voice model.
    fn check_room(&self) {
        if self.input_items.get() + UNSEEN_INPUT_ITEMS >= BACKEND_INPUT_ITEMS
            || self.input_bytes.get() + UNSEEN_INPUT_BYTES >= BACKEND_INPUT_BYTES
        {
            self.tell_no_requests();
        }
    }

    fn tell_no_pictures(&self) {
        if self.told_no_pictures.replace(true) || self.told_no_requests.get() {
            return;
        }
        self.tell_full(append_frame(
            "session.thinking.append",
            NO_ROOM_FOR_PICTURES,
        ));
    }

    /// While a secure takeover holds the inference gate the agent decides nothing, so the
    /// notice goes in as context, for the voice model to tell the person when it next speaks.
    fn tell_no_requests(&self) {
        if self.told_no_requests.replace(true) {
            return;
        }
        let kind = if INFERENCE_GATE.held() {
            "session.thinking.append"
        } else {
            "session.instructions.append"
        };
        self.tell_full(append_frame(kind, NO_ROOM_FOR_REQUESTS));
    }

    fn tell_full(&self, notice: Value) {
        log_warn!(
            json!({
                "bytes": self.input_bytes.get(),
                "items": self.input_items.get(),
                "notice": notice["type"],
            }),
            "[Meeting:Resp] The backend's input is running out of room for this session"
        );
        self.send(notice);
    }
}

/// Which limit of the backend's input a message would pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoRoom {
    Bytes,
    Items,
}

/// What the backend's input had no room for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Refused {
    Screen,
    ToolImage,
    Recording,
    Request,
}

/// A frame that appends `text` to what the voice model knows or acts on.
fn append_frame(kind: &str, text: &str) -> Value {
    json!({ "type": kind, "delegation_id": Value::Null, "content": text })
}

pub struct LiveSession {
    options: LiveSessionOptions,
    listeners: RwLock<Vec<LiveSessionListener>>,
    state: Mutex<SessionState>,
    this: Weak<LiveSession>,
}

impl LiveSession {
    pub fn new(options: LiveSessionOptions) -> Arc<Self> {
        let tools = options.tools.clone();
        Arc::new_cyclic(|this| Self {
            options,
            listeners: RwLock::new(Vec::new()),
            state: Mutex::new(SessionState {
                outbound: None,
                reader: None,
                open: false,
                closed: false,
                started: None,
                delegations: HashMap::new(),
                call_delegations: HashMap::new(),
                held_items: Vec::new(),
                input_bytes: Cell::new(0),
                input_items: Cell::new(0),
                delegations_seen: HashSet::new(),
                refused: Cell::new(0),
                told_no_pictures: Cell::new(false),
                told_no_requests: Cell::new(false),
                given: GivenAudio::default(),
                answer_owed: false,
                gate_waiter: false,
                closing: false,
                tools,
                seconds: 0,
                #[cfg(test)]
                frames_sent: Default::default(),
                #[cfg(test)]
                frames_handled: Default::default(),
            }),
            this: this.clone(),
        })
    }

    pub fn on(&self, listener: LiveSessionListener) {
        self.listeners.write().push(listener);
    }

    fn emit_event(&self, event: LiveSessionEvent) {
        let listeners = self.listeners.read().clone();
        for listener in listeners {
            listener(&event);
        }
    }

    /// Open the socket and start the session. Resolves once the server started it.
    pub async fn connect(self: &Arc<Self>) -> anyhow::Result<()> {
        let endpoint = match &self.options.endpoint_override {
            Some(endpoint) => endpoint.clone(),
            None => resolve_live_endpoint()?,
        };
        let socket_options = build_realtime_socket_options(&endpoint);
        let socket = match connect_realtime_socket(&endpoint.url, &socket_options).await {
            Ok(socket) => socket,
            Err(err) => {
                let message = err.to_string();
                let host = url::Url::parse(&endpoint.url)
                    .map(|url| url_host(&url))
                    .unwrap_or_default();
                log_warn!(
                    json!({
                        "host": host,
                        "source": CONFIG.realtime_source.as_str(),
                        "status": handshake_status(&message),
                    }),
                    "[Meeting] Live handshake failed"
                );
                anyhow::bail!("Live connection failed: {message}");
            }
        };

        let read_weak = Arc::downgrade(self);
        let end_weak = Arc::downgrade(self);
        let running = run_realtime_socket(
            socket,
            move |read| {
                let Some(session) = read_weak.upgrade() else {
                    return false;
                };
                match read {
                    SocketRead::Text(text) => session.handle_message(text),
                    SocketRead::Failed(err) => {
                        log_error!(
                            json!({ "err": err_json(&err) }),
                            "[Meeting] Live socket error"
                        );
                    }
                }
                true
            },
            move |code, reason| {
                if let Some(session) = end_weak.upgrade() {
                    session.socket_closed(code, reason);
                }
            },
        );

        let (started_tx, started_rx) = oneshot::channel();
        {
            let mut state = self.state.lock();
            state.outbound = Some(running.outbound);
            state.reader = Some(running.reader);
            state.open = true;
            state.started = Some(started_tx);
            state.send(self.start_frame(&state.tools));
        }
        let _ = running.go.send(());

        let outcome =
            tokio::time::timeout(Duration::from_millis(START_TIMEOUT_MS), started_rx).await;
        let failure = match outcome {
            Ok(Ok(Ok(()))) => return Ok(()),
            Ok(Ok(Err(message))) => message,
            Ok(Err(_)) => "the session closed before it started".to_string(),
            Err(_) => "the session did not start in time".to_string(),
        };
        self.close();
        anyhow::bail!("Live session failed to start: {failure}")
    }

    /// The `session.start` frame: the voice model, its backend and the agent's tools.
    fn start_frame(&self, tools: &[RealtimeFunctionTool]) -> Value {
        let mut output = Map::new();
        if let Some(voice) = self.options.voice.as_deref().filter(|v| !v.is_empty()) {
            output.insert("voice".into(), Value::from(voice));
        }
        let mut session = Map::new();
        session.insert(
            "model".into(),
            Value::from(CONFIG.openai_live_model.clone()),
        );
        let (instructions, cut) = voice_instructions(&self.options.instructions);
        if cut {
            log_warn!(
                json!({ "bytes": self.options.instructions.len() }),
                "[Meeting] The agent's instructions are too long for the Live voice; it gets their start and end"
            );
        }
        session.insert("instructions".into(), Value::from(instructions));
        session.insert(
            "audio".into(),
            json!({
                "format": { "type": "audio/pcm", "rate": REALTIME_SAMPLE_RATE },
                "output": Value::Object(output),
            }),
        );
        session.insert(
            "delegation".into(),
            json!({ "type": "responses", "responses": self.backend_config(tools) }),
        );
        if let Some(opening) = self
            .options
            .opening_context
            .as_deref()
            .filter(|o| !o.is_empty())
        {
            session.insert(
                "input".into(),
                json!([{ "role": "user", "content": [{ "type": "input_text", "text": opening }] }]),
            );
        }
        json!({ "type": "session.start", "session": Value::Object(session) })
    }

    /// `delegation.responses`: the backend model, the agent's instructions and tools, and
    /// the deployment's reasoning effort.
    fn backend_config(&self, tools: &[RealtimeFunctionTool]) -> Value {
        let mut responses = Map::new();
        responses.insert(
            "model".into(),
            Value::from(CONFIG.openai_live_backend_model.clone()),
        );
        responses.insert(
            "instructions".into(),
            Value::from(self.options.instructions.clone()),
        );
        responses.insert("tools".into(), tools_config(tools));
        if let Some(effort) = CONFIG.openai_realtime_reasoning_effort {
            responses.insert("reasoning".into(), json!({ "effort": effort.as_str() }));
        }
        Value::Object(responses)
    }

    /// Replace the tools the backend can call, mid-call.
    pub fn set_tools(&self, tools: Vec<RealtimeFunctionTool>) {
        let mut state = self.state.lock();
        state.send(json!({
            "type": "session.update",
            "session": {
                "delegation": { "type": "responses", "responses": { "tools": tools_config(&tools) } },
            },
        }));
        state.tools = tools;
    }

    fn handle_message(&self, data: &str) {
        let Ok(event) = serde_json::from_str::<Value>(data) else {
            log_warn!("[Meeting] Live sent a frame that is not JSON");
            return;
        };
        let events = self.apply_event(&event);
        for event in events {
            self.emit_event(event);
        }
        #[cfg(test)]
        self.state
            .lock()
            .frames_handled
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }

    fn apply_event(&self, event: &Value) -> Vec<LiveSessionEvent> {
        let kind = str_field(event, "type").unwrap_or_default();
        match kind {
            "session.output_audio.delta" => str_field(event, "delta")
                .map(|delta| {
                    vec![LiveSessionEvent::Audio(Bytes::from(decode_base64_lenient(
                        delta,
                    )))]
                })
                .unwrap_or_default(),
            "session.input_transcript.delta" => str_field(event, "delta")
                .map(|delta| {
                    let start_ms = ms_field(event, "start_ms");
                    let said_in =
                        start_ms
                            .zip(ms_field(event, "end_ms"))
                            .map(|(start_ms, end_ms)| {
                                let given = &mut self.state.lock().given;
                                given.said_in(start_ms, end_ms, Instant::now())
                            });
                    vec![LiveSessionEvent::Heard {
                        text: delta.to_string(),
                        start_ms,
                        said_in,
                    }]
                })
                .unwrap_or_default(),
            "session.output_transcript.delta" => str_field(event, "delta")
                .map(|delta| {
                    vec![LiveSessionEvent::Said {
                        text: delta.to_string(),
                        start_ms: ms_field(event, "start_ms"),
                    }]
                })
                .unwrap_or_default(),
            "session.started" => {
                if let Some(started) = self.state.lock().started.take() {
                    let _ = started.send(Ok(()));
                }
                Vec::new()
            }
            "response.event" => self.apply_response_event(event),
            "session.usage.updated" => {
                self.record_seconds(event);
                Vec::new()
            }
            "session.closed" => {
                self.record_seconds(event);
                self.drop_socket();
                Vec::new()
            }
            "error" => {
                let message = event
                    .pointer("/error/message")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown error")
                    .to_string();
                if let Some(started) = self.state.lock().started.take() {
                    let _ = started.send(Err(message.clone()));
                }
                vec![LiveSessionEvent::ApiError { message }]
            }
            _ => Vec::new(),
        }
    }

    /// Record the seconds billed since the last report. The server reports the session's
    /// total, so a crash loses at most the seconds since the last report.
    fn record_seconds(&self, event: &Value) {
        let Some(total) = event.pointer("/usage/seconds").and_then(Value::as_i64) else {
            return;
        };
        let unrecorded = {
            let mut state = self.state.lock();
            let unrecorded = total - state.seconds;
            state.seconds = state.seconds.max(total);
            unrecorded
        };
        if unrecorded > 0 {
            record_realtime_seconds(
                &self.options.spend,
                &CONFIG.openai_live_model,
                unrecorded,
                VOICE_USD_PER_MINUTE,
            );
        }
    }

    /// Count an item a backend response added to the backend's input.
    fn note_backend_item(&self, item: &Value) {
        let state = self.state.lock();
        state.count(item);
        state.check_room();
    }

    /// Count the request a delegation starts with, once per delegation. When a response the
    /// session asked for arrives under a new delegation id, it counts an item it does not
    /// add, which errs toward room left over.
    fn note_delegation(&self, delegation_id: &str) {
        let mut state = self.state.lock();
        if delegation_id.is_empty() || state.delegations_seen.contains(delegation_id) {
            return;
        }
        state.delegations_seen.insert(delegation_id.to_string());
        state.input_items.set(state.input_items.get() + 1);
        state.check_room();
    }

    fn apply_response_event(&self, event: &Value) -> Vec<LiveSessionEvent> {
        let delegation_id = str_field(event, "delegation_id")
            .unwrap_or_default()
            .to_string();
        let Some(inner) = event.get("event") else {
            return Vec::new();
        };
        self.note_delegation(&delegation_id);
        match str_field(inner, "type").unwrap_or_default() {
            "response.output_item.done" => {
                let item = inner.get("item").unwrap_or(&Value::Null);
                self.note_backend_item(item);
                match str_field(item, "type").unwrap_or_default() {
                    "function_call" => self.note_function_call(&delegation_id, item),
                    _ => Vec::new(),
                }
            }
            kind @ ("response.completed" | "response.failed" | "response.incomplete") => {
                record_realtime_usage(
                    &self.options.spend,
                    &CONFIG.openai_live_backend_model,
                    inner.pointer("/response/usage"),
                );
                let mut events = self.response_ended(&delegation_id);
                // Every status but `completed`, as the Realtime session counts it.
                if kind != "response.completed" {
                    log_warn!(
                        json!({
                            "status": kind,
                            "error": inner.pointer("/response/error").cloned(),
                            "details": inner.pointer("/response/incomplete_details").cloned(),
                        }),
                        "[Meeting:Resp] Backend response did not complete"
                    );
                    events.push(LiveSessionEvent::ResponseFailed);
                }
                events
            }
            _ => Vec::new(),
        }
    }

    fn note_function_call(&self, delegation_id: &str, item: &Value) -> Vec<LiveSessionEvent> {
        let Some(call_id) = str_field(item, "call_id") else {
            return Vec::new();
        };
        let mut state = self.state.lock();
        state
            .delegations
            .entry(delegation_id.to_string())
            .or_default()
            .pending
            .insert(call_id.to_string());
        state
            .call_delegations
            .insert(call_id.to_string(), delegation_id.to_string());
        vec![LiveSessionEvent::FunctionCall(RealtimeFunctionCall {
            call_id: call_id.to_string(),
            name: str_field(item, "name").unwrap_or_default().to_string(),
            arguments_json: str_field(item, "arguments").unwrap_or_default().to_string(),
        })]
    }

    fn response_ended(&self, delegation_id: &str) -> Vec<LiveSessionEvent> {
        let mut state = self.state.lock();
        let Some(delegation) = state.delegations.get_mut(delegation_id) else {
            return vec![LiveSessionEvent::ResponseDone];
        };
        delegation.completed = true;
        state.continue_when_answered(delegation_id, INFERENCE_GATE.held());
        self.answer_after_gate(&mut state);
        Vec::new()
    }

    pub fn send_audio(&self, pcm24k: &[u8]) {
        if pcm24k.is_empty() {
            return;
        }
        self.state.lock().send_audio(pcm24k);
    }

    /// How much of the call's audio the model has been given, in ms.
    pub fn given_ms(&self) -> f64 {
        self.state.lock().given.ms
    }

    /// Something the voice model knows from now on, without saying it.
    pub fn send_context(&self, text: &str) {
        self.append("session.thinking.append", text);
    }

    /// Something the voice model acts on now; it can cut the current speech short.
    pub fn send_instruction(&self, text: &str) {
        self.append("session.instructions.append", text);
    }

    fn append(&self, kind: &str, text: &str) {
        self.state.lock().send(append_frame(kind, text));
    }

    /// Add a picture of the screen to the backend's input. Held while a function call waits
    /// for its output or an earlier item is held, and handed over right after the outputs,
    /// before the response continues. Answers `None`, and sends nothing, when the picture
    /// does not fit, since the backend refuses an input over its limit; otherwise whether it
    /// was sent now.
    pub fn send_screen_picture(&self, content: Vec<Value>) -> Option<bool> {
        self.send_pictures(content, Refused::Screen).ok()
    }

    /// `send_screen_picture` for an image a tool returned. The tool's failed result reports a
    /// refusal for its bytes.
    pub fn send_tool_image(&self, content: Vec<Value>) -> Option<bool> {
        self.send_pictures(content, Refused::ToolImage).ok()
    }

    /// `send_screen_picture` for the pictures of a recording. A refusal answers which room
    /// ran out, for the caller to tell the voice model about.
    pub fn send_recording(&self, content: Vec<Value>) -> Result<bool, NoRoom> {
        self.send_pictures(content, Refused::Recording)
    }

    fn send_pictures(&self, content: Vec<Value>, kind: Refused) -> Result<bool, NoRoom> {
        let item = json!({ "type": "message", "role": "user", "content": content });
        let mut state = self.state.lock();
        if let Err(room) = state.room_for(&item) {
            state.refuse(room, kind);
            return Err(room);
        }
        Ok(Self::add_backend_item(&mut state, item))
    }

    /// Give the backend a user message as a request and ask it to answer. Answers false, and
    /// sends nothing, when the message does not fit in the backend's input. While a backend
    /// response that called a function waits to continue, its continuation answers the
    /// message. While a secure takeover holds the inference gate (`held`), the answer waits
    /// for the gate to open.
    pub fn ask_backend(&self, content: Vec<Value>, held: bool) -> bool {
        let item = json!({ "type": "message", "role": "user", "content": content });
        let mut state = self.state.lock();
        if let Err(room) = state.room_for(&item) {
            state.refuse(room, Refused::Request);
            return false;
        }
        Self::add_backend_item(&mut state, item);
        if held || !state.delegations.is_empty() {
            state.answer_owed = true;
            if held {
                self.answer_after_gate(&mut state);
            }
        } else {
            state.request();
        }
        true
    }

    /// Ask for the response the gate held back once the gate opens and no backend response
    /// that called a function waits to continue. One task waits at a time.
    fn answer_after_gate(&self, state: &mut SessionState) {
        if !state.answer_owed || state.gate_waiter {
            return;
        }
        state.gate_waiter = true;
        let this = self.this.clone();
        tokio::spawn(async move {
            loop {
                let _ = INFERENCE_GATE.wait(None).await;
                let Some(this) = this.upgrade() else {
                    return;
                };
                let mut state = this.state.lock();
                if INFERENCE_GATE.held() {
                    continue;
                }
                state.gate_waiter = false;
                if state.answer_owed && state.delegations.is_empty() {
                    state.request();
                }
                return;
            }
        });
    }

    fn add_backend_item(state: &mut SessionState, item: Value) -> bool {
        // Behind held items too, so the backend reads the items in the order given.
        if !state.call_delegations.is_empty() || !state.held_items.is_empty() {
            state.held_items.push(item);
            return false;
        }
        state.send(json!({ "type": "response.item.create", "item": item }));
        true
    }

    /// Play recorded audio to the voice model, which hears it as if it were said now.
    pub fn replay_audio(&self, pcm24k: &[u8]) {
        let mut state = self.state.lock();
        for chunk in pcm24k.chunks(REPLAY_CHUNK_BYTES) {
            state.send_audio(chunk);
        }
    }

    /// Start a backend response on what it has been given.
    pub fn request_response(&self) {
        self.state.lock().request();
    }

    /// Hand a function call's output back; the backend continues once its response's
    /// calls all have one.
    pub fn send_function_output(&self, call_id: &str, output: &str) {
        self.send_function_output_unless_held(call_id, output, INFERENCE_GATE.held());
    }

    /// `send_function_output`, with the gate read by the caller.
    pub(crate) fn send_function_output_unless_held(&self, call_id: &str, output: &str, held: bool) {
        let mut state = self.state.lock();
        let Some(delegation_id) = state.call_delegations.remove(call_id) else {
            return;
        };
        state.send(json!({
            "type": "response.item.create",
            "item": { "type": "function_call_output", "call_id": call_id, "output": output },
        }));
        if let Some(delegation) = state.delegations.get_mut(&delegation_id) {
            delegation.pending.remove(call_id);
        }
        state.continue_when_answered(&delegation_id, held);
        self.answer_after_gate(&mut state);
    }

    /// The seconds the voice model has been billed for so far.
    pub fn seconds(&self) -> i64 {
        self.state.lock().seconds
    }

    /// The backend's input so far, in bytes and items, and the messages it had no room for.
    pub fn backend_input(&self) -> (usize, usize, i64) {
        let state = self.state.lock();
        (
            state.input_bytes.get(),
            state.input_items.get(),
            state.refused.get(),
        )
    }

    pub fn is_open(&self) -> bool {
        let state = self.state.lock();
        state.open && !state.closed
    }

    /// End the session: ask the server to close it, and drop the socket once it has or the
    /// wait runs out. The session stays alive until then, so the close and the billed
    /// seconds are read even when its owner lets go at once.
    pub fn close(&self) {
        {
            let mut state = self.state.lock();
            if !state.open || state.closed {
                return;
            }
            state.closing = true;
            state.send(json!({ "type": "session.close" }));
        }
        let Some(session) = self.this.upgrade() else {
            return;
        };
        tokio::spawn(async move {
            session.wait_closed(CLOSE_TIMEOUT_MS).await;
            session.drop_socket();
            // A server that never answers the WebSocket close is dropped too, and the close
            // is reported then, as `RealtimeSession::close` does.
            session.wait_closed(CLOSE_TIMEOUT_MS).await;
            let Some(reader) = session.state.lock().reader.take() else {
                return;
            };
            reader.abort();
            session.socket_closed(1006, String::new());
        });
    }

    /// Wait up to `ms` for the socket to close.
    async fn wait_closed(&self, ms: u64) {
        let deadline = tokio::time::Instant::now() + Duration::from_millis(ms);
        while self.is_open() && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    fn drop_socket(&self) {
        let state = self.state.lock();
        if let Some(outbound) = &state.outbound {
            let _ = outbound.send(Message::Close(Some(CloseFrame {
                code: CloseCode::Normal,
                reason: "session ended".into(),
            })));
        }
    }

    fn socket_closed(&self, code: u16, reason: String) {
        let seconds = {
            let mut state = self.state.lock();
            state.closed = true;
            state.open = false;
            state.outbound = None;
            state.reader = None;
            if let Some(started) = state.started.take() {
                let _ = started.send(Err(format!("the socket closed (code {code})")));
            }
            state.seconds
        };
        log_info!("[Meeting] Live session closed after {}s of voice", seconds);
        let reason = if reason.is_empty() {
            format!("code {code}")
        } else {
            reason
        };
        self.emit_event(LiveSessionEvent::Closed { reason });
    }

    #[cfg(test)]
    pub(crate) fn frame_counts(&self) -> (usize, usize) {
        use std::sync::atomic::Ordering;
        let state = self.state.lock();
        (
            state.frames_sent.load(Ordering::SeqCst),
            state.frames_handled.load(Ordering::SeqCst),
        )
    }
}

/// The voice model's instructions: the agent's, then `DELEGATION_RULE`, and whether they
/// were cut. Over the budget, the middle is cut on whole lines, keeping the start, where
/// the agent's identity is, and the end, where the call's own instructions are. The
/// backend always has the whole text.
fn voice_instructions(instructions: &str) -> (String, bool) {
    let budget = VOICE_INSTRUCTIONS_MAX_BYTES
        - DELEGATION_RULE.len()
        - VOICE_INSTRUCTIONS_CUT.len()
        - "\n\n\n\n".len();
    if instructions.len() <= budget {
        return (format!("{instructions}\n\n{DELEGATION_RULE}"), false);
    }
    // Newline offsets are always character boundaries.
    let bytes = instructions.as_bytes();
    let head_end = bytes[..budget / 3]
        .iter()
        .rposition(|&b| b == b'\n')
        .unwrap_or(0);
    let tail_from = bytes.len() - (budget - head_end);
    let tail_start = bytes[tail_from..]
        .iter()
        .position(|&b| b == b'\n')
        .map_or(bytes.len(), |at| tail_from + at + 1);
    let cut = format!(
        "{}\n{VOICE_INSTRUCTIONS_CUT}\n{}\n\n{DELEGATION_RULE}",
        &instructions[..head_end],
        &instructions[tail_start..]
    );
    (cut, true)
}

fn tools_config(tools: &[RealtimeFunctionTool]) -> Value {
    Value::Array(
        tools
            .iter()
            .map(|t| {
                json!({
                    "type": "function",
                    "name": t.name,
                    "description": t.description,
                    "parameters": t.parameters,
                    // Keeps the optional fields of a schema optional, as in a chat turn.
                    "strict": false,
                })
            })
            .collect(),
    )
}

fn ms_field(event: &Value, key: &str) -> Option<f64> {
    event.get(key).and_then(Value::as_f64)
}

fn str_field<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

#[cfg(test)]
pub(crate) mod tests;
