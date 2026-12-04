//! The `model` import: a completion on the agent's own model for an extension. It
//! goes through the provider seam and `call_model`, so it is priced and traced as the
//! agent's spend and waits on the inference gate like every model call.
//!
//! The agent's own model is the one its owner saved: the fixed model, or in Auto
//! mode the large tier, which a turn whose routing fails also runs on.

use crate::ai::{GenerateTextOptions, Instructions, ModelMessage};
use crate::constants::MAX_OUTPUT_TOKENS;
use crate::lib::classification::get_gate_request;
use crate::lib::llm_providers::create_provider::create_provider;
use crate::lib::model_call::{ModelCallMeta, apply_telemetry, call_model};
use crate::lib::model_selection::{
    ModelSelectionMode, StoredModelSelection, resolve_model_selection,
};
use crate::lib::telemetry::langfuse_telemetry;
use crate::services::agent_workspace_service::{AGENT_WORKSPACE_SERVICE, resolve_effective_model};
use crate::services::extensions::host::model;
use crate::services::llm_call_service::LlmCallPurpose;

/// The reply's text for `request` from the extension `extension_id`.
pub async fn complete(extension_id: &str, request: model::Request) -> anyhow::Result<String> {
    let mut params = if request.classification {
        let gate = get_gate_request()?;
        let mut params = GenerateTextOptions::new(gate.model);
        params.provider_options = Some(gate.provider_options);
        params
    } else {
        GenerateTextOptions::new(create_provider().model(&agent_model_id().await?)?)
    };
    params.system = request.system.map(Instructions::from);
    params.messages = Some(
        request
            .messages
            .into_iter()
            .map(|message| match message.role {
                model::Role::User => ModelMessage::user(message.text),
                model::Role::Assistant => ModelMessage::assistant(message.text),
            })
            .collect(),
    );
    params.max_output_tokens = Some(
        request
            .max_output_tokens
            .map_or(MAX_OUTPUT_TOKENS, |tokens| {
                i64::from(tokens).min(MAX_OUTPUT_TOKENS)
            }),
    );
    let identifiers = [("extension.id".to_string(), extension_id.to_string())]
        .into_iter()
        .collect();
    apply_telemetry(
        &mut params,
        langfuse_telemetry("extension", Some(identifiers), None),
    );
    let result = call_model(ModelCallMeta::new(LlmCallPurpose::Extension), params).await?;
    Ok(result.text())
}

/// The model the agent's owner saved for it.
async fn agent_model_id() -> anyhow::Result<String> {
    let agent = AGENT_WORKSPACE_SERVICE.get_agent().await?;
    let selection = resolve_model_selection(&StoredModelSelection::from(&agent));
    if selection.mode == ModelSelectionMode::Auto
        && let Some(large) = selection.tiers.large.filter(|id| !id.is_empty())
    {
        return Ok(large);
    }
    Ok(resolve_effective_model(agent.model.as_deref()))
}
