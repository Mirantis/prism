//! The agent's voice in a call that runs in an app on its own computer, start to finish.
//!
//! The agent joins the call with the computer tools, in whatever app it runs in. Every
//! program on the desktop plays into one virtual speaker and records from one virtual
//! microphone, so this service needs nothing from the app: the voice hears the speaker,
//! speaks into the microphone, and the service reads whether a program records that
//! microphone.
//!
//! On a provider that hands the voice's requests to the runtime
//! (`RealtimeProvider::delegates_to_client`), each request is an agent run in `call` mode
//! (`CallBackend`). Otherwise the voice holds the call-mode tools and the computer tools
//! itself, as a meeting does.
//!
//! One call per runtime, and never beside a voice chat or a meeting: the service holds
//! `VOICE_SESSION_LOCK` for exactly as long as it is not idle. Nothing about a call is
//! stored: no transcript, no conversation message, no tool-call row.

use std::sync::{Arc, LazyLock, Weak};
use std::time::Duration;

use futures::StreamExt;
use futures::future::BoxFuture;
use indexmap::IndexMap;
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::json;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::ai::ToolSet;
use crate::config::CONFIG;
use crate::lib::log_redaction::err_json;
use crate::lib::realtime_providers::get_realtime_provider::get_realtime_provider;
use crate::lib::realtime_providers::voice_session::{
    ClientDelegate, OnResponseFinished, ResponseMode, VoiceSession, VoiceSessionOptions,
};
use crate::lib::telemetry::track_event;
use crate::services::call::call_audio::{CallAudio, Unsubscribe};
use crate::services::call::call_backend::{CallBackend, CallBackendOptions};
use crate::services::computer::agent_computer::ModelChannel;
use crate::services::computer::computer_access::ComputerCaller;
use crate::services::computer::computer_help_service::COMPUTER_HELP_SERVICE;
use crate::services::computer::computer_service::COMPUTER_SERVICE;
use crate::services::meeting::realtime_usage::{RealtimePurpose, RealtimeSpend};
use crate::services::meeting::resampler::MEETING_SAMPLE_RATE;
use crate::services::meeting::tool_bridge::{MeetingToolBridgeInput, prepare_meeting_tools};
use crate::services::voice::agent_voice::voice_for_agent;
use crate::services::voice::call_computer::{CallComputer, desktop_size};
use crate::services::voice::realtime_tools::{RealtimeToolsOptions, prepare_realtime_tools};
use crate::services::voice::voice_chat_tools::prepare_voice_chat_tools;
use crate::services::voice::voice_instructions::{
    VoiceCall, VoiceInstructionsInput, build_voice_instructions,
};
use crate::services::voice::voice_session_lock::{VOICE_SESSION_LOCK, VoiceSessionKind};
use crate::tools::computer::VoiceChannel;
use crate::{log_error, log_info, log_warn};

/// How long `join` waits for the call app to open the microphone.
const MIC_WAIT_MS: u64 = 5_000;
/// How often the microphone is read during a call.
const MIC_POLL: Duration = Duration::from_secs(10);
/// A call app keeps the microphone while it is muted and lets go of it when it leaves the
/// call. Released this long, the call is over, whatever the desktop still plays.
const HANG_UP: Duration = Duration::from_secs(120);
/// With the microphone never opened this long, nobody is in a call.
const NEVER_JOINED: Duration = Duration::from_secs(15 * 60);
/// The longest a program name is reported in the tool result.
const APP_MAX_CHARS: usize = 64;

const JOINED_NOTE: &str = "You are in the call, or waiting in its lobby to be let in. Say nothing until you hear people in the call. Then greet them once, in one short sentence, and say what you can help with.";
const MIC_OPEN_NOTE: &str = "The call app is now using your microphone, so the call can hear you.";
const MIC_CLOSED_NOTE: &str = "No app is using your microphone, so nobody in the call hears you. Do not greet anyone or answer aloud until that changes. Keep listening.";
const STOPPED_NOTE: &str = "Your user stopped your computer task. Leave the computer alone until they ask you to use it again.";

