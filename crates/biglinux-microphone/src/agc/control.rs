//! Pure source-volume adapter. Kept independent of PipeWire/configuration I/O so
//! normalization, readback reconciliation and manual ownership can be unit-tested.

use crate::gain_policy::{Config, Decision, Features, GainPolicy, TRUSTED_SNR_DB};

use super::features::FeatureExtractor;
use super::voice_level::Speaker;

pub(super) const MIN_VOL_DB: f64 = -40.0;
/// Exactly 60 * log10(3), not an extra restriction on the weak-microphone range.
pub(super) const MAX_VOL_DB: f64 = 28.627_275_283_179_745;
/// The volumes the daemon may set, in dB, where nothing narrows them.
const ANY_VOLUME_DB: (f64, f64) = (f64::NEG_INFINITY, MAX_VOL_DB);
/// The daemon keeps each frame's peak out of the meter's Too loud zone.
const PEAK_CEILING_DBFS: f64 = bigsound_audio::TOO_LOUD_DBFS;
/// Where a pass holds the loudest frame of the voice: inside the meter's Good
/// zone by a decibel that absorbs the write threshold and the readback's
/// rounding.
const PASS_PEAK_CEILING_DBFS: f64 = bigsound_audio::ALMOST_TOO_LOUD_DBFS - 1.0;
const WRITE_THRESHOLD_DB: f64 = 0.4;
/// The most a capture raises the volume before the voice is proven the
/// person's (see [`super::voice_level`]): a person who speaks up after a
/// distant voice led the volume here comes out loud, not distorted.
const UNPROVEN_RISE_DB: f64 = 12.0;
/// The faintest voice the daemon follows, as a peak at 100% volume. The voice
/// gate leaves what is no voice under it; the voice of the weakest microphone
/// measured peaks 13 dB over it.
const FAINTEST_VOICE_DBFS: f64 = -60.0;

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

fn valid_volume(volume: f32) -> bool {
    volume.is_finite() && (0.0..=3.0).contains(&volume)
}

