//! The microphone's volume while a program records.
//!
//! The ride of the voice graph brings a voice to its loudness, so the volume
//! only keeps the voice inside what the microphone's converter takes: one that
//! overloads it is lowered at once, and one too faint for it is raised a little
//! at a time. Between the two nothing moves. Where no voice graph plays, the
//! volume is the only thing that sets the loudness, and keeps it in a narrower
//! range. Kept independent of PipeWire, so the rules can be tested alone.

use std::collections::VecDeque;

use super::control::{db_to_wpctl, valid, volume_changed, wpctl_to_db};
use super::features::FeatureExtractor;

/// The voice levels, as the envelope of its peaks in dBFS, that move nothing,
/// and the one a voice outside them is brought to.
#[derive(Clone, Copy)]
struct Range {
    least: f64,
    most: f64,
    aim: f64,
}

/// With the ride after it. A voice over the range is left to the guard against
/// overload.
const RIDDEN: Range = Range {
    least: -30.0,
    most: f64::INFINITY,
    aim: -15.0,
};
/// The volume alone sets the loudness: the meter's Good zone.
const ALONE: Range = Range {
    least: -13.0,
    most: -6.0,
    aim: -9.0,
};

/// A frame of speech at this peak overloads the converter, once two come within
/// [`HOT_WITHIN_S`].
const HOT_DBFS: f64 = -3.0;
/// The same in a graph that mixes two channels down, which halves a voice that
/// arrives in one.
const HOT_MIXED_DBFS: f64 = HOT_DBFS - 6.0;
const HOT_WITHIN_S: f64 = 1.0;
const HOT_CUT_DB: f64 = 6.0;
/// The most one write moves the volume otherwise, and the rest between writes.
const STEP_DB: f64 = 3.0;
const REST_S: f64 = 0.5;
/// A volume set by hand rests this long before a microphone with no volume of
/// its own goes back to 100%: the time to finish moving a slider.
const HAND_REST_S: f64 = 3.0;

/// The lowest volume a recording starts from, unless the voice is known to need
/// less (see [`InputLevel::fits_at`]).
const START_VOLUME: f32 = 0.5;
/// Volumes under this are the person's silence.
const LEAST_VOLUME: f32 = 0.01;
const WHOLE_VOLUME: f32 = 1.0;
const MOST_VOLUME: f32 = 3.0;

/// PipeWire's part of the volume, which it applies after the ride, that stays:
/// a mixer with fine steps leaves less.
const MOST_SOFTWARE_DB: f64 = 0.5;
/// Raises asked of a mixer with coarse steps before its next one is given up.
const MOST_CLIMBS: u32 = 4;

/// The faintest voice followed, as a peak at 100% volume. The voice gate leaves
/// what is no voice under it.
const FAINTEST_VOICE_DBFS: f64 = -60.0;
/// Speech this close to the loudest is the person's, nearest the microphone.
const PERSON_WITHIN_DB: f64 = 7.0;

/// The loudest second of the last minute of speech, by the envelope of its
/// peaks at 100% volume. Somebody farther away never lowers it at once, so no
/// distant voice raises the volume between two of the person's sentences.
#[derive(Default)]
struct LoudestSpeech {
    /// The highest envelope of each second.
    seconds: VecDeque<f64>,
    /// The second being heard, and how much of it was.
    current: Option<f64>,
    current_s: f64,
}

impl LoudestSpeech {
    const MOST_SECONDS: usize = 60;
    /// Speech heard before it tells a level.
    const LEAST_SECONDS: usize = 3;

    fn hear(&mut self, envelope: f64, dt: f64) {
        self.current = Some(self.current.map_or(envelope, |most| most.max(envelope)));
        self.current_s += dt;
        if self.current_s < 1.0 - 1e-9 {
            return;
        }
        if self.seconds.len() == Self::MOST_SECONDS {
            self.seconds.pop_front();
        }
        self.seconds.extend(self.current.take());
        self.current_s = 0.0;
    }

    fn level(&self) -> Option<f64> {
        (self.seconds.len() >= Self::LEAST_SECONDS).then(|| {
            self.seconds
                .iter()
                .chain(&self.current)
                .copied()
                .fold(f64::NEG_INFINITY, f64::max)
        })
    }
}

/// The microphone and what plays after it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Placement {
    /// The ride of the voice graph follows it.
    pub(super) ridden: bool,
    /// The graph mixes two channels down.
    pub(super) mixed: bool,
    /// PipeWire applies the whole volume: the microphone has none.
    pub(super) software_only: bool,
}

/// A raise the mixer has not answered yet.
#[derive(Clone, Copy)]
struct Climb {
    from: f32,
    hardware_db: f64,
    raises: u32,
}