/// How a call ended, as reported in telemetry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallEndStatus {
    Completed,
    HungUp,
    Timeout,
    Error,
}

impl CallEndStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::HungUp => "hung_up",
            Self::Timeout => "timeout",
            Self::Error => "error",
        }
    }
}

#[derive(Debug, Clone)]
pub struct JoinCallInput {
    pub user_id: String,
    pub agent_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JoinCallResult {
    pub success: bool,
    /// Whether a program records the agent's microphone, so the call can hear it.
    pub mic_captured: bool,
    /// The program recording that microphone, as the desktop names it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Idle,
    Starting,
    Live,
    Ending,
}

/// What a start builds, released by the start itself until the call is live.
#[derive(Default)]
struct Locals {
    unsubscribe: Vec<Unsubscribe>,
    conversation: Option<Arc<dyn VoiceSession>>,
    backend: Option<Arc<CallBackend>>,
    call_computer: Option<Arc<CallComputer>>,
}

struct Live {
    locals: Locals,
    user_id: String,
    started_at: Instant,
    mic_captured: bool,
    watch: CancellationToken,
}

struct State {
    phase: Phase,
    /// Bumped by every ending, so a late event from a call that is over cannot act.
    epoch: u64,
    /// Cancels the start in progress, which then releases what it built and the voice.
    starting: Option<CancellationToken>,
    live: Option<Live>,
}

/// One start of a call: what it builds goes into the `Locals` it is given, so whoever
/// cancels it can still release them.
type Start = Box<
    dyn for<'a> FnOnce(
            u64,
            &'a mut Locals,
            &'a mut &'static str,
        ) -> BoxFuture<'a, anyhow::Result<Option<JoinCallResult>>>
        + Send,
>;

fn start_fn<F>(start: F) -> Start
where
    F: for<'a> FnOnce(
            u64,
            &'a mut Locals,
            &'a mut &'static str,
        ) -> BoxFuture<'a, anyhow::Result<Option<JoinCallResult>>>
        + Send
        + 'static,
{
    Box::new(start)
}

/// Ends the call a `join` was starting when the `join` is dropped, as when its turn is
/// stopped.
struct EndOnDrop {
    service: &'static CallService,
    epoch: u64,
    armed: bool,
}

impl Drop for EndOnDrop {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let epoch = self.epoch;
        if cancel_start(&mut self.service.state.lock(), epoch) {
            return;
        }
        if self.service.is_live(epoch) {
            tokio::spawn(self.service.end(
                epoch,
                CallEndStatus::Completed,
                "the turn that joined it stopped".to_string(),
            ));
        }
    }
}

/// Cancel the start of call `epoch`. The start releases what it built, then the voice, so
/// no other call starts beside it. `false` when that call is not starting.
fn cancel_start(state: &mut State, epoch: u64) -> bool {
    if state.epoch != epoch || state.phase != Phase::Starting {
        return false;
    }
    state.epoch += 1;
    state.phase = Phase::Ending;
    if let Some(starting) = state.starting.take() {
        starting.cancel();
    }
    true
}

pub struct CallService {
    state: Mutex<State>,
}

pub static CALL_SERVICE: LazyLock<CallService> = LazyLock::new(|| CallService {
    state: Mutex::new(State {
        phase: Phase::Idle,
        epoch: 0,
        starting: None,
        live: None,
    }),
});

impl CallService {
    pub async fn join(&'static self, input: JoinCallInput) -> JoinCallResult {
        let user_id = input.user_id.clone();
        self.join_with(
            user_id,
            start_fn(move |epoch, locals, stage| {
                Box::pin(CALL_SERVICE.start(input, epoch, locals, stage))
            }),
        )
        .await
    }

