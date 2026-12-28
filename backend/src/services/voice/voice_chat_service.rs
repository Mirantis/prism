//! Owns the agent's side of a browser voice chat, start to finish.
//!
//! One session per runtime, and never at the same time as a meeting: both owners take
//! `VOICE_SESSION_LOCK`, because the agent has one voice. The lock is held for exactly as
//! long as this service is not `idle`, so the places that word is written are the places
//! the lock is released.
//!
//! It has three surfaces, and the session is the same on each. A client on the chat
//! socket sends its audio on the socket it already has. The Computer page has a socket of its own,
//! because it also carries a computer's screen, and asks for that computer here. The call
//! server of a group's call has one too (`group_call_socket`), and its call has no caller.
//!
//! A call continues the text conversation it was started from: the session opens with
//! the end of that conversation, what is said and every tool call are stored in it as
//! they happen (`voice_turns`), and the call holds the thread's turn, so a message sent
//! there during the call is answered by voice. A group's call does the same in the group's
//! conversation, except that its words go to the call server (`group_call`).
//!
//! Signalling is somebody else's job. This service is handed a `VoiceChatSignal` to talk
//! back through, so the socket the client is on stays somebody else's to own.
//!
//! The audio travels on that same socket. There is nothing to negotiate and nothing to
//! reach, so a session is live as soon as it is built — which is why a hosted runtime can
//! carry a call at all: it has no inbound path for media, and a peer connection needed
//! one.

use std::sync::{Arc, LazyLock, Weak};

use bytes::Bytes;
use indexmap::IndexMap;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::config::{CONFIG, ThreadMode};
use crate::db::models::ThreadSource;
use crate::lib::forwarded_sender::ForwardedSender;
use crate::lib::log_redaction::err_json;
use crate::lib::realtime_providers::get_realtime_provider::get_realtime_provider;
use crate::lib::realtime_providers::speaker_timeline::ParticipantKind;
use crate::lib::realtime_providers::voice_session::{
    GroupVoices, ResponseMode, VoiceSession, VoiceSessionOptions, mean_gate_latency_ms,
};
use crate::lib::realtime_providers::voice_transcript::VoiceTranscript;
use crate::lib::telemetry::track_event;
use crate::prompts::voice_chat_prompt::GroupOnCall;
use crate::services::computer::agent_computer::{AgentComputer, ModelChannel};
use crate::services::computer::computer_access::{ComputerCaller, ComputerUse};
use crate::services::computer::computer_help_service::COMPUTER_HELP_SERVICE;
use crate::services::computer::computer_service::COMPUTER_SERVICE;
use crate::services::computer::computer_tools::ComputerDesktop;
use crate::services::computer::picture_stream::ScreenFrame;
use crate::services::computer::supported::has_computer;
use crate::services::conversation_service::CONVERSATION_SERVICE;
use crate::services::extensions::tool_hooks::with_tool_hooks;
use crate::services::groups::group_threads::active_group;
use crate::services::meeting::audio_playback::clock_ms;
use crate::services::meeting::realtime_usage::{RealtimePurpose, RealtimeSpend};
use crate::services::meeting::tool_bridge::{
    MeetingToolBridgeInput, prepare_meeting_tools, voice_hook_run,
};
use crate::services::voice::agent_voice::voice_for_agent;
use crate::services::voice::call_computer::{CallComputer, desktop_size, offers_user_screen};
use crate::services::voice::call_participants::CallParticipants;
use crate::services::voice::group_call::{GroupCall, GroupCallTurns, VoiceSaid};
use crate::services::voice::realtime_tools::{RealtimeToolsOptions, prepare_realtime_tools};
use crate::services::voice::screen_recording::{
    RecordingEndReason, RecordingResult, ScreenRecording, ScreenRecordingOptions, format_offset,
};
use crate::services::voice::screen_share::with_screen_share;
use crate::services::voice::socket_audio::{
    SocketAudio, SocketAudioChannel, SocketAudioEvents, VOICE_AUDIO_FORMAT, is_audio_frame_usable,
    max_frame_bytes,
};
use crate::services::voice::voice_chat_tools::{
    VOICE_CHAT_TRUNCATION_GUIDANCE, prepare_voice_chat_tools, with_working,
};
use crate::services::voice::voice_instructions::{
    DesktopSize, VoiceCall, VoiceCallComputer, VoiceInstructionsInput, build_voice_instructions,
};
use crate::services::voice::voice_session_lock::{VOICE_SESSION_LOCK, VoiceSessionKind};
use crate::services::voice::voice_turns::{
    ConversationTurns, ThreadHold, TurnStore, TypedIn, VoiceCaption, VoiceTurns,
};
use crate::tools::computer::{VoiceChannel, get_computer_tools};
use crate::{log_error, log_info, log_warn};

/// A recording of the user's own screen, as the Computer page sends it: it began, a
/// picture the page kept with the offset it was taken at, and the end. The pictures arrive
/// together, before the end.
///
/// They come in on the screen's socket, because that is the socket the page has, and they
/// are answered here rather than by the computer: a recording is part of the call the page
/// started, and the desktop outlives any one call.
///
/// The fields are what the page sent, unchecked: `at` and `ms` are read as JavaScript's
/// `Number()` reads them, and `reason` through `end_reason`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RecordingFrame {
    RecordingStarted,
    RecordingFrame {
        #[serde(default)]
        data: Value,
        #[serde(default)]
        at: Value,
    },
    RecordingStopped {
        #[serde(default)]
        ms: Value,
        #[serde(default)]
        reason: Value,
    },
    RecordingCancelled,
}

/// Whether a page frame is one of those, so the socket knows where to send it.
pub fn is_recording_frame(kind: &Value) -> bool {
    kind.as_str()
        .map(|kind| kind.starts_with("recording_"))
        .unwrap_or(false)
}

/// The reason a page states for ending a recording, or `user` for anything else it says.
fn end_reason(reason: &Value) -> RecordingEndReason {
    match reason.as_str() {
        Some("limit") => RecordingEndReason::Limit,
        Some("share_ended") => RecordingEndReason::ShareEnded,
        _ => RecordingEndReason::User,
    }
}

/// What the model is told when a recording starts, so it waits rather than talking over it.
const RECORDING_STARTED_NOTE: &str = concat!(
    "Your user is recording their screen and talking through what they are doing. You will ",
    "be given the whole recording when they stop, so say nothing until then — you cannot ",
    "hear them while it runs."
);

/// And when the page carrying one goes away, so it stops waiting for it.
const RECORDING_LOST_NOTE: &str = concat!(
    "Your user was recording their screen, and the page showing it went away before they ",
    "finished. The recording is gone and you will not be given it. You can hear them again ",
    "now, so carry on with them."
);

/// What the model is told when its user starts sharing their screen, and when they stop.
const SHARE_STARTED_NOTE: &str = "Your user has just started sharing their screen with you. Call computer_user_screen whenever you want to look at it, and do look when they refer to something on it.";
const SHARE_STOPPED_NOTE: &str = "Your user has stopped sharing their screen.";

