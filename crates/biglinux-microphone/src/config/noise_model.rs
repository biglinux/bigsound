// SPDX-License-Identifier: MIT

//! The native denoisers the microphone and output chains can run.

use std::path::Path;

use serde::{Deserialize, Serialize};

/// Stable identifier of a noise-reduction model.
///
/// Serialized as `u8` in `settings.json` and published as `biglinux.model` on the
/// running node; the numbers are the ones those already carry. A number this build
/// does not know reads as the default model.
///
/// # Examples
///
/// ```
/// use biglinux_microphone::config::noise_model::NoiseModel;
///
/// assert_eq!(NoiseModel::from(13), NoiseModel::Dpdfnet);
/// assert_eq!(NoiseModel::from(15), NoiseModel::VoiceIsolator);
/// assert_eq!(NoiseModel::from(4), NoiseModel::default());
/// ```
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "u8", into = "u8")]
pub enum NoiseModel {
    /// DeepFilterNet3 (W8A16): the lightest, with the Silero voice gate.
    #[default]
    Dfn3 = 11,
    /// DPDFNet-2 48 kHz HR (W8A16): keeps its own quiet floor.
    Dpdfnet = 13,
    /// Inworld Voice Isolator v1 realtime (int8): keeps the voice alone and
    /// removes everything else, quieter voices too; the heaviest by far, about
    /// four processor cores, from the optional voice-isolator-native package,
    /// and without a voice gate. Microphones only.
    VoiceIsolator = 15,
    /// The same network on a graphics card, through Vulkan, for a fraction of
    /// a processor core.
    VoiceIsolatorVulkan = 16,
}

impl From<u8> for NoiseModel {
    fn from(value: u8) -> Self {
        match value {
            13 => Self::Dpdfnet,
            15 => Self::VoiceIsolator,
            16 => Self::VoiceIsolatorVulkan,
            _ => Self::Dfn3,
        }
    }
}

impl From<NoiseModel> for u8 {
    fn from(model: NoiseModel) -> Self {
        model as Self
    }
}

impl NoiseModel {
    /// The denoisers a microphone runs.
    pub const ALL: [Self; 4] = [
        Self::Dfn3,
        Self::Dpdfnet,
        Self::VoiceIsolator,
        Self::VoiceIsolatorVulkan,
    ];

    /// Whether the plugin is DeepFilterNet3, which has the SNR gate, silence
    /// expander, floor curve and voice gate ports.
    #[must_use]
    pub fn is_dfn3(self) -> bool {
        self == Self::Dfn3
    }

    /// Whether the plugin is the Voice Isolator, on the processor or on a
    /// graphics card.
    #[must_use]
    pub fn is_voice_isolator(self) -> bool {
        matches!(self, Self::VoiceIsolator | Self::VoiceIsolatorVulkan)
    }

    /// Whether the plugin has the voice gate: the voice gate depth and
    /// sensitivity ports, and the gate's hold in its delay.
    #[must_use]
    pub fn has_voice_gate(self) -> bool {
        !self.is_voice_isolator()
    }

    /// The model a chain plays for this choice: the Voice Isolator only while
    /// it removes noise (`denoising`), its plugin is installed and this
    /// processor runs it, else DFN3, which passes the voice through at 0 dB
    /// for a fraction of its cost.
    #[must_use]
    pub fn played(self, denoising: bool) -> Self {
        if self.is_voice_isolator() && !(denoising && self.plugin_available()) {
            Self::Dfn3
        } else {
            self
        }
    }

