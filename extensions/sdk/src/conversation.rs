//! The conversation that a command or a tool call runs in. Both calls work
//! only for the conversation id that Prism passed in the same call.

use crate::Error;
use crate::bindings::prism::extension::conversation;

/// Stores `text` in the conversation as a report from this extension, and the
/// agent answers it. The agent reads it as the runtime's words, not the
/// person's.
pub fn notify(conversation_id: &str, text: &str) -> Result<(), Error> {
    conversation::notify(conversation_id, text)
}

/// Posts a UI to the conversation. `spec` is the JSON that the agent's
/// `show_ui` tool takes: `{"root": "<id>", "elements": {"<id>": {...}}}`.
pub fn show_ui(conversation_id: &str, spec: &str) -> Result<(), Error> {
    conversation::show_ui(conversation_id, spec)
}
