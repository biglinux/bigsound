//! BigBass: psychoacoustic bass enhancement.
//!
//! Restores the *perceived* low-frequency content of small speakers by
//! synthesizing harmonics in a band the speaker can reproduce; the brain
//! reconstructs the missing fundamental from the harmonic series
//! (Aarts/Larsen "phantom bass" / "missing fundamental" effect).
//!
//! The band below `target_freq` is normalized by its own peak envelope,
//! `u = band / env`, so `|u| <= 1`. Chebyshev polynomials map a full-scale
//! sine `u = cos(θ)` to `T_n(u) = cos(nθ)`: `env * Σ a_n T_n(u)` is a set of
//! clean 2nd, 3rd and 4th harmonics whose level follows the band level, with
//! no intermodulation from a saturator and no fundamental of its own.
//!
//! This crate also holds the DSP primitives every BigSound module builds on:
//! [`biquad`] (RBJ filters, the input clamp and denormal flush), [`smooth`]
//! (control ramps), [`PeakHold`] (the peak envelope) and [`control`] (the
//! range and default of a control).

pub mod biquad;
pub mod control;
pub mod smooth;

use biquad::{BiquadCoeffs, Biquads, WideBiquads, WideCoeffs};
use smooth::{Smoothed, SmoothedFreq, one_pole_coef};

/// Chebyshev weights of the 2nd, 3rd and 4th harmonics.
const A2: f32 = 0.57;
const A3: f32 = 0.29;
const A4: f32 = 0.14;

/// Drive (0..=1) scales the harmonic level linearly from 1× to 10×.
const DRIVE_MIN: f32 = 1.0;
const DRIVE_MAX: f32 = 10.0;

/// Harmonic gain at drive 0 and mix 1. Set so the BigSound profile (drive
/// 0.45, mix 0.35) puts the harmonics 22 dB under a bass line at the band
/// center, and drive and mix at their top 14 dB under it.
const HARMONIC_GAIN: f32 = 0.17;

/// The bass the boost raises: low-passed at the corner of the Harman
/// target's bass shelf and high-passed under what a speaker plays, so the
/// boost spends no headroom on subsonic content.
const BOOST_CORNER_HZ: f32 = 105.0;
const SUBSONIC_HZ: f32 = 25.0;
/// The boosted bass alone stays under this peak, 1 dB under full scale:
/// past it the boost gives way instead of leaving the limiter to pump.
const BOOST_HEADROOM: f32 = 0.891;
/// The bass peak the boost reads holds for 33 ms, a cycle at 30 Hz, and
/// the boost gives way in 5 ms and comes back in 200 ms.
const BOOST_HOLD_MS: f32 = 33.0;
const BOOST_RELEASE_MS: f32 = 50.0;
const BOOST_ATTACK_MS: f32 = 5.0;
const BOOST_RETURN_MS: f32 = 200.0;

/// Band whose harmonics are synthesized, centered below `target_freq` on the
/// bass the speaker is rolling off.
const SIDECHAIN_BAND_RATIO: f32 = 0.75;
const SIDECHAIN_BAND_Q: f32 = 0.7;

/// The harmonics are high-passed at `target_freq` (4th order, removing the
/// band itself and the DC of the even polynomials) and low-passed here,
/// above the 4th harmonic of the band center.
const HARMONICS_LP_RATIO: f32 = 4.5;

/// The envelope holds a peak for 25 ms, a half cycle at 20 Hz, so steady
/// bass sees a constant envelope and `u` stays a clean sine.
const ENVELOPE_HOLD_MS: f32 = 25.0;
const ENVELOPE_RELEASE_MS: f32 = 80.0;

/// Below -60 dBFS of band level the harmonics fade out over ~20 ms, so the
/// noise floor is not turned into harmonics.
const GATE_THRESHOLD: f32 = 1.0e-3;
const GATE_MS: f32 = 20.0;

use crate::biquad::{INPUT_LIMIT, finite_clamp, flush_denormal};
use crate::control::Control;

