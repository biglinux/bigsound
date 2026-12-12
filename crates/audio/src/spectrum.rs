// SPDX-License-Identifier: GPL-3.0-or-later
//! The spectrum of what a level tap hears, for the one tap a reader asks it
//! of ([`crate::AudioCommand::WatchSpectrum`]), or of what a reader feeds it
//! ([`Spectrum::push_mono`]): [`BANDS`] bands spaced evenly on a log scale
//! from [`LOW_HZ`] to [`HIGH_HZ`], each the loudest bin in it, and
//! [`FINE_BANDS`] from [`FINE_LOW_HZ`] to [`FINE_HIGH_HZ`], each the power
//! of the spectrum across it, in dBFS.
//!
//! It runs on the tap's realtime thread, so everything it needs is allocated
//! when the tap opens: a ring of the last [`WINDOW`] samples mixed to one
//! channel, the Hann window and the FFT's buffers. A report is one FFT of the
//! ring, at the tap's pace of about 25 a second.

use std::sync::Arc;

use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};

/// How many bands a spectrum has.
pub const BANDS: usize = 30;
/// Where the lowest band starts, in Hz.
pub const LOW_HZ: f32 = 60.0;
/// Where the highest band ends, in Hz.
pub const HIGH_HZ: f32 = 10_500.0;
/// The quietest a band reads, in dBFS: silence and anything under it.
pub const FLOOR_DB: f32 = -90.0;

/// Samples per FFT: at 44.1 kHz a bin is 10.8 Hz wide, narrow enough that
/// the lowest band, 60 to 71 Hz, holds one.
const WINDOW: usize = 4096;

/// How many bands the fine spectrum has: about a tenth of an octave each,
/// across all one hears, for the equalizer's graph.
pub const FINE_BANDS: usize = 96;
/// Where the fine spectrum's lowest band starts, in Hz.
pub const FINE_LOW_HZ: f32 = 20.0;
/// Where the fine spectrum's highest band ends, in Hz.
pub const FINE_HIGH_HZ: f32 = 20_000.0;

/// Where band `index` of `count` from `low` to `high` Hz starts and ends.
fn edges(index: usize, count: usize, (low, high): (f32, f32)) -> (f32, f32) {
    let edge = |at: usize| low * (high / low).powf(at as f32 / count as f32);
    (edge(index), edge(index + 1))
}

/// Where band `index` starts and ends, in Hz.
#[must_use]
pub fn band_hz(index: usize) -> (f32, f32) {
    edges(index, BANDS, (LOW_HZ, HIGH_HZ))
}

/// A reading of the spectrum, both ways: the analyzer's [`BANDS`], each its
/// loudest bin, and the fine [`FINE_BANDS`], each the power of the spectrum
/// across it, in dBFS. Band power reads music and noise as loud as they
/// are in each band, where the loudest bin of a wide band reads a fraction
/// of it and a bin wider than a low band reads more.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bands {
    /// From [`LOW_HZ`] to [`HIGH_HZ`] (see [`band_hz`]).
    pub coarse: [f32; BANDS],
    /// From [`FINE_LOW_HZ`] to [`FINE_HIGH_HZ`].
    pub fine: [f32; FINE_BANDS],
}

/// The bins of each of `N` bands from `range.0` to `range.1` Hz at `rate`:
/// half-open ranges, each holding the bins whose frequency falls in the
/// band. A band narrower than a bin, as the lowest are at 96 kHz, reads the
/// bin nearest its middle.
fn bins_of<const N: usize>(rate: u32, range: (f32, f32)) -> [(usize, usize); N] {
    let bin_hz = rate as f32 / WINDOW as f32;
    let last = WINDOW / 2;
    std::array::from_fn(|index| {
        let (low, high) = edges(index, N, range);
        let first = ((low / bin_hz).ceil() as usize).min(last);
        let end = ((high / bin_hz).ceil() as usize).clamp(first, last);
        if end > first {
            return (first, end);
        }
        let nearest = (((low * high).sqrt() / bin_hz).round() as usize).min(last - 1);
        (nearest, nearest + 1)
    })
}

