//! The conversation itself: meeting audio in, agent speech out.
//!
//! Wires the five collaborators into one loop and owns nothing else — the browser,
//! the audio devices and the meeting's lifecycle all belong to the service above:
//!
//! ```text
//!     capture → Downsampler → RealtimeSession → Upsampler → AudioPlayback
//!                                        │
//!                                   ResponsePolicy (open room, or gate it?)
//!                                        │
//!                                   AddressedAudioGate (was that said to me?)
//!                                        │
//!                                   BargeInPolicy (yields the floor to humans)
//!                                        │
//!                                   ToolBridge (runs the agent's real tools)
//! ```
//!
//! The two resamplers are there for a transport that speaks 48 kHz, which a browser on a
//! virtual audio device does. A transport that already speaks the model's 24 kHz says so
//! in `sample_rate`, and both become identity.
//!
//! Every response on this session is one asked for here: the server is configured
//! never to answer on its own, so an utterance becomes speech only if this decides
//! it was aimed at the agent.
//!
//! That decision happens in exactly one place — when the turn detector closes an
//! utterance. It is both the earliest moment the audio can be pointed at and the
//! earliest the agent should speak, so there is no verdict to hold back for a later
//! boundary and no second path that could answer the same sentence twice. An earlier
//! design judged a partial transcript as well, to hide a text classifier's latency
//! behind the rest of the sentence, and most of the machinery here existed to
//! reconcile the two verdicts that produced.
//!
//! On a group's call, this closes an utterance too, when another voice joins: the turn
//! detector hears one voice after another as one speech. It also closes one the detector
//! leaves open after everyone has stopped. The model reads who said an utterance in front of
//! it.
//!
//! An answer on a group's call does not start over somebody else. One that arrives while
//! others can be heard waits, unheard. It plays when they made only a short sound and stopped.
//! It is given up when they said words, and the agent owes it: it answers once their utterance
//! has closed and everyone is quiet, without the question whether it was said to it.
//!
//! The one subtlety left is the ordering between a new utterance and a pending pause.
//! When the model starts speaking again while a barge-in pause is still undecided,
//! the stale audio has to be dropped *before* the new audio queues, or the two get
//! spliced into one garbled utterance. Hence `commit_if_pending()` ahead of the
//! enqueue rather than after.

use std::collections::HashMap;
use std::sync::{Arc, Weak};

use async_trait::async_trait;
use bytes::Bytes;
use parking_lot::Mutex;

use crate::config::CONFIG;
use crate::lib::inference_gate::INFERENCE_GATE;
use crate::lib::realtime_providers::call_voices::CallVoices;
use crate::lib::realtime_providers::model_audio::ModelAudio;
use crate::lib::realtime_providers::openai_realtime::addressed_audio_gate::{
    ADDRESSED_DEADLINE_MS, JudgeAddressedInput, judge_addressed,
};
use crate::lib::realtime_providers::openai_realtime::barge_in::{BargeInHandlers, BargeInPolicy};
use crate::lib::realtime_providers::openai_realtime::openai_endpoint::RealtimeEndpoint;
use crate::lib::realtime_providers::openai_realtime::realtime_session::{
    RealtimeFunctionCall, RealtimeSession, RealtimeSessionEvent, RealtimeSessionOptions,
};
use crate::lib::realtime_providers::openai_realtime::response_policy::{
    ResponsePolicy, ResponsePolicyOptions, TurnDecision,
};
use crate::lib::realtime_providers::openai_realtime::utterances::Utterances;
use crate::lib::realtime_providers::room_readings::RoomReadings;
use crate::lib::realtime_providers::speaker_timeline::{Participant, Speaker, SpeakerTimeline};
use crate::lib::realtime_providers::voice_session::{
    EffectiveMode, RecordingSegment, VoiceSession, VoiceSessionOptions, VoiceSessionStats,
};
use crate::lib::realtime_providers::voice_tools::{CallOutcome, VoiceTools};
use crate::lib::realtime_providers::voice_transcript::{
    ItemTranscript, MODEL_BYTES_PER_MS, SoundTags, Spoken, heard_chars, tell,
};
use crate::prompts::voice_chat_prompt::speaking_now;
use crate::services::computer::agent_computer::ModelChannel;
use crate::services::meeting::audio_playback::{AudioPlayback, PlaybackSnapshot, clock_ms};
use crate::services::meeting::meeting_provider_interface::SpeakerReading;
use crate::services::meeting::transcript_log::format_transcript;
use crate::support::js::round as js_round;
use crate::{log_debug, log_info, log_warn};

