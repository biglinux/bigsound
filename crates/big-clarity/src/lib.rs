//! BigClarity: presence and air, with a treble exciter.
//!
//! What listeners hear as clarity is mostly level where the ear is keen:
//! the mix raises a bell at 3 kHz (presence) up to [`PRESENCE_DB`] and the
//! treble from 10 kHz (air) up to [`AIR_DB`], both as parallel bands added
//! to the signal, and already [`MIX_FLOOR`] of both at the smallest mix
//! above 0. A stereo-linked sibilance detector takes them back while
//! the 5 to 9 kHz band leads the sound, an "s", so the boost never sharpens
//! one; it only undoes what it added.
//!
//! Adds "air" and "presence" by synthesizing the 2nd harmonic of the
//! high-mid band, as classic exciters do. The band above `target_freq` is
//! low-passed at a quarter of the sample rate, so the 2nd harmonic of what
//! passes stays below Nyquist; content above that cutoff is attenuated, not
//! removed, and its folded harmonic is reduced as much. The band is
//! normalized by its peak envelope, `u = band / env`, and the Chebyshev
//! polynomial `T2(u) = 2u² - 1` turns a full-scale sine `u = cos(θ)` into
//! `cos(2θ)`: `env * T2(u)` is a clean octave whose level follows the band
//! level. A high-pass at `target_freq` removes the slow envelope term before
//! the mix.

use big_bass::biquad::{BiquadCoeffs, Biquads, INPUT_LIMIT, finite_clamp, flush_denormal};
use big_bass::control::Control;

/// [`ClarityParams::target_freq`] in Hz.
pub const TARGET_FREQ: Control = Control::new(1500.0, 8000.0, 4000.0);
/// [`ClarityParams::drive`].
pub const DRIVE: Control = Control::new(0.0, 1.0, 0.3);
/// [`ClarityParams::mix`].
pub const MIX: Control = Control::new(0.0, 1.0, 0.2);
use big_bass::PeakHold;
use big_bass::smooth::{Smoothed, SmoothedFreq, one_pole_coef};

/// The band is low-passed at a quarter of the sample rate, capped here.
const BAND_LP_MAX_HZ: f32 = 12000.0;

/// The envelope holds a peak for 20 ms, longer than the repeat of the
/// sampled waveform of steady treble, so the envelope stays flat and adds no
/// sidebands to the harmonic.
const ENVELOPE_HOLD_MS: f32 = 20.0;
const ENVELOPE_RELEASE_MS: f32 = 100.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClarityParams {
    /// Lower edge of the band that gets excited (Hz).
    pub target_freq: f32,
    /// Level of the 2nd harmonic relative to the band.
    pub drive: f32,
    /// Mix amount of synthesized harmonics into the dry signal. Subtle
    /// defaults; too much sounds harsh.
    pub mix: f32,
    /// Pass-through.
    pub bypass: bool,
}

impl ClarityParams {
    fn sanitized(mut self) -> Self {
        self.target_freq = TARGET_FREQ.sanitize(self.target_freq);
        self.drive = DRIVE.sanitize(self.drive);
        self.mix = MIX.sanitize(self.mix);
        self
    }
}

impl Default for ClarityParams {
    fn default() -> Self {
        Self {
            target_freq: TARGET_FREQ.default as f32,
            drive: DRIVE.default as f32,
            mix: MIX.default as f32,
            bypass: false,
        }
    }
}

/// The most the presence bell and the air shelf raise, at full mix, in dB.
pub const PRESENCE_DB: f32 = 6.0;
pub const AIR_DB: f32 = 8.0;
/// The share of the full raise the smallest mix above 0 already gives, so
/// the first step a person picks is heard; the mix spans the rest.
pub const MIX_FLOOR: f32 = 0.4;
const PRESENCE_HZ: f32 = 3000.0;
const PRESENCE_Q: f32 = 1.0;
const AIR_HZ: f32 = 10000.0;
/// The sibilance band and the share of the whole sound's power past which
/// it leads: a held "s".
const SIBILANCE_HZ: f32 = 6500.0;
const SIBILANCE_Q: f32 = 1.0;
const SIBILANCE_SHARE: f32 = 0.25;
/// The detector's power follows a rise in 5 ms and a fall in 120 ms.
const DETECTOR_ATTACK_MS: f32 = 5.0;
const DETECTOR_RELEASE_MS: f32 = 120.0;

