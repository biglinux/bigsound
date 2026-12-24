//! The equalizer nobody has to set: a curve learned from the person's voice on
//! each microphone, which takes back what the microphone and the room add.
//!
//! The level daemon hears the finished chain, so the points in force are taken
//! out of every frame before it is learned from. The curve is one voice's, and
//! voices differ: `model` corrects only what many readers' voices do not
//! explain. What plays changes when a capture ends, never within one. The echo
//! canceler dulls a voice, so a microphone has one curve through it and one
//! without.

mod model;

use std::collections::BTreeMap;

use big_eq::parametric::Response;
use bigsound_core::microphone_chains::{EqPoint, voice_bands, voice_points};
use bigsound_core::microphone_leveling::VOICE_CURVES;
use log::{debug, warn};
use serde::{Deserialize, Serialize};

use crate::agc::voice_memory;
use crate::config::{AppSettings, EqualizerConfig};
use crate::pipeline::capture::filter_wanted;
use crate::services::audio_monitor::{AnalyzerConfig, band_range_hz};

/// The meter's bands the model reads, 126 Hz to 7.96 kHz.
const BANDS: usize = 18;
const FIRST_BAND: usize = 8;
/// Those a frame's level and a voice's mean are taken over, 252 Hz to 4 kHz.
const MIDDLE: std::ops::Range<usize> = 3..15;
/// The voice points the model sets, 125 Hz to 8 kHz.
const POINTS: usize = 9;
const FIRST_POINT: usize = 2;
/// Speech heard before the curve plays.
const LEARNED_S: f64 = 60.0;
/// Speech the average remembers: a microphone moved is learned anew.
const MEMORY_S: f64 = 600.0;
/// The most a point cuts and boosts.
const LIMITS_DB: (f64, f64) = (-6.0, 3.0);
/// Speech heard before a voice is recognized by its [`Timbre`].
pub(crate) const RECOGNIZED_AFTER_S: f64 = 20.0;
/// Quieter speech is compared each time this much more of it was heard.
const COMPARED_EVERY_S: f64 = 6.0;
/// Quieter speech the comparison remembers: long enough to steady its
/// spectrum, short enough to let go of a colleague who spoke first.
const QUIETER_MEMORY_S: f64 = 24.0;
/// How far two spectra of one voice may be, the root mean square over the
/// bands, in dB. A colleague a headset picks up from afar stays past it; a
/// different voice as near as the person's seldom comes under it.
const SAME_TIMBRE_DB: f64 = 2.6;
/// The most a voice falls, in dB, and is still taken for the person's on a
/// microphone turned down. The spectra read a fall about 5 dB larger, since
/// the person's is mostly their loudest speech.
const MOST_TURNED_DOWN_DB: f64 = 30.0;
/// Points closer than this to those that play are the same curve.
const SAME_CURVE_DB: f64 = 0.5;

/// One microphone's curves, as the state file keeps them.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct VoiceCurves {
    direct: VoiceCurve,
    canceled: VoiceCurve,
    /// The file was there, so its absence later means that the person deleted
    /// it.
    #[serde(skip)]
    file_seen: bool,
}

impl VoiceCurves {
    /// The curves kept for `microphone`, its key in BigSound's script.
    pub(crate) fn recall(microphone: &str) -> Self {
        let file_seen = !voice_memory::gone(VOICE_CURVES);
        let curves = voice_memory::kept(VOICE_CURVES).remove(microphone);
        Self {
            file_seen,
            ..curves.unwrap_or_default()
        }
    }

    /// Forget these curves where the person deleted the file since they were
    /// recalled or kept; whether they did.
    pub(crate) fn forget_deleted(&mut self) -> bool {
        let deleted = self.file_seen && voice_memory::gone(VOICE_CURVES);
        if deleted {
            *self = Self::default();
        }
        deleted
    }

    /// Keep these curves for `microphone`.
    pub(crate) fn keep(&mut self, microphone: &str) {
        match self.write(microphone) {
            Ok(()) => self.file_seen = true,
            Err(error) => warn!("voice: what was learned was not kept: {error}"),
        }
    }

    fn write(&self, microphone: &str) -> std::io::Result<()> {
        let mut curves = voice_memory::kept(VOICE_CURVES);
        curves.insert(microphone.to_owned(), self.clone());
        voice_memory::replace(VOICE_CURVES, &curves)
    }

    /// Keep `timbre`, of somebody asked to speak into `microphone`, in place
    /// of the one learned there through the echo canceler or not.
    pub(crate) fn enroll(microphone: &str, canceled: bool, timbre: Timbre) -> std::io::Result<()> {
        let mut curves = Self::recall(microphone);
        let curve = curves.heard(canceled);
        curve.timbre = timbre;
        curve.enrolled = true;
        curves.write(microphone)
    }

    /// Take what was learned into the gains that play; whether they changed.
    pub(crate) fn settle(&mut self) -> bool {
        let direct = self.direct.settle();
        self.canceled.settle() || direct
    }

