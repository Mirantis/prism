//! The shape every Realtime provider implements: the vendor and protocol that give the
//! agent a voice in voice chat and meetings, and that transcribe a dictation.
//!
//! The operator selects one with `REALTIME_PROVIDER`, independently of the chat and
//! embedding vendors. A provider resolves its own endpoint and credential, and owns how
//! its model takes turns.

use std::sync::Arc;

use crate::config::NameVoices;
use crate::lib::llm_providers::llm_provider::ImageLimit;
use crate::lib::realtime_providers::dictation::{Dictation, DictationOptions};
use crate::lib::realtime_providers::voice_session::{VoiceSession, VoiceSessionOptions};

pub trait RealtimeProvider: Send + Sync {
    /// Whether a session can be opened at all. Gates the voice tools and surfaces.
    fn is_configured(&self) -> bool;
    /// The model a voice session runs on, for the tool plan and the spend of its tools.
    fn model_id(&self) -> &str;
    /// The configured voice, or `auto` to follow the agent's name.
    fn voice(&self) -> &str;
    /// The two voices `auto` picks from.
    fn name_voices(&self) -> NameVoices;
    /// The images a tool can show a voice session.
    fn image_limit(&self) -> ImageLimit;
    /// Whether a voice session tells its transcript what each side says, which is what
    /// keeps a voice chat in its conversation.
    fn transcribes(&self) -> bool;
    /// Whether a voice session hands the requests that need work to its owner's
    /// `client_delegation` instead of running the tools it was given.
    fn delegates_to_client(&self) -> bool {
        false
    }
    /// Build a voice session; `VoiceSession::start` opens it.
    fn open_voice(&self, options: VoiceSessionOptions) -> anyhow::Result<Arc<dyn VoiceSession>>;
    /// Build a dictation; `Dictation::start` opens it.
    fn open_dictation(&self, options: DictationOptions) -> Arc<dyn Dictation>;
}
