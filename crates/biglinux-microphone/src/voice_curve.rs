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
use std::path::{Path, PathBuf};

use big_eq::parametric::Response;
use bigsound_core::microphone_chains::{EqPoint, voice_bands, voice_points};
use bigsound_core::microphone_leveling::{VOICE_CURVES, learned_voice_dir};
use log::warn;
use serde::{Deserialize, Serialize};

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
/// Points closer than this to those that play are the same curve.
const SAME_CURVE_DB: f64 = 0.5;

const MAX_FILE_BYTES: u64 = 256 * 1024;

fn file() -> Option<PathBuf> {
    learned_voice_dir().map(|dir| dir.join(VOICE_CURVES))
}

/// The curves in `path`: a damaged file, or a microphone's damaged entry, only
/// means that they are learned again.
fn read(path: &Path) -> BTreeMap<String, VoiceCurves> {
    let kept: Result<BTreeMap<String, serde_json::Value>, String> =
        big_os_kit::file_io::read_bounded_if_exists(path, MAX_FILE_BYTES)
            .map_err(|error| error.to_string())
            .and_then(|text| {
                text.map_or_else(
                    || Ok(BTreeMap::new()),
                    |text| serde_json::from_slice(&text).map_err(|error| error.to_string()),
                )
            });
    let entries = kept.unwrap_or_else(|error| {
        warn!("voice: {}: {error}; learning again", path.display());
        BTreeMap::new()
    });
    entries
        .into_iter()
        .filter_map(|(microphone, entry)| {
            serde_json::from_value(entry)
                .map_err(|error| {
                    warn!(
                        "voice: {}: {microphone}: {error}; learning it again",
                        path.display()
                    );
                })
                .ok()
                .map(|entry| (microphone, entry))
        })
        .collect()
}

/// The curves kept, by each microphone's key.
fn kept() -> BTreeMap<String, VoiceCurves> {
    file().map_or_else(BTreeMap::new, |path| read(&path))
}

/// Whether the file is not there; one that cannot be looked at is not taken for
/// gone.
fn gone() -> bool {
    file().is_some_and(|path| matches!(path.try_exists(), Ok(false)))
}

fn replace(curves: &BTreeMap<String, VoiceCurves>) -> std::io::Result<()> {
    let path = file().ok_or_else(|| std::io::Error::other("there is no state folder"))?;
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    big_os_kit::storage::atomic_write_private(&path, &serde_json::to_vec(curves)?)
}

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
        let file_seen = !gone();
        let curves = kept().remove(microphone);
        Self {
            file_seen,
            ..curves.unwrap_or_default()
        }
    }

    /// Forget these curves where the person deleted the file since they were
    /// recalled or kept; whether they did.
    pub(crate) fn forget_deleted(&mut self) -> bool {
        let deleted = self.file_seen && gone();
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
        let mut curves = kept();
        curves.insert(microphone.to_owned(), self.clone());
        replace(&curves)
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

/// The curve of a voice heard one way.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct VoiceCurve {
    /// Speech averaged, up to [`MEMORY_S`].
    seconds: f64,
    /// Each band's mean power against its frame's loudest middle band.
    bands: [f64; BANDS],
    /// The gains that play, once enough was heard.
    gains: Option<[f64; POINTS]>,
}

impl VoiceCurve {
    /// Average in `dt` seconds of the person's speech: the meter's `bands_db`,
    /// heard through an equalizer that added `applied`.
    pub(crate) fn hear(&mut self, bands_db: &[f32], applied: &Applied, dt: f64) {
        let Some(voice) = applied.taken_out(bands_db) else {
            return;
        };
        let level = voice[MIDDLE].iter().copied().fold(f64::MIN, f64::max);
        self.seconds = (self.seconds + dt).min(MEMORY_S);
        let share = dt / self.seconds;
        for (mean, band) in self.bands.iter_mut().zip(voice) {
            *mean += (10_f64.powf((band - level) / 10.0) - *mean) * share;
        }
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
        Self(kept())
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
