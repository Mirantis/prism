//! Offer a set of the agent's tools to a Realtime session, and run them when it calls.
//!
//! Every voice session needs this, and one session can own more than one set: the agent's
//! own tools, and the tools of the computer it is working on. So this file holds the
//! adapter and nothing about whose tools it adapts. The caller names itself with `label`,
//! which is what the log lines and the tool-call ids say, and supplies the sentence a
//! truncated result carries, since what the model can do with the part it cannot see
//! depends on the call it is in.
//!
//! Running the tools in this process is not a choice: they are in-process closures over
//! service singletons and a single-writer SQLite handle, and a remote executor could not
//! dial into the container anyway.

use std::collections::HashSet;
use std::sync::Arc;

use futures::FutureExt;
use futures::future::BoxFuture;
use parking_lot::Mutex;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::ai::provider::{FileData, ToolResultContentPart, ToolResultOutput};
use crate::ai::{ToModelOutputOptions, Tool, ToolExecutionOptions, ToolSet};
use crate::lib::llm_providers::deferred_tools::{LOAD_TOOLS_NAME, describe_load};
use crate::lib::llm_providers::llm_provider::ToolLoad;
use crate::lib::realtime_providers::voice_session::RealtimeFunctionTool;
use crate::lib::tool_output_limiter::{ToolOutputCaptureOptions, render_and_spill};
use crate::services::computer::agent_computer::ModelChannel;
use crate::types::ToolOutputTruncation;
use crate::{log_debug, log_info, log_warn};

/// Cap on a tool result handed back to the Realtime model.
///
/// Smaller than the chat-path budget (`lib/tool_output_limiter.rs`) on purpose, and
/// for a reason particular to this transport: a tool result stays in the Realtime
/// session's context for the rest of the call, and that context is far smaller than
/// the chat model's window. This model also *speaks* its answer, so a 100 kB
/// `kubectl get` dump only produces a monologue nobody wants.
///
/// It used to be 4,000, which cut a single Jira issue's description in half and beheaded
/// a PR listing — so the agent stated the count it could see as the total. 12,000
/// (~3k tokens) holds a long issue or a few dozen listed items while staying a modest
/// share of the session. The *shape* of the cut is chat's, not this file's: shared
/// head+tail, and a notice that says outright the result is incomplete.
pub const MAX_TOOL_RESULT_CHARS: usize = 12_000;

/// The tools declared now. A `load_tools` call can change the answer, and a caller tells
/// a changed set from the same one by `Arc::ptr_eq`.
pub type DeclarationsFn = Arc<dyn Fn() -> Arc<Vec<RealtimeFunctionTool>> + Send + Sync>;

/// Run one call by name with the model's raw JSON arguments, answering what the model
/// reads. An image the call returns goes to the session on the channel. Never fails: a
/// failure is an error the model can speak.
pub type ExecuteFn = Arc<
    dyn Fn(
            String,
            String,
            Option<Arc<dyn ModelChannel>>,
            CancellationToken,
        ) -> BoxFuture<'static, ToolRun>
        + Send
        + Sync,
>;

/// One call's result: the text the model reads, whether the tool succeeded, and the cut
/// when the text was cut.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ToolRun {
    pub output: String,
    pub success: bool,
    pub truncation: Option<ToolOutputTruncation>,
}

impl ToolRun {
    pub fn succeeded(output: String) -> Self {
        Self {
            output,
            success: true,
            truncation: None,
        }
    }

    /// A failure the model reads as `{"error": message}`.
    pub fn failed(message: impl Into<String>) -> Self {
        Self {
            output: json!({ "error": message.into() }).to_string(),
            success: false,
            truncation: None,
        }
    }
}

/// A tool set a Realtime session can be given, and the way to run what it calls.
#[derive(Clone)]
pub struct PreparedTools {
    /// The tools declared now; a `load_tools` call adds the ones it loads.
    pub declarations: DeclarationsFn,
    pub count: usize,
    pub execute: ExecuteFn,
    /// The `# Tool Catalog` section the instructions end with, when tools are deferred.
    pub catalog: Option<String>,
}

