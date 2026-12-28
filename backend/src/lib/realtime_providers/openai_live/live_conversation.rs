//! A voice call on the Live API: call audio in, agent speech out, and the agent's tools run
//! for the model's backend.
//!
//! The model takes its own turns and yields the floor by itself, so this holds no response
//! policy, gate or barge-in. What it keeps is what the model cannot see: the room's
//! speaker and roster readings, the tool runs, and the counters the service reports.

use std::sync::{Arc, Weak};

use async_trait::async_trait;
use bytes::Bytes;
use parking_lot::Mutex;
use serde_json::{Value, json};

use crate::lib::inference_gate::INFERENCE_GATE;
use crate::lib::realtime_providers::call_voices::CallVoices;
use crate::lib::realtime_providers::model_audio::ModelAudio;
use crate::lib::realtime_providers::openai_live::live_session::{
    LiveSession, LiveSessionEvent, LiveSessionOptions, NoRoom,
};
use crate::lib::realtime_providers::openai_realtime::openai_endpoint::RealtimeEndpoint;
use crate::lib::realtime_providers::openai_realtime::realtime_session::RealtimeFunctionCall;
use crate::lib::realtime_providers::room_readings::RoomReadings;
use crate::lib::realtime_providers::speaker_timeline::{Participant, Speaker, SpeakerTimeline};
use crate::lib::realtime_providers::voice_session::{
    EffectiveMode, RecordingSegment, VoiceSession, VoiceSessionOptions, VoiceSessionStats,
};
use crate::lib::realtime_providers::voice_tools::{CallOutcome, VoiceTools};
use crate::lib::realtime_providers::voice_transcript::{
    MODEL_BYTES_PER_MS, SETTLE_MS, Side, TimedTranscript, VoiceTranscript, tell,
};
use crate::services::computer::agent_computer::ModelChannel;
use crate::services::meeting::audio_playback::AudioPlayback;
use crate::services::meeting::meeting_provider_interface::SpeakerReading;
use crate::services::meeting::transcript_log::{self, format_transcript};
use crate::{log_info, log_warn};

/// The one playback item a Live session's speech is queued under: the audio is one
/// continuous stream, with no items to tell apart.
const SPEECH_ITEM: &str = "live";

/// What `speak_now` tells the model.
const SPEAK_NOW: &str = "Act on what you were just told, out loud, now.";

/// What the voice model is told before it hears a recording's narration.
const NARRATION_NOTE: &str = "What follows is what your user said while they recorded their screen, played back now. Your backend has the pictures.";

/// `NARRATION_NOTE` for a recording whose pictures the backend had no room for.
const NARRATION_WITHOUT_PICTURES: &str = "What follows is what your user said while they recorded their screen, played back now. The recording's pictures did not fit in your backend's room for this call, so tell your user you could not see them.";

/// `NARRATION_NOTE` once the backend's input has no room for anything more.
const NARRATION_WITHOUT_ROOM: &str = "What follows is what your user said while they recorded their screen, played back now. Your backend has no room left in this call, so tell your user you could not see the recording, and that a new call starts with room again.";

/// What the voice model is told about a recording nobody spoke over whose pictures the
/// backend had no room for.
const RECORDING_DID_NOT_FIT: &str = "Your user recorded their screen, but the recording's pictures did not fit in your backend's room for this call. Tell your user now that you could not see the recording, and that a shorter one may fit.";

/// `RECORDING_DID_NOT_FIT` once the backend's input has no room for anything more.
const RECORDING_WITHOUT_ROOM: &str = "Your user recorded their screen, but your backend has no room left in this call. Tell your user now that you could not see the recording, and that a new call starts with room again.";

/// The stretch of a recording's narration its loudness is measured over: 20 ms of pcm16 at
/// 24 kHz.
const SPEECH_WINDOW_BYTES: usize = 960;

/// The RMS level a window must pass to count as speech: about -44 dBFS, above the hiss of a
/// quiet microphone and below a quiet voice.
const SPEECH_LEVEL: f64 = 200.0;

