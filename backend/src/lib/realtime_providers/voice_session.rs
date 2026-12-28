//! A voice session: the agent hearing and speaking in a call, on whichever
//! Realtime provider the operator selected (`get_realtime_provider.rs`).
//!
//! Voice chat and meetings hold a `dyn VoiceSession` and name no provider. A
//! provider owns its wire protocol and how its model takes turns; the runtime
//! hands it audio, the agent's tools and what happened in the call.

use std::sync::Arc;

use async_trait::async_trait;
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::lib::realtime_providers::speaker_timeline::Participant;
use crate::lib::realtime_providers::voice_transcript::VoiceTranscript;
use crate::services::computer::agent_computer::ModelChannel;
use crate::services::meeting::audio_playback::PlaybackSink;
use crate::services::meeting::meeting_provider_interface::SpeakerReading;
use crate::services::meeting::realtime_usage::RealtimeSpend;
use crate::services::voice::realtime_tools::PreparedTools;
use crate::support::js::round as js_round;

/// One call's voice. Every method is safe after `stop()`, and does nothing then.
#[async_trait]
pub trait VoiceSession: ModelChannel {
    /// Open the session. Fails if the connection or auth fails.
    async fn start(&self) -> anyhow::Result<()>;
    /// Feed captured audio (pcm16 mono, at the options' `sample_rate`) to the model.
    fn push_audio(&self, pcm: &[u8]);
    /// Show the model a recording of the user's own screen, and ask it to answer.
    /// Returns whether the model heard about it.
    fn show_recording(&self, segments: &[RecordingSegment], note: &str) -> bool;
    /// Cut the agent's answer short because the user took the floor by other means.
    fn stop_speaking(&self);
    /// Ask the model to speak now, as when it greets the room.
    fn speak_now(&self);
    /// How many people are in the room, the agent included; `None` when it could not be read.
    fn set_participant_count(&self, count: Option<i64>);
    /// Whether the room can hear the agent.
    fn set_audible(&self, audible: bool);
    /// Who the meeting platform last showed as speaking; `None` when it could not tell.
    fn set_current_speaker(&self, reading: Option<SpeakerReading>);
    /// Who can be heard in the audio pushed from now on, on a group's call. The session tells
    /// its model whose voice it hears.
    fn set_speaking(&self, _speaking: Vec<Arc<Participant>>) {}
    /// The human who has the floor now, or `None`.
    fn current_speaker(&self) -> Option<SpeakerReading>;
    /// Who said what the agent is answering, or `None` when it could not be told.
    fn answering_speaker(&self) -> Option<SpeakerReading>;
    /// The other people the platform last listed, agent excluded. Empty until the first read.
    fn roster(&self) -> Vec<String>;
    /// The names the room's platform shows, the agent's own included.
    fn set_participant_names(&self, names: &[String]);
    /// The others on a group's call are now `names`, and `note` tells the model of the change.
    fn set_others(&self, _names: &[String], note: &str) {
        self.notify(note);
    }
    /// How the runtime decides the agent's turns now, or `None` when the model takes its
    /// own turns.
    fn response_mode(&self) -> Option<EffectiveMode>;
    fn statistics(&self) -> VoiceSessionStats;
    /// Whether the session still reaches the model.
    fn is_open(&self) -> bool;
    /// Mark where in the call it was given message `mark`, for the transcript.
    fn told(&self, mark: u64);
    /// Give the model messages to act on as on a spoken request, marked as message `mark`
    /// (`told`) before the answer is asked for. Returns whether the session took them: a
    /// closed session takes none.
    fn ask(&self, messages: &[String], mark: Option<u64>) -> bool {
        if !self.is_open() {
            return false;
        }
        for message in messages {
            self.notify(message);
        }
        if let Some(mark) = mark {
            self.told(mark);
        }
        self.speak_now();
        true
    }
    /// End the session.
    fn stop(&self);
    /// End the session once the transcript of what the person said last has arrived, for
    /// at most a few seconds.
    async fn hang_up(&self) {
        self.stop();
    }
}

/// Called when an answer ends. What it returns runs once the tool calls the answer started
/// have ended, so it acts on what was true when the answer ended.
pub type OnResponseFinished = Arc<dyn Fn() -> Box<dyn FnOnce() + Send> + Send + Sync>;

#[derive(Clone)]
pub struct VoiceSessionOptions {
    pub on_response_finished: Option<OnResponseFinished>,
    pub instructions: String,
    /// What the session opens knowing, sent once as a user item after the configuration.
    /// An item and not the instructions, because it holds text the agent stored from
    /// whatever it read.
    pub opening_context: Option<String>,
    pub tools: PreparedTools,
    /// Written with pcm16 at `sample_rate` — `pacat`'s stdin in production.
    pub sink: Arc<dyn PlaybackSink>,
    /// The rate the transport speaks, in and out: `MEETING_SAMPLE_RATE` (a browser on a
    /// virtual audio device) or `REALTIME_SAMPLE_RATE`. A provider converts to and from
    /// its model's own rate, and refuses a rate it cannot convert rather than accept it,
    /// because a wrong rate changes pitch instead of failing.
    ///
    /// Stated rather than defaulted, for the same reason `AudioPlayback` requires it: a
    /// default is right for one of the two transports and wrong for the other, and getting
    /// it wrong is audible rather than a failure.
    pub sample_rate: u32,
    /// `Auto` follows the participant count.
    pub response_mode: ResponseMode,
    /// The name the agent answers to — the same one the room hears it introduce.
    pub agent_name: String,
    /// Set for a group's call, whose call server says who speaks (`set_speaking`).
    pub group: Option<GroupVoices>,
    pub voice: Option<String>,
    /// Where the session's tokens are spent.
    pub spend: RealtimeSpend,
    /// The session died on its own — the agent has no voice and no ears any more.
    ///
    /// Fired only for a close that `stop()` did not cause. The owner is expected to end the call, because everything that makes the bot a
    /// participant is gone while the browser is still sitting in the room.
    pub on_session_lost: Option<Arc<dyn Fn(String) + Send + Sync>>,
    /// Told the words of the call in spoken order. Only a voice chat keeps them.
    pub transcript: Option<Arc<dyn VoiceTranscript>>,
}

