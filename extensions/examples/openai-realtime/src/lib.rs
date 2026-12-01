//! Voice and dictation over the OpenAI Realtime API.

mod audio;
mod dictation;
mod server;
mod voice;

use prism_extension::realtime::{
    DictationConfig, DictationSession, Provider, VoiceConfig, VoiceSession,
};
use prism_extension::{Error, Extension};

const PROVIDER: &str = "openai-realtime-extension";
const DEFAULT_MODEL: &str = "gpt-realtime";

struct OpenAiRealtime;

impl Extension for OpenAiRealtime {
    fn realtime_providers() -> Vec<Provider> {
        let model = std::env::var("OPENAI_COMPATIBLE_REALTIME_MODEL")
            .unwrap_or_else(|_| DEFAULT_MODEL.into());
        vec![Provider {
            name: PROVIDER.into(),
            models: vec![model.clone()],
            default_model: model,
            voice: "marin".into(),
            man_voice: "cedar".into(),
        }]
    }

    fn open_voice(config: VoiceConfig) -> Result<VoiceSession, Error> {
        voice::open(config).map(VoiceSession::new)
    }

    fn open_dictation(config: DictationConfig) -> Result<DictationSession, Error> {
        dictation::open(config).map(DictationSession::new)
    }
}

prism_extension::export!(
    OpenAiRealtime,
    name = "OpenAI Realtime",
    hosts = ["api.openai.com", "$OPENAI_COMPATIBLE_REALTIME_URL"],
    env = [
        "OPENAI_COMPATIBLE_REALTIME_URL",
        "OPENAI_API_KEY",
        "OPENAI_COMPATIBLE_REALTIME_MODEL",
    ],
);
