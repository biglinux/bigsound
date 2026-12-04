// SPDX-License-Identifier: GPL-3.0-or-later
//! The spectrum of what a level tap hears, for the one tap a reader asks it
//! of ([`crate::AudioCommand::WatchSpectrum`]): [`BANDS`] bands spaced evenly
//! on a log scale from [`LOW_HZ`] to [`HIGH_HZ`], each the loudest bin in it,
//! in dBFS.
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

/// A reading of the spectrum, both ways: the analyzer's [`BANDS`] and the
/// fine [`FINE_BANDS`], each band its loudest bin in dBFS.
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

/// What a tap keeps between quanta to tell its spectrum.
pub(crate) struct Spectrum {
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
    fine_bins: [(usize, usize); FINE_BANDS],
}

impl Spectrum {
    pub(crate) fn new() -> Self {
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
            fine_bins: [(0, 0); FINE_BANDS],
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

    /// The bands of the last [`WINDOW`] samples, heard at `rate` Hz.
    pub(crate) fn bands(&mut self, rate: u32) -> Bands {
        if rate != self.rate && rate > 0 {
            self.rate = rate;
            self.bins = bins_of(rate, (LOW_HZ, HIGH_HZ));
            self.fine_bins = bins_of(rate, (FINE_LOW_HZ, FINE_HIGH_HZ));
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
        let band = |(first, end): (usize, usize)| {
            let loudest = buffer[first..end]
                .iter()
                .map(|bin| bin.norm())
                .fold(0.0_f32, f32::max);
            dbfs(loudest * normalization)
        };
        Bands {
            coarse: self.bins.map(band),
            fine: self.fine_bins.map(band),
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

    /// Oracle: a sine of amplitude A reads 20·log10(A) dBFS in its bin
    /// under a Hann window normalized by its sum, and the bands an octave
    /// or more away read some 40 dB under it.
    #[test]
    fn sine_lands_in_its_band() {
        for (rate, hz) in [(48_000, 1_000.0), (44_100, 100.0), (48_000, 6_000.0)] {
            let mut spectrum = Spectrum::new();
            spectrum.push(&sine(hz, 0.5, rate, 0.2), 2);
            let both = spectrum.bands(rate);
            let fine = (0..FINE_BANDS)
                .find(|&index| {
                    let (low, high) = edges(index, FINE_BANDS, (FINE_LOW_HZ, FINE_HIGH_HZ));
                    (low..high).contains(&hz)
                })
                .expect("a frequency in the fine range");
            assert!(
                (both.fine[fine] - dbfs(0.5)).abs() < 1.5,
                "{hz} Hz at {rate}, fine: {:?}",
                both.fine
            );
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
            let fine: [(usize, usize); FINE_BANDS] = bins_of(rate, (FINE_LOW_HZ, FINE_HIGH_HZ));
            for (index, (first, end)) in coarse.iter().chain(&fine).enumerate() {
                assert!(end > first, "band {index} at {rate}: {first}..{end}");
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