    /// The word the command line takes and prints for this model.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Self::Dfn3 => "dfn3",
            Self::Dpdfnet => "dpdfnet",
            Self::VoiceIsolator => "voice-isolator",
            Self::VoiceIsolatorVulkan => "voice-isolator-vulkan",
        }
    }

    /// The model `word` names.
    #[must_use]
    pub fn parse(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|model| model.word() == word)
    }

    /// The voice sensitivity a chain starts with on this model and takes when
    /// it switches to it, chosen by ear: DPDFNet, attenuating noise by up to
    /// 48 dB, quiets the pauses itself, so its gate hears voices readily and
    /// keeps faint words; DFN3, up to 30 dB, leaves its gate the pauses to
    /// mute. The Voice Isolator has no gate and keeps DFN3's, for the chain
    /// that plays DFN3 in its place.
    #[must_use]
    pub fn voice_sensitivity(self) -> u8 {
        match self {
            Self::Dfn3 | Self::VoiceIsolator | Self::VoiceIsolatorVulkan => 3,
            Self::Dpdfnet => 1,
        }
    }

    /// The plugin's delay at 48 kHz with its voice gate off, in samples:
    /// measured by correlation through it with attenuation disabled (DPDFNet
    /// and the Voice Isolator also declare it on their latency port, the
    /// Voice Isolator's at its default look-ahead of 20 ms).
    #[must_use]
    pub fn delay_samples(self) -> u32 {
        match self {
            Self::Dfn3 => 1919,
            Self::Dpdfnet => 2880,
            Self::VoiceIsolator | Self::VoiceIsolatorVulkan => 3007,
        }
    }

    /// The attenuation cap for `strength` 0..=1, in 0.1 dB steps. Equal steps
    /// remove equal shares of the noise's loudness (10 dB halves it), so half
    /// strength leaves about half the background, where a cap linear in dB would
    /// leave a fifth on DPDFNet. Full strength is the model's cap: 30 dB for
    /// DFN3, 48 dB for DPDFNet. Past it the model only erases the soft
    /// parts of words it takes for noise; the voice gate mutes pauses. The
    /// Voice Isolator's 100 dB is its voice alone.
    #[must_use]
    pub fn attenuation_db(self, strength: f32) -> f64 {
        let strength = if strength.is_nan() {
            0.0
        } else {
            strength.clamp(0.0, 1.0)
        };
        let full_db = match self {
            Self::Dfn3 => 30.0,
            Self::Dpdfnet => 48.0,
            Self::VoiceIsolator | Self::VoiceIsolatorVulkan => 100.0,
        };
        let full_loudness = 2.0_f64.powf(-full_db / 10.0);
        let loudness = 1.0 - f64::from(strength) * (1.0 - full_loudness);
        (-100.0 * loudness.log2()).round() / 10.0
    }

    /// The plugin's shared object and LADSPA label.
    #[must_use]
    pub fn plugin_and_label(self) -> (&'static str, &'static str) {
        match self {
            Self::Dfn3 => (
                "/usr/lib/ladspa/libdfn3_ladspa.so",
                "deep_filter_net3_rs_mono",
            ),
            Self::Dpdfnet => (
                "/usr/lib/ladspa/libdpdfnet_native.so",
                "dpdfnet_native_48hr",
            ),
            Self::VoiceIsolator => (
                "/usr/lib/ladspa/libvoice_isolator.so",
                "voice_isolator_native",
            ),
            Self::VoiceIsolatorVulkan => (
                "/usr/lib/ladspa/libvoice_isolator.so",
                "voice_isolator_vulkan",
            ),
        }
    }

    /// Whether the plugin file is present on disk right now (one `stat`), and
    /// for the Voice Isolator, whose plugin refuses any other, whether this
    /// processor has AVX2 and FMA, and F16C on a graphics card. Whether there
    /// is a graphics card it runs on takes far longer to tell:
    /// `bigsound_core::microphone_chains::voice_isolator_gpu`.
    #[must_use]
    pub fn plugin_available(self) -> bool {
        let isolates =
            || std::is_x86_feature_detected!("avx2") && std::is_x86_feature_detected!("fma");
        let runs = match self {
            Self::Dfn3 | Self::Dpdfnet => true,
            Self::VoiceIsolator => isolates(),
            Self::VoiceIsolatorVulkan => isolates() && std::is_x86_feature_detected!("f16c"),
        };
        runs && Path::new(self.plugin_and_label().0).is_file()
    }
}

#[cfg(test)]
mod tests {
    use super::NoiseModel;

    #[test]
    fn models_round_trip_unknown_reads_default() {
        for model in NoiseModel::ALL {
            let json = serde_json::to_string(&model).unwrap();
            assert_eq!(serde_json::from_str::<NoiseModel>(&json).unwrap(), model);
            assert_eq!(NoiseModel::parse(model.word()), Some(model));
        }
        assert_eq!(serde_json::to_string(&NoiseModel::Dpdfnet).unwrap(), "13");
        assert_eq!(
            serde_json::to_string(&NoiseModel::VoiceIsolator).unwrap(),
            "15"
        );
        assert_eq!(
            serde_json::to_string(&NoiseModel::VoiceIsolatorVulkan).unwrap(),
            "16"
        );
        for removed in ["0", "4", "10", "12", "14", "99"] {
            assert_eq!(
                serde_json::from_str::<NoiseModel>(removed).unwrap(),
                NoiseModel::Dfn3
            );
        }
    }

    // The Voice Isolator runs only while it removes noise and can run here;
    // every other choice plays as chosen.
    #[test]
    fn voice_isolator_plays_only_while_denoising() {
        for model in [NoiseModel::VoiceIsolator, NoiseModel::VoiceIsolatorVulkan] {
            assert_eq!(model.played(false), NoiseModel::Dfn3);
            assert_eq!(model.played(true) == model, model.plugin_available());
        }
        for model in [NoiseModel::Dfn3, NoiseModel::Dpdfnet] {
            assert_eq!((model.played(false), model.played(true)), (model, model));
        }
    }
}
