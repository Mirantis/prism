//! An extension's LLM provider behind the runtime's `LlmProvider` seam. Each call
//! looks the provider up again, so a reloaded extension serves the next call.

use std::sync::Arc;

use anyhow::anyhow;
use async_trait::async_trait;
use base64::Engine;
use futures::StreamExt;
use tokio_stream::wrappers::ReceiverStream;

use super::engine;
use super::extension_service::{EXTENSION_SERVICE, report_failure};
use super::host::{llm, provider_error};
use crate::ai::{
    FileData, FinishReason, LanguageModel, LanguageModelV4CallOptions, LanguageModelV4Content,
    LanguageModelV4FinishReason, LanguageModelV4GenerateResult, LanguageModelV4InputTokens,
    LanguageModelV4Message, LanguageModelV4OutputTokens, LanguageModelV4Part,
    LanguageModelV4ResponseFormat, LanguageModelV4StreamError, LanguageModelV4StreamPart,
    LanguageModelV4StreamResult, LanguageModelV4Tool, LanguageModelV4ToolChoice,
    LanguageModelV4Usage, ReasoningEffort, ToolResultContentPart, ToolResultOutput, Warning,
};
use crate::lib::llm_providers::llm_provider::{
    ClassificationSamplingParams, LlmProvider, NO_CACHE_POINT,
};

/// The `LlmProvider` for the extension provider `name`. Extension providers take
/// no prompt-cache breakpoints, and their gate calls send no temperature.
pub fn create_extension_llm_provider(name: &str) -> LlmProvider {
    let name = name.to_string();
    let mut provider = LlmProvider::new(
        Arc::new(
            move |model_id: &str| -> anyhow::Result<Arc<dyn LanguageModel>> {
                Ok(Arc::new(ExtensionLanguageModel {
                    provider_name: name.clone(),
                    provider_id: format!("extension.{name}"),
                    model_id: model_id.to_string(),
                }))
            },
        ),
        Arc::new(|_, _| NO_CACHE_POINT),
    );
    provider.classification_sampling_params = Some(ClassificationSamplingParams::default());
    provider
}

/// The provider itself when no enabled extension provides it. An extension reads
/// its declared variables as optional and reports a missing setting in its own
/// call error.
pub fn missing_extension_llm_settings(name: &str) -> Vec<String> {
    if EXTENSION_SERVICE.llm_provider(name).is_some() {
        return Vec::new();
    }
    vec![format!("an enabled extension that provides `{name}`")]
}

struct ExtensionLanguageModel {
    provider_name: String,
    provider_id: String,
    model_id: String,
}

#[async_trait]
impl LanguageModel for ExtensionLanguageModel {
    fn provider(&self) -> &str {
        &self.provider_id
    }

    fn model_id(&self) -> &str {
        &self.model_id
    }

    async fn do_generate(
        &self,
        options: LanguageModelV4CallOptions,
    ) -> anyhow::Result<LanguageModelV4GenerateResult> {
        let mut stream = self.do_stream(options).await?.stream;
        let mut content: Vec<LanguageModelV4Content> = Vec::new();
        let mut warnings = Vec::new();
        let mut finish = None;
        while let Some(part) = stream.next().await {
            match part {
                LanguageModelV4StreamPart::StreamStart { warnings: w } => warnings = w,
                LanguageModelV4StreamPart::TextDelta { delta, .. } => match content.last_mut() {
                    Some(LanguageModelV4Content::Text { text, .. }) => text.push_str(&delta),
                    _ => content.push(LanguageModelV4Content::Text {
                        text: delta,
                        provider_metadata: None,
                    }),
                },
                LanguageModelV4StreamPart::ReasoningDelta { delta, .. } => match content.last_mut()
                {
                    Some(LanguageModelV4Content::Reasoning { text, .. }) => text.push_str(&delta),
                    _ => content.push(LanguageModelV4Content::Reasoning {
                        text: delta,
                        provider_metadata: None,
                    }),
                },
                LanguageModelV4StreamPart::Content(part) => content.push(part),
                LanguageModelV4StreamPart::Finish {
                    finish_reason,
                    usage,
                    ..
                } => finish = Some((finish_reason, usage)),
                LanguageModelV4StreamPart::Error { error } => {
                    return Err(match error {
                        LanguageModelV4StreamError::Error(err) => err,
                        LanguageModelV4StreamError::Value(value) => anyhow!("{value}"),
                    });
                }
                _ => {}
            }
        }
        let (finish_reason, usage) =
            finish.ok_or_else(|| anyhow!("the extension's stream ended without a finish event"))?;
        Ok(LanguageModelV4GenerateResult {
            content,
            finish_reason,
            usage,
            provider_metadata: None,
            request: None,
            response: None,
            warnings,
        })
    }

