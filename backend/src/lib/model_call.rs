//! The one way this runtime calls a model. Every call goes through `call_model` or
//! `call_model_for_object`, which record what it cost in `llm_calls` before handing
//! the result back, so accounting is a property of the seam rather than something
//! each call site has to remember.

use std::sync::Arc;

use parking_lot::Mutex;

use crate::ai::{
    GenerateObjectOptions, GenerateObjectResult, GenerateTextOptions, GenerateTextResult,
    LanguageModelUsage, NoObjectGeneratedError, PrepareStepOptions, ProviderMetadata, StepResult,
    generate_object, generate_text,
};
use serde_json::Value;

use crate::lib::inference_gate::INFERENCE_GATE;
use crate::lib::spend_context::{
    SpendContext, SpendSource, current_spend_context, with_spend_context,
};
use crate::lib::telemetry::{LangfuseTelemetry, track_event};
use crate::services::llm_call_service::{LLM_CALL_SERVICE, LlmCallPurpose, RecordInput};

/// What a model call is for, recorded on its `llm_calls` rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelCallMeta {
    pub purpose: LlmCallPurpose,
    /// The thread this call belongs to, where it has one.
    pub thread_id: Option<String>,
    /// The request this call served, where the spend context names another.
    pub request_id: Option<String>,
    /// What started that request, where the spend context names another.
    pub source: Option<SpendSource>,
    /// The subagent the call ran for, where it was not the owner's own work.
    pub agent_id: Option<String>,
}

impl ModelCallMeta {
    /// A call for `purpose` with no thread and no subagent.
    pub fn new(purpose: LlmCallPurpose) -> Self {
        Self {
            purpose,
            thread_id: None,
            request_id: None,
            source: None,
            agent_id: None,
        }
    }
}

/// Sets a call's tracing options from `langfuse_telemetry(…)`: its runtime context
/// and its telemetry settings.
pub fn apply_telemetry(params: &mut GenerateTextOptions, telemetry: LangfuseTelemetry) {
    if let Some(identifiers) = telemetry.runtime_context {
        params.runtime_context = identifiers
            .into_iter()
            .map(|(key, value)| (key, Value::String(value)))
            .collect();
    }
    if let Some(experimental) = telemetry.experimental_telemetry {
        params.telemetry = Some(experimental);
    }
}

/// `apply_telemetry` for a `generate_object` call, which takes the telemetry
/// settings alone.
pub fn apply_object_telemetry(params: &mut GenerateObjectOptions, telemetry: LangfuseTelemetry) {
    if let Some(experimental) = telemetry.experimental_telemetry {
        params.telemetry = Some(experimental);
    }
}

