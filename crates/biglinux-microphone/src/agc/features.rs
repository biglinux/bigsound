//! The level of a voice, and whether one sounds, from the peaks of a meter.
//!
//! A peak follower and an energy gate, which cannot tell who is speaking. A
//! pass asks the person to speak; through a recording, [`super::input_level`]
//! keeps the loudest speaker apart from the others.

use std::collections::VecDeque;

use crate::gain_policy::Features;

pub(crate) struct FeatureExtractor {
    noise_floor: Option<f64>,
    /// Peaks at or under this are not heard.
    audibility_floor: f64,
    /// Peak-follower envelope of the speaking level, in the baseline's dB frame.
    speech_env: Option<f64>,
    /// Seconds of "still speaking" left, bridging the gaps between words.
    hold_s: f64,
    /// Seconds of voice heard as a dip under the envelope since a frame of
    /// speech last came near it; pauses do not count and do not reset it.
    dip_s: f64,
    /// Whether the last frame was a dip the envelope ignored.
    dipped: bool,
    /// A level that has not changed, and for how long. A voice never holds one
    /// level for seconds; a fan, a fridge or a tone does nothing else.
    flat_level: Option<f64>,
    flat_s: f64,
    /// The two low-pass envelopes whose difference is the syllabic band, and the
    /// running average of that band's magnitude, in dB.
    band_fast: Option<f64>,
    band_slow: Option<f64>,
    modulation_db: f64,
    /// Which side of its center the band-passed envelope was on, and how often
    /// it has been changing sides, in Hz.
    band_sign: Option<bool>,
    /// Observed audio time, and when the recent crossings happened on it.
    clock_s: f64,
    crossings: VecDeque<f64>,
}

