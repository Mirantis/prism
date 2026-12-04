//! The 1.1 features in one extension: the `word_count` tool, a tool policy,
//! a result filter, a prompt section, and three commands. `/summarize` asks
//! the agent's model, `/stats` posts a UI, and `/notify` passes a message to
//! the agent.

use std::fmt;

use prism_extension::commands::{Command, Invocation, Outcome};
use prism_extension::model::{Message, Request, Role};
use prism_extension::tool_policy::{Decision, ToolCall};
use prism_extension::tools::{CallContext, ToolResult};
use prism_extension::{Error, ErrorCode, Extension, ToolSpec, conversation, model};
use serde_json::{Value, json};

const TOOLS: &[ToolSpec] = &[ToolSpec {
    name: "word_count",
    description: "Counts the words, characters and lines of a text.",
    parameters: r#"{"type":"object","properties":{"text":{"type":"string","description":"The text to count."}},"required":["text"]}"#,
}];

const PROMPT: &str =
    "Use the toolkit word_count tool when the person asks how many words or characters a text has.";

/// The command text that deletes the root directory.
const DELETE_ROOT: &str = "rm -rf /";

const DELETE_ROOT_REFUSAL: &str = "toolkit refuses commands that delete the root directory.";

const KEY_PREFIX: &str = "sk-";

/// The fewest key characters after [`KEY_PREFIX`] that make an API key.
const MIN_KEY_CHARS: usize = 16;

const SUMMARY_INSTRUCTION: &str = "Summarize the user's text in one sentence.";

struct Toolkit;

impl Extension for Toolkit {
    fn commands() -> Vec<Command> {
        let command = |name: &str, description: &str| Command {
            name: name.into(),
            description: description.into(),
            argument_hint: Some("<text>".into()),
        };
        vec![
            command("summarize", "Summarizes a text in one sentence"),
            command(
                "stats",
                "Shows the word, character and line counts of a text",
            ),
            command("notify", "Passes a text on to the agent"),
        ]
    }

    fn run_command(invocation: Invocation) -> Result<Outcome, Error> {
        let Invocation {
            name,
            arguments: text,
            conversation_id,
        } = invocation;
        if text.is_empty() {
            return Err(Error::new(
                ErrorCode::InvalidInput,
                format!("usage: /{name} <text>"),
            ));
        }
        match name.as_str() {
            "summarize" => summarize(text).map(Outcome::Reply),
            "stats" => {
                let spec = stats_ui(&Stats::of(&text));
                conversation::show_ui(&conversation_id, &spec.to_string())?;
                Ok(Outcome::Reply(String::new()))
            }
            "notify" => {
                let report = format!("The person asked toolkit to pass this on: {text}");
                conversation::notify(&conversation_id, &report)?;
                Ok(Outcome::Reply("Sent to the agent.".into()))
            }
            _ => Err(Error::new(
                ErrorCode::InvalidInput,
                format!("unknown command: {name}"),
            )),
        }
    }

    fn call_tool(
        tool: String,
        arguments: String,
        _context: CallContext,
    ) -> Result<ToolResult, Error> {
        if tool != "word_count" {
            return Err(Error::new(
                ErrorCode::InvalidInput,
                format!("unknown tool: {tool}"),
            ));
        }
        let arguments: Value = serde_json::from_str(&arguments)
            .map_err(|error| Error::new(ErrorCode::InvalidInput, error.to_string()))?;
        let Some(text) = arguments.get("text").and_then(Value::as_str) else {
            return Err(Error::new(
                ErrorCode::InvalidInput,
                "`text` must be a string",
            ));
        };
        Ok(ToolResult {
            text: Stats::of(text).to_string(),
            images: Vec::new(),
        })
    }

    fn check_tool_call(call: ToolCall) -> Decision {
        if call.tool == "shell_exec" && deletes_root(&call.arguments) {
            return Decision::Refuse(DELETE_ROOT_REFUSAL.into());
        }
        Decision::Pass
    }

    fn filter_tool_result(_tool: String, _conversation_id: String, text: String) -> Option<String> {
        redact_keys(&text)
    }
}

fn summarize(text: String) -> Result<String, Error> {
    model::complete(&Request {
        system: Some(SUMMARY_INSTRUCTION.into()),
        messages: vec![Message {
            role: Role::User,
            text,
        }],
        max_output_tokens: Some(200),
        classification: true,
    })
}

#[derive(Debug, PartialEq)]
struct Stats {
    /// Runs of non-whitespace.
    words: usize,
    /// Unicode scalar values.
    characters: usize,
    /// At least 1, so an empty text has one line.
    lines: usize,
}

impl Stats {
    fn of(text: &str) -> Self {
        Self {
            words: text.split_whitespace().count(),
            characters: text.chars().count(),
            lines: text.lines().count().max(1),
        }
    }
}

impl fmt::Display for Stats {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        write!(
            formatter,
            "{} words, {} characters, {} lines",
            self.words, self.characters, self.lines
        )
    }
}

/// A UI for `conversation::show_ui`: one card with the three counts.
fn stats_ui(stats: &Stats) -> Value {
    json!({
        "root": "stats",
        "elements": {
            "stats": {
                "type": "Card",
                "props": { "title": "Text statistics" },
                "children": ["counts"],
            },
            "counts": {
                "type": "Fields",
                "props": {
                    "fields": [
                        { "label": "Words", "value": stats.words.to_string() },
                        { "label": "Characters", "value": stats.characters.to_string() },
                        { "label": "Lines", "value": stats.lines.to_string() },
                    ],
                },
            },
        },
    })
}

