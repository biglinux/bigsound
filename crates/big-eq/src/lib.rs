//! BigEq: the equalizer of twelve points, ahead of BigLoud's limiter on an
//! output and ahead of the de-esser on a microphone.
//!
//! Each point is a peak or a shelf whose frequency, width and gain the
//! person moves (see [`parametric`]). The points start where
//! [`LISTEN_POINTS`] and [`VOICE_POINTS`] put them, at 0 dB; at 0 dB a point
//! costs one comparison and the audio passes untouched.
//!
//! [`correction`] is the per-channel headphone and hearing correction that
//! runs after it on an output.

pub mod correction;
pub mod parametric;

use big_bass::biquad::{Angle, WideCoeffs};
use big_bass::control::Control;
use parametric::{Band, Kind, Parametric, Ranges, ShapeChange};

pub const POINTS: usize = 12;

/// The public controls of an output's equalizer points in the device
/// graph, first to twelfth (see [`LISTEN_POINTS`]): frequency, width (Q)
/// and gain.
pub const POINT_CONTROLS: [[&str; 3]; POINTS] = [
    ["bigeq:1_freq", "bigeq:1_q", "bigeq:1_gain"],
    ["bigeq:2_freq", "bigeq:2_q", "bigeq:2_gain"],
    ["bigeq:3_freq", "bigeq:3_q", "bigeq:3_gain"],
    ["bigeq:4_freq", "bigeq:4_q", "bigeq:4_gain"],
    ["bigeq:5_freq", "bigeq:5_q", "bigeq:5_gain"],
    ["bigeq:6_freq", "bigeq:6_q", "bigeq:6_gain"],
    ["bigeq:7_freq", "bigeq:7_q", "bigeq:7_gain"],
    ["bigeq:8_freq", "bigeq:8_q", "bigeq:8_gain"],
    ["bigeq:9_freq", "bigeq:9_q", "bigeq:9_gain"],
    ["bigeq:10_freq", "bigeq:10_q", "bigeq:10_gain"],
    ["bigeq:11_freq", "bigeq:11_q", "bigeq:11_gain"],
    ["bigeq:12_freq", "bigeq:12_q", "bigeq:12_gain"],
];

/// The plugin's ranges. The voice equalizer's gains reach ±40 dB; an
/// output's stay within [`LISTEN_GAIN_DB`].
pub const RANGES: Ranges = Ranges {
    freq_hz: Control::new(20.0, 20000.0, 1000.0),
    q: Control::new(0.1, 10.0, 1.0),
    gain_db: Control::new(-40.0, 40.0, 0.0),
    preamp_db: Control::new(-40.0, 12.0, 0.0),
};

/// The gain of an output's point in dB: flat.
pub const LISTEN_GAIN_DB: Control = Control::new(-12.0, 12.0, 0.0);
/// The width a point takes, as the cookbook's Q.
pub const POINT_Q: Control = Control::new(0.3, 8.0, 1.0);
/// Where a point can go.
pub const POINT_FREQ_HZ: Control = Control::new(20.0, 20000.0, 1000.0);
/// What the gain ahead of the points takes on an output: only cuts, which
/// keep the points' boosts from overloading what comes after them.
pub const PREAMP_DB: Control = Control::new(-24.0, 0.0, 0.0);

const fn point(kind: Kind, freq_hz: f32, q: f32) -> Band {
    Band {
        kind,
        freq_hz,
        q,
        gain_db: 0.0,
    }
}

/// An output's points as they start. The low shelf, the peaks at 300 Hz,
/// 1, 3 and 6 kHz and the high shelf are the six bands BigEq had before it
/// had points, at their frequencies and widths, so a curve of those bands
/// sounds as it did.
pub const LISTEN_POINTS: [Band; POINTS] = [
    point(Kind::Peaking, 32.0, 1.0),
    point(Kind::Peaking, 64.0, 1.0),
    point(Kind::LowShelf, 100.0, 0.707),
    point(Kind::Peaking, 200.0, 1.0),
    point(Kind::Peaking, 300.0, 1.0),
    point(Kind::Peaking, 600.0, 1.0),
    point(Kind::Peaking, 1000.0, 1.0),
    point(Kind::Peaking, 2000.0, 1.0),
    point(Kind::Peaking, 3000.0, 1.0),
    point(Kind::Peaking, 6000.0, 1.0),
    point(Kind::HighShelf, 12000.0, 0.707),
    point(Kind::Peaking, 16000.0, 1.0),
];