/// How many such windows in one stretch make a narration someone spoke: 200 ms, longer than
/// a click or a keystroke.
const SPEECH_WINDOWS: usize = 10;

/// How many quiet windows a stretch of speech can hold and still be one stretch: 40 ms, the
/// dip between two syllables, shorter than the time between two keystrokes.
const SPEECH_GAP_WINDOWS: usize = 2;

/// What `stop_speaking` tells the model.
const STOP_SPEAKING: &str =
    "Stop speaking now. Your user has taken the floor; wait for them to speak.";

/// Who is talking now: the room, or the agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Floor {
    #[default]
    Nobody,
    Room,
    Agent,
}

#[derive(Default)]
struct ConversationState {
    responses: i64,
    responses_failed: i64,
    tool_calls: i64,
    interruptions: i64,
    /// Stretches of the room's speech between two of the agent's.
    utterances: i64,
    attributed_utterances: i64,
    unattributed_utterances: i64,
    floor: Floor,
    /// The room's words since the agent last spoke, for the transcript log.
    heard: String,
    /// Who the answer being spoken is for — see `answering_speaker`.
    answering: Option<SpeakerReading>,
    room: RoomReadings,
    stopped: bool,
    /// The call's audio clock in ms: the model's audio streams in real time, silence
    /// included, so what has arrived measures how long the call has run.
    clock_ms: f64,
    /// The call's words in spoken order, for a session that keeps them.
    timed: TimedTranscript,
    /// The captions last sent that hold words, one for each side.
    captions: Vec<(Side, String)>,
    /// Who could be heard when, on a group's call.
    speakers: Option<SpeakerTimeline>,
    /// The voices the model was last told of on it.
    voices: CallVoices,
    /// When the person's microphone last held a loud window, for a session that keeps the
    /// call's words.
    spoke_at: Option<std::time::Instant>,
    /// When the agent's audio last held a loud window, for a session that keeps the call's
    /// words.
    agent_spoke_at: Option<std::time::Instant>,
    /// Set from the hang-up until the stop, while the last words heard may still arrive.
    hearing_out: bool,
    /// The `[Meeting:Heard]` sentences written so far.
    #[cfg(test)]
    heard_lines: Vec<String>,
}

impl ConversationState {
    /// Whether the person has hung up.
    fn ended(&self) -> bool {
        self.stopped || self.hearing_out
    }
}

pub struct LiveConversation {
    options: VoiceSessionOptions,
    session: Arc<LiveSession>,
    tools: Arc<VoiceTools>,
    playback: AudioPlayback,
    audio: ModelAudio,
    state: Mutex<ConversationState>,
    this: Weak<LiveConversation>,
}

impl LiveConversation {
    /// Build the session and playback, and wire them together. Fails for a rate
    /// `ModelAudio` refuses.
    pub fn new(
        options: VoiceSessionOptions,
        endpoint_override: Option<RealtimeEndpoint>,
    ) -> anyhow::Result<Arc<Self>> {
        let audio = ModelAudio::new(options.sample_rate)?;
        let tools = VoiceTools::new(options.tools.clone(), options.spend.clone());
        let session = LiveSession::new(LiveSessionOptions {
            instructions: options.instructions_with_catalog(),
            tools: tools.declared().as_ref().clone(),
            voice: options.voice.clone(),
            opening_context: options.opening_context.clone(),
            endpoint_override,
            spend: options.spend.clone(),
        });
        let playback = AudioPlayback::new(options.sink.clone(), options.sample_rate);
        let state = ConversationState {
            speakers: options.group.is_some().then(SpeakerTimeline::default),
            ..Default::default()
        };
        let conversation = Arc::new_cyclic(|this| LiveConversation {
            session,
            tools,
            playback,
            audio,
            state: Mutex::new(state),
            this: this.clone(),
            options,
        });
        let weak = conversation.this.clone();
        conversation.session.on(Arc::new(move |event| {
            if let Some(conversation) = weak.upgrade() {
                conversation.on_session_event(event);
            }
        }));
        Ok(conversation)
    }