impl PreparedTools {
    /// The tools declared now.
    pub fn declarations(&self) -> Arc<Vec<RealtimeFunctionTool>> {
        (self.declarations)()
    }

    /// Run one call and answer the text for the model. `channel` is the session the
    /// call's images go to; `None` for a session that takes no image. `abort` is the call's
    /// abort signal, given to the tool.
    pub async fn execute(
        &self,
        name: &str,
        arguments_json: &str,
        channel: Option<Arc<dyn ModelChannel>>,
        abort: CancellationToken,
    ) -> ToolRun {
        (self.execute)(name.to_string(), arguments_json.to_string(), channel, abort).await
    }
}

#[derive(Debug, Clone, Default)]
pub struct RealtimeToolsOptions {
    /// Names the owner in the log lines and in the tool-call ids.
    pub label: String,
    /// What a truncated result tells the model to do with the part it cannot see.
    pub truncation_guidance: String,
    /// Tools declared only once a `load_tools` call names them.
    pub deferred: Option<HashSet<String>>,
    pub catalog: Option<String>,
}

/// How a `load_tools` result is rendered for the model.
type RenderLoad = Arc<dyn Fn(ToolLoad) -> String + Send + Sync>;

/// Adapt a set of the agent's tools for the Realtime API.
///
/// A tool with no local implementation is left out rather than declared: offering one
/// produces a call this file cannot answer.
pub fn prepare_realtime_tools(tools: &ToolSet, options: RealtimeToolsOptions) -> PreparedTools {
    let mut usable = ToolSet::new();
    for (name, tool) in tools {
        if tool.execute.is_none() {
            log_debug!("[{}] Skipping non-executable tool {}", options.label, name);
            continue;
        }
        usable.insert(name.clone(), tool.clone());
    }

    let all: Arc<Vec<RealtimeFunctionTool>> = Arc::new(
        usable
            .iter()
            .map(|(name, tool)| RealtimeFunctionTool {
                name: name.clone(),
                description: describe_tool(tool).unwrap_or_else(|| name.clone()),
                // The schema the model is given, for zod-built and plain JSON Schema tools
                // alike.
                parameters: tool.input_schema.json_schema().clone(),
            })
            .collect(),
    );
    let deferred: HashSet<String> = options.deferred.clone().unwrap_or_default();
    let declared = declare(&all, &deferred);
    // The deferred names and the declarations they leave, changed together by a load.
    let state = Arc::new(Mutex::new((deferred, declared)));

    let load: RenderLoad = {
        let state = state.clone();
        let all = all.clone();
        Arc::new(move |result: ToolLoad| {
            let mut state = state.lock();
            let mut added = 0;
            for name in &result.loaded {
                if state.0.remove(name) {
                    added += 1;
                }
            }
            if added > 0 {
                state.1 = declare(&all, &state.0);
            }
            describe_load(&result)
        })
    };

    let declarations: DeclarationsFn = {
        let state = state.clone();
        Arc::new(move || state.lock().1.clone())
    };

    let usable = Arc::new(usable);
    let options = Arc::new(options);
    let execute: ExecuteFn = {
        let state = state.clone();
        let options = options.clone();
        Arc::new(
            move |name: String, arguments_json: String, channel, abort| {
                if state.lock().0.contains(&name) {
                    let refused =
                        ToolRun::failed(format!("Load {name} with {LOAD_TOOLS_NAME} first."));
                    return async move { refused }.boxed();
                }
                let render = (name == LOAD_TOOLS_NAME).then(|| load.clone());
                execute_tool(
                    usable.clone(),
                    name,
                    arguments_json,
                    options.clone(),
                    render,
                    channel,
                    abort,
                )
                .boxed()
            },
        )
    };

    PreparedTools {
        declarations,
        count: all.len(),
        execute,
        catalog: options
            .catalog
            .clone()
            .filter(|catalog| !catalog.is_empty()),
    }
}