/// A microphone's points as they start: the ten octave bands of the voice
/// equalizer before it had points, at their width, and two more where a
/// voice's presence and its "s" sit.
pub const VOICE_POINTS: [Band; POINTS] = [
    point(Kind::Peaking, 31.0, 1.41),
    point(Kind::Peaking, 63.0, 1.41),
    point(Kind::Peaking, 125.0, 1.41),
    point(Kind::Peaking, 250.0, 1.41),
    point(Kind::Peaking, 500.0, 1.41),
    point(Kind::Peaking, 1000.0, 1.41),
    point(Kind::Peaking, 2000.0, 1.41),
    point(Kind::Peaking, 3000.0, 1.41),
    point(Kind::Peaking, 4000.0, 1.41),
    point(Kind::Peaking, 6000.0, 1.41),
    point(Kind::Peaking, 8000.0, 1.41),
    point(Kind::Peaking, 16000.0, 1.41),
];

/// The loudness in dB that `points` add to pink noise, as BS.1770 weighs
/// it: the power of each 1/12 octave from 20 Hz to 20 kHz passed through
/// the K-weighting filter, with and without the points.
pub fn loudness_added_db(points: &[Band]) -> f64 {
    // ITU-R BS.1770-5, the K-weighting's two stages at 48 kHz.
    const SHELF: WideCoeffs = WideCoeffs {
        b0: 1.535_124_859_586_97,
        b1: -2.691_696_189_406_38,
        b2: 1.198_392_810_852_85,
        a1: -1.690_659_293_182_41,
        a2: 0.732_480_774_215_85,
    };
    const HIGH_PASS: WideCoeffs = WideCoeffs {
        b0: 1.0,
        b1: -2.0,
        b2: 1.0,
        a1: -1.990_047_454_833_98,
        a2: 0.990_072_250_366_21,
    };
    const RATE: f32 = 48000.0;
    let response = parametric::Response::new(RATE, 0.0, points);
    let (mut flat, mut shaped) = (0.0, 0.0);
    // Ten octaves in twelfths: pink noise has the same power in each.
    for step in 0..=120 {
        let freq = 20.0 * 2f32.powf(step as f32 / 12.0);
        let angle = Angle::of(RATE, freq);
        let weight = SHELF.power(&angle) * HIGH_PASS.power(&angle);
        flat += weight;
        shaped += weight * 10f64.powf(response.db_at(freq) / 10.0);
    }
    10.0 * (shaped / flat).log10()
}

/// The equalizer on `C` channels, every point off until it is set.
///
/// # Panics
/// For a sample rate outside 8000..=768000 Hz.
pub fn equalizer<const C: usize>(sample_rate: f32) -> Parametric<C, POINTS> {
    Parametric::new(sample_rate, RANGES, ShapeChange::Glide)
}

/// Measurements the processors' tests share.
#[cfg(test)]
mod measure {
    use std::f64::consts::TAU;

    /// Sample `n` of a sine at `freq` and 0.25.
    pub fn tone(freq: f64, sample_rate: f64, n: usize) -> f32 {
        (0.25 * (TAU * freq * n as f64 / sample_rate).sin()) as f32
    }

    /// Gain in dB of `process` at `freq`, from `seconds` of a sine after as
    /// many of settling.
    pub fn gain_db_over(
        mut process: impl FnMut(f32) -> f32,
        freq: f64,
        sample_rate: f64,
        seconds: usize,
    ) -> f64 {
        let length = sample_rate as usize * seconds;
        let (mut re, mut im) = (0.0, 0.0);
        for n in 0..2 * length {
            let y = process(tone(freq, sample_rate, n));
            if n >= length {
                let (s, c) = (TAU * freq * n as f64 / sample_rate).sin_cos();
                re += f64::from(y) * c;
                im += f64::from(y) * s;
            }
        }
        20.0 * (2.0 * re.hypot(im) / length as f64 / 0.25).log10()
    }

    /// Gain in dB of `process` at `freq`, from one second of a sine after
    /// one second of settling.
    pub fn gain_db(process: impl FnMut(f32) -> f32, freq: f64, sample_rate: f64) -> f64 {
        gain_db_over(process, freq, sample_rate, 1)
    }
}

#[cfg(test)]
mod tests {
    use super::measure::{self, tone};
    use super::parametric::Response;
    use super::*;
    use std::f64::consts::TAU;

    /// The output's points with the six bands it had before at `gains`, low
    /// shelf to high shelf.
    fn six(gains: [f32; 6]) -> [Band; POINTS] {
        let mut points = LISTEN_POINTS;
        for (index, gain) in [2, 4, 6, 8, 9, 10].into_iter().zip(gains) {
            points[index].gain_db = gain;
        }
        points
    }

    fn playing(sample_rate: f32, points: &[Band; POINTS]) -> Parametric<2, POINTS> {
        let mut eq = equalizer(sample_rate);
        eq.set(0.0, points);
        eq
    }

