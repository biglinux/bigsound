//! Audio-processing configuration sections.
//!
//! Each struct is a section of `settings.json`. All fields carry
//! `#[serde(default)]` so missing keys fall back to the constants below,
//! letting new fields ship without breaking existing files.

use std::collections::BTreeMap;

use crate::config::AppSettings;
use crate::config::dynamics::GateDerived;
pub use crate::config::noise_model::NoiseModel;
use serde::{Deserialize, Serialize};

// Noise reduction

pub const STRENGTH_DEFAULT: f32 = 1.0;
/// Attenuation of the DeepFilterNet3 voice gate while nobody speaks, in dB.
pub const VOICE_GATE_DEPTH_DEFAULT: u8 = 40;
/// 60 dB and more mutes completely; the plugin accepts more, which changes nothing.
pub const VOICE_GATE_DEPTH_MAX: u8 = 60;
pub use bigsound_core::microphone_chains::VOICE_SENSITIVITY_MAX;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NoiseReductionConfig {
    pub enabled: bool,
    pub model: NoiseModel,
    /// How much noise to remove, 0..=1; mapped to the plugin's attenuation limit.
    pub strength: f32,
    /// Attenuation of the voice gate, which silences the denoiser's output
    /// while its Silero detector hears no speech, in dB. Only the command line
    /// sets it.
    pub voice_gate_depth_db: u8,
    /// How readily the gate's detector hears a voice, 1..=5 (3 = normal).
    pub voice_sensitivity: u8,
    /// The Voice Isolator's network rests while its detector hears no speech.
    pub pause_in_silence: bool,
    /// How hard the plugin's silence expander ducks the residual floor in pauses,
    /// in dB (0 = off). The plugin caps it by the attenuation limit.
    pub silence_depth: u8,
    /// Optional independent LSNR gate calibration. None preserves the legacy
    /// depth mapping; this is an SNR estimate, not a speech probability.
    pub min_snr_override_db: Option<f32>,
    /// Existing DFN spectral post-filter, beta 0 = off. Start A/B at 0.02,
    /// not at 100%: this may remove residual noise AND weaken speech details.
    pub post_filter_beta: f32,
    /// DFN activation-only startup mute, not algorithmic latency. Changing it
    /// requires a reload; retain 1000 ms until the short-onset preset is tested.
    pub startup_mute_ms: u16,
    /// Optional per-frequency "silence floor" curve (dBFS) drawn by the user over
    /// the spectrum. `None` = the scalar pause gate only (default). `Some` sends the
    /// 10 anchor thresholds to the DFN plugin's floor ports; the processed spectrum
    /// must rise above the curve (per band) to leave silence. It only *tightens*
    /// muting (AND-ed with the model gate), and is pushed live like the other
    /// controls (no reload).
    pub silence_curve_db: Option<[f32; SILENCE_ANCHORS]>,
    /// Only my voice: VoxLock after the noise filter, or alone while it is
    /// off, keeps the voice recorded in the voice file and removes other
    /// voices. A microphone's only, from an optional package.
    pub only_my_voice: bool,
}

/// Speech peak (dBFS) a calibration pass levels the microphone to. Not LUFS and
/// not a volume fraction: it is the sustained sample-peak level of the speaking
/// voice, with headroom left for transients. At -9 dBFS the loudest syllables
/// of recorded speech reach the top of the meter's Good level.
pub const CALIBRATION_TARGET_DBFS: f32 = -9.0;

/// What a calibration left behind for one capture device.
///
/// A calibration is a decision the person made once, out loud, about this
/// microphone in this room: it is not live state and nothing here changes while
/// they talk. A continuous controller cannot tell its owner from a television
/// in the next room; a short pass needs no such judgment, because the person
/// is speaking into the microphone on purpose for the few seconds it lasts.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct DeviceCalibration {
    /// Capture volume the quick pass settled on (the `wpctl` fraction, 0..=3).
    pub volume: f32,
    /// Whether the level daemon moves the volume; `None` while nobody chose
    /// (see [`MicCalibrationConfig::follows`]).
    pub automatic: Option<bool>,
    /// The limits the daemon moves inside, drawn by hand or by the two-point
    /// pass: speaking far away sets the loud end, speaking close the quiet
    /// one. Both or neither: one bound alone describes no window.
    pub min_volume: Option<f32>,
    pub max_volume: Option<f32>,
    /// What this person's voice looked like while it was being measured, so a
    /// daemon can apply a conservative heuristic, not identify a speaker.
    ///
    /// Two numbers per axis, the quietest and the loudest across every situation
    /// measured in the round. `voice_dbfs` is the level referred to unity gain,
    /// so it says what reaches the capsule rather than where the knob happened
    /// to be. `voice_tilt_db` is the energy above 2 kHz minus the energy below
    /// it (legacy mean-log-band index, not integrated energy). Microphone
    /// response, EQ, distance and room acoustics can all change this index; it
    /// does not reliably distinguish an owner from television or other voices.
    ///
    /// `voice_denoised` says which signal was measured: the output of the
    /// noise filter alone, which a pass plays (see
    /// [`publish_for_calibration`](crate::services::mirror::publish_for_calibration)),
    /// or the raw device, where BigSound's script does not reach. Files
    /// written without it hold a voice measured through the person's own
    /// chain, by gains nothing records: it bounds nothing (see
    /// [`Self::voice_profile`]).
    pub voice_low_dbfs: Option<f32>,
    pub voice_high_dbfs: Option<f32>,
    pub voice_tilt_low_db: Option<f32>,
    pub voice_tilt_high_db: Option<f32>,
    pub voice_denoised: Option<bool>,
    /// The meter field of releases older than `voice_denoised`, which keep
    /// it across saves: a value means such a release measured the voice
    /// last, and it bounds nothing. A round here writes it empty, so those
    /// releases read no voice either.
    pub(crate) voice_metered_filtered: Option<bool>,
}

