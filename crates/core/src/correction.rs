//! The corrections a listening device keeps: the equalizer of the person's
//! headphones, imported from a file (see [`crate::equalizer_apo`]), the
//! same on both ears, and what the hearing test found, one correction per
//! ear. Both play in the `correction_l` and `correction_r` nodes of the
//! device's graph (see `crate::controls::correction_values`).
//!
//! While a headphone correction plays, the device's profile plays without
//! its own equalizer curve (see [`crate::profiles::restore`]): the Headphones
//! profile's curve is a generic headphone voicing, and the file already
//! corrects these headphones.
use big_eq::correction::{Band, FREQ_HZ, GAIN_DB, Kind, Q, response_db};
use big_eq::parametric::Response;
use serde::{Deserialize, Serialize};

/// The most filters a headphone correction holds: as many as every
/// AutoEq result has.
pub const FILTERS_LIMIT: usize = 10;

/// The longest name kept for a correction, in bytes.
pub const NAME_LIMIT: usize = 128;

/// The preamp a headphone correction file may set, in dB; the label goes
/// lower, for a hearing correction's trim on top.
pub const HEADPHONE_PREAMP_DB: big_bass::control::Control =
    big_bass::control::Control::new(-30.0, 12.0, 0.0);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
/// The shape of a filter, as the Equalizer APO format names them: `PK`,
/// `LSC` and `HSC`.
pub enum FilterKind {
    /// A bell around the frequency.
    Peaking,
    /// A shelf below the frequency.
    LowShelf,
    /// A shelf above the frequency.
    HighShelf,
}

impl FilterKind {
    /// The correction label's kind.
    fn kind(self) -> Kind {
        match self {
            Self::Peaking => Kind::Peaking,
            Self::LowShelf => Kind::LowShelf,
            Self::HighShelf => Kind::HighShelf,
        }
    }

    /// The value of the correction label's kind control.
    pub fn control(self) -> f64 {
        self.kind().control()
    }
}

/// One filter: a peak's center or a shelf's corner, its Q and its gain.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Filter {
    /// Its shape.
    pub kind: FilterKind,
    /// In hertz.
    pub freq_hz: f64,
    /// The cookbook's Q: a bell's width, a shelf's slope.
    pub q: f64,
    /// In dB.
    pub gain_db: f64,
}

impl Filter {
    /// The band of the correction label that plays it.
    fn band(&self) -> Band {
        Band {
            kind: self.kind.kind(),
            freq_hz: self.freq_hz as f32,
            q: self.q as f32,
            gain_db: self.gain_db as f32,
        }
    }

    /// Whether every value is within what the correction label plays.
    pub fn valid(&self) -> bool {
        within(FREQ_HZ, self.freq_hz) && within(Q, self.q) && within(GAIN_DB, self.gain_db)
    }
}

/// Whether `value` lies within `control`'s range.
pub(crate) fn within(control: big_bass::control::Control, value: f64) -> bool {
    value.is_finite() && (control.min..=control.max).contains(&value)
}

/// A headphone correction: the file's preamp and filters, applied to both
/// channels, and the name the person knows it by (the file's).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Headphone {
    /// What the window and the command line call it.
    pub name: String,
    /// The gain ahead of the filters, in dB.
    pub preamp_db: f64,
    /// At most [`FILTERS_LIMIT`].
    pub filters: Vec<Filter>,
    /// Kept but not played: the person turned it off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub off: bool,
}

impl Headphone {
    /// Whether it fits the correction label: at most [`FILTERS_LIMIT`]
    /// filters, every value in range, and a name of 1 to [`NAME_LIMIT`]
    /// bytes without control characters.
    pub fn valid(&self) -> bool {
        !self.name.is_empty()
            && self.name.len() <= NAME_LIMIT
            && !self.name.chars().any(char::is_control)
            && within(HEADPHONE_PREAMP_DB, self.preamp_db)
            && self.filters.len() <= FILTERS_LIMIT
            && self.filters.iter().all(Filter::valid)
    }
}

/// What one channel of the correction label plays.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Channel {
    /// The gain ahead of the filters, in dB.
    pub preamp_db: f64,
    /// At most [`big_eq::correction::BANDS`].
    pub filters: Vec<Filter>,
}

/// The tones of the hearing test, one octave apart.
pub const HEARING_HZ: [f64; 6] = [250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0];

/// The levels a hearing tone plays at, in dBFS: the test's floor and its
/// ceiling.
pub const THRESHOLD_DB: big_bass::control::Control =
    big_bass::control::Control::new(-80.0, -20.0, -80.0);