    async fn do_stream(
        &self,
        options: LanguageModelV4CallOptions,
    ) -> anyhow::Result<LanguageModelV4StreamResult> {
        let Some((extension, _)) = EXTENSION_SERVICE.llm_provider(&self.provider_name) else {
            return Err(anyhow!(
                "LLM_PROVIDER names `extension:{}`, and no enabled extension provides it",
                self.provider_name
            ));
        };
        let abort = options.abort_signal.clone();
        let (request, warnings) = to_chat_request(&self.provider_name, &self.model_id, options);
        let mut instance = extension.instantiate().await?;
        let started = engine::within(
            engine::STEP_DEADLINE,
            instance
                .bindings
                .prism_extension_llm()
                .call_chat(&mut instance.store, &request),
        )
        .await;
        let chat_stream = match started {
            Ok(Ok(stream)) => stream,
            Ok(Err(err)) => return Err(provider_error("LLM", &self.provider_name, err)),
            Err(err) => {
                report_failure(&extension.details, engine::failure_kind(&err));
                return Err(instance.describe(err));
            }
        };

        let (tx, rx) = tokio::sync::mpsc::channel(64);
        let details = extension.details.clone();
        let provider_name = self.provider_name.clone();
        tokio::spawn(async move {
            let _ = tx
                .send(LanguageModelV4StreamPart::StreamStart { warnings })
                .await;
            let mut open = OpenBlock::None;
            loop {
                if instance.refuel().is_err() {
                    break;
                }
                // A stop drops the call where it waits, a host HTTP read included,
                // and the instance with it.
                let llm = instance.bindings.prism_extension_llm();
                let streams = llm.chat_stream();
                let next = tokio::select! {
                    next = engine::within(
                        engine::STEP_DEADLINE,
                        streams.call_next(&mut instance.store, chat_stream),
                    ) => next,
                    () = stopped(abort.as_ref()) => return,
                    () = tx.closed() => return,
                };
                let event = match next {
                    Ok(Ok(Some(event))) => event,
                    Ok(Ok(None)) => break,
                    Ok(Err(err)) => {
                        let error = provider_error("LLM", &provider_name, err);
                        let _ = tx.send(error_part(error)).await;
                        break;
                    }
                    Err(err) => {
                        report_failure(&details, engine::failure_kind(&err));
                        let _ = tx.send(error_part(instance.describe(err))).await;
                        return;
                    }
                };
                for part in open.translate(event) {
                    if tx.send(part).await.is_err() {
                        break;
                    }
                }
            }
            let _ = chat_stream.resource_drop_async(&mut instance.store).await;
        });
        Ok(LanguageModelV4StreamResult {
            stream: ReceiverStream::new(rx).boxed(),
            request: None,
            response: None,
        })
    }
}

/// Resolves when the turn is stopped; never without a token.
async fn stopped(abort: Option<&tokio_util::sync::CancellationToken>) {
    match abort {
        Some(token) => token.cancelled().await,
        None => std::future::pending().await,
    }
}

fn error_part(err: anyhow::Error) -> LanguageModelV4StreamPart {
    LanguageModelV4StreamPart::Error {
        error: LanguageModelV4StreamError::Error(err),
    }
}

/// Which text block the stream is in, so each block gets its start and end parts.
enum OpenBlock {
    None,
    Text,
    Reasoning,
}

impl OpenBlock {
    fn close(&mut self) -> Option<LanguageModelV4StreamPart> {
        let part = match self {
            OpenBlock::None => None,
            OpenBlock::Text => Some(LanguageModelV4StreamPart::TextEnd {
                id: "text".into(),
                provider_metadata: None,
            }),
            OpenBlock::Reasoning => Some(LanguageModelV4StreamPart::ReasoningEnd {
                id: "reasoning".into(),
                provider_metadata: None,
            }),
        };
        *self = OpenBlock::None;
        part
    }

