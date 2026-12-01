//! A dictation: the client's microphone in, the words the provider heard out, and nothing
//! spoken back. A provider opens one with `RealtimeProvider::open_dictation`.

use std::sync::Arc;

use async_trait::async_trait;

/// One dictation. Every method is safe in every state: the client streams from the moment
/// the user presses, before the upstream has answered, and a cancel ends it wherever it is.
#[async_trait]
pub trait Dictation: Send + Sync {
    /// Open the upstream. Answers `true` once it is ready, and `false` when the dictation
    /// ended first, having told the client why if it failed.
    async fn start(&self) -> bool;
    /// Audio from the client, pcm16 mono at `REALTIME_SAMPLE_RATE`.
    fn push_audio(&self, pcm: &[u8]);
    /// The user let go: transcribe what was sent.
    fn commit(&self);
    fn cancel(&self, reason: DictationCancelReason);
}

/// How the session answers the client that asked for it.
pub trait DictationSignal: Send + Sync {
    /// The upstream accepted the session; audio the client sends now is transcribed.
    fn ready(&self);
    /// Text of the transcript so far, in pieces, as the transcriber produces it.
    fn delta(&self, text: &str);
    /// The whole transcript. Empty when the recording had no speech in it.
    fn result(&self, text: &str);
    fn error(&self, message: &str);
}

#[derive(Clone)]
pub struct DictationOptions {
    pub user_id: String,
    pub signal: Arc<dyn DictationSignal>,
    /// Called once, when the session has ended by any path.
    pub on_end: Option<Arc<dyn Fn() + Send + Sync>>,
    /// The limits below are shortened by tests only.
    pub max_audio_ms: Option<u64>,
    pub connect_timeout_ms: Option<u64>,
    pub result_timeout_ms: Option<u64>,
}

/// Why a client ended a dictation it no longer wants.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DictationCancelReason {
    #[default]
    Cancelled,
    Disconnected,
}
