//! A correction for one channel: a preamp, then up to [`BANDS`] parametric
//! bands (see [`crate::parametric`]). One instance runs on each channel, so
//! the two ears can differ.

use crate::parametric::{Parametric, Ranges, Response, ShapeChange};
use big_bass::control::Control;

pub use crate::parametric::{BAND_PORTS, Band, KIND, Kind, PREAMP_PORT};

pub const BANDS: usize = 16;

/// A peak's center, a shelf's corner.
pub const FREQ_HZ: Control = Control::new(10.0, 20000.0, 1000.0);
/// A peak's bandwidth or a shelf's slope, as the cookbook's Q.
pub const Q: Control = Control::new(0.1, 10.0, 0.707);
pub const GAIN_DB: Control = Control::new(-20.0, 20.0, 0.0);
/// The gain ahead of the bands, which keeps their boosts from clipping: a
/// headphone correction's own cut and a hearing correction's 20 dB together.
pub const PREAMP_DB: Control = Control::new(-50.0, 12.0, 0.0);

pub const RANGES: Ranges = Ranges {
    freq_hz: FREQ_HZ,
    q: Q,
    gain_db: GAIN_DB,
    preamp_db: PREAMP_DB,
};

impl Band {
    pub const OFF: Self = Self {
        kind: Kind::Off,
        freq_hz: FREQ_HZ.default as f32,
        q: Q.default as f32,
        gain_db: GAIN_DB.default as f32,
    };
}

/// The gain in dB of `bands` after a preamp of `preamp_db` at `freq`, when
/// they run at `sample_rate`, each value clamped as the correction clamps it.
pub fn response_db(sample_rate: f32, preamp_db: f32, bands: &[Band], freq: f32) -> f64 {
    let bands: Vec<Band> = bands.iter().map(|band| RANGES.band(*band)).collect();
    Response::new(sample_rate, PREAMP_DB.sanitize(preamp_db), &bands).db_at(freq)
}