/// What a calibration pass observed about the voice itself.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VoiceEvidence {
    /// Speaking level referred to unity gain, in dBFS.
    pub dbfs: f32,
    /// Legacy difference of mean log-band magnitudes above/below 2 kHz;
    /// not integrated energy, distance or speaker identity.
    pub tilt_db: f32,
    /// True when the output of the noise filter alone was the signal
    /// measured, false for the raw device.
    pub denoised: bool,
}

impl DeviceCalibration {
    /// Start a round of measurements: this is the everyday volume now, and any
    /// window an earlier round left behind is gone.
    ///
    /// A window is a claim about the places measured in *one* round. Keeping the
    /// previous one lets a measurement nobody remembers taking decide how far
    /// the level may travel, which is how a single measurement came to be
    /// reported on screen as a window from 300% to 300%.
    ///
    /// The microphone `name`, whose calibration this is, stays leveled where
    /// the previous window alone turned that on.
    pub fn start_round(&mut self, name: &str, volume: f32, voice: Option<VoiceEvidence>) {
        let leveled = self.leveled(name);
        *self = Self {
            volume,
            automatic: self.automatic,
            ..Self::default()
        };
        self.stay_leveled(name, leveled);
        if let Some(voice) = voice {
            self.voice_low_dbfs = Some(voice.dbfs);
            self.voice_high_dbfs = Some(voice.dbfs);
            self.voice_tilt_low_db = Some(voice.tilt_db);
            self.voice_tilt_high_db = Some(voice.tilt_db);
            self.voice_denoised = Some(voice.denoised);
        }
    }

    /// Another place the same person speaks from: stretch the window to hold it.
    ///
    /// The first measurement of the round is a place too, so the window starts
    /// around the volume it settled on. Only the quietest and the loudest place
    /// matter (everything between them is inside the window already), so any
    /// number of places can be added and none of them has to be named.
    pub fn add_place(&mut self, volume: f32, voice: Option<VoiceEvidence>) {
        self.min_volume = Some(self.min_volume.unwrap_or(self.volume).min(volume));
        self.max_volume = Some(self.max_volume.unwrap_or(self.volume).max(volume));
        let Some(voice) = voice else { return };
        // A situation measured under the other meter is not comparable with
        // what the round already holds; it replaces rather than widens, and
        // says so.
        if self.voice_denoised != Some(voice.denoised) || self.voice_metered_filtered.is_some() {
            self.voice_low_dbfs = None;
            self.voice_high_dbfs = None;
            self.voice_tilt_low_db = None;
            self.voice_tilt_high_db = None;
        }
        self.voice_metered_filtered = None;
        self.voice_denoised = Some(voice.denoised);
        self.voice_low_dbfs = Some(self.voice_low_dbfs.unwrap_or(voice.dbfs).min(voice.dbfs));
        self.voice_high_dbfs = Some(self.voice_high_dbfs.unwrap_or(voice.dbfs).max(voice.dbfs));
        self.voice_tilt_low_db = Some(
            self.voice_tilt_low_db
                .unwrap_or(voice.tilt_db)
                .min(voice.tilt_db),
        );
        self.voice_tilt_high_db = Some(
            self.voice_tilt_high_db
                .unwrap_or(voice.tilt_db)
                .max(voice.tilt_db),
        );
    }

    /// What this person's voice may look like, for a daemon metering the
    /// output of the voice graph that plays `chain`, or the raw device for
    /// `None`. `None` when nothing was recorded or when the recording is half
    /// written.
    ///
    /// The bounds are generous. Level is open at the top: leaning
    /// into the microphone is still the owner, and only what arrives far below
    /// anything they were measured saying is refused. Tilt is bounded both ways:
    /// a wall takes treble off a voice and a keyboard adds it. The level holds
    /// under any chain: a pass counts only speech 10 dB over the noise, a
    /// denoiser takes a few decibels off a voice, well inside the margin, and
    /// BigLoud lowers no voice under the ceiling; an equalizer that takes
    /// loudness off lowers the floor by as much. The tilt holds only on the
    /// spectrum measured: the noise a denoiser removes moves it, and an
    /// equalizer reshapes it.
    #[must_use]
    pub fn voice_profile(&self, chain: Option<&AppSettings>) -> Option<VoiceProfile> {
        if self.voice_metered_filtered.is_some() {
            return None;
        }
        let measured_denoised = self.voice_denoised?;
        let metered_denoised = chain.is_some_and(crate::pipeline::ai_node_in_mic_chain);
        let shaped = chain.is_some_and(|played| played.equalizer.shapes_anything());
        let cut_db = chain.map_or(0.0, |played| played.equalizer.loudness_taken_db());
        let (low, tilt_low, tilt_high) = (
            self.voice_low_dbfs?,
            self.voice_tilt_low_db?,
            self.voice_tilt_high_db?,
        );
        let sane = |v: f32| v.is_finite();
        let (tilt_low_db, tilt_high_db) = if measured_denoised == metered_denoised && !shaped {
            (
                tilt_low - VOICE_TILT_MARGIN_DB,
                tilt_high + VOICE_TILT_MARGIN_DB,
            )
        } else {
            (f32::NEG_INFINITY, f32::INFINITY)
        };
        (sane(low) && sane(tilt_low) && sane(tilt_high) && tilt_low <= tilt_high).then_some(
            VoiceProfile {
                floor_dbfs: low - VOICE_LEVEL_MARGIN_DB - cut_db,
                tilt_low_db,
                tilt_high_db,
            },
        )
    }

