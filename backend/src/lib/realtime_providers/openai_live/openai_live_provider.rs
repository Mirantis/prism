//! OpenAI's Live API (`/v1/live/sessions`), on the same endpoint and credential as the
//! Realtime API. The model takes its own turns and hands the agent's tools to a Responses
//! backend model (`OPENAI_LIVE_BACKEND_MODEL`). The Live API transcribes nothing on its
//! own, so a dictation runs on the Realtime transcriber.

use std::sync::Arc;

use crate::config::{CONFIG, NameVoices};
use crate::lib::realtime_providers::dictation::{Dictation, DictationOptions};
use crate::lib::realtime_providers::openai_live::live_conversation::LiveConversation;
use crate::lib::realtime_providers::openai_realtime::dictation_session::DictationSession;
use crate::lib::realtime_providers::realtime_provider::RealtimeProvider;
use crate::lib::realtime_providers::voice_session::{VoiceSession, VoiceSessionOptions};

pub struct OpenAiLiveProvider;

impl RealtimeProvider for OpenAiLiveProvider {
    fn is_configured(&self) -> bool {
        CONFIG
            .openai_realtime_api_key
            .as_deref()
            .is_some_and(|key| !key.is_empty())
    }

    /// The backend model, since it is the one that calls the tools.
    fn model_id(&self) -> &str {
        &CONFIG.openai_live_backend_model
    }

    fn voice(&self) -> &str {
        &CONFIG.openai_realtime_voice
    }

    fn name_voices(&self) -> NameVoices {
        CONFIG.openai_realtime_name_voices
    }

    /// The backend's whole input budget for a session: "Backend response input history is
    /// limited to 128 items and 4194304 UTF-8 bytes per session."
    fn max_image_base64_bytes(&self) -> Option<i64> {
        Some(4 * 1024 * 1024)
    }

    fn open_voice(&self, options: VoiceSessionOptions) -> anyhow::Result<Arc<dyn VoiceSession>> {
        Ok(LiveConversation::new(options, None)?)
    }

    fn open_dictation(&self, options: DictationOptions) -> Arc<dyn Dictation> {
        DictationSession::new(options, None)
    }
}