/// `generate_text`, with one `llm_calls` row per completed step.
///
/// Recording rides `on_step_finish` so a multi-step turn is counted step by step,
/// as the provider bills it, and a turn that dies part-way keeps the steps it
/// finished. A caller's own `on_step_finish` runs after the row is written
/// (`LLM_CALL_SERVICE.record({ ...meta, model, usage: step.usage })`, where `model`
/// is the id of `params.model`).
///
/// The gate a secure takeover of the computer holds is asked before every step,
/// not only before the call: one `generate_text` runs a whole tool loop, so a
/// takeover that opens mid-turn has to stop the next step rather than the next
/// turn. A password is then typed with nothing running that could decide to look
/// at it. Each step waits on the gate, runs the caller's own `prepare_step`, and
/// waits on the gate again, since the caller's hook awaits work of its own — the
/// steering drain reads the database — so a window that opened while it ran is
/// still ahead of this step.
pub async fn call_model(
    meta: ModelCallMeta,
    mut params: GenerateTextOptions,
) -> anyhow::Result<GenerateTextResult> {
    INFERENCE_GATE.wait(params.abort_signal.as_ref()).await?;
    let model = params.model.model_id().to_string();
    let scope = meta_spend_context(&meta);
    let dropped = Arc::new(Mutex::new(DroppedThinking::default()));
    let dropped_in_step = dropped.clone();
    let call_meta = meta.clone();
    let call_model_id = model.clone();
    let caller_on_step_finish = params.on_step_finish.take();
    let caller_prepare_step = params.prepare_step.take();
    let abort_signal = params.abort_signal.clone();

    params.prepare_step = Some(Arc::new(move |options: PrepareStepOptions| {
        let caller_prepare_step = caller_prepare_step.clone();
        let abort_signal = abort_signal.clone();
        Box::pin(async move {
            INFERENCE_GATE.wait(abort_signal.as_ref()).await?;
            let prepared = match &caller_prepare_step {
                Some(prepare) => prepare(options).await?,
                None => None,
            };
            // The caller's own hook awaits work of its own (the steering drain reads
            // the database), so a window that opened while it ran is still ahead of
            // this step.
            INFERENCE_GATE.wait(abort_signal.as_ref()).await?;
            Ok(prepared)
        })
    }));

    params.on_step_finish = Some(Arc::new(move |step: Arc<StepResult>| {
        let meta = meta.clone();
        let model = model.clone();
        let caller_on_step_finish = caller_on_step_finish.clone();
        let dropped = dropped_in_step.clone();
        Box::pin(async move {
            dropped
                .lock()
                .add(prefix_drop_path(step.provider_metadata.as_ref()));
            LLM_CALL_SERVICE.record(RecordInput {
                purpose: meta.purpose,
                model,
                usage: Some(step.usage.clone()),
                thread_id: meta.thread_id,
                request_id: meta.request_id,
                source: meta.source,
                agent_id: meta.agent_id,
            });
            if let Some(on_step_finish) = &caller_on_step_finish {
                on_step_finish(step).await;
            }
        })
    }));

    let result = in_spend_context(scope, generate_text(params)).await;
    let dropped = std::mem::take(&mut *dropped.lock());
    dropped.track(&call_meta, &call_model_id);
    result
}

/// The finished steps of a call whose request dropped replayed thinking because
/// the conversation before it changed.
#[derive(Debug, Default, PartialEq)]
struct DroppedThinking {
    /// The first dropped block of the first such step.
    first_path: Option<String>,
    steps: usize,
}

impl DroppedThinking {
    fn add(&mut self, path: Option<&str>) {
        let Some(path) = path else {
            return;
        };
        self.first_path.get_or_insert_with(|| path.to_string());
        self.steps += 1;
    }

    /// One event per call, for the steps that finished before it ended or failed.
    fn track(self, meta: &ModelCallMeta, model: &str) {
        let Some(path) = self.first_path else {
            return;
        };
        let mut props = indexmap::indexmap! {
            "model".into() => model.to_string(),
            "purpose".into() => meta.purpose.as_str().into_owned(),
            "path".into() => path,
            "dropped_steps".into() => self.steps.to_string(),
        };
        if let Some(thread_id) = &meta.thread_id {
            props.insert("thread.id".into(), thread_id.clone());
        }
        track_event("thinking blocks dropped", None, Some(props));
    }
}

/// The first block a step's request dropped because the conversation before it
/// changed. A drop for a model switch is expected and is left out.
fn prefix_drop_path(metadata: Option<&ProviderMetadata>) -> Option<&str> {
    metadata?
        .get("anthropic")?
        .get("inputTransformations")?
        .as_array()?
        .iter()
        .find(|entry| {
            entry["type"] == "thinking_dropped" && entry["reason"] == "prefix_binding_mismatch"
        })?
        .get("path")?
        .as_str()
}

/// `generate_object`, with one `llm_calls` row for the call.
///
/// Structured output is a single request, so there is one row. A schema the model
/// failed to satisfy still spends the tokens it generated, and the SDK hands them
/// back on the error (`NoObjectGeneratedError.usage`), so that row is written too
/// before the error is returned.
pub async fn call_model_for_object(
    meta: ModelCallMeta,
    params: GenerateObjectOptions,
) -> anyhow::Result<GenerateObjectResult> {
    INFERENCE_GATE.wait(params.abort_signal.as_ref()).await?;
    let model = params.model.model_id().to_string();
    let record = |usage: Option<LanguageModelUsage>| {
        LLM_CALL_SERVICE.record(RecordInput {
            purpose: meta.purpose,
            model: model.clone(),
            usage,
            thread_id: meta.thread_id.clone(),
            request_id: meta.request_id.clone(),
            source: meta.source.clone(),
            agent_id: meta.agent_id.clone(),
        });
    };

    match in_spend_context(meta_spend_context(&meta), generate_object(params)).await {
        Ok(result) => {
            record(Some(result.usage.clone()));
            Ok(result)
        }
        Err(error) => {
            if let Some(no_object) = error.downcast_ref::<NoObjectGeneratedError>() {
                record(no_object.usage.clone());
            }
            Err(error)
        }
    }
}