/// The conversation's own counters and readings, behind one lock.
#[derive(Default)]
struct ConversationState {
    responses: i64,
    tool_calls: i64,
    interruptions: i64,
    gate_calls: i64,
    gate_failed: i64,
    gate_latency_ms: i64,
    gate_superseded: i64,
    responses_failed: i64,
    /// The newest utterance the turn detector has closed.
    ///
    /// A verdict names the utterance it judged, but the response that follows does
    /// not: `request_response()` asks the model to answer the conversation as it now
    /// stands. So a yes for one utterance, arriving after a later one has closed,
    /// would make the agent answer the later one — which nothing judged. Compared
    /// before speaking so that cannot happen.
    newest_item_id: Option<String>,
    attributed_utterances: i64,
    unattributed_utterances: i64,
    /// Who the answer being spoken is for — see `answering_speaker`.
    answering: Option<SpeakerReading>,
    current_item_id: Option<String>,
    /// When the room last fell silent, and why the agent is about to break it.
    ///
    /// Latency is the whole experience of talking to something in a meeting, and until
    /// now nothing measured the part people actually feel: the gap between finishing a
    /// sentence and hearing a reply start. The gate's own elapsed time is not that
    /// number — a verdict reached while the speaker was still talking costs the room
    /// nothing, and one reached after they stopped costs all of it.
    silence_since: Option<i64>,
    /// When a response was asked for, and what decided it.
    pending_answer: Option<(i64, String)>,
    /// Who is speaking and who is in the room. The roster is handed to the gate on every
    /// judgement and read by `meeting_speaker`, so the model answers "who is in this
    /// call?" from the same list the gate is judged against.
    room: RoomReadings,
    stopped: bool,
    /// The call's words in item order, for a session that keeps them.
    items: ItemTranscript,
    /// The ms of audio each of the agent's items has had, to place a cut in its text.
    audio_ms_by_item: HashMap<String, f64>,
    /// The agent's item the captions follow, its text so far, and how many characters of it
    /// were last said to be heard.
    captioned: Option<(String, String, usize)>,
    /// Set from before the playback is flushed until the cut is placed, so no answer is
    /// stored whole in between.
    cutting: bool,
    /// Messages given while a response was open, marked once it ends: that response was
    /// asked for before them, so it does not answer them.
    told_later: Vec<u64>,
    /// Which part of the audio given to the model each utterance holds.
    utterances: Utterances,
    /// Who could be heard when, on a group's call.
    speakers: Option<SpeakerTimeline>,
    /// The voices heard now on it, to tell when another one joins.
    voices: CallVoices,
    /// Since when the answer in the playback waits for the others to stop, on the clock of the
    /// audio given to the model.
    waiting_from_ms: Option<f64>,
    /// Set from when a waiting answer is given up until another one is asked for.
    owed: bool,
    /// Set when the answer started within a speech the turn detector holds open, so that it
    /// does not report the start of the next one.
    in_open_speech: bool,
    /// The item a cut ended while it was captioned, so its caption is emptied once its words
    /// are stored.
    clear_caption: Option<String>,
}

/// How often the captions say how far the agent's speech has played.
const CAPTION_TICK_MS: u64 = 250;

/// How far short of an item's audio the playback may count it as played, for rounding.
const PLAYED_SLACK_MS: f64 = 50.0;

/// The least speech an utterance closed here holds, in ms. The shortest words are longer.
const SPEECH_MS: f64 = 200.0;

/// How long everyone has been quiet when an utterance still open is closed here, in ms. The
/// turn detector waits 4 s at most, but closes none while the account is over its token limit.
const QUIET_MS: f64 = 5_000.0;

/// How long everyone on a group's call has been quiet when an answer can start, in ms. Longer
/// than the pause between two sentences.
const PAUSE_MS: f64 = 500.0;

/// How long an answer waits for the server to report a sound that goes on as speech, or an
/// utterance as closed, in ms. The server reports both well within this time.
const REPORT_MS: f64 = 1_500.0;

/// How long a call that ends waits for the transcript of the person's last words.
const HEAR_OUT: std::time::Duration = std::time::Duration::from_secs(3);

pub struct VoiceConversation {
    options: VoiceSessionOptions,
    session: Arc<RealtimeSession>,
    tools: Arc<VoiceTools>,
    playback: AudioPlayback,
    barge_in: BargeInPolicy,
    response_policy: Mutex<ResponsePolicy>,
    audio: ModelAudio,
    state: Mutex<ConversationState>,
    /// Held through a cut, so two cuts never place their words against each other's flush.
    cuts: Mutex<()>,
    this: Weak<VoiceConversation>,
}

impl VoiceConversation {
    /// Build the session, the policy, playback and barge-in, and wire them together.
    ///
    /// Fails with `A voice conversation speaks 48000 or 24000 Hz, not {rate}` for any
    /// other rate. A tool catalog is appended to the instructions after a blank line.
    pub fn new(
        options: VoiceSessionOptions,
        endpoint_override: Option<RealtimeEndpoint>,
    ) -> anyhow::Result<Arc<Self>> {
        let rate = options.sample_rate;
        let audio = ModelAudio::new(rate)?;
        let tools = VoiceTools::new(options.tools.clone(), options.spend.clone());
        let mut state = ConversationState {
            speakers: options.group.is_some().then(SpeakerTimeline::default),
            ..Default::default()
        };
        let others = options.group.as_ref().map(|group| group.names.as_slice());
        let names = others
            .and_then(|others| state.room.set_others(&options.agent_name, others))
            .unwrap_or_else(|| vec![options.agent_name.clone()]);
        let session = RealtimeSession::new(RealtimeSessionOptions {
            instructions: options.instructions_with_catalog(),
            tools: tools.declared().as_ref().clone(),
            voice: options.voice.clone(),
            names,
            endpoint_override,
            spend: options.spend.clone(),
            transcribe: options.transcript.is_some(),
        });
        let response_policy = ResponsePolicy::new(ResponsePolicyOptions {
            mode: options.response_mode,
        });
        let playback = AudioPlayback::new(options.sink.clone(), rate);

        let conversation = Arc::new_cyclic(|this: &Weak<VoiceConversation>| {
            let barge_in = BargeInPolicy::new(BargeInHandlers {
                pause_playback: {
                    let playback = playback.clone();
                    Arc::new(move || playback.pause())
                },
                resume_playback: {
                    let playback = playback.clone();
                    Arc::new(move || playback.resume())
                },
                is_speaking: {
                    let playback = playback.clone();
                    Arc::new(move || playback.is_speaking())
                },
                commit_interrupt: {
                    let this = this.clone();
                    Arc::new(move || {
                        if let Some(conversation) = this.upgrade() {
                            conversation.commit_interrupt(false);
                        }
                    })
                },
            });
            VoiceConversation {
                audio,
                session,
                tools,
                playback,
                barge_in,
                response_policy: Mutex::new(response_policy),
                state: Mutex::new(state),
                cuts: Mutex::new(()),
                this: this.clone(),
                options,
            }
        });
        conversation.wire_session();
        conversation.follow_playback();
        Ok(conversation)
    }

