//! The call server's socket: one group's voice call, with this agent on it.
//!
//! The call server opens one per call, on the port the delivery service posts to. It says
//! `voice_start` first, and gets `voice_state`, or `voice_error` and the end of the socket.
//! From `live` on it sends everyone but this agent as one channel of sound, silence included,
//! with who speaks ahead of it, and gets the agent's speech, its captions, what was said and
//! whether the agent works. `docs/groups.md` describes the frames.
//!
//! The call ends with the socket, on `voice_stop`, and when nothing has come for `SILENCE`.
//! The socket ends with the call.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use axum::extract::ws::{CloseFrame, Message, WebSocket};
use bytes::Bytes;
use futures::stream::SplitSink;
use futures::{SinkExt, StreamExt};
use serde_json::{Map, Value, json};
use tokio::sync::{Notify, mpsc};
use tokio::time::Instant;

use crate::config::CONFIG;
use crate::protocol::chat_protocol::{DirectFrame, is_uuid};
use crate::services::groups::group_service::GROUP_SERVICE;
use crate::services::inbound_message_service::STARTING;
use crate::services::voice::call_participants::CallParticipants;
use crate::services::voice::group_call::{GroupCall, VoiceSaid};
use crate::services::voice::socket_audio::{AudioBacklog, SocketAudioChannel};
use crate::services::voice::voice_chat_service::{
    StartVoiceChatInput, VOICE_CHAT_SERVICE, VoiceChatEndStatus, VoiceChatLiveInfo,
    VoiceChatSignal, VoiceChatState, VoiceListeningMode,
};
use crate::services::voice::voice_frames::{caption_frame, error_frame, state_frame};
use crate::services::voice::voice_turns::{CaptionRole, VoiceCaption};
use crate::{log_debug, log_info, log_warn};

/// How long the call server can send nothing at all before the call ends. Its sound has no
/// gap, so it is gone by then.
const SILENCE: Duration = Duration::from_millis(if cfg!(test) { 400 } else { 15_000 });

/// How long the last frames have to leave before the connection is dropped.
const LAST_FRAMES: Duration = Duration::from_secs(5);

/// The close code of a socket whose call is over.
const NORMAL_CLOSURE: u16 = 1000;

const NOT_IN_GROUP: &str = "This agent is not in that group.";

/// The sending side of the socket, and the voice service's way to answer the call server.
struct CallServer {
    /// Frames for the writer task, which owns the socket's sink.
    outbound: mpsc::UnboundedSender<Message>,
    /// Bytes handed to the writer and not yet written.
    unsent: Arc<AtomicUsize>,
    /// Cleared once the socket is lost, so what was said is not taken as sent.
    open: AtomicBool,
    /// Whether the call is live, and so the socket's sound is this call's.
    live: AtomicBool,
    ended: Notify,
    backlog: AudioBacklog,
}

fn size_of(message: &Message) -> usize {
    match message {
        Message::Text(text) => text.len(),
        Message::Binary(data) => data.len(),
        _ => 0,
    }
}

impl CallServer {
    /// Answers whether the frame was queued on an open socket.
    fn queue(&self, message: Message) -> bool {
        if !self.open.load(Ordering::SeqCst) {
            return false;
        }
        self.unsent.fetch_add(size_of(&message), Ordering::SeqCst);
        self.outbound.send(message).is_ok()
    }

    fn send(&self, frame: &DirectFrame) -> bool {
        match serde_json::to_string(frame) {
            Ok(text) => self.queue(Message::Text(text.into())),
            Err(error) => {
                log_warn!("[GroupCall] Could not write a frame: {error}");
                false
            }
        }
    }
}

impl SocketAudioChannel for CallServer {
    fn send_audio(&self, pcm: Bytes) {
        if self.backlog.has_room(self.unsent.load(Ordering::SeqCst)) {
            self.queue(Message::Binary(pcm));
        }
    }

    fn send_clear(&self) {
        self.send(&DirectFrame::VoiceClear);
    }
}

impl VoiceChatSignal for CallServer {
    fn state(&self, state: VoiceChatState, info: Option<VoiceChatLiveInfo>) {
        // Set ahead of the frame, which the call server answers with sound.
        self.live
            .store(state == VoiceChatState::Live, Ordering::SeqCst);
        self.send(&state_frame(state, info));
        if state == VoiceChatState::Ended {
            self.ended.notify_one();
        }
    }

    /// Logged as well, since the call server does not log it.
    fn error(&self, message: &str) {
        log_warn!("[GroupCall] Refused or ended a call: {message}");
        self.send(&error_frame(message));
    }

    /// Words nobody can be named for are an unknown speaker's.
    fn caption(&self, caption: &VoiceCaption) {
        let mut caption = caption.clone();
        if caption.role == CaptionRole::User {
            caption.participant.get_or_insert_default();
        }
        self.send(&caption_frame(&caption));
    }

