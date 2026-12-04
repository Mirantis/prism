//! The Realtime provider `REALTIME_PROVIDER` selects, one per process. A new provider
//! is one folder plus one entry in `create`; any other name selects an extension's
//! provider (`services/extensions/realtime_adapter.rs`).

use std::sync::LazyLock;

use crate::config::{CONFIG, RealtimeProviderName};
use crate::lib::realtime_providers::openai_live::openai_live_provider::OpenAiLiveProvider;
use crate::lib::realtime_providers::openai_realtime::openai_realtime_provider::OpenAiRealtimeProvider;
use crate::lib::realtime_providers::realtime_provider::RealtimeProvider;
use crate::services::extensions::realtime_adapter::ExtensionRealtimeProvider;

static PROVIDER: LazyLock<Box<dyn RealtimeProvider>> =
    LazyLock::new(|| match CONFIG.realtime_provider_extension.as_deref() {
        Some(name) => Box::new(ExtensionRealtimeProvider::new(name)),
        None => create(CONFIG.realtime_provider),
    });

pub fn get_realtime_provider() -> &'static dyn RealtimeProvider {
    PROVIDER.as_ref()
}

/// Whether the voice model takes its own turns. Only `openai-realtime` gates the
/// utterances that reach the model.
pub fn model_takes_turns() -> bool {
    CONFIG.realtime_provider_extension.is_some()
        || CONFIG.realtime_provider != RealtimeProviderName::OpenaiRealtime
}

fn create(name: RealtimeProviderName) -> Box<dyn RealtimeProvider> {
    match name {
        RealtimeProviderName::OpenaiRealtime => Box::new(OpenAiRealtimeProvider),
        RealtimeProviderName::OpenaiLive => Box::new(OpenAiLiveProvider),
    }
}