impl FeatureExtractor {
    /// A peak this far over the floor is speech.
    ///
    /// Measured on a webcam at a normal distance: peaks at -33 dBFS over a
    /// converter floor of -40 dBFS, 7 dB. A 12 dB margin misses that voice, and
    /// a peak taken for no speech lets the floor climb into it. A fan 6 dB over
    /// the floor holds one level, and `FLAT_S` hands it to the floor.
    const SPEECH_MARGIN_DB: f64 = 6.0;
    /// The floor drops toward a new quietest level quickly and leaks upward only
    /// in silence, so speech never drags the floor up underneath itself.
    const FLOOR_FALL: f64 = 0.10;
    const FLOOR_RISE: f64 = 0.01;
    /// Fast attack, slow release: the envelope tracks the sustained speaking
    /// peak, not each syllable.
    ///
    /// At 0.3 s a single 50 ms frame 20 dB over the voice, a door or a cough,
    /// moves the envelope about 3 dB, and a voice reaches its level inside a
    /// second. An instant attack would take the door for the speaking level and
    /// keep it, as the envelope is frozen in silence.
    const ATTACK_TAU_S: f64 = 0.3;
    const RELEASE_TAU_S: f64 = 5.0;
    const HOLD_S: f64 = 0.5;
    /// A frame this far under the envelope is a gap between words or the voice
    /// gate closing, not a quieter voice, and does not pull the level down.
    /// ITU-T P.56 counts speech down to 15.9 dB under its active level; this
    /// envelope follows peaks, a few dB over that level.
    const DIP_DB: f64 = 20.0;
    /// Longer than the hold and the voice gate's release together: a voice
    /// that stays this far down is a quieter voice, and the envelope follows it.
    const DIP_FOLLOW_S: f64 = 1.5;
    /// What the converter has to deliver before anything is a voice, at the
    /// volume set now: a microphone at 30% volume presents a voice around -76
    /// dBFS.
    ///
    /// An empty room at 157% capture reads -98 to -112 dBFS; the same room with
    /// a person talking reads -5 to -24. The analyzer censors at -120, so the
    /// floor of a quiet room is a bound, and room tone 10-22 dB over it would
    /// clear `SPEECH_MARGIN_DB` and turn the capture up to its maximum. This is
    /// 30 dB over the censor and 14 under the weakest voice measured.
    const SILENCE_DBFS: f64 = -90.0;
    /// The band of the syllable rate, in hertz, and the decay of the running
    /// average that measures how strongly the level moves inside it.
    ///
    /// Speech is amplitude-modulated near 4 Hz in every language measured,
    /// which the speech transmission index (STI, over octave bands from 0.63 to
    /// 12.5 Hz) takes as given; a fan, a fridge or a ventilation duct moves by
    /// fractions of a decibel from one tenth of a second to the next. The band
    /// is wider than the 3-5 Hz of the syllable rate for careful speech, held
    /// words and fast talkers. Television and music may satisfy it too.
    ///
    /// The measure is in decibels, a ratio, so it holds for a whisper and a
    /// shout and for any capsule and room.
    const SYLLABIC_LOW_HZ: f64 = 1.5;
    const SYLLABIC_HIGH_HZ: f64 = 10.0;
    const MODULATION_AVERAGE_S: f64 = 0.15;
    /// Depth is not enough: a machine switched on is a step, which lands in
    /// this band once and would read as speech for two and a half seconds. A
    /// step crosses the band-passed envelope's center once, and syllables cross
    /// it twice each.
    const MODULATION_RATE_HZ: f64 = 1.5;
    /// Crossings are counted over this window: an exponential average cannot
    /// tell one crossing from a slow rhythm without letting a step through or
    /// taking a second to believe a voice, and a pass lasts five.
    const RATE_WINDOW_S: f64 = 1.0;
    /// Modulation this deep is evidence compatible with speech, not proof.
    ///
    /// Measured through this filter pair on synthetic envelopes: a machine
    /// wandering 1 dB at 0.2 Hz reads 0.02 dB; speech-shaped modulation reads
    /// 1.5 dB at 6 Hz / 8 dB deep, 2.2 dB at 4 Hz / 12 dB, and 4.2 dB at 2 Hz /
    /// 30 dB. The flattest speech-like envelope of the tests (6 dB peak to peak
    /// at 1.7 Hz) reads 0.87 dB.
    const MODULATION_MIN_DB: f64 = 0.35;
    /// Once talking, the bar drops: a sustained vowel or a held note modulates
    /// less than the sentence around it, and dropping the speaker mid-word is
    /// how a controller starts hunting.
    const MODULATION_KEEP_DB: f64 = 0.2;
    /// After this long at one level, whatever it is becomes part of the room.
    /// Without it a fan that starts loud enough is "speech" for as long as it
    /// runs, because the floor only ever leaks upward while nothing is speaking.
    const FLAT_S: f64 = 2.0;
    const FLAT_TOLERANCE_DB: f64 = 1.0;

    pub(crate) fn new() -> Self {
        Self {
            noise_floor: None,
            audibility_floor: Self::SILENCE_DBFS,
            speech_env: None,
            hold_s: 0.0,
            dip_s: 0.0,
            dipped: false,
            flat_level: None,
            flat_s: 0.0,
            band_fast: None,
            band_slow: None,
            modulation_db: 0.0,
            band_sign: None,
            clock_s: 0.0,
            crossings: VecDeque::new(),
        }
    }

    pub(super) fn for_calibration() -> Self {
        Self {
            audibility_floor: -120.0,
            ..Self::new()
        }
    }

    /// A new recording starts, with none of the last one's envelope.
    pub(super) fn begin_capture(&mut self) {
        self.interrupt();
        self.speech_env = None;
    }

    /// How often that modulation changes direction, in Hz: the rhythm.
    pub(super) fn cross_hz(&self) -> f64 {
        self.crossings.len() as f64 / Self::RATE_WINDOW_S
    }

