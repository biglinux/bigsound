//! The compressor's settings: a switch and an intensity.

use serde::{Deserialize, Serialize};

pub use crate::config::dynamics::COMPRESSOR_INTENSITY_DEFAULT;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CompressorConfig {
    pub enabled: bool,
    pub intensity: f32,
}

impl Default for CompressorConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            intensity: COMPRESSOR_INTENSITY_DEFAULT,
        }
    }
}
