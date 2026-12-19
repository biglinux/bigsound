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
            enabled: true,
            intensity: COMPRESSOR_INTENSITY_DEFAULT,
        }
    }
}

impl CompressorConfig {
    /// BigLoud's amount for this compressor: 0.2 to 1 from the intensity
    /// (ratio 1 + 5 × amount), 0 (unity) while off.
    #[must_use]
    pub fn amount(&self) -> f32 {
        if !self.enabled {
            return 0.0;
        }
        let intensity = if self.intensity.is_nan() {
            0.0
        } else {
            self.intensity.clamp(0.0, 1.0)
        };
        0.2 + 0.8 * intensity
    }
}
