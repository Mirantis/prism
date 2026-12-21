//! OpenAI's Live API (`/v1/live/sessions`), on the same endpoint and credential as the
//! Realtime API. The model takes its own turns and hands the agent's tools to a Responses
//! backend model (`OPENAI_LIVE_BACKEND_MODEL`). The Live API transcribes nothing on its
//! own, so a dictation runs on the Realtime transcriber.

use std::sync::Arc;

use crate::config::{CONFIG, NameVoices};
use crate::lib::llm_providers::llm_provider::ImageLimit;
use crate::lib::realtime_providers::dictation::{Dictation, DictationOptions};
use crate::lib::realtime_providers::openai_live::live_conversation::LiveConversation;
use crate::lib::realtime_providers::openai_live::live_session::MAX_IMAGE_BASE64_BYTES;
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

    /// The backend's input limit for a session, less room for the text around an image.
    /// A session also refuses an image that does not fit beside what its input holds.
    fn image_limit(&self) -> ImageLimit {
        ImageLimit::Base64Bytes(MAX_IMAGE_BASE64_BYTES as i64)
    }

    fn transcribes(&self) -> bool {
        true
    }

    /// The Live API's client delegation: the voice names each request it hands over, and
    /// the owner answers it.
    fn delegates_to_client(&self) -> bool {
        true
    }

    fn open_voice(&self, options: VoiceSessionOptions) -> anyhow::Result<Arc<dyn VoiceSession>> {
        Ok(LiveConversation::new(options, None)?)
    }

    fn open_dictation(&self, options: DictationOptions) -> Arc<dyn Dictation> {
        DictationSession::new(options, None)
    }
}
