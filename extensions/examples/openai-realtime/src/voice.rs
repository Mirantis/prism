//! A voice session: Prism's audio in, the model's speech and function calls
//! out.

use prism_extension::realtime::{
    Function, FunctionCall, Usage, VoiceConfig, VoiceEvent, VoiceHandler, VoiceInput,
};
use prism_extension::websocket::Connection;
use prism_extension::{Error, ErrorCode};
use serde_json::{Value, json};

use crate::audio::{self, Rate};
use crate::server;

pub struct Voice {
    connection: Connection,
    rate: Rate,
    /// The API answers one response at a time and refuses a second `response.create`.
    response_active: bool,
    /// A response asked for while one was active, sent after its `response.done`.
    response_wanted: bool,
}

pub fn open(config: VoiceConfig) -> Result<Voice, Error> {
    let rate = Rate::new(config.sample_rate)?;
    let connection = server::connect(&format!("model={}", config.model))?;
    connection.send_json(&json!({
        "type": "session.update",
        "session": {
            "type": "realtime",
            "instructions": config.instructions,
            "audio": {
                "input": {
                    "format": audio::format(),
                    "turn_detection": { "type": "server_vad" },
                    "transcription": null,
                },
                "output": { "format": audio::format(), "voice": config.voice },
            },
            "tools": tools(&config.functions)?,
        },
    }))?;
    if let Some(context) = config.opening_context {
        connection.send_json(&user_text(&context))?;
    }
    Ok(Voice {
        connection,
        rate,
        response_active: false,
        response_wanted: false,
    })
}

impl Voice {
    fn request_response(&mut self) -> Result<(), Error> {
        if self.response_active {
            self.response_wanted = true;
            return Ok(());
        }
        self.response_active = true;
        self.connection
            .send_json(&json!({ "type": "response.create" }))
    }
}

impl VoiceHandler for Voice {
    fn send(&mut self, input: VoiceInput) -> Result<(), Error> {
        match input {
            VoiceInput::Audio(pcm) => self.connection.send_json(&audio::append(self.rate, pcm)),
            VoiceInput::FunctionResult(result) => {
                self.connection.send_json(&json!({
                    "type": "conversation.item.create",
                    "item": {
                        "type": "function_call_output",
                        "call_id": result.call_id,
                        "output": result.output,
                    },
                }))?;
                self.request_response()
            }
            VoiceInput::Note(text) => self.connection.send_json(&user_text(&text)),
            VoiceInput::Respond => self.request_response(),
            VoiceInput::Interrupt => self
                .connection
                .send_json(&json!({ "type": "response.cancel" })),
            VoiceInput::Functions(functions) => self.connection.send_json(&json!({
                "type": "session.update",
                "session": { "type": "realtime", "tools": tools(&functions)? },
            })),
        }
    }

    fn next(&mut self, timeout_ms: u32) -> Result<Option<VoiceEvent>, Error> {
        let Some(event) = server::receive(&self.connection, timeout_ms)? else {
            return Ok(None);
        };
        match event["type"].as_str().unwrap_or_default() {
            // Server VAD starts responses of its own.
            "response.created" => self.response_active = true,
            "response.done" => {
                self.response_active = false;
                if std::mem::take(&mut self.response_wanted) {
                    self.request_response()?;
                }
            }
            "error" if event["error"]["code"] == "conversation_already_has_active_response" => {
                self.response_active = true;
                self.response_wanted = true;
                return Ok(None);
            }
            _ => {}
        }
        voice_event(&event, self.rate)
    }
}

/// One server event as a Prism event. None for an event Prism does not use.
fn voice_event(event: &Value, rate: Rate) -> Result<Option<VoiceEvent>, Error> {
    let event_type = event["type"].as_str().unwrap_or_default();
    Ok(Some(match event_type {
        "response.output_audio.delta" | "response.audio.delta" => VoiceEvent::Audio(audio::decode(
            rate,
            event["delta"].as_str().unwrap_or_default(),
        )?),
        "response.function_call_arguments.done" => VoiceEvent::FunctionCall(FunctionCall {
            call_id: text(&event["call_id"]),
            name: text(&event["name"]),
            arguments: text(&event["arguments"]),
        }),
        "input_audio_buffer.speech_started" => VoiceEvent::SpeechStarted,
        "response.done" => VoiceEvent::ResponseDone(usage(&event["response"]["usage"])),
        // An interrupt can arrive after the answer ended; nothing is left to stop.
        "error" if event["error"]["code"] == "response_cancel_not_active" => return Ok(None),
        "error" => return Err(server::error(event)),
        _ => return Ok(None),
    }))
}

