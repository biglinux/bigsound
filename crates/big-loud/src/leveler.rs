//! Even volume: a slow gain that brings what plays toward a loudness target,
//! raising quiet passages and lowering loud ones, with no fixed makeup.
//!
//! Loudness is ITU-R BS.1770's: the K-weighted power of both channels in
//! 100 ms blocks, the short-term loudness over the last 3 s driving the gain
//! and the momentary loudness over 400 ms deciding when the sound is silent
//! and when it jumps too loud. The level is read ahead of the gain, so the
//! gain never chases itself. It rises slowly and falls faster, holds still
//! within a dead zone around the target, stops rising through silence and
//! while the limiter keeps taking more than [`LIMITED_DB`], and eases back
//! to unity after a long silence.

use big_bass::biquad::{WideBiquads, WideCoeffs};

/// Each block of the loudness meter, in seconds.
const BLOCK_S: f32 = 0.1;
/// Short-term loudness: the last 30 blocks.
const SHORT_TERM_BLOCKS: usize = 30;
/// Momentary loudness: the last 4 blocks.
const MOMENTARY_BLOCKS: usize = 4;
/// No gain change while the short-term loudness is this close to the target,
/// in LU: the music's own swells stay.
const DEAD_ZONE_LU: f32 = 1.5;
/// The most the gain raises and lowers, in dB.
pub(crate) const MOST_RAISE_DB: f32 = 10.0;
const MOST_LOWER_DB: f32 = 12.0;
/// How fast the gain moves, in dB per second: up slowly, so a quiet line of
/// dialogue comes up without breathing; down faster, and fastest when the
/// momentary loudness jumps [`JUMP_LU`] over the target.
const RAISE_DB_PER_S: f32 = 1.5;
const LOWER_DB_PER_S: f32 = 8.0;
const JUMP_DB_PER_S: f32 = 40.0;
const JUMP_LU: f32 = 8.0;
/// The momentary loudness under which the sound counts as silent, and over
/// which it counts as playing again, in LUFS.
const SILENT_LUFS: f32 = -55.0;
const PLAYING_LUFS: f32 = -50.0;
/// Blocks a silence lasts before the gain stops rising (a pause between
/// sentences) and before it eases back to unity.
const PAUSE_BLOCKS: u32 = 10;
const LONG_SILENCE_BLOCKS: u32 = 100;
/// The gain stops rising while the limiter takes more than this, in dB.
pub(crate) const LIMITED_DB: f32 = 3.0;

/// BS.1770's K-weighting at `sample_rate`: its high shelf and its high-pass,
/// as libebur128 designs them for any rate.
pub(crate) fn k_weighting(sample_rate: f32) -> (WideCoeffs, WideCoeffs) {
    let rate = f64::from(sample_rate);
    let shelf = {
        let (f0, gain_db, q) = (
            1_681.974_450_955_533,
            3.999_843_853_973_347,
            0.707_175_236_955_419_6,
        );
        let k = (std::f64::consts::PI * f0 / rate).tan();
        let vh = 10f64.powf(gain_db / 20.0);
        let vb = vh.powf(0.499_666_774_154_541_6);
        let a0 = 1.0 + k / q + k * k;
        WideCoeffs {
            b0: (vh + vb * k / q + k * k) / a0,
            b1: 2.0 * (k * k - vh) / a0,
            b2: (vh - vb * k / q + k * k) / a0,
            a1: 2.0 * (k * k - 1.0) / a0,
            a2: (1.0 - k / q + k * k) / a0,
        }
    };
    let high_pass = {
        let (f0, q) = (38.135_470_876_024_44, 0.500_327_037_323_877_3);
        let k = (std::f64::consts::PI * f0 / rate).tan();
        let a0 = 1.0 + k / q + k * k;
        WideCoeffs {
            b0: 1.0,
            b1: -2.0,
            b2: 1.0,
            a1: 2.0 * (k * k - 1.0) / a0,
            a2: (1.0 - k / q + k * k) / a0,
        }
    };
    (shelf, high_pass)
}

/// The loudness in LUFS of a mean K-weighted power summed over the channels.
pub(crate) fn lufs(power: f64) -> f32 {
    (-0.691 + 10.0 * power.log10()) as f32
}