/// A flat correction.
///
/// # Panics
/// For a sample rate outside 8000..=768000 Hz.
pub fn processor(sample_rate: f32) -> Parametric<1, BANDS> {
    Parametric::new(sample_rate, RANGES, ShapeChange::Fade)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::measure::tone;
    use std::f64::consts::TAU;

    fn gain_db(processor: &mut Parametric<1, BANDS>, freq: f64, sample_rate: f64) -> f64 {
        crate::measure::gain_db(|x| processor.process([x])[0], freq, sample_rate)
    }

    fn bands(set: &[(Kind, f32, f32, f32)]) -> [Band; BANDS] {
        let mut bands = [Band::OFF; BANDS];
        for (band, &(kind, freq_hz, q, gain_db)) in bands.iter_mut().zip(set) {
            *band = Band {
                kind,
                freq_hz,
                q,
                gain_db,
            };
        }
        bands
    }

    const FREQS: [f64; 8] = [30.0, 105.0, 500.0, 1000.0, 3000.0, 6000.0, 10000.0, 16000.0];

    fn left() -> [Band; BANDS] {
        bands(&[
            (Kind::LowShelf, 105.0, 0.7, 6.0),
            (Kind::Peaking, 1000.0, 1.41, -3.0),
            (Kind::Peaking, 3000.0, 4.0, 5.0),
            (Kind::HighShelf, 10000.0, 0.7, 4.0),
        ])
    }

    fn right() -> [Band; BANDS] {
        let mut set = bands(&[(Kind::Peaking, 250.0, 1.41, 6.0)]);
        // A gap: band 9 alone.
        set[9] = Band {
            kind: Kind::Peaking,
            freq_hz: 6000.0,
            q: 2.0,
            gain_db: -8.0,
        };
        set
    }

    // Expected values: the Audio EQ Cookbook magnitudes, summed with the
    // preamp, evaluated in float64 with numpy outside this code.
    const LEFT_48K: [f64; 8] = [
        -0.054, -3.017, -6.525, -8.952, -1.172, -5.575, -3.986, -2.165,
    ];
    const RIGHT_48K: [f64; 8] = [
        -2.452, -1.769, -1.375, -2.338, -3.263, -10.495, -3.604, -2.644,
    ];
    const LEFT_44K: [f64; 8] = [
        -0.054, -3.017, -6.524, -8.953, -1.173, -5.604, -3.987, -2.111,
    ];
    const RIGHT_44K: [f64; 8] = [
        -2.452, -1.769, -1.375, -2.337, -3.246, -10.495, -3.529, -2.608,
    ];

    /// Each ear plays its own correction: the left and right settings, run
    /// apart, each match the cookbook.
    #[test]
    fn ears_match_cookbook() {
        let cases = [
            (48000.0, -6.0, left(), LEFT_48K),
            (48000.0, -2.5, right(), RIGHT_48K),
            (44100.0, -6.0, left(), LEFT_44K),
            (44100.0, -2.5, right(), RIGHT_44K),
        ];
        for (rate, preamp, set, expected) in cases {
            for (freq, want) in FREQS.iter().zip(expected) {
                let mut processor = processor(rate as f32);
                processor.set(preamp, &set);
                let got = gain_db(&mut processor, *freq, rate);
                assert!(
                    (got - want).abs() < 0.1,
                    "{rate} Hz, preamp {preamp}, {freq} Hz: {got:.3} dB vs {want} dB"
                );
                let computed = response_db(rate as f32, preamp, &set, *freq as f32);
                assert!(
                    (computed - want).abs() < 0.005,
                    "response at {freq} Hz: {computed:.4} dB vs {want} dB"
                );
            }
        }
    }

    #[test]
    fn flat_correction_is_bit_exact() {
        let mut processor = processor(48000.0);
        let check = |processor: &mut Parametric<1, BANDS>| {
            for n in 0..4096 {
                let x = tone(997.0, 48000.0, n);
                assert_eq!(processor.process([x])[0].to_bits(), x.to_bits());
            }
        };
        check(&mut processor);
        // Off bands of any shape, and a correction taken off once it settled.
        let mut off = left();
        for band in &mut off {
            band.kind = Kind::Off;
        }
        processor.set(0.0, &off);
        check(&mut processor);
        processor.set(-6.0, &left());
        for n in 0..48000 {
            processor.process([tone(997.0, 48000.0, n)]);
        }
        processor.set(0.0, &[Band::OFF; BANDS]);
        for n in 0..48000 {
            processor.process([tone(997.0, 48000.0, n)]);
        }
        check(&mut processor);
    }

    /// Largest second difference of the output for 220 Hz at 0.3, with the
    /// correction set to each of `changes` at its sample number.
    fn largest_step(first: [Band; BANDS], changes: &[(usize, f32, [Band; BANDS])]) -> f32 {
        let mut processor = processor(48000.0);
        processor.set(-3.0, &first);
        processor.reset();
        let mut history = [0.0_f32; 2];
        let mut largest = 0.0_f32;
        for n in 0..96000 {
            if let Some((_, preamp, bands)) = changes.iter().find(|(at, _, _)| *at == n) {
                processor.set(*preamp, bands);
            }
            let x = (0.3 * (TAU * 220.0 * n as f64 / 48000.0).sin()) as f32;
            let out = processor.process([x])[0];
            if n > 2 {
                largest = largest.max((out - 2.0 * history[1] + history[0]).abs());
            }
            history = [history[1], out];
        }
        largest
    }

    #[test]
    fn changes_ramp_without_steps() {
        let boosted = bands(&[(Kind::Peaking, 220.0, 1.41, 6.0)]);
        let steady = largest_step(boosted, &[]);
        // Another shape at the same gain, another kind, then off.
        let moved = bands(&[(Kind::Peaking, 330.0, 4.0, 6.0)]);
        let shelf = bands(&[(Kind::LowShelf, 300.0, 0.7, 6.0)]);
        let cases = [
            largest_step(boosted, &[(30000, -3.0, moved)]),
            largest_step(boosted, &[(30000, -3.0, shelf)]),
            largest_step(
                boosted,
                &[(30000, 0.0, [Band::OFF; BANDS]), (60000, -3.0, boosted)],
            ),
        ];
        for step in cases {
            assert!(step <= steady * 1.1, "{step} vs steady {steady}");
        }
    }

    /// A second shape set before any sample runs is the one that plays.
    #[test]
    fn second_shape_before_audio_applies() {
        let mut processor = processor(48000.0);
        processor.set(0.0, &bands(&[(Kind::Peaking, 1000.0, 1.41, 6.0)]));
        processor.set(0.0, &bands(&[(Kind::Peaking, 2000.0, 1.41, 6.0)]));
        let got = gain_db(&mut processor, 2000.0, 48000.0);
        assert!((got - 6.0).abs() < 0.1, "{got:.3} dB at 2 kHz");
    }

    #[test]
    fn reset_lands_without_a_ramp() {
        let mut processor = processor(48000.0);
        processor.set(-2.0, &bands(&[(Kind::Peaking, 1000.0, 1.0, 12.0)]));
        processor.reset();
        let early = (0..480)
            .map(|n| processor.process([tone(1000.0, 48000.0, n)])[0].abs())
            .fold(0.0, f32::max);
        assert!(
            (20.0 * (early / 0.25).log10() - 10.0).abs() < 0.5,
            "{early}"
        );
    }

    #[test]
    fn hostile_values_stay_in_range() {
        let mut processor = processor(48000.0);
        let hostile = [f32::NAN, f32::INFINITY, -f32::INFINITY, 1e30, -1e30];
        let mut set = [Band::OFF; BANDS];
        for (band, value) in set.iter_mut().zip(hostile.iter().cycle()) {
            *band = Band {
                kind: Kind::from_control(*value),
                freq_hz: *value,
                q: *value,
                gain_db: *value,
            };
        }
        set[0].kind = Kind::Peaking;
        processor.set(f32::NAN, &set);
        for n in 0..48000 {
            assert!(processor.process([tone(1000.0, 48000.0, n)])[0].is_finite());
        }
        assert_eq!(Kind::from_control(f32::NAN), Kind::Off);
        assert_eq!(Kind::from_control(2.4), Kind::LowShelf);
        assert_eq!(Kind::from_control(7.0), Kind::HighShelf);
    }
}
