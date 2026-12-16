//! The request option that makes a model return its reasoning as readable text, for
//! the clients' thinking fold. A model gets it only when it reasons without being
//! asked, so the option changes what the response shows and not how much the model
//! reasons.

use std::sync::LazyLock;

use serde_json::json;

use super::llm_provider::{ProviderOptionsFragment, provider_options};
use super::tool_changes::bare_model_id;
use crate::ai::providers::anthropic::get_model_capabilities;

/// Claude families that think on a chat turn with no `thinking` setting, besides the
/// ones whose capabilities say thinking cannot be turned off. Each entry is measured
/// on a live endpoint: with no setting, the response holds a thinking block with
/// empty text.
const CLAUDE_THINKS_UNASKED: &[&str] = &["claude-opus-5", "claude-sonnet-5", "claude-haiku-5-5"];

/// Adaptive thinking, which these models run with no setting, shown as a summary.
static SUMMARIZED_THINKING: LazyLock<ProviderOptionsFragment> = LazyLock::new(|| {
    provider_options(json!({
        "anthropic": { "thinking": { "type": "adaptive", "display": "summarized" } }
    }))
});

/// The option for a Claude model on the Anthropic Messages API, or `None` for a model
/// that does not think unasked. It depends on the model id alone, so every request
/// to one model sends the same bytes.
pub fn claude_readable_thinking(model_id: &str) -> Option<ProviderOptionsFragment> {
    let capabilities = get_model_capabilities(model_id);
    let bare = bare_model_id(model_id);
    let thinks_unasked = capabilities.rejects_thinking_disabled
        || CLAUDE_THINKS_UNASKED
            .iter()
            .any(|family| bare.starts_with(family));
    (capabilities.is_known_model && capabilities.supports_adaptive_thinking && thinks_unasked)
        .then(|| SUMMARIZED_THINKING.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lib::llm_providers::llm_provider::provider_options_json;

    #[test]
    fn asks_each_claude_model_that_thinks_unasked_for_summarized_thinking() {
        for id in [
            "global.anthropic.claude-opus-5-5",
            "global.anthropic.claude-opus-5",
            "claude-opus-5",
            "us.anthropic.claude-sonnet-5-5",
            "global.anthropic.claude-sonnet-5",
            "anthropic.claude-haiku-5-5",
            "claude-fable-5-1",
        ] {
            let fragment = claude_readable_thinking(id).unwrap_or_else(|| panic!("{id}"));
            assert_eq!(
                provider_options_json(&fragment),
                json!({ "anthropic": { "thinking": { "type": "adaptive", "display": "summarized" } } }),
                "{id}"
            );
        }
    }

    #[test]
    fn turns_thinking_on_for_no_model_that_does_not_think_unasked() {
        for id in [
            "us.anthropic.claude-opus-4-8",
            "claude-sonnet-4-6",
            "us.anthropic.claude-haiku-4-5-20251001-v1:0",
            "claude-opus-6",
            "openai.gpt-oss-120b-1:0",
            "deepseek.v3.2",
            "default",
        ] {
            assert!(claude_readable_thinking(id).is_none(), "{id}");
        }
    }
}