    /// Take the voice and run `start` on a task of its own, which owns what it builds until
    /// the call is live. A `leave`, a lost session or a dropped `join` cancels it.
    async fn join_with(&'static self, user_id: String, start: Start) -> JoinCallResult {
        if !VOICE_SESSION_LOCK.try_acquire(VoiceSessionKind::Call) {
            let ending = self.state.lock().phase == Phase::Ending;
            return refusal(if ending {
                "The last call is still ending. Try again in a moment."
            } else if VOICE_SESSION_LOCK.holder() == Some(VoiceSessionKind::Call) {
                "You are already in a call. Leave it first."
            } else {
                "A voice chat or a meeting is running. It has to end before you can speak in a call."
            });
        }
        let cancel = CancellationToken::new();
        let epoch = {
            let mut state = self.state.lock();
            state.phase = Phase::Starting;
            state.epoch += 1;
            state.starting = Some(cancel.clone());
            state.epoch
        };
        let mut guard = EndOnDrop {
            service: self,
            epoch,
            armed: true,
        };
        let joined = tokio::spawn(self.run_start(user_id, epoch, cancel, start))
            .await
            .unwrap_or_else(|err| {
                // A start that panicked released nothing. The voice lock is still this
                // join's, so no other call's state is here to clear.
                mark_idle(&mut self.state.lock());
                refusal(&format!("Could not connect your voice to the call: {err}"))
            });
        guard.armed = false;
        joined
    }

    async fn run_start(
        &'static self,
        user_id: String,
        epoch: u64,
        cancel: CancellationToken,
        start: Start,
    ) -> JoinCallResult {
        let mut locals = Locals::default();
        let mut stage = "computer";
        let result = tokio::select! {
            biased;
            _ = cancel.cancelled() => Ok(None),
            result = start(epoch, &mut locals, &mut stage) => result,
        };
        let refused = match result {
            Ok(Some(joined)) => return joined,
            Ok(None) => refusal("The call was ended while it was starting."),
            Err(err) => {
                log_error!(
                    json!({ "err": err_json(&err) }),
                    "[Call] Failed to start the voice"
                );
                let mut props = provider_props();
                props.insert("stage".to_string(), stage.to_string());
                track_event("call start failed", Some(&user_id), Some(props));
                refusal(&format!("Could not connect your voice to the call: {err}"))
            }
        };
        // The voice stays this start's until what it built is released.
        release(locals);
        mark_idle(&mut self.state.lock());
        refused
    }