/// A linear magnitude in dBFS, never under [`FLOOR_DB`].
fn dbfs(magnitude: f32) -> f32 {
    (20.0 * magnitude.log10()).max(FLOOR_DB)
}

/// The noise bandwidth of the Hann window in bins: what its bins sum a
/// noise's power to, and a sine's, which then reads 0 dBFS at full scale.
const HANN_BANDWIDTH: f32 = 1.5;

/// Where each fine band starts and ends at `rate`, in bins.
fn spans(rate: u32) -> [(f32, f32); FINE_BANDS] {
    let bin_hz = rate as f32 / WINDOW as f32;
    let last = (WINDOW / 2) as f32;
    std::array::from_fn(|index| {
        let (low, high) = edges(index, FINE_BANDS, (FINE_LOW_HZ, FINE_HIGH_HZ));
        ((low / bin_hz).min(last), (high / bin_hz).min(last))
    })
}

/// What a tap keeps between quanta to tell its spectrum.
pub struct Spectrum {
    fft: Arc<dyn Fft<f32>>,
    ring: Vec<f32>,
    /// Where the next sample goes in `ring`.
    next: usize,
    hann: Vec<f32>,
    buffer: Vec<Complex32>,
    scratch: Vec<Complex32>,
    /// A sine at full scale reads 0 dBFS in its bin.
    normalization: f32,
    rate: u32,
    bins: [(usize, usize); BANDS],
    /// Where each fine band starts and ends, in bins.
    fine_spans: [(f32, f32); FINE_BANDS],
}

impl Default for Spectrum {
    fn default() -> Self {
        Self::new()
    }
}

impl Spectrum {
    /// An analyzer of silence, with its window and FFT made.
    pub fn new() -> Self {
        let fft = FftPlanner::<f32>::new().plan_fft_forward(WINDOW);
        let hann: Vec<f32> = (0..WINDOW)
            .map(|at| 0.5 - 0.5 * (std::f32::consts::TAU * at as f32 / (WINDOW - 1) as f32).cos())
            .collect();
        let normalization = 2.0 / hann.iter().sum::<f32>();
        let scratch = vec![Complex32::default(); fft.get_inplace_scratch_len()];
        Spectrum {
            fft,
            ring: vec![0.0; WINDOW],
            next: 0,
            hann,
            buffer: vec![Complex32::default(); WINDOW],
            scratch,
            normalization,
            rate: 0,
            bins: [(0, 0); BANDS],
            fine_spans: [(0.0, 0.0); FINE_BANDS],
        }
    }

    /// Take a buffer of interleaved 32-bit floats of `channels` channels,
    /// mixed to one. A partial frame at the end is left out.
    pub(crate) fn push(&mut self, bytes: &[u8], channels: usize) {
        let channels = channels.max(1);
        let samples = bytes.as_chunks::<4>().0;
        for frame in samples.chunks_exact(channels) {
            let sum: f32 = frame.iter().map(|sample| f32::from_le_bytes(*sample)).sum();
            self.ring[self.next] = sum / channels as f32;
            self.next = (self.next + 1) % WINDOW;
        }
    }

    /// Take samples of one channel, oldest first.
    pub fn push_mono(&mut self, samples: &[f32]) {
        for sample in samples {
            self.ring[self.next] = *sample;
            self.next = (self.next + 1) % WINDOW;
        }
    }