/// Whether someone on a group's call is signed in to it, so that their words have a user's
/// authority.
pub type SignedIn = Arc<dyn Fn(&Participant) -> bool + Send + Sync>;

/// The voices on a group's call besides the agent's.
#[derive(Clone)]
pub struct GroupVoices {
    /// The names of everyone on it as it starts.
    pub names: Vec<String>,
    pub signed_in: SignedIn,
}

impl VoiceSessionOptions {
    /// The instructions, with the tools' `# Tool Catalog` after a blank line when tools
    /// are deferred.
    pub fn instructions_with_catalog(&self) -> String {
        match &self.tools.catalog {
            Some(catalog) if !catalog.is_empty() => {
                format!("{}\n\n{}", self.instructions, catalog)
            }
            _ => self.instructions.clone(),
        }
    }
}

/// Counters the service reports as telemetry when the meeting ends.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceSessionStats {
    pub responses: i64,
    pub tool_calls: i64,
    pub interruptions: i64,
    /// Utterances the room produced, and how they were handled.
    pub utterances: i64,
    pub suppressed: i64,
    pub addressed_matches: i64,
    pub mode_switches: i64,
    /// How the "was I addressed" question went.
    ///
    /// `gate_calls` is how many utterances were put to the model, `gate_failed` how many
    /// of those came back with no verdict at all. The second number is the one that
    /// matters most in production: the gate fails closed, so a failing gate and a
    /// quiet room look identical from outside, and only this distinguishes an agent
    /// that was deaf from one that was simply not spoken to. `gate_latency_ms` is the
    /// total across all calls, so a mean can be taken without this holding a list.
    pub gate_calls: i64,
    pub gate_failed: i64,
    pub gate_latency_ms: i64,
    /// Verdicts thrown away because a newer utterance had closed first.
    ///
    /// The conservative half of a deliberate trade: the agent never answers a turn
    /// nothing judged, at the price of occasionally missing one it was asked. A high
    /// count means the room is busy enough that the price is being paid often.
    pub gate_superseded: i64,
    /// Answers the agent decided to give that the room never heard.
    ///
    /// A response can end without producing audio — a rate limit, a server error. The
    /// gate said yes, the request went out, and the room got silence, which is
    /// indistinguishable from never having been addressed unless it is counted here.
    pub responses_failed: i64,
    /// How many closed utterances had a speaker attached, and how many did not.
    pub attributed_utterances: i64,
    pub unattributed_utterances: i64,
    /// How full the model's backend input got, in bytes and items, and the messages it had
    /// no room for, on a provider whose backend input is bounded per session.
    pub backend_input_bytes: i64,
    pub backend_input_items: i64,
    pub backend_refused: i64,
}

/// A function tool offered to the model, already in JSON Schema form.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RealtimeFunctionTool {
    pub name: String,
    pub description: String,
    pub parameters: Value,
}

/// One window of a recording of the user's own screen: the pictures taken in it, and the
/// narration over them as pcm16 mono at this session's own input rate.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordingSegment {
    /// Where the window starts, the way the model is told it: `0:30`.
    pub label: String,
    /// Pictures in the order they were taken, as data URIs.
    pub images: Vec<String>,
    pub audio: Bytes,
}

/// What the caller asked for. `auto` resolves from the participant count.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResponseMode {
    Auto,
    Open,
    Addressed,
}

impl ResponseMode {
    pub fn as_str(self) -> &'static str {
        match self {
            ResponseMode::Auto => "auto",
            ResponseMode::Open => "open",
            ResponseMode::Addressed => "addressed",
        }
    }
}

/// What the policy is actually doing right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EffectiveMode {
    Open,
    Addressed,
}

impl EffectiveMode {
    pub fn as_str(self) -> &'static str {
        match self {
            EffectiveMode::Open => "open",
            EffectiveMode::Addressed => "addressed",
        }
    }
}

/// Mean time a verdict took, in whole milliseconds.
///
/// This is the number that says whether the gate is keeping the room waiting: it sits
/// between somebody finishing a sentence and the agent starting to answer. Both session
/// owners emit it under the same telemetry key, so it is computed here once.
///
/// Zero when nothing was judged, rather than absent — a call where nobody spoke to the
/// agent is a common outcome, and a missing property looks the same as a build that never
/// emitted it.
pub fn mean_gate_latency_ms(stats: Option<&VoiceSessionStats>) -> i64 {
    let calls = stats.map(|s| s.gate_calls).unwrap_or(0);
    if calls == 0 {
        return 0;
    }
    let latency = stats.map(|s| s.gate_latency_ms).unwrap_or(0);
    js_round(latency as f64 / calls as f64) as i64
}
