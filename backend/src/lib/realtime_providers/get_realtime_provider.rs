//! The Realtime provider `REALTIME_PROVIDER` selects, one per process. A new provider
//! is one folder plus one entry in `create`.

use std::sync::LazyLock;

use crate::config::{CONFIG, RealtimeProviderName};
use crate::lib::realtime_providers::openai_live::openai_live_provider::OpenAiLiveProvider;
use crate::lib::realtime_providers::openai_realtime::openai_realtime_provider::OpenAiRealtimeProvider;
use crate::lib::realtime_providers::realtime_provider::RealtimeProvider;

static PROVIDER: LazyLock<Box<dyn RealtimeProvider>> =
    LazyLock::new(|| create(CONFIG.realtime_provider));

pub fn get_realtime_provider() -> &'static dyn RealtimeProvider {
    PROVIDER.as_ref()
}

fn create(name: RealtimeProviderName) -> Box<dyn RealtimeProvider> {
    match name {
        RealtimeProviderName::OpenaiRealtime => Box::new(OpenAiRealtimeProvider),
        RealtimeProviderName::OpenaiLive => Box::new(OpenAiLiveProvider),
    }
}
