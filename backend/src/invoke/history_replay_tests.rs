//! A thread's requests, turn by turn: each one starts with the request before it, byte
//! for byte. A step stores what the model read and wrote, and history replays it.

use std::collections::VecDeque;

use async_trait::async_trait;
use serde_json::json;

use super::tests::context;
use super::*;
use crate::ai::{
    LanguageModelV4CallOptions, LanguageModelV4Content, LanguageModelV4FinishReason,
    LanguageModelV4GenerateResult, LanguageModelV4Usage, Tool, ToolResultContentPart,
    ToolResultOutput, execute_fn, generate_text, json_schema, to_model_output_fn, tool,
};
use crate::prompts::context_builder::SteeringMessage;

/// A model that answers from a script and keeps each request's messages as sent.
struct Scripted {
    answers: Mutex<VecDeque<LanguageModelV4GenerateResult>>,
    requests: Mutex<Vec<Vec<String>>>,
}

#[async_trait]
impl LanguageModel for Scripted {
    fn provider(&self) -> &str {
        "scripted"
    }

    fn model_id(&self) -> &str {
        "scripted-model"
    }

    async fn do_generate(
        &self,
        options: LanguageModelV4CallOptions,
    ) -> anyhow::Result<LanguageModelV4GenerateResult> {
        let sent = options
            .prompt
            .iter()
            .map(|message| serde_json::to_string(message).unwrap())
            .collect();
        self.requests.lock().push(sent);
        Ok(self.answers.lock().pop_front().expect("a scripted answer"))
    }
}

fn answer(
    content: Vec<LanguageModelV4Content>,
    finish: FinishReason,
) -> LanguageModelV4GenerateResult {
    LanguageModelV4GenerateResult {
        content,
        finish_reason: LanguageModelV4FinishReason {
            unified: finish,
            raw: None,
        },
        usage: LanguageModelV4Usage::default(),
        provider_metadata: None,
        request: None,
        response: None,
        warnings: vec![],
    }
}

fn text(text: &str) -> LanguageModelV4Content {
    LanguageModelV4Content::Text {
        text: text.into(),
        provider_metadata: None,
    }
}

fn call(id: &str) -> LanguageModelV4Content {
    LanguageModelV4Content::ToolCall {
        tool_call_id: id.into(),
        tool_name: "screenshot".into(),
        input: "{}".into(),
        provider_executed: None,
        dynamic: None,
        provider_metadata: None,
    }
}

/// A tool whose result shows a picture, as the computer tools answer.
fn screenshot_tool() -> Tool {
    tool(Tool {
        input_schema: json_schema(json!({ "type": "object", "properties": {} })),
        execute: Some(execute_fn(|_input: Value, _options| async move {
            Ok(json!("taken"))
        })),
        to_model_output: Some(to_model_output_fn(|_options| async move {
            Ok(ToolResultOutput::Content {
                value: vec![
                    ToolResultContentPart::Text {
                        text: "The dashboard.".into(),
                        provider_options: None,
                    },
                    ToolResultContentPart::ImageData {
                        data: "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==".into(),
                        media_type: "image/png".into(),
                        provider_options: None,
                    },
                ],
            })
        })),
        ..Default::default()
    })
}

/// A thread's rows and the exact messages of the rows that hold them, as the database
/// keeps them.
#[derive(Default)]
struct Thread {
    rows: Vec<Value>,
    stored: HashMap<String, StoredMessages>,
}

impl Thread {
    fn push(&mut self, id: &str, role: &str, content: &str) {
        self.rows.push(json!({
            "id": id, "role": role, "content": content,
            "externalMessageId": null, "internalStep": false,
        }));
    }

    fn history(&self) -> Vec<ModelMessage> {
        let mut context = context(self.rows.clone());
        context.stored_messages = self.stored.clone();
        build_conversation_history(&context, &[], None, false).messages
    }
}