/// The sample rates [`BassEnhancer::new`] takes, in Hz.
pub const SAMPLE_RATES: std::ops::RangeInclusive<f32> = 8000.0..=768_000.0;
/// [`BassEnhancerParams::target_freq`] in Hz.
pub const TARGET_FREQ: Control = Control::new(40.0, 300.0, 90.0);
/// [`BassEnhancerParams::drive`].
pub const DRIVE: Control = Control::new(0.0, 1.0, 0.45);
/// [`BassEnhancerParams::mix`].
pub const MIX: Control = Control::new(0.0, 1.0, 0.35);
/// [`BassEnhancerParams::cut_dry_lows`]: off.
pub const CUT_DRY_LOWS: Control = Control::new(0.0, 1.0, 0.0);
/// [`BassEnhancerParams::loudness_db`] in dB.
pub const LOUDNESS_DB: Control = Control::new(-12.0, 12.0, 0.0);
/// [`BassEnhancerParams::boost_db`] in dB.
pub const BOOST_DB: Control = Control::new(0.0, 12.0, 8.0);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BassEnhancerParams {
    /// Lower edge of the band the speaker fails to reproduce (Hz).
    /// Typical: 80 Hz (large speaker) .. 180 Hz (laptop / phone).
    pub target_freq: f32,
    /// Harmonic level, scaled 1× to 10× over 0..=1.
    pub drive: f32,
    /// How much bass: the share of [`Self::boost_db`] the bass gets and the
    /// mix of the synthesized harmonics into the dry signal. 0..=1
    pub mix: f32,
    /// The bass boost at full mix, in dB: a low shelf at 105 Hz that gives
    /// way whenever the boosted bass would pass 1 dB under full scale.
    pub boost_db: f32,
    /// High-pass the dry signal at `target_freq` so cone excursion isn't
    /// wasted on un-reproducible content. Treated as a soft boolean: any
    /// value `> 0.5` enables the high-pass. The field is `f32` rather
    /// than `bool` to keep the public API uniform with the rest of the
    /// parameter set (every other field is a continuous control), which
    /// matters for the JSON profile schema and the LADSPA bridge; both
    /// wire all controls through the same `f32` path.
    pub cut_dry_lows: f32,
    /// Broadband make-up gain in dB applied after the harmonic mix: the
    /// "FxSound-on" feel where flipping the effect on makes everything
    /// noticeably louder. Range -12..=+12 dB. 0 = unity. Peaks above
    /// 0 dBFS pass on in float; BigLoud at the end of the chain limits them.
    pub loudness_db: f32,
    /// Pass-through.
    pub bypass: bool,
}

impl BassEnhancerParams {
    fn sanitized(mut self) -> Self {
        self.target_freq = TARGET_FREQ.sanitize(self.target_freq);
        self.drive = DRIVE.sanitize(self.drive);
        self.mix = MIX.sanitize(self.mix);
        self.boost_db = BOOST_DB.sanitize(self.boost_db);
        self.cut_dry_lows = CUT_DRY_LOWS.sanitize(self.cut_dry_lows);
        self.loudness_db = LOUDNESS_DB.sanitize(self.loudness_db);
        self
    }
}

impl Default for BassEnhancerParams {
    fn default() -> Self {
        Self {
            target_freq: TARGET_FREQ.default as f32,
            drive: DRIVE.default as f32,
            mix: MIX.default as f32,
            boost_db: BOOST_DB.default as f32,
            cut_dry_lows: CUT_DRY_LOWS.default as f32,
            loudness_db: LOUDNESS_DB.default as f32,
            bypass: false,
        }
    }
}

/// Peak envelope with instant attack: a new peak is held for `hold`
/// samples, then the envelope releases exponentially. Never below `|x|`.
#[derive(Clone, Copy, Debug)]
pub struct PeakHold {
    hold: u32,
    countdown: u32,
    release_coef: f32,
    env: f32,
}

impl PeakHold {
    pub fn new(sample_rate: f32, hold_ms: f32, release_ms: f32) -> Self {
        Self {
            hold: (hold_ms * 0.001 * sample_rate) as u32,
            countdown: 0,
            release_coef: one_pole_coef(sample_rate, release_ms),
            env: 0.0,
        }
    }

    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        let abs = x.abs();
        if abs >= self.env {
            self.env = abs;
            self.countdown = self.hold;
        } else if self.countdown > 0 {
            self.countdown -= 1;
        } else {
            self.env = flush_denormal(self.env * self.release_coef).max(abs);
        }
        self.env
    }

    pub fn reset(&mut self) {
        self.env = 0.0;
        self.countdown = 0;
    }
}

