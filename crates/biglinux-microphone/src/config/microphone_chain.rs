//! One microphone's own chain: the sections of the settings that make up
//! the filters of a microphone's graph, which BigSound keeps for each
//! microphone tuned apart (see [`bigsound_core::microphone_chains`]). The
//! rest of the settings, echo cancellation, the voice gate and the master
//! switch among them, stay the app's for every microphone.

use bigsound_core::microphone_chains::{Chain, ChainView, SharedView};
use serde::{Deserialize, Serialize};

use super::{AppSettings, CompressorConfig, EqualizerConfig, NoiseReductionConfig};

/// The chain's sections, as the settings name them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MicrophoneChain {
    pub noise_reduction: NoiseReductionConfig,
    pub compressor: CompressorConfig,
    pub equalizer: EqualizerConfig,
    /// The chain keeps no voice sensitivity, as one written before it had
    /// its own: the app's applies.
    #[serde(skip)]
    pub shared_sensitivity: bool,
}

impl MicrophoneChain {
    /// The chain `settings` hold.
    #[must_use]
    pub fn of(settings: &AppSettings) -> Self {
        Self {
            noise_reduction: settings.noise_reduction.clone(),
            compressor: settings.compressor,
            equalizer: settings.equalizer.clone(),
            shared_sensitivity: false,
        }
    }

    /// `settings` with this chain in place of theirs; the voice gate's
    /// depth, which only the command line sets, stays theirs, and so does
    /// the sensitivity of a chain that keeps none.
    #[must_use]
    pub fn over(&self, settings: &AppSettings) -> AppSettings {
        let shared = &settings.noise_reduction;
        let voice_sensitivity = if self.shared_sensitivity {
            shared.voice_sensitivity
        } else {
            self.noise_reduction.voice_sensitivity
        };
        AppSettings {
            noise_reduction: NoiseReductionConfig {
                voice_gate_depth_db: shared.voice_gate_depth_db,
                voice_sensitivity,
                ..self.noise_reduction.clone()
            },
            compressor: self.compressor,
            equalizer: self.equalizer.clone(),
            ..settings.clone()
        }
    }

    /// The chain BigSound keeps, read as the settings file is.
    ///
    /// # Errors
    ///
    /// When a section holds a value of the wrong type.
    pub fn parse(chain: &Chain) -> Result<Self, String> {
        let mut parsed: Self = serde_json::from_value(serde_json::Value::Object(chain.clone()))
            .map_err(|e| e.to_string())?;
        parsed.equalizer.normalize();
        parsed.shared_sensitivity = chain
            .get("noise_reduction")
            .and_then(serde_json::Value::as_object)
            .is_none_or(|noise| !noise.contains_key("voice_sensitivity"));
        Ok(parsed)
    }

    /// The chain as BigSound keeps it. Through text, as the settings file
    /// is written: `to_value` widens an `f32` 0.4 to 0.4000000059604645.
    #[must_use]
    pub(crate) fn to_chain(&self) -> Chain {
        let text = serde_json::to_string(self).expect("sections of numbers, text and switches");
        serde_json::from_str(&text).expect("a struct of sections is an object")
    }

    /// The chain in the words and values the command line's `set` takes.
    #[must_use]
    pub fn view(&self, own: bool) -> ChainView {
        let percent = |part: f32| (part.clamp(0.0, 1.0) * 100.0).round() as u8;
        ChainView {
            own,
            denoiser: self.noise_reduction.enabled,
            model: self.noise_reduction.model.word().to_owned(),
            mic_intensity: percent(self.noise_reduction.strength),
            only_my_voice: self.noise_reduction.only_my_voice,
            voice_sensitivity: self.noise_reduction.voice_sensitivity,
            pause_in_silence: self.noise_reduction.pause_in_silence,
            compressor: self.compressor.enabled,
            compressor_intensity: percent(self.compressor.intensity),
            mic_equalizer: self.equalizer.enabled,
            mic_eq_preset: self.equalizer.preset.clone(),
            mic_eq_points: self.equalizer.points.clone(),
            mic_eq_custom: self.equalizer.custom.clone(),
            mic_eq_auto_volume: self.equalizer.auto_volume,
            mic_eq_automatic: self.equalizer.automatic,
            mic_eq_learned: Vec::new(),
        }
    }
}

