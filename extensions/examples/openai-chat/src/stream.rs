//! A Chat Completions event stream as Prism chat events.

use std::collections::{BTreeMap, VecDeque};

use prism_extension::llm::{ChatEvent, Finish, FinishReason, ToolCall, Usage};
use prism_extension::{Error, ErrorCode};
use serde_json::Value;

pub struct Completion<E> {
    events: E,
    pending: VecDeque<ChatEvent>,
    /// Tool calls arrive in pieces, keyed by their index.
    tool_calls: BTreeMap<u64, ToolCall>,
    finish_reason: FinishReason,
    usage: Usage,
    done: bool,
}

impl<E: Iterator<Item = Result<String, Error>>> Completion<E> {
    pub fn new(events: E) -> Self {
        Self {
            events,
            pending: VecDeque::new(),
            tool_calls: BTreeMap::new(),
            finish_reason: FinishReason::Other,
            usage: Usage {
                input_tokens: 0,
                output_tokens: 0,
                cache_read_tokens: 0,
                cache_write_tokens: 0,
                reasoning_tokens: 0,
            },
            done: false,
        }
    }

    fn read(&mut self, data: &str) -> Result<(), Error> {
        let chunk: Value = serde_json::from_str(data).map_err(|error| {
            Error::new(
                ErrorCode::Internal,
                format!("invalid stream event: {error}"),
            )
        })?;
        if let Some(error) = chunk.get("error") {
            let message = error["message"].as_str().unwrap_or(data);
            return Err(Error::new(ErrorCode::Internal, message));
        }
        if let Some(usage) = chunk.get("usage").filter(|usage| usage.is_object()) {
            self.usage = parse_usage(usage);
        }
        let Some(choice) = chunk["choices"].get(0) else {
            return Ok(());
        };
        let delta = &choice["delta"];
        let reasoning = delta["reasoning_content"]
            .as_str()
            .or(delta["reasoning"].as_str());
        if let Some(text) = reasoning.filter(|text| !text.is_empty()) {
            self.pending
                .push_back(ChatEvent::ReasoningDelta(text.into()));
        }
        if let Some(text) = delta["content"].as_str().filter(|text| !text.is_empty()) {
            self.pending.push_back(ChatEvent::TextDelta(text.into()));
        }
        for piece in delta["tool_calls"].as_array().into_iter().flatten() {
            let call = self
                .tool_calls
                .entry(piece["index"].as_u64().unwrap_or(0))
                .or_insert_with(|| ToolCall {
                    id: String::new(),
                    name: String::new(),
                    arguments: String::new(),
                });
            if let Some(id) = piece["id"].as_str() {
                call.id = id.into();
            }
            if let Some(name) = piece["function"]["name"].as_str() {
                call.name = name.into();
            }
            if let Some(arguments) = piece["function"]["arguments"].as_str() {
                call.arguments.push_str(arguments);
            }
        }
        if let Some(reason) = choice["finish_reason"].as_str() {
            self.finish_reason = finish_reason(reason);
        }
        Ok(())
    }

    /// Queues the tool calls, now complete, and the `finish` event.
    fn finish(&mut self) {
        for (_, mut call) in std::mem::take(&mut self.tool_calls) {
            if call.arguments.is_empty() {
                call.arguments = "{}".into();
            }
            self.pending.push_back(ChatEvent::ToolCall(call));
        }
        self.pending.push_back(ChatEvent::Finish(Finish {
            reason: self.finish_reason,
            usage: self.usage,
        }));
        self.done = true;
    }
}

impl<E: Iterator<Item = Result<String, Error>>> Iterator for Completion<E> {
    type Item = Result<ChatEvent, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(event) = self.pending.pop_front() {
                return Some(Ok(event));
            }
            if self.done {
                return None;
            }
            let result = match self.events.next() {
                Some(Ok(data)) if data != "[DONE]" => self.read(&data),
                Some(Err(error)) => Err(error),
                _ => {
                    self.finish();
                    Ok(())
                }
            };
            if let Err(error) = result {
                self.done = true;
                return Some(Err(error));
            }
        }
    }
}

fn parse_usage(usage: &Value) -> Usage {
    let count = |value: &Value| value.as_u64().unwrap_or(0) as u32;
    Usage {
        input_tokens: count(&usage["prompt_tokens"]),
        output_tokens: count(&usage["completion_tokens"]),
        cache_read_tokens: count(&usage["prompt_tokens_details"]["cached_tokens"]),
        cache_write_tokens: 0,
        reasoning_tokens: count(&usage["completion_tokens_details"]["reasoning_tokens"]),
    }
}

fn finish_reason(reason: &str) -> FinishReason {
    match reason {
        "stop" => FinishReason::Stop,
        "length" => FinishReason::Length,
        "tool_calls" | "function_call" => FinishReason::ToolCalls,
        "content_filter" => FinishReason::ContentFilter,
        _ => FinishReason::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assembles_a_streamed_reply() {
        let events = [
            r#"{"choices":[{"delta":{"reasoning_content":"Think."}}]}"#,
            r#"{"choices":[{"delta":{"content":"Hi"}}]}"#,
            r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"id":"c1","function":{"name":"echo","arguments":"{\"a\""}}]}}]}"#,
            r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":":1}"}}]},"finish_reason":"tool_calls"}]}"#,
            r#"{"choices":[],"usage":{"prompt_tokens":10,"completion_tokens":5,"prompt_tokens_details":{"cached_tokens":4},"completion_tokens_details":{"reasoning_tokens":2}}}"#,
            "[DONE]",
        ];
        let events = Completion::new(events.into_iter().map(|data| Ok(data.to_string())))
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        let expected = [
            ChatEvent::ReasoningDelta("Think.".into()),
            ChatEvent::TextDelta("Hi".into()),
            ChatEvent::ToolCall(ToolCall {
                id: "c1".into(),
                name: "echo".into(),
                arguments: r#"{"a":1}"#.into(),
            }),
            ChatEvent::Finish(Finish {
                reason: FinishReason::ToolCalls,
                usage: Usage {
                    input_tokens: 10,
                    output_tokens: 5,
                    cache_read_tokens: 4,
                    cache_write_tokens: 0,
                    reasoning_tokens: 2,
                },
            }),
        ];
        assert_eq!(format!("{events:?}"), format!("{expected:?}"));
    }
}
