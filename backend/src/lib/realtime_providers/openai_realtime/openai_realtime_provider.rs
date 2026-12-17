//! OpenAI's Realtime API (`/v1/realtime`), direct or through a managed gateway that
//! serves the same protocol. The runtime decides the model's turns here: the session
//! never answers on its own, a response policy and an addressed-audio gate decide when
//! the agent speaks, and barge-in yields the floor (`voice_conversation.rs`).

use std::sync::Arc;

use crate::config::{CONFIG, NameVoices};
use crate::lib::llm_providers::llm_provider::ImageLimit;
use crate::lib::realtime_providers::dictation::{Dictation, DictationOptions};
use crate::lib::realtime_providers::openai_realtime::dictation_session::DictationSession;
use crate::lib::realtime_providers::openai_realtime::voice_conversation::VoiceConversation;
use crate::lib::realtime_providers::realtime_provider::RealtimeProvider;
use crate::lib::realtime_providers::voice_session::{VoiceSession, VoiceSessionOptions};

pub struct OpenAiRealtimeProvider;

impl RealtimeProvider for OpenAiRealtimeProvider {
    fn is_configured(&self) -> bool {
        CONFIG
            .openai_realtime_api_key
            .as_deref()
            .is_some_and(|key| !key.is_empty())
    }

    fn model_id(&self) -> &str {
        &CONFIG.openai_realtime_model
    }

    fn voice(&self) -> &str {
        &CONFIG.openai_realtime_voice
    }

    fn name_voices(&self) -> NameVoices {
        CONFIG.openai_realtime_name_voices
    }

    /// A session took an image the size of the upload cap.
    fn image_limit(&self) -> ImageLimit {
        ImageLimit::UploadCap
    }

    fn transcribes(&self) -> bool {
        true
    }

    fn open_voice(&self, options: VoiceSessionOptions) -> anyhow::Result<Arc<dyn VoiceSession>> {
        Ok(VoiceConversation::new(options, None)?)
    }

    fn open_dictation(&self, options: DictationOptions) -> Arc<dyn Dictation> {
        DictationSession::new(options, None)
    }
}