#[derive(Debug)]
pub(crate) struct Leveler {
    /// The K-weighting's two stages, and their coefficients for a reset.
    weighting: (WideCoeffs, WideCoeffs),
    shelf: WideBiquads<2>,
    high_pass: WideBiquads<2>,
    block: u32,
    filled: u32,
    sum: f64,
    /// The mean power of the last blocks, oldest overwritten first.
    blocks: [f64; SHORT_TERM_BLOCKS],
    next: usize,
    count: usize,
    /// How close to the target, 0 to 1.
    amount: f32,
    target_lufs: f32,
    gain_db: f32,
    aim_db: f32,
    /// This block's step toward the aim, in dB per sample.
    step_db: f32,
    /// The share or the target changed since the gain last aimed.
    retarget: bool,
    raise_step: f32,
    lower_step: f32,
    jump_step: f32,
    playing: bool,
    silent_blocks: u32,
}

impl Leveler {
    pub(crate) fn new(sample_rate: f32) -> Self {
        let (shelf, high_pass) = k_weighting(sample_rate);
        Self {
            weighting: (shelf, high_pass),
            shelf: WideBiquads::new(shelf),
            high_pass: WideBiquads::new(high_pass),
            block: (sample_rate * BLOCK_S).round().max(1.0) as u32,
            filled: 0,
            sum: 0.0,
            blocks: [0.0; SHORT_TERM_BLOCKS],
            next: 0,
            count: 0,
            amount: 0.0,
            target_lufs: -16.0,
            gain_db: 0.0,
            aim_db: 0.0,
            step_db: 0.0,
            retarget: false,
            raise_step: RAISE_DB_PER_S / sample_rate,
            lower_step: LOWER_DB_PER_S / sample_rate,
            jump_step: JUMP_DB_PER_S / sample_rate,
            playing: false,
            silent_blocks: LONG_SILENCE_BLOCKS,
        }
    }

    pub(crate) fn set(&mut self, amount: f32, target_lufs: f32) {
        // An idle leveler measured nothing: its window starts again.
        if self.idle() && amount > 0.0 {
            self.reset();
        }
        if amount != self.amount || target_lufs != self.target_lufs {
            self.retarget = true;
        }
        self.amount = amount;
        self.target_lufs = target_lufs;
    }

    /// Off and at 0 dB: nothing to measure or apply, so the caller skips it.
    pub(crate) fn idle(&self) -> bool {
        self.amount == 0.0 && self.gain_db == 0.0
    }

    /// Off, its last gain still easing back to unity.
    pub(crate) fn leaving(&self) -> bool {
        self.amount == 0.0 && !self.idle()
    }

    /// The loudness of the last `blocks` blocks, in LUFS.
    fn loudness(&self, blocks: usize) -> f32 {
        let blocks = blocks.min(self.count);
        if blocks == 0 {
            return f32::NEG_INFINITY;
        }
        let sum: f64 = (1..=blocks)
            .map(|back| self.blocks[(self.next + SHORT_TERM_BLOCKS - back) % SHORT_TERM_BLOCKS])
            .sum();
        lufs(sum / blocks as f64)
    }

    /// The loudness of the short-term window's sounding blocks, in LUFS: a
    /// pause inside the window would read the speech around it as quieter.
    fn short_term(&self) -> f32 {
        let (sum, sounding) = (1..=self.count)
            .map(|back| self.blocks[(self.next + SHORT_TERM_BLOCKS - back) % SHORT_TERM_BLOCKS])
            .filter(|power| lufs(*power) > SILENT_LUFS)
            .fold((0.0, 0u32), |(sum, sounding), power| {
                (sum + power, sounding + 1)
            });
        if sounding == 0 {
            return f32::NEG_INFINITY;
        }
        lufs(sum / f64::from(sounding))
    }