    /// Caption how far the agent's speech has played, for a session that keeps its words.
    /// The text arrives ahead of the audio, so the part not heard yet shows as such.
    fn follow_playback(&self) {
        if self.options.transcript.is_none() {
            return;
        }
        let weak = self.this.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(std::time::Duration::from_millis(CAPTION_TICK_MS));
            loop {
                tick.tick().await;
                let Some(conversation) = weak.upgrade() else {
                    return;
                };
                if conversation.state.lock().stopped {
                    return;
                }
                if conversation.playback.is_speaking() {
                    conversation.caption_speech();
                }
                // An answer is stored once the person has heard it.
                conversation.release();
            }
        });
    }

    fn caption_speech(&self) {
        let Some(transcript) = &self.options.transcript else {
            return;
        };
        let Some(item_id) = self
            .state
            .lock()
            .captioned
            .as_ref()
            .map(|(id, _, _)| id.clone())
        else {
            return;
        };
        let played_ms = self.playback.item_played_ms(&item_id);
        // Sent under the state lock, so the release that clears the caption comes after it.
        let mut state = self.state.lock();
        let total = state.audio_ms_by_item.get(&item_id).copied().unwrap_or(0.0);
        if let Some((id, text, heard)) = state.captioned.as_mut()
            && *id == item_id
        {
            // Words once heard stay heard, though more audio arriving lowers the estimate.
            *heard = (*heard).max(heard_chars(text, played_ms, total));
            let text = text.trim();
            transcript.speaking(text, (*heard).min(text.chars().count()));
        }
    }

    /// Hand what the item order has released to the transcript. The transcript is told
    /// under the state lock, so parts released by two callers keep their order.
    fn release(&self) {
        let Some(transcript) = &self.options.transcript else {
            return;
        };
        let waiting: Vec<(String, f64)> = {
            let state = self.state.lock();
            state
                .items
                .awaiting_playback()
                .into_iter()
                .map(|id| {
                    let total = state.audio_ms_by_item.get(&id).copied().unwrap_or(0.0);
                    (id, total)
                })
                .collect()
        };
        // Read outside the state lock.
        let speaking = self.playback.is_speaking();
        let played: Vec<String> = waiting
            .into_iter()
            .filter(|(id, total)| {
                !speaking || self.playback.item_played_ms(id) + PLAYED_SLACK_MS >= *total
            })
            .map(|(id, _)| id)
            .collect();
        let mut state = self.state.lock();
        if state.stopped || state.cutting {
            return;
        }
        for id in &played {
            state.items.played(id);
            state.audio_ms_by_item.remove(id);
        }
        let released = state.items.release();
        // A caption gives way to the message that stores its words, once it is stored.
        let cut_stored = state
            .clear_caption
            .as_ref()
            .is_some_and(|id| !state.items.holds(id));
        if cut_stored {
            state.clear_caption = None;
        }
        let agent_stored = cut_stored
            || state
                .captioned
                .as_ref()
                .is_some_and(|(id, _, _)| !state.items.holds(id));
        if agent_stored {
            state.captioned = None;
        }
        let heard: Vec<Speaker> = released
            .iter()
            .filter_map(|part| match part {
                Spoken::Heard(by, _) => Some(by.clone()),
                _ => None,
            })
            .collect();
        tell(&**transcript, released);
        if agent_stored {
            transcript.speaking("", 0);
        }
        for by in heard {
            transcript.listening(by.as_deref(), "");
        }
    }

    /// Drop the audio not played yet, tell the model how far each item got, and keep in the
    /// transcript only the words the person heard. The share of the text kept is the share
    /// of the audio played. The text runs ahead of the audio, so a cut can keep a word or
    /// two the person did not hear. An answer that is `owed` is asked for again.
    fn cut_speech(&self, owed: bool) -> Vec<PlaybackSnapshot> {
        let cut = self.cuts.lock();
        {
            let mut state = self.state.lock();
            state.cutting = true;
            state.waiting_from_ms = None;
        }
        let items = self.playback.flush();
        self.session.interrupt(&items);
        {
            let mut state = self.state.lock();
            state.cutting = false;
            // After the interrupt, which would cancel the answer asked for again.
            state.owed |= owed;
            cut_items(&mut state, &items);
            mark_told_later(&mut state);
            if let Some((id, _, _)) = state.captioned.take() {
                state.clear_caption = Some(id);
            }
        }
        drop(cut);
        self.release();
        items
    }

    /// Drop what hasn't been heard, then tell the model exactly how far each item
    /// actually got — otherwise its context claims words the room never heard. A turn can
    /// hold several audio items (a native preamble, then the answer), so every one of them
    /// is reported.
    fn commit_interrupt(&self, owed: bool) {
        let items = self.cut_speech(owed);
        self.state.lock().interruptions += 1;
        let heard: f64 = items.iter().map(|i| i.played_ms).sum();
        log_info!(
            "[Meeting] Yielded the floor after {}ms of speech across {} item(s)",
            js_round(heard) as i64,
            items.len()
        );
        // The cancelled answer's `response.done` is dropped as stale, so the answer counts
        // as finished here. A call still running starts the next answer with its output.
        if !self.tools.running()
            && let Some(finished) = self.options.on_response_finished.clone()
        {
            self.tools.after_running(finished());
        }
    }

    /// Whether an answer can start on a group's call. It cannot once somebody has said words
    /// that no closed utterance holds, since it was asked for before them. `None` while a sound
    /// can still become words, or a pause can end. `from_ms` is where the wait for it began.
    fn can_start(&self, state: &ConversationState, from_ms: f64) -> Option<bool> {
        let Some(speakers) = &state.speakers else {
            return Some(true);
        };
        let now_ms = self.session.given_ms();
        let in_speech = state.utterances.in_speech();
        if in_speech && speakers.voice_ms(state.utterances.open_from_ms(), now_ms) >= SPEECH_MS {
            return Some(false);
        }
        let quiet = speakers.quiet_ms(now_ms) >= PAUSE_MS;
        let unbroken_ms = speakers.unbroken_ms(now_ms, PAUSE_MS);
        let noise = !in_speech && unbroken_ms.min(now_ms - from_ms) >= REPORT_MS;
        (quiet || noise).then_some(true)
    }

    /// Whether to ask again for an answer that was given up. Not for each utterance that closes
    /// while people talk over each other, but once in the pause after them.
    fn asks_again(&self, state: &ConversationState) -> bool {
        let from_ms = state.utterances.open_from_ms();
        // The last utterance is not in the conversation before the server has closed it.
        let closing = state.utterances.closing() && self.session.given_ms() - from_ms < REPORT_MS;
        state.owed
            && !closing
            && !INFERENCE_GATE.held()
            && self.can_start(state, from_ms) == Some(true)
    }

    /// Play the answer that waits, or give it up, once it is certain which. Ask again for one
    /// that was given up.
    fn settle_answer(&self) {
        // The output of a tool that still runs asks for an answer by itself.
        let running = self.tools.running();
        let mut state = self.state.lock();
        if state.stopped {
            return;
        }
        let Some(from_ms) = state.waiting_from_ms else {
            if self.asks_again(&state) {
                state.owed = false;
                drop(state);
                if !self.answer("owed") {
                    self.state.lock().owed = true;
                }
            }
            return;
        };
        let Some(plays) = self.can_start(&state, from_ms) else {
            return;
        };
        state.waiting_from_ms = None;
        if plays {
            state.in_open_speech = state.utterances.in_speech();
            // Under the lock, so that it cannot undo the pause for somebody who speaks now.
            self.playback.resume();
        } else {
            drop(state);
            log_info!("[Meeting] Gave an answer up unheard, because somebody else is speaking");
            self.commit_interrupt(!running);
        }
    }

    /// Listen to the session: audio into playback, speech events into barge-in, closed
    /// utterances into the policy and the gate, tool calls into the tools, and the
    /// latency and outcome lines into the log.
    fn wire_session(&self) {
        let weak = self.this.clone();
        self.session.on(Arc::new(move |event| {
            if let Some(conversation) = weak.upgrade() {
                conversation.on_session_event(event);
            }
        }));
    }

    fn on_session_event(&self, event: &RealtimeSessionEvent) {
        match event {
            RealtimeSessionEvent::Audio { pcm, item_id } => self.on_audio(pcm, item_id),
            RealtimeSessionEvent::SpeechStarted { at_ms } => {
                let waiting = {
                    let mut state = self.state.lock();
                    state.utterances.speech_started(*at_ms);
                    state.in_open_speech = false;
                    state.waiting_from_ms.is_some()
                };
                // Nobody hears an answer that waits, so there is nothing to interrupt.
                if !waiting {
                    self.barge_in.on_speech_started();
                }
            }
            RealtimeSessionEvent::SpeechStopped { item_id, at_ms } => {
                {
                    let mut state = self.state.lock();
                    // The room's clock starts here, not at the turn boundary: the detector
                    // takes its own time to close an utterance, and the silence is already
                    // running.
                    state.silence_since = Some(clock_ms());
                    state.utterances.speech_stopped(item_id, *at_ms);
                }
                self.barge_in.on_speech_stopped();
            }
            RealtimeSessionEvent::ResponseDone { called_tool } => {
                {
                    let mut state = self.state.lock();
                    state.responses += 1;
                    // The measurement belongs to one response. Left set, a response that
                    // ends without ever producing audio — cancelled by a barge-in, killed by
                    // an API error — would hand its marker to whatever spoke next, including
                    // the greeting, which deliberately measures nothing.
                    state.pending_answer = None;
                }
                // A response that called a tool hands its result to the next one, so the
                // agent is still at work.
                if !called_tool && let Some(finished) = self.options.on_response_finished.clone() {
                    self.tools.after_running(finished());
                }
                {
                    let mut state = self.state.lock();
                    state.items.response_done();
                    mark_told_later(&mut state);
                }
                self.release();
            }
            RealtimeSessionEvent::ResponseFailed { .. } => {
                self.state.lock().responses_failed += 1;
            }
            RealtimeSessionEvent::FunctionCall(call) => self.on_function_call(call),
            // The model never answers on its own, so every utterance passes the policy —
            // and there is exactly one place that happens. The turn detector closing an
            // utterance is both the earliest moment the audio can be pointed at and the
            // earliest the agent should speak, so deciding here needs no transcript, holds
            // nothing back for a later boundary, and cannot produce two verdicts for one
            // sentence.
            RealtimeSessionEvent::UtteranceCommitted {
                item_id,
                previous_item_id,
            } => {
                self.place_utterance(item_id, previous_item_id.as_deref());
                self.on_utterance_committed(item_id)
            }
            RealtimeSessionEvent::NothingToCommit => self.state.lock().utterances.refused(),
            RealtimeSessionEvent::AgentTranscript { item_id, delta } => {
                if self.options.transcript.is_none() {
                    return;
                }
                {
                    let mut state = self.state.lock();
                    if state.stopped {
                        return;
                    }
                    let text = state.items.agent_text(item_id, delta);
                    match &mut state.captioned {
                        Some((id, words, _)) if id == item_id => *words = text,
                        captioned => *captioned = Some((item_id.clone(), text, 0)),
                    }
                }
                self.caption_speech();
            }
            // Nothing decides anything from these words — the gate hears the audio. What a
            // transcript is still worth is being able to read back what a call actually
            // said next to how it was judged. It lags the decision by however long
            // transcription takes, so it is written as its own line and paired with the
            // verdict by `item=` rather than folded into one.
            RealtimeSessionEvent::Transcript { item_id, text } => {
                if let Some(transcript) = &self.options.transcript {
                    {
                        // Under the lock, so the caption comes before the row that clears it.
                        // Taken after the stop as well: the call waits for these words.
                        let mut state = self.state.lock();
                        let words = SoundTags::strip_all(text);
                        if !state.stopped && !words.trim().is_empty() {
                            let by = state.items.speaker_of(item_id).cloned().flatten();
                            transcript.listening(by.as_deref(), words.trim());
                        }
                        state.items.heard_text(item_id, text);
                    }
                    self.release();
                }
                let sentence = format_transcript(text);
                if sentence.is_empty() {
                    return;
                }
                log_info!(
                    "[Meeting:Heard] item={} {}",
                    if item_id.is_empty() { "none" } else { item_id },
                    sentence
                );
            }
            RealtimeSessionEvent::ApiError {
                message,
                refused_answer,
            } => {
                if self.state.lock().stopped {
                    log_debug!("[Realtime] After the hang-up: {}", message);
                    return;
                }
                log_warn!("[Meeting] Realtime API reported: {}", message);
                // A refused answer ends with no `response.done`, so the answer counts as
                // finished once the tools end.
                if *refused_answer && let Some(finished) = self.options.on_response_finished.clone()
                {
                    self.tools.after_running(finished());
                }
            }
            RealtimeSessionEvent::Closed { reason } => {
                log_info!("[Meeting] Realtime session closed: {}", reason);
                // A close we didn't ask for is the end of the agent's participation: no
                // audio reaches the room and none of the room's audio reaches a model. The
                // browser is still in the call, so without this the bot lingers as a silent
                // tile until the empty-room poll or the duration cap notices.
                if !self.state.lock().stopped
                    && let Some(lost) = &self.options.on_session_lost
                {
                    lost(reason.clone());
                }
            }
        }
    }

    fn on_audio(&self, pcm24k: &Bytes, item_id: &str) {
        // The first audio of a response is the moment the silence actually ends — asking
        // for a response is not the same as the room hearing one, and the model takes its
        // own time to start. Reported separately so the part we control (the decision)
        // stays distinguishable from the part we don't (the model).
        //
        // The reasoning effort is on this line because it is the number effort moves:
        // thinking harder shows up here and nowhere else, so two calls at different levels
        // are only comparable if the level is written down beside the figure.
        let (pending, silence_since, is_new_item) = {
            let mut state = self.state.lock();
            (
                state.pending_answer.take(),
                state.silence_since,
                !item_id.is_empty() && state.current_item_id.as_deref() != Some(item_id),
            )
        };
        if let Some((at, via)) = pending {
            let now = clock_ms();
            let effort = CONFIG
                .openai_realtime_reasoning_effort
                .map(|effort| effort.as_str())
                .unwrap_or("api default");
            log_info!(
                "[Meeting:Latency] voice started {}ms after asking (via {}, effort {}){}",
                now - at,
                via,
                effort,
                silence_since
                    .map(|since| format!(", {}ms of silence in the room", now - since))
                    .unwrap_or_default()
            );
        }

        if !item_id.is_empty() && self.options.transcript.is_some() {
            *self
                .state
                .lock()
                .audio_ms_by_item
                .entry(item_id.to_string())
                .or_default() += pcm24k.len() as f64 / MODEL_BYTES_PER_MS;
        }
        if is_new_item {
            // A new utterance begins: settle any undecided pause first so stale audio can't
            // be spliced onto the front of the new one.
            self.barge_in.commit_if_pending();
            self.barge_in.on_utterance_started();
            self.state.lock().current_item_id = Some(item_id.to_string());
        }
        // Speech that others can hear already goes on, and somebody else can interrupt it.
        let waits = is_new_item && !self.playback.is_speaking() && {
            let mut state = self.state.lock();
            state.in_open_speech = state.utterances.in_speech();
            self.can_start(&state, self.session.given_ms()) != Some(true)
        };
        if waits {
            self.playback.pause();
        }
        self.playback
            .enqueue(Bytes::from(self.audio.from_model(pcm24k)), item_id);
        if waits {
            self.state.lock().waiting_from_ms = Some(self.session.given_ms());
            self.settle_answer();
        }
    }

    fn on_function_call(&self, call: &RealtimeFunctionCall) {
        // A response still finishing after the call ended must not act for a user who left.
        let Some(this) = self.this.upgrade() else {
            return;
        };
        // Read once: a call the gate refuses runs no tool, so it is no step of the turn.
        let held = INFERENCE_GATE.held();
        {
            let mut state = self.state.lock();
            if state.stopped {
                return;
            }
            state.tool_calls += 1;
            if self.options.transcript.is_some() && !held {
                state.items.tool();
            }
        }
        self.release();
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

    fn on_utterance_committed(&self, item_id: &str) {
        if self.state.lock().stopped {
            return;
        }
        let decision = self.response_policy.lock().on_utterance_committed(item_id);
        // Only a turn the policy actually accepted moves this. A duplicated commit for an
        // earlier utterance is answered `Ignore`, and letting it set the marker anyway
        // would rewind the guard below — that earlier utterance's late yes would then
        // pass, and the bare response would answer whatever came after it.
        if decision != TurnDecision::Ignore {
            // Against `current_speaker`, so the agent's own voice does not score as a
            // success. A rate that sags while the agent is being talked over is the honest
            // reading: in those moments attribution is not available.
            let attributed = self.current_speaker().is_some();
            let mut state = self.state.lock();
            state.newest_item_id = Some(item_id.to_string());
            if attributed {
                state.attributed_utterances += 1;
            } else {
                state.unattributed_utterances += 1;
            }
        }
        // The answer that is owed covers this utterance as well.
        if self.state.lock().owed {
            return;
        }
        match decision {
            TurnDecision::Respond => {
                self.answer("open-mode");
            }
            TurnDecision::Gate => {
                if let Some(this) = self.this.upgrade() {
                    let item_id = item_id.to_string();
                    tokio::spawn(async move { this.judge_then_maybe_answer(item_id).await });
                }
            }
            TurnDecision::Ignore => {}
        }
    }

    /// Find who said an utterance in the audio given to the model. On a group's call the model
    /// reads it in front of the utterance, ahead of anything asked about it.
    fn place_utterance(&self, item_id: &str, previous_item_id: Option<&str>) {
        let given_ms = self.session.given_ms();
        let mut state = self.state.lock();
        let (from_ms, to_ms) = state.utterances.committed(item_id, given_ms);
        if self.options.transcript.is_some() {
            let speakers = state.speakers.as_ref();
            let by = speakers.map(|speakers| speakers.speaker(Some((from_ms, to_ms)), None));
            state.items.heard_committed(item_id, by);
        }
        let Some(group) = self.options.group.as_ref().filter(|_| !state.stopped) else {
            return;
        };
        if let Some(speakers) = &state.speakers {
            // The model reads an utterance as one person's "yes" when it names them alone, so
            // whoever is not signed in is named for the shortest word.
            let least_ms = |who: &Participant| {
                if (group.signed_in)(who) {
                    SPEECH_MS
                } else {
                    0.0
                }
            };
            let note = speaking_now(
                &speakers.speakers(from_ms, to_ms, least_ms),
                &group.signed_in,
            );
            self.session.send_context_after(previous_item_id, &note);
        }
    }

    /// Close the utterance in progress where the audio given to the model ends. A group's call
    /// has none before somebody has said a word since the last one.
    fn close_utterance(&self, state: &mut ConversationState) {
        let now_ms = self.session.given_ms();
        let from_ms = state.utterances.open_from_ms();
        let speakers = state.speakers.as_ref();
        if speakers.is_none_or(|speakers| speakers.voice_ms(from_ms, now_ms) >= SPEECH_MS) {
            state.utterances.close(now_ms);
            self.session.commit_input();
        }
    }

    /// Ask the model whether an utterance was aimed at the agent, then act on it.
    ///
    /// Not awaited by the caller: the room keeps talking while this is in flight, and
    /// a later utterance must be free to be judged before an earlier verdict lands.
    /// Each probe ends its context on the utterance it is judging, so verdicts arriving
    /// out of order still land on the right sentence.
    async fn judge_then_maybe_answer(&self, item_id: String) {
        let asked = clock_ms();
        let roster = {
            let mut state = self.state.lock();
            state.gate_calls += 1;
            state.room.roster()
        };

        let verdict = judge_addressed(
            &*self.session,
            &JudgeAddressedInput {
                agent_name: self.options.agent_name.clone(),
                roster,
                item_id: item_id.clone(),
            },
        )
        .await;

        let newest = {
            let mut state = self.state.lock();
            state.gate_latency_ms += verdict.elapsed_ms;

            // A failure is counted here and nowhere else. It must not reach the policy: a
            // verdict that never happened is not a suppression, and counting it as one
            // would put failures into `suppressed` as well as `gate_failed`.
            if verdict.failed {
                state.gate_failed += 1;
                return;
            }

            // The call ended under the probe. Nothing to answer into. An answer that is owed
            // covers this utterance as well.
            if state.stopped || state.owed {
                return;
            }
            state.newest_item_id.clone()
        };

        // A verdict this late is worse than a missed one: the room has moved on, and
        // answering a question everybody has stopped caring about breaks whatever is
        // being said now. The gate's own deadline should make this unreachable; it is
        // kept because the cost of being wrong here is paid in the room.
        if clock_ms() - asked > ADDRESSED_DEADLINE_MS as i64 {
            log_info!(
                "[Meeting] Dropped a late verdict for item={} — the room has moved on",
                item_id
            );
            return;
        }

        // Somebody else has spoken since. Answering now would answer *their* utterance,
        // because the response carries the conversation as it stands rather than the turn
        // that was judged. Dropped instead, on the same principle as the deadline above:
        // speaking out of turn is the failure this gate exists to prevent, and someone
        // repeating themselves recovers a lost answer.
        if let Some(newest) = newest.filter(|newest| *newest != item_id) {
            self.state.lock().gate_superseded += 1;
            log_info!(
                "[Meeting] Dropped a verdict for item={} — item={} has closed since, and the answer would land on that",
                if item_id.is_empty() { "none" } else { &item_id },
                if newest.is_empty() { "none" } else { &newest }
            );
            return;
        }

        if !self
            .response_policy
            .lock()
            .resolve_verdict(&item_id, verdict.addressed)
        {
            return;
        }
        self.answer("gate");
    }

    /// Ask for a response, and record how long the room waited to get one.
    ///
    /// `via` names what decided it — `open-mode` when a one-to-one call answers at the
    /// turn boundary without asking anything, `gate` when a verdict was fetched, `owed` when
    /// the answer before was given up unheard. They cost the room very differently, and the
    /// point of measuring is to tell them apart: only the gate is a model round trip the room
    /// sits through in silence.
    ///
    /// Answers `false` when the inference gate is held, and asks nothing then.
    fn answer(&self, via: &str) -> bool {
        let now = clock_ms();
        {
            let mut state = self.state.lock();
            match state.silence_since {
                Some(since) => log_info!(
                    "[Meeting:Latency] answering via {} — room waited {}ms since the speaker stopped",
                    via,
                    now - since
                ),
                None => log_info!("[Meeting:Latency] answering via {}", via),
            }
            state.pending_answer = Some((now, via.to_string()));
        }
        // Pinned for the turn before the request goes out. Asked later, the meters would
        // answer about whoever is talking now — which during a long answer is nobody, and
        // during an interruption is somebody else.
        let answering = self.current_speaker();
        self.state.lock().answering = answering;
        self.session.request_response()
    }

    /// Hand a call's output back. Declarations a `load_tools` call changed are sent first,
    /// so the response the output asks for can call what loaded.
    fn answer_call(&self, call_id: &str, outcome: CallOutcome) {
        {
            let mut state = self.state.lock();
            if state.stopped {
                return;
            }
            state.owed = false;
        }
        if let Some(declarations) = outcome.changed_tools {
            self.session.set_tools(declarations.as_ref().clone());
        }
        self.session.send_function_output(call_id, &outcome.output);
    }

    /// Stop the call's audio, and hand the transcript what it still holds. Speech the
    /// person had not heard by the hang-up is cut as an interruption cuts it.
    fn silence(&self) {
        self.quiet();
        self.finish_transcript();
    }

    /// Stop the call's audio, and keep of the agent's words those played. Answers the
    /// items flushed.
    fn quiet(&self) -> Vec<PlaybackSnapshot> {
        let _cut = self.cuts.lock();
        let unplayed = if self.options.transcript.is_some() {
            self.state.lock().cutting = true;
            self.playback.flush()
        } else {
            Vec::new()
        };
        {
            let mut state = self.state.lock();
            state.stopped = true;
            cut_items(&mut state, &unplayed);
        }
        self.barge_in.dispose();
        self.playback.dispose();
        unplayed
    }

    /// Hand the transcript what it still holds.
    fn finish_transcript(&self) {
        let mut state = self.state.lock();
        let rest = state.items.finish();
        if let Some(transcript) = &self.options.transcript {
            tell(&**transcript, rest);
        }
    }
}