fn usage(usage: &Value) -> Usage {
    let count = |value: &Value| value.as_u64().unwrap_or(0) as u32;
    let input = &usage["input_token_details"];
    let output = &usage["output_token_details"];
    Usage {
        input_text_tokens: count(&input["text_tokens"]),
        input_audio_tokens: count(&input["audio_tokens"]),
        cached_text_tokens: count(&input["cached_tokens_details"]["text_tokens"]),
        cached_audio_tokens: count(&input["cached_tokens_details"]["audio_tokens"]),
        output_text_tokens: count(&output["text_tokens"]),
        output_audio_tokens: count(&output["audio_tokens"]),
    }
}

fn tools(functions: &[Function]) -> Result<Vec<Value>, Error> {
    functions
        .iter()
        .map(|function| {
            let parameters: Value =
                serde_json::from_str(&function.parameters).map_err(|error| {
                    Error::new(
                        ErrorCode::InvalidInput,
                        format!("invalid JSON schema: {error}"),
                    )
                })?;
            Ok(json!({
                "type": "function",
                "name": function.name,
                "description": function.description,
                "parameters": parameters,
            }))
        })
        .collect()
}

/// A user message that the model reads without answering it.
fn user_text(text: &str) -> Value {
    json!({
        "type": "conversation.item.create",
        "item": {
            "type": "message",
            "role": "user",
            "content": [{ "type": "input_text", "text": text }],
        },
    })
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(json: &str) -> Result<Option<VoiceEvent>, Error> {
        voice_event(&serde_json::from_str(json).unwrap(), Rate::Double)
    }

    #[test]
    fn maps_audio_calls_and_speech() {
        // "AQA=" is the one sample 1, which 48 kHz plays twice.
        assert_eq!(
            format!(
                "{:?}",
                event(r#"{"type":"response.output_audio.delta","delta":"AQA="}"#)
            ),
            format!(
                "{:?}",
                Ok::<_, Error>(Some(VoiceEvent::Audio(vec![1, 0, 1, 0])))
            ),
        );
        assert_eq!(
            format!(
                "{:?}",
                event(
                    r#"{"type":"response.function_call_arguments.done","call_id":"c1","name":"lookup","arguments":"{}"}"#
                )
            ),
            format!(
                "{:?}",
                Ok::<_, Error>(Some(VoiceEvent::FunctionCall(FunctionCall {
                    call_id: "c1".into(),
                    name: "lookup".into(),
                    arguments: "{}".into(),
                })))
            ),
        );
        assert!(matches!(
            event(r#"{"type":"input_audio_buffer.speech_started"}"#),
            Ok(Some(VoiceEvent::SpeechStarted))
        ));
        assert!(matches!(event(r#"{"type":"session.updated"}"#), Ok(None)));
    }

    #[test]
    fn maps_usage() {
        let done = r#"{"type":"response.done","response":{"usage":{
            "input_token_details":{"text_tokens":10,"audio_tokens":20,
                "cached_tokens_details":{"text_tokens":3,"audio_tokens":4}},
            "output_token_details":{"text_tokens":5,"audio_tokens":6}}}}"#;
        assert_eq!(
            format!("{:?}", event(done)),
            format!(
                "{:?}",
                Ok::<_, Error>(Some(VoiceEvent::ResponseDone(Usage {
                    input_text_tokens: 10,
                    input_audio_tokens: 20,
                    cached_text_tokens: 3,
                    cached_audio_tokens: 4,
                    output_text_tokens: 5,
                    output_audio_tokens: 6,
                })))
            ),
        );
    }

    #[test]
    fn reports_errors() {
        let error = event(r#"{"type":"error","error":{"code":"x","message":"Bad request"}}"#);
        assert!(matches!(error, Err(Error { message, .. }) if message == "Bad request"));
        let late_cancel =
            r#"{"type":"error","error":{"code":"response_cancel_not_active","message":"none"}}"#;
        assert!(matches!(event(late_cancel), Ok(None)));
    }
}