/// What the model is told a recording is, before the segments of it arrive.
fn recording_note(result: &RecordingResult) -> String {
    let pictures = if result.frames == 1 {
        "1 picture".to_string()
    } else {
        format!("{} pictures", result.frames)
    };
    format!(
        "Your user recorded their own screen for {} and has just handed it to you. What follows is that recording in order: the pictures are their screen as it changed ({}), and the voice is theirs, recorded while they worked rather than said to you now. Watch it through, then answer them about it in a sentence or two.{}",
        format_offset(result.ms),
        pictures,
        if result.reason == RecordingEndReason::Limit {
            " The recording stopped at its length limit, so it may end in the middle of something."
        } else {
            ""
        }
    )
}

/// What the client is told about the session it asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceChatState {
    Live,
    Ended,
}

impl VoiceChatState {
    pub fn as_str(self) -> &'static str {
        match self {
            VoiceChatState::Live => "live",
            VoiceChatState::Ended => "ended",
        }
    }
}

/// Which client asked for the session.
///
/// The two are the same call. This says which one holds the voice, so a second request
/// from the same surface can take it over — a reloaded page is the ordinary case — while
/// a request from the other one is refused and told why.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceChatSurface {
    Chat,
    Computer,
    /// The call server of a group's call.
    Group,
}

impl VoiceChatSurface {
    pub fn as_str(self) -> &'static str {
        match self {
            VoiceChatSurface::Chat => "chat",
            VoiceChatSurface::Computer => "computer",
            VoiceChatSurface::Group => "group",
        }
    }
}

/// What a live session has, told to the client alongside `live`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoiceChatLiveInfo {
    /// Whether the runtime owns the screen it is streaming, so the client may take the
    /// pointer and keyboard on it. False on a host with a display of its own, where the
    /// agent's browser is a window among the operator's.
    pub desktop: bool,
}

/// How the service answers the client, and how the agent's audio reaches it.
///
/// `send_audio` and `send_clear` are the audio half; the rest is the session's state.
pub trait VoiceChatSignal: SocketAudioChannel {
    /// The session is up, or it is over.
    fn state(&self, state: VoiceChatState, info: Option<VoiceChatLiveInfo>);
    /// Why the session could not start, or could not continue.
    fn error(&self, message: &str);
    /// The words of an utterance in progress, for the client to show until its row arrives.
    fn caption(&self, caption: &VoiceCaption);
    /// Whether the agent shares its screen now, on a group's call whose call server can show it.
    fn screen_share(&self, _sharing: bool) {}
    /// Something was said on a group's call, for the call server to store. Answers whether it
    /// was sent.
    fn said(&self, _said: &VoiceSaid) -> bool {
        false
    }
    /// Whether a tool call of the agent runs, on a group's call.
    fn working(&self, _working: bool) {}
}

/// Where the agent's screen and the sound of its desktop go.
///
/// A second transport rather than the voice signal, because the screen is video several
/// times a second and the conversation is not: behind a burst of it a control frame would
/// wait. A client attaches one after its call is live, and detaching stops the capture.
pub trait ComputerClient: Send + Sync {
    /// The agent's screen: how it is encoded, then each picture of it.
    fn screen(&self, frame: ScreenFrame);
    /// What the agent's desktop is playing, pcm16 at the session's rate.
    fn audio(&self, pcm: Bytes);
}

/// This mode determines if the agent will always respond or only if addressed.
///
/// `Open` is a conversation: one person is talking to the agent, so everything the
/// microphone hears is meant for it and every utterance is answered at its turn
/// boundary. `Addressed` is a room: a phone on a table with several people around it,
/// where most of what is said is said to somebody else, so each utterance is put to
/// the addressed gate and only the ones aimed at the agent are answered.
///
/// `auto` is not offered: it resolves from a participant count, and one mixed microphone
/// yields none. The client states which of the two it wants.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceListeningMode {
    #[default]
    Open,
    Addressed,
}

impl VoiceListeningMode {
    pub fn as_str(self) -> &'static str {
        match self {
            VoiceListeningMode::Open => "open",
            VoiceListeningMode::Addressed => "addressed",
        }
    }

    /// The response policy's mode for this listening mode.
    pub fn response_mode(self) -> ResponseMode {
        match self {
            VoiceListeningMode::Open => ResponseMode::Open,
            VoiceListeningMode::Addressed => ResponseMode::Addressed,
        }
    }
}

/// The size of the rectangle a client shows the computer's screen in, in device pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScreenRect {
    pub width: i64,
    pub height: i64,
}

#[derive(Clone)]
pub struct StartVoiceChatInput {
    pub user_id: String,
    pub agent_id: String,
    /// The thread the call was started from. In single-thread mode the call continues the
    /// one conversation whatever this says.
    pub thread_id: Option<String>,
    /// Defaults to `Open` — a client that says nothing is holding a phone to its ear.
    pub mode: Option<VoiceListeningMode>,
    pub signal: Arc<dyn VoiceChatSignal>,
    /// Which client asked. Defaults to the chat socket, the one that came first.
    pub surface: Option<VoiceChatSurface>,
    /// Open a computer for the agent to work on, and give it the tools that act on it.
    ///
    /// The computer comes up before anything else is built: it is the slow part, and a
    /// client that asked for one and cannot have it should be told before the session costs
    /// anything. Its screen starts streaming as soon as it opens, so the client has a
    /// picture while the model is still connecting.
    pub computer: bool,
    /// What the client speaks, in and out. Defaults to the model's own rate.
    pub sample_rate: Option<u32>,
    /// The size of the rectangle the client shows the computer's screen in, in its own
    /// device pixels, so the screen comes up at the size it will be drawn at.
    ///
    /// A client that says nothing gets a default and may resize later; a client with no
    /// computer has nothing to size.
    pub screen: Option<ScreenRect>,
    /// Said as soon as the session is live. Left out, the agent waits to be spoken to.
    pub greeting: Option<String>,
    /// The client can send pictures of its user's screen, so a call from the chat on a runtime
    /// with a computer offers `computer_user_screen` and screen recordings.
    pub user_screen: bool,
    /// The person on the call, as their connection names them.
    pub sender: Option<ForwardedSender>,
    /// The group's call this is, for the surface `Group`. `thread_id` is its conversation.
    pub group: Option<Arc<GroupCall>>,
}

/// How a session ended, as reported in telemetry.
///
/// `Completed` is the client asking, or the runtime shutting down under it. `Disconnected`
/// is the client's socket going away, which its owner tells this service — from here the
/// two are the same act. `Error` is the session dying on its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceChatEndStatus {
    #[default]
    Completed,
    Disconnected,
    Error,
}

impl VoiceChatEndStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            VoiceChatEndStatus::Completed => "completed",
            VoiceChatEndStatus::Disconnected => "disconnected",
            VoiceChatEndStatus::Error => "error",
        }
    }
}

/// The service's lifecycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ServiceState {
    Idle,
    Starting,
    Live,
    Ending,
}