    fn on_session_event(&self, event: &LiveSessionEvent) {
        match event {
            LiveSessionEvent::Audio(pcm) => {
                {
                    let mut state = self.state.lock();
                    if state.ended() {
                        return;
                    }
                    if self.options.transcript.is_some() && has_a_loud_window(pcm) {
                        state.agent_spoke_at = Some(std::time::Instant::now());
                    }
                }
                self.playback
                    .enqueue(Bytes::from(self.audio.from_model(pcm)), SPEECH_ITEM);
                self.advance_clock(pcm.len());
            }
            LiveSessionEvent::Heard {
                text,
                start_ms,
                said_in,
            } => {
                self.on_heard(text);
                self.transcribe(|state, clock_ms| {
                    let last = state.timed.last_heard().and_then(Speaker::as_deref);
                    let by = state.speakers.as_ref().map(|s| s.speaker(*said_in, last));
                    state
                        .timed
                        .heard(by, text, start_ms.unwrap_or_default(), clock_ms);
                });
            }
            LiveSessionEvent::Said { text, start_ms } => {
                self.on_said();
                self.transcribe(|state, clock_ms| {
                    state
                        .timed
                        .agent(text, start_ms.unwrap_or_default(), clock_ms);
                });
            }
            LiveSessionEvent::FunctionCall(call) => self.on_function_call(call),
            LiveSessionEvent::ResponseDone => {
                self.state.lock().responses += 1;
                if let Some(finished) = self.options.on_response_finished.clone() {
                    self.tools.after_running(finished());
                }
            }
            LiveSessionEvent::ResponseFailed => self.state.lock().responses_failed += 1,
            LiveSessionEvent::ApiError { message } => {
                log_warn!("[Meeting] Live API reported: {}", message);
            }
            LiveSessionEvent::Closed { reason } => {
                log_info!("[Meeting] Live session closed: {}", reason);
                // A close nobody asked for ends the agent's part in the call.
                if !self.state.lock().stopped
                    && let Some(lost) = &self.options.on_session_lost
                {
                    lost(reason.clone());
                }
            }
        }
    }

    /// The room speaks. The first words after the agent's open an utterance, whose speaker
    /// the platform's reading names when it can.
    fn on_heard(&self, text: &str) {
        let attributed = self.current_speaker().is_some();
        let mut state = self.state.lock();
        if state.floor != Floor::Room {
            state.floor = Floor::Room;
            state.utterances += 1;
            if attributed {
                state.attributed_utterances += 1;
            } else {
                state.unattributed_utterances += 1;
            }
        }
        state.heard.push_str(text);
    }

    fn on_said(&self) {
        self.state.lock().voices.agent_spoke();
        self.take_turn();
    }

    /// Tell the model whose voice it hears, when `changed` answers that it is another one.
    fn tell_voices(&self, changed: impl FnOnce(&mut CallVoices) -> bool) {
        let Some(group) = &self.options.group else {
            return;
        };
        let note = {
            let voices = &mut self.state.lock().voices;
            changed(voices).then(|| voices.note(&group.signed_in))
        };
        if let Some(note) = note {
            self.notify(&note);
        }
    }

    /// Put a transcript piece in order, as `put` does with the call's audio clock, and caption
    /// it.
    fn transcribe(&self, put: impl FnOnce(&mut ConversationState, f64)) {
        let Some(transcript) = self.options.transcript.clone() else {
            return;
        };
        // Under the lock, as `advance_clock` sends, so captions arrive in the order made.
        let mut state = self.state.lock();
        if state.stopped {
            return;
        }
        let clock = state.clock_ms;
        put(&mut state, clock);
        let captions = changed_captions(&mut state);
        send_captions(&*transcript, captions);
    }