    /// Draw the window by hand instead of measuring it, from the percentages a
    /// person reads off a slider.
    ///
    /// Two measured places are the ordinary way to get a window; this is the
    /// fine adjustment afterwards, for somebody who knows their room and wants
    /// the daemon kept between two numbers of their choosing. A hand-drawn
    /// window must have width: `window()` tolerates `low == high` for a pair
    /// that measured identically, but nobody sets that on purpose and nothing
    /// can move inside it.
    pub fn set_window_percent(
        &mut self,
        low_percent: f32,
        high_percent: f32,
    ) -> Result<(), String> {
        let (low, high) = (low_percent / 100.0, high_percent / 100.0);
        let sane = |v: f32| v.is_finite() && (0.0..=3.0).contains(&v);
        if !(sane(low) && sane(high)) {
            return Err("a level range runs from 0% to 300%".into());
        }
        if low >= high {
            return Err("the lowest level must be below the highest".into());
        }
        // Read as whole percentages, where these two are one level.
        if low_percent.round() >= high_percent.round() {
            return Err("the two levels must be at least 1% apart".into());
        }
        self.min_volume = Some(low);
        self.max_volume = Some(high);
        Ok(())
    }

    /// Forget the window of the microphone `name`, whose calibration this is
    /// and which stays leveled where the window alone turned that on. The
    /// everyday volume stays: it is a different fact.
    pub fn clear_window(&mut self, name: &str) {
        let leveled = self.leveled(name);
        self.min_volume = None;
        self.max_volume = None;
        self.stay_leveled(name, leveled);
    }

    /// [`MicCalibrationConfig::follows`] for the microphone `name`, whose
    /// calibration this is.
    fn leveled(&self, name: &str) -> bool {
        self.automatic.unwrap_or_else(|| {
            self.window().is_some() || bigsound_core::microphone_leveling::leveled_by_default(name)
        })
    }

    /// Choose the leveling of the microphone `name`, which was `leveled`, when
    /// it would stop without a choice.
    fn stay_leveled(&mut self, name: &str, leveled: bool) {
        if leveled && !self.leveled(name) {
            self.automatic = Some(true);
        }
    }

    /// The window the daemon may work inside, if this device has one.
    ///
    /// Anything outside 0..=3, inverted, or half-written is not a window: a
    /// hand-edited or truncated file must leave the volume alone rather than
    /// drive it somewhere nobody chose.
    #[must_use]
    pub fn window(&self) -> Option<(f32, f32)> {
        let (low, high) = (self.min_volume?, self.max_volume?);
        let sane = |v: f32| v.is_finite() && (0.0..=3.0).contains(&v);
        (sane(low) && sane(high) && low <= high).then_some((low, high))
    }
}

/// How far under the quietest measured voice something may still be that voice.
///
/// Speaking effort varies by a few decibels from day to day and a head turns
/// without anybody thinking of it as a new situation; twelve decibels covers
/// that and still sits far above a talker through a wall, who arrives thirty or
/// more below. Being generous here costs a little noise immunity; being mean
/// costs somebody their own microphone, which is not a trade this makes.
pub const VOICE_LEVEL_MARGIN_DB: f32 = 12.0;
/// The same idea for the spectral tilt, where the spread between one sitting
/// position and another is smaller and the difference a wall makes is larger.
pub const VOICE_TILT_MARGIN_DB: f32 = 6.0;

/// The bounds a daemon admits a frame within. Level is one-sided.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VoiceProfile {
    pub floor_dbfs: f32,
    pub tilt_low_db: f32,
    pub tilt_high_db: f32,
}

impl VoiceProfile {
    /// Could this frame be the voice the calibration measured?
    #[must_use]
    pub fn admits(&self, dbfs: f32, tilt_db: f32) -> bool {
        dbfs.is_finite()
            && tilt_db.is_finite()
            && dbfs >= self.floor_dbfs
            && (self.tilt_low_db..=self.tilt_high_db).contains(&tilt_db)
    }
}

/// Per-device calibrations, keyed by PipeWire `node.name`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct MicCalibrationConfig {
    pub devices: BTreeMap<String, DeviceCalibration>,
}

impl MicCalibrationConfig {
    /// Whether the level daemon moves the volume of the microphone `name`, a
    /// `node.name`: what the person chose, else yes where they drew limits
    /// or where [`leveled_by_default`](bigsound_core::microphone_leveling::leveled_by_default).
    #[must_use]
    pub fn follows(&self, name: &str) -> bool {
        self.devices.get(name).map_or_else(
            || bigsound_core::microphone_leveling::leveled_by_default(name),
            |device| device.leveled(name),
        )
    }
}

/// Default silence-expander depth (dB) and the plugin port's ceiling. The default
/// sits at 75% of the range, retaining the pre-audit preset. It is not proof of
/// voice preservation: the level expander and LSNR gate need corpus validation.
pub const SILENCE_DEPTH_DEFAULT: u8 = 30;
pub const SILENCE_DEPTH_MAX: u8 = 40;