/// A normal ear's threshold at each of [`HEARING_HZ`] relative to 1 kHz, in
/// dB: ISO 389-7:2019's frontal free field, except 500 Hz, where every
/// earphone's reference threshold (ISO 389-1, -2, -8) sits 4 to 6.5 dB over
/// 1 kHz, an occluded ear's own noise.
const NORMAL_DB: [f64; 6] = [9.0, 5.0, 0.0, -3.7, -7.8, 10.2];

/// The largest boost or cut of one band of a hearing correction, test and
/// hand together, in dB: the correction label's range.
pub const HEARING_GAIN_LIMIT: f64 = 20.0;

/// NAL-R's slopes (Byrne and Dillon 1986): the gain across frequency follows
/// the threshold at 0.31 dB per dB, and the overall gain at 0.15 dB per dB of
/// the 500 Hz, 1 kHz and 2 kHz average.
const SHAPE_SLOPE: f64 = 0.31;
const AVERAGE_SLOPE: f64 = 0.15;
/// Differences the gain ignores, in dB: the shape both ears share holds an
/// unknown headphone's response too; an ear's difference, the test's
/// repeatability.
const SHARED_DEAD_ZONE: f64 = 10.0;
const EAR_DEAD_ZONE: f64 = 2.5;
/// The largest difference between the ears that counts, in dB: past it the
/// other ear may answer for the deaf one.
const EAR_DIFFERENCE_LIMIT: f64 = 40.0;
/// The bands' width: one octave, so neighbors meet at half gain.
const HEARING_Q: f64 = std::f64::consts::SQRT_2;
/// The rate the bands are solved and their headroom measured at; they sit
/// far below its Nyquist frequency.
const HEARING_RATE: f32 = 48000.0;

/// What the test found for one tone in one ear.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    /// The quietest level heard, in dBFS, confirmed by a second ascent.
    Heard(f64),
    /// Heard at the quietest level the test plays.
    AtOrBelowFloor,
    /// Not heard at the loudest level the test plays.
    AboveCeiling,
    /// The ascents disagreed.
    Unconfirmed,
}

impl Answer {
    /// The threshold it stands for, in dBFS: the floor or the ceiling for an
    /// answer at either end, a bound that keeps the gain from erring high;
    /// `None` when unconfirmed.
    fn threshold(self) -> Option<f64> {
        match self {
            Answer::Heard(db) => Some(db),
            Answer::AtOrBelowFloor => Some(THRESHOLD_DB.min),
            Answer::AboveCeiling => Some(THRESHOLD_DB.max),
            Answer::Unconfirmed => None,
        }
    }

    fn valid(self) -> bool {
        match self {
            Answer::Heard(db) => within(THRESHOLD_DB, db),
            Answer::AtOrBelowFloor | Answer::AboveCeiling | Answer::Unconfirmed => true,
        }
    }
}

/// How a hearing test was taken, to say so and to retake one tone alike.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Taken {
    /// The headphone correction kept then, by name; none without one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub correction: Option<String>,
    /// The output's volume, in percent, which a retaken tone plays at.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volume: Option<f64>,
    /// The day, as YYYY-MM-DD.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
}

/// What the hearing test found in each ear, with headphones, and what the
/// person changed by hand on top of it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "HearingFile")]
pub struct Hearing {
    /// Each tone of [`HEARING_HZ`] in the left ear, then the right, heard
    /// without the headphone correction.
    pub results: [[Answer; 6]; 2],
    /// The person's change of each band, in dB, on top of the test's.
    #[serde(default)]
    pub offset_db: [[f64; 6]; 2],
    /// How the test was taken.
    #[serde(default)]
    pub taken: Taken,
    /// Kept but not played: the person turned it off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub off: bool,
    /// Played level-matched without its bands, for a comparison: never
    /// stored.
    #[serde(skip)]
    pub comparing: bool,
}

/// A stored hearing correction: the current form, or the thresholds alone
/// an older BigSound kept, measured through the headphone correction.
#[derive(Deserialize)]
#[serde(untagged)]
#[expect(
    clippy::large_enum_variant,
    reason = "a shape read once from the file, then turned into a Hearing"
)]
enum HearingFile {
    Current {
        results: [[Answer; 6]; 2],
        #[serde(default)]
        offset_db: [[f64; 6]; 2],
        #[serde(default)]
        taken: Taken,
        #[serde(default)]
        off: bool,
    },
    Thresholds {
        left_db: [f64; 6],
        right_db: [f64; 6],
        #[serde(default)]
        off: bool,
    },
}