    /// Move the audio clock on by `bytes` of the model's audio, and release what settled.
    fn advance_clock(&self, bytes: usize) {
        let Some(transcript) = self.options.transcript.clone() else {
            return;
        };
        // Told under the lock, so what this releases comes before what `silence` releases.
        let mut state = self.state.lock();
        if state.stopped || state.hearing_out {
            return;
        }
        state.clock_ms += bytes as f64 / MODEL_BYTES_PER_MS;
        let clock = state.clock_ms;
        let released = state.timed.release(clock);
        let captions = changed_captions(&mut state);
        tell(&*transcript, released);
        send_captions(&*transcript, captions);
    }

    /// The agent takes its turn, by speaking or by a call its backend makes, whichever comes
    /// first. That pins who it is answering, so a tool such as `meeting_speaker` reads the
    /// speaker of this turn, and closes the room's utterance for the log.
    fn take_turn(&self) {
        let speaker = self.current_speaker();
        let heard = {
            let mut state = self.state.lock();
            if state.floor == Floor::Agent {
                return;
            }
            state.floor = Floor::Agent;
            state.answering = speaker;
            std::mem::take(&mut state.heard)
        };
        self.log_heard(&heard);
    }

    /// Write the room's words since the agent last spoke, when the log may hold them.
    fn log_heard(&self, heard: &str) {
        if heard.trim().is_empty() || !transcript_log::full() {
            return;
        }
        let sentence = format_transcript(heard);
        log_info!("[Meeting:Heard] {}", sentence);
        #[cfg(test)]
        self.state.lock().heard_lines.push(sentence);
    }

    fn on_function_call(&self, call: &RealtimeFunctionCall) {
        let Some(this) = self.this.upgrade() else {
            return;
        };
        // A call made once the person hung up acts for nobody.
        if self.state.lock().ended() {
            return;
        }
        self.take_turn();
        // Read once: a call the gate refuses runs no tool, so it is no step of the turn.
        let held = INFERENCE_GATE.held();
        {
            let mut state = self.state.lock();
            state.tool_calls += 1;
            if !held && self.options.transcript.is_some() {
                state.timed.tool();
            }
        }
        let call_id = call.call_id.clone();
        let channel: Arc<dyn ModelChannel> = this.clone();
        self.tools.start_unless_held(
            held,
            call.name.clone(),
            call.arguments_json.clone(),
            Some(channel),
            move |outcome| this.answer_call(&call_id, outcome),
        );
    }

    /// Hand a call's output back. Declarations a `load_tools` call changed are sent first,
    /// so the response the output continues can call what loaded.
    fn answer_call(&self, call_id: &str, outcome: CallOutcome) {
        if self.state.lock().ended() {
            return;
        }
        if let Some(declarations) = outcome.changed_tools {
            self.session.set_tools(declarations.as_ref().clone());
        }
        self.session.send_function_output(call_id, &outcome.output);
    }

    /// `push_audio`, with the gate read by the caller.
    fn hear(&self, pcm: &[u8], held: bool) {
        if !self.is_live() || self.state.lock().hearing_out {
            return;
        }
        let audio = self.audio.to_model(pcm);
        let ms = audio.len() as f64 / MODEL_BYTES_PER_MS;
        self.tell_voices(|voices| voices.audio(ms) || voices.fell_silent());
        if held {
            self.session.send_audio(&vec![0; audio.len()]);
            return;
        }
        if self.options.transcript.is_some() && has_a_loud_window(&audio) {
            self.state.lock().spoke_at = Some(std::time::Instant::now());
        }
        self.session.send_audio(&audio);
    }

    fn is_live(&self) -> bool {
        !self.state.lock().stopped && self.session.is_open()
    }

    /// `ask`, with the gate read by the caller. The backend, which holds the tools, gets the
    /// messages as one request and answers it, and the voice model gets them as context. A
    /// request sent while a backend response runs joins that response. While a secure
    /// takeover holds the inference gate (`held`), the answer waits for the gate to open.
    /// Refused once the session is closed, or when the request does not fit in the
    /// backend's input.
    pub(crate) fn ask_with_gate(&self, messages: &[String], mark: Option<u64>, held: bool) -> bool {
        if !self.is_live() {
            return false;
        }
        let content = messages
            .iter()
            .map(|message| json!({ "type": "input_text", "text": message }))
            .collect();
        if !self.session.ask_backend(content, held) {
            return false;
        }
        for message in messages {
            self.session.send_context(message);
        }
        if let Some(mark) = mark {
            self.told(mark);
        }
        true
    }