    /// The curve of the voice as heard, through the echo canceler or not.
    pub(crate) fn heard(&mut self, canceled: bool) -> &mut VoiceCurve {
        if canceled {
            &mut self.canceled
        } else {
            &mut self.direct
        }
    }
}

/// The long-term spectrum of a voice at 100% volume. A microphone turned down
/// moves all of it alike, while another person, or the same room from farther
/// away, bends it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Timbre {
    seconds: f64,
    /// Each band's mean power.
    bands: [f64; BANDS],
}

impl Timbre {
    /// Fold in a frame of `dt` seconds metered with no equalizer.
    pub(crate) fn hear_plain(&mut self, bands_db: &[f32], volume_db: f64, dt: f64) {
        if let Some(voice) = Applied([0.0; BANDS]).taken_out(bands_db) {
            self.hear(&voice, volume_db, dt, MEMORY_S);
        }
    }

    /// The seconds of speech it holds.
    pub(crate) fn seconds(&self) -> f64 {
        self.seconds
    }

    /// Fold in the speech of `other`.
    fn join(&mut self, other: &Self) {
        self.seconds = (self.seconds + other.seconds).min(MEMORY_S);
        let share = other.seconds / self.seconds;
        for (mean, band) in self.bands.iter_mut().zip(other.bands) {
            *mean += (band - *mean) * share;
        }
    }

    fn hear(&mut self, voice: &[f64; BANDS], volume_db: f64, dt: f64, memory_s: f64) {
        self.seconds = (self.seconds + dt).min(memory_s);
        let share = dt / self.seconds;
        for (mean, band) in self.bands.iter_mut().zip(voice) {
            *mean += (10_f64.powf((band - volume_db) / 10.0) - *mean) * share;
        }
    }

    /// Whether `other` is this voice, on a microphone turned down or not.
    fn matches(&self, other: &Self) -> bool {
        let apart: [f64; BANDS] = std::array::from_fn(|band| {
            10.0 * (self.bands[band].max(1e-15) / other.bands[band].max(1e-15)).log10()
        });
        let count = BANDS as f64;
        let level = apart.iter().sum::<f64>() / count;
        let spread = (apart.iter().map(|band| (band - level).powi(2)).sum::<f64>() / count).sqrt();
        debug!(
            "voice: {level:.1} dB under, {spread:.1} dB apart from {:.0} s of the person",
            self.seconds
        );
        self.seconds >= RECOGNIZED_AFTER_S && level < MOST_TURNED_DOWN_DB && spread < SAME_TIMBRE_DB
    }
}

/// The curve of a voice heard one way.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct VoiceCurve {
    /// Speech averaged, up to [`MEMORY_S`].
    seconds: f64,
    /// Each band's mean power against its frame's loudest middle band.
    bands: [f64; BANDS],
    /// The gains that play, once enough was heard.
    gains: Option<[f64; POINTS]>,
    #[serde(default)]
    timbre: Timbre,
    /// The person was asked to speak for `timbre`: only speech like it adds
    /// to it, so nobody else using the microphone replaces them.
    #[serde(default)]
    enrolled: bool,
    /// Speech near the person's level not yet compared with an enrolled
    /// timbre.
    #[serde(skip)]
    near: Timbre,
    /// Speech far under the voice since the last of it.
    #[serde(skip)]
    quieter: Timbre,
    /// How much of it came after the last comparison.
    #[serde(skip)]
    uncompared_s: f64,
}

impl VoiceCurve {
    /// Average in `dt` seconds of the person's speech: the meter's `bands_db`,
    /// heard at a volume of `volume_db` through an equalizer that added
    /// `applied`.
    pub(crate) fn hear(&mut self, bands_db: &[f32], applied: &Applied, volume_db: f64, dt: f64) {
        self.quieter = Timbre::default();
        self.uncompared_s = 0.0;
        let Some(voice) = applied.taken_out(bands_db) else {
            return;
        };
        self.learn_timbre(&voice, volume_db, dt);
        let level = voice[MIDDLE].iter().copied().fold(f64::MIN, f64::max);
        self.seconds = (self.seconds + dt).min(MEMORY_S);
        let share = dt / self.seconds;
        for (mean, band) in self.bands.iter_mut().zip(voice) {
            *mean += (10_f64.powf((band - level) / 10.0) - *mean) * share;
        }
    }

    fn learn_timbre(&mut self, voice: &[f64; BANDS], volume_db: f64, dt: f64) {
        if !self.enrolled {
            return self.timbre.hear(voice, volume_db, dt, MEMORY_S);
        }
        self.near.hear(voice, volume_db, dt, MEMORY_S);
        if self.near.seconds >= COMPARED_EVERY_S {
            let near = std::mem::take(&mut self.near);
            if self.timbre.matches(&near) {
                self.timbre.join(&near);
            }
        }
    }