/// What a frame said of the speech in it.
#[derive(Debug, PartialEq)]
pub(super) struct Heard {
    /// The volume to write now.
    pub(super) request: Option<f32>,
    /// It is speech of whoever speaks loudest.
    pub(super) person: bool,
}

pub(super) struct InputLevel {
    placement: Placement,
    /// The limits somebody drew.
    limits: Option<(f32, f32)>,
    volume: f32,
    /// PipeWire's part of it.
    software_db: f64,
    extractor: FeatureExtractor,
    loudest: LoudestSpeech,
    /// A level left its [`Range`] and has not reached the aim yet.
    walking: bool,
    /// Since the last frame that overloaded the converter.
    since_hot_s: f64,
    /// Until the next write, and until a volume set by hand has rested.
    rest_s: f64,
    hand_rest_s: f64,
    /// The volume, in dB, a voice overloaded the converter over in this
    /// recording.
    ceiling_db: f64,
    /// The volume in force was set by hand in this recording.
    by_hand: bool,
    climb: Option<Climb>,
    /// The mixer has no step left this recording.
    topped: bool,
    /// The volume in force is already the mixer's step.
    trimmed: bool,
    /// Raise the volume to where recordings start.
    starting: bool,
    start_volume: f32,
    /// See [`Self::measured`].
    measured: f32,
    last_request: Option<f32>,
    /// The volume is unknown after a failed write.
    faulted: bool,
}

/// `wpctl` reads and writes hundredths.
fn hundredths(volume: f32) -> f32 {
    (volume * 100.0).round() / 100.0
}

impl InputLevel {
    pub(super) fn new(volume: f32, software_db: f64) -> Result<Self, String> {
        Ok(Self {
            placement: Placement::default(),
            limits: None,
            volume: valid(volume)?,
            software_db,
            extractor: FeatureExtractor::new(),
            loudest: LoudestSpeech::default(),
            walking: false,
            since_hot_s: f64::INFINITY,
            rest_s: 0.0,
            hand_rest_s: 0.0,
            ceiling_db: f64::INFINITY,
            by_hand: false,
            climb: None,
            topped: false,
            trimmed: false,
            starting: false,
            start_volume: START_VOLUME,
            measured: 0.0,
            last_request: None,
            faulted: false,
        })
    }

    pub(super) fn volume(&self) -> f32 {
        self.volume
    }

    pub(super) fn volume_db(&self) -> f64 {
        wpctl_to_db(self.volume)
    }

    pub(super) fn limits(&self) -> Option<(f32, f32)> {
        self.limits
    }

    /// Keep to the limits somebody drew; whether they hold a volume that can
    /// be written.
    pub(super) fn set_limits(&mut self, low: f32, high: f32) -> bool {
        if valid(low).is_err() || valid(high).is_err() {
            return false;
        }
        // Rounded inward, and never to 0, which mutes.
        let low = ((f64::from(low) * 100.0 - 1e-4).ceil().max(1.0) / 100.0) as f32;
        let high = ((f64::from(high) * 100.0 + 1e-4).floor() / 100.0) as f32;
        if low > high {
            return false;
        }
        if self.limits != Some((low, high)) {
            self.change_limits(Some((low, high)));
            self.by_hand = false;
        }
        true
    }

    pub(super) fn clear_limits(&mut self) {
        if self.limits.is_some() {
            self.change_limits(None);
        }
    }

    fn change_limits(&mut self, limits: Option<(f32, f32)>) {
        self.limits = limits;
        self.climb = None;
        self.topped = false;
    }

    /// The volume the last saved pass measured, 0 while none did.
    pub(super) fn measured(&mut self, volume: f32) {
        if volume != self.measured {
            self.measured = volume;
            self.fits_at(volume);
        }
    }

    /// The voice fits the converter at `volume`: no recording is raised past
    /// it to start.
    fn fits_at(&mut self, volume: f32) {
        if volume >= LEAST_VOLUME {
            self.start_volume = START_VOLUME.min(volume);
        }
    }

    pub(super) fn place(&mut self, placement: Placement) {
        if placement != self.placement {
            self.placement = placement;
            self.walking = false;
            self.climb = None;
        }
    }

    /// Other filters play before the meter: the levels heard through the ones
    /// before say nothing of a voice through these.
    pub(super) fn filters_changed(&mut self) {
        self.loudest = LoudestSpeech::default();
        self.walking = false;
    }