    /// The bands of the last [`WINDOW`] samples, heard at `rate` Hz.
    pub fn bands(&mut self, rate: u32) -> Bands {
        if rate != self.rate && rate > 0 {
            self.rate = rate;
            self.bins = bins_of(rate, (LOW_HZ, HIGH_HZ));
            self.fine_spans = spans(rate);
        }
        let (newer, older) = self.ring.split_at(self.next);
        for ((slot, sample), weight) in self
            .buffer
            .iter_mut()
            .zip(older.iter().chain(newer))
            .zip(&self.hann)
        {
            *slot = Complex32::new(sample * weight, 0.0);
        }
        self.fft
            .process_with_scratch(&mut self.buffer, &mut self.scratch);
        let normalization = self.normalization;
        let buffer = &self.buffer;
        let loudest = |(first, end): (usize, usize)| {
            let loudest = buffer[first..end]
                .iter()
                .map(|bin| bin.norm())
                .fold(0.0_f32, f32::max);
            dbfs(loudest * normalization)
        };
        // Each bin holds the power from half a bin under its frequency to
        // half a bin over it: a band takes the share of each it spans.
        let power = |(low, high): (f32, f32)| {
            let first = (low + 0.5).floor() as usize;
            let end = ((high + 0.5).ceil() as usize).min(buffer.len());
            let power: f32 = (first..end)
                .map(|bin| {
                    let center = bin as f32;
                    let share = (high.min(center + 0.5) - low.max(center - 0.5)).max(0.0);
                    share * buffer[bin].norm_sqr()
                })
                .sum();
            dbfs((power / HANN_BANDWIDTH).sqrt() * normalization)
        };
        Bands {
            coarse: self.bins.map(loudest),
            fine: self.fine_spans.map(power),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `seconds` of a sine of `hz` at `amplitude`, on two equal channels.
    fn sine(hz: f32, amplitude: f32, rate: u32, seconds: f32) -> Vec<u8> {
        let frames = (rate as f32 * seconds) as usize;
        let mut bytes = Vec::new();
        for frame in 0..frames {
            let value = amplitude * (std::f32::consts::TAU * hz * frame as f32 / rate as f32).sin();
            for _ in 0..2 {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
        }
        bytes
    }

    fn band_of(hz: f32) -> usize {
        (0..BANDS)
            .find(|&index| {
                let (low, high) = band_hz(index);
                (low..high).contains(&hz)
            })
            .expect("a frequency in range")
    }

    /// Oracle: white noise has the same power in every hertz, so a fine
    /// band holds power in proportion to its width, the narrowest, under a
    /// bin wide, included.
    #[test]
    fn noise_power_follows_band_width() {
        let rate = 48_000;
        let mut noise = crate::xorshift::Xorshift(7);
        let mut spectrum = Spectrum::new();
        let mut summed = [0.0_f64; FINE_BANDS];
        for _ in 0..64 {
            let samples: Vec<f32> = (0..WINDOW)
                .map(|_| noise.between(-0.1, 0.1) as f32)
                .collect();
            spectrum.push_mono(&samples);
            let bands = spectrum.bands(rate);
            for (sum, db) in summed.iter_mut().zip(bands.fine) {
                *sum += 10f64.powf(f64::from(db) / 10.0);
            }
        }
        let width = |index: usize| {
            let (low, high) = edges(index, FINE_BANDS, (FINE_LOW_HZ, FINE_HIGH_HZ));
            f64::from(high - low)
        };
        let (narrow, wide) = (fine_band_of(40.0), fine_band_of(4_000.0));
        let measured = 10.0 * (summed[wide] / summed[narrow]).log10();
        let wanted = 10.0 * (width(wide) / width(narrow)).log10();
        assert!(
            (measured - wanted).abs() < 2.0,
            "{measured} dB vs {wanted} dB"
        );
    }

    /// Oracle: two sines of one amplitude in one wide band carry twice the
    /// power of one, 3 dB more, which the fine band reads.
    #[test]
    fn fine_bands_sum_power() {
        let rate = 48_000;
        let (one, two) = (10_000.0, 10_200.0);
        let fine = |samples: &[u8]| {
            let mut spectrum = Spectrum::new();
            spectrum.push(samples, 2);
            let bands = spectrum.bands(rate);
            let index = (0..FINE_BANDS)
                .find(|&index| {
                    let (low, high) = edges(index, FINE_BANDS, (FINE_LOW_HZ, FINE_HIGH_HZ));
                    (low..high).contains(&one) && (low..high).contains(&two)
                })
                .expect("one fine band holding both");
            bands.fine[index]
        };
        let single = sine(one, 0.25, rate, 0.2);
        let pair: Vec<u8> = single
            .as_chunks::<4>()
            .0
            .iter()
            .zip(sine(two, 0.25, rate, 0.2).as_chunks::<4>().0)
            .flat_map(|(a, b)| (f32::from_le_bytes(*a) + f32::from_le_bytes(*b)).to_le_bytes())
            .collect();
        let added = fine(&pair) - fine(&single);
        assert!((added - 3.0).abs() < 0.5, "{added} dB");
    }

    /// The fine band that holds `hz`.
    fn fine_band_of(hz: f32) -> usize {
        (0..FINE_BANDS)
            .find(|&index| {
                let (low, high) = edges(index, FINE_BANDS, (FINE_LOW_HZ, FINE_HIGH_HZ));
                (low..high).contains(&hz)
            })
            .expect("a frequency in the fine range")
    }

    /// Oracle: a sine of amplitude A reads 20·log10(A) dBFS in its bin
    /// under a Hann window normalized by its sum, and the bands an octave
    /// or more away read some 40 dB under it; a fine band wider than the
    /// window's lobe holds all its power.
    #[test]
    fn sine_lands_in_its_band() {
        for (rate, hz) in [(48_000, 1_000.0), (44_100, 100.0), (48_000, 6_000.0)] {
            let mut spectrum = Spectrum::new();
            spectrum.push(&sine(hz, 0.5, rate, 0.2), 2);
            let both = spectrum.bands(rate);
            let (low, high) = edges(fine_band_of(hz), FINE_BANDS, (FINE_LOW_HZ, FINE_HIGH_HZ));
            if (high - low) * WINDOW as f32 / rate as f32 >= 4.0 {
                let fine = both.fine[fine_band_of(hz)];
                assert!(
                    (fine - dbfs(0.5)).abs() < 1.5,
                    "{hz} Hz at {rate}, fine: {fine}"
                );
            }
            let bands = both.coarse;
            let at = band_of(hz);
            assert!(
                (bands[at] - dbfs(0.5)).abs() < 1.5,
                "{hz} Hz at {rate}: {bands:?}"
            );
            for (index, db) in bands.iter().enumerate() {
                if index.abs_diff(at) >= 6 {
                    assert!(*db < bands[at] - 40.0, "{hz} Hz, band {index}: {bands:?}");
                }
            }
        }
    }

    #[test]
    fn silence_reads_floor() {
        let mut spectrum = Spectrum::new();
        spectrum.push(&[0; 4 * 2 * 1024], 2);
        let bands = spectrum.bands(48_000);
        assert_eq!(bands.coarse, [FLOOR_DB; BANDS]);
        assert_eq!(bands.fine, [FLOOR_DB; FINE_BANDS]);
    }

    /// Every band reads a bin at the rates PipeWire runs at, so none stays
    /// empty while the bands around it move.
    #[test]
    fn every_band_has_a_bin() {
        for rate in [44_100, 48_000, 96_000] {
            let coarse: [(usize, usize); BANDS] = bins_of(rate, (LOW_HZ, HIGH_HZ));
            for (index, (first, end)) in coarse.iter().enumerate() {
                assert!(end > first, "band {index} at {rate}: {first}..{end}");
            }
            for (index, (low, high)) in spans(rate).iter().enumerate() {
                assert!(high > low, "fine band {index} at {rate}: {low}..{high}");
            }
        }
        assert_eq!(band_hz(0).0, LOW_HZ);
        assert!((band_hz(BANDS - 1).1 - HIGH_HZ).abs() < 0.5);
    }

    /// A buffer that ends mid-frame is read up to its last whole frame.
    #[test]
    fn partial_frame_is_skipped() {
        let mut spectrum = Spectrum::new();
        let mut bytes = sine(1_000.0, 0.5, 48_000, 0.1);
        bytes.extend_from_slice(&[0xFF; 6]);
        spectrum.push(&bytes, 2);
        let bands = spectrum.bands(48_000).coarse;
        assert!(bands.iter().all(|db| db.is_finite()), "{bands:?}");
    }
}