/// Per-frequency silence-floor curve: number of anchors and their exact DFN plugin
/// port names (must match `dfn3-ladspa` `PN_A0..PN_A9`). A value
/// at or below the sentinel means "off" for that anchor; `None` sends all sentinel.
pub const SILENCE_ANCHORS: usize = 10;
pub const SILENCE_ANCHOR_SENTINEL: f64 = -200.0;
pub const SILENCE_ANCHOR_PORTS: [&str; SILENCE_ANCHORS] = [
    "Silence floor 60 Hz (dB)",
    "Silence floor 125 Hz (dB)",
    "Silence floor 250 Hz (dB)",
    "Silence floor 500 Hz (dB)",
    "Silence floor 1 kHz (dB)",
    "Silence floor 2 kHz (dB)",
    "Silence floor 4 kHz (dB)",
    "Silence floor 8 kHz (dB)",
    "Silence floor 12 kHz (dB)",
    "Silence floor 16 kHz (dB)",
];
/// Anchor center frequencies (Hz), matching the plugin's `ANCHOR_HZ`. Used by the
/// GUI/CLI to label the curve; the plugin owns the interpolation to ERB bands.
pub const SILENCE_ANCHOR_HZ: [f32; SILENCE_ANCHORS] = [
    60.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 12000.0, 16000.0,
];

/// Legacy coupling between pause depth and the model's LSNR threshold.
/// Higher thresholds reject more low-SNR frames; they can also reject weak
/// speech. No threshold here guarantees that soft onsets will be preserved.
/// Independent calibration is available through `min_snr_override_db`.
pub const MIN_SNR_GATE_AT_ZERO_DB: f64 = -10.0;
pub const MIN_SNR_GATE_AT_MAX_DB: f64 = -4.0;

impl NoiseReductionConfig {
    /// The `Silence expander depth (dB)` control value, clamped to the port range.
    /// When a per-frequency floor curve is set it is the only silence control, so
    /// the expander runs at full depth (the curve decides *where* to mute, the
    /// depth only needs to be non-zero for the mute to reach silence). The voice
    /// gate, while it runs (`gate`), mutes the pauses itself and keeps word
    /// onsets, which the expander takes 40-50 ms to reopen for, so the
    /// expander is off then.
    #[must_use]
    pub fn silence_expander_depth_db(&self, gate: bool) -> f64 {
        if self.silence_curve_db.is_some() {
            return f64::from(SILENCE_DEPTH_MAX);
        }
        if gate {
            return 0.0;
        }
        f64::from(self.silence_depth.min(SILENCE_DEPTH_MAX))
    }

    /// The `Min SNR gate (dB)` control value. Derived from the same "quiet pauses"
    /// depth so the single UI slider drives both the post-model level expander
    /// (steady floor) and the model's own gate (intermittent bursts) together;
    /// at its lowest while the voice gate handles the pauses (`gate`).
    #[must_use]
    pub fn min_snr_gate_db(&self, gate: bool) -> f64 {
        if let Some(value) = self.min_snr_override_db.filter(|v| v.is_finite()) {
            return f64::from(value.clamp(-40.0, 0.0));
        }
        if gate && self.silence_curve_db.is_none() {
            return MIN_SNR_GATE_AT_ZERO_DB;
        }
        let f = f64::from(self.silence_depth.min(SILENCE_DEPTH_MAX)) / f64::from(SILENCE_DEPTH_MAX);
        MIN_SNR_GATE_AT_ZERO_DB + f * (MIN_SNR_GATE_AT_MAX_DB - MIN_SNR_GATE_AT_ZERO_DB)
    }
}

impl NoiseReductionConfig {
    /// Controls of an attenuation-only denoiser, for the static graph and the
    /// live update alike. The native DPDFNet plugin has only the attenuation
    /// cap; the DFN3 gate, expander and extension ports do not exist on it.
    /// The voice gate runs while `gate`.
    #[must_use]
    pub fn attenuation_controls(
        &self,
        attenuation_db: f64,
        gate: bool,
    ) -> Vec<(&'static str, f64)> {
        let mut controls = vec![("Attenuation Limit (dB)", attenuation_db)];
        if self.model.is_dfn3() {
            controls.push(("Min SNR gate (dB)", self.min_snr_gate_db(gate)));
            controls.push((
                "Silence expander depth (dB)",
                self.silence_expander_depth_db(gate),
            ));
            controls.extend(self.dfn_extension_controls(gate));
        }
        controls
    }

    /// Extension ports of the DeepFilterNet3 plugins only. Both renderer and live
    /// control use this list; DPDFNet has none of these ports.
    #[must_use]
    pub fn dfn_extension_controls(&self, gate: bool) -> Vec<(&'static str, f64)> {
        if !self.model.is_dfn3() {
            return Vec::new();
        }
        let beta = if self.post_filter_beta.is_finite() {
            f64::from(self.post_filter_beta.clamp(0.0, 1.0))
        } else {
            0.0
        };
        let mut controls = vec![
            ("Post filter beta", beta),
            (
                "Startup mute (ms)",
                f64::from(self.startup_mute_ms.min(1000)),
            ),
        ];
        // Per-frequency silence-floor anchors. Always send all 10 so clearing the
        // curve (None) actively resets the plugin ports to the sentinel (off) via
        // the same live-control path, never leaves a stale curve on the plugin.
        for (i, name) in SILENCE_ANCHOR_PORTS.iter().enumerate() {
            let v = match self.silence_curve_db {
                Some(curve) if curve[i].is_finite() => {
                    f64::from(curve[i]).clamp(SILENCE_ANCHOR_SENTINEL, 0.0)
                }
                _ => SILENCE_ANCHOR_SENTINEL,
            };
            controls.push((name, v));
        }
        // 0 switches the gate off. The plugin decides on or off when it starts
        // running, so changing this one way or the other needs a reload.
        controls.push(("Voice gate depth (dB)", self.gate_depth(gate)));
        controls
    }

