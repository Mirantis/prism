//! A dictation: the user's audio in, its transcript out.

use prism_extension::Error;
use prism_extension::realtime::{
    DictationConfig, DictationEvent, DictationHandler, DictationInput, DictationResult, Usage,
};
use prism_extension::websocket::Connection;
use serde_json::{Value, json};

use crate::audio::{self, Rate};
use crate::server;

const TRANSCRIPTION_MODEL: &str = "gpt-4o-transcribe";

pub struct Dictation {
    connection: Connection,
    rate: Rate,
}

pub fn open(config: DictationConfig) -> Result<Dictation, Error> {
    let rate = Rate::new(config.sample_rate)?;
    let connection = server::connect("intent=transcription")?;
    connection.send_json(&json!({
        "type": "session.update",
        "session": {
            "type": "transcription",
            "audio": {
                "input": {
                    "format": audio::format(),
                    "transcription": { "model": TRANSCRIPTION_MODEL },
                    "turn_detection": null,
                },
            },
        },
    }))?;
    Ok(Dictation { connection, rate })
}

impl DictationHandler for Dictation {
    fn send(&mut self, input: DictationInput) -> Result<(), Error> {
        let event = match input {
            DictationInput::Audio(pcm) => audio::append(self.rate, pcm),
            DictationInput::Commit => json!({ "type": "input_audio_buffer.commit" }),
        };
        self.connection.send_json(&event)
    }

    fn next(&mut self, timeout_ms: u32) -> Result<Option<DictationEvent>, Error> {
        match server::receive(&self.connection, timeout_ms)? {
            Some(event) => dictation_event(&event),
            None => Ok(None),
        }
    }
}

/// One server event as a Prism event. None for an event Prism does not use.
fn dictation_event(event: &Value) -> Result<Option<DictationEvent>, Error> {
    let text = |field: &str| event[field].as_str().unwrap_or_default().to_string();
    match event["type"].as_str().unwrap_or_default() {
        "conversation.item.input_audio_transcription.delta" => {
            Ok(Some(DictationEvent::Delta(text("delta"))))
        }
        "conversation.item.input_audio_transcription.completed" => {
            Ok(Some(DictationEvent::Result(DictationResult {
                text: text("transcript"),
                usage: usage(&event["usage"]),
            })))
        }
        // The API refuses to commit a recording too short to hold speech.
        "error" if event["error"]["code"] == "input_audio_buffer_commit_empty" => {
            Ok(Some(DictationEvent::Result(DictationResult {
                text: String::new(),
                usage: None,
            })))
        }
        "error" => Err(server::error(event)),
        _ => Ok(None),
    }
}

/// A transcription's token counts, which the API reports as `tokens` usage.
fn usage(usage: &Value) -> Option<Usage> {
    if usage["type"] != "tokens" {
        return None;
    }
    let count = |value: &Value| value.as_u64().unwrap_or(0) as u32;
    let input = &usage["input_token_details"];
    Some(Usage {
        input_text_tokens: count(&input["text_tokens"]),
        input_audio_tokens: count(&input["audio_tokens"]),
        cached_text_tokens: 0,
        cached_audio_tokens: 0,
        output_text_tokens: count(&usage["output_tokens"]),
        output_audio_tokens: 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(json: &str) -> String {
        format!(
            "{:?}",
            dictation_event(&serde_json::from_str(json).unwrap())
        )
    }

    #[test]
    fn maps_transcription_events() {
        let delta = r#"{"type":"conversation.item.input_audio_transcription.delta","delta":"Hel"}"#;
        assert_eq!(
            event(delta),
            format!(
                "{:?}",
                Ok::<_, Error>(Some(DictationEvent::Delta("Hel".into())))
            )
        );
        let completed = r#"{"type":"conversation.item.input_audio_transcription.completed","transcript":"Hello","usage":{"type":"tokens","total_tokens":28,"input_tokens":20,"input_token_details":{"text_tokens":0,"audio_tokens":20},"output_tokens":8}}"#;
        assert_eq!(
            event(completed),
            format!(
                "{:?}",
                Ok::<_, Error>(Some(DictationEvent::Result(DictationResult {
                    text: "Hello".into(),
                    usage: Some(Usage {
                        input_text_tokens: 0,
                        input_audio_tokens: 20,
                        cached_text_tokens: 0,
                        cached_audio_tokens: 0,
                        output_text_tokens: 8,
                        output_audio_tokens: 0,
                    }),
                })))
            )
        );
        let empty = r#"{"type":"error","error":{"code":"input_audio_buffer_commit_empty","message":"buffer too small"}}"#;
        assert_eq!(
            event(empty),
            format!(
                "{:?}",
                Ok::<_, Error>(Some(DictationEvent::Result(DictationResult {
                    text: String::new(),
                    usage: None,
                })))
            )
        );
    }
}
