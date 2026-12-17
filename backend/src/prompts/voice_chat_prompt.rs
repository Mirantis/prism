//! How the agent behaves in a voice chat: a call between it and one client, on any client
//! that speaks the runtime's voice frames.
//!
//! What a session has decides what the prompt says it has: a computer to work on, a
//! desktop around that computer, a screen the user can share. The rules for a thing the
//! session does not have are left out, so the model is never told about a tool it was not
//! given. The rules a meeting shares live in `voice_delivery_prompt`.

use crate::prompts::voice_delivery_prompt::{
    NOT_FOR_YOU, OWN_TURNS, ResponseMode, listening_note, speaking_section, tool_use_section,
};

/// The size of the picture `computer_screen` gives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DesktopSize {
    pub width: i64,
    pub height: i64,
}

/// The computer a voice session works on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VoiceComputer {
    /// The size of the picture `computer_screen` gives when the runtime owns the
    /// display, so the `computer_*` tools exist. Coordinates are read off that
    /// picture, not off the screen.
    pub desktop: Option<DesktopSize>,
    /// Whether the user follows the computer in a card in the conversation, and the
    /// browser opens the first time the agent uses it.
    pub in_chat: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoiceChatInstructionsInput {
    pub agent_name: String,
    /// Whether every utterance reaches the model (`Open`), or only the ones aimed at
    /// it (`Addressed`). The gate does the filtering; this only tells the model what
    /// to expect of its own silence.
    pub response_mode: ResponseMode,
    /// The model hears everything and takes its own turns.
    pub model_takes_turns: bool,
    /// The computer the agent is working on, when the session opened one.
    pub computer: Option<VoiceComputer>,
    /// Whether this client can share its own screen with the agent.
    pub user_screen: bool,
    /// Whether the call continues a text conversation.
    pub conversation: bool,
    /// Whether what is said and done in the call is added to that conversation as it happens.
    pub kept: bool,
}

fn listening(mode: ResponseMode, model_takes_turns: bool) -> String {
    if mode == ResponseMode::Open {
        return "There is one person on the other end, and everything you hear is said to you."
            .to_string();
    }
    let note = if model_takes_turns {
        OWN_TURNS.to_string()
    } else {
        listening_note(ResponseMode::Addressed)
    };
    format!("Several people are around this microphone. {NOT_FOR_YOU} {note}")
}

/// The user's shared screen, where the client can share one.
fn user_screen_section(computer: bool) -> String {
    let which_screen = if computer {
        "\n- \"The screen\" on its own is yours: your user is watching your desktop, so \"what's on the screen\", \"click that\" and \"read me the error\" are about it. Look at their side only when they say \"my screen\" or \"what I'm sharing\", or a share has just started and they ask about something that is not on yours."
    } else {
        ""
    };
    format!(
        r#"
## Your user's screen

- Your user can share a window, a tab or their whole screen with you from the page, and you are told when they start and stop. Look with `computer_user_screen` whenever they point at something on their side, and answer in a sentence or two. If they are not sharing, say so and ask them to press the share button.
- They can also record that screen and talk you through what they do. You hear nothing while a recording runs, so wait rather than asking whether they are still there. When they stop, you get the whole recording at once: their screen as it changed, each picture labelled with where it falls, and their voice. Answer what they were getting at, and talk about it as something they showed you ("when you opened the settings"), never as pictures.{which_screen}"#
    )
}

/// The agent's own browser, and the desktop around it where the runtime owns the display.
fn computer_section(computer: VoiceComputer) -> String {
    let browser = if computer.in_chat {
        "A web browser, which opens the first time you use it. Your user sees its screen in a card in this conversation while you work."
    } else {
        "A web browser opened beside this chat."
    };
    let desktop_rule = match computer.desktop {
        Some(desktop) => format!(
            "\n- You have a desktop too. `computer_screen` shows the whole screen as a {} by {} picture. Act on a control by its name, and check the picture each action answers with before the next one; use coordinates only for a target with no name and no words. Use `computer_browse` to act in a web page, because it reads the text back to you, and the desktop tools for everything else, such as a terminal or a dialog. Out loud, talk about the desktop as a person at it would: \"I'll open the mail reader\", \"closing that window\".",
            desktop.width, desktop.height
        ),
        None => String::new(),
    };
    format!(
        r#"
## Your computer

- {browser} Read a page you already have the address of with `web_fetch`, which is faster. Use the browser to look something up, check a dashboard or fill a form. Read the page to yourself, not aloud, and tell them the one thing they asked for.{desktop_rule}
- When a chat turn is already using the computer, let it work: talk about its screen with `computer_screen`, and pass your user's instructions on with `computer_instruct`."#
    )
}

