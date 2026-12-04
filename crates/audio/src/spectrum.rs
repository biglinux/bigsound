// SPDX-License-Identifier: GPL-3.0-or-later
//! The spectrum of what a level tap hears, for the one tap a reader asks it
//! of ([`crate::AudioCommand::WatchSpectrum`]), or of what a reader feeds it
//! ([`Spectrum::push_mono`]): [`BANDS`] bands spaced evenly on a log scale
//! from [`LOW_HZ`] to [`HIGH_HZ`], each the power of the spectrum across
//! it, in dBFS. Band power reads music and noise as loud as they are in each
//! band, where the loudest bin of a wide band reads a fraction of it.
//!
//! It runs on the tap's realtime thread, so everything it needs is allocated
//! when the tap opens: a ring of the last [`WINDOW`] samples mixed to one
//! channel, the Hann window and the FFT's buffers. A report is one FFT of the
//! ring, at the tap's pace of about 25 a second.

use std::sync::Arc;

use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};

/// The quietest a band reads, in dBFS: silence and anything under it.
pub const FLOOR_DB: f32 = -90.0;

/// Samples per FFT: at 44.1 kHz a bin is 10.8 Hz wide.
const WINDOW: usize = 4096;

/// How many bands a spectrum has: about a tenth of an octave each, across
/// all one hears, for the equalizer's graph.
pub const BANDS: usize = 96;
/// Where the lowest band starts, in Hz.
pub const LOW_HZ: f32 = 20.0;
/// Where the highest band ends, in Hz.
pub const HIGH_HZ: f32 = 20_000.0;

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

/// A linear magnitude in dBFS, never under [`FLOOR_DB`].
fn dbfs(magnitude: f32) -> f32 {
    (20.0 * magnitude.log10()).max(FLOOR_DB)
}

/// The noise bandwidth of the Hann window in bins: what its bins sum a
/// noise's power to, and a sine's, which then reads 0 dBFS at full scale.
const HANN_BANDWIDTH: f32 = 1.5;

/// Where each band starts and ends at `rate`, in bins.
fn spans(rate: u32) -> [(f32, f32); BANDS] {
    let bin_hz = rate as f32 / WINDOW as f32;
    let last = (WINDOW / 2) as f32;
    std::array::from_fn(|index| {
        let (low, high) = edges(index, BANDS, (LOW_HZ, HIGH_HZ));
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
    /// Where each band starts and ends, in bins.
    spans: [(f32, f32); BANDS],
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
            spans: [(0.0, 0.0); BANDS],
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
    pub fn bands(&mut self, rate: u32) -> [f32; BANDS] {
        if rate != self.rate && rate > 0 {
            self.rate = rate;
            self.spans = spans(rate);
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
        self.spans.map(power)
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

    /// Oracle: white noise has the same power in every hertz, so a band
    /// holds power in proportion to its width, the narrowest, under a
    /// bin wide, included.
    #[test]
    fn noise_power_follows_band_width() {
        let rate = 48_000;
        let mut noise = crate::xorshift::Xorshift(7);
        let mut spectrum = Spectrum::new();
        let mut summed = [0.0_f64; BANDS];
        for _ in 0..64 {
            let samples: Vec<f32> = (0..WINDOW)
                .map(|_| noise.between(-0.1, 0.1) as f32)
                .collect();
            spectrum.push_mono(&samples);
            let bands = spectrum.bands(rate);
            for (sum, db) in summed.iter_mut().zip(bands) {
                *sum += 10f64.powf(f64::from(db) / 10.0);
            }
        }
        let width = |index: usize| {
            let (low, high) = edges(index, BANDS, (LOW_HZ, HIGH_HZ));
            f64::from(high - low)
        };
        let (narrow, wide) = (band_of(40.0), band_of(4_000.0));
        let measured = 10.0 * (summed[wide] / summed[narrow]).log10();
        let wanted = 10.0 * (width(wide) / width(narrow)).log10();
        assert!(
            (measured - wanted).abs() < 2.0,
            "{measured} dB vs {wanted} dB"
        );
    }

    /// Oracle: two sines of one amplitude in one wide band carry twice the
    /// power of one, 3 dB more, which the band reads.
    #[test]
    fn bands_sum_power() {
        let rate = 48_000;
        let (one, two) = (10_000.0, 10_200.0);
        let band = |samples: &[u8]| {
            let mut spectrum = Spectrum::new();
            spectrum.push(samples, 2);
            let bands = spectrum.bands(rate);
            let index = (0..BANDS)
                .find(|&index| {
                    let (low, high) = edges(index, BANDS, (LOW_HZ, HIGH_HZ));
                    (low..high).contains(&one) && (low..high).contains(&two)
                })
                .expect("one band holding both");
            bands[index]
        };
        let single = sine(one, 0.25, rate, 0.2);
        let pair: Vec<u8> = single
            .as_chunks::<4>()
            .0
            .iter()
            .zip(sine(two, 0.25, rate, 0.2).as_chunks::<4>().0)
            .flat_map(|(a, b)| (f32::from_le_bytes(*a) + f32::from_le_bytes(*b)).to_le_bytes())
            .collect();
        let added = band(&pair) - band(&single);
        assert!((added - 3.0).abs() < 0.5, "{added} dB");
    }

    /// The band that holds `hz`.
    fn band_of(hz: f32) -> usize {
        (0..BANDS)
            .find(|&index| {
                let (low, high) = edges(index, BANDS, (LOW_HZ, HIGH_HZ));
                (low..high).contains(&hz)
            })
            .expect("a frequency in range")
    }

    /// Oracle: a sine of amplitude A reads 20·log10(A) dBFS under a Hann
    /// window normalized by its sum: a band wider than the window's lobe
    /// holds all its power, and the bands an octave or more away read some
    /// 40 dB under it.
    #[test]
    fn sine_lands_in_its_band() {
        for (rate, hz) in [(48_000, 1_000.0), (48_000, 6_000.0)] {
            let mut spectrum = Spectrum::new();
            spectrum.push(&sine(hz, 0.5, rate, 0.2), 2);
            let bands = spectrum.bands(rate);
            let at = band_of(hz);
            assert!(
                (bands[at] - dbfs(0.5)).abs() < 1.5,
                "{hz} Hz at {rate}: {bands:?}"
            );
            for (index, db) in bands.iter().enumerate() {
                if index.abs_diff(at) >= 10 {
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
        assert_eq!(bands, [FLOOR_DB; BANDS]);
    }

    /// Every band reads a bin at the rates PipeWire runs at, so none stays
    /// empty while the bands around it move.
    #[test]
    fn every_band_has_a_bin() {
        for rate in [44_100, 48_000, 96_000] {
            for (index, (low, high)) in spans(rate).iter().enumerate() {
                assert!(high > low, "band {index} at {rate}: {low}..{high}");
            }
        }
    }

    /// A buffer that ends mid-frame is read up to its last whole frame.
    #[test]
    fn partial_frame_is_skipped() {
        let mut spectrum = Spectrum::new();
        let mut bytes = sine(1_000.0, 0.5, 48_000, 0.1);
        bytes.extend_from_slice(&[0xFF; 6]);
        spectrum.push(&bytes, 2);
        let bands = spectrum.bands(48_000);
        assert!(bands.iter().all(|db| db.is_finite()), "{bands:?}");
    }
}
