//! Behavioral instructions for the AI agent, added to the system prompt when it
//! takes part in a channel that several people read (team mode) rather than a
//! direct message (personal mode).

use crate::config::CONFIG;

/// What a sender tag is. The runtime puts the tags before people's messages
/// whatever the rules say, so `CHANNEL_PROMPT` replaces the rules around this
/// line and never the line itself.
const TAG_RULE: &str =
    "- When a person's name is known, their message starts with their tag, `<@ID:Name>:`.";

/// The built-in rule before `TAG_RULE`.
const DEFAULT_RULES_BEFORE_TAG: &str = "- Keep replies short: answer a simple question directly, without a clarifying question, in a few sentences of prose without headings or lists, and give more detail when someone asks for it.";

/// The built-in rules after `TAG_RULE`.
const DEFAULT_RULES_AFTER_TAG: &str = r#"- Stay within the purpose your soul and user profile describe, and say so briefly when a request is outside it.
- Say so when you see a risk in what the channel is discussing, such as a risky change or a security problem.
- Keep sensitive data out of this conversation.
- Before a destructive command, one that deletes, overwrites or stops something, ask the person who requested it to confirm, even after a direct request, because the command also changes what other members use."#;

/// Get behavioral guidance for team conversations: the built-in rules, or
/// `CHANNEL_PROMPT`'s in their place.
///
/// `channel_label` names the channel the way its adapter words it, so the agent
/// knows which channel it is in and can behave differently in each one. The
/// label also says what the agent sees of a thread there and how it addresses
/// people, since that differs per channel.
pub fn get_channel_behavior_instructions(channel_label: &str) -> String {
    channel_instructions(CONFIG.channel_prompt.as_deref(), channel_label)
}

/// An operator's rules follow the tag line. The built-in ones keep it second,
/// so a deployment without `CHANNEL_PROMPT` keeps its cached prompt.
fn channel_instructions(rules: Option<&str>, channel_label: &str) -> String {
    let opening = format!(
        "## Channel Participation\n\nYou are in {channel_label}. Several people can talk to you here, and everyone here reads your replies.\n\n"
    );
    match rules {
        Some(rules) => format!("{opening}{TAG_RULE}\n{}", rules.trim()),
        None => {
            format!("{opening}{DEFAULT_RULES_BEFORE_TAG}\n{TAG_RULE}\n{DEFAULT_RULES_AFTER_TAG}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_the_channel_with_the_label_its_adapter_gives() {
        let out = get_channel_behavior_instructions("the team channel **#alerts**");
        assert!(out.contains("You are in the team channel **#alerts**."));
    }

    #[test]
    fn keeps_the_built_in_prompt_word_for_word() {
        assert_eq!(
            channel_instructions(None, "#alerts"),
            r#"## Channel Participation

You are in #alerts. Several people can talk to you here, and everyone here reads your replies.

- Keep replies short: answer a simple question directly, without a clarifying question, in a few sentences of prose without headings or lists, and give more detail when someone asks for it.
- When a person's name is known, their message starts with their tag, `<@ID:Name>:`.
- Stay within the purpose your soul and user profile describe, and say so briefly when a request is outside it.
- Say so when you see a risk in what the channel is discussing, such as a risky change or a security problem.
- Keep sensitive data out of this conversation.
- Before a destructive command, one that deletes, overwrites or stops something, ask the person who requested it to confirm, even after a direct request, because the command also changes what other members use."#
        );
    }

    #[test]
    fn puts_an_operators_rules_after_the_label_and_the_tag_line() {
        assert_eq!(
            channel_instructions(
                Some("- Answer briefly.\n- Confirm a destructive command first.\n"),
                "the team channel **#alerts**"
            ),
            "## Channel Participation\n\nYou are in the team channel **#alerts**. Several people can talk to you here, and everyone here reads your replies.\n\n- When a person's name is known, their message starts with their tag, `<@ID:Name>:`.\n- Answer briefly.\n- Confirm a destructive command first."
        );
    }
}