    /// Band-pass the level envelope over the syllabic band: a low-pass at the
    /// top of the band minus a low-pass at the bottom of it. Also counts how
    /// often the result crosses its own center.
    fn track_syllabic_band(&mut self, peak: f64, dt: f64) {
        let alpha = |hz: f64| 1.0 - (-dt * std::f64::consts::TAU * hz).exp();
        let fast = self.band_fast.map_or(peak, |prev| {
            prev + (peak - prev) * alpha(Self::SYLLABIC_HIGH_HZ)
        });
        let slow = self.band_slow.map_or(peak, |prev| {
            prev + (peak - prev) * alpha(Self::SYLLABIC_LOW_HZ)
        });
        self.band_fast = Some(fast);
        self.band_slow = Some(slow);
        self.modulation_db += ((fast - slow).abs() - self.modulation_db)
            * (1.0 - (-dt / Self::MODULATION_AVERAGE_S).exp());
        self.clock_s += dt;
        let above = fast >= slow;
        if self.band_sign.is_some_and(|was| was != above) {
            self.crossings.push_back(self.clock_s);
        }
        self.band_sign = Some(above);
        while self
            .crossings
            .front()
            .is_some_and(|at| self.clock_s - at > Self::RATE_WINDOW_S)
        {
            self.crossings.pop_front();
        }
    }

    /// How long the level has sat still, within a tolerance. A voice never
    /// holds one level; a fan, a fridge or a tone does nothing else.
    fn track_flatness(&mut self, peak: f64, dt: f64) {
        if self
            .flat_level
            .is_some_and(|v| (peak - v).abs() <= Self::FLAT_TOLERANCE_DB)
        {
            self.flat_s += dt;
        } else {
            self.flat_level = Some(peak);
            self.flat_s = dt;
        }
    }

    /// A person talking modulates their own level; a machine does not. The bar
    /// is lower once talking has started, so a held vowel does not drop the
    /// speaker mid-word. Asked before the hold is advanced for this frame:
    /// "already talking" is the previous frame's hold.
    fn sounds_modulated(&self) -> bool {
        let talking = self.hold_s > 0.0;
        let bar = if talking {
            Self::MODULATION_KEEP_DB
        } else {
            Self::MODULATION_MIN_DB
        };
        self.modulation_db >= bar && (talking || self.cross_hz() >= Self::MODULATION_RATE_HZ)
    }

    /// Fast attack to each loud frame, slow release across a bridged gap,
    /// and frozen in real silence and in a dip: a pause must never decay the
    /// measured level into the noise and invite a boost of nothing.
    fn advance_envelope(&mut self, env: f64, peak: f64, dt: f64, follows: bool) -> f64 {
        let tau = if peak > env {
            Self::ATTACK_TAU_S
        } else {
            Self::RELEASE_TAU_S
        };
        if !follows {
            return env;
        }
        let env = match self.speech_env {
            Some(env) => env + (peak - env) * (1.0 - (-dt / tau).exp()),
            None => peak,
        };
        self.speech_env = Some(env);
        env
    }

    /// The floor follows the quietest level down quickly, and climbs only
    /// toward something that has held still. "Not speech" is not permission to
    /// climb: a voice the margin happened to miss would be absorbed, and then
    /// it could never clear the margin again.
    fn advance_floor(&mut self, floor: f64, peak: f64, dt: f64) -> f64 {
        let floor = if peak < floor {
            floor + (peak - floor) * (1.0 - (1.0 - Self::FLOOR_FALL).powf(dt / 0.05))
        } else if self.flat_s >= Self::FLAT_S {
            floor + (peak - floor) * (1.0 - (1.0 - Self::FLOOR_RISE).powf(dt / 0.05))
        } else {
            floor
        };
        self.noise_floor = Some(floor);
        floor
    }

    /// Whether the last frame was a dip the envelope ignored: a pause inside
    /// speech, which moves nothing.
    pub(super) fn dipped(&self) -> bool {
        self.dipped
    }

    /// Missing audio is not silence. Drop what a stopped capture cannot vouch
    /// for, and keep the level this microphone was already at.
    pub(super) fn interrupt(&mut self) {
        self.noise_floor = None;
        self.hold_s = 0.0;
        self.dip_s = 0.0;
        self.dipped = false;
        self.flat_level = None;
        self.flat_s = 0.0;
        self.band_fast = None;
        self.band_slow = None;
        self.modulation_db = 0.0;
        self.band_sign = None;
        self.crossings.clear();
    }