/// Mark the messages given while the response that ended was open.
fn mark_told_later(state: &mut ConversationState) {
    for mark in std::mem::take(&mut state.told_later) {
        state.items.told(mark);
    }
}

/// Keep of each flushed item the words played, and none of an item not played at all. An
/// item played to within `PLAYED_SLACK_MS` of its end keeps all its words.
fn cut_items(state: &mut ConversationState, items: &[PlaybackSnapshot]) {
    for item in items {
        let total = state.audio_ms_by_item.remove(&item.item_id).unwrap_or(0.0);
        let played = if item.played_ms + PLAYED_SLACK_MS >= total {
            total
        } else {
            item.played_ms
        };
        state.items.agent_cut(&item.item_id, played, total);
    }
    state.items.cut_unplayed();
}

#[async_trait]
impl VoiceSession for VoiceConversation {
    /// Open the Realtime session. Fails if the connection or auth fails. The opening
    /// context, when there is one, is sent as the first item.
    async fn start(&self) -> anyhow::Result<()> {
        self.session.connect().await?;
        if let Some(opening) = self.options.opening_context.as_deref()
            && !opening.is_empty()
        {
            self.session.send_context(opening);
        }
        Ok(())
    }

    /// Feed captured audio (pcm16 mono, at the configured rate) to the model.
    fn push_audio(&self, pcm: &[u8]) {
        let mut state = self.state.lock();
        if state.stopped || !self.session.is_open() {
            return;
        }
        let audio = self.audio.to_model(pcm);
        self.session.send_audio(&audio);
        let ms = audio.len() as f64 / MODEL_BYTES_PER_MS;
        state.voices.audio(ms);
        let speakers = state.speakers.as_ref();
        let quiet_ms = speakers.map(|speakers| speakers.quiet_ms(self.session.given_ms()));
        // Once for each silence, with the audio that makes it long enough.
        if quiet_ms.is_some_and(|quiet_ms| quiet_ms >= QUIET_MS && quiet_ms - ms < QUIET_MS)
            && state.utterances.in_speech()
        {
            self.close_utterance(&mut state);
        }
        drop(state);
        self.settle_answer();
    }