    /// `None` when a `leave` or a shutdown ended the call while it started.
    async fn start(
        &'static self,
        input: JoinCallInput,
        epoch: u64,
        locals: &mut Locals,
        stage: &mut &'static str,
    ) -> anyhow::Result<Option<JoinCallResult>> {
        let computer = COMPUTER_SERVICE.open_local().await?;
        let audio = computer
            .call_audio()
            .ok_or_else(|| anyhow::anyhow!("The computer has no sound devices"))?;
        let desktop =
            desktop_size().ok_or_else(|| anyhow::anyhow!("The computer has no desktop"))?;
        let lost: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let seen = lost.clone();
        locals
            .unsubscribe
            .push(audio.on_lost(Arc::new(move |reason: String| {
                *seen.lock() = Some(reason.clone());
                if CALL_SERVICE.is_live(epoch) {
                    tokio::spawn(CALL_SERVICE.end(
                        epoch,
                        CallEndStatus::Error,
                        format!("audio lost: {reason}"),
                    ));
                }
            })));
        // Checked after each long await: the sound devices can die while the call starts.
        let check_audio = || match lost.lock().clone() {
            Some(reason) => Err(anyhow::anyhow!(
                "The computer's audio has stopped: {reason}"
            )),
            None => Ok(()),
        };
        check_audio()?;

        let mic_captured = audio.wait_for_mic_capture(MIC_WAIT_MS).await;
        let app = if mic_captured {
            audio.mic_client().await.map(|app| bounded_app(&app))
        } else {
            None
        };

        *stage = "session";
        let provider = get_realtime_provider();
        let delegated = provider.delegates_to_client();
        let voice = build_voice_instructions(VoiceInstructionsInput {
            user_id: input.user_id.clone(),
            agent_id: input.agent_id.clone(),
            call: VoiceCall::Call {
                desktop,
                backend: delegated,
            },
            response_mode: ResponseMode::Auto,
        })
        .await?;
        if !self.is_epoch(epoch) {
            return Ok(None);
        }
        check_audio()?;

        let session_cell: Arc<Mutex<Option<Weak<dyn VoiceSession>>>> = Arc::new(Mutex::new(None));
        let spend = RealtimeSpend::new(RealtimePurpose::Call, None);
        let (tools, client_delegation) = if delegated {
            let backend = CallBackend::new(CallBackendOptions {
                user_id: input.user_id.clone(),
                agent_id: input.agent_id.clone(),
                session_instructions: voice.session_instructions.clone().unwrap_or_default(),
                request_id: spend.request_id.clone(),
                run: Arc::new(|request| crate::invoke::invoke_stream(request).boxed()),
            });
            locals.backend = Some(backend.clone());
            let delegate: Arc<dyn ClientDelegate> = backend;
            (
                prepare_realtime_tools(&ToolSet::new(), RealtimeToolsOptions::default()),
                Some(delegate),
            )
        } else {
            let cell = session_cell.clone();
            let voice_channel: VoiceChannel = Arc::new(move || {
                cell.lock()
                    .as_ref()
                    .and_then(Weak::upgrade)
                    .map(|session| session as Arc<dyn ModelChannel>)
            });
            let call_computer = CallComputer::new(
                ComputerCaller {
                    user_id: input.user_id.clone(),
                    agent_id: input.agent_id.clone(),
                    thread_id: None,
                    mode: "call".to_string(),
                    origin_channel: None,
                    origin_channel_id: None,
                },
                voice_channel,
            );
            locals.call_computer = Some(call_computer.clone());
            let agent_tools = prepare_meeting_tools(MeetingToolBridgeInput {
                user_id: input.user_id.clone(),
                agent_id: input.agent_id.clone(),
                locked_in: voice.locked_in,
                call: true,
                ..Default::default()
            })
            .await?;
            (
                prepare_voice_chat_tools(agent_tools, Some(call_computer.tools()), None),
                None,
            )
        };
        let tool_count = tools.count;

        let call_computer = locals.call_computer.clone();
        let agent_voice = voice_for_agent(&voice.agent_name).await;
        let session_lost: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let seen_session = session_lost.clone();
        let conversation = provider.open_voice(VoiceSessionOptions {
            instructions: voice.instructions.clone(),
            // A call is a room, so it opens with nothing the agent recorded elsewhere.
            opening_context: None,
            tools,
            sink: audio.playback_sink(),
            sample_rate: MEETING_SAMPLE_RATE,
            response_mode: ResponseMode::Auto,
            agent_name: voice.agent_name.clone(),
            voice: Some(agent_voice.voice.clone()),
            spend,
            // As with the audio: a session lost while the call starts fails the start.
            on_session_lost: Some(Arc::new(move |reason: String| {
                *seen_session.lock() = Some(reason.clone());
                if CALL_SERVICE.is_live(epoch) {
                    tokio::spawn(CALL_SERVICE.end(epoch, CallEndStatus::Error, reason));
                }
            })),
            // The use is read when the answer ends: a Stop while its tools finish renews the
            // use, and the new one belongs to whatever is asked next.
            on_response_finished: call_computer.map(|call_computer| -> OnResponseFinished {
                Arc::new(move || {
                    let (current, mark) = call_computer.answer_ended();
                    let call_computer = call_computer.clone();
                    Box::new(move || {
                        COMPUTER_SERVICE.yield_use(&current);
                        call_computer.settle(mark);
                    })
                })
            }),
            transcript: None,
            client_delegation,
        })?;
        *session_cell.lock() = Some(Arc::downgrade(&conversation));
        locals.conversation = Some(conversation.clone());
        if let Some(backend) = &locals.backend {
            let session = Arc::downgrade(&conversation);
            backend.attach(Arc::new(move |delegation_id, text, say| {
                if let Some(session) = session.upgrade() {
                    session.answer_delegation(delegation_id, text, say);
                }
            }));
        }
        conversation.start().await?;
        if !self.is_epoch(epoch) {
            return Ok(None);
        }
        check_audio()?;
        if let Some(reason) = session_lost.lock().clone() {
            anyhow::bail!("The voice session closed: {reason}");
        }

        let live = conversation.clone();
        locals
            .unsubscribe
            .push(audio.on_capture(Arc::new(move |pcm| live.push_audio(&pcm))));
        let watch = CancellationToken::new();
        {
            let mut state = self.state.lock();
            if state.epoch != epoch {
                return Ok(None);
            }
            state.starting = None;
            state.live = Some(Live {
                locals: std::mem::take(locals),
                user_id: input.user_id.clone(),
                started_at: Instant::now(),
                mic_captured,
                watch: watch.clone(),
            });
            state.phase = Phase::Live;
        }
        // A loss between the last check and going live ended nothing, so it ends the call now.
        if let Some(reason) = lost.lock().clone().or_else(|| session_lost.lock().clone()) {
            tokio::spawn(self.end(epoch, CallEndStatus::Error, reason));
        }
        tokio::spawn(self.watch(epoch, audio, mic_captured, watch));
        if let Some(call_computer) = self.call_computer(epoch) {
            tokio::spawn(self.keep_computer_after_stops(epoch, call_computer));
        }

        // Told rather than prompted: the call app may still be in a lobby, where a greeting
        // reaches nobody. The voice greets once it hears the call.
        conversation.notify(if mic_captured {
            JOINED_NOTE
        } else {
            MIC_CLOSED_NOTE
        });
        log_info!(
            json!({ "micCaptured": mic_captured, "tools": tool_count, "delegated": delegated }),
            "[Call] Voice is live"
        );
        let mut props = provider_props();
        props.insert("mic_captured".to_string(), mic_captured.to_string());
        props.insert(
            "backend".to_string(),
            if delegated { "runs" } else { "voice" }.to_string(),
        );
        track_event("call started", Some(&input.user_id), Some(props));
        Ok(Some(JoinCallResult {
            success: true,
            mic_captured,
            app,
            message: if mic_captured {
                "Your voice is in the call.".to_string()
            } else {
                format!(
                    "Your voice is connected, but no app is using your microphone yet, so nobody hears you. Unmute in the call app, or choose \"{}\" as its microphone.",
                    crate::prompts::call_prompt::CALL_MICROPHONE
                )
            },
        }))
    }

