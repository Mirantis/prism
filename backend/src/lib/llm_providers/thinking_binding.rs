//! Claude models whose thinking blocks are bound to the conversation that
//! produced them.

use super::tool_changes::bare_model_id;
use crate::ai::providers::anthropic::claude_version;

/// The first version of each family that binds its thinking blocks. Every later
/// version binds too.
fn floor(family: &str) -> (u32, u32) {
    match family {
        "fable" | "mythos" => (5, 1),
        _ => (5, 5),
    }
}

pub fn binds_thinking_to_conversation(model_id: &str) -> bool {
    claude_version(&bare_model_id(model_id))
        .is_some_and(|(family, version)| version >= floor(family))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_family_binds_from_its_floor_and_every_later_version() {
        for model in [
            "claude-opus-5-5",
            "eu.anthropic.claude-sonnet-5-5",
            "global.anthropic.claude-haiku-5-5",
            "claude-opus-5-6",
            "us.anthropic.claude-opus-6",
            "claude-sonnet-6-1",
            "claude-fable-5-1",
            "claude-fable-5-2",
            "claude-mythos-5-2",
            "claude-fable-6",
            "anthropic.claude-opus-5-5-v1:0",
            "claude-opus-5-5-20261001",
            "us.anthropic.claude-sonnet-5-5-20260929-v1:0",
            "claude-opus-5-5[1m]",
            "global.anthropic.claude-fable-5-2",
            "sa.anthropic.claude-opus-5-5",
            "arn:aws:bedrock:eu-west-1:000000000000:inference-profile/eu.anthropic.claude-sonnet-5-5",
        ] {
            assert!(binds_thinking_to_conversation(model), "{model}");
        }
        for model in [
            "claude-opus-5",
            "eu.anthropic.claude-sonnet-5",
            "claude-sonnet-4-5",
            "claude-opus-4-8",
            "claude-haiku-4-5",
            "claude-fable-5",
            "claude-opus-4-20250514",
            "claude-opus-5-20270101",
            "claude-3-5-sonnet-20241022",
            "gpt-5.6",
            "arn:aws:bedrock:eu-west-1:000000000000:application-inference-profile/abc123",
        ] {
            assert!(!binds_thinking_to_conversation(model), "{model}");
        }
    }
}