    fn translate(&mut self, event: llm::ChatEvent) -> Vec<LanguageModelV4StreamPart> {
        let mut parts = Vec::new();
        match event {
            llm::ChatEvent::TextDelta(delta) => {
                if !matches!(self, OpenBlock::Text) {
                    parts.extend(self.close());
                    parts.push(LanguageModelV4StreamPart::TextStart {
                        id: "text".into(),
                        provider_metadata: None,
                    });
                    *self = OpenBlock::Text;
                }
                parts.push(LanguageModelV4StreamPart::TextDelta {
                    id: "text".into(),
                    delta,
                });
            }
            llm::ChatEvent::ReasoningDelta(delta) => {
                if !matches!(self, OpenBlock::Reasoning) {
                    parts.extend(self.close());
                    parts.push(LanguageModelV4StreamPart::ReasoningStart {
                        id: "reasoning".into(),
                        provider_metadata: None,
                    });
                    *self = OpenBlock::Reasoning;
                }
                parts.push(LanguageModelV4StreamPart::ReasoningDelta {
                    id: "reasoning".into(),
                    delta,
                    provider_metadata: None,
                });
            }
            llm::ChatEvent::ToolCall(call) => {
                parts.extend(self.close());
                parts.push(LanguageModelV4StreamPart::Content(
                    LanguageModelV4Content::ToolCall {
                        tool_call_id: call.id,
                        tool_name: call.name,
                        input: call.arguments,
                        provider_executed: None,
                        dynamic: None,
                        provider_metadata: None,
                    },
                ));
            }
            llm::ChatEvent::Finish(finish) => {
                parts.extend(self.close());
                parts.push(LanguageModelV4StreamPart::Finish {
                    finish_reason: LanguageModelV4FinishReason {
                        unified: finish_reason(finish.reason),
                        raw: None,
                    },
                    usage: usage(finish.usage),
                    provider_metadata: None,
                });
            }
        }
        parts
    }
}

fn finish_reason(reason: llm::FinishReason) -> FinishReason {
    match reason {
        llm::FinishReason::Stop => FinishReason::Stop,
        llm::FinishReason::Length => FinishReason::Length,
        llm::FinishReason::ToolCalls => FinishReason::ToolCalls,
        llm::FinishReason::ContentFilter => FinishReason::ContentFilter,
        llm::FinishReason::Error => FinishReason::Error,
        llm::FinishReason::Other => FinishReason::Other,
    }
}

/// `input-tokens` counts every input token, cached ones included.
fn usage(usage: llm::Usage) -> LanguageModelV4Usage {
    let input = i64::from(usage.input_tokens);
    let cache_read = i64::from(usage.cache_read_tokens);
    let cache_write = i64::from(usage.cache_write_tokens);
    let output = i64::from(usage.output_tokens);
    let reasoning = i64::from(usage.reasoning_tokens);
    LanguageModelV4Usage {
        input_tokens: LanguageModelV4InputTokens {
            total: Some(input),
            no_cache: Some((input - cache_read - cache_write).max(0)),
            cache_read: Some(cache_read),
            cache_write: Some(cache_write),
        },
        output_tokens: LanguageModelV4OutputTokens {
            total: Some(output),
            text: Some((output - reasoning).max(0)),
            reasoning: Some(reasoning),
        },
        raw: None,
    }
}