    /// Stop the call's audio. The room's words since the agent last spoke go to the log,
    /// since no turn of the agent's follows to write them, and the transcript hands over
    /// what it still holds.
    fn silence(&self) {
        let heard = {
            let mut state = self.state.lock();
            state.stopped = true;
            let rest = state.timed.finish();
            if let Some(transcript) = &self.options.transcript {
                tell(&**transcript, rest);
            }
            std::mem::take(&mut state.heard)
        };
        self.log_heard(&heard);
        self.playback.dispose();
    }
}

/// The captions that changed since they were last sent: each side's words not stored yet,
/// empty for a side that has none left.
fn changed_captions(state: &mut ConversationState) -> Vec<(Side, String)> {
    let captions = state.timed.captions();
    let sent = std::mem::replace(&mut state.captions, captions);
    let emptied = sent
        .iter()
        .filter(|(side, _)| !state.captions.iter().any(|(known, _)| known == side))
        .map(|(side, _)| (side.clone(), String::new()));
    let changed = state
        .captions
        .iter()
        .filter(|caption| !sent.contains(caption))
        .cloned();
    emptied.chain(changed).collect()
}

/// Send captions. The agent's words arrive after their audio, so all of a caption of its
/// speech has been heard.
fn send_captions(transcript: &dyn VoiceTranscript, captions: Vec<(Side, String)>) {
    for (side, caption) in captions {
        match side {
            Side::Agent => transcript.speaking(&caption, caption.chars().count()),
            Side::Heard(by) => transcript.listening(by.as_deref(), &caption),
        }
    }
}

/// The RMS level of a window of pcm16.
fn window_level(window: &[u8]) -> f64 {
    let squares: f64 = window
        .as_chunks::<2>()
        .0
        .iter()
        .map(|sample| f64::from(i16::from_le_bytes(*sample)).powi(2))
        .sum();
    (squares / (window.len() / 2) as f64).sqrt()
}

/// Whether pcm16 at 24 kHz holds one window louder than the microphone's own quiet. A
/// frame shorter than a window is one window.
fn has_a_loud_window(pcm: &[u8]) -> bool {
    if pcm.len() < SPEECH_WINDOW_BYTES {
        return pcm.len() >= 2 && window_level(pcm) > SPEECH_LEVEL;
    }
    pcm.as_chunks::<SPEECH_WINDOW_BYTES>()
        .0
        .iter()
        .any(|window| window_level(window) > SPEECH_LEVEL)
}

/// Whether a recording's narration, pcm16 at 24 kHz, has someone speaking in it rather
/// than only the microphone's own quiet. Speech is one stretch of loud windows; clicks and
/// keystrokes spread over the recording don't add up to it.
fn holds_speech(pcm: &[u8]) -> bool {
    let mut loud_in_stretch = 0;
    let mut quiet_in_a_row = 0;
    for window in pcm.as_chunks::<SPEECH_WINDOW_BYTES>().0 {
        if window_level(window) > SPEECH_LEVEL {
            loud_in_stretch += 1;
            quiet_in_a_row = 0;
            if loud_in_stretch >= SPEECH_WINDOWS {
                return true;
            }
        } else {
            quiet_in_a_row += 1;
            if quiet_in_a_row > SPEECH_GAP_WINDOWS {
                loud_in_stretch = 0;
            }
        }
    }
    false
}

#[async_trait]
impl VoiceSession for LiveConversation {
    /// Open the Live session; the opening context is its first message.
    async fn start(&self) -> anyhow::Result<()> {
        self.session.connect().await
    }

    /// While a secure takeover of the computer holds the inference gate, the model hears
    /// silence in place of the call, so it takes no turn on what is said then.
    fn push_audio(&self, pcm: &[u8]) {
        self.hear(pcm, INFERENCE_GATE.held());
    }