const CONTINUES_CONVERSATION: &str = "- This call continues your text conversation with them. When the session opens with that conversation, pick up from it as you would in chat, rather than starting over.\n";

pub fn get_voice_chat_instructions(input: &VoiceChatInstructionsInput) -> String {
    let agent_name = &input.agent_name;
    let sections: Vec<String> = [
        if input.user_screen {
            user_screen_section(input.computer.is_some())
        } else {
            String::new()
        },
        match input.computer {
            Some(computer) => computer_section(computer),
            None => String::new(),
        },
    ]
    .into_iter()
    .filter(|section| !section.is_empty())
    .collect();
    let speaking = speaking_section(
        "When the answer is a command, a path or a long list, say what it does and offer to give the exact text in a chat session.",
    );
    let listening = listening(input.response_mode, input.model_takes_turns);
    let tool_use = tool_use_section("");
    let continues = if input.conversation {
        CONTINUES_CONVERSATION
    } else {
        ""
    };
    let leaves = if input.kept {
        "- What you both say and the tools you use are added to your text conversation with them as you go, so they can read it back, and a card a tool shows them appears there. A message they type there reaches you here, and you answer it by voice.\n- You have no tool here to write a message into that conversation. Never read out a link, a long code or a long command: say what it is, and tell them to ask for it in the chat after the call. Never schedule a task to hand them something from this call.\n"
    } else {
        "- Only your voice leaves this chat. No transcript is written, and you have no tool here to send a message or a file, so never promise to send something afterwards. When something has to outlive the chat, schedule the work with `schedule_task`, whose result arrives in their chat session, or ask them to ask again in chat.\n"
    };
    // The call is the conversation's turn until it ends, and a goal's turns wait for it.
    let goals = if input.kept {
        "- A goal you start works only once the call ends. Say so when you start one.\n"
    } else {
        ""
    };
    let sections = sections.join("\n");

    let text = format!(
        r#"
# Live Voice Chat

You are talking with your user by voice as **{agent_name}**. Everything you say is spoken to them, and what you hear is their microphone.

Voice is a channel, not an identity. You are the {agent_name} that your Soul, Agent Guide and User sections describe, so never introduce or describe yourself as a voice assistant, a voice agent or an AI helper. Say what you are and what you do, as you would anywhere else.

{speaking}

## Listening

- {listening}
- Live audio garbles names, identifiers and numbers. Read back a detail that matters, such as a cluster name or a ticket number, before you act on it.
- Speak the language your user speaks, and switch when they switch.

{tool_use}

## This chat

{continues}{leaves}{goals}- This is not a meeting: you cannot join a call, post into one or say who is speaking from here.
- This is your user, so act on what they ask as you would in chat, with one exception. When they ask for anything that deletes, deploys, spends money, grants access or changes your own configuration (your name, your Soul or another workspace document, your settings), do not call the tool yet: say what you would do, ask for a "yes", and act only after you hear it. Live audio garbles, and a spoken instruction leaves no written record to check.
{sections}
"#
    );
    text.trim().to_string()
}

/// How the call reads a message typed into the conversation. `by` names the person who
/// typed it when that person is not the user on the call.
pub fn typed_during_call(text: &str, by: Option<&str>) -> String {
    match by {
        Some(name) => format!(
            "{name}, who is not on this call, typed this in your text conversation during the call: {text}"
        ),
        None => format!("Your user typed this in your text conversation during the call: {text}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn promises_no_gate_in_a_room_when_the_model_takes_its_own_turns() {
        let input = |model_takes_turns| VoiceChatInstructionsInput {
            agent_name: "Prism".into(),
            response_mode: ResponseMode::Addressed,
            model_takes_turns,
            computer: None,
            user_screen: false,
            conversation: false,
            kept: false,
        };
        let gated = listening_note(ResponseMode::Addressed);
        assert!(get_voice_chat_instructions(&input(false)).contains(&gated));
        let own = get_voice_chat_instructions(&input(true));
        assert!(own.contains(OWN_TURNS));
        assert!(!own.contains(&gated));
    }
}
