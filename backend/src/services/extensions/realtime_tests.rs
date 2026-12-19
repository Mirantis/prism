//! The example realtime extension against a local stand-in for the OpenAI Realtime
//! API: a voice session plays the speech, runs a function call and records the spend,
//! and a dictation returns its transcript.

use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use futures::{SinkExt, StreamExt};
use parking_lot::Mutex;
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;

use super::{DataDir, example};
use crate::db::testing::test_db;
use crate::lib::realtime_providers::dictation::{DictationOptions, DictationSignal};
use crate::lib::realtime_providers::realtime_provider::RealtimeProvider;
use crate::lib::realtime_providers::voice_session::{ResponseMode, VoiceSessionOptions};
use crate::services::extensions::extension_service::EXTENSION_SERVICE;
use crate::services::extensions::realtime_adapter::ExtensionRealtimeProvider;
use crate::services::meeting::audio_playback::PlaybackSink;
use crate::services::meeting::realtime_usage::{RealtimePurpose, RealtimeSpend};
use crate::services::voice::realtime_tools::{PreparedTools, ToolRun};

const PROVIDER: &str = "openai-realtime-extension";

/// Answers like the Realtime API: speech and a function call for the first audio, the
/// end of the response once the function's result arrives, and a transcript for a
/// committed dictation. Every event the client sends is kept.
async fn serve_realtime_stand_in(received: Arc<Mutex<Vec<Value>>>) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let received = received.clone();
            tokio::spawn(async move {
                let Ok(mut ws) = tokio_tungstenite::accept_async(stream).await else {
                    return;
                };
                let mut answered_audio = false;
                while let Some(Ok(Message::Text(text))) = ws.next().await {
                    let event: Value = serde_json::from_str(&text).unwrap();
                    received.lock().push(event.clone());
                    let replies = match event["type"].as_str().unwrap_or_default() {
                        "input_audio_buffer.append" if !answered_audio => {
                            answered_audio = true;
                            vec![
                                json!({ "type": "response.output_audio.delta", "delta": "AAABAAIAAwA=" }),
                                json!({ "type": "response.function_call_arguments.done", "call_id": "c1", "name": "lookup", "arguments": "{\"q\":1}" }),
                            ]
                        }
                        "conversation.item.create"
                            if event["item"]["type"] == "function_call_output" =>
                        {
                            vec![json!({ "type": "response.done", "response": { "usage": {
                                "input_token_details": { "text_tokens": 10, "audio_tokens": 20, "cached_tokens_details": { "text_tokens": 0, "audio_tokens": 0 } },
                                "output_token_details": { "text_tokens": 3, "audio_tokens": 7 },
                            } } })]
                        }
                        "input_audio_buffer.commit" => vec![
                            json!({ "type": "conversation.item.input_audio_transcription.delta", "delta": "Hel" }),
                            json!({ "type": "conversation.item.input_audio_transcription.completed", "transcript": "Hello" }),
                        ],
                        _ => vec![],
                    };
                    for reply in replies {
                        ws.send(Message::text(reply.to_string())).await.unwrap();
                    }
                }
            });
        }
    });
    format!("ws://{address}/v1/realtime")
}

#[derive(Default)]
struct Sink {
    written: Mutex<usize>,
}

impl PlaybackSink for Sink {
    fn write(&self, chunk: Bytes) -> anyhow::Result<()> {
        *self.written.lock() += chunk.len();
        Ok(())
    }
}

#[derive(Default)]
struct Signal {
    events: Mutex<Vec<String>>,
}

impl DictationSignal for Signal {
    fn ready(&self) {
        self.events.lock().push("ready".into());
    }
    fn delta(&self, text: &str) {
        self.events.lock().push(format!("delta:{text}"));
    }
    fn result(&self, text: &str) {
        self.events.lock().push(format!("result:{text}"));
    }
    fn error(&self, message: &str) {
        self.events.lock().push(format!("error:{message}"));
    }
}