/// Smoothed per-sample values shared by every channel.
#[derive(Clone, Copy)]
struct Controls {
    harmonic_gain: f32,
    /// The boost asked, as a linear gain of the bass.
    boost: f32,
    cut_dry_lows: f32,
    makeup_gain: f32,
}

/// Every channel's filters and envelopes, one lane per channel.
#[derive(Debug)]
struct BassEnhancerChannels<const N: usize> {
    sidechain_bp: [Biquads<N>; 2],
    harmonics_hp: [Biquads<N>; 2],
    harmonics_lp: Biquads<N>,
    dry_hp: [Biquads<N>; 2],
    envelope: [PeakHold; N],
    gate: [f32; N],
    gate_coef: f32,
    /// The bass the boost raises, its peak over every lane, and the boost
    /// it plays now, a linear gain.
    boost_band: [Biquads<N>; 2],
    boost_peak: PeakHold,
    boost_now: f32,
    boost_attack: f32,
    boost_return: f32,
    /// The low shelf that raises the bass, at the gain `shelf_gain` holds,
    /// and the high-pass that keeps its lift above what a speaker plays.
    shelf: WideBiquads<N>,
    shelf_lift_hp: Biquads<N>,
    shelf_gain: f32,
    /// The shelf lifts nothing and its filters hold nothing: it does not run.
    shelf_idle: bool,
    sample_rate: f32,
}

impl<const N: usize> BassEnhancerChannels<N> {
    fn new(sample_rate: f32) -> Self {
        Self {
            sidechain_bp: [Biquads::default(); 2],
            harmonics_hp: [Biquads::default(); 2],
            harmonics_lp: Biquads::default(),
            dry_hp: [Biquads::default(); 2],
            envelope: [PeakHold::new(sample_rate, ENVELOPE_HOLD_MS, ENVELOPE_RELEASE_MS); N],
            gate: [0.0; N],
            gate_coef: one_pole_coef(sample_rate, GATE_MS),
            boost_band: [
                Biquads::new(BiquadCoeffs::lowpass(sample_rate, BOOST_CORNER_HZ, 0.707)),
                Biquads::new(BiquadCoeffs::highpass(sample_rate, SUBSONIC_HZ, 0.707)),
            ],
            boost_peak: PeakHold::new(sample_rate, BOOST_HOLD_MS, BOOST_RELEASE_MS),
            boost_now: 1.0,
            boost_attack: one_pole_coef(sample_rate, BOOST_ATTACK_MS),
            boost_return: one_pole_coef(sample_rate, BOOST_RETURN_MS),
            shelf: WideBiquads::new(WideCoeffs::PASSTHROUGH),
            shelf_lift_hp: Biquads::new(BiquadCoeffs::highpass(sample_rate, SUBSONIC_HZ, 0.707)),
            shelf_gain: 1.0,
            shelf_idle: true,
            sample_rate,
        }
    }

    fn reset(&mut self) {
        for f in self
            .sidechain_bp
            .iter_mut()
            .chain(&mut self.harmonics_hp)
            .chain(&mut self.dry_hp)
        {
            f.reset();
        }
        self.harmonics_lp.reset();
        for envelope in &mut self.envelope {
            envelope.reset();
        }
        self.gate = [0.0; N];
        for f in &mut self.boost_band {
            f.reset();
        }
        self.boost_peak.reset();
        self.boost_now = 1.0;
        self.shelf = WideBiquads::new(WideCoeffs::PASSTHROUGH);
        self.shelf_lift_hp.reset();
        self.shelf_gain = 1.0;
        self.shelf_idle = true;
    }

    fn set_target(&mut self, sample_rate: f32, target: f32) {
        let sc_coeffs =
            BiquadCoeffs::bandpass(sample_rate, target * SIDECHAIN_BAND_RATIO, SIDECHAIN_BAND_Q);
        for f in &mut self.sidechain_bp {
            f.set_coeffs(sc_coeffs);
        }

        // The same cascade of two Butterworth sections high-passes the
        // harmonics and the dry signal.
        let hp = BiquadCoeffs::highpass(sample_rate, target, 0.707);
        for f in self.harmonics_hp.iter_mut().chain(&mut self.dry_hp) {
            f.set_coeffs(hp);
        }
        self.harmonics_lp.set_coeffs(BiquadCoeffs::lowpass(
            sample_rate,
            target * HARMONICS_LP_RATIO,
            0.707,
        ));
    }