impl From<HearingFile> for Hearing {
    fn from(file: HearingFile) -> Self {
        match file {
            HearingFile::Current {
                results,
                offset_db,
                taken,
                off,
            } => Hearing {
                results,
                offset_db,
                taken,
                off,
                comparing: false,
            },
            HearingFile::Thresholds {
                left_db,
                right_db,
                off,
            } => Hearing {
                results: [left_db, right_db].map(|ear| ear.map(Answer::Heard)),
                offset_db: [[0.0; 6]; 2],
                taken: Taken::default(),
                off,
                comparing: false,
            },
        }
    }
}

/// The bells that play an ear's `gains` at [`HEARING_HZ`]: one octave wide,
/// their own gains solved so the summed curve passes through each.
pub fn hearing_bands(gains: &[f64; 6]) -> [Band; 6] {
    let points: [Band; 6] = std::array::from_fn(|band| Band {
        kind: Kind::Peaking,
        freq_hz: HEARING_HZ[band] as f32,
        q: HEARING_Q as f32,
        gain_db: gains[band] as f32,
    });
    big_eq::sections::solve(HEARING_RATE, &points).bands
}

/// `x` moved toward 0 by `zone`, and 0 within it.
fn shrink(x: f64, zone: f64) -> f64 {
    x.signum() * (x.abs() - zone).max(0.0)
}

/// The gain of `bands` after `preamp_db` at `freq`, in dB, as the
/// correction label plays it.
fn response(preamp_db: f64, bands: &[Band], freq: f64) -> f64 {
    response_db(HEARING_RATE, preamp_db as f32, bands, freq as f32)
}

/// 1/48 octave from 20 Hz to 20 kHz.
fn grid() -> impl Iterator<Item = f64> {
    (0..=480).map(|step| 20.0 * 2.0_f64.powf(f64::from(step) / 48.0))
}

impl Hearing {
    /// A new test's results, none changed by hand.
    pub fn tested(results: [[Answer; 6]; 2], taken: Taken) -> Self {
        Hearing {
            results,
            offset_db: [[0.0; 6]; 2],
            taken,
            off: false,
            comparing: false,
        }
    }

    /// Whether every threshold lies within [`THRESHOLD_DB`] and every hand
    /// change within twice [`HEARING_GAIN_LIMIT`], so a change can take a
    /// band from the test's largest boost to the largest cut.
    pub fn valid(&self) -> bool {
        self.results.iter().flatten().all(|answer| answer.valid())
            && self
                .offset_db
                .iter()
                .flatten()
                .all(|&offset| offset.is_finite() && offset.abs() <= 2.0 * HEARING_GAIN_LIMIT)
    }

    /// The gain of each band the test gives, left ear then right, when
    /// `headphone` plays: each tone against a normal ear's threshold and the
    /// headphone correction's level there, split into the shape both ears
    /// share and each ear's difference from their mean, at NAL-R's slopes.
    /// A symmetric listener whose thresholds follow a normal ear gets 0; a
    /// tone either ear did not confirm gets 0 in both. Each lies within
    /// [`HEARING_GAIN_LIMIT`], so a hand change across the whole range is one
    /// [`Hearing::valid`] keeps.
    pub fn test_gains(&self, headphone: Option<&Headphone>) -> [[f64; 6]; 2] {
        let played = headphone.map(|headphone| (headphone.preamp_db, headphone.bands()));
        let relative: [[Option<f64>; 6]; 2] = self.results.map(|ear| {
            std::array::from_fn(|band| {
                let corrected = played.as_ref().map_or(0.0, |(preamp, bands)| {
                    response(*preamp, bands, HEARING_HZ[band])
                });
                ear[band]
                    .threshold()
                    .map(|threshold| threshold - NORMAL_DB[band] - corrected)
            })
        });
        let pairs: [Option<(f64, f64)>; 6] =
            std::array::from_fn(|band| relative[0][band].zip(relative[1][band]));
        let mut means: Vec<f64> = pairs.iter().flatten().map(|(l, r)| (l + r) / 2.0).collect();
        if means.is_empty() {
            return [[0.0; 6]; 2];
        }
        means.sort_by(f64::total_cmp);
        let middle = means.len() / 2;
        let median = if means.len().is_multiple_of(2) {
            (means[middle - 1] + means[middle]) / 2.0
        } else {
            means[middle]
        };
        let half_limit = EAR_DIFFERENCE_LIMIT / 2.0;
        let differences: [[Option<f64>; 6]; 2] = std::array::from_fn(|ear| {
            pairs.map(|pair| {
                pair.map(|(left, right)| {
                    let difference = [left - right, right - left][ear] / 2.0;
                    difference.clamp(-half_limit, half_limit)
                })
            })
        });
        std::array::from_fn(|ear| {
            let speech: Vec<f64> = differences[ear][1..=3].iter().flatten().copied().collect();
            let overall = if speech.is_empty() {
                0.0
            } else {
                speech.iter().sum::<f64>() / speech.len() as f64
            };
            std::array::from_fn(|band| {
                let (Some((left, right)), Some(difference)) = (pairs[band], differences[ear][band])
                else {
                    return 0.0;
                };
                let shared = (left + right) / 2.0 - median;
                (SHAPE_SLOPE * shrink(shared, SHARED_DEAD_ZONE)
                    + SHAPE_SLOPE * shrink(difference, EAR_DEAD_ZONE)
                    + AVERAGE_SLOPE * shrink(overall, EAR_DEAD_ZONE))
                .clamp(-HEARING_GAIN_LIMIT, HEARING_GAIN_LIMIT)
            })
        })
    }