/// Polls `check` for up to five seconds.
async fn eventually(check: impl Fn() -> bool) -> bool {
    for _ in 0..250 {
        if check() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    false
}

async fn install_realtime_example(received: Arc<Mutex<Vec<Value>>>) {
    let base_url = serve_realtime_stand_in(received).await;
    // SAFETY: the tests that touch the environment run serially.
    unsafe {
        std::env::set_var("OPENAI_COMPATIBLE_REALTIME_URL", &base_url);
        std::env::set_var("OPENAI_API_KEY", "test-key");
    }
    EXTENSION_SERVICE
        .install(example("openai_realtime"))
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
#[serial_test::serial]
async fn an_extension_voice_session_plays_speech_and_runs_a_function() {
    let _db = test_db();
    let _data = DataDir::new();
    let received = Arc::new(Mutex::new(Vec::new()));
    install_realtime_example(received.clone()).await;

    let provider = ExtensionRealtimeProvider::new(PROVIDER);
    assert!(provider.is_configured());
    assert_eq!(provider.name_voices().default, "marin");

    let calls = Arc::new(Mutex::new(Vec::<(String, String)>::new()));
    let finished = Arc::new(Mutex::new(0));
    let sink = Arc::new(Sink::default());
    let tools = {
        let calls = calls.clone();
        PreparedTools {
            declarations: Arc::new(|| Arc::new(Vec::new())),
            count: 0,
            execute: Arc::new(move |name, arguments, _channel, _abort| {
                calls.lock().push((name, arguments));
                Box::pin(async { ToolRun::succeeded("42".to_string()) })
            }),
            catalog: None,
        }
    };
    let options = VoiceSessionOptions {
        on_response_finished: Some({
            let finished = finished.clone();
            Arc::new(move || {
                let finished = finished.clone();
                Box::new(move || *finished.lock() += 1) as Box<dyn FnOnce() + Send>
            })
        }),
        instructions: "Be brief.".into(),
        opening_context: None,
        tools,
        sink: sink.clone(),
        sample_rate: 24_000,
        response_mode: ResponseMode::Open,
        agent_name: "Ada".into(),
        voice: None,
        spend: RealtimeSpend::new(RealtimePurpose::VoiceChat, None),
        on_session_lost: None,
        transcript: None,
        client_delegation: None,
    };
    let session = provider.open_voice(options).unwrap();
    session.start().await.unwrap();
    session.push_audio(&[0u8; 480]);

    assert!(
        eventually(|| session.statistics().responses == 1).await,
        "the response finished"
    );
    assert_eq!(
        calls.lock().clone(),
        [("lookup".to_string(), "{\"q\":1}".to_string())]
    );
    assert!(
        eventually(|| *sink.written.lock() > 0).await,
        "the speech was played"
    );
    assert_eq!(session.statistics().tool_calls, 1);
    let sent = received.lock().clone();
    assert_eq!(sent[0]["type"], "session.update");
    assert!(
        sent.iter()
            .any(|e| e["item"]["type"] == "function_call_output" && e["item"]["output"] == "42"),
        "the function's result reached the API"
    );
    // The response called a tool, and its result goes to the next response.
    assert_eq!(*finished.lock(), 0);

    session.stop();
    EXTENSION_SERVICE
        .uninstall("openai-realtime")
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
#[serial_test::serial]
async fn an_extension_dictation_commits_itself_at_the_audio_cap() {
    let _db = test_db();
    let _data = DataDir::new();
    install_realtime_example(Arc::new(Mutex::new(Vec::new()))).await;

    let signal = Arc::new(Signal::default());
    let dictation = ExtensionRealtimeProvider::new(PROVIDER).open_dictation(DictationOptions {
        user_id: "user-1".into(),
        signal: signal.clone(),
        on_end: None,
        max_audio_ms: Some(10),
        connect_timeout_ms: None,
        result_timeout_ms: None,
    });
    assert!(dictation.start().await);
    dictation.push_audio(&[0u8; 480]);

    assert!(
        eventually(|| signal
            .events
            .lock()
            .iter()
            .any(|e| e.starts_with("result:")))
        .await,
        "the cap committed the recording"
    );

    EXTENSION_SERVICE
        .uninstall("openai-realtime")
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
#[serial_test::serial]
async fn an_extension_dictation_returns_its_transcript() {
    let _db = test_db();
    let _data = DataDir::new();
    install_realtime_example(Arc::new(Mutex::new(Vec::new()))).await;

    let signal = Arc::new(Signal::default());
    let dictation = ExtensionRealtimeProvider::new(PROVIDER).open_dictation(DictationOptions {
        user_id: "user-1".into(),
        signal: signal.clone(),
        on_end: None,
        max_audio_ms: None,
        connect_timeout_ms: None,
        result_timeout_ms: None,
    });
    assert!(dictation.start().await);
    dictation.push_audio(&[0u8; 480]);
    dictation.commit();

    assert!(
        eventually(|| signal
            .events
            .lock()
            .iter()
            .any(|e| e.starts_with("result:")))
        .await,
        "the transcript arrived"
    );
    assert_eq!(
        signal.events.lock().clone(),
        ["ready", "delta:Hel", "result:Hello"]
    );

    EXTENSION_SERVICE
        .uninstall("openai-realtime")
        .await
        .unwrap();
}
