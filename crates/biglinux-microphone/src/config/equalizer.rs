//! The voice equalizer's settings: twelve points and curated voice presets.
//!
//! `points` follow [`bigsound_core::microphone_chains::voice_points`]. The
//! preset names are stable identifiers (`"flat"`, `"podcast"`, …) used in
//! both the JSON file and the UI; user-facing names are translated where
//! they are shown.

use big_eq::parametric::{Band, Kind, Response};
use bigsound_core::microphone_chains::{EQUALIZER_LIMIT_DB, EqPoint, voice_bands, voice_points};
use serde::{Deserialize, Serialize};

/// Identifier of the preset last applied by the user (or `"custom"` when the
/// points have been shaped by hand).
pub const EQ_PRESET_DEFAULT: &str = "flat";

/// The preset that plays the points the person shaped.
pub const CUSTOM_PRESET: &str = "custom";

/// The most a band of the equalizer before points boosted: PipeWire's
/// builtin peaking filter holds its gain at +20 dB, whatever was set.
const LEGACY_BOOST_DB: f64 = 20.0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EqualizerConfig {
    pub enabled: bool,
    /// Empty when the file names none: an older file's ten bands then
    /// become the points (see [`Self::normalize`]).
    #[serde(default)]
    pub points: Vec<EqPoint>,
    pub preset: String,
    /// The points the person last shaped, kept while a preset plays; empty
    /// until they shape one.
    pub custom: Vec<EqPoint>,
    /// The preamp takes back the loudness the points add.
    pub auto_volume: bool,
    /// While [`Self::enabled`] is off, a microphone plays the curve learned
    /// from the voice on it (see [`crate::voice_curve`]).
    pub automatic: bool,
    /// The points that play in place of [`Self::points`] after the echo
    /// canceler, where a learned curve plays.
    #[serde(skip)]
    pub canceled_points: Option<Vec<EqPoint>>,
    /// The ten gains of the equalizer before it had points, read once (see
    /// [`Self::normalize`]) and never written.
    #[serde(skip_serializing)]
    bands: Vec<f64>,
}

impl Default for EqualizerConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            points: voice_points(),
            preset: EQ_PRESET_DEFAULT.to_owned(),
            custom: Vec::new(),
            auto_volume: false,
            automatic: true,
            canceled_points: None,
            bands: Vec::new(),
        }
    }
}

/// The voice points that play the equalizer before points: ten peaks an
/// octave apart from 31 Hz to 16 kHz, Q 1.41, each gain as PipeWire played it
/// (no boost above +20 dB); every point the level of their summed curve at
/// its frequency, within the points' range.
fn from_bands(bands: &[f64]) -> Vec<EqPoint> {
    const CENTERS: [f32; 10] = [
        31.0, 63.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0,
    ];
    let old: Vec<Band> = CENTERS
        .iter()
        .zip(bands)
        .map(|(&freq_hz, gain)| Band {
            kind: Kind::Peaking,
            freq_hz,
            q: 1.41,
            gain_db: gain.clamp(-40.0, LEGACY_BOOST_DB) as f32,
        })
        .collect();
    let curve = Response::new(48000.0, 0.0, &old);
    let mut points = voice_points();
    for point in &mut points {
        let level = curve.db_at(point.freq as f32);
        point.gain = (level.clamp(-EQUALIZER_LIMIT_DB, EQUALIZER_LIMIT_DB) * 10.0).round() / 10.0;
    }
    points
}

/// `points` within their ranges, or `None` when they are not twelve finite
/// points.
fn valid(points: &[EqPoint]) -> Option<Vec<EqPoint>> {
    let points: Vec<EqPoint> = points
        .iter()
        .map(|point| point.valid())
        .collect::<Option<_>>()?;
    (points.len() == big_eq::POINTS).then_some(points)
}

impl EqualizerConfig {
    /// Bring the settings read from a file to twelve points within their
    /// ranges: the ten gains of an older file become the points at their
    /// frequencies, and points that are not twelve finite ones are the
    /// preset's.
    pub fn normalize(&mut self) {
        // A file saved since keeps the ten bands it was read with beside
        // its points (the save preserves keys it does not know), which the
        // points then outrank.
        let bands = std::mem::take(&mut self.bands);
        if self.points.is_empty() && bands.len() == 10 && bands.iter().all(|gain| gain.is_finite())
        {
            self.points = from_bands(&bands);
            // The bands played whatever the preset said: a sound that is not
            // its preset's curve of today is the person's own, on or off.
            let preset_today = eq_preset_points(&self.preset);
            if preset_today.as_ref() != Some(&self.points) {
                CUSTOM_PRESET.clone_into(&mut self.preset);
            }
            if self.preset == CUSTOM_PRESET {
                self.custom = self.points.clone();
            }
        }
        self.points = valid(&self.points)
            .unwrap_or_else(|| eq_preset_points(&self.preset).unwrap_or_else(voice_points));
        self.custom = valid(&self.custom).unwrap_or_default();
    }

    /// The points this equalizer applies: its own while on, every one at
    /// 0 dB while off or before [`Self::normalize`] gave it twelve.
    #[must_use]
    pub fn effective_points(&self) -> Vec<EqPoint> {
        if self.enabled && self.points.len() == big_eq::POINTS {
            self.points.clone()
        } else {
            voice_points()
        }
    }