/// The settings every microphone without its own chain follows, in the
/// words and values the command line's `set` takes.
#[must_use]
pub fn shared_view(settings: &AppSettings) -> SharedView {
    SharedView {
        mic: !settings.mic_bypass,
        echo: settings.echo_cancel.mode.word().to_owned(),
        limiter: settings.gain_safety == super::GainSafety::Automatic,
        dfn3_tuned: settings.noise_reduction.model.is_dfn3()
            && settings.noise_reduction.dfn3_tuned(),
        chain: MicrophoneChain::of(settings).view(false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bigsound_core::microphone_chains::voice_points;
    use serde_json::json;

    #[test]
    fn chain_round_trips_over_settings() {
        let mut settings = AppSettings::default();
        settings.compressor.enabled = true;
        settings.equalizer.points[3].gain = 4.0;
        settings.noise_reduction.strength = 0.4;
        let chain = MicrophoneChain::of(&settings);
        let kept = chain.to_chain();
        assert_eq!(MicrophoneChain::parse(&kept).unwrap(), chain);
        assert_eq!(kept["noise_reduction"]["strength"], 0.4);

        let mut global = AppSettings {
            mic_bypass: true,
            ..AppSettings::default()
        };
        global.echo_cancel.mode = crate::config::EchoMode::Always;
        let over = chain.over(&global);
        assert!(over.compressor.enabled && over.mic_bypass);
        assert_eq!(over.echo_cancel.mode, crate::config::EchoMode::Always);
        assert_eq!(over.equalizer.points[3].gain, 4.0);
    }

    /// Guards: persisted data: a chain that keeps no voice sensitivity, as
    /// one written before it had its own, plays the app's; one written since
    /// plays its own.
    #[test]
    fn chain_without_sensitivity_follows_the_app() {
        let mut every = AppSettings::default();
        every.noise_reduction.voice_sensitivity = 5;
        let kept = MicrophoneChain::of(&AppSettings::default()).to_chain();
        let mut legacy = kept.clone();
        legacy["noise_reduction"]
            .as_object_mut()
            .unwrap()
            .remove("voice_sensitivity");
        let sensitivity = |chain: &Chain| {
            MicrophoneChain::parse(chain)
                .unwrap()
                .over(&every)
                .noise_reduction
                .voice_sensitivity
        };
        assert_eq!(sensitivity(&legacy), 5);
        assert_eq!(sensitivity(&kept), 3);
    }

    /// A chain plays its own model and voice detection, and the gate's depth
    /// the command line set for every microphone.
    #[test]
    fn own_chain_shares_gate_depth() {
        let own = AppSettings::default();
        let chain = MicrophoneChain::of(&own);
        let mut every = AppSettings::default();
        every.noise_reduction.model = crate::config::NoiseModel::Dpdfnet;
        every.noise_reduction.voice_sensitivity = 5;
        every.noise_reduction.voice_gate_depth_db = 20;
        let over = chain.over(&every).noise_reduction;
        assert_eq!(over.model, crate::config::NoiseModel::Dfn3);
        assert_eq!(over.voice_sensitivity, 3, "the chain's own");
        assert_eq!(over.voice_gate_depth_db, 20);
    }

    #[test]
    fn parse_refuses_mistyped_fills_missing() {
        let chain = |value: serde_json::Value| value.as_object().unwrap().clone();
        assert!(
            MicrophoneChain::parse(&chain(json!({ "compressor": { "enabled": "yes" } }))).is_err()
        );
        let partial =
            MicrophoneChain::parse(&chain(json!({ "compressor": { "enabled": true } }))).unwrap();
        assert!(partial.compressor.enabled);
        assert_eq!(partial.noise_reduction, NoiseReductionConfig::default());
        let short = MicrophoneChain::parse(&chain(json!({ "equalizer": {
            "points": [{ "freq": 100.0, "q": 1.0, "gain": 3.0 }]
        } })))
        .unwrap();
        assert_eq!(short.equalizer.points, voice_points());
    }

    /// A chain saved while the microphone had a high-pass, a volume gate and
    /// a de-esser reads as the same chain without them.
    #[test]
    fn parse_drops_retired_sections() {
        let compressor = json!({ "enabled": true, "intensity": 0.5 });
        let saved = json!({
            "noise_reduction": { "strength": 0.4 },
            "gate": { "enabled": true, "intensity": 40 },
            "compressor": compressor,
            "hpf": { "enabled": true, "frequency": 120.0 },
            "deesser": { "enabled": true, "intensity": 0.5 },
        });
        let without = json!({ "noise_reduction": { "strength": 0.4 }, "compressor": compressor });
        let parse =
            |value: serde_json::Value| MicrophoneChain::parse(value.as_object().unwrap()).unwrap();
        let chain = parse(saved);
        assert_eq!(chain, parse(without));
        let kept = chain.to_chain();
        assert!(
            ["gate", "hpf", "deesser"]
                .iter()
                .all(|section| !kept.contains_key(*section))
        );
    }

    /// The view's percentages are what `set` took: compressor 0.25 reads
    /// 25, strength 0.4 reads 40.
    #[test]
    fn view_reads_in_set_words() {
        let mut chain = MicrophoneChain::default();
        chain.compressor.intensity = 0.25;
        chain.noise_reduction.strength = 0.4;
        chain.noise_reduction.model = crate::config::NoiseModel::Dpdfnet;
        let view = chain.view(true);
        assert!(view.own);
        assert_eq!(
            (
                view.compressor_intensity,
                view.mic_intensity,
                view.model.as_str()
            ),
            (25, 40, "dpdfnet")
        );
        assert_eq!(view.mic_eq_points, voice_points());
    }

    /// Oracle: `set mic off` sets `mic_bypass`, and each echo word `set`
    /// takes reads back as itself.
    #[test]
    fn shared_view_reads_in_set_words() {
        let mut settings = AppSettings {
            mic_bypass: true,
            ..AppSettings::default()
        };
        settings.compressor.enabled = true;
        for word in bigsound_core::microphone_chains::ECHO_MODES {
            settings.echo_cancel.mode = crate::config::EchoMode::parse(word).unwrap();
            let view = shared_view(&settings);
            assert_eq!((view.mic, view.echo.as_str()), (false, word));
            assert!(view.chain.compressor && !view.chain.own);
        }
        assert!(shared_view(&AppSettings::default()).mic);
    }

    /// Oracle: the microphone window offered Restore for DFN3 once any of
    /// these differed from its defaults, and never on DPDFNet.
    #[test]
    fn shared_view_tells_dfn3_tunings() {
        let tuned = |change: fn(&mut crate::config::NoiseReductionConfig)| {
            let mut settings = AppSettings::default();
            change(&mut settings.noise_reduction);
            shared_view(&settings).dfn3_tuned
        };
        assert!(!tuned(|_| {}));
        assert!(tuned(|nr| nr.min_snr_override_db = Some(-10.0)));
        assert!(tuned(|nr| nr.post_filter_beta = 0.02));
        assert!(tuned(|nr| nr.startup_mute_ms = 0));
        assert!(!tuned(|nr| {
            nr.post_filter_beta = 0.02;
            nr.model = crate::config::NoiseModel::Dpdfnet;
        }));
    }
}