    /// Show the model a recording of the user's own screen, with the narration over it.
    ///
    /// The audio is already at the model's own rate — the recording converts it as it
    /// arrives — so it goes through untouched rather than through the downsampler, whose
    /// filter state belongs to the live microphone.
    ///
    /// Asks for an answer as part of the same act. Nothing else would: the segments are
    /// items rather than speech, so no turn ends and the policy is never consulted, and a
    /// user who has just handed over a recording is waiting to be told about it.
    fn show_recording(&self, segments: &[RecordingSegment], note: &str) -> bool {
        if self.state.lock().stopped || !self.session.is_open() {
            return false;
        }
        self.session.send_recording(segments, note);
        self.speak_now();
        true
    }

    /// Cut an answer short because the user took the floor by other means than speaking.
    ///
    /// The same act as a barge-in: drop what has not been heard, tell the client to drop what
    /// it holds, and tell the model how far each item actually got, so its context does not
    /// claim words nobody heard. Asked for here rather than triggered by a voice.
    fn stop_speaking(&self) {
        if self.state.lock().stopped || !self.session.is_open() {
            return;
        }
        let items = self.cut_speech(false);
        self.state.lock().owed = false;
        if items.is_empty() {
            return;
        }
        self.state.lock().interruptions += 1;
        let heard: f64 = items.iter().map(|i| i.played_ms).sum();
        log_info!(
            "[VoiceChat] Cut the answer short after {}ms of speech across {} item(s)",
            js_round(heard) as i64,
            items.len()
        );
    }