fn agc_config(target_dbfs: f64, base_db: f64, noise_ceiling_dbfs: Option<f64>) -> Config {
    Config {
        target_speech_dbfs: target_dbfs,
        noise_ceiling_dbfs,
        // Match the actual actuator range: the integrator cannot wind up to +50
        // while the microphone is already at its maximum. Do not jump a quiet
        // starting volume to MIN_VOL_DB merely because the controller is enabled.
        max_boost_db: (MAX_VOL_DB - base_db).max(0.0),
        min_digital_db: (MIN_VOL_DB - base_db).min(0.0),
        rise_ceil_db_per_s: 8.0,
        fall_ceil_db_per_s: 14.0,
        // The extractor already requires 1.2 seconds of modulated evidence.
        // This short extra guard must not exclude ordinary short syllables.
        speech_hold_s: 0.1,
        // The volume moves only while a voice is heard: a pause, which the
        // voice gate leaves at the meter's floor, freezes it at once.
        track_release_s: 0.0,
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
    pub(super) target_db: f64,
    pub(super) requested_volume: Option<f32>,
    /// A pause, or a dip far under the voice: the frame says nothing about
    /// the voice's level, whatever the decision's state.
    pub(super) paused: bool,
    /// Whose speech it is; `None` in a pause.
    pub(super) speaker: Option<Speaker>,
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

/// How long a volume set by hand rests before the daemon levels from it: the
/// time to finish moving a slider and start speaking.
const HAND_REST_S: f64 = 3.0;

pub(super) struct SourceController {
    base_db: f64,
    applied_db: f64,
    applied_volume: f32,
    target_dbfs: f64,
    noise_ceiling_dbfs: Option<f64>,
    /// The limits somebody drew: no write may leave them. `None` is the whole
    /// range, for a calibration pass and for a daemon given no limits.
    window: Option<(f32, f32)>,
    /// Volumes the daemon may set, in dB, whatever else bounds it.
    allowed_db: (f64, f64),
    /// The highest volume, in dB, until the voice is proven the person's.
    unproven_ceiling_db: Option<f64>,
    /// What is left of [`HAND_REST_S`].
    hand_rest_s: Option<f64>,
    extractor: FeatureExtractor,
    /// A pass's guard: the peak the meter holds, so the volume never rises
    /// while the voice reads loud and ends with it in the Good zone. The
    /// daemon guards each frame's own peak against clipping.
    peak_hold: Option<PeakHold>,
    policy: GainPolicy,
    faulted: bool,
    last_request: Option<f32>,
}

impl SourceController {
    pub(super) fn new(
        volume: f32,
        target_dbfs: f64,
        noise_ceiling_dbfs: Option<f64>,
    ) -> Result<Self, String> {
        if !valid_volume(volume) {
            return Err(
                "source volume unavailable or outside 0..300%; leaving it untouched".into(),
            );
        }
        let base_db = wpctl_to_db(volume);
        Ok(Self {
            base_db,
            applied_db: base_db,
            applied_volume: volume,
            target_dbfs,
            noise_ceiling_dbfs,
            window: None,
            allowed_db: ANY_VOLUME_DB,
            unproven_ceiling_db: None,
            hand_rest_s: None,
            extractor: FeatureExtractor::new(),
            peak_hold: None,
            policy: GainPolicy::new(agc_config(target_dbfs, base_db, noise_ceiling_dbfs))?,
            faulted: false,
            last_request: None,
        })
    }

    pub(super) fn for_calibration(
        volume: f32,
        target: f64,
        noise: Option<f64>,
    ) -> Result<Self, String> {
        let mut controller = Self::new(volume, target, noise)?;
        controller.extractor = FeatureExtractor::for_calibration();
        controller.peak_hold = Some(PeakHold::EMPTY);
        // A pass is a measurement somebody waits on: near the comfort zone it
        // moves five times as fast as the daemon's creep, so a voice a few
        // decibels short gets there within a second or two of speech.
        controller.policy = GainPolicy::new(Config {
            rise_db_per_s: 2.0,
            fall_db_per_s: 3.0,
            ..agc_config(target, controller.base_db, noise)
        })?;
        Ok(controller)
    }

    pub(super) fn applied_volume(&self) -> f32 {
        self.applied_volume
    }
    pub(super) fn applied_db(&self) -> f64 {
        self.applied_db
    }
    pub(super) fn primary_dbfs(&self) -> Option<f64> {
        self.extractor.primary_dbfs()
    }
    pub(super) fn noise_is_upper_bound(&self) -> bool {
        self.extractor.noise_is_upper_bound()
    }

    /// How much the metered level is moving, in dB. For the daemon's log, while
    /// the threshold that will use it is still being measured.
    pub(super) fn modulation_db(&self) -> f64 {
        self.extractor.modulation_db()
    }

    /// Confine every future write to the limits somebody drew, by hand or by
    /// speaking close and far.
    pub(super) fn set_window(&mut self, low: f32, high: f32) -> bool {
        // wpctl readback/setter use hundredths. Round both bounds inward;
        // no automatic write may turn a positive microphone into zero/mute.
        if !valid_volume(low) || !valid_volume(high) || low > high {
            self.actuator_fault();
            return false;
        }
        let low = ((f64::from(low) * 100.0 - 1e-4).ceil().max(1.0) / 100.0) as f32;
        let high = ((f64::from(high) * 100.0 + 1e-4).floor() / 100.0) as f32;
        if !valid_volume(low) || !valid_volume(high) || low > high || high == 0.0 {
            self.actuator_fault();
            return false;
        }
        let changed = self.window.is_some_and(|old| old != (low, high));
        self.window = Some((low, high));
        if self
            .policy
            .set_external_gain_bounds(
                wpctl_to_db(low) - self.base_db,
                wpctl_to_db(high) - self.base_db,
            )
            .is_err()
        {
            self.actuator_fault();
            return false;
        }
        if changed && !self.faulted {
            // Redrawing the range is explicit consent, unlike a timer/reconnect.
            self.policy.rearm();
            self.last_request = None;
        }
        true
    }

    /// Where Even out plays before the volume, a volume past the microphone's
    /// own range undoes it: 100% is the most, and the only one where the
    /// microphone has no volume of its own (`software_only`).
    pub(super) fn follow_even_out(&mut self, before_volume: bool, software_only: bool) {
        let allowed = match (before_volume, software_only) {
            (false, _) => ANY_VOLUME_DB,
            (true, false) => (f64::NEG_INFINITY, 0.0),
            (true, true) => (0.0, 0.0),
        };
        if allowed != self.allowed_db {
            self.allowed_db = allowed;
            self.bound_policy();
        }
    }

    /// Is the volume one nothing said would correct?
    fn volume_disallowed(&self) -> bool {
        let (low, high) = self.window_bounds();
        !(low - WRITE_THRESHOLD_DB..=high + WRITE_THRESHOLD_DB).contains(&self.applied_db)
    }

    /// A denoiser downstream means the measured raw floor never reaches a
    /// listener, so it must not veto a boost. Live, because the user can toggle
    /// noise reduction at any time.
    pub(super) fn set_noise_ceiling(&mut self, noise_ceiling_dbfs: Option<f64>) {
        self.noise_ceiling_dbfs = noise_ceiling_dbfs;
        self.policy.set_noise_ceiling_dbfs(noise_ceiling_dbfs);
    }

    pub(super) fn interrupt(&mut self) {
        self.extractor.interrupt();
        if let Some(hold) = &mut self.peak_hold {
            *hold = PeakHold::EMPTY;
        }
        self.policy.interrupt_tracking();
        // Cancel a correction accumulated against audio that has gone.
        let _ = self
            .policy
            .synchronize_external_gain(self.applied_db - self.base_db);
        self.last_request = None;
    }

    pub(super) fn begin_capture(&mut self) {
        self.interrupt();
        self.extractor.begin_capture();
        // Limits somebody drew are their own bound. `wpctl` writes hundredths:
        // one rounded past the bound would read as a volume out of range.
        self.unproven_ceiling_db = self.window.is_none().then(|| {
            // A microphone left low comes back to 100% at once.
            let highest = db_to_wpctl((self.applied_db + UNPROVEN_RISE_DB).max(0.0));
            wpctl_to_db((highest * 100.0).floor() / 100.0).min(MAX_VOL_DB)
        });
        self.level_from_here();
    }

    /// Follow the voice from the volume in force.
    fn level_from_here(&mut self) {
        self.hand_rest_s = None;
        if !self.faulted {
            self.policy.rearm();
        }
        self.bound_policy();
    }

    /// Hold the policy's integrator to the bounds in force, so it does not
    /// wind up past them.
    fn bound_policy(&mut self) {
        let (low, high) = self.window_bounds();
        if self
            .policy
            .set_external_gain_bounds(low - self.base_db, high - self.base_db)
            .is_err()
        {
            self.actuator_fault();
        }
    }

    /// The volume a calibration pass just set is no hand on the slider.
    pub(super) fn adopt_calibrated_volume(&mut self, volume: f32) -> Result<(), String> {
        self.external_volume_change(volume)?;
        self.begin_capture();
        Ok(())
    }

    /// Other filters play before the meter: the voice's level is a guess
    /// until the person speaks through them.
    pub(super) fn filters_changed(&mut self) {
        self.extractor.distrust_voice_level();
    }

    /// The quieter voice is the person's, on a microphone turned down: level
    /// from it, with no bound left to prove.
    pub(super) fn person_is_quieter(&mut self) {
        self.extractor.relearn_voice();
        self.unproven_ceiling_db = None;
        self.bound_policy();
    }

    /// Start from a voice that reaches `dbfs` at 100% volume.
    pub(super) fn remember_voice(&mut self, dbfs: f64) {
        self.extractor.remember_voice_level(dbfs + self.base_db);
    }

    /// The level at 100% volume of the voice heard in this capture.
    pub(super) fn heard_voice(&self) -> Option<f64> {
        Some(self.extractor.confirmed_voice_level()? - self.base_db)
    }

    /// Re-baseline AND zero the old correction. A user's slider is not permission
    /// to reapply the previous gain on top of their new value.
    ///
    /// Whether it also takes the wheel away depends on where the new volume
    /// landed. Inside the calibrated window it does not: that window is the
    /// daemon's whole license, a calibration pass writes a volume into it by
    /// design, and latching there would leave the controller in `manual_hold`
    /// for every frame that follows. Outside the window somebody chose this
    /// volume and keeps it until the next capture. With none drawn it rests for
    /// [`HAND_REST_S`], and the voice is learned anew: whoever moved the volume
    /// is the one about to speak, wherever the microphone went. The volume the
    /// last write asked for is no hand's: it landed after its readback.
    pub(super) fn external_volume_change(&mut self, volume: f32) -> Result<bool, String> {
        if !valid_volume(volume) {
            self.actuator_fault();
            return Err("external source volume outside controllable range".into());
        }
        if self
            .last_request
            .is_some_and(|asked| !volume_changed(volume, asked))
        {
            return self.acknowledge_volume(volume, volume).map(|()| false);
        }
        self.rebase_to(volume)?;
        let latched = !self.volume_is_licensed(volume);
        if latched {
            self.policy.user_changed_gain();
            self.hand_rest_s = self.window.is_none().then_some(HAND_REST_S);
            self.unproven_ceiling_db = None;
            self.extractor.relearn_voice();
        }
        Ok(latched)
    }

    /// Take the wheel back after a failed write, from the volume the
    /// microphone reports: the write may have landed late.
    pub(super) fn recover(&mut self, volume: f32) -> Result<(), String> {
        if !valid_volume(volume) {
            return Err("source volume outside controllable range".into());
        }
        self.faulted = false;
        self.rebase_to(volume)?;
        self.level_from_here();
        Ok(())
    }

    /// Count gains from `volume`, the one in force, keeping what was heard.
    fn rebase_to(&mut self, volume: f32) -> Result<(), String> {
        let new_base = wpctl_to_db(volume);
        self.extractor.rebase(new_base - self.base_db);
        if let Some(hold) = &mut self.peak_hold {
            hold.level += new_base - self.base_db;
        }
        self.base_db = new_base;
        self.applied_db = new_base;
        self.applied_volume = volume;
        self.policy = GainPolicy::new(agc_config(
            self.target_dbfs,
            new_base,
            self.noise_ceiling_dbfs,
        ))?;
        self.bound_policy();
        self.last_request = None;
        Ok(())
    }

    /// Is this volume one the calibration already vouched for?
    fn volume_is_licensed(&self, volume: f32) -> bool {
        self.licensed()
            .is_some_and(|(low, high)| (low..=high).contains(&volume))
    }

    /// The range this device is licensed to move inside, if it has one.
    pub(super) fn window(&self) -> Option<(f32, f32)> {
        self.window
    }

    /// The part of [`Self::window`] that Even out leaves
    /// ([`Self::follow_even_out`]).
    pub(super) fn licensed(&self) -> Option<(f32, f32)> {
        let (least, most) = self.allowed_db;
        let allowed = |volume: f32| volume.clamp(db_to_wpctl(least), db_to_wpctl(most));
        self.window.map(|(low, high)| (allowed(low), allowed(high)))
    }

    /// Is the level currently outside the range it is licensed to be in?
    fn volume_outside_window(&self) -> bool {
        self.window.is_some() && !self.volume_is_licensed(self.applied_volume)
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
        if !valid_volume(requested) || !valid_volume(volume) || volume == 0.0 {
            self.actuator_fault();
            return Err("invalid or zero actuator readback".into());
        }
        if self.window.is_some() && !self.volume_is_licensed(volume) {
            self.actuator_fault();
            return Err("actuator readback outside calibrated window".into());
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

    /// The gain window in decibels: the calibrated range when there is one, and
    /// the daemon's own bounds when there is not.
    fn window_bounds(&self) -> (f64, f64) {
        let (low, high) = self.licensed().map_or_else(
            || {
                let high = self.unproven_ceiling_db.unwrap_or(MAX_VOL_DB);
                (MIN_VOL_DB.min(self.base_db), high)
            },
            |(low, high)| (wpctl_to_db(low), wpctl_to_db(high)),
        );
        let (least, most) = self.allowed_db;
        (low.clamp(least, most), high.clamp(least, most))
    }

    /// Match the existing setter's decimal quantization BEFORE requesting a
    /// write, then keep the result inside the calibrated window, or nowhere.
    /// The lower bound rounds inward so readback stays inside the policy.
    fn quantize_into_window(&self, target_db: f64, lower: f64) -> f32 {
        let minimum_knob = self
            .licensed()
            .map_or((db_to_wpctl(lower) * 100.0).ceil() / 100.0, |(low, _)| low);
        let quantized = ((db_to_wpctl(target_db) * 100.0).round() / 100.0).clamp(minimum_knob, 3.0);
        self.licensed()
            .map_or(quantized, |(low, high)| quantized.clamp(low, high))
    }

    /// Ask the policy what this frame is worth, after reconciling peak safety
    /// with the volume that is actually applied.
    ///
    /// The daemon's peak safety is about clipping, not about the loudness
    /// somebody chose, so its ceiling is not `target + deadband`: the target is
    /// an envelope of peaks and this is an instantaneous sample peak, so every
    /// ordinary vocal crest would trip the guard and throw the accumulated boost
    /// away faster than the rate law gathers it (a webcam that needs 300% would
    /// hover 12 dB under the target).
    fn decide(
        &mut self,
        features: &Features,
        peak_dbfs: f64,
        applied_gain: f64,
        dt: f64,
        paused: bool,
    ) -> Result<Decision, String> {
        let peak_before_gain = peak_dbfs - applied_gain;
        let (guard_peak, ceiling) = match &mut self.peak_hold {
            Some(hold) if peak_dbfs.is_finite() => {
                (hold.observe(peak_before_gain, dt), PASS_PEAK_CEILING_DBFS)
            }
            _ => (peak_before_gain, PEAK_CEILING_DBFS),
        };
        // A boost not yet applied, waiting for the write interval or a coarse
        // hardware step, is dropped once it would carry this peak over the
        // ceiling. Pending downward steps are kept.
        let pending = self.policy.current_gain_db();
        if !features.muted
            && !features.discontinuity
            && !self.faulted
            && !self.volume_outside_window()
            && pending > applied_gain
            && guard_peak + pending > ceiling
        {
            self.policy.synchronize_external_gain(applied_gain)?;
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
        if self.faulted && !decision.mute {
            decision.state = "actuator_fault";
        }
        Ok(decision)
    }

    pub(super) fn observe(
        &mut self,
        peak_dbfs: f64,
        dt: f64,
        muted: bool,
        admissible: bool,
    ) -> Result<ControlStep, String> {
        if let Some(left) = &mut self.hand_rest_s {
            *left -= dt;
            if *left <= 0.0 {
                self.level_from_here();
            }
        }
        let applied_gain = self.applied_db - self.base_db;
        if !admissible {
            self.policy.interrupt_tracking();
        }
        // A pass hears one person asked to speak, however faint.
        let faint = self.peak_hold.is_none() && peak_dbfs - self.applied_db < FAINTEST_VOICE_DBFS;
        let features = if muted || self.applied_volume == 0.0 {
            self.extractor.source_muted()
        } else {
            self.extractor
                .observe(peak_dbfs, applied_gain, dt, admissible && !faint)
        };
        if self.unproven_ceiling_db.is_some() && self.extractor.voice_proven() {
            self.unproven_ceiling_db = None;
            self.bound_policy();
        }
        // A frame no louder than the noise floor by the margin of trusted
        // speech is a pause, whatever the speech window still holds, and so is
        // a dip far under the voice: the volume waits for the voice to come back.
        // A voice nobody heard for long enough moves nothing either.
        let paused = faint
            || peak_dbfs - applied_gain < features.noise_dbfs + TRUSTED_SNR_DB
            || self.extractor.dipped()
            || self.extractor.voice_unknown();
        let mut decision = self.decide(&features, peak_dbfs, applied_gain, dt, paused)?;
        let (lower, upper) = self.window_bounds();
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
            target_db,
            requested_volume,
            paused,
            speaker: self.extractor.speaker().filter(|_| !paused),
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
        // A volume outside the window is not a gain decision, it is a license
        // being broken, and fixing it needs no evidence at all: the person drew
        // a range and the level is not in it. Waiting for trusted speech meant a
        // range set by hand did nothing until somebody talked, which reads, and
        // was reported, as a switch that does not switch anything on.
        let may_write = !self.faulted
            && (tracking
                || ((self.volume_outside_window() || self.volume_disallowed())
                    && !matches!(decision.state, "manual_hold" | "muted")));
        let quantized = self.quantize_into_window(target_db, lower);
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