    pub async fn leave(&'static self) -> String {
        let epoch = {
            let state = self.state.lock();
            if matches!(state.phase, Phase::Idle | Phase::Ending) {
                return "You are not in a call.".to_string();
            }
            state.epoch
        };
        // A run of the call asks for this, and the ending stops that run, so the ending runs
        // on a task of its own.
        let ending = tokio::spawn(self.end(
            epoch,
            CallEndStatus::Completed,
            "the agent left".to_string(),
        ));
        if let Err(err) = ending.await {
            log_warn!(
                json!({ "err": err.to_string() }),
                "[Call] The ending failed"
            );
        }
        "Your voice has left the call.".to_string()
    }

    /// The user finished a help request the call raised: the call looks and carries on.
    /// `false` when no call is running.
    pub fn continue_computer(&self, reason: &str) -> bool {
        let text = format!(
            "Your user finished helping on the computer. The help request was: {}. Look at the screen and carry on with what the call asked for.",
            serde_json::to_string(reason).unwrap_or_default()
        );
        let state = self.state.lock();
        let Some(live) = &state.live else {
            return false;
        };
        match (&live.locals.backend, &live.locals.conversation) {
            (Some(backend), _) => backend.ask(text),
            (None, Some(conversation)) => {
                conversation.ask(&[text], None);
            }
            (None, None) => return false,
        }
        true
    }

    /// Tell the call's voice `text`, without asking for an answer.
    pub fn tell(&self, text: &str) -> bool {
        let conversation = self
            .state
            .lock()
            .live
            .as_ref()
            .and_then(|live| live.locals.conversation.clone());
        match conversation {
            Some(conversation) => {
                conversation.notify(text);
                true
            }
            None => false,
        }
    }