    /// Fold in speech far under the person's voice, as [`Self::hear`] takes it;
    /// whether it is that voice all the same, from a microphone turned down.
    pub(crate) fn hear_quieter(
        &mut self,
        bands_db: &[f32],
        applied: &Applied,
        volume_db: f64,
        dt: f64,
    ) -> bool {
        if let Some(voice) = applied.taken_out(bands_db) {
            self.quieter.hear(&voice, volume_db, dt, QUIETER_MEMORY_S);
            self.uncompared_s += dt;
        }
        if self.uncompared_s < COMPARED_EVERY_S {
            return false;
        }
        self.uncompared_s = 0.0;
        self.timbre.matches(&self.quieter)
    }

    fn settle(&mut self) -> bool {
        if self.seconds < LEARNED_S {
            return false;
        }
        let gains = self.learned();
        let same = self.gains.is_some_and(|playing| {
            playing
                .iter()
                .zip(gains)
                .all(|(playing, gain)| (playing - gain).abs() < SAME_CURVE_DB)
        });
        if !same {
            self.gains = Some(gains);
        }
        !same
    }

    /// The gains the model gives the average.
    fn learned(&self) -> [f64; POINTS] {
        let curve = self.bands.map(|power| 10.0 * power.max(1e-9).log10());
        let middle = curve[MIDDLE].iter().sum::<f64>() / MIDDLE.len() as f64;
        model::GAINS.map(|row| {
            let gain: f64 = row
                .iter()
                .zip(curve.iter().zip(model::MEAN_DB))
                .map(|(gain, (band, mean))| gain * (band - middle - mean))
                .sum();
            // A gain of -0.0 is written as one.
            (gain.clamp(LIMITS_DB.0, LIMITS_DB.1) * 10.0).round() / 10.0 + 0.0
        })
    }

    fn points(&self) -> Option<Vec<EqPoint>> {
        let gains = self.gains?;
        let mut points = voice_points();
        for (point, gain) in points[FIRST_POINT..].iter_mut().zip(gains) {
            point.gain = gain;
        }
        Some(points)
    }
}

/// What the equalizer of a chain adds to each band the model reads, in dB.
pub(crate) struct Applied([f64; BANDS]);

impl Applied {
    /// The voice's bands of the meter's `bands_db` without the equalizer;
    /// `None` when one was not metered.
    fn taken_out(&self, bands_db: &[f32]) -> Option<[f64; BANDS]> {
        let heard = bands_db.get(FIRST_BAND..FIRST_BAND + BANDS)?;
        let voice: [f64; BANDS] = std::array::from_fn(|band| f64::from(heard[band]) - self.0[band]);
        voice.iter().all(|band| band.is_finite()).then_some(voice)
    }

    /// The points in force in `chain`, none for the raw device, as the
    /// analyzer `config` meters them.
    pub(crate) fn of(chain: Option<&AppSettings>, config: &AnalyzerConfig) -> Self {
        let flat = EqualizerConfig::default();
        let points = chain
            .map_or(&flat, |chain| &chain.equalizer)
            .effective_points();
        let bands = voice_bands(&points).expect("effective points are twelve");
        let response: Response = big_eq::curve(config.sample_rate as f32, 0.0, &bands);
        Self(std::array::from_fn(|band| {
            band_range_hz(config, FIRST_BAND + band).map_or(0.0, |(low, high)| {
                response.db_at((low * high).sqrt() as f32)
            })
        }))
    }
}

/// The curves learned, by each microphone's key.
pub(crate) struct Curves(BTreeMap<String, VoiceCurves>);

impl Curves {
    pub(crate) fn kept() -> Self {
        Self(voice_memory::kept(VOICE_CURVES))
    }

    /// The microphones with a curve.
    pub(crate) fn microphones(&self) -> impl Iterator<Item = &String> {
        self.0.keys()
    }

    /// The curves learned for `microphone` that `settings` play: none while
    /// the automatic equalizer is off, the person's own plays, or no other
    /// filter does, since a curve alone is no reason for a filter device.
    fn playing(&self, microphone: &str, settings: &AppSettings) -> Option<&VoiceCurves> {
        let equalizer = &settings.equalizer;
        if !equalizer.automatic || equalizer.enabled || !filter_wanted(settings) {
            return None;
        }
        self.0
            .get(microphone)
            .filter(|curves| curves.direct.gains.or(curves.canceled.gains).is_some())
    }

    /// `settings` with the points learned for `microphone`; `None` where none
    /// play.
    pub(crate) fn over(&self, microphone: &str, settings: &AppSettings) -> Option<AppSettings> {
        let curves = self.playing(microphone, settings)?;
        let mut learned = settings.clone();
        learned.equalizer.points = curves.direct.points().unwrap_or_else(voice_points);
        learned.equalizer.canceled_points = curves.canceled.points();
        learned.equalizer.enabled = true;
        Some(learned)
    }
}

#[cfg(test)]
#[path = "voice_curve/tests.rs"]
mod tests;