    /// Hand the recording's pictures to the backend, then play the narration to the voice
    /// model, which hands the request over itself. The backend takes no audio, so a recording
    /// nobody spoke over asks the backend to answer instead: the microphone is recorded the
    /// whole time, so its audio is there either way and only its loudness tells. That request
    /// waits for the outputs a running call owes, which send the held pictures and continue
    /// the backend. When the backend has no room for the pictures, the voice model is told so
    /// with the narration, or in place of the request.
    fn show_recording(&self, segments: &[RecordingSegment], note: &str) -> bool {
        if !self.is_live() {
            return false;
        }
        let mut content = vec![json!({ "type": "input_text", "text": note })];
        for segment in segments {
            content.push(json!({ "type": "input_text", "text": format!("At {}:", segment.label) }));
            content.extend(
                segment
                    .images
                    .iter()
                    .map(|image| json!({ "type": "input_image", "image_url": image })),
            );
        }
        let sent = self.session.send_recording(content);
        if INFERENCE_GATE.held() {
            // The voice model takes no turn while the gate is held, so it learns of a refusal
            // as context and tells the person once it speaks again.
            match sent {
                Ok(_) => {}
                Err(NoRoom::Bytes) => self.session.send_context(RECORDING_DID_NOT_FIT),
                Err(NoRoom::Items) => self.session.send_context(RECORDING_WITHOUT_ROOM),
            }
            return true;
        }
        let narration: Vec<u8> = segments
            .iter()
            .flat_map(|segment| segment.audio.iter().copied())
            .collect();
        if holds_speech(&narration) {
            let note = match sent {
                Ok(_) => NARRATION_NOTE,
                Err(NoRoom::Bytes) => NARRATION_WITHOUT_PICTURES,
                Err(NoRoom::Items) => NARRATION_WITHOUT_ROOM,
            };
            self.session.send_context(note);
            self.session.replay_audio(&narration);
            return true;
        }
        match sent {
            Ok(true) => self.session.request_response(),
            Ok(false) => {}
            Err(NoRoom::Bytes) => self.session.send_instruction(RECORDING_DID_NOT_FIT),
            Err(NoRoom::Items) => self.session.send_instruction(RECORDING_WITHOUT_ROOM),
        }
        true
    }

    /// Drop the speech not yet played and tell the model to yield the floor.
    fn stop_speaking(&self) {
        if !self.is_live() {
            return;
        }
        self.playback.flush();
        self.session.send_instruction(STOP_SPEAKING);
        self.state.lock().interruptions += 1;
    }

    fn speak_now(&self) {
        if !self.is_live() {
            return;
        }
        self.session.send_instruction(SPEAK_NOW);
    }

    fn ask(&self, messages: &[String], mark: Option<u64>) -> bool {
        self.ask_with_gate(messages, mark, INFERENCE_GATE.held())
    }

    /// The model hears the room and takes its own turns, so the count changes nothing.
    fn set_participant_count(&self, _count: Option<i64>) {}

    /// The model takes its own turns, so whether the room hears it changes nothing.
    fn set_audible(&self, _audible: bool) {}

    fn set_current_speaker(&self, reading: Option<SpeakerReading>) {
        let mut state = self.state.lock();
        if state.stopped {
            return;
        }
        state.room.set_current_speaker(reading);
    }

    /// The change begins where the audio given to the model ends, since it comes ahead of the
    /// audio it is in.
    fn set_speaking(&self, speaking: Vec<Arc<Participant>>) {
        let from_ms = self.session.given_ms();
        if let Some(speakers) = &mut self.state.lock().speakers {
            speakers.change(from_ms, speaking.clone());
        }
        self.tell_voices(|voices| voices.change(speaking));
    }

    fn current_speaker(&self) -> Option<SpeakerReading> {
        self.state.lock().room.current_speaker()
    }