    #[inline]
    fn process(&mut self, input: [f32; N], controls: Controls) -> [f32; N] {
        let mut band = input;
        for f in &mut self.sidechain_bp {
            band = f.process(band);
        }

        let mut harm = [0.0; N];
        for lane in 0..N {
            let env = self.envelope[lane].process(band[lane]);
            let open = if env > GATE_THRESHOLD { 1.0 } else { 0.0 };
            self.gate[lane] = flush_denormal(open + self.gate_coef * (self.gate[lane] - open));

            let harmonics = if env > 0.0 {
                let u = band[lane] / env;
                let u2 = u * u;
                let t2 = 2.0 * u2 - 1.0;
                let t3 = u * (4.0 * u2 - 3.0);
                let t4 = 8.0 * u2 * (u2 - 1.0) + 1.0;
                env * (A2 * t2 + A3 * t3 + A4 * t4)
            } else {
                0.0
            };
            harm[lane] = harmonics * self.gate[lane];
        }
        for f in &mut self.harmonics_hp {
            harm = f.process(harm);
        }
        harm = self.harmonics_lp.process(harm);

        // The dry high-pass always runs, so toggling it crossfades.
        let mut cut = input;
        for f in &mut self.dry_hp {
            cut = f.process(cut);
        }
        let mut dry = input;
        for lane in 0..N {
            dry[lane] += controls.cut_dry_lows * (cut[lane] - input[lane]);
        }
        // The boost raises the bass by what is asked, as much as the bass
        // alone stays under the headroom: a low shelf on what the dry cut
        // left, so the cut keeps what the speaker cannot play out. A shelf
        // added in parallel as `x + (g - 1) * lowpass(x)` dips 1 to 2 dB
        // between 200 and 300 Hz, where the low-pass turns against `x`.
        let mut bass = dry;
        for f in &mut self.boost_band {
            bass = f.process(bass);
        }
        let loudest = bass.iter().fold(0.0_f32, |most, x| most.max(x.abs()));
        let peak = self.boost_peak.process(loudest);
        let room = if peak > 0.0 {
            BOOST_HEADROOM / peak
        } else {
            f32::MAX
        };
        let wanted = controls.boost.min(room.max(1.0));
        let coef = if wanted < self.boost_now {
            self.boost_attack
        } else {
            self.boost_return
        };
        // A ramp that float rounding stops short lands on what it aims at.
        let next = wanted + coef * (self.boost_now - wanted);
        self.boost_now = if next == self.boost_now || (next - wanted).abs() < 1e-6 {
            wanted
        } else {
            next
        };
        let lift = self.shelf_lift(dry);
        let mut out = [0.0; N];
        for lane in 0..N {
            let boosted = dry[lane] + lift[lane];
            out[lane] = (boosted + controls.harmonic_gain * harm[lane]) * controls.makeup_gain;
        }
        out
    }

    /// What the low shelf at `boost_now` adds to `dry`, high-passed so no
    /// headroom goes to subsonic content; nothing, and no filtering, once it
    /// rests at unity. Its coefficients follow the gain in steps under 0.05 dB.
    fn shelf_lift(&mut self, dry: [f32; N]) -> [f32; N] {
        if self.shelf_idle {
            if self.boost_now == 1.0 {
                return [0.0; N];
            }
            self.shelf_idle = false;
        }
        if (self.boost_now / self.shelf_gain - 1.0).abs() > 0.006 || self.boost_now == 1.0 {
            self.shelf_gain = self.boost_now;
            self.shelf.set_coeffs(WideCoeffs::low_shelf(
                self.sample_rate,
                BOOST_CORNER_HZ,
                0.707,
                20.0 * self.shelf_gain.log10(),
            ));
        }
        let shelved = self.shelf.process(dry.map(f64::from));
        let mut lift = [0.0; N];
        for lane in 0..N {
            lift[lane] = (shelved[lane] - f64::from(dry[lane])) as f32;
        }
        let lift = self.shelf_lift_hp.process(lift);
        // Back at unity, what the filters still hold dies out before they
        // rest, so the boost ends without a step.
        if self.shelf_gain == 1.0 && lift.iter().all(|v| v.abs() < 1e-7) {
            self.shelf = WideBiquads::new(WideCoeffs::PASSTHROUGH);
            self.shelf_lift_hp.reset();
            self.shelf_idle = true;
        }
        lift
    }
}

