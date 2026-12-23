//! The Realtime API speaks pcm16 mono at 24 kHz. Prism may use 48 kHz, which
//! is converted 2:1.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use prism_extension::{Error, ErrorCode};
use serde_json::{Value, json};

const MODEL_RATE: u32 = 24_000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Rate {
    /// Prism's rate is the model's.
    Same,
    /// Prism's rate is twice the model's.
    Double,
}

impl Rate {
    pub(crate) fn new(sample_rate: u32) -> Result<Self, Error> {
        match sample_rate {
            MODEL_RATE => Ok(Self::Same),
            48_000 => Ok(Self::Double),
            rate => Err(Error::new(
                ErrorCode::InvalidInput,
                format!("unsupported sample rate {rate}: use 24000 or 48000"),
            )),
        }
    }

    /// Prism's audio at the model's rate: each pair of samples averaged.
    fn to_model(self, pcm: Vec<u8>) -> Vec<u8> {
        if self == Self::Same {
            return pcm;
        }
        pcm.as_chunks::<4>()
            .0
            .iter()
            .flat_map(|&[a, b, c, d]| {
                let first = i16::from_le_bytes([a, b]) as i32;
                let second = i16::from_le_bytes([c, d]) as i32;
                (((first + second) / 2) as i16).to_le_bytes()
            })
            .collect()
    }

    /// The model's audio at Prism's rate: each sample twice.
    fn to_prism(self, pcm: Vec<u8>) -> Vec<u8> {
        if self == Self::Same {
            return pcm;
        }
        pcm.as_chunks::<2>()
            .0
            .iter()
            .flat_map(|&[low, high]| [low, high, low, high])
            .collect()
    }
}

/// The `input_audio_buffer.append` event for Prism's audio.
pub(crate) fn append(rate: Rate, pcm: Vec<u8>) -> Value {
    json!({
        "type": "input_audio_buffer.append",
        "audio": STANDARD.encode(rate.to_model(pcm)),
    })
}

/// The model's audio in a base64 `delta`, at Prism's rate.
pub(crate) fn decode(rate: Rate, delta: &str) -> Result<Vec<u8>, Error> {
    STANDARD
        .decode(delta)
        .map(|pcm| rate.to_prism(pcm))
        .map_err(|error| Error::new(ErrorCode::Internal, format!("invalid audio: {error}")))
}

pub(crate) fn format() -> Value {
    json!({ "type": "audio/pcm", "rate": MODEL_RATE })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pcm(samples: &[i16]) -> Vec<u8> {
        samples
            .iter()
            .flat_map(|sample| sample.to_le_bytes())
            .collect()
    }

    #[test]
    fn converts_48_khz_to_24_khz_and_back() {
        let rate = Rate::new(48_000).unwrap();
        assert_eq!(rate.to_model(pcm(&[100, 200, -4, -6])), pcm(&[150, -5]));
        assert_eq!(rate.to_prism(pcm(&[7, -8])), pcm(&[7, 7, -8, -8]));
    }

    #[test]
    fn keeps_24_khz_and_refuses_other_rates() {
        let rate = Rate::new(24_000).unwrap();
        assert_eq!(rate.to_model(pcm(&[1, 2, 3])), pcm(&[1, 2, 3]));
        assert!(matches!(
            Rate::new(16_000),
            Err(Error {
                code: ErrorCode::InvalidInput,
                ..
            })
        ));
    }
}