    /// Called from the shutdown path, before the computer closes.
    pub async fn shutdown(&'static self) {
        let epoch = {
            let state = self.state.lock();
            if state.phase == Phase::Idle {
                return;
            }
            state.epoch
        };
        log_info!("[Call] Shutting down — ending the call");
        self.end(
            epoch,
            CallEndStatus::Completed,
            "the runtime is shutting down".to_string(),
        )
        .await;
        // A call that was starting releases its devices on its own task.
        for _ in 0..100 {
            if !self.is_active() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Whether a call is running, starting or ending, for a caller that must not interrupt one.
    pub fn is_active(&self) -> bool {
        self.state.lock().phase != Phase::Idle
    }

    fn is_epoch(&self, epoch: u64) -> bool {
        self.state.lock().epoch == epoch
    }

    fn is_live(&self, epoch: u64) -> bool {
        let state = self.state.lock();
        state.epoch == epoch && state.phase == Phase::Live
    }

    fn call_computer(&self, epoch: u64) -> Option<Arc<CallComputer>> {
        let state = self.state.lock();
        if state.epoch != epoch {
            return None;
        }
        state.live.as_ref()?.locals.call_computer.clone()
    }

    fn conversation(&self, epoch: u64) -> Option<Arc<dyn VoiceSession>> {
        let state = self.state.lock();
        if state.epoch != epoch {
            return None;
        }
        state.live.as_ref()?.locals.conversation.clone()
    }

    /// Tells the voice when the call app takes and releases the microphone, and ends the
    /// call when it hangs up or reaches the time limit.
    async fn watch(
        &'static self,
        epoch: u64,
        audio: Arc<dyn CallAudio>,
        mic_captured: bool,
        stop: CancellationToken,
    ) {
        let limit = Duration::from_secs(CONFIG.meeting_timeout_minutes.max(1) as u64 * 60);
        let notify = move |text: &str| {
            if let Some(conversation) = CALL_SERVICE.conversation(epoch) {
                conversation.notify(text);
            }
        };
        let ending = tokio::select! {
            ending = watch_microphone(audio.as_ref(), mic_captured, limit, notify) => ending,
            _ = stop.cancelled() => return,
        };
        self.end(epoch, ending.0, ending.1.to_string()).await;
    }

    /// A Stop ends the computer task, not the call: the call goes on with a new use of the
    /// computer, and the voice hears that the task was stopped.
    async fn keep_computer_after_stops(
        &'static self,
        epoch: u64,
        call_computer: Arc<CallComputer>,
    ) {
        loop {
            let signal = call_computer.current().signal.clone();
            signal.cancelled().await;
            if !self.is_epoch(epoch) {
                return;
            }
            let (ended, next) = call_computer.renew();
            COMPUTER_SERVICE.finish(&ended);
            if !self.is_epoch(epoch) {
                COMPUTER_SERVICE.finish(&next);
                return;
            }
            if let Some(conversation) = self.conversation(epoch) {
                conversation.notify(STOPPED_NOTE);
            }
        }
    }

    /// The one ending, for every way a call ends.
    async fn end(&'static self, epoch: u64, status: CallEndStatus, reason: String) {
        let live = {
            let mut state = self.state.lock();
            if cancel_start(&mut state, epoch) {
                drop(state);
                log_info!(
                    json!({ "status": status.as_str(), "reason": reason }),
                    "[Call] The call ended while it was starting"
                );
                return;
            }
            if state.epoch != epoch || state.phase != Phase::Live {
                return;
            }
            state.phase = Phase::Ending;
            state.epoch += 1;
            state.live.take()
        };
        log_info!(
            json!({ "status": status.as_str(), "reason": reason }),
            "[Call] Voice left the call"
        );
        if let Some(live) = live {
            live.watch.cancel();
            let voice = live
                .locals
                .conversation
                .as_ref()
                .map(|conversation| conversation.statistics());
            let runs = live
                .locals
                .backend
                .as_ref()
                .map(|backend| backend.statistics())
                .unwrap_or_default();
            release(live.locals);
            let mut props = provider_props();
            props.insert("status".to_string(), status.as_str().to_string());
            props.insert(
                "duration_ms".to_string(),
                live.started_at.elapsed().as_millis().to_string(),
            );
            props.insert("mic_captured".to_string(), live.mic_captured.to_string());
            props.insert("delegations".to_string(), runs.delegations.to_string());
            props.insert(
                "tool_calls".to_string(),
                (runs.tool_calls + voice.map(|v| v.tool_calls).unwrap_or(0)).to_string(),
            );
            props.insert(
                "backend_input_tokens".to_string(),
                runs.input_tokens.to_string(),
            );
            props.insert(
                "backend_output_tokens".to_string(),
                runs.output_tokens.to_string(),
            );
            track_event("call ended", Some(&live.user_id), Some(props));
        }
        mark_idle(&mut self.state.lock());
    }
}

/// Watch the microphone until the call is over: released for `HANG_UP` once a program
/// recorded it, never recorded for `NEVER_JOINED`, or `limit` after the start. What the
/// desktop plays has no part in it, since every program on the desktop plays there.
async fn watch_microphone(
    audio: &dyn CallAudio,
    mic_captured: bool,
    limit: Duration,
    notify: impl Fn(&str),
) -> (CallEndStatus, &'static str) {
    let started = Instant::now();
    let deadline = started + limit;
    let mut captured = mic_captured;
    let mut ever_captured = mic_captured;
    let mut released_at: Option<Instant> = None;
    loop {
        tokio::select! {
            _ = tokio::time::sleep(MIC_POLL) => {}
            _ = tokio::time::sleep_until(deadline) => {
                return (CallEndStatus::Timeout, "the call reached its time limit");
            }
        }
        let now_captured = audio.is_mic_captured().await;
        let now = Instant::now();
        if now_captured != captured {
            captured = now_captured;
            ever_captured |= captured;
            released_at = (!captured).then_some(now);
            notify(if captured {
                MIC_OPEN_NOTE
            } else {
                MIC_CLOSED_NOTE
            });
        }
        if released_at.is_some_and(|at| now - at >= HANG_UP) {
            return (
                CallEndStatus::HungUp,
                "the call app let go of the microphone",
            );
        }
        if !ever_captured && now - started >= NEVER_JOINED {
            return (CallEndStatus::HungUp, "no call app used the microphone");
        }
    }
}

/// Stop what a start built, and close the call's help requests. Never fails: it runs on the
/// way out of a failure too. Called only while the call holds the voice, so the requests
/// are this call's.
fn release(locals: Locals) {
    for unsubscribe in locals.unsubscribe {
        unsubscribe();
    }
    if let Some(backend) = &locals.backend {
        backend.stop_all();
    }
    if let Some(conversation) = &locals.conversation {
        conversation.stop();
    }
    if let Some(call_computer) = &locals.call_computer {
        COMPUTER_SERVICE.finish(&call_computer.current());
    }
    COMPUTER_HELP_SERVICE.end_call();
}

/// Free the runtime's voice. The two are one act — see the file comment.
fn mark_idle(state: &mut State) {
    state.phase = Phase::Idle;
    state.starting = None;
    state.live = None;
    VOICE_SESSION_LOCK.release(VoiceSessionKind::Call);
}

fn provider_props() -> IndexMap<String, String> {
    IndexMap::from([
        (
            "inference_provider".to_string(),
            CONFIG
                .realtime_inference_provider
                .clone()
                .unwrap_or_else(|| "unknown".to_string()),
        ),
        (
            "inference_source".to_string(),
            CONFIG.realtime_source.as_str().to_string(),
        ),
    ])
}

/// A program's name as the desktop reports it, on one line and bounded.
fn bounded_app(app: &str) -> String {
    app.chars()
        .filter(|c| !c.is_control())
        .take(APP_MAX_CHARS)
        .collect()
}

fn refusal(message: &str) -> JoinCallResult {
    JoinCallResult {
        success: false,
        mic_captured: false,
        app: None,
        message: message.to_string(),
    }
}

#[cfg(test)]
#[path = "call_service_tests.rs"]
mod tests;
