//! Audio between the rate a transport speaks and the 24 kHz a voice model speaks.
//!
//! A browser on a virtual audio device speaks 48 kHz; a transport that already speaks
//! the model's 24 kHz makes both directions identity.

use parking_lot::Mutex;

use crate::services::meeting::resampler::{
    Downsampler, MEETING_SAMPLE_RATE, REALTIME_SAMPLE_RATE, Upsampler,
};

pub struct ModelAudio {
    /// Only `MEETING_SAMPLE_RATE` and `REALTIME_SAMPLE_RATE` are accepted: the resampler
    /// is a fixed 2:1 decimation, so any other rate would need a converter that is not
    /// here, and silently accepting it would change pitch rather than fail.
    passthrough: bool,
    downsampler: Mutex<Downsampler>,
    upsampler: Mutex<Upsampler>,
}

impl ModelAudio {
    /// Fails with `A voice conversation speaks 48000 or 24000 Hz, not {rate}` for any
    /// other rate.
    pub fn new(rate: u32) -> anyhow::Result<Self> {
        if rate != MEETING_SAMPLE_RATE && rate != REALTIME_SAMPLE_RATE {
            anyhow::bail!(
                "A voice conversation speaks {} or {} Hz, not {}",
                MEETING_SAMPLE_RATE,
                REALTIME_SAMPLE_RATE,
                rate
            );
        }
        Ok(Self {
            passthrough: rate == REALTIME_SAMPLE_RATE,
            downsampler: Mutex::new(Downsampler::new()),
            upsampler: Mutex::new(Upsampler::new()),
        })
    }

    /// Captured audio on its way to the model.
    pub fn to_model(&self, pcm: &[u8]) -> Vec<u8> {
        if self.passthrough {
            pcm.to_vec()
        } else {
            self.downsampler.lock().process(pcm)
        }
    }

    /// Model speech on its way to playback.
    #[allow(clippy::wrong_self_convention)] // Read as "audio from the model".
    pub fn from_model(&self, pcm24k: &[u8]) -> Vec<u8> {
        if self.passthrough {
            pcm24k.to_vec()
        } else {
            self.upsampler.lock().process(pcm24k)
        }
    }
}
