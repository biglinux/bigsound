//! What a calibration pass sets the volume to while somebody speaks. Kept
//! independent of PipeWire and the settings, so normalization and readback can
//! be unit-tested.

use crate::gain_policy::{Config, Decision, Features, GainPolicy, TRUSTED_SNR_DB};

use super::features::FeatureExtractor;

pub(super) const MIN_VOL_DB: f64 = -40.0;
/// Exactly 60 * log10(3), not an extra restriction on the weak-microphone range.
pub(super) const MAX_VOL_DB: f64 = 28.627_275_283_179_745;
/// Where a pass holds the loudest frame of the voice: inside the meter's Good
/// zone by a decibel that absorbs the write threshold and the readback's
/// rounding.
const PASS_PEAK_CEILING_DBFS: f64 = bigsound_audio::ALMOST_TOO_LOUD_DBFS - 1.0;
const WRITE_THRESHOLD_DB: f64 = 0.4;

pub(super) fn wpctl_to_db(frac: f32) -> f64 {
    60.0 * f64::from(frac.max(1e-4)).log10()
}

pub(super) fn db_to_wpctl(db: f64) -> f32 {
    (10_f64.powf(db / 60.0) as f32).clamp(0.0, 3.0)
}

pub(super) fn volume_changed(actual: f32, expected: f32) -> bool {
    // get-volume prints two decimals. Compare readbacks in that domain, rather
    // than mistaking the coarse dB steps of a quiet mic for unrelated movement.
    (actual - expected).abs() > 0.005
}

/// Whether a channel moved against the loudest one: `actual` and `expected`
/// are each channel's part of it, `None` while they are level.
pub(super) fn balance_changed(actual: Option<&[f32]>, expected: Option<&[f32]>) -> bool {
    // Past the hundredth a channel may be off and still pass for level.
    const MOVED: f32 = 0.02;
    match (actual, expected) {
        (Some(actual), Some(expected)) => {
            actual.len() != expected.len()
                || actual
                    .iter()
                    .zip(expected)
                    .any(|(a, b)| (a - b).abs() > MOVED)
        }
        (Some(parts), None) | (None, Some(parts)) => parts.iter().any(|part| 1.0 - part > MOVED),
        (None, None) => false,
    }
}

pub(super) fn valid(volume: f32) -> Result<f32, String> {
    if (0.0..=3.0).contains(&volume) {
        Ok(volume)
    } else {
        Err("source volume unavailable or outside 0..300%; leaving it untouched".into())
    }
}

/// Near the comfort zone a pass moves a few decibels a second, so a voice a
/// little short gets there within a second or two of speech.
fn pass_config(target_dbfs: f64, base_db: f64, noise_ceiling_dbfs: Option<f64>) -> Config {
    Config {
        target_speech_dbfs: target_dbfs,
        noise_ceiling_dbfs,
        // Match the actual actuator range: the integrator cannot wind up to +50
        // while the microphone is already at its maximum. Do not jump a quiet
        // starting volume to MIN_VOL_DB merely because the controller is enabled.
        max_boost_db: (MAX_VOL_DB - base_db).max(0.0),
        min_digital_db: (MIN_VOL_DB - base_db).min(0.0),
        rise_db_per_s: 2.0,
        fall_db_per_s: 3.0,
        rise_ceil_db_per_s: 8.0,
        fall_ceil_db_per_s: 14.0,
        // The extractor already requires 1.2 seconds of modulated evidence.
        // This short extra guard must not exclude ordinary short syllables.
        speech_hold_s: 0.1,
        ..Config::default()
    }
}

/// The meter's tick, before gain: the loudest frame, held, then falling.
struct PeakHold {
    level: f64,
    age_s: f64,
}

impl PeakHold {
    const EMPTY: Self = Self {
        level: f64::NEG_INFINITY,
        age_s: 0.0,
    };

    fn held(&self) -> f64 {
        let falling = self.age_s - bigsound_audio::PEAK_HOLD.as_secs_f64();
        self.level - bigsound_audio::PEAK_FALL_DB_PER_SECOND * falling.max(0.0)
    }

    /// Fold in one frame's peak and return the held level.
    fn observe(&mut self, peak: f64, dt: f64) -> f64 {
        self.age_s += dt;
        if peak >= self.held() {
            self.level = peak;
            self.age_s = 0.0;
        }
        self.held()
    }
}

