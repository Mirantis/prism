//! OpenCode embeddings: the `opencode` embedding provider. OpenCode serves
//! `/embeddings` on the same OpenAI surface and key as chat, so this is the OpenAI
//! SDK at `CONFIG.opencode_endpoint` with the OpenCode key and the same user agent.
//! An embedding request needs no session header.

use std::sync::Arc;

use serde_json::json;

use crate::ai::EmbeddingModel;
use crate::ai::providers::openai::api::default_fetch;
use crate::ai::providers::openai::{OpenAIProviderSettings, create_openai};
use crate::config::{CONFIG, Config};
use crate::lib::embedding_providers::embedding_provider::{
    EMBEDDING_DIMENSIONS, EmbeddingProvider,
};
use crate::lib::llm_providers::llm_provider::provider_options;
use crate::lib::llm_providers::opencode::opencode_provider::{
    opencode_api_key, opencode_fetch, opencode_user_agent,
};

pub fn create_opencode_embedding_provider(base_url: &str) -> EmbeddingProvider {
    let openai = Arc::new(create_openai(opencode_settings(&CONFIG, base_url)));
    EmbeddingProvider {
        model: Arc::new(move |model_id: &str| -> Arc<dyn EmbeddingModel> {
            openai.embedding(model_id)
        }),
        provider_options: provider_options(
            json!({ "openai": { "dimensions": EMBEDDING_DIMENSIONS } }),
        ),
    }
}

/// The SDK settings for `base_url`.
fn opencode_settings(config: &Config, base_url: &str) -> OpenAIProviderSettings {
    OpenAIProviderSettings {
        api_key: Some(opencode_api_key(config)),
        base_url: Some(base_url.to_string()),
        fetch: Some(opencode_fetch(
            default_fetch(),
            false,
            opencode_user_agent(&config.app_version),
        )),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::test_config;
    use crate::lib::llm_providers::llm_provider::provider_options_json;

    const GO: &str = "https://opencode.ai/inference/go/openai/v1";

    #[test]
    fn sends_requests_to_the_endpoint_it_is_given_with_the_opencode_key() {
        let s = opencode_settings(&test_config(&[("OPENCODE_API_KEY", "oc_sk_test")]), GO);
        assert_eq!(s.api_key.as_deref(), Some("oc_sk_test"));
        assert_eq!(s.base_url.as_deref(), Some(GO));
        assert!(s.fetch.is_some());
    }

    #[test]
    fn an_unset_key_is_never_left_to_the_sdks_openai_fallback() {
        assert_eq!(
            opencode_settings(&test_config(&[]), GO).api_key.as_deref(),
            Some("")
        );
    }

    #[test]
    fn declares_the_dimensions_fragment_under_the_openai_key() {
        assert_eq!(
            provider_options_json(&create_opencode_embedding_provider(GO).provider_options),
            json!({ "openai": { "dimensions": 1024 } })
        );
    }
}