struct VoiceChatServiceState {
    state: ServiceState,
    /// Bumped by every ending, so a late event belonging to a session that is over cannot
    /// act — and so `stop()` can cancel a start that is still several awaits from done.
    epoch: u64,
    transport: Option<Arc<SocketAudio>>,
    conversation: Option<Arc<dyn VoiceSession>>,
    computer: Option<Arc<AgentComputer>>,
    computer_use: Option<Arc<ComputerUse>>,
    /// The user's recording of their own screen. Built for a call that can be shown that screen.
    recording: Option<Arc<Mutex<ScreenRecording>>>,
    /// Which client's socket the running recording came in on, so its loss is noticed.
    recording_client: Option<String>,
    signal: Option<Arc<dyn VoiceChatSignal>>,
    user_id: Option<String>,
    /// The group's call this is, from the start of the session.
    group: Option<Arc<GroupCall>>,
    /// Where the call's turns are stored, for a call that continues a stored conversation.
    turns: Option<Arc<VoiceTurns>>,
    /// The call's turn on that conversation.
    hold: Option<ThreadHold>,
    /// Epoch ms.
    started_at: Option<i64>,
    /// Held for the ending event: the gate numbers below mean nothing without it.
    mode: VoiceListeningMode,
    /// Held for the same reason, and read by a second client deciding whether to take over.
    started_from: VoiceChatSurface,
    /// The rate this session speaks, which the client opens its own audio at.
    rate: u32,
}

pub struct VoiceChatService {
    state: Mutex<VoiceChatServiceState>,
}

impl Default for VoiceChatService {
    fn default() -> Self {
        Self::new()
    }
}

impl VoiceChatServiceState {
    /// The group's call that runs now, with its session.
    fn group_session(&self) -> Option<(Arc<GroupCall>, Arc<dyn VoiceSession>)> {
        self.group.clone().zip(self.conversation.clone())
    }
}