    /// The gain each band plays, left ear then right: the test's, plus the
    /// person's change, within [`HEARING_GAIN_LIMIT`].
    pub fn gains(&self, headphone: Option<&Headphone>) -> [[f64; 6]; 2] {
        let test = self.test_gains(headphone);
        std::array::from_fn(|ear| {
            std::array::from_fn(|band| {
                (test[ear][band] + self.offset_db[ear][band])
                    .clamp(-HEARING_GAIN_LIMIT, HEARING_GAIN_LIMIT)
            })
        })
    }

    /// The filters of each ear: a one-octave bell at each tone, their gains
    /// solved so the summed curve passes through [`Hearing::gains`].
    pub fn filters(&self, headphone: Option<&Headphone>) -> [Vec<Filter>; 2] {
        self.gains(headphone).map(|gains| {
            hearing_bands(&gains)
                .iter()
                .map(|band| Filter {
                    kind: FilterKind::Peaking,
                    freq_hz: f64::from(band.freq_hz),
                    q: f64::from(band.q),
                    gain_db: f64::from(GAIN_DB.sanitize(band.gain_db)),
                })
                .collect()
        })
    }

    /// Whether any band boosts: BigLoud's limiter then holds the peaks.
    fn boosts(&self, headphone: Option<&Headphone>) -> bool {
        self.gains(headphone)
            .iter()
            .flatten()
            .any(|&gain| gain > 0.0)
    }
}

/// The corrections of one device.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Corrections {
    /// The headphones' equalizer, imported from a file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headphone: Option<Headphone>,
    /// What the hearing test found, which corrects each ear.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hearing: Option<Hearing>,
}

/// Stored corrections: an older hearing correction's thresholds were heard
/// through the headphone correction, so its level at each tone joins them.
impl<'de> Deserialize<'de> for Corrections {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Stored {
            #[serde(default)]
            headphone: Option<Headphone>,
            #[serde(default)]
            hearing: Option<serde_json::Value>,
        }
        let stored = Stored::deserialize(deserializer)?;
        let hearing = stored
            .hearing
            .map(|value| {
                let legacy = value.get("left_db").is_some();
                let mut hearing: Hearing =
                    serde_json::from_value(value).map_err(serde::de::Error::custom)?;
                if legacy && let Some(headphone) = stored.headphone.as_ref().filter(|h| !h.off) {
                    let bands = headphone.bands();
                    for (band, freq) in HEARING_HZ.iter().enumerate() {
                        let lifted = response(headphone.preamp_db, &bands, *freq);
                        let heard = |answer: &Answer| match answer {
                            Answer::Heard(db) => Some(*db + lifted),
                            _ => None,
                        };
                        // A band brought under the range moves both ears up
                        // alike, keeping the difference the test measured.
                        let lowest = hearing
                            .results
                            .iter()
                            .filter_map(|ear| heard(&ear[band]))
                            .fold(f64::INFINITY, f64::min);
                        let up = (THRESHOLD_DB.min - lowest).max(0.0);
                        for ear in &mut hearing.results {
                            if let Answer::Heard(db) = &mut ear[band] {
                                *db = (*db + lifted + up).clamp(THRESHOLD_DB.min, THRESHOLD_DB.max);
                            }
                        }
                    }
                }
                Ok(hearing)
            })
            .transpose()?;
        Ok(Corrections {
            headphone: stored.headphone,
            hearing,
        })
    }
}

impl Headphone {
    /// Its filters as the correction label's bands.
    fn bands(&self) -> Vec<Band> {
        self.filters.iter().map(Filter::band).collect()
    }
}

