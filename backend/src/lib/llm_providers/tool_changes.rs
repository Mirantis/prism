//! Mid-conversation tool changes on the Anthropic Messages API.
//!
//! A declared tool that is not loaded yet has `deferLoading`, and a system message
//! in the history names each tool that became available or stopped being
//! available. The provider adds the betas itself whenever a request has such a
//! message.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::json;

use super::llm_provider::{ToolChange, ToolChangeProtocol, provider_options};
use crate::ai::SystemModelMessage;
use crate::ai::providers::anthropic::is_opus_after_5_5;

/// Claude models measured to accept a tool change and keep the prompt cache across
/// it, on Bedrock's Anthropic Messages path. Matched on the bare id, so one entry
/// covers every inference-profile prefix. Every Opus after 5.5 is taken to work like
/// Opus 5.6, which was measured. A model off the list sends the request it sent
/// before: some reject the change outright, and Opus 5 declines to answer a turn that
/// has one.
const TOOL_CHANGE_MODELS: [&str; 4] = [
    "claude-opus-5-5",
    "claude-opus-4-8",
    "claude-sonnet-5-6",
    "claude-sonnet-5-5",
];

static PROFILE_OR_VENDOR_PREFIX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:(?:us-gov|us|eu|apac|jp|au|ca|in|global)\.)?(?:anthropic\.)?").unwrap()
});

/// The bare first-party id inside a Bedrock model id: no inference-profile or
/// vendor prefix. An inference-profile ARN names the profile in its last path
/// segment.
pub fn bare_model_id(model_id: &str) -> String {
    let last = match model_id.rfind('/') {
        Some(index) => &model_id[index + 1..],
        None => model_id,
    };
    PROFILE_OR_VENDOR_PREFIX.replace(last, "").into_owned()
}

pub fn supports_tool_changes(model_id: &str) -> bool {
    let bare = bare_model_id(model_id);
    TOOL_CHANGE_MODELS.contains(&bare.as_str()) || is_opus_after_5_5(&bare)
}

fn announce(changes: &[ToolChange]) -> SystemModelMessage {
    serde_json::from_value(json!({
        "role": "system",
        "content": "",
        "providerOptions": { "anthropic": { "toolChanges": changes } },
    }))
    .expect("a system message")
}

pub static ANTHROPIC_TOOL_CHANGES: LazyLock<ToolChangeProtocol> =
    LazyLock::new(|| ToolChangeProtocol {
        deferred_tool: provider_options(json!({ "anthropic": { "deferLoading": true } })),
        announce,
    });

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_each_inference_profile_and_the_vendor_prefix() {
        for (id, bare) in [
            ("claude-opus-5-5", "claude-opus-5-5"),
            ("anthropic.claude-opus-5-5", "claude-opus-5-5"),
            ("global.anthropic.claude-opus-5-5", "claude-opus-5-5"),
            ("us-gov.anthropic.claude-sonnet-4-5", "claude-sonnet-4-5"),
            ("in.anthropic.claude-opus-5", "claude-opus-5"),
            ("in.anthropic.claude-sonnet-5", "claude-sonnet-5"),
            (
                "arn:aws:bedrock:ap-south-1:123456789012:inference-profile/in.anthropic.claude-opus-5",
                "claude-opus-5",
            ),
        ] {
            assert_eq!(bare_model_id(id), bare, "{id}");
        }
    }

    #[test]
    fn sends_tool_changes_to_the_measured_models_and_every_later_opus() {
        for model in [
            "global.anthropic.claude-opus-5-6",
            "claude-opus-5-7",
            "claude-opus-6",
            "us.anthropic.claude-opus-6-1",
            "arn:aws:bedrock:us-east-1:123456789012:inference-profile/eu.anthropic.claude-opus-5-7",
            "global.anthropic.claude-sonnet-5-6",
            "us.anthropic.claude-opus-5-5",
            "claude-opus-4-8",
        ] {
            assert!(supports_tool_changes(model), "{model}");
        }
        for model in [
            "global.anthropic.claude-opus-5",
            "claude-opus-5-20270101",
            "claude-opus-4-1-20250805",
            "claude-haiku-5-5",
            "claude-sonnet-5-7",
        ] {
            assert!(!supports_tool_changes(model), "{model}");
        }
    }
}