    /// A block ended: where the gain heads now, and how fast.
    fn decide(&mut self, limiter_reduction_db: f32) {
        let momentary = self.loudness(MOMENTARY_BLOCKS);
        if momentary > PLAYING_LUFS {
            self.playing = true;
            self.silent_blocks = 0;
        } else if momentary < SILENT_LUFS {
            self.silent_blocks = self.silent_blocks.saturating_add(1);
            if self.silent_blocks >= PAUSE_BLOCKS {
                self.playing = false;
            }
        }
        let (aim, step) = if self.amount == 0.0 || self.silent_blocks >= LONG_SILENCE_BLOCKS {
            (0.0, self.raise_step.max(self.lower_step))
        } else if !self.playing {
            // A pause: the gain holds or falls, never rises over the silence.
            (self.aim_db.min(self.gain_db), self.lower_step)
        } else {
            let error = self.target_lufs - self.short_term();
            // The dead zone holds the aim the settings made; new ones aim
            // again, as a leveler started with them would.
            let retarget = std::mem::take(&mut self.retarget);
            let mut aim = if error.abs() <= DEAD_ZONE_LU && !retarget {
                self.aim_db
            } else if error.abs() <= DEAD_ZONE_LU {
                0.0
            } else {
                let wanted = error - DEAD_ZONE_LU.copysign(error);
                self.amount * wanted.clamp(-MOST_LOWER_DB, MOST_RAISE_DB)
            };
            if limiter_reduction_db > LIMITED_DB {
                aim = aim.min(self.gain_db);
            }
            let jumped = momentary + self.gain_db > self.target_lufs + JUMP_LU;
            let step = if aim > self.gain_db {
                self.raise_step
            } else if jumped {
                self.jump_step
            } else {
                self.lower_step
            };
            (aim, step)
        };
        self.aim_db = aim;
        self.step_db = step;
    }

    /// Takes one frame into the meter; the gain in dB for it.
    #[inline]
    pub(crate) fn process(&mut self, l: f32, r: f32, limiter_reduction_db: f32) -> f32 {
        let [kl, kr] = self
            .high_pass
            .process(self.shelf.process([f64::from(l), f64::from(r)]));
        self.sum += kl * kl + kr * kr;
        self.filled += 1;
        if self.filled == self.block {
            self.blocks[self.next] = self.sum / f64::from(self.block);
            self.next = (self.next + 1) % SHORT_TERM_BLOCKS;
            self.count = (self.count + 1).min(SHORT_TERM_BLOCKS);
            self.sum = 0.0;
            self.filled = 0;
            self.decide(limiter_reduction_db);
        }
        let gap = self.aim_db - self.gain_db;
        self.gain_db += gap.clamp(-self.step_db, self.step_db);
        self.gain_db
    }

