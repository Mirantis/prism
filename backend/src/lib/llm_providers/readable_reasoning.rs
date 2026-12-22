//! The Claude models a conversation request asks to return their reasoning as a
//! readable summary, for the clients' thinking fold. A model is asked only when it
//! reasons without being asked, so the request changes what the response shows and
//! not how much the model reasons.

use super::tool_changes::bare_model_id;
use crate::ai::providers::anthropic::get_model_capabilities;

/// Claude families that think on a chat turn with no `thinking` setting, besides the
/// ones whose capabilities say thinking cannot be turned off. Each entry is measured
/// on a live endpoint: with no setting, the response holds a thinking block with
/// empty text.
const CLAUDE_THINKS_UNASKED: &[&str] = &["claude-opus-5", "claude-sonnet-5", "claude-haiku-5-5"];

/// Whether a Claude model on the Anthropic Messages API runs adaptive thinking with
/// no `thinking` setting.
pub fn claude_thinks_unasked(model_id: &str) -> bool {
    let capabilities = get_model_capabilities(model_id);
    let bare = bare_model_id(model_id);
    let thinks_unasked = capabilities.rejects_thinking_disabled
        || CLAUDE_THINKS_UNASKED
            .iter()
            .any(|family| bare.starts_with(family));
    capabilities.is_known_model && capabilities.supports_adaptive_thinking && thinks_unasked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_each_claude_model_that_thinks_unasked() {
        for id in [
            "global.anthropic.claude-opus-5-5",
            "global.anthropic.claude-opus-5",
            "claude-opus-5",
            "us.anthropic.claude-sonnet-5-5",
            "global.anthropic.claude-sonnet-5",
            "in.anthropic.claude-opus-5",
            "in.anthropic.claude-sonnet-5",
            "anthropic.claude-haiku-5-5",
            "claude-fable-5-1",
            "global.anthropic.claude-opus-5-6",
            "global.anthropic.claude-sonnet-5-6",
            "claude-opus-6",
        ] {
            assert!(claude_thinks_unasked(id), "{id}");
        }
    }

    #[test]
    fn names_no_model_that_does_not_think_unasked() {
        for id in [
            "us.anthropic.claude-opus-4-8",
            "claude-sonnet-4-6",
            "us.anthropic.claude-haiku-4-5-20251001-v1:0",
            "claude-sonnet-6",
            "openai.gpt-oss-120b-1:0",
            "deepseek.v3.2",
            "default",
        ] {
            assert!(!claude_thinks_unasked(id), "{id}");
        }
    }
}