    /// The voice gate's ports beside the attenuation: the sensitivity, and
    /// DPDFNet's depth, which DFN3 takes with its extension controls; on the
    /// Voice Isolator, which has no gate, whether it rests in the pauses. The plugin follows both while
    /// its gate runs; whether it runs is decided as it starts, so moving the
    /// depth between 0 and above 0 loads the graph again.
    #[must_use]
    pub fn voice_gate_controls(&self, gate: bool) -> Vec<(&'static str, f64)> {
        let mut controls = Vec::new();
        if !self.model.has_voice_gate() {
            controls.push((
                "Pause in silence",
                f64::from(u8::from(self.pause_in_silence)),
            ));
            return controls;
        }
        if !self.model.is_dfn3() {
            controls.push(("Voice gate depth (dB)", self.gate_depth(gate)));
        }
        controls.push((
            "Voice sensitivity (1 sensitive, 3 normal, 5 strict)",
            f64::from(self.voice_sensitivity.clamp(1, VOICE_SENSITIVITY_MAX)),
        ));
        controls
    }

    /// Whether a DFN3 tuning only the command line sets is off its default.
    #[must_use]
    pub fn dfn3_tuned(&self) -> bool {
        let recommended = Self::default();
        self.min_snr_override_db != recommended.min_snr_override_db
            || self.post_filter_beta.to_bits() != recommended.post_filter_beta.to_bits()
            || self.startup_mute_ms != recommended.startup_mute_ms
    }

    /// The `Voice gate depth (dB)` of a gate that runs when `on`.
    #[must_use]
    pub fn gate_depth(&self, on: bool) -> f64 {
        if on {
            f64::from(self.voice_gate_depth_db.clamp(1, VOICE_GATE_DEPTH_MAX))
        } else {
            0.0
        }
    }
}

impl Default for NoiseReductionConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            model: NoiseModel::default(),
            strength: STRENGTH_DEFAULT,
            voice_gate_depth_db: VOICE_GATE_DEPTH_DEFAULT,
            voice_sensitivity: NoiseModel::default().voice_sensitivity(),
            pause_in_silence: false,
            silence_depth: SILENCE_DEPTH_DEFAULT,
            min_snr_override_db: None,
            post_filter_beta: 0.0,
            startup_mute_ms: 1000,
            silence_curve_db: None,
            only_my_voice: false,
        }
    }
}

// Gate (silence filter)

// 30 sits in the middle of the calibrated curve (threshold ≈ -36 dB,
// range ≈ -35 dB, hold ≈ 110 ms, release ≈ 175 ms), enough to clamp
// keyboard/fan noise without chopping voice tails.
const GATE_INTENSITY_DEFAULT: u8 = 30;
const GATE_INTENSITY_MAX: u8 = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GateConfig {
    pub enabled: bool,
    /// Intensity scale 0..=50. Mapped to LADSPA parameters
    /// (threshold / range / hold / release) by `big-audio-effects`.
    pub intensity: u8,
}

impl GateConfig {
    /// Resolve the slider position into the plugin's threshold, range and
    /// timing values.
    ///
    /// The 0..=`GATE_INTENSITY_MAX` scale is normalized here and nowhere else:
    /// both filter-chain generators and the live control pusher have to agree
    /// on the number, or the same slider produces one gate while the graph is
    /// running and a different one after a reload.
    #[must_use]
    pub fn ladspa_controls(&self) -> GateDerived {
        GateDerived::from_unit_intensity(
            f64::from(self.intensity.min(GATE_INTENSITY_MAX)) / f64::from(GATE_INTENSITY_MAX),
        )
    }
}

impl Default for GateConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            intensity: GATE_INTENSITY_DEFAULT,
        }
    }
}

// High-pass filter (rumble removal)

// 80 Hz sits just below the lowest adult-male fundamental (~85 Hz) and
// well above HVAC/fan rumble + 50/60 Hz mains harmonics that dominate
// laptop mic noise. The chain cascades two Butterworth biquads at this
// cutoff (Linkwitz-Riley 4th order, 24 dB/oct) so the rolloff is steep
// enough to actually clean the rumble band when the user enables HPF.
const HPF_FREQUENCY_DEFAULT: f32 = 80.0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HpfConfig {
    pub enabled: bool,
    pub frequency: f32,
}

impl Default for HpfConfig {
    fn default() -> Self {
        // HPF off by default: restored-defaults users get the AI
        // pipeline only. When the user opts in, HPF_FREQUENCY_DEFAULT
        // is the safe-for-voice cutoff documented above.
        Self {
            enabled: false,
            frequency: HPF_FREQUENCY_DEFAULT,
        }
    }
}

// Stereo enhancement (mic only)

/// Stereo processing mode applied to the captured microphone signal.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StereoMode {
    #[default]
    Mono,
    DualMono,
    VoiceChanger,
}

pub const STEREO_WIDTH_DEFAULT: f32 = 0.7;

/// **What happens to the two channels.**
///
/// Settings files may still carry `crossfeed_enabled` and `crossfeed_level`, which
/// nothing in this program reads. No pipeline stage, no command-line key, no
/// interface: a feature that exists only as two lines in a settings file is worse
/// than a missing feature, because anybody reading that file believes in it.
/// They are not fields: `#[serde(default)]` means an existing file carrying
/// the old keys still loads, and they go the next time it is written.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StereoConfig {
    pub enabled: bool,
    pub mode: StereoMode,
    pub width: f32,
}

