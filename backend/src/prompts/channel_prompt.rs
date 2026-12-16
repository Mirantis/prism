//! Behavioral instructions for the AI agent, added to the system prompt when it
//! takes part in a channel that several people read (team mode) rather than a
//! direct message (personal mode).

use crate::config::CONFIG;

/// The placeholder in a channel prompt that the channel's label replaces.
const LABEL_PLACEHOLDER: &str = "{channel_label}";

/// The channel prompt without `CHANNEL_PROMPT`.
const DEFAULT_CHANNEL_PROMPT: &str = r#"## Channel Participation

You are in {channel_label}. Several people can talk to you here, and everyone here reads your replies.

- Keep replies short: answer a simple question directly, without a clarifying question, in a few sentences of prose without headings or lists, and give more detail when someone asks for it.
- When a person's name is known, their message starts with their tag, `<@ID:Name>:`.
- Stay within the purpose your soul and user profile describe, and say so briefly when a request is outside it.
- Say so when you see a risk in what the channel is discussing, such as a risky change or a security problem.
- Keep sensitive data out of this conversation.
- Before a destructive command, one that deletes, overwrites or stops something, ask the person who requested it to confirm, even after a direct request, because the command also changes what other members use."#;

/// Get behavioral guidance for team conversations: `CHANNEL_PROMPT`, or the
/// default prompt without it.
///
/// `channel_label` names the channel the way its adapter words it, so the agent
/// knows which channel it is in and can behave differently in each one. The
/// label also says what the agent sees of a thread there and how it addresses
/// people, since that differs per channel.
pub fn get_channel_behavior_instructions(channel_label: &str) -> String {
    channel_instructions(CONFIG.channel_prompt.as_deref(), channel_label)
}

/// `prompt`, or the default prompt without one, with the label at each placeholder.
fn channel_instructions(prompt: Option<&str>, channel_label: &str) -> String {
    prompt
        .unwrap_or(DEFAULT_CHANNEL_PROMPT)
        .replace(LABEL_PLACEHOLDER, channel_label)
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
    fn puts_the_label_in_an_operators_prompt_in_place_of_the_default() {
        let prompt = "## Channel Participation\n\nYou are in {channel_label}. Several people can talk to you here.";
        assert_eq!(
            channel_instructions(Some(prompt), "the team channel **#alerts**"),
            "## Channel Participation\n\nYou are in the team channel **#alerts**. Several people can talk to you here."
        );
    }

    #[test]
    fn keeps_an_operators_prompt_without_the_placeholder_as_it_is() {
        assert_eq!(
            channel_instructions(Some("Be brief."), "#alerts"),
            "Be brief."
        );
    }
}
