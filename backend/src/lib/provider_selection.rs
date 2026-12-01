//! The one owner of which LLM and embedding provider the runtime uses, and of the
//! model ids that follow from it. `LLM_PROVIDER` and `EMBEDDING_PROVIDER` name a
//! built-in vendor, or an enabled extension's provider as `extension:<name>`. An
//! extension's models are known only once it loads, so these answer at the time of
//! the call.

use crate::config::{CONFIG, EXTENSION_PROVIDER_PREFIX};
use crate::services::extensions::extension_service::EXTENSION_SERVICE;
use crate::services::extensions::host::llm;

/// The selected LLM provider's name, as `LLM_PROVIDER` reads.
pub fn llm_provider_name() -> String {
    selected_name(
        CONFIG.llm_provider_extension.as_deref(),
        CONFIG.llm_provider.as_str(),
    )
}

fn selected_name(extension: Option<&str>, built_in: &str) -> String {
    match extension {
        Some(name) => format!("{EXTENSION_PROVIDER_PREFIX}{name}"),
        None => built_in.to_string(),
    }
}

/// The model of a chat turn when the agent names none. For an extension provider
/// it is the provider's default model, or "" while no enabled extension provides it.
pub fn chat_model_id() -> String {
    llm_model_id(&CONFIG.chat_model_id, |provider| provider.default_model)
}

/// The model of a classification or gate call.
pub fn classification_model_id() -> String {
    llm_model_id(&CONFIG.classification_model_id, |provider| {
        provider.classification_model
    })
}

/// `built_in` for a built-in vendor, else the model `pick` takes from the selected
/// extension provider.
fn llm_model_id(built_in: &str, pick: fn(llm::Provider) -> String) -> String {
    let Some(name) = CONFIG.llm_provider_extension.as_deref() else {
        return built_in.to_string();
    };
    EXTENSION_SERVICE
        .llm_provider(name)
        .map(|(_, provider)| pick(provider))
        .unwrap_or_default()
}

/// The selected embedding provider's name, as `EMBEDDING_PROVIDER` reads.
pub fn embedding_provider_name() -> String {
    selected_name(
        CONFIG.embedding_provider_extension.as_deref(),
        CONFIG.embedding_provider.as_str(),
    )
}

/// The embedding model; "" means embeddings are off. For an extension provider it
/// is the provider's default model, or "" while no enabled extension provides it.
pub fn embedding_model_id() -> String {
    let Some(name) = CONFIG.embedding_provider_extension.as_deref() else {
        return CONFIG.embedding_model_id.clone();
    };
    EXTENSION_SERVICE
        .embedding_provider(name)
        .map(|(_, provider)| provider.default_model)
        .unwrap_or_default()
}