/// BigBass on `N` channels with the same controls.
#[derive(Debug)]
pub struct BassEnhancer<const N: usize> {
    channels: BassEnhancerChannels<N>,
    sample_rate: f32,
    bypass: bool,
    target_freq: SmoothedFreq,
    harmonic_gain: Smoothed,
    boost: Smoothed,
    cut_dry_lows: Smoothed,
    makeup_gain: Smoothed,
}

impl<const N: usize> BassEnhancer<N> {
    /// # Panics
    ///
    /// When `sample_rate` is not finite or lies outside 8 kHz to 768 kHz.
    pub fn new(sample_rate: f32, params: BassEnhancerParams) -> Self {
        assert!(
            SAMPLE_RATES.contains(&sample_rate),
            "unsupported sample rate"
        );
        let mut s = Self {
            channels: BassEnhancerChannels::new(sample_rate),
            sample_rate,
            bypass: false,
            target_freq: SmoothedFreq::new(sample_rate, 100.0),
            harmonic_gain: Smoothed::new(sample_rate, 0.0),
            boost: Smoothed::new(sample_rate, 1.0),
            cut_dry_lows: Smoothed::new(sample_rate, 0.0),
            makeup_gain: Smoothed::new(sample_rate, 1.0),
        };
        s.set_params(params);
        s.reset();
        s
    }

    /// Controls ramp to the new values over ~20 ms.
    pub fn set_params(&mut self, params: BassEnhancerParams) {
        let p = params.sanitized();
        self.bypass = p.bypass;
        self.target_freq.set(p.target_freq);
        let drive = DRIVE_MIN + p.drive * (DRIVE_MAX - DRIVE_MIN);
        self.harmonic_gain.set(p.mix * HARMONIC_GAIN * drive);
        self.boost.set(10.0_f32.powf(p.mix * p.boost_db / 20.0));
        self.cut_dry_lows
            .set(if p.cut_dry_lows > 0.5 { 1.0 } else { 0.0 });
        self.makeup_gain.set(10.0_f32.powf(p.loudness_db / 20.0));
    }

    /// Clears the audio state and lands every control on its target.
    pub fn reset(&mut self) {
        self.harmonic_gain.snap();
        self.boost.snap();
        self.cut_dry_lows.snap();
        self.makeup_gain.snap();
        let target = self.target_freq.snap();
        self.channels.reset();
        self.channels.set_target(self.sample_rate, target);
    }

    /// Process one frame (one sample per channel) in place.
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
        let controls = Controls {
            harmonic_gain: self.harmonic_gain.tick(),
            boost: self.boost.tick(),
            cut_dry_lows: self.cut_dry_lows.tick(),
            makeup_gain: self.makeup_gain.tick(),
        };
        *frame = self.channels.process(*frame, controls);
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

    fn process_mono(enh: &mut BassEnhancer<1>, input: &[f32]) -> Vec<f32> {
        input
            .iter()
            .map(|&x| {
                let mut frame = [x];
                enh.process_frame(&mut frame);
                frame[0]
            })
            .collect()
    }

    #[test]
    fn bypass_passes_input_through() {
        let mut enh = BassEnhancer::<1>::new(
            SR,
            BassEnhancerParams {
                bypass: true,
                ..Default::default()
            },
        );
        let input = sine(440.0, 512, SR);
        let output = process_mono(&mut enh, &input);
        assert_eq!(input, output);
    }

    /// Each lane of a stereo enhancer computes what a mono one does, bit
    /// for bit: the plugin runs both channels in one.
    #[test]
    fn lanes_match_mono() {
        let params = BassEnhancerParams {
            cut_dry_lows: 1.0,
            ..Default::default()
        };
        let (left, right) = (sine(70.0, 9600, SR), sine(123.0, 9600, SR));
        let mut stereo = BassEnhancer::<2>::new(SR, params);
        let (mut out_l, mut out_r) = (Vec::new(), Vec::new());
        for (&l, &r) in left.iter().zip(&right) {
            let mut frame = [l, r];
            stereo.process_frame(&mut frame);
            out_l.push(frame[0]);
            out_r.push(frame[1]);
        }
        assert_eq!(
            out_l,
            process_mono(&mut BassEnhancer::new(SR, params), &left)
        );
        assert_eq!(
            out_r,
            process_mono(&mut BassEnhancer::new(SR, params), &right)
        );
    }