impl Corrections {
    /// Keep `edited`'s hand changes, made on the test stored here; none
    /// when that test is gone or another replaced it. The adjustment stays
    /// on or off as it is.
    pub fn keep_hand_changes(&mut self, edited: &Hearing) {
        if let Some(stored) = self.hearing.as_mut()
            && stored.results == edited.results
            && stored.taken == edited.taken
        {
            stored.offset_db = edited.offset_db;
        }
    }

    /// Whether the device has no correction.
    pub fn is_empty(&self) -> bool {
        self.headphone.is_none() && self.hearing.is_none()
    }

    /// The headphone correction while it plays: not turned off.
    pub fn headphone_playing(&self) -> Option<&Headphone> {
        self.headphone.as_ref().filter(|headphone| !headphone.off)
    }

    /// The hearing correction while it plays: not turned off.
    fn hearing_playing(&self) -> Option<&Hearing> {
        self.hearing.as_ref().filter(|hearing| !hearing.off)
    }

    /// The corrections whose values the label plays; any other is dropped.
    pub(crate) fn valid_only(self) -> Self {
        Self {
            headphone: self.headphone.filter(Headphone::valid),
            hearing: self.hearing.filter(Hearing::valid),
        }
    }

    /// Whether BigLoud's limiter must hold the peaks: a hearing correction
    /// plays a boost, or its level-matched comparison.
    pub fn holds_peaks(&self) -> bool {
        self.hearing_playing()
            .is_some_and(|hearing| hearing.comparing || hearing.boosts(self.headphone_playing()))
    }

