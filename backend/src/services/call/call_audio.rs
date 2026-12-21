//! The sound devices of the agent's desktop, as a call uses them.
//!
//! Every program on the desktop plays into one virtual speaker and records from one
//! virtual microphone, so a call needs nothing from the call app: it hears the speaker,
//! speaks into the microphone, and reads which program records that microphone.

use std::sync::Arc;

use async_trait::async_trait;

use crate::services::meeting::audio_playback::PlaybackSink;
use crate::services::meeting::audio_stack::{
    AudioStack, AudioStackHandles, CaptureHandler, LostHandler,
};

/// Removes a handler a call added.
pub type Unsubscribe = Box<dyn FnOnce() + Send>;

#[async_trait]
pub trait CallAudio: Send + Sync {
    /// Everything the desktop plays, 48 kHz pcm16 mono, silence included.
    fn on_capture(&self, handler: CaptureHandler) -> Unsubscribe;
    /// The desktop's capture or playback died. Told at once when it died already.
    fn on_lost(&self, handler: LostHandler) -> Unsubscribe;
    /// The microphone every program on the desktop records, 48 kHz pcm16 mono.
    fn playback_sink(&self) -> Arc<dyn PlaybackSink>;
    /// Whether a program records the microphone now.
    async fn is_mic_captured(&self) -> bool;
    /// Wait up to `timeout_ms` for a program to record it.
    async fn wait_for_mic_capture(&self, timeout_ms: u64) -> bool;
    /// The program recording it, or `None`.
    async fn mic_client(&self) -> Option<String>;
}

/// The runtime's own desktop.
pub struct DesktopAudio {
    pub handles: Arc<AudioStackHandles>,
    pub stack: Arc<AudioStack>,
}

#[async_trait]
impl CallAudio for DesktopAudio {
    fn on_capture(&self, handler: CaptureHandler) -> Unsubscribe {
        let subscription = (self.handles.on_capture)(handler);
        Box::new(move || subscription.cancel())
    }

    fn on_lost(&self, handler: LostHandler) -> Unsubscribe {
        let subscription = (self.handles.on_lost)(handler);
        Box::new(move || subscription.cancel())
    }

    fn playback_sink(&self) -> Arc<dyn PlaybackSink> {
        self.handles.playback_sink.clone()
    }

    async fn is_mic_captured(&self) -> bool {
        self.stack.is_mic_captured().await
    }

    async fn wait_for_mic_capture(&self, timeout_ms: u64) -> bool {
        self.stack.wait_for_mic_capture(timeout_ms).await
    }

    async fn mic_client(&self) -> Option<String> {
        self.stack.mic_client().await
    }
}
