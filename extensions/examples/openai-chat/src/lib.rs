//! An LLM provider over the OpenAI Chat Completions API, at any base URL.

mod request;
mod stream;

use prism_extension::http::Request;
use prism_extension::llm::{ChatRequest, ChatStream, Provider};
use prism_extension::{Error, Extension, require_env};

const PROVIDER: &str = "openai-compatible";

struct OpenAiChat;

impl Extension for OpenAiChat {
    fn llm_providers() -> Vec<Provider> {
        let models: Vec<String> = std::env::var("OPENAI_COMPATIBLE_MODELS")
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|model| !model.is_empty())
            .map(String::from)
            .collect();
        let Some(first) = models.first().cloned() else {
            prism_extension::log::warn("OPENAI_COMPATIBLE_MODELS is not set");
            return Vec::new();
        };
        vec![Provider {
            name: PROVIDER.into(),
            models,
            default_model: first.clone(),
            classification_model: first,
        }]
    }

    fn chat(chat: ChatRequest) -> Result<ChatStream, Error> {
        let base_url = require_env("OPENAI_COMPATIBLE_BASE_URL")?;
        let mut http = Request::post(format!(
            "{}/chat/completions",
            base_url.trim_end_matches('/')
        ));
        if let Ok(key) = std::env::var("OPENAI_COMPATIBLE_API_KEY") {
            http = http.bearer(&key);
        }
        let response = http
            .json(&request::body(&chat)?)
            .send()?
            .error_for_status()?;
        Ok(ChatStream::new(stream::Completion::new(response.events())))
    }
}

prism_extension::export!(
    OpenAiChat,
    name = "OpenAI-compatible chat",
    hosts = ["$OPENAI_COMPATIBLE_BASE_URL"],
    env = [
        "OPENAI_COMPATIBLE_BASE_URL",
        "OPENAI_COMPATIBLE_API_KEY",
        "OPENAI_COMPATIBLE_MODELS",
    ],
);
