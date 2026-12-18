//! Hooks around the agent's work. A new conversation opens with the team's deploy
//! day. A message that holds an API key is refused. A message that ends with
//! `#review` gets a second turn that reviews the answer. A file change under `/etc`
//! is refused. A shell command's exit code follows its result, with the last line of
//! its output when it failed.

use prism_extension::hooks::{PromptDecision, ResultAction, Source, ToolCall, ToolDecision};
use prism_extension::{Extension, Hook, store};
use serde_json::Value;

struct HouseRules;

/// What a new conversation opens with.
const DEPLOY_DAY: &str = "This team deploys to production on Tuesdays only.";

const API_KEY_REFUSAL: &str = "house-rules keeps API keys out of the conversation. Remove the key and send the message again.";

/// A message that ends with it gets a second turn.
const REVIEW_MARK: &str = "#review";

const REVIEW_REQUEST: &str = "The person asked for a review: name one risk in your last answer.";

const ETC_REFUSAL: &str = "house-rules does not let the agent change files under /etc.";

impl Extension for HouseRules {
    fn conversation_start(_conversation_id: String) -> Option<String> {
        Some(DEPLOY_DAY.into())
    }

    fn prompt_submit(conversation_id: String, text: String, _source: Source) -> PromptDecision {
        if has_api_key(&text) {
            return PromptDecision::Refuse(API_KEY_REFUSAL.into());
        }
        if text.trim_end().ends_with(REVIEW_MARK) {
            // A failed write skips the review and nothing else.
            let _ = store::set(&review_key(&conversation_id), b"1");
        }
        PromptDecision::Pass
    }

    fn before_tool(call: ToolCall) -> ToolDecision {
        let Some(profile) = call.profile.filter(|profile| profile.name == "file.modify") else {
            return ToolDecision::Pass;
        };
        let input: Value = serde_json::from_str(&profile.input).unwrap_or_default();
        let touches_etc = input["operations"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|operation| {
                ["path", "from", "to"].iter().any(|field| {
                    operation[field]
                        .as_str()
                        .is_some_and(|path| path.starts_with("/etc/"))
                })
            });
        if touches_etc {
            ToolDecision::Refuse(ETC_REFUSAL.into())
        } else {
            ToolDecision::Pass
        }
    }

    fn after_tool(call: ToolCall, _result: String, _is_error: bool) -> ResultAction {
        let Some(result) = call
            .profile
            .filter(|profile| profile.name == "shell")
            .and_then(|profile| profile.result)
            .and_then(|result| serde_json::from_str::<Value>(&result).ok())
        else {
            return ResultAction::Pass;
        };
        let Some(code) = result["exit_code"].as_i64() else {
            return ResultAction::Pass;
        };
        let last_line = result["output"]
            .as_str()
            .and_then(|output| output.lines().rev().find(|line| !line.trim().is_empty()))
            .filter(|_| code != 0);
        ResultAction::AddContext(match last_line {
            Some(line) => format!("The command exited with code {code}. Its last line: {line}"),
            None => format!("The command exited with code {code}."),
        })
    }

    fn turn_end(conversation_id: String, _source: Source, continuation: bool) -> Option<String> {
        let key = review_key(&conversation_id);
        if continuation || store::get(&key).is_none() {
            return None;
        }
        store::delete(&key);
        Some(REVIEW_REQUEST.into())
    }
}

fn review_key(conversation_id: &str) -> String {
    format!("review:{conversation_id}")
}

/// Whether `text` holds a key in the `sk-` form: the prefix and at least 20
/// letters or digits.
fn has_api_key(text: &str) -> bool {
    text.match_indices("sk-").any(|(at, prefix)| {
        text[at + prefix.len()..]
            .chars()
            .take_while(char::is_ascii_alphanumeric)
            .count()
            >= 20
    })
}

prism_extension::export!(
    HouseRules,
    name = "House rules",
    hooks = [
        Hook::ConversationStart,
        Hook::PromptSubmit,
        Hook::BeforeTool,
        Hook::AfterTool,
        Hook::TurnEnd,
    ],
);

#[cfg(test)]
mod tests {
    use prism_extension::hooks::ToolProfile;

    use super::*;

    fn call(profile: &str, input: &str, result: Option<&str>) -> ToolCall {
        ToolCall {
            call_id: "call-1".into(),
            tool: "tool".into(),
            arguments: "{}".into(),
            conversation_id: "conversation-1".into(),
            source: Source::Person,
            profile: Some(ToolProfile {
                name: profile.into(),
                input: input.into(),
                result: result.map(str::to_string),
            }),
        }
    }

    #[test]
    fn refuses_a_message_with_an_api_key() {
        let decision = HouseRules::prompt_submit(
            "conversation-1".into(),
            "my key is sk-0123456789abcdefghij".into(),
            Source::Person,
        );
        assert!(matches!(decision, PromptDecision::Refuse(_)));
        assert!(!has_api_key("the sk- prefix alone, or sk-short"));
    }

    #[test]
    fn refuses_a_file_change_under_etc_only() {
        let under_etc = r#"{"operations":[{"kind":"write","path":"/etc/hosts"}]}"#;
        let elsewhere = r#"{"operations":[{"kind":"edit","path":"/repo/etc/notes.md"}]}"#;
        assert!(matches!(
            HouseRules::before_tool(call("file.modify", under_etc, None)),
            ToolDecision::Refuse(_)
        ));
        assert!(matches!(
            HouseRules::before_tool(call("file.modify", elsewhere, None)),
            ToolDecision::Pass
        ));
    }

    #[test]
    fn adds_the_exit_code_of_a_shell_command() {
        let result = r#"{"output":"","exit_code":2}"#;
        match HouseRules::after_tool(
            call("shell", r#"{"command":"false"}"#, Some(result)),
            "{}".into(),
            false,
        ) {
            ResultAction::AddContext(context) => {
                assert_eq!(context, "The command exited with code 2.")
            }
            _ => panic!("the exit code is added"),
        }
    }

    #[test]
    fn quotes_the_last_line_of_a_failed_command() {
        let result = r#"{"output":"building\nerror: no such file\n","exit_code":1}"#;
        match HouseRules::after_tool(
            call("shell", r#"{"command":"make"}"#, Some(result)),
            "{}".into(),
            false,
        ) {
            ResultAction::AddContext(context) => assert_eq!(
                context,
                "The command exited with code 1. Its last line: error: no such file"
            ),
            _ => panic!("the last line is added"),
        }
    }
}