    fn gain_db(eq: &mut Parametric<2, POINTS>, freq: f64, sample_rate: f64) -> f64 {
        measure::gain_db(|x| eq.process([x, 0.0])[0], freq, sample_rate)
    }

    // Expected values: the Audio EQ Cookbook magnitudes of the six bands
    // BigEq had, evaluated in float64 outside this code.
    #[test]
    fn magnitude_matches_cookbook() {
        const FREQS: [f64; 8] = [50.0, 100.0, 300.0, 1000.0, 3000.0, 6000.0, 12000.0, 16000.0];
        let cases: [(f64, [f32; 6], [f64; 8]); 4] = [
            (
                48000.0,
                [-3.0, 2.0, 4.0, 1.5, 0.0, -1.5],
                [-2.752, -1.209, 2.379, 4.377, 2.01, 0.489, -0.669, -1.323],
            ),
            (
                48000.0,
                [12.0, -12.0, 12.0, -12.0, 12.0, -12.0],
                [10.691, 4.368, -10.485, 9.225, -6.782, 8.257, -3.839, -9.8],
            ),
            (
                44100.0,
                [-3.0, 2.0, 4.0, 1.5, 0.0, -1.5],
                [-2.752, -1.209, 2.378, 4.376, 2.008, 0.486, -0.678, -1.371],
            ),
            (
                44100.0,
                [12.0, -12.0, 12.0, -12.0, 12.0, -12.0],
                [10.691, 4.368, -10.486, 9.225, -6.84, 8.375, -4.012, -10.346],
            ),
        ];
        for (rate, gains, expected) in cases {
            let response = Response::new(rate as f32, 0.0, &six(gains));
            for (freq, want) in FREQS.iter().zip(expected) {
                let mut eq = playing(rate as f32, &six(gains));
                let got = gain_db(&mut eq, *freq, rate);
                assert!(
                    (got - want).abs() < 0.1,
                    "{rate} Hz, {gains:?}, {freq} Hz: {got:.3} dB vs {want} dB"
                );
                let computed = response.db_at(*freq as f32);
                assert!(
                    (computed - want).abs() < 0.005,
                    "response at {freq} Hz: {computed:.4} dB vs {want} dB"
                );
            }
        }
    }

    /// The cookbook peak in float64: the oracle of the low-frequency test.
    fn peaking_db(sample_rate: f64, center: f64, q: f64, gain_db: f64, freq: f64) -> f64 {
        let a = 10f64.powf(gain_db / 40.0);
        let w0 = TAU * center / sample_rate;
        let alpha = w0.sin() / (2.0 * q);
        let b = [1.0 + alpha * a, -2.0 * w0.cos(), 1.0 - alpha * a];
        let d = [1.0 + alpha / a, -2.0 * w0.cos(), 1.0 - alpha / a];
        let w = TAU * freq / sample_rate;
        let magnitude = |k: [f64; 3]| {
            let re = k[0] + k[1] * w.cos() + k[2] * (2.0 * w).cos();
            let im = k[1] * w.sin() + k[2] * (2.0 * w).sin();
            re.hypot(im)
        };
        20.0 * (magnitude(b) / magnitude(d)).log10()
    }

    /// A narrow point at 20 or 40 Hz keeps its gain at high sample rates,
    /// where its poles sit close to z = 1 and float32 loses precision.
    #[test]
    fn low_points_hold_at_high_rates() {
        for rate in [96000.0, 192000.0] {
            for (center, gain) in [(20.0, 12.0), (20.0, -12.0), (40.0, 12.0), (40.0, -12.0)] {
                let mut points = LISTEN_POINTS;
                points[0] = Band {
                    kind: Kind::Peaking,
                    freq_hz: center,
                    q: 8.0,
                    gain_db: gain,
                };
                for freq in [f64::from(center), f64::from(center) * 1.05] {
                    let mut eq = playing(rate, &points);
                    let got = measure::gain_db_over(
                        |x| eq.process([x, 0.0])[0],
                        freq,
                        f64::from(rate),
                        4,
                    );
                    let want = peaking_db(
                        f64::from(rate),
                        f64::from(center),
                        8.0,
                        f64::from(gain),
                        freq,
                    );
                    assert!(
                        (got - want).abs() < 0.2,
                        "{rate} Hz, {center} Hz Q 8 {gain} dB at {freq} Hz: {got:.3} vs {want:.3}"
                    );
                }
            }
        }
    }

    #[test]
    fn flat_eq_is_bit_exact() {
        let mut eq = playing(48000.0, &LISTEN_POINTS);
        for n in 0..4096 {
            let x = tone(997.0, 48000.0, n);
            assert_eq!(eq.process([x, -x]), [x, -x]);
        }
    }