/// One chat turn as `invoke_stream` runs it: history replayed from the rows, then the
/// steps, each stored as a row with what it added. `steer` reaches the turn while its
/// first step runs, so its row is stored before that step's row and the turn reads it
/// before its second request.
async fn run_turn(
    model: &Arc<Scripted>,
    thread: &mut Thread,
    turn: usize,
    prompt: &str,
    steer: Option<&str>,
) {
    thread.push(&format!("u{turn}"), "USER", prompt);
    let steering = steer.map(|text| SteeringMessage {
        id: format!("s{turn}"),
        text: text.into(),
        ..Default::default()
    });

    let mut tools = ToolSet::new();
    tools.insert("screenshot".into(), screenshot_tool());
    let mut options = GenerateTextOptions::new(model.clone());
    options.messages = Some(thread.history());
    options.tools = Some(tools);
    options.stop_when = Some(vec![step_count_is(10)]);
    // What `Turn::prepare_step` keeps: each injection pinned where it went in, and the
    // ones the next step stores.
    let injections: Arc<Mutex<Vec<(usize, ModelMessage)>>> = Arc::default();
    let handed: Arc<Mutex<StepInputs>> = Arc::default();
    let pending = Arc::new(Mutex::new(steering.clone()));
    let (injected, to_store) = (injections.clone(), handed.clone());
    options.prepare_step = Some(Arc::new(move |options: PrepareStepOptions| {
        let mut merged = options.initial_messages;
        merged.extend(options.response_messages);
        if options.step_number == 1
            && let Some(steering) = pending.lock().take()
        {
            let message = to_store.lock().steer(steering);
            injected.lock().push((merged.len(), message));
        }
        for (at, message) in injected.lock().iter().rev() {
            merged.insert(*at, message.clone());
        }
        Box::pin(async move {
            Ok(Some(PrepareStepResult {
                messages: Some(merged),
                ..Default::default()
            }))
        })
    }));
    let steps: Arc<Mutex<Vec<(String, Option<StoredMessages>)>>> = Arc::default();
    let finished = steps.clone();
    options.on_step_finish = Some(Arc::new(move |step: Arc<StepResult>| {
        let stored = handed.lock().finish(Vec::new(), &step);
        finished.lock().push((step.text(), stored));
        Box::pin(async {})
    }));
    generate_text(options).await.unwrap();

    if let Some(steering) = &steering {
        thread.push(&steering.id, "USER", &steering.text);
    }
    for (i, (text, stored)) in std::mem::take(&mut *steps.lock()).into_iter().enumerate() {
        let id = format!("a{turn}-{i}");
        thread.push(&id, "AGENT", &text);
        // The column holds JSON, so the replay reads what a round trip through it gives.
        let stored = serde_json::to_value(stored.expect("every call answered")).unwrap();
        thread
            .stored
            .insert(id, serde_json::from_value(stored).unwrap());
    }
}

#[tokio::test]
async fn each_request_starts_with_the_request_before_it() {
    let model = Arc::new(Scripted {
        answers: Mutex::new(VecDeque::from(vec![
            answer(
                vec![text("Opening it."), call("toolu_01")],
                FinishReason::ToolCalls,
            ),
            answer(vec![text("It shows three alerts.")], FinishReason::Stop),
            answer(vec![call("toolu_02")], FinishReason::ToolCalls),
            answer(
                vec![text("The disk alert is the oldest.")],
                FinishReason::Stop,
            ),
            answer(vec![text("You're welcome.")], FinishReason::Stop),
        ])),
        requests: Mutex::new(Vec::new()),
    });
    let mut thread = Thread::default();

    run_turn(&model, &mut thread, 1, "Open the dashboard.", None).await;
    run_turn(
        &model,
        &mut thread,
        2,
        "Which is the oldest?",
        Some("Skip the test alert."),
    )
    .await;
    run_turn(&model, &mut thread, 3, "Thanks.", None).await;

    let requests = model.requests.lock().clone();
    assert_eq!(requests.len(), 5);
    for (n, pair) in requests.windows(2).enumerate() {
        let (before, after) = (&pair[0], &pair[1]);
        assert!(after.len() > before.len(), "request {} is shorter", n + 1);
        assert_eq!(
            &after[..before.len()],
            &before[..],
            "request {} rewrote history",
            n + 1
        );
    }
    // The picture and the provider's call ids reach every later request.
    let last = requests.last().unwrap().join("\n");
    assert!(last.contains("toolu_01") && last.contains("toolu_02"));
    assert_eq!(last.matches("iVBORw0KGgo").count(), 2);
}

#[test]
fn a_step_with_a_call_and_no_result_stores_nothing() {
    let response = vec![ModelMessage::assistant_parts(vec![
        AssistantContentPart::ToolCall(crate::ai::ToolCallPart {
            tool_call_id: "toolu_03".into(),
            tool_name: "screenshot".into(),
            input: json!({}),
            provider_executed: None,
            provider_options: None,
        }),
    ])];
    assert_eq!(stored_step(Vec::new(), Vec::new(), &response), None);
    assert!(stored_step(Vec::new(), Vec::new(), &[ModelMessage::assistant("Done.")]).is_some());
}

#[test]
fn keeps_the_upload_reference_without_copying_the_attachment_into_history() {
    let response: Vec<ModelMessage> = serde_json::from_value(json!([
        {"role":"assistant","content":[{"type":"tool-call","toolCallId":"c","toolName":"view_file","input":{"attachmentId":"upload-1"}}]},
        {"role":"tool","content":[{"type":"tool-result","toolCallId":"c","toolName":"view_file","output":{"type":"content","value":[
            {"type":"text","text":"[Viewing receipt.png]"},
            {"type":"image-data","mediaType":"image/png","data":"cGljdHVyZQ=="}
        ]}}]}
    ])).unwrap();
    let stored = stored_step(vec![], vec![], &response).unwrap();
    let replay = serde_json::to_string(&stored).unwrap();
    assert!(replay.contains("upload-1") && replay.contains("same attachmentId to reopen"));
    assert!(!replay.contains("[Viewing receipt.png]"));
    assert!(!replay.contains("cGljdHVyZQ=="));
    assert!(
        serde_json::to_string(&response)
            .unwrap()
            .contains("cGljdHVyZQ==")
    );
}