    /// Ask the model to speak now (used to greet the room on admission).
    fn speak_now(&self) {
        {
            let mut state = self.state.lock();
            if state.stopped {
                return;
            }
            state.owed = false;
        }
        self.session.request_response();
    }

    /// Report how many people are in the room, the agent included.
    ///
    /// Drives `auto` mode: one human means everything said is said to the agent,
    /// more than one means it waits to be addressed. `None` (the count couldn't be
    /// read) leaves the current behaviour alone.
    fn set_participant_count(&self, count: Option<i64>) {
        if self.state.lock().stopped {
            return;
        }
        self.response_policy.lock().set_participant_count(count);
    }

    /// Report who the meeting platform last showed as speaking.
    fn set_current_speaker(&self, reading: Option<SpeakerReading>) {
        let mut state = self.state.lock();
        if state.stopped {
            return;
        }
        state.room.set_current_speaker(reading);
    }

    /// The change begins where the audio given to the model ends, since it comes ahead of the
    /// audio it is in. Closes the utterance in progress when another voice joins, so the words
    /// that follow are in one of their own.
    fn set_speaking(&self, speaking: Vec<Arc<Participant>>) {
        let mut state = self.state.lock();
        if state.stopped || state.speakers.is_none() {
            return;
        }
        let heard = !speaking.is_empty();
        if state.voices.change(speaking.clone()) {
            self.close_utterance(&mut state);
        }
        let from_ms = self.session.given_ms();
        if let Some(speakers) = &mut state.speakers {
            speakers.change(from_ms, speaking);
        }
        // Nothing else reports who talks over an answer that started in an open speech.
        let unreported =
            state.in_open_speech && state.utterances.in_speech() && state.waiting_from_ms.is_none();
        drop(state);
        if unreported && heard {
            self.barge_in.on_speech_started();
        } else if unreported {
            self.barge_in.on_speech_stopped();
        }
    }