    /// The volumes that may be written. What PipeWire amplifies or lowers after
    /// the ride undoes it, so limits past 100% end there, and a microphone with
    /// no volume of its own takes none.
    pub(super) fn bounds(&self) -> (f32, f32) {
        if self.placement.ridden && self.placement.software_only {
            return (WHOLE_VOLUME, WHOLE_VOLUME);
        }
        let most = if self.placement.ridden {
            WHOLE_VOLUME
        } else {
            MOST_VOLUME
        };
        self.limits.map_or((LEAST_VOLUME, most), |(low, high)| {
            (low.min(most), high.min(most))
        })
    }

    pub(super) fn interrupt(&mut self) {
        self.extractor.interrupt();
        self.since_hot_s = f64::INFINITY;
        self.last_request = None;
    }

    pub(super) fn begin_recording(&mut self) {
        self.interrupt();
        self.extractor.begin_capture();
        self.by_hand = false;
        self.climb = None;
        self.topped = false;
        self.trimmed = false;
        self.walking = false;
        self.rest_s = 0.0;
        self.hand_rest_s = 0.0;
        self.starting = true;
        self.ceiling_db = f64::INFINITY;
    }

    /// Whether the speech of a whole [`LoudestSpeech`] level was heard.
    pub(super) fn heard_voice(&self) -> bool {
        self.loudest.level().is_some()
    }

    /// The volume in force changed, and not by a write of ours that landed
    /// late: a person set it.
    pub(super) fn moved(&mut self, volume: f32, software_db: f64) -> Result<(), String> {
        let volume = valid(volume)?;
        if self
            .last_request
            .is_some_and(|asked| !volume_changed(volume, asked))
        {
            return self.written(volume, software_db);
        }
        self.settle(volume, software_db);
        self.by_hand = true;
        self.starting = false;
        self.walking = false;
        self.climb = None;
        self.ceiling_db = f64::INFINITY;
        if volume > self.start_volume {
            self.start_volume = START_VOLUME;
        }
        self.last_request = None;
        self.rest_s = 0.0;
        self.hand_rest_s = HAND_REST_S;
        Ok(())
    }

    /// A person moved one channel against the others: the levels heard before
    /// say nothing of a voice from now on.
    pub(super) fn rebalanced(&mut self, volume: f32, software_db: f64) -> Result<(), String> {
        self.interrupt();
        self.loudest = LoudestSpeech::default();
        self.moved(volume, software_db)
    }

    /// A write left the volume at `volume`.
    pub(super) fn written(&mut self, volume: f32, software_db: f64) -> Result<(), String> {
        self.settle(valid(volume)?, software_db);
        if self
            .climb
            .is_some_and(|climb| self.hardware_db() > climb.hardware_db + MOST_SOFTWARE_DB)
        {
            self.climb = None;
        }
        self.starting = false;
        self.rest_s = self.rest_s.max(REST_S);
        Ok(())
    }

    /// PipeWire's part of the volume, read again.
    pub(super) fn settle(&mut self, volume: f32, software_db: f64) {
        self.volume = volume;
        self.software_db = software_db;
    }

    /// The volume a write left is unknown: ask for none until
    /// [`Self::recover`].
    pub(super) fn fault(&mut self) {
        self.faulted = true;
        self.interrupt();
    }

    pub(super) fn recover(&mut self, volume: f32, software_db: f64) -> Result<(), String> {
        self.settle(valid(volume)?, software_db);
        self.faulted = false;
        self.climb = None;
        self.last_request = None;
        Ok(())
    }

    /// The microphone's own part of the volume.
    fn hardware_db(&self) -> f64 {
        self.volume_db() - self.software_db
    }

    /// Hear a frame of `dt` seconds that peaks at `peak_dbfs`, metered at the
    /// volume in force.
    pub(super) fn hear(&mut self, peak_dbfs: f64, dt: f64, muted: bool) -> Heard {
        if muted || self.volume < LEAST_VOLUME {
            self.extractor.interrupt();
            return Heard {
                request: None,
                person: false,
            };
        }
        let volume_db = self.volume_db();
        self.rest_s -= dt;
        self.hand_rest_s -= dt;
        self.since_hot_s += dt;
        let audible = peak_dbfs - volume_db >= FAINTEST_VOICE_DBFS;
        let features = self.extractor.observe(peak_dbfs, volume_db, dt, audible);
        let speech = features.speech_probability > 0.5 && !self.extractor.dipped();
        if speech {
            self.loudest.hear(features.speech_dbfs, dt);
        }
        let person = speech
            && self
                .loudest
                .level()
                .is_some_and(|loudest| features.speech_dbfs >= loudest - PERSON_WITHIN_DB);
        let request = self
            .wanted(speech.then_some(peak_dbfs))
            .map(hundredths)
            .filter(|volume| {
                volume_changed(*volume, self.volume)
                    && self
                        .last_request
                        .is_none_or(|last| volume_changed(*volume, last))
            });
        Heard { request, person }
    }