/// Every channel's filters and envelope, one lane per channel.
#[derive(Debug)]
struct ClarityChannels<const N: usize> {
    band_hp: [Biquads<N>; 2],
    band_lp: [Biquads<N>; 2],
    envelope: [PeakHold; N],
    harmonic_hp: [Biquads<N>; 2],
    presence: Biquads<N>,
    air: Biquads<N>,
    sibilance: Biquads<N>,
    /// The power of the sibilance band and of the whole sound, over every
    /// lane, and their coefficients.
    sibilant_power: f32,
    whole_power: f32,
    attack: f32,
    release: f32,
}

/// The presence and air the mix asks, as the gains of their added bands.
#[derive(Clone, Copy)]
struct Shine {
    exciter: f32,
    presence: f32,
    air: f32,
}

impl<const N: usize> ClarityChannels<N> {
    fn new(sample_rate: f32) -> Self {
        let lp =
            BiquadCoeffs::lowpass(sample_rate, (sample_rate * 0.25).min(BAND_LP_MAX_HZ), 0.707);
        let air = AIR_HZ.min(sample_rate * 0.45);
        Self {
            band_hp: [Biquads::default(); 2],
            band_lp: [Biquads::new(lp); 2],
            envelope: [PeakHold::new(sample_rate, ENVELOPE_HOLD_MS, ENVELOPE_RELEASE_MS); N],
            harmonic_hp: [Biquads::default(); 2],
            presence: Biquads::new(BiquadCoeffs::bandpass(sample_rate, PRESENCE_HZ, PRESENCE_Q)),
            air: Biquads::new(BiquadCoeffs::highpass(sample_rate, air, 0.707)),
            sibilance: Biquads::new(BiquadCoeffs::bandpass(
                sample_rate,
                SIBILANCE_HZ.min(sample_rate * 0.4),
                SIBILANCE_Q,
            )),
            sibilant_power: 0.0,
            whole_power: 0.0,
            attack: one_pole_coef(sample_rate, DETECTOR_ATTACK_MS),
            release: one_pole_coef(sample_rate, DETECTOR_RELEASE_MS),
        }
    }

    fn reset(&mut self) {
        for f in self
            .band_hp
            .iter_mut()
            .chain(&mut self.band_lp)
            .chain(&mut self.harmonic_hp)
        {
            f.reset();
        }
        for envelope in &mut self.envelope {
            envelope.reset();
        }
        for f in [&mut self.presence, &mut self.air, &mut self.sibilance] {
            f.reset();
        }
        self.sibilant_power = 0.0;
        self.whole_power = 0.0;
    }

    fn set_target(&mut self, sample_rate: f32, target: f32) {
        let hp = BiquadCoeffs::highpass(sample_rate, target, 0.707);
        for f in self.band_hp.iter_mut().chain(&mut self.harmonic_hp) {
            f.set_coeffs(hp);
        }
    }

    #[inline]
    fn process(&mut self, input: [f32; N], shine: Shine) -> [f32; N] {
        let mut band = input;
        for f in self.band_hp.iter_mut().chain(&mut self.band_lp) {
            band = f.process(band);
        }
        let mut harmonic = [0.0; N];
        for lane in 0..N {
            let env = self.envelope[lane].process(band[lane]);
            harmonic[lane] = if env > 0.0 {
                let u = band[lane] / env;
                env * (2.0 * u * u - 1.0)
            } else {
                0.0
            };
        }
        for f in &mut self.harmonic_hp {
            harmonic = f.process(harmonic);
        }
        let presence = self.presence.process(input);
        let air = self.air.process(input);
        let sibilant = self.sibilance.process(input);
        let follow = |power: f32, now: f32, (attack, release): (f32, f32)| {
            let coef = if now > power { attack } else { release };
            flush_denormal(now + coef * (power - now))
        };
        let coefs = (self.attack, self.release);
        let sum = |x: [f32; N]| x.iter().map(|v| v * v).sum::<f32>();
        self.sibilant_power = follow(self.sibilant_power, sum(sibilant), coefs);
        self.whole_power = follow(self.whole_power, sum(input), coefs);
        // Only undo: while the "s" leads, the added bands give way.
        let lead = SIBILANCE_SHARE * self.whole_power;
        let guard = if self.sibilant_power > lead {
            lead / self.sibilant_power
        } else {
            1.0
        };
        let mut out = [0.0; N];
        for lane in 0..N {
            let added = shine.exciter * harmonic[lane]
                + shine.presence * presence[lane]
                + shine.air * air[lane];
            out[lane] = input[lane] + guard * added;
        }
        out
    }
}

/// BigClarity on `N` channels with the same controls.
#[derive(Debug)]
pub struct ClarityProcessor<const N: usize> {
    channels: ClarityChannels<N>,
    sample_rate: f32,
    bypass: bool,
    target_freq: SmoothedFreq,
    gain: Smoothed,
    presence: Smoothed,
    air: Smoothed,
}