pub(super) struct ControlStep {
    pub(super) features: Features,
    pub(super) decision: Decision,
    pub(super) requested_volume: Option<f32>,
    /// A pause, or a dip far under the voice: the frame says nothing about
    /// the voice's level, whatever the decision's state.
    pub(super) paused: bool,
    /// The volume has a way to go yet (see [`GainPolicy::walking`]).
    pub(super) walking: bool,
}

impl ControlStep {
    /// Whether the frame is voice a calibration pass measures: clear speech
    /// over the noise, heard while the volume follows it.
    pub(super) fn voiced(&self) -> bool {
        !self.paused
            && self.features.speech_probability >= 0.8
            && self.features.snr_db >= TRUSTED_SNR_DB
            && matches!(self.decision.state, "tracking_speech" | "peak_safety")
    }
}

pub(super) struct PassController {
    base_db: f64,
    applied_db: f64,
    applied_volume: f32,
    /// The highest volume it may set, in dB.
    most_db: f64,
    extractor: FeatureExtractor,
    /// The peak the meter holds, so the volume never rises while the voice
    /// reads loud and ends with it in the Good zone.
    peak_hold: PeakHold,
    policy: GainPolicy,
    faulted: bool,
    last_request: Option<f32>,
}

impl PassController {
    /// A pass that starts at `volume` and brings the voice to `target_dbfs`,
    /// with the noise kept under `noise_ceiling_dbfs` where somebody hears it.
    pub(super) fn new(
        volume: f32,
        target_dbfs: f64,
        noise_ceiling_dbfs: Option<f64>,
    ) -> Result<Self, String> {
        let base_db = wpctl_to_db(valid(volume)?);
        Ok(Self {
            base_db,
            applied_db: base_db,
            applied_volume: volume,
            most_db: MAX_VOL_DB,
            extractor: FeatureExtractor::for_calibration(),
            peak_hold: PeakHold::EMPTY,
            policy: GainPolicy::new(pass_config(target_dbfs, base_db, noise_ceiling_dbfs))?,
            faulted: false,
            last_request: None,
        })
    }

    pub(super) fn applied_volume(&self) -> f32 {
        self.applied_volume
    }

    /// Where the ride of the voice graph plays before the volume, one past the
    /// microphone's own range undoes it: 100% is the most.
    pub(super) fn stay_under_the_ride(&mut self) {
        self.most_db = 0.0;
        self.bound_policy();
    }

    pub(super) fn interrupt(&mut self) {
        self.extractor.interrupt();
        self.peak_hold = PeakHold::EMPTY;
        self.policy.interrupt_tracking();
        // Cancel a correction accumulated against audio that has gone.
        self.policy.drop_pending(self.applied_db - self.base_db);
        self.last_request = None;
    }

    /// Hold the policy's integrator to the bounds in force, so it does not
    /// wind up past them.
    fn bound_policy(&mut self) {
        let (low, high) = self.bounds();
        if self
            .policy
            .set_external_gain_bounds(low - self.base_db, high - self.base_db)
            .is_err()
        {
            self.actuator_fault();
        }
    }

    pub(super) fn actuator_fault(&mut self) {
        self.faulted = true;
        self.policy.user_changed_gain();
        self.extractor.interrupt();
    }

    /// Called only after a successful command AND a real volume/mute readback.
    /// A failed/unknown write is not an ACK. No synchronization on sub-threshold
    /// ticks: otherwise the small rate-limited steps could never accumulate.
    pub(super) fn acknowledge_volume(&mut self, requested: f32, volume: f32) -> Result<(), String> {
        if valid(requested).is_err() || valid(volume).is_err() || volume == 0.0 {
            self.actuator_fault();
            return Err("invalid or zero actuator readback".into());
        }
        let requested_delta = requested - self.applied_volume;
        let actual_delta = volume - self.applied_volume;
        if volume_changed(volume, self.applied_volume) && requested_delta * actual_delta < 0.0 {
            self.actuator_fault();
            return Err("actuator moved opposite to the requested direction".into());
        }
        let db = wpctl_to_db(volume);
        // An unchanged readback can mean a coarse hardware step. Keep accumulating
        // the request until a different knob value crosses that step; do not reset
        // to zero after every ineffectual sub-step. The configured bounds still
        // cap the integrator, and an identical acknowledged request is not retried.
        if volume_changed(volume, self.applied_volume)
            && let Err(error) = self.policy.synchronize_external_gain(db - self.base_db)
        {
            self.actuator_fault();
            return Err(error);
        }
        self.last_request = Some(requested);
        self.applied_db = db;
        self.applied_volume = volume;
        Ok(())
    }