    /// The last request is being written.
    pub(super) fn asked(&mut self, volume: f32) {
        self.last_request = Some(volume);
    }

    /// The volume wanted now, `peak` being that of a frame of speech; `None`
    /// for the one in force.
    fn wanted(&mut self, peak: Option<f64>) -> Option<f32> {
        if self.faulted {
            return None;
        }
        let (low, high) = self.bounds();
        if self.bound_now() && !(low..=high).contains(&self.volume) {
            return Some(self.volume.clamp(low, high));
        }
        if self.placement.ridden && self.placement.software_only {
            return None;
        }
        if self.starting {
            let start = self.start_volume.clamp(low, high);
            if self.volume < start {
                return Some(start);
            }
            self.starting = false;
        }
        if let Some(cut) = peak.and_then(|peak| self.overloaded(peak)) {
            // A volume set by hand under the limits is not brought up to them.
            return Some(cut.max(low).min(self.volume));
        }
        if self.rest_s > 0.0 || self.by_hand {
            return None;
        }
        if self.placement.ridden && self.climb.is_none() && self.software_db > MOST_SOFTWARE_DB {
            return self.trim(low);
        }
        peak?;
        self.walk(low, high)
    }

    /// Whether the bounds hold now: a volume set by hand past them stands,
    /// save where the microphone has none and the ride needs all of it.
    fn bound_now(&self) -> bool {
        !self.by_hand
            || self.placement.ridden && self.placement.software_only && self.hand_rest_s <= 0.0
    }

    /// The volume 6 dB down once two frames overloaded the converter, which no
    /// later raise passes.
    fn overloaded(&mut self, peak: f64) -> Option<f32> {
        let hot = if self.placement.ridden && self.placement.mixed {
            HOT_MIXED_DBFS
        } else {
            HOT_DBFS
        };
        // PipeWire's part of the volume comes after the converter.
        let converted = if self.placement.software_only {
            peak
        } else {
            peak - self.software_db
        };
        if converted < hot {
            return None;
        }
        if self.since_hot_s > HOT_WITHIN_S || self.rest_s > 0.0 {
            self.since_hot_s = 0.0;
            return None;
        }
        self.since_hot_s = f64::INFINITY;
        self.ceiling_db = self.volume_db() - HOT_CUT_DB;
        self.walking = false;
        self.climb = None;
        self.trimmed = false;
        self.rest_s = REST_S;
        let cut = db_to_wpctl(self.ceiling_db);
        self.fits_at(cut);
        Some(cut)
    }

    /// The volume without PipeWire's part of it, which leaves the mixer at the
    /// step it is on.
    fn trim(&mut self, low: f32) -> Option<f32> {
        if std::mem::replace(&mut self.trimmed, true) {
            return None;
        }
        // Rounded up: under its step, the mixer takes the one below.
        let volume = (db_to_wpctl(self.hardware_db()) * 100.0 - 1e-2).ceil() / 100.0;
        Some(volume.max(low))
    }

    /// The next step of a voice outside its range toward the aim.
    fn walk(&mut self, low: f32, high: f32) -> Option<f32> {
        let range = if self.placement.ridden { RIDDEN } else { ALONE };
        let reached_db = if self.placement.ridden {
            self.hardware_db()
        } else {
            self.volume_db()
        };
        let level = self.loudest.level()? + reached_db;
        self.walking |= level < range.least || level > range.most;
        let left = range.aim - level;
        // With the ride, a mixer's coarse step past the aim is close enough:
        // going back would take the same step again.
        let near = left < 0.5 && (self.placement.ridden || left > -0.5);
        if !self.walking || near {
            self.walking = false;
            return self.climb.take().map(|climb| climb.from);
        }
        let most_db = wpctl_to_db(high).min(self.ceiling_db);
        let next_db = self.volume_db() + left.clamp(-STEP_DB, STEP_DB);
        if left > 0.0 {
            if self.topped {
                return None;
            }
            if self.placement.ridden {
                let climb = self.climb.get_or_insert(Climb {
                    from: self.volume,
                    hardware_db: self.hardware_db(),
                    raises: 0,
                });
                if climb.raises == MOST_CLIMBS || climb.raises > 0 && self.volume >= high {
                    let from = climb.from;
                    self.climb = None;
                    self.topped = true;
                    return Some(from);
                }
                climb.raises += 1;
                self.trimmed = false;
            }
        }
        Some(db_to_wpctl(next_db.min(most_db)).max(low))
    }
}

#[cfg(test)]
#[path = "input_level_tests.rs"]
mod tests;
