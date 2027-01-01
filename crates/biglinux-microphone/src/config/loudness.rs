//! What BigLoud plays of the settings: the compressor and gain safety.

use serde::{Deserialize, Serialize};

/// Phrases 14 dB apart come out about 7 dB apart.
const COMPRESSOR_INTENSITY_DEFAULT: f32 = 0.5;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CompressorConfig {
    pub enabled: bool,
    pub intensity: f32,
}

impl Default for CompressorConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            intensity: COMPRESSOR_INTENSITY_DEFAULT,
        }
    }
}

/// Whether BigLoud's true-peak limiter ends the graph. The equalizer and the
/// compressor can lift a sample past full scale: it lowers the sound around
/// such a peak and keeps the level the person set everywhere else.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GainSafety {
    #[default]
    Automatic,
    Unrestricted,
}