    /// Guards: regression: with the dry cut on, the boost raises only the
    /// bass the cut left, so a fundamental under the cut stays out; the
    /// harmonics it makes are the same with the boost and without.
    #[test]
    fn boost_keeps_the_cut_bass_out() {
        let rms = |boost_db: f32| {
            let params = BassEnhancerParams {
                target_freq: 180.0,
                mix: 0.35,
                cut_dry_lows: 1.0,
                boost_db,
                ..Default::default()
            };
            let out = process_mono(&mut BassEnhancer::new(SR, params), &sine(50.0, 48_000, SR));
            let tail = &out[24_000..];
            (tail.iter().map(|x| x * x).sum::<f32>() / tail.len() as f32).sqrt()
        };
        let (cut, boosted) = (rms(0.0), rms(8.0));
        assert!(
            boosted < 1.5 * cut,
            "{boosted} with the boost, {cut} without"
        );
    }

    /// Oracle: the RBJ low shelf at 105 Hz, S = 1, at 6 dB, computed apart
    /// in float64 with the 25 Hz high-pass on its lift: +5.8 dB at 50 Hz,
    /// +0.9 at 200 Hz and +0.5 at 250 Hz.
    #[test]
    fn boost_is_a_shelf_without_a_dip() {
        let gain_db = |freq: f32| {
            let params = BassEnhancerParams {
                mix: 1.0,
                boost_db: 6.0,
                ..Default::default()
            };
            // Quiet enough that the boosted bass keeps its headroom.
            let input: Vec<f32> = sine(freq, 96_000, SR).iter().map(|x| 0.2 * x).collect();
            let out = process_mono(&mut BassEnhancer::new(SR, params), &input);
            let rms = |x: &[f32]| (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt();
            20.0 * (rms(&out[48_000..]) / rms(&input[48_000..])).log10()
        };
        for (freq, wanted) in [(50.0, 5.84), (200.0, 0.87), (250.0, 0.47), (600.0, 0.05)] {
            let got = gain_db(freq);
            assert!(
                (got - wanted).abs() < 0.35,
                "{freq} Hz: {got:.2} dB, {wanted} wanted"
            );
        }
    }

    /// Guards: regression: a boost taken back to 0 dB lands on unity and the
    /// shelf rests, however float rounding ends the ramp.
    #[test]
    fn boost_back_to_zero_rests() {
        let boosted = BassEnhancerParams {
            mix: 1.0,
            boost_db: 6.0,
            ..Default::default()
        };
        let mut enh = BassEnhancer::<1>::new(SR, boosted);
        let input: Vec<f32> = sine(60.0, 48_000, SR).iter().map(|x| 0.2 * x).collect();
        process_mono(&mut enh, &input);
        enh.set_params(BassEnhancerParams {
            boost_db: 0.0,
            ..boosted
        });
        process_mono(&mut enh, &vec![0.0; 10 * 48_000]);
        assert_eq!(enh.channels.boost_now, 1.0);
        assert!(enh.channels.shelf_idle, "the shelf still runs");
    }

    #[test]
    fn silence_stays_exactly_silent() {
        let mut enh = BassEnhancer::<1>::new(SR, BassEnhancerParams::default());
        let output = process_mono(&mut enh, &vec![0.0; 4096]);
        assert!(output.iter().all(|&x| x == 0.0));
    }

    #[test]
    fn reset_matches_fresh_enhancer() {
        let params = BassEnhancerParams {
            target_freq: 150.0,
            drive: 0.8,
            mix: 0.6,
            boost_db: 0.0,
            cut_dry_lows: 1.0,
            loudness_db: -3.0,
            bypass: false,
        };
        let mut used = BassEnhancer::<1>::new(SR, BassEnhancerParams::default());
        let _ = process_mono(&mut used, &sine(80.0, 4800, SR));
        // Mid-ramp toward new controls when the reset comes.
        used.set_params(params);
        let _ = process_mono(&mut used, &sine(80.0, 100, SR));
        used.reset();
        let mut fresh = BassEnhancer::<1>::new(SR, params);
        let probe = sine(110.0, 4800, SR);
        assert_eq!(
            process_mono(&mut used, &probe),
            process_mono(&mut fresh, &probe)
        );
    }
}