    /// The human who currently has the floor, or `None`.
    ///
    /// The whole reading rather than the name, because a name cannot say whether it belongs
    /// to a person or to a room full of them sharing one microphone.
    fn current_speaker(&self) -> Option<SpeakerReading> {
        self.state.lock().room.current_speaker()
    }

    /// Who said the utterance the agent is answering, or `None` when it could not be told.
    ///
    /// Captured when the response is requested and held for the whole turn, which is what
    /// makes it the right answer to "who asked me this?" — the meters have moved on by the
    /// time the agent finishes speaking, and the model may ask at any point in between.
    fn answering_speaker(&self) -> Option<SpeakerReading> {
        self.state.lock().answering.clone()
    }

    /// The other people the platform last listed, agent excluded. Empty until the first read.
    fn roster(&self) -> Vec<String> {
        self.state.lock().room.roster()
    }

    /// Report whether the room can hear the agent.
    ///
    /// Only the response policy cares: answering everything said in the room is a
    /// reasonable default for a one-to-one call and an expensive way to say nothing when
    /// the microphone is not live. The audio path itself is unaffected — playback still
    /// runs, so the moment the mic does come up the agent is ready to be heard.
    fn set_audible(&self, audible: bool) {
        if self.state.lock().stopped {
            return;
        }
        self.response_policy.lock().set_audible(audible);
    }