    /// The loudness in dB this equalizer takes off the sound (see
    /// [`big_eq::loudness_added_db`]), 0 when its points add some: the
    /// automatic volume's preamp takes back only what they add.
    #[must_use]
    pub fn loudness_taken_db(&self) -> f32 {
        let bands = voice_bands(&self.effective_points()).expect("effective points are twelve");
        (-big_eq::loudness_added_db(&bands)).max(0.0) as f32
    }

    /// Whether this equalizer changes the sound at all.
    ///
    /// `enabled` with every point at 0 dB is a real state (`"flat"` is one
    /// of the offered presets), and it is twelve filters computing the
    /// identity. It must not be a reason to build the filter chain: somebody
    /// who switches the noise filter off is then left with a filter device
    /// in their audio settings and a loader process, with nothing on screen
    /// explaining why.
    #[must_use]
    pub fn shapes_anything(&self) -> bool {
        self.enabled && self.points.iter().any(|point| point.gain != 0.0)
    }

    /// Play preset `id`, or for [`CUSTOM_PRESET`] the points the person
    /// shaped; `false`, changing nothing, for a name no preset has and for
    /// Custom before they shaped any.
    pub fn choose(&mut self, id: &str) -> bool {
        let points = if id == CUSTOM_PRESET {
            Some(self.custom.clone()).filter(|custom| !custom.is_empty())
        } else {
            eq_preset_points(id)
        };
        let Some(points) = points else {
            return false;
        };
        self.points = points;
        id.clone_into(&mut self.preset);
        true
    }

    /// Play `points`, which the person shaped and which stay theirs.
    pub fn shape(&mut self, points: Vec<EqPoint>) {
        self.custom.clone_from(&points);
        self.points = points;
        CUSTOM_PRESET.clone_into(&mut self.preset);
    }
}

/// A preset: the gain of each voice point, from the lowest.
struct Preset {
    id: &'static str,
    gains: [f64; big_eq::POINTS],
}

// The points: 31, 63, 125, 250, 500 Hz, 1, 2, 3, 4, 6, 8 and 16 kHz.
const PRESETS: &[Preset] = &[
    Preset {
        id: "default_voice",
        gains: [0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 2.0, 2.5, 3.0, 2.0, 1.0, 0.0],
    },
    Preset {
        id: "flat",
        gains: [0.0; big_eq::POINTS],
    },
    Preset {
        id: "voice_boost",
        gains: [
            -10.0, -5.0, 0.0, 5.0, 15.0, 20.0, 15.0, 12.5, 10.0, 7.5, 5.0, 0.0,
        ],
    },
    // Body under the voice, the boxy 500 Hz a little down and the presence
    // where consonants live a little up, with an air of top cut. Gentle
    // enough to leave a voice its own.
    Preset {
        id: "podcast",
        gains: [0.0, 0.0, 3.0, 1.0, -1.0, 0.0, 2.0, 3.0, 2.0, 0.0, 0.0, -2.0],
    },
    Preset {
        id: "warm",
        gains: [
            10.0, 15.0, 10.0, 5.0, 0.0, -5.0, -10.0, -12.5, -15.0, -15.0, -15.0, -20.0,
        ],
    },
    Preset {
        id: "bright",
        gains: [
            -10.0, -5.0, 0.0, 5.0, 10.0, 15.0, 20.0, 20.0, 20.0, 20.0, 20.0, 15.0,
        ],
    },
    Preset {
        id: "de_esser",
        gains: [
            0.0, 0.0, 0.0, 0.0, 0.0, -5.0, -15.0, -17.5, -20.0, -20.0, -20.0, -10.0,
        ],
    },
    Preset {
        id: "bass_cut",
        gains: [
            -20.0, -20.0, -20.0, -15.0, -5.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
        ],
    },
    // Broadcast-style presence boost: keeps the voice fundamental intact
    // (0 dB at 125 Hz), trims the "boxy" 250-500 Hz region that muddies
    // laptop-mic capture, then pushes the consonant clarity band (2-4 kHz)
    // where intelligibility lives. A small lift at 8 kHz adds "air" without
    // amplifying the hiss floor at 16 kHz.
    Preset {
        id: "presence",
        gains: [
            0.0, 0.0, 0.0, -3.0, -2.0, 2.0, 8.0, 9.0, 10.0, 7.5, 5.0, 0.0,
        ],
    },
];

// A preset gain past the points' range would play until the next load
// clamps it.
const _: () = {
    let mut preset = 0;
    while preset < PRESETS.len() {
        let mut point = 0;
        while point < big_eq::POINTS {
            let gain = PRESETS[preset].gains[point];
            assert!(-EQUALIZER_LIMIT_DB <= gain && gain <= EQUALIZER_LIMIT_DB);
            point += 1;
        }
        preset += 1;
    }
};

/// Ordered list of preset ids, useful for populating a dropdown; Custom
/// last.
#[must_use]
pub fn eq_preset_ids() -> Vec<&'static str> {
    PRESETS
        .iter()
        .map(|p| p.id)
        .chain([CUSTOM_PRESET])
        .collect()
}

/// The points of preset `id`; `None` for a name no preset has, Custom's
/// among them, whose points are the person's.
#[must_use]
pub fn eq_preset_points(id: &str) -> Option<Vec<EqPoint>> {
    let preset = PRESETS.iter().find(|p| p.id == id)?;
    let mut points = voice_points();
    for (point, gain) in points.iter_mut().zip(preset.gains) {
        point.gain = gain;
    }
    Some(points)
}