    fn untrusted(&self, discontinuity: bool) -> Features {
        // Finite placeholders that carry no evidence and cannot authorize a boost.
        let floor = self.noise_floor.unwrap_or(-120.0);
        Features {
            speech_dbfs: self.speech_env.unwrap_or(floor),
            noise_dbfs: floor,
            speech_probability: 0.0,
            snr_db: 0.0,
            discontinuity,
        }
    }

    /// Input is the selected meter's post-volume sample peak. A denoiser is
    /// nonlinear, so normalization is an approximation. Normalized before it
    /// updates any history. `dt` is observed audio time.
    ///
    /// `admissible` is the caller's judgment that this frame is loud enough to
    /// be a voice. An inadmissible one teaches the floor, as part of the room,
    /// and never counts as speech.
    pub(crate) fn observe(
        &mut self,
        measured_peak: f64,
        applied_gain: f64,
        dt: f64,
        admissible: bool,
    ) -> Features {
        // NaN must be rejected, so `dt` is range-checked only after `is_finite`.
        if !measured_peak.is_finite()
            || !applied_gain.is_finite()
            || !dt.is_finite()
            || dt <= 0.0
            || dt > 0.1
        {
            self.interrupt();
            return self.untrusted(true);
        }
        // Test the analyzer floor before subtracting gain: -110 measured with +28
        // of gain is a valid -138 at baseline. On a raw source, <= -120 means
        // censored data: an upper bound on the noise, not silence and not a mute.
        if measured_peak <= -120.0 {
            return self.observe_censored(applied_gain);
        }
        let peak = measured_peak - applied_gain;
        if !peak.is_finite() {
            self.interrupt();
            return self.untrusted(true);
        }
        let floor = *self.noise_floor.get_or_insert(peak);
        // Until speech is heard the envelope is the frame itself: speech
        // seeds it, not a loud frame of noise before it.
        let env = self.speech_env.unwrap_or(peak);

        self.track_syllabic_band(peak, dt);
        self.track_flatness(peak, dt);

        let audible = measured_peak > self.audibility_floor;
        let voiced_now = admissible
            && audible
            && self.sounds_modulated()
            && peak - floor >= Self::SPEECH_MARGIN_DB
            && self.flat_s < Self::FLAT_S;
        let active = self.advance_hold(voiced_now, audible && admissible, dt);
        let below = active
            && self
                .speech_env
                .is_some_and(|level| peak < level - Self::DIP_DB);
        if active && !below {
            self.dip_s = 0.0;
        } else if below && voiced_now {
            self.dip_s += dt;
        }
        self.dipped = below && self.dip_s < Self::DIP_FOLLOW_S;

        let follows = active && !self.dipped;
        let env = self.advance_envelope(env, peak, dt, follows);
        let floor = self.advance_floor(floor, peak, dt);
        Features {
            speech_dbfs: env,
            noise_dbfs: floor,
            // Authorization, not a calibrated P(speech).
            speech_probability: if active { 1.0 } else { 0.0 },
            snr_db: if active { env - floor } else { peak - floor },
            discontinuity: false,
        }
    }

    /// A frame at the analyzer floor only bounds the noise from above.
    fn observe_censored(&mut self, applied_gain: f64) -> Features {
        let bound = -120.0 - applied_gain;
        self.noise_floor = Some(self.noise_floor.map_or(bound, |old| old.max(bound)));
        self.hold_s = 0.0;
        self.dipped = false;
        self.flat_level = None;
        self.flat_s = 0.0;
        self.untrusted(false)
    }

    /// Whether the envelope tracks this frame. The hold bridges the gaps between
    /// words; it must not bridge a room. Silence ends the hold outright, so a
    /// single tap on the desk buys half a second of tracking and not a
    /// conversation's worth.
    fn advance_hold(&mut self, voiced_now: bool, admissible_sound: bool, dt: f64) -> bool {
        self.hold_s = if voiced_now {
            Self::HOLD_S
        } else if admissible_sound {
            (self.hold_s - dt).max(0.0)
        } else {
            0.0
        };
        voiced_now || self.hold_s > 0.0
    }
}

#[cfg(test)]
#[path = "features_tests.rs"]
mod tests;