    fn screen_share(&self, sharing: bool) {
        self.send(&DirectFrame::VoiceScreen {
            payload: json!({ "sharing": sharing }),
        });
    }

    fn said(&self, said: &VoiceSaid) -> bool {
        self.send(&DirectFrame::VoiceSaid {
            payload: json!(said),
        })
    }

    fn working(&self, working: bool) {
        self.send(&DirectFrame::VoiceWorking {
            payload: json!({ "working": working }),
        });
    }
}

/// A frame of the call server's.
#[derive(Debug, Clone, PartialEq)]
enum CallFrame {
    Start(Map<String, Value>),
    Participants(Map<String, Value>),
    Speaking(Map<String, Value>),
    Stop,
}

/// Read a text frame, `{ type, payload }`. `None` for one this runtime does not know, which a
/// later call server can send.
fn read_frame(text: &str) -> Option<CallFrame> {
    let mut frame: Map<String, Value> = serde_json::from_str(text).ok()?;
    let payload = match frame.remove("payload") {
        Some(Value::Object(payload)) => payload,
        _ => Map::new(),
    };
    match frame.get("type")?.as_str()? {
        "voice_start" => Some(CallFrame::Start(payload)),
        "voice_participants" => Some(CallFrame::Participants(payload)),
        "voice_speaking" => Some(CallFrame::Speaking(payload)),
        "voice_stop" => Some(CallFrame::Stop),
        _ => None,
    }
}

/// Read a `voice_start` and find its group. Fails with the words of the `voice_error`.
async fn call_of(
    payload: &Map<String, Value>,
    signal: Arc<CallServer>,
) -> anyhow::Result<StartVoiceChatInput> {
    let agent_id = CONFIG
        .agent_id()
        .filter(|id| !id.is_empty())
        .ok_or_else(|| anyhow::anyhow!(STARTING))?;
    let id = |key: &str| -> anyhow::Result<String> {
        payload
            .get(key)
            .and_then(Value::as_str)
            .filter(|id| is_uuid(id))
            .map(str::to_string)
            .ok_or_else(|| anyhow::anyhow!("{key} must be a uuid"))
    };
    let (group_id, call_id) = (id("groupId")?, id("callId")?);
    let participants = CallParticipants::read(payload).map_err(anyhow::Error::msg)?;
    let group = GROUP_SERVICE
        .find(&group_id)
        .await?
        .filter(|group| !group.removed)
        .ok_or_else(|| anyhow::anyhow!(NOT_IN_GROUP))?;
    let chat = GROUP_SERVICE
        .chat_of(&group.thread_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!(NOT_IN_GROUP))?;
    Ok(StartVoiceChatInput {
        user_id: CONFIG.owner_user_id(),
        agent_id,
        thread_id: Some(group.thread_id.clone()),
        mode: Some(VoiceListeningMode::Addressed),
        signal,
        surface: None,
        computer: false,
        sample_rate: None,
        screen: None,
        greeting: None,
        user_screen: false,
        sender: None,
        group: Some(GroupCall::new(
            group_id,
            call_id,
            group.thread_id,
            chat.title,
            payload.get("screenShare") == Some(&Value::Bool(true)),
            participants,
        )),
    })
}

/// Open the call, and answer the number of its session. Every refusal is told on the socket.
async fn open_call(payload: Map<String, Value>, server: Arc<CallServer>) -> Option<u64> {
    match call_of(&payload, server.clone()).await {
        Ok(input) => {
            if let Some(group) = &input.group {
                log_info!(
                    json!({ "groupId": group.group_id, "callId": group.call_id }),
                    "[GroupCall] Joining a call"
                );
            }
            VOICE_CHAT_SERVICE.start(input).await
        }
        Err(refusal) => {
            server.error(&refusal.to_string());
            None
        }
    }
}

/// End session `call` and no other. On a task of its own, so it ends whole whatever becomes of
/// the socket.
fn end_call(call: u64, status: VoiceChatEndStatus, reason: &'static str) {
    tokio::spawn(VOICE_CHAT_SERVICE.end(call, status, reason));
}

/// Write what the voice service queued, in order, until the socket is lost or closed.
async fn write_frames(
    mut sink: SplitSink<WebSocket, Message>,
    mut queue: mpsc::UnboundedReceiver<Message>,
    unsent: Arc<AtomicUsize>,
) {
    while let Some(message) = queue.recv().await {
        let size = size_of(&message);
        let closing = matches!(message, Message::Close(_));
        let written = sink.send(message).await;
        unsent.fetch_sub(size, Ordering::SeqCst);
        if written.is_err() || closing {
            return;
        }
    }
}