/// The call as the extension's `chat-request`, and a warning for each part of it
/// the interface cannot carry.
fn to_chat_request(
    provider: &str,
    model: &str,
    options: LanguageModelV4CallOptions,
) -> (llm::ChatRequest, Vec<Warning>) {
    let mut warnings = Vec::new();
    let mut messages = Vec::new();
    for message in options.prompt {
        // The files tool results return, such as a screenshot, which a tool result
        // carries as text only.
        let mut files = Vec::new();
        let (role, parts) = match message {
            LanguageModelV4Message::System { content, .. } => {
                (llm::Role::System, vec![llm::Part::Text(content)])
            }
            LanguageModelV4Message::User { content, .. } => (
                llm::Role::User,
                to_parts(content, &mut files, &mut warnings),
            ),
            LanguageModelV4Message::Assistant { content, .. } => (
                llm::Role::Assistant,
                to_parts(content, &mut files, &mut warnings),
            ),
            LanguageModelV4Message::Tool { content, .. } => (
                llm::Role::Tool,
                to_parts(content, &mut files, &mut warnings),
            ),
        };
        messages.push(llm::Message { role, parts });
        if !files.is_empty() {
            messages.push(llm::Message {
                role: llm::Role::User,
                parts: files.into_iter().map(llm::Part::File).collect(),
            });
        }
    }
    let mut tools = Vec::new();
    for tool in options.tools.unwrap_or_default() {
        match tool {
            LanguageModelV4Tool::Function(tool) => tools.push(llm::Tool {
                name: tool.name,
                description: tool.description.unwrap_or_default(),
                parameters: tool.input_schema.to_string(),
            }),
            LanguageModelV4Tool::Provider(tool) => {
                warnings.push(Warning::unsupported(
                    "provider-defined tools",
                    Some(tool.name),
                ));
            }
        }
    }
    let tool_choice = match options.tool_choice {
        None | Some(LanguageModelV4ToolChoice::Auto) => llm::ToolChoice::Auto,
        Some(LanguageModelV4ToolChoice::None) => llm::ToolChoice::None,
        Some(LanguageModelV4ToolChoice::Required) => llm::ToolChoice::Required,
        Some(LanguageModelV4ToolChoice::Tool { tool_name }) => llm::ToolChoice::Named(tool_name),
    };
    let response_format = match options.response_format {
        None | Some(LanguageModelV4ResponseFormat::Text) => llm::ResponseFormat::Text,
        Some(LanguageModelV4ResponseFormat::Json {
            schema,
            name,
            description,
        }) => llm::ResponseFormat::Json(llm::JsonFormat {
            schema: schema.map(|s| s.to_string()),
            name,
            description,
        }),
    };
    let reasoning = options.reasoning.and_then(|effort| match effort {
        ReasoningEffort::ProviderDefault => None,
        ReasoningEffort::None => Some(llm::ReasoningEffort::None),
        ReasoningEffort::Minimal => Some(llm::ReasoningEffort::Minimal),
        ReasoningEffort::Low => Some(llm::ReasoningEffort::Low),
        ReasoningEffort::Medium => Some(llm::ReasoningEffort::Medium),
        ReasoningEffort::High | ReasoningEffort::Xhigh | ReasoningEffort::Max => {
            Some(llm::ReasoningEffort::High)
        }
    });
    let request = llm::ChatRequest {
        provider: provider.to_string(),
        model: model.to_string(),
        messages,
        tools,
        tool_choice,
        response_format,
        max_output_tokens: options
            .max_output_tokens
            .and_then(|n| u32::try_from(n).ok()),
        temperature: options.temperature,
        top_p: options.top_p,
        stop_sequences: options.stop_sequences.unwrap_or_default(),
        reasoning,
    };
    (request, warnings)
}

/// `parts` as the extension reads them. The files of tool results go to `files`.
fn to_parts(
    parts: Vec<LanguageModelV4Part>,
    files: &mut Vec<llm::File>,
    warnings: &mut Vec<Warning>,
) -> Vec<llm::Part> {
    let mut out = Vec::new();
    for part in parts {
        match part {
            LanguageModelV4Part::Text { text, .. } => out.push(llm::Part::Text(text)),
            LanguageModelV4Part::Reasoning { text, .. } => out.push(llm::Part::Reasoning(text)),
            LanguageModelV4Part::File {
                data, media_type, ..
            } => match file_bytes(data) {
                Some(data) => out.push(llm::Part::File(llm::File { media_type, data })),
                None => warnings.push(Warning::unsupported("files by URL or reference", None)),
            },
            LanguageModelV4Part::ToolCall {
                tool_call_id,
                tool_name,
                input,
                ..
            } => {
                out.push(llm::Part::ToolCall(llm::ToolCall {
                    id: tool_call_id,
                    name: tool_name,
                    arguments: input.to_string(),
                }));
            }
            LanguageModelV4Part::ToolResult {
                tool_call_id,
                tool_name,
                output,
                ..
            } => {
                let (output, is_json, is_error) = tool_output(output, files, warnings);
                out.push(llm::Part::ToolResult(llm::ToolResult {
                    call_id: tool_call_id,
                    name: tool_name,
                    output,
                    is_json,
                    is_error,
                }));
            }
            LanguageModelV4Part::ReasoningFile { .. }
            | LanguageModelV4Part::Custom { .. }
            | LanguageModelV4Part::ToolApprovalResponse { .. } => {}
        }
    }
    out
}

fn file_bytes(data: FileData) -> Option<Vec<u8>> {
    match data {
        FileData::Data { data } => data.to_bytes().ok().map(|bytes| bytes.to_vec()),
        FileData::Text { text } => Some(text.into_bytes()),
        FileData::Url { .. } | FileData::Reference { .. } => None,
    }
}