impl<const N: usize> ClarityProcessor<N> {
    /// # Panics
    ///
    /// When `sample_rate` is not finite or lies outside 8 kHz to 768 kHz.
    pub fn new(sample_rate: f32, params: ClarityParams) -> Self {
        assert!(
            sample_rate.is_finite() && (8000.0..=768000.0).contains(&sample_rate),
            "unsupported sample rate"
        );
        let mut s = Self {
            channels: ClarityChannels::new(sample_rate),
            sample_rate,
            bypass: false,
            target_freq: SmoothedFreq::new(sample_rate, 3500.0),
            gain: Smoothed::new(sample_rate, 0.0),
            presence: Smoothed::new(sample_rate, 0.0),
            air: Smoothed::new(sample_rate, 0.0),
        };
        s.set_params(params);
        s.reset();
        s
    }

    /// Controls ramp to the new values over ~20 ms.
    pub fn set_params(&mut self, params: ClarityParams) {
        let p = params.sanitized();
        self.bypass = p.bypass;
        self.target_freq.set(p.target_freq);
        let amount = if p.mix > 0.0 {
            MIX_FLOOR + (1.0 - MIX_FLOOR) * p.mix
        } else {
            0.0
        };
        self.gain.set(amount * p.drive);
        // The bandpass peaks at its Q: the bell's gain over it.
        let raise = |db: f32| 10.0_f32.powf(amount * db / 20.0) - 1.0;
        self.presence.set(raise(PRESENCE_DB) / PRESENCE_Q);
        self.air.set(raise(AIR_DB));
    }

    /// Clears the audio state and lands every control on its target.
    pub fn reset(&mut self) {
        self.gain.snap();
        self.presence.snap();
        self.air.snap();
        let target = self.target_freq.snap();
        self.channels.reset();
        self.channels.set_target(self.sample_rate, target);
    }