    /// Who was speaking when the agent began its current answer.
    fn answering_speaker(&self) -> Option<SpeakerReading> {
        self.state.lock().answering.clone()
    }

    fn roster(&self) -> Vec<String> {
        self.state.lock().room.roster()
    }

    /// Tell the model who is in the call when that changes.
    fn set_participant_names(&self, names: &[String]) {
        let change = {
            let mut state = self.state.lock();
            if state.stopped {
                return;
            }
            state
                .room
                .set_participant_names(&self.options.agent_name, names)
        };
        if let Some(change) = change {
            self.notify(&change.note);
        }
    }

    /// `None`: the model takes its own turns.
    fn response_mode(&self) -> Option<EffectiveMode> {
        None
    }

    fn is_open(&self) -> bool {
        self.is_live()
    }

    fn told(&self, mark: u64) {
        if self.options.transcript.is_some() {
            let mut state = self.state.lock();
            let clock_ms = state.clock_ms;
            state.timed.told(mark, clock_ms);
        }
    }

    fn statistics(&self) -> VoiceSessionStats {
        let (bytes, items, refused) = self.session.backend_input();
        let state = self.state.lock();
        VoiceSessionStats {
            backend_input_bytes: bytes as i64,
            backend_input_items: items as i64,
            backend_refused: refused,
            responses: state.responses,
            responses_failed: state.responses_failed,
            tool_calls: state.tool_calls,
            interruptions: state.interruptions,
            utterances: state.utterances,
            attributed_utterances: state.attributed_utterances,
            unattributed_utterances: state.unattributed_utterances,
            ..VoiceSessionStats::default()
        }
    }

    /// `silence()` sets `stopped` before the socket closes, so the `Closed` event that
    /// follows does not fire `on_session_lost`.
    fn stop(&self) {
        if self.state.lock().stopped {
            return;
        }
        self.silence();
        self.session.close();
    }

    /// The call waits `SETTLE_MS` after the last loud window of either side, which bounds
    /// how late their words arrive, because the session sends no end of speech.
    async fn hang_up(&self) {
        let clock = {
            let mut state = self.state.lock();
            if state.stopped {
                return;
            }
            state.hearing_out = true;
            state.clock_ms
        };
        // Read once the clock stops, so the clock and the backlog count the same audio.
        let unplayed = self.playback.unplayed_ms();
        let wait = {
            let mut state = self.state.lock();
            state.timed.hang_up(clock - unplayed);
            state
                .spoke_at
                .max(state.agent_spoke_at)
                .filter(|_| self.options.transcript.is_some())
                .map(|at| {
                    let until = at + std::time::Duration::from_millis(SETTLE_MS as u64);
                    until.saturating_duration_since(std::time::Instant::now())
                })
        };
        // Nobody hears the agent from now on.
        self.playback.flush();
        if let Some(wait) = wait {
            let until = tokio::time::Instant::now() + wait;
            while tokio::time::Instant::now() < until && self.session.is_open() {
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        }
        self.stop();
    }
}

impl ModelChannel for LiveConversation {
    /// Tell the model something that happened rather than was said.
    fn notify(&self, text: &str) {
        if self.state.lock().stopped {
            return;
        }
        self.session.send_context(text);
    }

    /// Show the backend a picture of the screen. Returns whether the backend's input took it.
    fn show_image(&self, image_url: &str, note: &str) -> bool {
        self.is_live()
            && self
                .session
                .send_screen_picture(picture(image_url, note))
                .is_some()
    }

    /// Show the backend an image a tool returned. Returns whether the backend's input took it.
    fn show_tool_image(&self, image_url: &str, note: &str) -> bool {
        self.is_live()
            && self
                .session
                .send_tool_image(picture(image_url, note))
                .is_some()
    }
}

/// A picture for the backend, behind the note that says where it came from.
fn picture(image_url: &str, note: &str) -> Vec<Value> {
    vec![
        json!({ "type": "input_text", "text": note }),
        json!({ "type": "input_image", "image_url": image_url }),
    ]
}

#[cfg(test)]
mod tests;