    /// The volumes it may set, in dB.
    fn bounds(&self) -> (f64, f64) {
        (MIN_VOL_DB.min(self.base_db).min(self.most_db), self.most_db)
    }

    /// Ask the policy what this frame is worth, after reconciling peak safety
    /// with the volume that is actually applied.
    fn decide(
        &mut self,
        features: &Features,
        peak_dbfs: f64,
        applied_gain: f64,
        dt: f64,
        paused: bool,
    ) -> Result<Decision, String> {
        let peak_before_gain = peak_dbfs - applied_gain;
        let guard_peak = if peak_dbfs.is_finite() {
            self.peak_hold.observe(peak_before_gain, dt)
        } else {
            peak_before_gain
        };
        let ceiling = PASS_PEAK_CEILING_DBFS;
        // A boost not yet applied, waiting for the write interval or a coarse
        // hardware step, is dropped once it would carry this peak over the
        // ceiling. Pending downward steps are kept.
        let pending = self.policy.current_gain_db();
        if !features.discontinuity
            && !self.faulted
            && pending > applied_gain
            && guard_peak + pending > ceiling
        {
            self.policy.drop_pending(applied_gain);
        }
        let mut decision = if paused {
            let guard = peak_dbfs.is_finite().then_some((guard_peak, ceiling));
            self.policy.pause(features, dt, guard)?
        } else if peak_dbfs.is_finite() {
            self.policy
                .update_with_peak_guard(features, dt, guard_peak, ceiling)?
        } else {
            self.policy.update(features, dt)?
        };
        if self.faulted {
            decision.state = "actuator_fault";
        }
        Ok(decision)
    }

    pub(super) fn observe(&mut self, peak_dbfs: f64, dt: f64) -> Result<ControlStep, String> {
        let applied_gain = self.applied_db - self.base_db;
        let features = self.extractor.observe(peak_dbfs, applied_gain, dt, true);
        // A frame no louder than the noise floor by the margin of trusted
        // speech is a pause, whatever the speech window still holds, and so is
        // a dip far under the voice: the volume waits for the voice to come back.
        let paused = peak_dbfs - applied_gain < features.noise_dbfs + TRUSTED_SNR_DB
            || self.extractor.dipped();
        let mut decision = self.decide(&features, peak_dbfs, applied_gain, dt, paused)?;
        let (lower, upper) = self.bounds();
        let mut target_db = (self.base_db + decision.digital_gain_db).clamp(lower, upper);
        // Peak safety only ever lowers the volume: a boost still pending in
        // the policy waits for speech.
        if decision.state == "peak_safety" {
            target_db = target_db.min(self.applied_db);
        }
        let requested_volume = self.volume_request(&mut decision, target_db, (lower, upper));
        Ok(ControlStep {
            features,
            decision,
            requested_volume,
            paused,
            walking: self.policy.walking(),
        })
    }

    /// The volume to write for `target_db` in the window `(lower, upper)`,
    /// `None` for none; `decision` tells when the volume can go no further.
    fn volume_request(
        &self,
        decision: &mut Decision,
        target_db: f64,
        (lower, upper): (f64, f64),
    ) -> Option<f32> {
        let at_limit = (target_db - lower).abs() < 1e-8 || (target_db - upper).abs() < 1e-8;
        let tracking = matches!(decision.state, "tracking_speech" | "peak_safety")
            && ((target_db - self.applied_db).abs() >= WRITE_THRESHOLD_DB || at_limit);
        let may_write = !self.faulted && tracking;
        // The setter writes hundredths. The lower bound rounds inward, so the
        // readback stays inside the policy.
        let least = (db_to_wpctl(lower) * 100.0).ceil() / 100.0;
        let quantized = ((db_to_wpctl(target_db) * 100.0).round() / 100.0).clamp(least, 3.0);
        let changed_request = self
            .last_request
            .is_none_or(|last| volume_changed(quantized, last));
        let requested_volume =
            (may_write && volume_changed(quantized, self.applied_volume) && changed_request)
                .then_some(quantized);
        if at_limit
            && !changed_request
            && volume_changed(quantized, self.applied_volume)
            && decision.state == "tracking_speech"
        {
            decision.state = "actuator_limited";
        }
        requested_volume
    }
}

#[cfg(test)]
#[path = "control_tests.rs"]
mod tests;