/// Whether the `command` argument of a `shell_exec` call deletes the root
/// directory: [`DELETE_ROOT`] followed by the end of the command, a space,
/// `*` or a shell separator. `rm -rf /tmp/build` passes.
fn deletes_root(arguments: &str) -> bool {
    let Ok(arguments) = serde_json::from_str::<Value>(arguments) else {
        return false;
    };
    let Some(command) = arguments.get("command").and_then(Value::as_str) else {
        return false;
    };
    command.match_indices(DELETE_ROOT).any(|(at, _)| {
        command[at + DELETE_ROOT.len()..]
            .chars()
            .next()
            .is_none_or(|next| next.is_whitespace() || matches!(next, '*' | ';' | '&' | '|'))
    })
}

fn is_key_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_'
}

/// `text` with each API key replaced by `[redacted]`, or `None` when it has
/// no key. A key is [`KEY_PREFIX`] at the start of a word, followed by at
/// least [`MIN_KEY_CHARS`] ASCII letters, digits, `-` and `_`.
fn redact_keys(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut redacted = String::new();
    let mut copied = 0;
    let mut from = 0;
    while let Some(found) = text[from..].find(KEY_PREFIX) {
        let start = from + found;
        let key_start = start + KEY_PREFIX.len();
        let end = key_start
            + bytes[key_start..]
                .iter()
                .take_while(|byte| is_key_byte(**byte))
                .count();
        let starts_word = start == 0 || !is_key_byte(bytes[start - 1]);
        if starts_word && end - key_start >= MIN_KEY_CHARS {
            redacted.push_str(&text[copied..start]);
            redacted.push_str("[redacted]");
            copied = end;
        }
        from = end;
    }
    if copied == 0 {
        return None;
    }
    redacted.push_str(&text[copied..]);
    Some(redacted)
}

prism_extension::export!(
    Toolkit,
    name = "Toolkit",
    model = true,
    tool_policy = true,
    result_filter = true,
    prompt = PROMPT,
    tools = TOOLS,
);

#[cfg(test)]
mod tests {
    use prism_extension::tool_policy::PromptSource;

    use super::*;

    fn context() -> CallContext {
        CallContext {
            conversation_id: "conversation-1".into(),
            call_id: "call-1".into(),
        }
    }

    fn word_count(arguments: Value) -> Result<String, Error> {
        Toolkit::call_tool("word_count".into(), arguments.to_string(), context())
            .map(|result| result.text)
    }

    #[test]
    fn counts_words_characters_and_lines() {
        assert_eq!(
            word_count(json!({ "text": "one two three four!" })).unwrap(),
            "4 words, 19 characters, 1 lines"
        );
        assert_eq!(
            word_count(json!({ "text": "héllo\n  world\n" })).unwrap(),
            "2 words, 14 characters, 2 lines"
        );
        assert_eq!(
            word_count(json!({ "text": "" })).unwrap(),
            "0 words, 0 characters, 1 lines"
        );
    }

    #[test]
    fn refuses_word_count_without_text() {
        let error = word_count(json!({ "text": 3 })).unwrap_err();
        assert_eq!(error.code, ErrorCode::InvalidInput);
    }

    #[test]
    fn refuses_an_unknown_tool() {
        let error = Toolkit::call_tool("other".into(), "{}".into(), context()).unwrap_err();
        assert_eq!(error.message, "unknown tool: other");
    }

    fn check(tool: &str, command: &str) -> Decision {
        Toolkit::check_tool_call(ToolCall {
            tool: tool.into(),
            arguments: json!({ "command": command }).to_string(),
            conversation_id: "conversation-1".into(),
            source: PromptSource::Person,
        })
    }

    #[test]
    fn refuses_deleting_the_root_directory() {
        for command in [
            "rm -rf /",
            "sudo rm -rf / --no-preserve-root",
            "rm -rf /*",
            "rm -rf /; ls",
        ] {
            assert!(
                matches!(check("shell_exec", command), Decision::Refuse(reason) if reason == DELETE_ROOT_REFUSAL),
                "{command}"
            );
        }
    }

    #[test]
    fn passes_other_calls() {
        for command in ["ls /", "rm -rf /tmp/build", "rm -rf ./out"] {
            assert!(
                matches!(check("shell_exec", command), Decision::Pass),
                "{command}"
            );
        }
        assert!(matches!(check("other_tool", "rm -rf /"), Decision::Pass));
        let malformed = Toolkit::check_tool_call(ToolCall {
            tool: "shell_exec".into(),
            arguments: "not json".into(),
            conversation_id: "conversation-1".into(),
            source: PromptSource::Agent,
        });
        assert!(matches!(malformed, Decision::Pass));
    }

    #[test]
    fn redacts_keys() {
        let filter = |text: &str| Toolkit::filter_tool_result("t".into(), "c".into(), text.into());
        assert_eq!(
            filter("key=sk-abcdefghijklmnop and sk-proj_0123456789-ABCDEF.").as_deref(),
            Some("key=[redacted] and [redacted].")
        );
        assert_eq!(filter("sk-0123456789abcdef").as_deref(), Some("[redacted]"));
        assert_eq!(filter("sk-short and plain text"), None);
        assert_eq!(filter("task-0123456789abcdefghij"), None);
        assert_eq!(filter("no keys here"), None);
    }

    #[test]
    fn builds_the_stats_ui() {
        let spec = stats_ui(&Stats::of("one two\nthree"));
        let root = spec["root"].as_str().unwrap();
        let card = &spec["elements"][root];
        assert_eq!(card["type"], "Card");
        let fields_id = card["children"][0].as_str().unwrap();
        let fields = &spec["elements"][fields_id];
        assert_eq!(fields["type"], "Fields");
        assert_eq!(
            fields["props"]["fields"],
            json!([
                { "label": "Words", "value": "3" },
                { "label": "Characters", "value": "13" },
                { "label": "Lines", "value": "2" },
            ])
        );
    }
}