/// The spend context a call made outside any context runs in, built from the
/// thread and request its meta names. A provider reads the context to tell which
/// conversation a request belongs to, and a compaction or a title runs on its own
/// task, outside the turn.
fn meta_spend_context(meta: &ModelCallMeta) -> Option<SpendContext> {
    if current_spend_context().is_some() {
        return None;
    }
    Some(SpendContext {
        request_id: meta.request_id.clone()?,
        thread_id: Some(meta.thread_id.clone()?),
        source: meta.source.clone(),
    })
}

async fn in_spend_context<F: std::future::Future>(
    context: Option<SpendContext>,
    work: F,
) -> F::Output {
    match context {
        Some(context) => with_spend_context(context, work).await,
        None => work.await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::{
        FinishReason, LanguageModel, LanguageModelV4CallOptions, LanguageModelV4Content,
        LanguageModelV4FinishReason, LanguageModelV4GenerateResult, LanguageModelV4InputTokens,
        LanguageModelV4OutputTokens, LanguageModelV4Usage, PrepareStepResult,
    };
    use async_trait::async_trait;

    /// A model that answers every call with one text and records what it was sent,
    /// and the spend context it was sent in.
    #[derive(Default)]
    struct Scripted {
        calls: Mutex<Vec<LanguageModelV4CallOptions>>,
        contexts: Mutex<Vec<Option<SpendContext>>>,
    }

    #[async_trait]
    impl LanguageModel for Scripted {
        fn provider(&self) -> &str {
            "mock-provider"
        }

        fn model_id(&self) -> &str {
            "a-model"
        }

        async fn do_generate(
            &self,
            options: LanguageModelV4CallOptions,
        ) -> anyhow::Result<LanguageModelV4GenerateResult> {
            self.calls.lock().push(options);
            self.contexts.lock().push(current_spend_context());
            Ok(LanguageModelV4GenerateResult {
                content: vec![LanguageModelV4Content::Text {
                    text: "done".into(),
                    provider_metadata: None,
                }],
                finish_reason: LanguageModelV4FinishReason {
                    unified: FinishReason::Stop,
                    raw: None,
                },
                usage: LanguageModelV4Usage {
                    input_tokens: LanguageModelV4InputTokens {
                        total: Some(10),
                        no_cache: Some(10),
                        ..Default::default()
                    },
                    output_tokens: LanguageModelV4OutputTokens {
                        total: Some(1),
                        text: Some(1),
                        ..Default::default()
                    },
                    raw: None,
                },
                provider_metadata: None,
                request: None,
                response: None,
                warnings: vec![],
            })
        }
    }

    #[tokio::test]
    async fn runs_the_callers_own_hooks_around_the_recording() {
        let model = Arc::new(Scripted::default());
        let seen: Arc<Mutex<Vec<String>>> = Arc::default();

        let mut params = GenerateTextOptions::new(model.clone());
        params.prompt = Some("hi".into());
        let prepared = seen.clone();
        params.prepare_step = Some(Arc::new(move |_options| {
            let prepared = prepared.clone();
            Box::pin(async move {
                prepared.lock().push("prepare".into());
                Ok(Some(PrepareStepResult::default()))
            })
        }));
        let finished = seen.clone();
        params.on_step_finish = Some(Arc::new(move |step: Arc<StepResult>| {
            let finished = finished.clone();
            Box::pin(async move {
                finished
                    .lock()
                    .push(format!("finish:{}", step.usage.output_tokens.unwrap_or(0)));
            })
        }));

        let result = call_model(
            ModelCallMeta {
                purpose: LlmCallPurpose::Chat,
                thread_id: Some("thread-1".into()),
                agent_id: None,
                request_id: None,
                source: None,
            },
            params,
        )
        .await
        .unwrap();

        assert_eq!(result.text(), "done");
        assert_eq!(*seen.lock(), ["prepare", "finish:1"]);
        assert_eq!(model.calls.lock().len(), 1);
    }

    fn compaction_of(thread_id: &str) -> ModelCallMeta {
        ModelCallMeta {
            thread_id: Some(thread_id.into()),
            request_id: Some("request-1".into()),
            ..ModelCallMeta::new(LlmCallPurpose::Compaction)
        }
    }

    #[tokio::test]
    async fn a_call_outside_any_spend_context_runs_in_the_thread_its_meta_names() {
        let model = Arc::new(Scripted::default());
        let mut params = GenerateTextOptions::new(model.clone());
        params.prompt = Some("hi".into());
        call_model(compaction_of("thread-1"), params).await.unwrap();

        let contexts = model.contexts.lock();
        assert_eq!(
            contexts[0],
            Some(SpendContext {
                request_id: "request-1".into(),
                thread_id: Some("thread-1".into()),
                source: None,
            })
        );
    }

    #[tokio::test]
    async fn a_call_inside_a_spend_context_keeps_that_context() {
        let model = Arc::new(Scripted::default());
        let turn = SpendContext {
            request_id: "message-1".into(),
            thread_id: Some("thread-2".into()),
            source: None,
        };
        let mut params = GenerateTextOptions::new(model.clone());
        params.prompt = Some("hi".into());
        with_spend_context(turn.clone(), call_model(compaction_of("thread-1"), params))
            .await
            .unwrap();
        assert_eq!(model.contexts.lock()[0], Some(turn));
    }

    #[test]
    fn sets_the_tracing_options_of_a_call() {
        let model = Arc::new(Scripted::default());
        let mut params = GenerateTextOptions::new(model);
        let mut identifiers = indexmap::IndexMap::new();
        identifiers.insert("userId".to_string(), "user-1".to_string());
        apply_telemetry(
            &mut params,
            LangfuseTelemetry {
                runtime_context: Some(identifiers),
                experimental_telemetry: None,
            },
        );
        assert_eq!(params.runtime_context["userId"], "user-1");
        assert!(params.telemetry.is_none());
    }

    #[test]
    fn a_drop_for_a_changed_conversation_is_found_and_a_model_switch_is_not() {
        let metadata = |entries: Value| -> ProviderMetadata {
            serde_json::from_value(serde_json::json!({
                "anthropic": { "inputTransformations": entries }
            }))
            .unwrap()
        };
        let mixed = metadata(serde_json::json!([
            { "type": "thinking_dropped", "path": "messages.3.content.0", "reason": "model_binding_mismatch" },
            { "type": "thinking_mismatch_allowed", "path": "messages.5.content.0", "reason": "prefix_binding_mismatch" },
            { "type": "thinking_dropped", "path": "messages.59.content.0", "reason": "prefix_binding_mismatch" },
        ]));
        assert_eq!(
            prefix_drop_path(Some(&mixed)),
            Some("messages.59.content.0")
        );
        let switch_only = metadata(serde_json::json!([
            { "type": "thinking_dropped", "path": "messages.3.content.0", "reason": "model_binding_mismatch" },
        ]));
        assert_eq!(prefix_drop_path(Some(&switch_only)), None);
        assert_eq!(
            prefix_drop_path(Some(&metadata(serde_json::json!([])))),
            None
        );
        assert_eq!(prefix_drop_path(None), None);

        let mut dropped = DroppedThinking::default();
        for path in [
            None,
            Some("messages.59.content.0"),
            Some("messages.61.content.0"),
        ] {
            dropped.add(path);
        }
        assert_eq!(
            dropped,
            DroppedThinking {
                first_path: Some("messages.59.content.0".into()),
                steps: 2,
            }
        );
    }
}