/// The declarations of every tool not waiting to be loaded.
fn declare(
    all: &[RealtimeFunctionTool],
    deferred: &HashSet<String>,
) -> Arc<Vec<RealtimeFunctionTool>> {
    Arc::new(
        all.iter()
            .filter(|declaration| !deferred.contains(&declaration.name))
            .cloned()
            .collect(),
    )
}

/// A tool's description as plain text, or `None` when it declares none.
///
/// A description may be a function of the tool's execution context, so a declaration has
/// to resolve it rather than read it. Nothing here gives a tool a context (see
/// `execute_tool`), so it resolves with none.
fn describe_tool(tool: &Tool) -> Option<String> {
    tool.description.clone()
}

/// Run one tool call and render the result as text for the model.
///
/// `success` is whether the tool returned, as a chat turn records it.
///
/// An image the tool's model output holds goes to the session on `channel`, since
/// a function output is text. A call whose image the session did not take, or whose
/// model output failed, answers an error, so the model never describes a picture it
/// did not see.
///
/// Never fails: a failed tool becomes an error string the model can speak
/// ("I couldn't check that because…"), which is far better in a live call than a
/// silent session or a dropped turn.
async fn execute_tool(
    tools: Arc<ToolSet>,
    name: String,
    arguments_json: String,
    options: Arc<RealtimeToolsOptions>,
    render: Option<RenderLoad>,
    channel: Option<Arc<dyn ModelChannel>>,
    abort: CancellationToken,
) -> ToolRun {
    let Some((tool, execute)) = tools
        .get(&name)
        .and_then(|tool| Some((tool, tool.execute.clone()?)))
    else {
        return ToolRun::failed(format!("Unknown tool: {name}"));
    };

    let args: Value = if crate::support::js::trim(&arguments_json).is_empty() {
        json!({})
    } else {
        match serde_json::from_str(&arguments_json) {
            Ok(args) => args,
            Err(_) => {
                return ToolRun::failed(format!("Invalid JSON arguments for {name}"));
            }
        }
    };

    log_info!("[{}] Executing tool {}", options.label, name);
    // Calls of one response run at the same time, and `view_file` keeps its image under
    // this id until the model output takes it, so each call needs an id of its own.
    let tool_call_id = format!("{}-{}", options.label.to_lowercase(), uuid::Uuid::new_v4());
    // The call context a chat turn would pass: built-in tools ignore it and MCP tools read
    // only the cancellation, which is the session's.
    let result = execute(
        args.clone(),
        ToolExecutionOptions {
            tool_call_id: tool_call_id.clone(),
            messages: Arc::new(Vec::new()),
            abort_signal: Some(abort),
            context: Value::Null,
        },
    )
    .await;

    match result {
        Ok(result) => {
            if let Some(render) = render {
                return ToolRun::succeeded(render(
                    serde_json::from_value(result).unwrap_or_default(),
                ));
            }
            let images = match result_images(tool, tool_call_id, args, &result).await {
                Ok(images) => images,
                Err(err) => {
                    let message = err.to_string();
                    log_warn!(
                        "[{}] Tool {} output failed: {}",
                        options.label,
                        name,
                        message
                    );
                    return ToolRun::failed(message);
                }
            };
            if !show_images(&images, &name, channel.as_deref()) {
                log_warn!(
                    "[{}] Tool {} returned an image the session did not take",
                    options.label,
                    name
                );
                return ToolRun::failed(format!(
                    "The image from {name} cannot be shown in this call."
                ));
            }
            // The same store chat uses, so a call's saved outputs are read back the same
            // way and swept by the same janitor.
            let rendered = render_and_spill(
                &result,
                &ToolOutputCaptureOptions {
                    max_chars: Some(MAX_TOOL_RESULT_CHARS),
                    extra_guidance: Some(options.truncation_guidance.clone()),
                    ..Default::default()
                },
                Some(&name),
            )
            .await;
            ToolRun {
                output: rendered.text,
                success: true,
                truncation: rendered.truncation,
            }
        }
        Err(err) => {
            let message = err.to_string();
            log_warn!("[{}] Tool {} failed: {}", options.label, name, message);
            ToolRun::failed(message)
        }
    }
}