/// A tool result's output, whether it is JSON, and whether it is an error. A content
/// result keeps its text here and moves its files to `files`.
fn tool_output(
    output: ToolResultOutput,
    files: &mut Vec<llm::File>,
    warnings: &mut Vec<Warning>,
) -> (String, bool, bool) {
    match output {
        ToolResultOutput::Text { value, .. } => (value, false, false),
        ToolResultOutput::Json { value, .. } => (value.to_string(), true, false),
        ToolResultOutput::ErrorText { value, .. } => (value, false, true),
        ToolResultOutput::ErrorJson { value, .. } => (value.to_string(), true, true),
        ToolResultOutput::ExecutionDenied { reason, .. } => (
            reason.unwrap_or_else(|| "The tool call was denied.".to_string()),
            false,
            true,
        ),
        ToolResultOutput::Content { value } => {
            let mut text = Vec::new();
            for part in value {
                match part {
                    ToolResultContentPart::Text { text: part, .. } => text.push(part),
                    ToolResultContentPart::File {
                        data, media_type, ..
                    } => match file_bytes(data) {
                        Some(data) => files.push(llm::File { media_type, data }),
                        None => {
                            warnings.push(Warning::unsupported("files by URL or reference", None))
                        }
                    },
                    ToolResultContentPart::FileData {
                        data, media_type, ..
                    }
                    | ToolResultContentPart::ImageData {
                        data, media_type, ..
                    } => match base64::engine::general_purpose::STANDARD.decode(data) {
                        Ok(data) => files.push(llm::File { media_type, data }),
                        Err(_) => {
                            warnings.push(Warning::unsupported("files that are not base64", None))
                        }
                    },
                    _ => warnings.push(Warning::unsupported("files by URL or reference", None)),
                }
            }
            (text.join("\n"), false, false)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_a_tool_results_text_and_moves_its_image_out() {
        let mut files = Vec::new();
        let mut warnings = Vec::new();
        let output = ToolResultOutput::Content {
            value: vec![
                ToolResultContentPart::Text {
                    text: "Took a screenshot.".into(),
                    provider_options: None,
                },
                ToolResultContentPart::ImageData {
                    data: "aGk=".into(),
                    media_type: "image/png".into(),
                    provider_options: None,
                },
            ],
        };
        let (text, is_json, is_error) = tool_output(output, &mut files, &mut warnings);
        assert_eq!(
            (text.as_str(), is_json, is_error),
            ("Took a screenshot.", false, false)
        );
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].media_type, "image/png");
        assert_eq!(files[0].data, b"hi");
        assert!(warnings.is_empty());
    }

    #[test]
    fn opens_and_closes_one_block_per_kind_of_delta() {
        let mut open = OpenBlock::None;
        let mut names = Vec::new();
        for event in [
            llm::ChatEvent::ReasoningDelta("think".into()),
            llm::ChatEvent::TextDelta("Hel".into()),
            llm::ChatEvent::TextDelta("lo".into()),
            llm::ChatEvent::Finish(llm::Finish {
                reason: llm::FinishReason::Stop,
                usage: llm::Usage {
                    input_tokens: 10,
                    output_tokens: 3,
                    cache_read_tokens: 4,
                    cache_write_tokens: 0,
                    reasoning_tokens: 1,
                },
            }),
        ] {
            for part in open.translate(event) {
                names.push(match part {
                    LanguageModelV4StreamPart::ReasoningStart { .. } => "reasoning-start",
                    LanguageModelV4StreamPart::ReasoningDelta { .. } => "reasoning-delta",
                    LanguageModelV4StreamPart::ReasoningEnd { .. } => "reasoning-end",
                    LanguageModelV4StreamPart::TextStart { .. } => "text-start",
                    LanguageModelV4StreamPart::TextDelta { .. } => "text-delta",
                    LanguageModelV4StreamPart::TextEnd { .. } => "text-end",
                    LanguageModelV4StreamPart::Finish { .. } => "finish",
                    _ => "other",
                });
            }
        }
        assert_eq!(
            names,
            [
                "reasoning-start",
                "reasoning-delta",
                "reasoning-end",
                "text-start",
                "text-delta",
                "text-delta",
                "text-end",
                "finish"
            ]
        );
    }

    #[test]
    fn counts_cached_tokens_inside_the_input_total() {
        let usage = usage(llm::Usage {
            input_tokens: 100,
            output_tokens: 20,
            cache_read_tokens: 60,
            cache_write_tokens: 10,
            reasoning_tokens: 5,
        });
        assert_eq!(usage.input_tokens.no_cache, Some(30));
        assert_eq!(usage.output_tokens.text, Some(15));
    }
}