impl VoiceChatService {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(VoiceChatServiceState {
                state: ServiceState::Idle,
                epoch: 0,
                transport: None,
                conversation: None,
                computer: None,
                computer_use: None,
                recording: None,
                recording_client: None,
                signal: None,
                user_id: None,
                group: None,
                turns: None,
                hold: None,
                started_at: None,
                mode: VoiceListeningMode::Open,
                started_from: VoiceChatSurface::Chat,
                rate: VOICE_AUDIO_FORMAT.sample_rate,
            }),
        }
    }

    /// What the client should capture and play at. The default until a session sets it.
    pub fn sample_rate(&self) -> u32 {
        self.state.lock().rate
    }

    /// Whether a session is running, for a caller that wants to know before it offers.
    pub fn is_live(&self) -> bool {
        self.state.lock().state == ServiceState::Live
    }

    /// Open a session for the client that asked for one.
    ///
    /// A refusal is an `error` frame, never an error result — every reason this cannot run is
    /// something the user needs told in words — so the answer is the number of the session
    /// this request opened, or `None`. It lets signalling tell its own session from one it was
    /// refused, and `end` ends that session and no other.
    ///
    /// The refusals: `I'm in a meeting call right now. That has to end before I can talk
    /// here.`, `I'm still writing up the last voice chat. Try again in a few seconds.` and
    /// `There is already a voice chat running. End that one first.` A failure to start logs
    /// `[VoiceChat] Failed to start the session`, emits `voice chat start failed` with the
    /// stage (`computer` or `session`), and answers
    /// `Could not start the voice chat: {message}`. A live session logs
    /// `[VoiceChat] Session is live` with `tools`, `mode`, `surface`, `computer` and
    /// `computer_tools`, and emits `voice chat started`.
    pub async fn start(&'static self, input: StartVoiceChatInput) -> Option<u64> {
        if !VOICE_SESSION_LOCK.try_acquire(VoiceSessionKind::VoiceChat) {
            let ending = self.state.lock().state == ServiceState::Ending;
            input.signal.error(
                if VOICE_SESSION_LOCK.holder() == Some(VoiceSessionKind::Meeting) {
                    "I'm in a meeting call right now. That has to end before I can talk here."
                } else if ending {
                    "I'm still writing up the last voice chat. Try again in a few seconds."
                } else {
                    "There is already a voice chat running. End that one first."
                },
            );
            return None;
        }

        // Resolved once and passed to both halves: the prompt tells the model it is being
        // filtered and the policy does the filtering. A call where those two disagree either
        // explains gaps in a conversation that has none, or waits to be named in a room that
        // will not name it.
        let mode = input.mode.unwrap_or_default();
        let surface = match &input.group {
            Some(_) => VoiceChatSurface::Group,
            None => input.surface.unwrap_or(VoiceChatSurface::Chat),
        };
        let sample_rate = input.sample_rate.unwrap_or(VOICE_AUDIO_FORMAT.sample_rate);
        let epoch = {
            let mut state = self.state.lock();
            state.state = ServiceState::Starting;
            state.epoch += 1;
            state.rate = sample_rate;
            // Set before `start_session` checks that the agent is in the group, so an agent
            // that leaves meanwhile is found by one of the two.
            state.group = input.group.clone();
            state.epoch
        };

        // Built into locals and published only once the epoch check says the session is
        // still wanted: a `stop()` during startup has nothing else to release, and a
        // conversation left running would hold a metered Realtime socket open.
        let mut locals = StartLocals::default();
        // Where a failure happened, for the event below. An operator reads this to tell an
        // image that cannot carry a computer from a Realtime session that would not open.
        let mut stage = "session";

        let result = self
            .start_session(
                &input,
                epoch,
                mode,
                surface,
                sample_rate,
                &mut locals,
                &mut stage,
            )
            .await;
        match result {
            Ok(true) => Some(epoch),
            Ok(false) => {
                // Whoever ended this start knows why, except the call server.
                if let Some(reason) = input.group.as_ref().and_then(|group| group.ended()) {
                    input
                        .signal
                        .error(&format!("Could not start the voice chat: {reason}"));
                }
                None
            }
            Err(err) => {
                let message = err.to_string();
                log_error!(
                    json!({ "err": err_json(&err) }),
                    "[VoiceChat] Failed to start the session"
                );
                // Locals unconditionally: they are the same objects the fields hold once
                // published, so this releases the session either way.
                self.release_locals(&locals).await;
                // The voice goes back only if this failure belongs to the session the
                // service still describes — a cancelled start's does not. The fields go with
                // it, or this call's audio keeps arriving at an idle service.
                {
                    let mut state = self.state.lock();
                    if state.epoch == epoch {
                        Self::clear_published(&mut state);
                        Self::mark_idle(&mut state);
                    }
                }
                // A start that failed emits neither `voice chat started` nor `voice chat
                // ended`, so without this a runtime that can never open a computer looks like
                // a runtime nobody called. The stage is the whole of what is reported.
                let mut props = IndexMap::new();
                props.insert("inference_provider".to_string(), inference_provider());
                props.insert(
                    "inference_source".to_string(),
                    CONFIG.realtime_source.as_str().to_string(),
                );
                props.insert("surface".to_string(), surface.as_str().to_string());
                props.insert("computer".to_string(), input.computer.to_string());
                props.insert("stage".to_string(), stage.to_string());
                track_event("voice chat start failed", Some(&input.user_id), Some(props));
                // No `ended` frame: this session never reported `live`, so it has no ending
                // to report. The error below is the whole answer.
                input
                    .signal
                    .error(&format!("Could not start the voice chat: {message}"));
                None
            }
        }
    }

    /// Everything `start` does that can fail: the computer, the instructions, the tools,
    /// the transport and the conversation, then publishing them. Answers whether this
    /// request opened the session.
    #[allow(clippy::too_many_arguments)]
    async fn start_session(
        &'static self,
        input: &StartVoiceChatInput,
        epoch: u64,
        mode: VoiceListeningMode,
        surface: VoiceChatSurface,
        sample_rate: u32,
        locals: &mut StartLocals,
        stage: &mut &'static str,
    ) -> anyhow::Result<bool> {
        // The computer first, where one was asked for. It is the slow part and the one that
        // can fail on the host it runs on, so a client that cannot have it hears why before
        // a Realtime session is opened and billed.
        if input.computer {
            *stage = "computer";
            locals.computer = Some(COMPUTER_SERVICE.open_local().await?);
            locals.computer_use = Some(COMPUTER_SERVICE.create_use(
                ComputerCaller {
                    user_id: input.user_id.clone(),
                    agent_id: input.agent_id.clone(),
                    thread_id: None,
                    mode: "voice".to_string(),
                    origin_channel: None,
                    origin_channel_id: None,
                },
                None,
            ));
            let current = self.state.lock().epoch;
            if current != epoch {
                self.release_locals(locals).await;
                return Ok(false);
            }
            *stage = "session";
        }

        let thread_id = conversation_for(input).await?;
        if let Some(group) = &input.group {
            anyhow::ensure!(
                active_group(&group.thread_id).as_ref() == Some(&group.group_id),
                "this agent is not in the group"
            );
        }
        // The call's run, which every tool set of the call shares.
        let hook_run = voice_hook_run(thread_id.clone());
        let conversation_cell = locals.conversation_cell.clone();
        let voice_channel: VoiceChannel = Arc::new(move || {
            conversation_cell
                .lock()
                .as_ref()
                .and_then(Weak::upgrade)
                .map(|conversation| conversation as Arc<dyn ModelChannel>)
        });
        // A call from the chat or a group works on the runtime's computer the way a typed turn
        // does, in the conversation the call continues, so that conversation shows the computer.
        if surface != VoiceChatSurface::Computer && !input.computer && has_computer() {
            let call_computer = CallComputer::new(
                ComputerCaller {
                    user_id: input.user_id.clone(),
                    agent_id: input.agent_id.clone(),
                    thread_id: thread_id.clone(),
                    mode: "voice".to_string(),
                    origin_channel: None,
                    origin_channel_id: None,
                },
                voice_channel.clone(),
                hook_run.clone(),
                input.user_screen,
            );
            locals.computer_use = Some(call_computer.current());
            locals.call_computer = Some(call_computer);
        }
        let kept_thread_id = match &thread_id {
            Some(thread_id)
                if get_realtime_provider().transcribes()
                    && CONVERSATION_SERVICE.get_thread_source(thread_id).await?
                        == Some(ThreadSource::Database) =>
            {
                Some(thread_id.clone())
            }
            _ => None,
        };
        anyhow::ensure!(
            input.group.is_none() || kept_thread_id.is_some(),
            "this agent's voice model does not say what it heard, which a group's call needs"
        );
        // The request the call's turn on its thread spends on.
        let call_request_id = uuid::Uuid::new_v4().to_string();
        // Turns true once the call has its thread's mutex. A turn that runs at the start of
        // the call has the mutex until that turn ends.
        let (taken, taken_by_call) = tokio::sync::watch::channel(false);
        let turns = kept_thread_id.as_ref().map(|thread_id| {
            let signal = input.signal.clone();
            let conversation = ConversationTurns {
                agent_id: input.agent_id.clone(),
                user_id: input.user_id.clone(),
                thread_id: thread_id.clone(),
                request_id: call_request_id.clone(),
                sender: input.sender.clone(),
            };
            let (store, taken): (Arc<dyn TurnStore>, _) = match &input.group {
                Some(_) => {
                    let signal = input.signal.clone();
                    let turns = GroupCallTurns {
                        conversation,
                        signal,
                    };
                    // The group orders the words itself, so none waits for the thread.
                    (Arc::new(turns), None)
                }
                None => (Arc::new(conversation), Some(taken_by_call)),
            };
            VoiceTurns::new(
                store,
                Arc::new(move |caption: VoiceCaption| signal.caption(&caption)),
                taken,
            )
        });
        let screen_share = input.group.as_ref().is_some_and(|group| group.screen_share);
        let computer = locals.computer.clone();
        let user_screen = offers_user_screen(computer.is_some(), locals.call_computer.as_deref());
        let voice = build_voice_instructions(VoiceInstructionsInput {
            user_id: input.user_id.clone(),
            agent_id: input.agent_id.clone(),
            response_mode: mode.response_mode(),
            call: VoiceCall::VoiceChat {
                thread_id: thread_id.clone(),
                kept: turns.is_some(),
                computer: match (&computer, &locals.call_computer) {
                    (Some(computer), _) => Some(VoiceCallComputer {
                        desktop: computer.has_desktop().then(|| DesktopSize {
                            width: computer.width(),
                            height: computer.height(),
                        }),
                        in_chat: false,
                        screen_share: false,
                    }),
                    (None, Some(_)) => Some(VoiceCallComputer {
                        desktop: desktop_size(),
                        in_chat: true,
                        screen_share,
                    }),
                    (None, None) => None,
                },
                user_screen,
                group: input.group.as_ref().map(|group| GroupOnCall {
                    title: group.title.clone(),
                    others: group.participants(),
                }),
            },
        })
        .await?;
        // Bind computer tools to this voice session's ownership and image delivery.
        let agent_tools = prepare_meeting_tools(
            MeetingToolBridgeInput {
                user_id: input.user_id.clone(),
                agent_id: input.agent_id.clone(),
                thread_id: thread_id.clone(),
                locked_in: voice.locked_in,
                voice_chat: true,
                // The sign-in reports success as a message in the conversation, which only a call
                // that holds it hears. The card is pressed in the chat, so only a chat call offers it.
                sign_in_thread_id: kept_thread_id
                    .clone()
                    .filter(|_| surface == VoiceChatSurface::Chat),
            },
            hook_run.clone(),
        )
        .await?;
        let page_computer_tools = computer.as_ref().map(|_| {
            prepare_realtime_tools(
                &with_tool_hooks(
                    get_computer_tools(
                        locals.computer_use.clone(),
                        Some(voice_channel),
                        None,
                        true,
                    ),
                    hook_run.clone(),
                ),
                RealtimeToolsOptions {
                    label: "Computer".to_string(),
                    truncation_guidance: VOICE_CHAT_TRUNCATION_GUIDANCE.to_string(),
                    ..Default::default()
                },
            )
        });
        let computer_tools = page_computer_tools.or_else(|| {
            let tools = locals.call_computer.as_ref()?.tools();
            if !screen_share {
                return Some(tools);
            }
            let signal = input.signal.clone();
            // The computer can take longer to open than the call lasts.
            let tell = Arc::new(move |sharing| {
                if self.state.lock().epoch == epoch {
                    signal.screen_share(sharing);
                }
            });
            Some(with_screen_share(tools, hook_run.clone(), tell))
        });
        let tools = prepare_voice_chat_tools(
            agent_tools,
            computer_tools,
            turns.as_ref().map(|turns| turns.recorder()),
        );
        let tools = if input.group.is_some() {
            let signal = input.signal.clone();
            with_working(tools, Arc::new(move |working| signal.working(working)))
        } else {
            tools
        };

        let channel: Arc<dyn SocketAudioChannel> = input.signal.clone();
        let transport = Arc::new(SocketAudio::new(
            channel,
            Arc::new(TransportEvents {
                service: self,
                epoch,
            }),
            Some(sample_rate),
        ));
        locals.transport = Some(transport.clone());

        let computer_use = locals.computer_use.clone();
        let has_computer_tools = computer.is_some() || locals.call_computer.is_some();
        let call_computer = locals.call_computer.clone();
        let agent_voice = voice_for_agent(&voice.agent_name).await;
        let conversation = get_realtime_provider().open_voice(VoiceSessionOptions {
            instructions: voice.instructions.clone(),
            opening_context: voice.opening_context.clone(),
            tools: tools.clone(),
            sink: transport.sink.clone(),
            sample_rate,
            response_mode: mode.response_mode(),
            agent_name: voice.agent_name.clone(),
            group: input.group.as_ref().map(|group| GroupVoices {
                names: group
                    .participants()
                    .iter()
                    .map(|one| one.name.clone())
                    .collect(),
                signed_in: group.signed_in(),
            }),
            voice: Some(agent_voice.voice.clone()),
            spend: RealtimeSpend::new(RealtimePurpose::VoiceChat, thread_id.clone()),
            on_session_lost: Some(Arc::new(move |reason: String| {
                tokio::spawn(async move {
                    self.end(epoch, VoiceChatEndStatus::Error, &reason).await;
                });
            })),
            // The use is read when the answer ends: a Stop while its tools finish renews the
            // use, and the new one belongs to whatever the user asks next.
            on_response_finished: Some(Arc::new(move || {
                let (current, mark) = match &call_computer {
                    Some(call_computer) => {
                        let (current, mark) = call_computer.answer_ended();
                        (Some(current), Some((call_computer.clone(), mark)))
                    }
                    None => (computer_use.clone(), None),
                };
                Box::new(move || {
                    if let Some(computer_use) = current {
                        COMPUTER_SERVICE.yield_use(&computer_use);
                    }
                    if let Some((call_computer, mark)) = mark {
                        call_computer.settle(mark);
                    }
                })
            })),
            transcript: turns.clone().map(|turns| turns as Arc<dyn VoiceTranscript>),
        })?;
        *locals.conversation_cell.lock() = Some(Arc::downgrade(&conversation));
        locals.conversation = Some(conversation.clone());

        conversation.start().await?;

        // Startup is several awaits long, and a `stop()` in any of them ended this session
        // before it began. Release what was built rather than publishing a session nobody is
        // waiting for. The service's own state is not touched here: the `stop()` that
        // cancelled this start has already freed the voice, and a session may be running on
        // it by now.
        let stale = {
            let mut state = self.state.lock();
            let stale = state.epoch != epoch;
            if !stale {
                state.transport = Some(transport.clone());
                state.conversation = Some(conversation.clone());
                state.computer = computer.clone();
                state.computer_use = locals.computer_use.clone();
                // A call that can be shown the user's screen can be given a recording of it.
                state.recording = user_screen.then(|| {
                    Arc::new(Mutex::new(ScreenRecording::new(ScreenRecordingOptions {
                        client_sample_rate: sample_rate,
                        user_id: input.user_id.clone(),
                    })))
                });
                state.signal = Some(input.signal.clone());
                state.user_id = Some(input.user_id.clone());
                state.turns = turns.clone();
                state.hold = kept_thread_id
                    .zip(turns.as_ref())
                    .map(|(thread_id, turns)| {
                        let session = conversation.clone();
                        ThreadHold::take(
                            thread_id,
                            call_request_id.clone(),
                            match &input.group {
                                Some(_) => TypedIn::Group,
                                None => TypedIn::Conversation {
                                    caller: input.sender.clone(),
                                },
                            },
                            Arc::new(move |messages: &[String], mark: u64| {
                                session.ask(messages, Some(mark))
                            }),
                            turns.answered(),
                            taken,
                        )
                    });
                state.started_at = Some(clock_ms());
                state.mode = mode;
                state.started_from = surface;
                state.state = ServiceState::Live;
            }
            stale
        };
        if stale {
            self.release_locals(locals).await;
            return Ok(false);
        }
        if let Some(call_computer) = locals.call_computer.clone() {
            tokio::spawn(self.keep_computer_after_stops(epoch, call_computer));
        } else if let Some(computer_use) = &locals.computer_use {
            let signal = computer_use.signal.clone();
            tokio::spawn(async move {
                signal.cancelled().await;
                let current = self.state.lock().epoch;
                if current == epoch {
                    self.end(
                        epoch,
                        VoiceChatEndStatus::Completed,
                        "Computer task stopped",
                    )
                    .await;
                }
            });
        }

        // Live immediately: the socket that asked is the socket the audio travels on, so
        // there is no media path still to come up and nothing to wait for.
        input.signal.state(
            VoiceChatState::Live,
            Some(VoiceChatLiveInfo {
                desktop: computer.as_ref().is_some_and(|c| c.has_desktop()),
            }),
        );

        self.sign_ins_changed();

        if let Some(greeting) = input.greeting.as_deref().filter(|g| !g.is_empty()) {
            conversation.notify(greeting);
            conversation.speak_now();
        }

        log_info!(
            json!({
                "tools": tools.count,
                "mode": mode.as_str(),
                "surface": surface.as_str(),
                "computer": computer.is_some(),
                "computer_tools": has_computer_tools,
            }),
            "[VoiceChat] Session is live"
        );
        let mut props = IndexMap::new();
        props.insert("inference_provider".to_string(), inference_provider());
        props.insert(
            "inference_source".to_string(),
            CONFIG.realtime_source.as_str().to_string(),
        );
        props.insert("tools".to_string(), tools.count.to_string());
        props.insert("locked_in".to_string(), voice.locked_in.to_string());
        props.insert("response_mode".to_string(), mode.as_str().to_string());
        props.insert("surface".to_string(), surface.as_str().to_string());
        if let Some(group) = &input.group {
            let others = group.participants();
            let agents = others
                .iter()
                .filter(|other| other.kind == ParticipantKind::Agent)
                .count();
            props.insert("other_agents".to_string(), agents.to_string());
            let people = others.len() - agents;
            props.insert("other_people".to_string(), people.to_string());
        }
        props.insert("computer".to_string(), computer.is_some().to_string());
        // True also for a call from the chat, which uses the runtime's computer.
        props.insert("computer_tools".to_string(), has_computer_tools.to_string());
        props.insert("voice".to_string(), agent_voice.voice.clone());
        props.insert(
            "voice_source".to_string(),
            agent_voice.source.as_str().to_string(),
        );
        track_event("voice chat started", Some(&input.user_id), Some(props));
        Ok(true)
    }

    /// Release what a start built. Each step is guarded: this runs on the way out of a
    /// failure, and a failure here would leave the runtime's voice held with no session on
    /// it for the life of the process.
    async fn release_locals(&self, locals: &StartLocals) {
        if let Some(conversation) = &locals.conversation {
            conversation.stop();
        }
        if let Some(transport) = &locals.transport
            && let Err(err) = transport.close().await
        {
            log_warn!(
                json!({ "err": err_json(&err) }),
                "[VoiceChat] The transport would not close"
            );
        }
        if let Some(computer_use) = &locals.computer_use {
            COMPUTER_HELP_SERVICE.end_voice(computer_use);
            COMPUTER_SERVICE.finish(computer_use);
        }

        // A recording still running has no model left to be handed to, and reporting it as
        // cancelled is what keeps one that never arrived out of the delivered count.
        let recording = self.state.lock().recording.clone();
        if let Some(recording) = recording {
            recording.lock().cancel();
        }
    }

    /// A frame of the client's audio. Dropped when no session is running.
    ///
    /// Dropped rather than refused: a frame in flight when a call ends is ordinary, and
    /// answering it would tell the client something it already knows.
    ///
    /// Judged before the frame is routed, since a recording takes it before the transport
    /// sees it and would resample whatever arrived. A recording of the user's screen takes
    /// the microphone while it runs, so the model hears the narration once — at the end, with
    /// the pictures — rather than answering over the demonstration and then being handed the
    /// same words again.
    pub fn push_audio(&self, pcm: Bytes) {
        let (rate, recording, transport) = {
            let state = self.state.lock();
            (state.rate, state.recording.clone(), state.transport.clone())
        };
        if !is_audio_frame_usable(&pcm, max_frame_bytes(rate)) {
            return;
        }
        if let Some(recording) = recording
            && recording.lock().push_audio(&pcm)
        {
            return;
        }
        if let Some(transport) = transport {
            transport.push(pcm);
        }
    }

    /// Who can be heard in the audio that follows this, as the call server says
    /// (`voice_speaking`). Dropped when no session is running, as its audio is.
    pub fn set_speaking(&self, payload: &Map<String, Value>) {
        let session = self.state.lock().group_session();
        if let Some((group, conversation)) = session
            && let Some(speaking) = group.speaking(payload)
        {
            conversation.set_speaking(speaking);
        }
    }

    /// Everyone on the group's call now, as the call server says (`voice_participants`).
    /// Does nothing once session `epoch` is over.
    pub fn set_participants(&self, epoch: u64, participants: CallParticipants) {
        let session = {
            let state = self.state.lock();
            state.group_session().filter(|_| state.epoch == epoch)
        };
        if let Some((group, conversation)) = session {
            group.set_participants(participants, &*conversation);
        }
    }

    /// Somebody signed in to a group's call, or is no longer (`on_call`). The call's model is
    /// told.
    pub fn sign_ins_changed(&self) {
        let session = self.state.lock().group_session();
        if let Some((group, conversation)) = session {
            group.tell_sign_ins(&*conversation);
        }
    }

    /// End the call of the group whose conversation is `thread_id`, when this agent is on it:
    /// it leaves the group. The ending runs to its end also when the caller stops waiting.
    pub async fn leave_group_call(&'static self, thread_id: &str) {
        let epoch = {
            let state = self.state.lock();
            if state
                .group
                .as_ref()
                .is_none_or(|group| group.thread_id != thread_id)
            {
                return;
            }
            state.epoch
        };
        let ending = tokio::spawn(self.end(
            epoch,
            VoiceChatEndStatus::Completed,
            "the agent left the group",
        ));
        let _ = ending.await;
    }

    /// A recording frame from the page showing the computer.
    ///
    /// `acknowledge` answers on the socket the frame arrived on, and the page opens its
    /// microphone only when that answer lands: the microphone travels on the other socket,
    /// and two sockets have no order between them.
    ///
    /// A start cuts off an answer already in the air — it would play over the
    /// demonstration, and notifying alone would not stop it, since that adds context rather
    /// than ending the turn — then tells the model `RECORDING_STARTED_NOTE`.
    pub fn handle_recording_frame(
        &self,
        client_id: &str,
        frame: RecordingFrame,
        acknowledge: impl FnOnce(),
    ) {
        let (recording, conversation) = {
            let state = self.state.lock();
            (state.recording.clone(), state.conversation.clone())
        };
        let (Some(recording), Some(conversation)) = (recording, conversation) else {
            return;
        };

        match frame {
            RecordingFrame::RecordingStarted => {
                if !recording.lock().start() {
                    return;
                }
                self.state.lock().recording_client = Some(client_id.to_string());
                acknowledge();
                // An answer already in the air would play over the demonstration, and what
                // this promises is an agent that stays quiet while a recording runs.
                conversation.stop_speaking();
                conversation.notify(RECORDING_STARTED_NOTE);
            }
            RecordingFrame::RecordingFrame { data, at } => {
                if let Some(data) = data.as_str() {
                    recording.lock().add_frame(data, js_number(&at));
                }
            }
            RecordingFrame::RecordingStopped { ms, reason } => {
                self.state.lock().recording_client = None;
                self.deliver_recording(end_reason(&reason), js_number(&ms));
            }
            RecordingFrame::RecordingCancelled => {
                self.state.lock().recording_client = None;
                recording.lock().cancel();
            }
        }
    }

    /// The user started or stopped sharing their screen. A call that can look at it is told.
    pub fn screen_share_changed(&self, sharing: bool) {
        let conversation = {
            let state = self.state.lock();
            // A call has a recording slot only when it offers the user's screen.
            state.recording.as_ref().and(state.conversation.clone())
        };
        if let Some(conversation) = conversation {
            conversation.notify(if sharing {
                SHARE_STARTED_NOTE
            } else {
                SHARE_STOPPED_NOTE
            });
        }
    }

    /// The page a recording was coming from has gone.
    ///
    /// Its pictures and its end were going to arrive on that socket, so there is nothing to
    /// wait for. Left running, the recording would take the microphone for the rest of the
    /// call and the model would hear nothing. Logs
    /// `[VoiceChat] The recording was dropped: its page is gone` and tells the model
    /// `RECORDING_LOST_NOTE`.
    pub fn release_recording_client(&self, client_id: &str) {
        let (recording, conversation) = {
            let mut state = self.state.lock();
            if state.recording_client.as_deref() != Some(client_id) {
                return;
            }
            state.recording_client = None;
            (state.recording.clone(), state.conversation.clone())
        };
        if !recording.is_some_and(|recording| recording.lock().cancel()) {
            return;
        }
        log_info!("[VoiceChat] The recording was dropped: its page is gone");
        if let Some(conversation) = conversation {
            conversation.notify(RECORDING_LOST_NOTE);
        }
    }

    /// Hand a finished recording to the model, or say why there is nothing to hand over.
    ///
    /// An empty one tells the model: `Your user stopped their recording, and there was
    /// nothing in it — no pictures of their screen and nothing said. Tell them so and ask
    /// them to try again.` A recording the model did not take logs
    /// `[VoiceChat] The recording did not reach the model`.
    fn deliver_recording(&self, reason: RecordingEndReason, ms: f64) {
        let (recording, conversation) = {
            let state = self.state.lock();
            (state.recording.clone(), state.conversation.clone())
        };
        let result = recording.and_then(|recording| recording.lock().stop(reason, ms));
        let Some(conversation) = conversation else {
            return;
        };
        let Some(result) = result else {
            conversation.notify(concat!(
                "Your user stopped their recording, and there was nothing in it — no pictures of ",
                "their screen and nothing said. Tell them so and ask them to try again."
            ));
            return;
        };
        if !conversation.show_recording(&result.segments, &recording_note(&result)) {
            log_info!("[VoiceChat] The recording did not reach the model");
        }
    }

    /// Whether the session is a group's call, which the call server's socket feeds and ends.
    pub fn is_group_call(&self) -> bool {
        self.state.lock().group.is_some()
    }

    /// End the client's session, from the client asking or from its socket closing. A group's
    /// call goes on: the call server ends that one by its number (`end`).
    ///
    /// The status is the caller's to state, since only the caller knows which of the two it
    /// is, and a call the user ended and a call whose connection dropped are read differently
    /// afterwards. `None` is `the client ended the session` and `Completed`.
    pub async fn stop(
        &self,
        reason: Option<&str>,
        status: Option<VoiceChatEndStatus>,
    ) -> anyhow::Result<()> {
        let epoch = {
            let state = self.state.lock();
            if state.group.is_some() {
                return Ok(());
            }
            state.epoch
        };
        self.end(
            epoch,
            status.unwrap_or(VoiceChatEndStatus::Completed),
            reason.unwrap_or("the client ended the session"),
        )
        .await;
        Ok(())
    }

    /// A Stop in a call from the chat ends the agent's computer task, not the call: the call
    /// goes on with a new use of the computer, and the model hears that the task was stopped.
    async fn keep_computer_after_stops(
        &'static self,
        epoch: u64,
        call_computer: Arc<CallComputer>,
    ) {
        loop {
            let signal = call_computer.current().signal.clone();
            signal.cancelled().await;
            if self.state.lock().epoch != epoch {
                return;
            }
            let (ended, next) = call_computer.renew();
            COMPUTER_HELP_SERVICE.end_voice(&ended);
            COMPUTER_SERVICE.finish(&ended);
            let conversation = {
                let mut state = self.state.lock();
                // An ending that ran meanwhile finished the use it found, not this one.
                if state.epoch != epoch {
                    drop(state);
                    COMPUTER_SERVICE.finish(&next);
                    return;
                }
                state.computer_use = Some(next);
                state.conversation.clone()
            };
            if let Some(conversation) = conversation {
                conversation.notify(
                    "Your user stopped your computer task. Leave the computer alone until they ask you to use it again.",
                );
            }
        }
    }

    /// The user finished helping on the computer: tell the model what the help request was,
    /// as `Your user finished helping. The help request was: {reason as JSON}\n\nInspect the
    /// current screen and continue their request.`, and ask it to act on that.
    pub fn continue_computer(&self, reason: &str) {
        self.continue_computer_where(reason, |_| true);
    }

    /// Tells a call in conversation `thread_id` that its user finished helping. `false` when no
    /// call there holds the computer.
    pub fn continue_computer_in(&self, thread_id: &str, reason: &str) -> bool {
        self.continue_computer_where(reason, |use_| in_thread(use_, thread_id))
    }

    /// Tells the call that holds the computer `text`, without asking for an answer.
    pub fn tell_call(&self, text: &str) -> bool {
        self.tell_where(text, false, |_| true)
    }

    /// Tells a call in conversation `thread_id` that holds the computer `text`.
    pub fn tell_call_in(&self, thread_id: &str, text: &str) -> bool {
        self.tell_where(text, false, |use_| in_thread(use_, thread_id))
    }

    fn continue_computer_where(
        &self,
        reason: &str,
        matches: impl Fn(&ComputerUse) -> bool,
    ) -> bool {
        let text = format!(
            "Your user finished helping. The help request was: {}\n\nInspect the current screen and continue their request.",
            serde_json::to_string(reason).unwrap_or_default()
        );
        self.tell_where(&text, true, matches)
    }

    fn tell_where(&self, text: &str, answer: bool, matches: impl Fn(&ComputerUse) -> bool) -> bool {
        let conversation = {
            let state = self.state.lock();
            if !state.computer_use.as_deref().is_some_and(&matches) {
                return false;
            }
            state.conversation.clone()
        };
        let Some(conversation) = conversation else {
            return false;
        };
        if !answer {
            conversation.notify(text);
            return true;
        }
        let asked = conversation.ask(&[text.to_string()], None);
        if !asked {
            log_warn!(
                "[VoiceChat] The call could not take the request to continue after the help request"
            );
        }
        asked
    }

    /// Called from the process shutdown path so a container exit ends the call.
    ///
    /// Logs `[VoiceChat] Shutting down — ending the live session`.
    pub async fn shutdown(&self) -> anyhow::Result<()> {
        let epoch = {
            let state = self.state.lock();
            if state.state == ServiceState::Idle {
                return Ok(());
            }
            state.epoch
        };
        log_info!("[VoiceChat] Shutting down — ending the live session");
        self.end(
            epoch,
            VoiceChatEndStatus::Completed,
            "the runtime is shutting down",
        )
        .await;
        Ok(())
    }

    /// The one ending, used by the client's stop, a client that went away, a Realtime session
    /// that died and process shutdown alike. It ends session `epoch`, and nothing once that
    /// one is over.
    ///
    /// The client is told why before it is told it is over, so a failure reads as a failure
    /// rather than as an ending it asked for. Logs `[VoiceChat] Session ended` with `status`
    /// and `reason`, and emits `voice chat ended`. The voice comes back whatever happens on
    /// the way out.
    pub async fn end(&self, epoch: u64, status: VoiceChatEndStatus, reason: &str) {
        // Everything after this belongs to a session that is over: `Ending` and the bumped
        // epoch together stop a teardown-triggered event, and a second `stop()` arriving
        // while the transport closes, from becoming a second ending.
        let ended = {
            let mut state = self.state.lock();
            if epoch != state.epoch
                || state.state == ServiceState::Idle
                || state.state == ServiceState::Ending
            {
                return;
            }
            state.state = ServiceState::Ending;
            state.epoch += 1;
            if let Some(group) = &state.group {
                group.end(reason);
            }
            let ended = EndedSession {
                conversation: state.conversation.clone(),
                transport: state.transport.clone(),
                computer: state.computer.is_some(),
                computer_tools: state.computer_use.is_some(),
                computer_use: state.computer_use.clone(),
                signal: state.signal.clone(),
                user_id: state.user_id.clone(),
                turns: state.turns.clone(),
                hold: state.hold.take(),
                started_at: state.started_at,
                mode: state.mode,
                started_from: state.started_from,
            };
            Self::clear_published(&mut state);
            ended
        };

        log_info!(
            json!({ "status": status.as_str(), "reason": reason }),
            "[VoiceChat] Session ended"
        );

        self.finish_ending(ended, status, reason).await;

        // The voice comes back whatever the steps above did. The session is over by the
        // time they run — the state and the epoch say so — and a voice left held would
        // leave no way to start a call until the process restarts.
        Self::mark_idle(&mut self.state.lock());
    }

    /// The steps of an ending after the service has let go of the session: the session and
    /// the turns it still holds, the transport, the computer, the client, the thread, and
    /// the event.
    async fn finish_ending(
        &self,
        mut ended: EndedSession,
        status: VoiceChatEndStatus,
        reason: &str,
    ) {
        let stats = ended
            .conversation
            .as_ref()
            .map(|conversation| conversation.statistics());
        // A message sent from here on gets a text turn, since the session no longer
        // answers. Stopping hands the transcript what it still holds, so the last turns
        // are stored before the thread is given back.
        if let Some(hold) = &ended.hold {
            hold.close().await;
        }
        if let Some(conversation) = &ended.conversation {
            conversation.hang_up().await;
        }
        if let Some(turns) = &ended.turns {
            turns.finish().await;
        }
        if let Some(transport) = &ended.transport
            && let Err(err) = transport.close().await
        {
            log_warn!(
                json!({ "err": err_json(&err) }),
                "[VoiceChat] The transport would not close"
            );
        }
        // The browser, the desktop and the virtual display go with the call. They are
        // processes, so a session that left them behind would cost the host a whole desktop
        // for every call it ever carried.
        if let Some(computer_use) = &ended.computer_use {
            COMPUTER_HELP_SERVICE.end_voice(computer_use);
            COMPUTER_SERVICE.finish(computer_use);
        }

        // A recording still running has no model left to be handed to, and reporting it as
        // cancelled is what keeps one that never arrived out of the delivered count.
        let recording = self.state.lock().recording.clone();
        if let Some(recording) = recording {
            recording.lock().cancel();
        }

        // The client is told why before it is told it is over, so a failure reads as a
        // failure rather than as an ending it asked for.
        if let Some(signal) = &ended.signal {
            if status != VoiceChatEndStatus::Completed {
                signal.error(reason);
            }
            signal.state(VoiceChatState::Ended, None);
        }

        // A message that arrived as the call ended gets a text turn from here.
        if let Some(hold) = ended.hold.take() {
            hold.release().await;
        }

        let (Some(user_id), Some(started_at)) = (&ended.user_id, ended.started_at) else {
            return;
        };
        let stats = stats.unwrap_or_default();
        let mut props = IndexMap::new();
        let mut put = |key: &str, value: String| {
            props.insert(key.to_string(), value);
        };
        put("inference_provider", inference_provider());
        put(
            "inference_source",
            CONFIG.realtime_source.as_str().to_string(),
        );
        put("status", status.as_str().to_string());
        put("surface", ended.started_from.as_str().to_string());
        put("computer", ended.computer.to_string());
        put("computer_tools", ended.computer_tools.to_string());
        put("response_mode", ended.mode.as_str().to_string());
        put("duration_ms", (clock_ms() - started_at).to_string());
        put("responses", stats.responses.to_string());
        put("tool_calls", stats.tool_calls.to_string());
        put("interruptions", stats.interruptions.to_string());
        put("utterances", stats.utterances.to_string());
        // Answers the agent gave that produced no audio — silence the user cannot account
        // for, and the one number that says the call was not what it looked like.
        put("responses_failed", stats.responses_failed.to_string());
        // Zero throughout an `open` call, which is the point of reporting `mode` beside
        // them. In `addressed` they are how a quiet call is read: `suppressed` is the gate
        // doing its job, while `gate_failed` is the agent having been deaf.
        put("suppressed", stats.suppressed.to_string());
        put("gate_calls", stats.gate_calls.to_string());
        put("gate_failed", stats.gate_failed.to_string());
        // The mean, which is what `meeting ended` emits under this key.
        put(
            "gate_latency_ms",
            mean_gate_latency_ms(Some(&stats)).to_string(),
        );
        put("backend_input_bytes", stats.backend_input_bytes.to_string());
        put("backend_input_items", stats.backend_input_items.to_string());
        put("backend_refused", stats.backend_refused.to_string());
        put("kept", ended.turns.is_some().to_string());
        track_event("voice chat ended", Some(user_id), Some(props));
    }

    /// Drop the session's fields. The session itself is released by whoever holds its locals.
    fn clear_published(state: &mut VoiceChatServiceState) {
        state.conversation = None;
        state.transport = None;
        state.computer = None;
        state.computer_use = None;
        state.recording = None;
        state.recording_client = None;
        state.signal = None;
        state.group = None;
        state.user_id = None;
        state.turns = None;
        state.hold = None;
        state.started_at = None;
    }

    /// Free the runtime's voice. The two words are one act — see the file comment.
    fn mark_idle(state: &mut VoiceChatServiceState) {
        state.state = ServiceState::Idle;
        crate::services::voice::voice_session_lock::VOICE_SESSION_LOCK
            .release(crate::services::voice::voice_session_lock::VoiceSessionKind::VoiceChat);
    }
}