impl Default for StereoConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            mode: StereoMode::default(),
            width: STEREO_WIDTH_DEFAULT,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::CompressorConfig;

    const SENSITIVITY: &str = "Voice sensitivity (1 sensitive, 3 normal, 5 strict)";

    #[test]
    fn dfn_controls_are_bounded() {
        let mut nr = NoiseReductionConfig::default();
        let ctrls = nr.dfn_extension_controls(true);
        assert_eq!(ctrls[0], ("Post filter beta", 0.0));
        assert_eq!(ctrls[1], ("Startup mute (ms)", 1000.0));
        // No curve by default → all 10 anchor ports carry the sentinel (off).
        assert_eq!(ctrls.len(), 3 + SILENCE_ANCHORS);
        assert!(
            ctrls[2..2 + SILENCE_ANCHORS]
                .iter()
                .all(|&(n, v)| n.starts_with("Silence floor") && v == SILENCE_ANCHOR_SENTINEL)
        );
        nr.post_filter_beta = f32::NAN;
        nr.startup_mute_ms = u16::MAX;
        assert_eq!(nr.dfn_extension_controls(true)[0].1, 0.0);
        assert_eq!(nr.dfn_extension_controls(true)[1].1, 1000.0);
        assert_eq!(
            ctrls.last(),
            Some(&("Voice gate depth (dB)", f64::from(VOICE_GATE_DEPTH_DEFAULT)))
        );
        assert_eq!(nr.dfn_extension_controls(false).last().unwrap().1, 0.0);
        nr.voice_gate_depth_db = 0;
        assert_eq!(nr.dfn_extension_controls(true).last().unwrap().1, 1.0);
        nr.voice_gate_depth_db = u8::MAX;
        assert_eq!(nr.dfn_extension_controls(true).last().unwrap().1, 60.0);
        assert_eq!(nr.voice_gate_controls(true), [(SENSITIVITY, 3.0)]);
        nr.voice_sensitivity = 0;
        assert_eq!(nr.voice_gate_controls(true), [(SENSITIVITY, 1.0)]);
        nr.voice_sensitivity = u8::MAX;
        assert_eq!(nr.voice_gate_controls(true), [(SENSITIVITY, 5.0)]);
        nr.model = NoiseModel::Dpdfnet;
        assert_eq!(
            nr.voice_gate_controls(false)[0],
            ("Voice gate depth (dB)", 0.0)
        );
        assert_eq!(
            nr.voice_gate_controls(true)[0],
            ("Voice gate depth (dB)", 60.0)
        );
        assert_eq!(nr.dfn_extension_controls(true), []);
        assert_eq!(nr.attenuation_controls(100.0, true).len(), 1);
        nr.model = NoiseModel::VoiceIsolator;
        assert_eq!(nr.voice_gate_controls(true), [("Pause in silence", 0.0)]);
        nr.pause_in_silence = true;
        assert_eq!(nr.voice_gate_controls(true), [("Pause in silence", 1.0)]);
        assert_eq!(
            nr.attenuation_controls(100.0, true),
            [("Attenuation Limit (dB)", 100.0)]
        );
        nr.model = NoiseModel::Dpdfnet;
        nr.min_snr_override_db = Some(-15.0);
        nr.silence_depth = 40;
        assert_eq!(nr.min_snr_gate_db(true), -15.0);
    }

    #[test]
    fn snr_gate_tracks_pauses() {
        let gate = |d: u8| {
            NoiseReductionConfig {
                silence_depth: d,
                ..Default::default()
            }
            .min_snr_gate_db(false)
        };
        // Default depth (30 = 75%) lands at -5.5 dB. These are legacy
        // calibration values, not a validated speech-probability threshold.
        assert!((gate(SILENCE_DEPTH_DEFAULT) - (-5.5)).abs() < 1e-9);
        assert!((gate(0) - MIN_SNR_GATE_AT_ZERO_DB).abs() < 1e-9);
        assert!((gate(SILENCE_DEPTH_MAX) - MIN_SNR_GATE_AT_MAX_DB).abs() < 1e-9);
        // Over-range depth is clamped, never past the ceiling.
        assert!((gate(200) - MIN_SNR_GATE_AT_MAX_DB).abs() < 1e-9);
    }

    #[test]
    fn voice_gate_turns_expander_off() {
        let nr = NoiseReductionConfig::default();
        assert_eq!(nr.silence_expander_depth_db(true), 0.0);
        assert!((nr.min_snr_gate_db(true) - MIN_SNR_GATE_AT_ZERO_DB).abs() < 1e-9);
        assert_eq!(
            nr.silence_expander_depth_db(false),
            f64::from(SILENCE_DEPTH_DEFAULT)
        );
    }

    #[test]
    fn stereo_mode_serializes_snake_case() {
        assert_eq!(
            serde_json::to_string(&StereoMode::DualMono).unwrap(),
            r#""dual_mono""#
        );
        assert_eq!(
            serde_json::to_string(&StereoMode::VoiceChanger).unwrap(),
            r#""voice_changer""#
        );
    }

    #[test]
    fn stereo_mode_rejects_unknown_string() {
        assert!(serde_json::from_str::<StereoMode>(r#""squirrel""#).is_err());
    }

    #[test]
    fn attenuation_follows_loudness() {
        // Half strength: -10 * log2(1 - 0.5 * (1 - 2^(-full/10))), to 0.1 dB.
        for (model, full, half) in [
            (NoiseModel::Dfn3, 30.0, 8.3),
            (NoiseModel::Dpdfnet, 48.0, 9.5),
            (NoiseModel::VoiceIsolator, 100.0, 10.0),
        ] {
            assert_eq!(model.attenuation_db(0.0), 0.0);
            assert_eq!(model.attenuation_db(1.0), full);
            assert_eq!(model.attenuation_db(0.5), half);
            assert_eq!(model.attenuation_db(2.0), full);
            assert_eq!(model.attenuation_db(-1.0), 0.0);
            assert_eq!(model.attenuation_db(f32::NAN), 0.0);
        }
    }

    #[test]
    fn round_keeps_quietest_and_loudest() {
        let mut device = DeviceCalibration::default();
        device.start_round("mic", 1.0, None);
        assert_eq!(device.window(), None, "one place is not a window");

        device.add_place(1.6, None);
        assert_eq!(
            device.window(),
            Some((1.0, 1.6)),
            "the first place is an end"
        );
        device.add_place(1.3, None);
        assert_eq!(
            device.window(),
            Some((1.0, 1.6)),
            "a place inside changes nothing"
        );
        device.add_place(0.4, None);
        assert_eq!(
            device.window(),
            Some((0.4, 1.6)),
            "a quieter place moves the low end"
        );

        device.start_round("mic", 2.0, None);
        assert_eq!(
            device.window(),
            None,
            "a fresh round forgets the old window"
        );
        assert!((device.volume - 2.0).abs() < f32::EPSILON);
    }

    /// A voice graph's settings with the noise filter on and the equalizer
    /// at `gain` dB on every point, off at 0.
    fn equalized(gain: f64) -> AppSettings {
        let mut played = AppSettings::default();
        played.equalizer.enabled = gain != 0.0;
        for point in &mut played.equalizer.points {
            point.gain = gain;
        }
        played
    }

    /// On until somebody turns it off, except in a pro-audio profile; limits
    /// drawn before the choice existed mean yes, and a new measurement keeps
    /// what was chosen.
    #[test]
    fn microphones_followed_by_default() {
        const PRO: &str = "alsa_input.usb-x.pro-input-0";
        let mut kept = MicCalibrationConfig::default();
        assert!(kept.follows("alsa_input.pci-0.analog-stereo"));
        assert!(!kept.follows(PRO));
        let device = kept.devices.entry(PRO.into()).or_default();
        device.set_window_percent(80.0, 120.0).unwrap();
        let mut measured = *device;
        device.clear_window(PRO);
        assert!(device.leveled(PRO), "dropping the limits");
        measured.start_round(PRO, 1.0, None);
        assert!(measured.leveled(PRO), "a new measurement drops them too");
        device.automatic = Some(false);
        device.start_round(PRO, 1.0, None);
        assert!(!kept.follows(PRO));
    }

    fn denoised(dbfs: f32, tilt_db: f32) -> VoiceEvidence {
        VoiceEvidence {
            dbfs,
            tilt_db,
            denoised: true,
        }
    }

    fn raw(dbfs: f32, tilt_db: f32) -> VoiceEvidence {
        VoiceEvidence {
            dbfs,
            tilt_db,
            denoised: false,
        }
    }

    #[test]
    fn voice_matches_calibration() {
        let played = equalized(0.0);
        let mut device = DeviceCalibration::default();
        device.start_round("mic", 1.57, Some(denoised(-24.0, -8.0)));
        device.add_place(2.08, Some(denoised(-31.0, -14.0)));

        let profile = device
            .voice_profile(Some(&played))
            .expect("two situations describe a voice");
        assert!(
            profile.admits(-24.0, -8.0),
            "the situation it was measured in"
        );
        assert!(profile.admits(-31.0, -14.0), "and the other one");
        assert!(
            profile.admits(-10.0, -9.0),
            "leaning into the microphone is still them"
        );
        assert!(
            !profile.admits(-60.0, -10.0),
            "a talker through a wall is not"
        );
        assert!(
            !profile.admits(-25.0, -30.0),
            "nor anything that lost its treble"
        );
        assert!(
            !profile.admits(-25.0, 4.0),
            "nor a keyboard, which is all treble"
        );

        // Measured on the noise filter, metered raw: the noise it removed
        // moved the tilt, so only the level bounds the voice.
        let unfiltered = device.voice_profile(None).expect("the level carries over");
        assert!(
            unfiltered.admits(-31.0, -14.0),
            "the voice it was measured saying"
        );
        assert!(unfiltered.admits(-25.0, 4.0), "with any tilt");
        assert!(
            !unfiltered.admits(-60.0, -10.0),
            "a talker through a wall is still not"
        );

        // A situation measured under the other meter replaces the round rather
        // than widening it with something not comparable.
        device.add_place(1.8, Some(raw(-40.0, -20.0)));
        let profile = device.voice_profile(None).expect("the new meter's round");
        assert!(profile.admits(-40.0, -20.0));
        assert!(
            !profile.admits(-24.0, -8.0),
            "the old meter's tilt did not carry over"
        );
    }

    /// Guards: persisted data: a level measured on the noise filter alone
    /// bounds the voice under any compressor or boost, and an equalizer that
    /// takes loudness off lowers the floor by as much; an equalizer that
    /// shapes the spectrum, or a chain without the noise filter, frees the
    /// tilt.
    #[test]
    fn chain_moves_floor_and_tilt() {
        let mut device = DeviceCalibration::default();
        device.start_round("mic", 1.0, Some(denoised(-20.0, -8.0)));
        let profile = |played: &AppSettings| device.voice_profile(Some(played)).expect("a voice");
        let floor = -20.0 - VOICE_LEVEL_MARGIN_DB;

        let mut compressed = equalized(0.0);
        compressed.compressor = CompressorConfig {
            enabled: true,
            intensity: 1.0,
        };
        let mut bare = equalized(0.0);
        bare.noise_reduction.enabled = false;
        let cut = equalized(-16.0);
        let taken = cut.equalizer.loudness_taken_db();
        assert!(taken > VOICE_LEVEL_MARGIN_DB, "{taken} dB");
        for (played, floor, tilt_bounded) in [
            (equalized(0.0), floor, true),
            (compressed, floor, true),
            (equalized(16.0), floor, false),
            (bare, floor, false),
            (cut, floor - taken, false),
        ] {
            let profile = profile(&played);
            assert!(
                profile.admits(floor + 0.5, -8.0) && !profile.admits(floor - 0.5, -8.0),
                "{floor} dBFS"
            );
            assert_eq!(!profile.admits(-20.0, 4.0), tilt_bounded, "{floor} dBFS");
        }
    }

    /// Guards: persisted data: a voice an older release recorded last, with
    /// or without this release's [`DeviceCalibration::voice_denoised`] kept
    /// from before, bounds nothing, and the next place measured replaces it
    /// and empties the older meter, which that release requires to read a
    /// voice.
    #[test]
    fn older_calibration_bounds_nothing() {
        let home = tempfile::tempdir().expect("a temporary folder");
        let path = home.path().join("settings.json");
        let rounds: [(&str, fn(&mut DeviceCalibration)); 2] = [
            ("a place", |device| {
                device.add_place(1.2, Some(denoised(-30.0, -10.0)));
            }),
            ("a round", |device| {
                device.start_round("mic", 1.2, Some(denoised(-30.0, -10.0)));
            }),
        ];
        for kept in ["", r#", "voice_denoised": true"#] {
            let older = format!(
                r#"{{"volume": 1.0, "voice_low_dbfs": -20.0, "voice_high_dbfs": -20.0,
                    "voice_tilt_low_db": -8.0, "voice_tilt_high_db": -8.0,
                    "voice_metered_filtered": true, "voice_compressed": false{kept}}}"#
            );
            for (how, measure) in rounds {
                let mut device: DeviceCalibration =
                    serde_json::from_str(&older).expect("an older file");
                for metered in [Some(&equalized(0.0)), None] {
                    let chain = metered.is_some();
                    assert_eq!(device.voice_profile(metered), None, "{kept} {chain}");
                }
                measure(&mut device);
                assert_eq!(device.voice_high_dbfs, Some(-30.0), "{kept}, {how}");
                assert!(device.voice_profile(None).is_some(), "{kept}, {how}");
                let stored = format!(r#"{{"mic_calibration": {{"devices": {{"mic": {older}}}}}}}"#);
                big_os_kit::storage::atomic_write_private(&path, stored.as_bytes())
                    .expect("the older file");
                let mut settings = AppSettings::default();
                settings
                    .mic_calibration
                    .devices
                    .insert("mic".into(), device);
                let written =
                    super::super::storage::serialized_preserving_unknown(&settings, &path)
                        .expect("the settings serialized");
                let written: serde_json::Value = serde_json::from_slice(&written).unwrap();
                assert_eq!(
                    written["mic_calibration"]["devices"]["mic"]["voice_metered_filtered"],
                    serde_json::Value::Null,
                    "{kept}, {how}"
                );
            }
        }
    }

    #[test]
    fn drawn_window_is_validated() {
        let mut device = DeviceCalibration {
            volume: 1.2,
            ..DeviceCalibration::default()
        };
        assert!(device.set_window_percent(120.0, 200.0).is_ok());
        assert_eq!(device.window(), Some((1.2, 2.0)));
        assert!(device.set_window_percent(200.0, 120.0).is_err(), "inverted");
        assert!(device.set_window_percent(150.0, 150.0).is_err(), "no width");
        assert!(
            device.set_window_percent(50.6, 50.9).is_err(),
            "one percentage once rounded"
        );
        assert!(
            device.set_window_percent(10.0, 400.0).is_err(),
            "past the actuator"
        );
        assert!(
            device.set_window_percent(f32::NAN, 200.0).is_err(),
            "not a number"
        );
        assert_eq!(
            device.window(),
            Some((1.2, 2.0)),
            "a refused range changes nothing"
        );
        device.clear_window("mic");
        assert_eq!(device.window(), None);
        assert!(
            (device.volume - 1.2).abs() < f32::EPSILON,
            "the everyday volume stayed"
        );
    }

    #[test]
    fn partial_window_is_rejected() {
        let mut device = DeviceCalibration {
            volume: 1.2,
            min_volume: Some(0.8),
            ..DeviceCalibration::default()
        };
        assert_eq!(device.window(), None, "one bound describes no window");
        device.max_volume = Some(0.4);
        assert_eq!(device.window(), None, "inverted bounds describe no window");
        device.max_volume = Some(9.0);
        assert_eq!(
            device.window(),
            None,
            "a volume nobody can set is not a bound"
        );
        device.max_volume = Some(2.4);
        assert_eq!(device.window(), Some((0.8, 2.4)));
        let roundtrip: DeviceCalibration =
            serde_json::from_str(&serde_json::to_string(&device).unwrap()).unwrap();
        assert_eq!(roundtrip, device);
    }
}