    /// What the left and right channels play: the headphone correction on
    /// both, then each ear's hearing correction; `None` while flat. Both
    /// preamps drop by the same trim, so the cascade's highest point stays
    /// where the headphone correction alone had it, or at 0 dB: nothing gets
    /// louder than the headphones played. Comparing, the hearing bands are
    /// left out and the level they add over pink noise, less the trim, takes
    /// their place.
    pub fn channels(&self) -> Option<[Channel; 2]> {
        let headphone = self.headphone_playing();
        let hearing = self.hearing_playing();
        if headphone.is_none() && hearing.is_none() {
            return None;
        }
        let mut channels: [Channel; 2] = Default::default();
        if let Some(headphone) = headphone {
            for channel in &mut channels {
                channel.preamp_db = headphone.preamp_db;
                channel.filters.clone_from(&headphone.filters);
            }
        }
        let Some(hearing) = hearing else {
            return Some(channels);
        };
        let ears = hearing.filters(headphone);
        let alone = headphone.map_or(0.0, |headphone| {
            let bands = headphone.bands();
            grid()
                .map(|freq| response(headphone.preamp_db, &bands, freq))
                .fold(f64::NEG_INFINITY, f64::max)
        });
        let mut highest = f64::NEG_INFINITY;
        let mut added = 0.0;
        for (channel, filters) in channels.iter().zip(&ears) {
            let bands: Vec<Band> = channel
                .filters
                .iter()
                .chain(filters)
                .map(Filter::band)
                .collect();
            for freq in grid() {
                highest = highest.max(response(channel.preamp_db, &bands, freq));
            }
            let own: Vec<Band> = filters.iter().map(Filter::band).collect();
            added += big_eq::loudness_db(&Response::new(HEARING_RATE, 0.0, &own)) / 2.0;
        }
        let trim = (highest - alone.max(0.0)).max(0.0);
        for (channel, filters) in channels.iter_mut().zip(ears) {
            if hearing.comparing {
                channel.preamp_db += added - trim;
            } else {
                channel.preamp_db -= trim;
                channel.filters.extend(filters);
            }
        }
        Some(channels)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headphone(filters: usize) -> Headphone {
        let filter = Filter {
            kind: FilterKind::Peaking,
            freq_hz: 1000.0,
            q: 1.4,
            gain_db: -3.0,
        };
        Headphone {
            name: "HD 600".into(),
            preamp_db: -6.0,
            filters: vec![filter; filters],
            off: false,
        }
    }

    #[test]
    fn invalid_corrections_are_dropped() {
        let mut bad_name = headphone(1);
        bad_name.name = "a\nb".into();
        let mut loud = headphone(1);
        loud.filters[0].gain_db = 20.5;
        let mut nan = headphone(1);
        nan.preamp_db = f64::NAN;
        let table = [
            (headphone(FILTERS_LIMIT), true),
            (headphone(0), true),
            (headphone(FILTERS_LIMIT + 1), false),
            (bad_name, false),
            (loud, false),
            (nan, false),
        ];
        for (headphone, kept) in table {
            let corrections = Corrections {
                headphone: Some(headphone.clone()),
                hearing: None,
            };
            assert_eq!(!corrections.valid_only().is_empty(), kept, "{headphone:?}");
        }
    }

    /// Both ears at `level` plus a normal ear's shape, each tone moved by
    /// `left` and `right`.
    fn heard(level: f64, left: [f64; 6], right: [f64; 6]) -> Hearing {
        let ear = |moved: [f64; 6]| {
            std::array::from_fn(|band| Answer::Heard(level + NORMAL_DB[band] + moved[band]))
        };
        Hearing::tested([ear(left), ear(right)], Taken::default())
    }

    fn close(found: [[f64; 6]; 2], wanted: [[f64; 6]; 2]) {
        for (found, wanted) in found.iter().flatten().zip(wanted.iter().flatten()) {
            assert!((found - wanted).abs() < 1e-9, "{found:?} vs {wanted:?}");
        }
    }

    /// A symmetric listener whose thresholds follow a normal ear, at any
    /// volume, gets nothing.
    #[test]
    fn normal_ears_get_no_gain() {
        for level in [-70.0, -55.0] {
            close(heard(level, [0.0; 6], [0.0; 6]).gains(None), [[0.0; 6]; 2]);
        }
    }

    /// An ear 20 dB worse at every tone: each ear moves by half the
    /// difference less 2.5 dB, at 0.31 + 0.15 dB per dB, the other ear the
    /// opposite way (±3.45 dB, worked out by hand from the consensus).
    #[test]
    fn a_weaker_ear_is_balanced() {
        let gains = heard(-70.0, [20.0; 6], [0.0; 6]).gains(None);
        close(gains, [[3.45; 6], [-3.45; 6]]);
    }

    /// A loss both ears share, 20 and 30 dB at 4 and 8 kHz: 0.31 dB per dB
    /// past the 10 dB the shared shape ignores.
    #[test]
    fn a_shared_slope_follows_nal_r() {
        let loss = [0.0, 0.0, 0.0, 0.0, 20.0, 30.0];
        let gains = heard(-70.0, loss, loss).gains(None);
        let wanted = [0.0, 0.0, 0.0, 0.0, 3.1, 6.2];
        close(gains, [wanted, wanted]);
    }

    /// An unconfirmed tone gets nothing in either ear and stays out of the
    /// median; no answer at the ceiling counts as the ceiling, the ear
    /// difference within 40 dB.
    #[test]
    fn answers_at_the_ends() {
        let mut unsure = heard(-70.0, [0.0, 0.0, 0.0, 0.0, 20.0, 30.0], [0.0; 6]);
        unsure.results[0][5] = Answer::Unconfirmed;
        let gains = unsure.gains(None);
        assert_eq!((gains[0][5], gains[1][5]), (0.0, 0.0));
        let deaf = Hearing::tested(
            [[Answer::AboveCeiling; 6], [-75.0; 6].map(Answer::Heard)],
            Taken::default(),
        );
        let gains = deaf.gains(None);
        // The differences pass 40 dB, so each ear's is 20: 0.46 × 17.5.
        assert!((gains[0][2] - 8.05).abs() < 1e-9, "{gains:?}");
        assert!((gains[1][2] + 8.05).abs() < 1e-9, "{gains:?}");
    }

    /// Guards: persisted data: a test gain past the limit (21.8 dB at 4 kHz
    /// unclamped) is held within it, so the hand change that takes the band
    /// to the other end stays valid.
    #[test]
    fn tested_gain_held_in_limit() {
        let floor = Answer::AtOrBelowFloor;
        let deaf = Answer::AboveCeiling;
        let mut hearing = Hearing::tested(
            [
                [floor, floor, floor, deaf, deaf, floor],
                [floor, floor, floor, floor, deaf, floor],
            ],
            Taken::default(),
        );
        let headphone = Headphone {
            name: "dip".into(),
            preamp_db: -6.0,
            filters: vec![Filter {
                kind: FilterKind::Peaking,
                freq_hz: 4000.0,
                q: 2.0,
                gain_db: -8.0,
            }],
            off: false,
        };
        let test = hearing.test_gains(Some(&headphone));
        assert!(
            test.iter()
                .flatten()
                .all(|gain| gain.abs() <= HEARING_GAIN_LIMIT),
            "{test:?}"
        );
        assert_eq!(test[0][4], HEARING_GAIN_LIMIT);
        hearing.offset_db[0][4] = -HEARING_GAIN_LIMIT - test[0][4];
        assert!(hearing.valid());
        assert_eq!(hearing.gains(Some(&headphone))[0][4], -HEARING_GAIN_LIMIT);
    }

    /// The person's change adds to the test's, within ±20 dB.
    #[test]
    fn hand_changes_add_within_the_limit() {
        let mut hearing = heard(-70.0, [0.0; 6], [0.0; 6]);
        hearing.offset_db[0][4] = 6.0;
        hearing.offset_db[1][0] = -30.0;
        let gains = hearing.gains(None);
        assert_eq!((gains[0][4], gains[1][0]), (6.0, -20.0));
    }

    /// The headphone correction's level at a tone counts as heard there: a
    /// file that lifts 8 kHz by 6 dB in both ears makes an ear that needed
    /// that lift sound normal.
    #[test]
    fn the_headphone_correction_counts() {
        let lift = Headphone {
            name: "lift".into(),
            preamp_db: 0.0,
            filters: vec![Filter {
                kind: FilterKind::HighShelf,
                freq_hz: 6000.0,
                q: 0.707,
                gain_db: 16.0,
            }],
            off: false,
        };
        let at_8k = response(0.0, &lift.bands(), 8000.0);
        let loss = [0.0, 0.0, 0.0, 0.0, 0.0, at_8k];
        let hearing = heard(-70.0, loss, loss);
        assert!(hearing.gains(None)[0][5] > 0.0);
        close(hearing.gains(Some(&lift)), [[0.0; 6]; 2]);
    }

    /// The bands pass through the gains, and the trim keeps the loudest
    /// point of the cascade at 0 dB; comparing, no band plays and the level
    /// the bands add over pink noise, less the trim, takes their place.
    #[test]
    fn channels_trim_and_compare() {
        let loss = [0.0, 0.0, 0.0, 0.0, 30.0, 40.0];
        let mut corrections = Corrections {
            headphone: None,
            hearing: Some(heard(-70.0, loss, loss)),
        };
        let gains = corrections.hearing.as_ref().unwrap().gains(None);
        let [left, _] = corrections.channels().unwrap();
        let bands: Vec<Band> = left.filters.iter().map(Filter::band).collect();
        for (band, freq) in HEARING_HZ.iter().enumerate() {
            let level = response(0.0, &bands, *freq);
            assert!((level - gains[0][band]).abs() < 0.11, "{freq} Hz: {level}");
        }
        let loudest = grid()
            .map(|freq| response(left.preamp_db, &bands, freq))
            .fold(f64::NEG_INFINITY, f64::max);
        assert!(loudest.abs() < 1e-6 && left.preamp_db < 0.0, "{loudest}");
        assert!(corrections.holds_peaks());
        let trim = -left.preamp_db;
        corrections.hearing.as_mut().unwrap().comparing = true;
        let [compared, _] = corrections.channels().unwrap();
        assert!(compared.filters.is_empty());
        let added = big_eq::loudness_db(&Response::new(HEARING_RATE, 0.0, &bands));
        assert!((compared.preamp_db - (added - trim)).abs() < 1e-9);
        assert!(corrections.holds_peaks());
    }

    /// An older BigSound's thresholds read as heard, through the headphone
    /// correction it kept: its level at each tone joins them.
    #[test]
    fn stored_thresholds_migrate() {
        let stored = serde_json::json!({
            "headphone": {"name": "HD 600", "preamp_db": -6.0, "filters": [
                {"kind": "peaking", "freq_hz": 1000.0, "q": 1.4, "gain_db": -3.0}
            ]},
            "hearing": {"left_db": [-60.0, -60.0, -60.0, -60.0, -60.0, -60.0],
                        "right_db": [-62.0, -62.0, -62.0, -62.0, -62.0, -62.0], "off": true}
        });
        let corrections: Corrections = serde_json::from_value(stored).unwrap();
        let hearing = corrections.hearing.as_ref().unwrap();
        assert!(hearing.off);
        let lifted = response(-6.0, &headphone(1).bands(), 1000.0);
        assert_eq!(hearing.results[0][2], Answer::Heard(-60.0 + lifted));
        assert_eq!(
            hearing.results[1][0],
            Answer::Heard(-62.0 + response(-6.0, &headphone(1).bands(), 250.0))
        );
        let written = serde_json::to_value(&corrections).unwrap();
        let again: Corrections = serde_json::from_value(written).unwrap();
        assert_eq!(again, corrections);
    }

    /// Guards: persisted data: a hand change written after the adjustment
    /// was turned off, removed or tested again changes only the points of
    /// the test it was made on.
    #[test]
    fn hand_changes_stay_on_their_test() {
        let test = heard(-60.0, [0.0; 6], [0.0; 6]);
        let mut edited = test.clone();
        edited.offset_db[0][2] = 4.0;
        let mut off = Corrections {
            headphone: None,
            hearing: Some(Hearing {
                off: true,
                ..test
            }),
        };
        off.keep_hand_changes(&edited);
        let kept = off.hearing.as_ref().unwrap();
        assert!(kept.off);
        assert_eq!(kept.offset_db[0][2], 4.0);
        let mut removed = Corrections::default();
        removed.keep_hand_changes(&edited);
        assert_eq!(removed.hearing, None);
        let mut retested = Corrections {
            headphone: None,
            hearing: Some(heard(-50.0, [0.0; 6], [0.0; 6])),
        };
        retested.keep_hand_changes(&edited);
        assert_eq!(retested.hearing.unwrap().offset_db[0][2], 0.0);
    }

    /// Guards: persisted data: thresholds a quiet headphone correction
    /// brings under the range keep the difference between the ears.
    #[test]
    fn migrated_thresholds_keep_the_ears_apart() {
        let stored = serde_json::json!({
            "headphone": {"name": "Quiet", "preamp_db": -30.0, "filters": []},
            "hearing": {"left_db": [-75.0, -60.0, -60.0, -60.0, -60.0, -60.0],
                        "right_db": [-65.0, -60.0, -60.0, -60.0, -60.0, -60.0]}
        });
        let corrections: Corrections = serde_json::from_value(stored).unwrap();
        let results = corrections.hearing.unwrap().results;
        let db = |answer: Answer| match answer {
            Answer::Heard(db) => db,
            other => panic!("{other:?}"),
        };
        assert_eq!(db(results[0][0]), THRESHOLD_DB.min);
        assert_eq!(db(results[1][0]) - db(results[0][0]), 10.0);
        assert_eq!(db(results[0][1]), -80.0);
    }

    #[test]
    fn thresholds_outside_the_range_are_refused() {
        let table = [
            (-80.0, true),
            (-20.0, true),
            (-80.5, false),
            (-19.0, false),
            (f64::NAN, false),
            (f64::NEG_INFINITY, false),
        ];
        for (threshold, kept) in table {
            let mut tested = heard(-60.0, [0.0; 6], [0.0; 6]);
            tested.results[1][2] = Answer::Heard(threshold);
            assert_eq!(tested.valid(), kept, "{threshold}");
        }
        for (offset, kept) in [
            (40.0, true),
            (-40.0, true),
            (40.5, false),
            (f64::NAN, false),
        ] {
            let mut changed = heard(-60.0, [0.0; 6], [0.0; 6]);
            changed.offset_db[0][3] = offset;
            assert_eq!(changed.valid(), kept, "offset {offset}");
        }
    }

    /// The headphone correction plays first on both ears, the hearing
    /// bands after it; each turned off leaves the other playing, and both
    /// off play nothing while kept.
    #[test]
    fn headphone_and_hearing_play_together() {
        let loss = [0.0, 0.0, 0.0, 0.0, 20.0, 30.0];
        let mut corrections = Corrections {
            headphone: Some(headphone(FILTERS_LIMIT)),
            hearing: Some(heard(-70.0, loss, loss)),
        };
        let [left, _] = corrections.channels().unwrap();
        assert_eq!(left.filters.len(), FILTERS_LIMIT + HEARING_HZ.len());
        assert!(left.filters.len() <= big_eq::correction::BANDS);
        corrections.hearing.as_mut().unwrap().off = true;
        let [left, _] = corrections.channels().unwrap();
        assert_eq!((left.preamp_db, left.filters.len()), (-6.0, FILTERS_LIMIT));
        corrections.hearing.as_mut().unwrap().off = false;
        corrections.headphone.as_mut().unwrap().off = true;
        let [left, _] = corrections.channels().unwrap();
        assert_eq!(left.filters.len(), HEARING_HZ.len());
        corrections.hearing.as_mut().unwrap().off = true;
        assert!(corrections.channels().is_none());
        corrections.hearing = None;
        assert!(corrections.channels().is_none());
        assert!(!corrections.is_empty());
    }

    #[test]
    fn headphone_plays_on_both_channels() {
        let corrections = Corrections {
            headphone: Some(headphone(3)),
            hearing: None,
        };
        let [left, right] = corrections.channels().unwrap();
        assert_eq!(left, right);
        assert_eq!((left.preamp_db, left.filters.len()), (-6.0, 3));
        assert!(Corrections::default().channels().is_none());
    }
}