/// The conversation a call continues. Single-thread mode has one, whatever the client
/// sent; otherwise it is the thread the client started the call from, or none.
async fn conversation_for(input: &StartVoiceChatInput) -> anyhow::Result<Option<String>> {
    if let Some(thread_id) = input.thread_id.as_deref().filter(|t| !t.is_empty()) {
        return Ok(Some(
            CONVERSATION_SERVICE.writable_thread_id(thread_id).await?,
        ));
    }
    if CONFIG.thread_mode != ThreadMode::Single {
        return Ok(None);
    }
    Ok(CONVERSATION_SERVICE
        .find_latest_web_thread(&input.agent_id, &input.user_id)
        .await?
        .map(|thread| thread.id))
}

/// What a start has built so far, released together when it fails or is cancelled.
#[derive(Default)]
struct StartLocals {
    transport: Option<Arc<SocketAudio>>,
    conversation: Option<Arc<dyn VoiceSession>>,
    /// The conversation the computer tools show their pictures to, once it exists.
    /// Weak, because the session's tools hold the channel that reads it.
    conversation_cell: Arc<Mutex<Option<Weak<dyn VoiceSession>>>>,
    computer: Option<Arc<AgentComputer>>,
    computer_use: Option<Arc<ComputerUse>>,
    /// The computer of a call from the chat, which opens on the first tool that needs it.
    call_computer: Option<Arc<CallComputer>>,
}