    /// Largest second difference of the left output for 220 Hz left and
    /// 330 Hz right at 0.3, with the points set at the given sample numbers.
    fn largest_step(points: [Band; POINTS], changes: &[(usize, [Band; POINTS])]) -> f32 {
        let mut eq = playing(48000.0, &points);
        eq.reset();
        let mut history = [0.0_f32; 2];
        let mut largest = 0.0_f32;
        for n in 0..96000 {
            if let Some((_, points)) = changes.iter().find(|(at, _)| *at == n) {
                eq.set(0.0, points);
            }
            let x = (0.3 * (TAU * 220.0 * n as f64 / 48000.0).sin()) as f32;
            let y = (0.3 * (TAU * 330.0 * n as f64 / 48000.0).sin()) as f32;
            let [out, _] = eq.process([x, y]);
            if n > 2 {
                largest = largest.max((out - 2.0 * history[1] + history[0]).abs());
            }
            history = [history[1], out];
        }
        largest
    }

    /// A point moved in gain, frequency, width or kind, or set flat, glides:
    /// the output never steps more than the steady signal does.
    #[test]
    fn changes_ramp_without_steps() {
        let boosted = six([0.0, 6.0, 0.0, 3.0, 0.0, 0.0]);
        let steady = largest_step(boosted, &[]);
        let with = |change: fn(&mut Band)| {
            let mut points = boosted;
            change(&mut points[4]);
            points
        };
        let cases = [
            with(|point| point.gain_db = -6.0),
            with(|point| point.freq_hz = 220.0),
            with(|point| point.q = 6.0),
            with(|point| point.kind = Kind::LowShelf),
        ];
        for changed in cases {
            let step = largest_step(boosted, &[(30000, changed)]);
            assert!(
                step <= steady * 1.1,
                "{changed:?}: {step} vs steady {steady}"
            );
        }
        let off = largest_step(boosted, &[(30000, LISTEN_POINTS), (60000, boosted)]);
        assert!(
            off <= steady * 1.1,
            "off and back: {off} vs steady {steady}"
        );
    }

    #[test]
    fn reset_lands_without_a_ramp() {
        let mut eq = playing(48000.0, &six([0.0, 0.0, 12.0, 0.0, 0.0, 0.0]));
        eq.reset();
        // At 1 kHz the 12 dB peak is the whole gain from the first sample.
        let early: f32 = (0..480)
            .map(|n| eq.process([tone(1000.0, 48000.0, n), 0.0])[0].abs())
            .fold(0.0, f32::max);
        assert!(
            (20.0 * (early / 0.25).log10() - 12.0).abs() < 0.5,
            "{early}"
        );
    }

    /// A point that changes kind while boosting, set again before it reached
    /// 0 dB, lands on the last shape asked.
    #[test]
    fn kind_change_lands_on_last_target() {
        let mut points = LISTEN_POINTS;
        points[6].gain_db = 6.0;
        let mut eq = playing(48000.0, &points);
        eq.reset();
        points[6].kind = Kind::HighShelf;
        eq.set(0.0, &points);
        for n in 0..100 {
            eq.process([tone(1000.0, 48000.0, n), 0.0]);
        }
        points[6].kind = Kind::LowShelf;
        points[6].freq_hz = 500.0;
        eq.set(0.0, &points);
        let response = Response::new(48000.0, 0.0, &points);
        let got = gain_db(&mut eq, 200.0, 48000.0);
        let want = response.db_at(200.0);
        assert!((got - want).abs() < 0.1, "{got:.3} dB vs {want:.3} dB");
    }

    #[test]
    fn preamp_scales_and_ramps() {
        let mut eq = playing(48000.0, &LISTEN_POINTS);
        eq.set(-6.0, &LISTEN_POINTS);
        let got = gain_db(&mut eq, 1000.0, 48000.0);
        assert!((got + 6.0).abs() < 0.01, "{got:.3} dB");
    }

    /// Flat points add nothing; a boost adds less loudness at 60 Hz than
    /// at 3 kHz, where K-weighting hears more; a cut takes loudness away.
    #[test]
    fn loudness_follows_k_weighting() {
        assert!(loudness_added_db(&LISTEN_POINTS).abs() < 1e-9);
        let boosted = |index: usize| {
            let mut points = LISTEN_POINTS;
            points[index].gain_db = 9.0;
            loudness_added_db(&points)
        };
        let (bass, presence) = (boosted(1), boosted(8));
        assert!(
            0.0 < bass && bass < presence && presence < 9.0,
            "{bass} {presence}"
        );
        let mut cut = LISTEN_POINTS;
        cut[6].gain_db = -9.0;
        assert!(loudness_added_db(&cut) < 0.0);
    }
}