/// Carry one call. The caller has checked who opened the socket.
pub async fn serve_call(socket: WebSocket) {
    let (sink, mut stream) = socket.split();
    let (outbound, queue) = mpsc::unbounded_channel::<Message>();
    let unsent = Arc::new(AtomicUsize::new(0));
    let mut writer = tokio::spawn(write_frames(sink, queue, unsent.clone()));
    let server = Arc::new(CallServer {
        outbound,
        unsent,
        open: AtomicBool::new(true),
        live: AtomicBool::new(false),
        ended: Notify::new(),
        backlog: AudioBacklog::default(),
    });
    log_info!("[GroupCall] The call server connected");

    // The start in progress, and then the number of the session it opened.
    let mut starting: Option<tokio::task::JoinHandle<Option<u64>>> = None;
    let mut call: Option<u64> = None;
    let mut started = false;
    // What came while the call started: the last list of participants, and a stop.
    let mut joined: Option<CallParticipants> = None;
    let mut stopped = false;
    let mut ending = false;
    // The close frame: this side's, or the call server's own sent back.
    let mut close = Some(CloseFrame {
        code: NORMAL_CLOSURE,
        reason: "".into(),
    });
    let mut heard_at = Instant::now();
    loop {
        let message = tokio::select! {
            biased;
            opened = async { starting.as_mut().expect("a start").await }, if starting.is_some() => {
                starting = None;
                call = opened.ok().flatten();
                let Some(call) = call else {
                    break;
                };
                heard_at = Instant::now();
                if let Some(participants) = joined.take() {
                    VOICE_CHAT_SERVICE.set_participants(call, participants);
                }
                if stopped {
                    ending = true;
                    end_call(call, VoiceChatEndStatus::Completed, "the call server ended the call");
                }
                continue;
            }
            () = server.ended.notified() => break,
            // Sound comes only once the call is live, so a start has all the time it takes.
            () = tokio::time::sleep_until(heard_at + SILENCE), if starting.is_none() && !ending => {
                let Some(call) = call else {
                    server.error("The call server did not start the call.");
                    break;
                };
                ending = true;
                end_call(call, VoiceChatEndStatus::Disconnected, "the call server went silent");
                continue;
            }
            message = stream.next() => message,
        };
        heard_at = Instant::now();
        match message {
            None | Some(Err(_)) => {
                writer.abort();
                break;
            }
            Some(Ok(Message::Close(frame))) => {
                close = frame;
                break;
            }
            Some(Ok(Message::Binary(pcm))) => {
                if server.live.load(Ordering::SeqCst) {
                    VOICE_CHAT_SERVICE.push_audio(pcm);
                }
            }
            Some(Ok(Message::Text(text))) => match read_frame(&text) {
                Some(CallFrame::Start(_)) if started => {
                    log_warn!("[GroupCall] The call server started a call twice on one socket");
                }
                Some(CallFrame::Start(payload)) => {
                    started = true;
                    starting = Some(tokio::spawn(open_call(payload, server.clone())));
                }
                // Taken here and not on a task, so it keeps its place in the audio around it.
                Some(CallFrame::Speaking(payload)) => {
                    if server.live.load(Ordering::SeqCst) {
                        VOICE_CHAT_SERVICE.set_speaking(&payload);
                    }
                }
                Some(CallFrame::Participants(payload)) => {
                    match (CallParticipants::read(&payload), call) {
                        (Ok(participants), Some(call)) => {
                            VOICE_CHAT_SERVICE.set_participants(call, participants)
                        }
                        (Ok(participants), None) => joined = Some(participants),
                        (Err(error), _) => log_warn!(
                            "[GroupCall] Could not read who is on the call, so the last list stays: {error}"
                        ),
                    }
                }
                Some(CallFrame::Stop) => match call {
                    Some(call) => {
                        ending = true;
                        end_call(
                            call,
                            VoiceChatEndStatus::Completed,
                            "the call server ended the call",
                        );
                    }
                    None if starting.is_some() => stopped = true,
                    None => break,
                },
                None => log_debug!("[GroupCall] Ignored a frame this runtime does not know"),
            },
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
        }
    }

    // Everything said before this is in the queue. What is said from here on has nowhere to go.
    server.queue(Message::Close(close));
    server.open.store(false, Ordering::SeqCst);
    // The socket can go first. A start still in progress is then over once it has opened.
    if let Some(starting) = starting {
        call = starting.await.ok().flatten();
    }
    if let Some(call) = call {
        end_call(
            call,
            VoiceChatEndStatus::Disconnected,
            "the call server disconnected",
        );
    }
    if tokio::time::timeout(LAST_FRAMES, &mut writer)
        .await
        .is_err()
    {
        writer.abort();
    }
    log_info!("[GroupCall] The call server's socket closed");
}

#[cfg(test)]
pub(crate) mod tests;