/// What an ending took from the service, to finish without holding its state.
struct EndedSession {
    conversation: Option<Arc<dyn VoiceSession>>,
    transport: Option<Arc<SocketAudio>>,
    computer: bool,
    computer_tools: bool,
    computer_use: Option<Arc<ComputerUse>>,
    signal: Option<Arc<dyn VoiceChatSignal>>,
    user_id: Option<String>,
    turns: Option<Arc<VoiceTurns>>,
    hold: Option<ThreadHold>,
    started_at: Option<i64>,
    mode: VoiceListeningMode,
    started_from: VoiceChatSurface,
}

/// The client's audio, routed to the conversation of the session it belongs to.
struct TransportEvents {
    service: &'static VoiceChatService,
    epoch: u64,
}

impl SocketAudioEvents for TransportEvents {
    fn on_audio(&self, pcm: Bytes) {
        let conversation = {
            let state = self.service.state.lock();
            if state.epoch != self.epoch {
                return;
            }
            state.conversation.clone()
        };
        if let Some(conversation) = conversation {
            conversation.push_audio(&pcm);
        }
    }
}

/// The provider that serves the Realtime session, as telemetry names it.
fn inference_provider() -> String {
    CONFIG
        .realtime_inference_provider
        .clone()
        .unwrap_or_else(|| "unknown".to_string())
}

/// `Number(value)` for a field a page sent. A missing field is `undefined`, which is NaN.
fn js_number(value: &Value) -> f64 {
    match value {
        Value::Number(number) => number.as_f64().unwrap_or(f64::NAN),
        Value::String(text) => crate::support::js::number_from(text).unwrap_or(f64::NAN),
        Value::Bool(flag) => {
            if *flag {
                1.0
            } else {
                0.0
            }
        }
        _ => f64::NAN,
    }
}

fn in_thread(use_: &ComputerUse, thread_id: &str) -> bool {
    use_.thread_id.as_deref() == Some(thread_id)
}

pub static VOICE_CHAT_SERVICE: LazyLock<VoiceChatService> = LazyLock::new(VoiceChatService::new);
