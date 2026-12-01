//! A Prism chat request as a Chat Completions request body.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use prism_extension::llm::{
    ChatRequest, File, Message, Part, ReasoningEffort, ResponseFormat, Role, ToolChoice,
};
use prism_extension::{Error, ErrorCode};
use serde_json::{Value, json};

pub fn body(chat: &ChatRequest) -> Result<Value, Error> {
    let mut body = json!({
        "model": chat.model,
        "messages": chat.messages.iter().flat_map(messages).collect::<Vec<_>>(),
        "stream": true,
        "stream_options": { "include_usage": true },
    });
    if !chat.tools.is_empty() {
        let tools = chat.tools.iter().map(|tool| {
            Ok(json!({
                "type": "function",
                "function": {
                    "name": tool.name,
                    "description": tool.description,
                    "parameters": parse_json(&tool.parameters)?,
                },
            }))
        });
        body["tools"] = tools.collect::<Result<_, Error>>()?;
        body["tool_choice"] = match &chat.tool_choice {
            ToolChoice::Auto => json!("auto"),
            ToolChoice::None => json!("none"),
            ToolChoice::Required => json!("required"),
            ToolChoice::Named(name) => json!({ "type": "function", "function": { "name": name } }),
        };
    }
    if let ResponseFormat::Json(format) = &chat.response_format {
        body["response_format"] = match &format.schema {
            Some(schema) => json!({
                "type": "json_schema",
                "json_schema": {
                    "name": format.name.as_deref().unwrap_or("response"),
                    "description": format.description,
                    "schema": parse_json(schema)?,
                },
            }),
            None => json!({ "type": "json_object" }),
        };
    }
    if let Some(max_tokens) = chat.max_output_tokens {
        body["max_completion_tokens"] = json!(max_tokens);
    }
    if let Some(temperature) = chat.temperature {
        body["temperature"] = json!(temperature);
    }
    if let Some(top_p) = chat.top_p {
        body["top_p"] = json!(top_p);
    }
    if !chat.stop_sequences.is_empty() {
        body["stop"] = json!(chat.stop_sequences);
    }
    if let Some(effort) = chat.reasoning.and_then(effort) {
        body["reasoning_effort"] = json!(effort);
    }
    Ok(body)
}

/// One Prism message as Chat Completions messages: each tool result is a
/// `tool` message of its own.
fn messages(message: &Message) -> Vec<Value> {
    let mut out = Vec::new();
    let mut texts = Vec::new();
    let mut files = Vec::new();
    let mut tool_calls = Vec::new();
    for part in &message.parts {
        match part {
            Part::Text(text) => texts.push(text.as_str()),
            Part::File(file) => files.push(file_part(file)),
            Part::Reasoning(_) => {}
            Part::ToolCall(call) => tool_calls.push(json!({
                "id": call.id,
                "type": "function",
                "function": { "name": call.name, "arguments": call.arguments },
            })),
            Part::ToolResult(result) => out.push(json!({
                "role": "tool",
                "tool_call_id": result.call_id,
                "content": result.output,
            })),
        }
    }
    if texts.is_empty() && files.is_empty() && tool_calls.is_empty() {
        return out;
    }
    let text = texts.join("\n");
    let content = if !files.is_empty() {
        let text_part = (!text.is_empty()).then(|| json!({ "type": "text", "text": text }));
        Value::Array(text_part.into_iter().chain(files).collect())
    } else if text.is_empty() {
        Value::Null
    } else {
        json!(text)
    };
    let mut entry = json!({ "role": role(message.role), "content": content });
    if !tool_calls.is_empty() {
        entry["tool_calls"] = json!(tool_calls);
    }
    out.push(entry);
    out
}

fn file_part(file: &File) -> Value {
    let url = format!(
        "data:{};base64,{}",
        file.media_type,
        STANDARD.encode(&file.data)
    );
    if file.media_type.starts_with("image/") {
        return json!({ "type": "image_url", "image_url": { "url": url } });
    }
    json!({ "type": "file", "file": { "filename": "attachment", "file_data": url } })
}

fn role(role: Role) -> &'static str {
    match role {
        Role::System => "system",
        Role::User => "user",
        Role::Assistant => "assistant",
        Role::Tool => "tool",
    }
}

fn effort(effort: ReasoningEffort) -> Option<&'static str> {
    match effort {
        ReasoningEffort::None => None,
        ReasoningEffort::Minimal => Some("minimal"),
        ReasoningEffort::Low => Some("low"),
        ReasoningEffort::Medium => Some("medium"),
        ReasoningEffort::High => Some("high"),
    }
}

fn parse_json(text: &str) -> Result<Value, Error> {
    serde_json::from_str(text).map_err(|error| {
        Error::new(
            ErrorCode::InvalidInput,
            format!("invalid JSON schema: {error}"),
        )
    })
}