    #[inline]
    pub fn process_frame(&mut self, frame: &mut [f32; N]) {
        for sample in frame.iter_mut() {
            *sample = finite_clamp(*sample, 0.0, -INPUT_LIMIT, INPUT_LIMIT);
        }
        if self.bypass {
            return;
        }
        if let Some(target) = self.target_freq.tick() {
            self.channels.set_target(self.sample_rate, target);
        }
        let shine = Shine {
            exciter: self.gain.tick(),
            presence: self.presence.tick(),
            air: self.air.tick(),
        };
        *frame = self.channels.process(*frame, shine);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f32 = 48000.0;

    fn sine(freq: f32, n: usize, sr: f32) -> Vec<f32> {
        (0..n)
            .map(|i| (2.0 * std::f32::consts::PI * freq * i as f32 / sr).sin() * 0.5)
            .collect()
    }

    fn process_mono(p: &mut ClarityProcessor<1>, input: &[f32]) -> Vec<f32> {
        input
            .iter()
            .map(|&x| {
                let mut frame = [x];
                p.process_frame(&mut frame);
                frame[0]
            })
            .collect()
    }

    #[test]
    fn bypass_passes_input_through() {
        let mut p = ClarityProcessor::<1>::new(
            SR,
            ClarityParams {
                bypass: true,
                ..Default::default()
            },
        );
        let input = sine(440.0, 512, SR);
        let output = process_mono(&mut p, &input);
        assert_eq!(input, output);
    }

    #[test]
    fn zero_mix_is_identity() {
        let mut p = ClarityProcessor::<1>::new(
            SR,
            ClarityParams {
                mix: 0.0,
                ..Default::default()
            },
        );
        // The octave enters scaled by mix times drive: zero adds nothing.
        let input = sine(2000.0, 4096, SR);
        assert_eq!(process_mono(&mut p, &input), input);
    }

    #[test]
    fn silence_stays_exactly_silent() {
        let mut p = ClarityProcessor::<1>::new(SR, ClarityParams::default());
        let output = process_mono(&mut p, &vec![0.0; 4096]);
        assert!(output.iter().all(|&x| x == 0.0));
    }

    #[test]
    fn reset_matches_fresh_processor() {
        let params = ClarityParams {
            target_freq: 6000.0,
            drive: 1.0,
            mix: 0.8,
            bypass: false,
        };
        let mut used = ClarityProcessor::<1>::new(SR, ClarityParams::default());
        let _ = process_mono(&mut used, &sine(5000.0, 4800, SR));
        // Mid-ramp toward new controls when the reset comes.
        used.set_params(params);
        let _ = process_mono(&mut used, &sine(5000.0, 100, SR));
        used.reset();
        let mut fresh = ClarityProcessor::<1>::new(SR, params);
        let probe = sine(7000.0, 4800, SR);
        assert_eq!(
            process_mono(&mut used, &probe),
            process_mono(&mut fresh, &probe)
        );
    }

    #[test]
    fn channels_keep_separate_state() {
        let mut stereo = ClarityProcessor::<2>::new(SR, ClarityParams::default());
        let mut mono = ClarityProcessor::<1>::new(SR, ClarityParams::default());
        for x in sine(5000.0, 4800, SR) {
            let mut frame = [x, 0.0];
            stereo.process_frame(&mut frame);
            assert_eq!(frame, [process_mono(&mut mono, &[x])[0], 0.0]);
        }
    }

    /// Gain in dB at `freq` of a sine at -20 dBFS through Clarity at
    /// `mix`, the exciter off, measured over its last second.
    fn tone_gain(mix: f32, freq: f32) -> f32 {
        let mut p = ClarityProcessor::<1>::new(
            SR,
            ClarityParams {
                mix,
                drive: 0.0,
                ..ClarityParams::default()
            },
        );
        let n = 2 * SR as usize;
        let input: Vec<f32> = (0..n)
            .map(|i| 0.1 * (std::f32::consts::TAU * freq * i as f32 / SR).sin())
            .collect();
        let output = process_mono(&mut p, &input);
        let at = |x: &[f32]| {
            let (mut re, mut im) = (0.0_f64, 0.0_f64);
            for (i, v) in x.iter().enumerate() {
                let w = std::f64::consts::TAU * f64::from(freq) * i as f64 / f64::from(SR);
                re += f64::from(*v) * w.cos();
                im += f64::from(*v) * w.sin();
            }
            re.hypot(im)
        };
        let tail = SR as usize..n;
        (20.0 * (at(&output[tail.clone()]) / at(&input[tail])).log10()) as f32
    }

    /// Oracle: the specification, presence up to +6 dB at 3 kHz and air up
    /// to +8 dB high in the treble at full mix, nothing at 500 Hz, and
    /// nothing at all with the mix at 0. The air band's skirt, opposite in
    /// phase at 3 kHz, takes about 0.4 dB of the presence back.
    #[test]
    fn presence_and_air_raise_their_bands() {
        assert!((tone_gain(1.0, 3000.0) - PRESENCE_DB).abs() < 0.6);
        assert!((tone_gain(1.0, 16000.0) - AIR_DB).abs() < 0.8);
        assert!(tone_gain(1.0, 500.0).abs() < 0.4);
        assert_eq!(tone_gain(0.0, 3000.0), 0.0);
    }

    /// Oracle: the specification, the smallest mix a person can pick
    /// already raises the presence by [`MIX_FLOOR`] of [`PRESENCE_DB`].
    #[test]
    fn smallest_mix_is_heard() {
        assert!((tone_gain(0.01, 3000.0) - MIX_FLOOR * PRESENCE_DB).abs() < 0.4);
    }

    /// What Clarity adds at 7 kHz, at full mix and the exciter off, to a
    /// 7 kHz sine at -20 dBFS over `bed`, a 200 Hz sine of that amplitude,
    /// measured over the last second.
    fn added_at_7k(bed: f32) -> f64 {
        let mut p = ClarityProcessor::<1>::new(
            SR,
            ClarityParams {
                mix: 1.0,
                drive: 0.0,
                ..ClarityParams::default()
            },
        );
        let n = 2 * SR as usize;
        let sine = |freq: f32, i: usize| (std::f32::consts::TAU * freq * i as f32 / SR).sin();
        let input: Vec<f32> = (0..n)
            .map(|i| 0.1 * sine(7000.0, i) + bed * sine(200.0, i))
            .collect();
        let output = process_mono(&mut p, &input);
        let (mut re, mut im) = (0.0_f64, 0.0_f64);
        for i in SR as usize..n {
            let added = f64::from(output[i] - input[i]);
            let w = std::f64::consts::TAU * 7000.0 * i as f64 / f64::from(SR);
            re += added * w.cos();
            im += added * w.sin();
        }
        re.hypot(im)
    }

    /// An "s" alone, the sibilance band leading, keeps under 40 % of the
    /// treble the mix adds to the same "s" under a loud bed, which leaves
    /// the band under [`SIBILANCE_SHARE`] of the power.
    #[test]
    fn sibilance_takes_the_boost_back() {
        let (alone, bedded) = (added_at_7k(0.0), added_at_7k(0.5));
        assert!(alone < 0.4 * bedded, "{alone} of {bedded}");
    }
}