    pub(crate) fn reset(&mut self) {
        self.shelf = WideBiquads::new(self.weighting.0);
        self.high_pass = WideBiquads::new(self.weighting.1);
        self.filled = 0;
        self.sum = 0.0;
        self.blocks = [0.0; SHORT_TERM_BLOCKS];
        self.next = 0;
        self.count = 0;
        self.gain_db = 0.0;
        self.aim_db = 0.0;
        self.retarget = false;
        self.playing = false;
        self.silent_blocks = LONG_SILENCE_BLOCKS;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    const RATE: f32 = 48000.0;

    /// Oracle: EBU Tech 3341, test 1: a 1 kHz sine at -23 dBFS on both
    /// channels reads -23.0 LUFS.
    #[test]
    fn meter_reads_tech_3341() {
        let mut leveler = Leveler::new(RATE);
        let amplitude = 10f32.powf(-23.0 / 20.0);
        for n in 0..(RATE as usize * 4) {
            let x = amplitude * (TAU * 1000.0 * n as f32 / RATE).sin();
            leveler.process(x, x, 0.0);
        }
        let read = leveler.loudness(SHORT_TERM_BLOCKS);
        assert!((read + 23.0).abs() < 0.1, "{read} LUFS");
    }

    /// Steady gain the leveler settles at for a tone of `dbfs` on both
    /// channels.
    fn settled(amount: f32, dbfs: f32) -> f32 {
        let mut leveler = Leveler::new(RATE);
        leveler.set(amount, -16.0);
        let amplitude = 10f32.powf(dbfs / 20.0);
        let mut gain = 0.0;
        for n in 0..(RATE as usize * 30) {
            let x = amplitude * (TAU * 1000.0 * n as f32 / RATE).sin();
            gain = leveler.process(x, x, 0.0);
        }
        gain
    }

    /// Guards: regression: a target moved to where the sound already plays
    /// brings the gain back to unity, as a leveler started there would,
    /// rather than holding the raise the old target made.
    #[test]
    fn new_target_aims_again() {
        let mut leveler = Leveler::new(RATE);
        leveler.set(1.0, -16.0);
        let amplitude = 10f32.powf(-30.0 / 20.0);
        let mut gain = 0.0;
        for n in 0..(RATE as usize * 60) {
            if n == RATE as usize * 30 {
                assert!(gain > 9.0, "{gain} dB before the target moved");
                leveler.set(1.0, -30.0);
            }
            let x = amplitude * (TAU * 1000.0 * n as f32 / RATE).sin();
            gain = leveler.process(x, x, 0.0);
        }
        assert!(
            gain.abs() < DEAD_ZONE_LU,
            "{gain} dB after the target moved to the sound's loudness"
        );
    }

    /// Quiet passages come up and loud ones go down toward the target, by
    /// the share `amount` asks, within the dead zone; at 0 nothing moves.
    #[test]
    fn quiet_rises_loud_falls() {
        // A 1 kHz tone on both channels reads its dBFS in LUFS (see above).
        let quiet = settled(1.0, -30.0);
        let loud = settled(1.0, -8.0);
        assert!(
            (quiet - (14.0 - DEAD_ZONE_LU).min(MOST_RAISE_DB)).abs() < 0.2,
            "{quiet}"
        );
        assert!((loud + 8.0 - DEAD_ZONE_LU).abs() < 0.2, "{loud}");
        let half = 0.5 * (14.0 - DEAD_ZONE_LU).min(MOST_RAISE_DB);
        assert!((settled(0.5, -30.0) - half).abs() < 0.2);
        assert_eq!(settled(0.0, -30.0), 0.0);
        assert_eq!(settled(1.0, -16.5), 0.0);
    }

    /// Silence and a hiss under the silent level gain nothing.
    #[test]
    fn silence_gains_nothing() {
        assert_eq!(settled(1.0, -70.0), 0.0);
    }

    /// While the limiter keeps taking more than [`LIMITED_DB`], the gain
    /// does not rise.
    #[test]
    fn limiting_stops_the_rise() {
        let mut leveler = Leveler::new(RATE);
        leveler.set(1.0, -16.0);
        let amplitude = 10f32.powf(-30.0 / 20.0);
        let mut gain = 0.0;
        for n in 0..(RATE as usize * 10) {
            let x = amplitude * (TAU * 1000.0 * n as f32 / RATE).sin();
            gain = leveler.process(x, x, LIMITED_DB + 1.0);
        }
        assert!(gain <= 0.0, "{gain}");
    }

    /// Speech with pauses settles where the same speech without them does:
    /// a pause in the window is no quieter speech. Oracle: the target less
    /// the level and the dead zone, -16 - (-20) - 1.5 = 2.5 dB.
    #[test]
    fn pauses_read_as_no_quieter() {
        let mut leveler = Leveler::new(RATE);
        leveler.set(1.0, -16.0);
        let amplitude = 10f32.powf(-20.0 / 20.0);
        let (on, off) = (RATE as usize, RATE as usize * 6 / 5);
        let mut gain = 0.0;
        for n in 0..(on + off) * 20 {
            let x = if n % (on + off) < on {
                amplitude * (TAU * 1000.0 * n as f32 / RATE).sin()
            } else {
                0.0
            };
            let now = leveler.process(x, x, 0.0);
            if x != 0.0 {
                gain = now;
            }
        }
        assert!((gain - 2.5).abs() < 0.3, "{gain}");
    }

    /// A pause holds the gain, and a long silence brings it back to 0 dB.
    #[test]
    fn long_silence_eases_back() {
        let mut leveler = Leveler::new(RATE);
        leveler.set(1.0, -16.0);
        let amplitude = 10f32.powf(-30.0 / 20.0);
        for n in 0..(RATE as usize * 20) {
            let x = amplitude * (TAU * 1000.0 * n as f32 / RATE).sin();
            leveler.process(x, x, 0.0);
        }
        let playing = leveler.gain_db;
        for _ in 0..(RATE as usize * 2) {
            leveler.process(0.0, 0.0, 0.0);
        }
        assert!((leveler.gain_db - playing).abs() < 0.1, "a pause moved it");
        for _ in 0..(RATE as usize * 20) {
            leveler.process(0.0, 0.0, 0.0);
        }
        assert!(leveler.gain_db.abs() < 0.1, "{}", leveler.gain_db);
    }
}