    /// Tell the transcriber how the room's names are spelled, and the model who is there.
    ///
    /// Names are the words a meeting transcript gets wrong most often and the ones this
    /// feature leans on hardest: one call produced "Mees" for Miska, "Mark" for Max, and
    /// a third participant rendered in Japanese characters. The gate's clearest refusals
    /// read "the speaker addresses Isaac" — reasoning that only holds while Isaac
    /// survives transcription. Logs `[Meeting] Transcriber now expects {n} name(s) in the
    /// room` on a change (`RoomReadings::set_participant_names`).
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
        let Some(change) = change else {
            return;
        };
        if self.session.set_transcription_keywords(&change.keywords) {
            log_info!(
                "[Meeting] Transcriber now expects {} name(s) in the room",
                change.keywords.len()
            );
        }
        // Sent as context rather than folded into the system prompt, because the prompt is
        // fixed when the session is created and the roster is not.
        self.notify(&change.note);
    }

    /// The gate's roster and the transcriber's keywords follow the names.
    fn set_others(&self, names: &[String], note: &str) {
        let keywords = {
            let mut state = self.state.lock();
            if state.stopped {
                return;
            }
            state.room.set_others(&self.options.agent_name, names)
        };
        if let Some(keywords) = keywords {
            self.session.set_transcription_keywords(&keywords);
        }
        self.notify(note);
    }

    /// What the policy is doing right now — reported by `meeting_status`.
    fn response_mode(&self) -> Option<EffectiveMode> {
        Some(self.response_policy.lock().effective_mode())
    }

    fn is_open(&self) -> bool {
        !self.state.lock().stopped && self.session.is_open()
    }

    fn told(&self, mark: u64) {
        if self.options.transcript.is_none() {
            return;
        }
        {
            // Read with the state locked, so a response that ends in between finds the mark.
            let mut state = self.state.lock();
            if self.session.response_open() {
                state.told_later.push(mark);
            } else {
                state.items.told(mark);
            }
        }
        self.release();
    }

    fn statistics(&self) -> VoiceSessionStats {
        let policy = self.response_policy.lock().statistics();
        let state = self.state.lock();
        VoiceSessionStats {
            responses: state.responses,
            tool_calls: state.tool_calls,
            interruptions: state.interruptions,
            utterances: policy.utterances,
            suppressed: policy.suppressed,
            addressed_matches: policy.addressed_matches,
            mode_switches: policy.mode_switches,
            gate_calls: state.gate_calls,
            gate_failed: state.gate_failed,
            gate_latency_ms: state.gate_latency_ms,
            gate_superseded: state.gate_superseded,
            responses_failed: state.responses_failed,
            attributed_utterances: state.attributed_utterances,
            unattributed_utterances: state.unattributed_utterances,
            ..VoiceSessionStats::default()
        }
    }

    /// Tear down the session, playback timer and pending barge-in timer.
    ///
    /// `silence()` sets `stopped` before the socket closes, so the `Closed` event that
    /// follows does not fire `on_session_lost`.
    fn stop(&self) {
        if self.state.lock().stopped {
            return;
        }
        self.silence();
        self.session.close();
    }

    async fn hang_up(&self) {
        if self.state.lock().stopped {
            return;
        }
        let unplayed = self.quiet();
        // Nobody hears the answer under way.
        self.session.interrupt(&unplayed);
        let until = tokio::time::Instant::now() + HEAR_OUT;
        let mut committed = false;
        while self.options.transcript.is_some()
            && tokio::time::Instant::now() < until
            && self.session.is_open()
        {
            {
                let mut state = self.state.lock();
                // The turn detector closes no utterance once the audio stops.
                if state.utterances.in_speech() && !committed {
                    self.close_utterance(&mut state);
                    committed = true;
                }
                if !state.utterances.closing() && !state.items.awaiting_heard() {
                    break;
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        self.finish_transcript();
        self.session.close();
    }
}

/// The conversation is the channel a computer tool's picture and notes reach the model on.
impl ModelChannel for VoiceConversation {
    /// Tell the model something that happened rather than was said — being admitted
    /// to the call, a participant leaving, the meeting winding down.
    fn notify(&self, text: &str) {
        if self.state.lock().stopped {
            return;
        }
        self.session.send_context(text);
    }

    /// Show the model a picture of what the browser is displaying.
    ///
    /// Returns whether it was sent. A closed session takes nothing, and a tool that
    /// reported success would have the agent describe a picture it never saw.
    fn show_image(&self, image_url: &str, note: &str) -> bool {
        if self.state.lock().stopped || !self.session.is_open() {
            return false;
        }
        self.session.send_image(image_url, note);
        true
    }
}

#[cfg(test)]
mod tests;
