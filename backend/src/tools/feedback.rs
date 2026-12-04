//! `send_feedback`: the agent sends the Prism team what the person wants them to
//! know, once the person has read the text and agreed to send it. Chat only,
//! since a person is there to agree.
//!
//! The feedback goes out as the `feedback sent` product event. Its `feedback.text`
//! attribute is the person's own words, the one event that holds free text: the
//! person approved that exact text for the Prism team to read. The tool is
//! offered only while product telemetry goes to the Prism team's collector, so
//! the text never lands in an operator's own collector under the team's name.

use indexmap::IndexMap;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::ai::{Tool, ToolSet, execute_fn, tool, zod_schema};
use crate::lib::telemetry::{agent_props, track_event_and_flush};

const SEND_FEEDBACK_TOOL_NAME: &str = "send_feedback";
const SEND_FEEDBACK_DESCRIPTION: &str = "Send feedback to the Prism team: a feature the person wants, something that does not work as they expected, or another comment about Prism. It also takes feedback on the Prism Extension API, such as an extension point or a call that an extension needs. Offer it when the person says something is missing or does not work, or when they ask to send feedback. Before you call it, write the exact text you will send in your reply and ask in words whether to send it; call it only after they agree. Leave out secrets such as passwords and codes, personal data such as names and email addresses, and customer names or data. The team reads it but does not reply in this conversation.";

/// The longest feedback text, in UTF-16 code units as the schema counts them.
const FEEDBACK_TEXT_LIMIT: usize = 4000;

const NOT_SENT: &str = "Not sent: the feedback did not reach the Prism team. Tell the person it was not sent, and offer to try again later.";

#[derive(Debug, Deserialize)]
struct SendFeedbackInput {
    kind: String,
    text: String,
}

fn send_feedback_input_schema() -> Value {
    json!({
        "$schema": "http://json-schema.org/draft-07/schema#",
        "type": "object",
        "properties": {
            "kind": {
                "type": "string",
                "enum": ["feedback", "feature_request", "problem"],
                "description": "feature_request for something Prism cannot do yet, problem for something that does not work as expected, feedback for anything else."
            },
            "text": {
                "type": "string",
                "minLength": 1,
                "maxLength": FEEDBACK_TEXT_LIMIT,
                "description": "The feedback as the person agreed to send it, in their words. Include what they tried and what happened."
            },
            "personAgreed": {
                "type": "boolean",
                "const": true,
                "description": "true: the person read this text and agreed to send it to the Prism team."
            }
        },
        "required": ["kind", "text", "personAgreed"],
        "additionalProperties": false
    })
}

/// Empty when `offered` is false: the operator turned the tool off, or product
/// telemetry has no collector to send to.
pub(crate) fn get_feedback_tools(user_id: &str, offered: bool) -> ToolSet {
    let mut tools = ToolSet::new();
    if !offered {
        return tools;
    }
    let user_id = user_id.to_string();
    tools.insert(
        SEND_FEEDBACK_TOOL_NAME.to_string(),
        tool(Tool {
            description: Some(SEND_FEEDBACK_DESCRIPTION.to_string()),
            input_schema: zod_schema(send_feedback_input_schema()),
            execute: Some(execute_fn(move |input, _| {
                let user_id = user_id.clone();
                async move {
                    let SendFeedbackInput { kind, text } = serde_json::from_value(input)?;
                    Ok(send_feedback(&user_id, kind, text.trim()).await)
                }
            })),
            ..Default::default()
        }),
    );
    tools
}

/// Answers "Not sent" when the event did not reach the collector: telemetry is
/// off, the export failed, or the collector answered that it rejected the record.
/// So the agent never tells the person their feedback went out when it did not.
async fn send_feedback(user_id: &str, kind: String, text: &str) -> Value {
    if text.is_empty() {
        return json!({ "success": false, "error": "Not sent: the text is empty. Ask the person what they want to tell the Prism team." });
    }
    let mut props: IndexMap<String, String> = agent_props();
    props.insert("feedback.kind".to_string(), kind);
    props.insert("feedback.text".to_string(), text.to_string());
    if !track_event_and_flush("feedback sent", Some(user_id), Some(props)).await {
        return json!({ "success": false, "error": NOT_SENT });
    }
    json!({ "success": true, "message": "Sent. Tell the person their feedback went to the Prism team." })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn schema() -> crate::ai::Schema {
        get_feedback_tools("user", true)[SEND_FEEDBACK_TOOL_NAME]
            .input_schema
            .clone()
    }

    #[test]
    fn is_not_offered_when_turned_off() {
        assert!(get_feedback_tools("user", false).is_empty());
    }

    #[test]
    fn refuses_a_call_the_person_did_not_agree_to() {
        let input =
            json!({ "kind": "problem", "text": "The export fails.", "personAgreed": false });
        assert!(schema().validate(&input).is_err());
        let input = json!({ "kind": "problem", "text": "The export fails." });
        assert!(schema().validate(&input).is_err());
    }

    #[test]
    fn refuses_text_over_the_limit() {
        let input = json!({ "kind": "feature_request", "text": "x".repeat(FEEDBACK_TEXT_LIMIT + 1), "personAgreed": true });
        assert!(schema().validate(&input).is_err());
        let input = json!({ "kind": "problem", "text": "x".repeat(FEEDBACK_TEXT_LIMIT), "personAgreed": true });
        assert!(schema().validate(&input).is_ok());
    }

    #[tokio::test]
    async fn reports_not_sent_while_telemetry_is_off() {
        // The test configuration has no endpoint, so telemetry is off and the
        // event is dropped.
        let result = send_feedback("user", "problem".to_string(), "The export fails.").await;
        assert_eq!(result["success"], false);
        assert!(result["error"].as_str().unwrap().starts_with("Not sent"));
    }

    #[tokio::test]
    async fn reports_not_sent_for_blank_text() {
        let result = send_feedback("user", "problem".to_string(), "").await;
        assert_eq!(result["success"], false);
    }
}