/// The images a tool's model output holds, as data URLs.
async fn result_images(
    tool: &Tool,
    tool_call_id: String,
    input: Value,
    output: &Value,
) -> anyhow::Result<Vec<String>> {
    let Some(to_model_output) = tool.to_model_output.clone() else {
        return Ok(Vec::new());
    };
    let shown = to_model_output(ToModelOutputOptions {
        tool_call_id,
        input,
        output: output.clone(),
    })
    .await?;
    let ToolResultOutput::Content { value } = shown else {
        return Ok(Vec::new());
    };
    Ok(value.into_iter().filter_map(image_url).collect())
}

/// A content part's image as a data URL: image data, or an image as inline file data,
/// which an MCP tool returns.
fn image_url(part: ToolResultContentPart) -> Option<String> {
    let (data, media_type) = match part {
        ToolResultContentPart::ImageData {
            data, media_type, ..
        }
        | ToolResultContentPart::FileData {
            data, media_type, ..
        } => (data, media_type),
        ToolResultContentPart::File {
            data: FileData::Data { data },
            media_type,
            ..
        } => (data.to_base64(), media_type),
        _ => return None,
    };
    media_type
        .starts_with("image/")
        .then(|| format!("data:{media_type};base64,{data}"))
}

/// Show each image on the channel. False when one did not get through.
fn show_images(images: &[String], name: &str, channel: Option<&dyn ModelChannel>) -> bool {
    if images.is_empty() {
        return true;
    }
    let Some(channel) = channel else {
        return false;
    };
    let note = format!("This is the image your {name} call returned. Your user did not say this.");
    images.iter().all(|image| channel.show_image(image, &note))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::ai::{execute_fn, json_schema, zod_schema};

    fn tool_returning(result: Value) -> Tool {
        Tool {
            description: Some("A tool".into()),
            input_schema: zod_schema(json!({ "type": "object", "properties": {} })),
            execute: Some(execute_fn(move |_input, _options| {
                let result = result.clone();
                async move { Ok(result) }
            })),
            ..Default::default()
        }
    }

    fn options() -> RealtimeToolsOptions {
        RealtimeToolsOptions {
            label: "Meeting".into(),
            truncation_guidance: "Say less.".into(),
            ..Default::default()
        }
    }

    fn names(tools: &PreparedTools) -> Vec<String> {
        tools
            .declarations()
            .iter()
            .map(|d| d.name.clone())
            .collect()
    }

    #[test]
    fn declares_a_tool_with_its_description_and_schema() {
        let mut tools = ToolSet::new();
        tools.insert(
            "list_scheduled_tasks".into(),
            Tool {
                description: Some("List all scheduled tasks.".into()),
                input_schema: json_schema(json!({
                    "type": "object",
                    "properties": { "limit": { "type": "number", "description": "How many" } },
                })),
                execute: Some(execute_fn(|_i, _o| async { Ok(json!({ "tasks": [] })) })),
                ..Default::default()
            },
        );
        let prepared = prepare_realtime_tools(&tools, options());
        assert_eq!(prepared.count, 1);
        let declaration = &prepared.declarations()[0];
        assert_eq!(declaration.name, "list_scheduled_tasks");
        assert_eq!(declaration.description, "List all scheduled tasks.");
        assert_eq!(
            declaration.parameters["properties"]["limit"]["type"],
            "number"
        );
    }

    #[test]
    fn drops_tools_with_no_local_implementation_to_call() {
        let mut tools = ToolSet::new();
        tools.insert(
            "provider_side".into(),
            Tool {
                description: Some("Runs elsewhere".into()),
                ..Default::default()
            },
        );
        tools.insert("real".into(), tool_returning(json!("ok")));
        let prepared = prepare_realtime_tools(&tools, options());
        assert_eq!(names(&prepared), vec!["real"]);
    }

    #[tokio::test]
    async fn executes_a_tool_and_returns_its_result_as_text() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let record = seen.clone();
        let mut tools = ToolSet::new();
        tools.insert(
            "list_tasks".into(),
            Tool {
                execute: Some(execute_fn(move |input, options: ToolExecutionOptions| {
                    record.lock().push((input, options.tool_call_id));
                    async { Ok(json!({ "count": 2, "tasks": ["a", "b"] })) }
                })),
                ..Default::default()
            },
        );
        let prepared = prepare_realtime_tools(&tools, options());
        let output = prepared
            .execute(
                "list_tasks",
                "{\"limit\":5}",
                None,
                CancellationToken::new(),
            )
            .await
            .output;
        assert_eq!(
            serde_json::from_str::<Value>(&output).unwrap(),
            json!({ "count": 2, "tasks": ["a", "b"] })
        );
        let seen = seen.lock();
        assert_eq!(seen[0].0, json!({ "limit": 5 }));
        assert!(seen[0].1.starts_with("meeting-"));
    }

    #[tokio::test]
    async fn gives_each_of_two_calls_at_the_same_time_its_own_id() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let record = seen.clone();
        let mut tools = ToolSet::new();
        tools.insert(
            "view_file".into(),
            Tool {
                execute: Some(execute_fn(move |_input, options: ToolExecutionOptions| {
                    record.lock().push(options.tool_call_id);
                    async { Ok(json!("ok")) }
                })),
                ..Default::default()
            },
        );
        let prepared = prepare_realtime_tools(&tools, options());
        tokio::join!(
            prepared.execute("view_file", "{}", None, CancellationToken::new()),
            prepared.execute("view_file", "{}", None, CancellationToken::new())
        );
        let seen = seen.lock();
        assert_eq!(seen.len(), 2);
        assert_ne!(seen[0], seen[1]);
    }

    #[tokio::test]
    async fn treats_empty_arguments_as_an_empty_object() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let record = seen.clone();
        let mut tools = ToolSet::new();
        tools.insert(
            "ping".into(),
            Tool {
                execute: Some(execute_fn(move |input, _o| {
                    record.lock().push(input);
                    async { Ok(json!("done")) }
                })),
                ..Default::default()
            },
        );
        let prepared = prepare_realtime_tools(&tools, options());
        assert_eq!(
            prepared
                .execute("ping", "", None, CancellationToken::new())
                .await
                .output,
            "done"
        );
        assert_eq!(seen.lock()[0], json!({}));
    }

    #[tokio::test]
    async fn reports_a_failing_tool_as_text_instead_of_failing_mid_call() {
        let mut tools = ToolSet::new();
        tools.insert(
            "boom".into(),
            Tool {
                execute: Some(execute_fn(|_i, _o| async {
                    Err(anyhow::anyhow!("cluster unreachable"))
                })),
                ..Default::default()
            },
        );
        let prepared = prepare_realtime_tools(&tools, options());
        assert_eq!(
            prepared
                .execute("boom", "{}", None, CancellationToken::new())
                .await
                .output,
            "{\"error\":\"cluster unreachable\"}"
        );
    }

    #[tokio::test]
    async fn reports_an_unknown_tool_and_malformed_arguments() {
        let mut tools = ToolSet::new();
        tools.insert("ping".into(), tool_returning(json!("ok")));
        let prepared = prepare_realtime_tools(&tools, options());
        assert_eq!(
            prepared
                .execute("nope", "{}", None, CancellationToken::new())
                .await
                .output,
            "{\"error\":\"Unknown tool: nope\"}"
        );
        assert_eq!(
            prepared
                .execute("ping", "{not json", None, CancellationToken::new())
                .await
                .output,
            "{\"error\":\"Invalid JSON arguments for ping\"}"
        );
    }

    #[tokio::test]
    async fn renders_a_string_result_verbatim() {
        let mut tools = ToolSet::new();
        tools.insert("say".into(), tool_returning(json!("three pods are down")));
        let prepared = prepare_realtime_tools(&tools, options());
        assert_eq!(
            prepared
                .execute("say", "{}", None, CancellationToken::new())
                .await
                .output,
            "three pods are down"
        );
    }

    /// A session that records the images it is shown, and takes them when `open`.
    struct Session {
        open: bool,
        shown: Mutex<Vec<(String, String)>>,
    }

    impl ModelChannel for Session {
        fn show_image(&self, image_url: &str, note: &str) -> bool {
            self.shown
                .lock()
                .push((image_url.to_string(), note.to_string()));
            self.open
        }

        fn notify(&self, _text: &str) {}
    }

    /// A tool whose model output holds an image, as `view_file`'s does.
    fn image_tool() -> PreparedTools {
        let mut tools = ToolSet::new();
        tools.insert(
            "view_file".into(),
            Tool {
                to_model_output: Some(crate::ai::to_model_output_fn(|_options| async {
                    Ok(ToolResultOutput::Content {
                        value: vec![
                            ToolResultContentPart::Text {
                                text: "[Viewing chart.png]".into(),
                                provider_options: None,
                            },
                            ToolResultContentPart::ImageData {
                                data: "aGVsbG8=".into(),
                                media_type: "image/png".into(),
                                provider_options: None,
                            },
                        ],
                    })
                })),
                ..tool_returning(json!({ "success": true, "note": "Image attached." }))
            },
        );
        prepare_realtime_tools(&tools, options())
    }

    #[tokio::test]
    async fn shows_a_tool_image_to_the_session_before_the_output() {
        let session = Arc::new(Session {
            open: true,
            shown: Mutex::new(Vec::new()),
        });
        let channel: Arc<dyn ModelChannel> = session.clone();
        let output = image_tool()
            .execute("view_file", "{}", Some(channel), CancellationToken::new())
            .await
            .output;
        assert_eq!(
            serde_json::from_str::<Value>(&output).unwrap(),
            json!({ "success": true, "note": "Image attached." })
        );
        assert_eq!(
            *session.shown.lock(),
            vec![(
                "data:image/png;base64,aGVsbG8=".to_string(),
                "This is the image your view_file call returned. Your user did not say this."
                    .to_string()
            )]
        );
    }

    #[tokio::test]
    async fn a_tool_image_the_session_does_not_take_is_an_error() {
        let refused = "{\"error\":\"The image from view_file cannot be shown in this call.\"}";
        assert_eq!(
            image_tool()
                .execute("view_file", "{}", None, CancellationToken::new())
                .await
                .output,
            refused
        );
        let closed: Arc<dyn ModelChannel> = Arc::new(Session {
            open: false,
            shown: Mutex::new(Vec::new()),
        });
        assert_eq!(
            image_tool()
                .execute("view_file", "{}", Some(closed), CancellationToken::new())
                .await
                .output,
            refused
        );
    }

    /// An MCP tool's image arrives as inline file data (`mcp_to_model_output`).
    #[tokio::test]
    async fn shows_an_mcp_tool_image_to_the_session() {
        let result = json!({
            "content": [
                { "type": "text", "text": "The dashboard." },
                { "type": "image", "data": "aGVsbG8=", "mimeType": "image/png" },
            ],
        });
        let mut tools = ToolSet::new();
        tools.insert(
            "grafana__render".into(),
            Tool {
                to_model_output: Some(crate::ai::to_model_output_fn(|options| async move {
                    Ok(crate::ai::mcp::mcp_to_model_output(&options.output))
                })),
                ..tool_returning(result)
            },
        );
        let prepared = prepare_realtime_tools(&tools, options());
        let session = Arc::new(Session {
            open: true,
            shown: Mutex::new(Vec::new()),
        });
        let channel: Arc<dyn ModelChannel> = session.clone();
        prepared
            .execute(
                "grafana__render",
                "{}",
                Some(channel),
                CancellationToken::new(),
            )
            .await;
        assert_eq!(
            session
                .shown
                .lock()
                .iter()
                .map(|(image, _)| image.as_str())
                .collect::<Vec<_>>(),
            ["data:image/png;base64,aGVsbG8="]
        );
        assert_eq!(
            prepared
                .execute("grafana__render", "{}", None, CancellationToken::new())
                .await
                .output,
            "{\"error\":\"The image from grafana__render cannot be shown in this call.\"}"
        );
    }

    #[tokio::test]
    async fn a_failed_model_output_is_an_error() {
        let mut tools = ToolSet::new();
        tools.insert(
            "view_file".into(),
            Tool {
                to_model_output: Some(crate::ai::to_model_output_fn(|_options| async {
                    anyhow::bail!("The attachment store is unavailable.")
                })),
                ..tool_returning(json!({ "success": true, "note": "Image attached." }))
            },
        );
        assert_eq!(
            prepare_realtime_tools(&tools, options())
                .execute("view_file", "{}", None, CancellationToken::new())
                .await
                .output,
            "{\"error\":\"The attachment store is unavailable.\"}"
        );
    }

    #[tokio::test]
    async fn declares_a_deferred_tool_once_a_load_tools_call_names_it() {
        let created = Arc::new(AtomicUsize::new(0));
        let counter = created.clone();
        let mut tools = ToolSet::new();
        tools.insert("list_tasks".into(), tool_returning(json!([])));
        tools.insert(
            "gh__create_issue".into(),
            Tool {
                execute: Some(execute_fn(move |_i, _o| {
                    counter.fetch_add(1, Ordering::SeqCst);
                    async { Ok(json!({ "id": 7 })) }
                })),
                ..Default::default()
            },
        );
        tools.insert(
            LOAD_TOOLS_NAME.into(),
            tool_returning(json!({
                "loaded": ["gh__create_issue"],
                "unmatched": [],
                "suggestions": [],
            })),
        );
        let prepared = prepare_realtime_tools(
            &tools,
            RealtimeToolsOptions {
                deferred: Some(HashSet::from(["gh__create_issue".to_string()])),
                catalog: Some("# Tool Catalog\n- gh__create_issue".into()),
                ..options()
            },
        );
        let before = prepared.declarations();
        assert_eq!(names(&prepared), vec!["list_tasks", "load_tools"]);
        assert_eq!(prepared.count, 3);
        assert!(
            prepared
                .catalog
                .as_deref()
                .unwrap()
                .contains("gh__create_issue")
        );
        assert_eq!(
            prepared
                .execute(
                    "gh__create_issue",
                    "{\"title\":\"t\"}",
                    None,
                    CancellationToken::new()
                )
                .await
                .output,
            "{\"error\":\"Load gh__create_issue with load_tools first.\"}"
        );
        assert_eq!(created.load(Ordering::SeqCst), 0);

        let loaded = prepared
            .execute(
                "load_tools",
                "{\"names\":[\"gh__create_issue\"]}",
                None,
                CancellationToken::new(),
            )
            .await
            .output;
        assert_eq!(loaded, "Loaded: gh__create_issue.");

        assert!(!Arc::ptr_eq(&prepared.declarations(), &before));
        assert_eq!(
            names(&prepared),
            vec!["list_tasks", "gh__create_issue", "load_tools"]
        );
        assert_eq!(
            prepared
                .execute(
                    "gh__create_issue",
                    "{\"title\":\"t\"}",
                    None,
                    CancellationToken::new()
                )
                .await
                .output,
            "{\"id\":7}"
        );
    }
}
