//! Even out: a voice as a radio plays it. A ride brings the voice to
//! [`TARGET_LUFS`], up or down, and stays there while the voice does: it moves
//! for a new distance, never for a syllable, which would flatten the voice, nor
//! at once for a softer voice, which may be somebody else's. A light compressor
//! then holds the loudest words.

use big_bass::biquad::{
    Biquad, BiquadCoeffs, INPUT_LIMIT, WideBiquads, WideCoeffs, finite_clamp, flush_denormal,
};
use big_bass::control::Control;

use crate::db_to_gain;
use crate::leveler::{k_weighting, lufs};

/// The level of one channel the ride brings a voice to. The voice plays 3 dB
/// under it: the compressor takes about half of that, and the level, which hears
/// voiced blocks alone, reads over the loudness for the rest. From both speakers
/// that is the -18 LUFS that AES TD1008 gives speech.
const TARGET_LUFS: f32 = -18.0;

/// How much of the evening a voice gets: 0 leaves it, 0.63 brings it
/// to the target, and more only presses the loud words harder.
pub const EVEN: Control = Control::new(0.0, 1.0, 0.0);
const WHOLE_SHARE: f32 = 0.63;

/// Frames per step of the gain, which ramps over them.
const STEP: u32 = 32;
/// The ride hears the voice in blocks of about this long.
const BLOCK_S: f32 = 0.01;

/// The most the ride raises and lowers, how fast, and its smoothing.
const MOST_LIFT_DB: f32 = 36.0;
const MOST_DROP_DB: f32 = 18.0;
const LIFT_DB_PER_S: f32 = 40.0;
const DROP_DB_PER_S: f32 = 60.0;
const RIDE_S: f32 = 0.1;
/// The most the lift expected before the voice's level is known raises.
const MOST_EXPECTED_LIFT_DB: f32 = 15.0;
/// A lift takes the noise between the words no higher than this, in LUFS.
const MOST_NOISE_LUFS: f32 = -50.0;
/// Levels under this are no voice, in LUFS, nor those within
/// [`OVER_NOISE_DB`] of the noise. The noise is the lowest level heard, rising
/// by [`NOISE_DB_PER_S`] until the next pause.
const FLOOR_LUFS: f32 = -65.0;
const OVER_NOISE_DB: f32 = 10.0;
const NOISE_DB_PER_S: f32 = 3.0;

/// The voice's level averages this much voice, in seconds, without the blocks
/// [`GATE_DB`] under it.
const LEVEL_S: f32 = 6.0;
const GATE_DB: f32 = 10.0;
/// Words are heard over this long, and louder ones tell a level once they last
/// [`FEW_WORDS_S`].
const WORDS_S: f32 = 0.4;
const FEW_WORDS_S: f32 = 0.2;
/// Words this far from the level are not of it. Louder ones lower the lift at
/// once, and are the level after [`LOUD_S`]. Softer ones, which may be somebody
/// farther away, are after [`SOFT_S`], or half the voice heard while that is
/// shorter. The average then starts over as if it had heard [`RESTART_S`].
const NEW_LEVEL_DB: f32 = 4.0;
const LOUD_S: f32 = 3.0;
const SOFT_S: f32 = 2.0;
const RESTART_S: f32 = 1.0;
/// Words before a pause this long tell nothing of the ones after it.
const PAUSE_S: f32 = 0.3;

/// The compressor's threshold over the target, its knee and its times.
const THRESHOLD_DB: f32 = 4.0;
const KNEE_DB: f32 = 8.0;
const LOUDNESS_S: f32 = 0.01;
const ATTACK_S: f32 = 0.01;
const RELEASE_S: f32 = 0.2;
/// The part of a level over the threshold it takes at [`WHOLE_SHARE`] (2.5:1),
/// and at most (4:1).
const PRESSED: f32 = 0.6;
const MOST_PRESSED: f32 = 0.75;

/// The part of the way to the target the ride brings a voice, for the share
/// `even` or the `ride` that goes whole.
fn way(even: f32, ride: bool) -> f32 {
    if ride {
        1.0
    } else {
        (even / WHOLE_SHARE).min(1.0)
    }
}

/// The most the ride raises a voice: from the softest level that is one.
pub(crate) fn most_lift_db(even: f32, ride: bool) -> f32 {
    (way(EVEN.sanitize(even), ride) * (TARGET_LUFS - FLOOR_LUFS)).min(MOST_LIFT_DB)
}

/// Tells a voiced sound, which repeats at the pitch of a voice, from breaths,
/// keys and fans.
#[derive(Debug)]
struct Pitch {
    low_pass: [Biquad; 2],
    /// Frames per sample kept, and the frames left to the next.
    every: u32,
    left: u32,
    /// The samples kept, the newest last once [`Self::shift`] ran.
    recent: Vec<f32>,
    filled: usize,
    window: usize,
    lags: std::ops::RangeInclusive<usize>,
}

impl Pitch {
    const RATE: f32 = 4_000.0;
    const LOW_HZ: f32 = 70.0;
    const HIGH_HZ: f32 = 400.0;
    const WINDOW_S: f32 = 0.04;
    /// How alike the sound and itself one period before are, 1 being equal.
    const ALIKE: f32 = 0.5;

    fn new(sample_rate: f32) -> Self {
        let every = (sample_rate / Self::RATE).round().max(1.0);
        let rate = sample_rate / every;
        let window = (Self::WINDOW_S * rate) as usize;
        let longest = (rate / Self::LOW_HZ) as usize;
        let kept = window + longest;
        let block = (2.0 * BLOCK_S * rate) as usize;
        Self {
            // A fourth-order Butterworth.
            low_pass: [0.541_196_1, 1.306_563]
                .map(|q| Biquad::new(BiquadCoeffs::lowpass(sample_rate, 1_000.0, q))),
            every: every as u32,
            left: 1,
            recent: vec![0.0; kept + block],
            filled: kept,
            window,
            lags: (rate / Self::HIGH_HZ) as usize..=longest,
        }
    }

    #[inline]
    fn hear(&mut self, mono: f32) {
        let [first, second] = &mut self.low_pass;
        let low = second.process(first.process(mono));
        self.left -= 1;
        if self.left == 0 {
            self.left = self.every;
            if let Some(slot) = self.recent.get_mut(self.filled) {
                *slot = low;
                self.filled += 1;
            }
        }
    }

    /// Keep what the next block needs of the samples heard.
    fn shift(&mut self) {
        let kept = self.window + self.lags.end();
        self.recent.copy_within(self.filled - kept..self.filled, 0);
        self.filled = kept;
    }

    /// Whether the last [`Self::WINDOW_S`] are voiced. Call after
    /// [`Self::shift`].
    fn voiced(&self) -> bool {
        let start = self.filled - self.window;
        let now = &self.recent[start..self.filled];
        let energy = |samples: &[f32]| samples.iter().map(|s| s * s).sum::<f32>();
        let now_energy = energy(now);
        self.lags.clone().any(|lag| {
            let before = &self.recent[start - lag..self.filled - lag];
            let alike: f32 = now.iter().zip(before).map(|(a, b)| a * b).sum();
            alike > Self::ALIKE * (now_energy * energy(before)).sqrt()
        })
    }

    fn reset(&mut self) {
        self.low_pass.iter_mut().for_each(Biquad::reset);
        self.left = 1;
        self.recent.fill(0.0);
        self.filled = self.window + self.lags.end();
    }
}

/// Follows the level of the voice, and what brings it to the target.
#[derive(Debug)]
struct Ride {
    pitch: Pitch,
    block_s: f32,
    /// The weighted power of each block of the last words, up to [`WORDS_S`].
    words: std::collections::VecDeque<f64>,
    /// Seconds since a block of voice.
    quiet_s: f32,
    noise_lufs: f32,
    /// The voice's average weighted power, 0 until one is heard, and the
    /// seconds of voice it stands for.
    level: f64,
    level_s: f32,
    /// The words over the level, 0 while none are, and how long they last.
    loud: f64,
    loud_s: f32,
    /// How long the words are under the level, and all the voice heard.
    soft_s: f32,
    voice_s: f32,
    lift_db: f32,
    /// The lift until the level is known.
    expected_lift_db: f32,
}

impl Ride {
    fn new(sample_rate: f32, block_s: f32) -> Self {
        Self {
            pitch: Pitch::new(sample_rate),
            block_s,
            words: std::collections::VecDeque::with_capacity((WORDS_S / block_s) as usize + 1),
            quiet_s: 0.0,
            noise_lufs: f32::INFINITY,
            level: 0.0,
            level_s: 0.0,
            loud: 0.0,
            loud_s: 0.0,
            soft_s: 0.0,
            voice_s: 0.0,
            lift_db: 0.0,
            expected_lift_db: 0.0,
        }
    }

    /// Hear a block of `power`, for the part `whole` of the way to the target.
    fn hear(&mut self, power: f64, whole: f32) {
        self.pitch.shift();
        let block_lufs = lufs(power.max(1e-12));
        self.noise_lufs = block_lufs.min(self.noise_lufs + NOISE_DB_PER_S * self.block_s);
        if block_lufs > FLOOR_LUFS.max(self.noise_lufs + OVER_NOISE_DB) && self.pitch.voiced() {
            self.follow(power);
        } else {
            self.quiet_s += self.block_s;
        }
        let mut wanted = if self.level > 0.0 {
            whole * (TARGET_LUFS - lufs(self.level.max(self.loud)))
        } else if self.voice_s > 0.0 {
            self.expected_lift_db
        } else {
            return;
        }
        .clamp(-MOST_DROP_DB, MOST_LIFT_DB);
        if wanted > 0.0 {
            wanted = wanted.min((MOST_NOISE_LUFS - self.noise_lufs).max(0.0));
        }
        let left = wanted - self.lift_db;
        self.lift_db = if left.abs() < 0.01 {
            wanted
        } else {
            let step = left * (self.block_s / RIDE_S).min(1.0);
            self.lift_db + step.clamp(-DROP_DB_PER_S * self.block_s, LIFT_DB_PER_S * self.block_s)
        };
    }

    /// Take a block of voice into the level.
    fn follow(&mut self, power: f64) {
        if self.quiet_s >= PAUSE_S {
            self.words.clear();
        }
        self.quiet_s = 0.0;
        self.voice_s += self.block_s;
        if self.words.len() == self.words_most() {
            self.words.pop_front();
        }
        self.words.push_back(power);
        if self.words.len() < (FEW_WORDS_S / self.block_s) as usize {
            return;
        }
        let words = self.words.iter().sum::<f64>() / self.words.len() as f64;
        let apart = lufs(words) - lufs(self.level);
        if self.level == 0.0 {
            self.start_over(words);
        } else if apart > NEW_LEVEL_DB {
            self.loud = words;
            self.loud_s += self.block_s;
            self.soft_s = 0.0;
            if self.loud_s < LOUD_S {
                return;
            }
            self.start_over(words);
        } else if apart < -NEW_LEVEL_DB {
            if self.words.len() == self.words_most() {
                self.soft_s += self.block_s;
            }
            if self.soft_s >= SOFT_S.min(self.voice_s / 2.0) {
                self.start_over(words);
            }
        } else {
            self.soft_s = 0.0;
        }
        self.loud = 0.0;
        self.loud_s = 0.0;
        self.level_s += self.block_s;
        if lufs(power) > lufs(self.level) - GATE_DB {
            let weight = (self.block_s / self.level_s.min(LEVEL_S)).min(1.0);
            self.level += f64::from(weight) * (power - self.level);
        }
    }

    /// The blocks [`WORDS_S`] holds.
    fn words_most(&self) -> usize {
        (WORDS_S / self.block_s) as usize
    }

    /// The level is that of `words`.
    fn start_over(&mut self, words: f64) {
        self.level = words;
        self.level_s = RESTART_S;
        self.soft_s = 0.0;
    }

    fn reset(&mut self) {
        self.pitch.reset();
        self.words.clear();
        self.quiet_s = 0.0;
        self.noise_lufs = f32::INFINITY;
        self.level = 0.0;
        self.level_s = 0.0;
        self.loud = 0.0;
        self.loud_s = 0.0;
        self.soft_s = 0.0;
        self.voice_s = 0.0;
        self.lift_db = 0.0;
    }
}

#[derive(Debug)]
pub(crate) struct Evener {
    share: f32,
    /// The ride goes all the way at any share.
    ride_whole: bool,
    /// The K-weighting's two stages, and their coefficients for a reset.
    weighting: (WideCoeffs, WideCoeffs),
    shelf: WideBiquads<1>,
    high_pass: WideBiquads<1>,
    /// The weighted power summed since the last step and since the last block,
    /// and the frames and steps left to the next.
    sum: f64,
    left: u32,
    block_sum: f64,
    block_steps: u32,
    steps_left: u32,
    ride: Ride,
    /// The lift is told, not worked out.
    told: bool,
    /// The weighted power the compressor hears, and what it takes away.
    power: f32,
    pressed_db: f32,
    gain: f32,
    ramp: f32,
    power_coef: f32,
    attack_coef: f32,
    release_coef: f32,
}

impl Evener {
    pub(crate) fn new(sample_rate: f32) -> Self {
        let step_s = STEP as f32 / sample_rate;
        let coef = |seconds: f32| (-step_s / seconds).exp();
        let block_steps = (BLOCK_S / step_s).round().max(1.0);
        let (shelf, high_pass) = k_weighting(sample_rate);
        Self {
            share: 0.0,
            ride_whole: false,
            weighting: (shelf, high_pass),
            shelf: WideBiquads::new(shelf),
            high_pass: WideBiquads::new(high_pass),
            sum: 0.0,
            left: STEP,
            block_sum: 0.0,
            block_steps: block_steps as u32,
            steps_left: block_steps as u32,
            ride: Ride::new(sample_rate, block_steps * step_s),
            told: false,
            power: 0.0,
            pressed_db: 0.0,
            gain: 1.0,
            ramp: 0.0,
            power_coef: coef(LOUDNESS_S),
            attack_coef: coef(ATTACK_S),
            release_coef: coef(RELEASE_S),
        }
    }

    pub(crate) fn set(&mut self, share: f32, ride_whole: bool) {
        let share = EVEN.sanitize(share);
        if self.idle() && (share > 0.0 || ride_whole) {
            self.reset();
        }
        self.share = share;
        self.ride_whole = ride_whole;
    }

    fn off(&self) -> bool {
        self.share == 0.0 && !self.ride_whole
    }

    /// Off, with its last gain ramped away.
    pub(crate) fn idle(&self) -> bool {
        self.off() && self.gain == 1.0 && self.ramp == 0.0
    }

    /// Off, its last gain still ramping away.
    pub(crate) fn leaving(&self) -> bool {
        self.off() && !self.idle()
    }

    /// `None` until a voice is heard.
    pub(crate) fn lift_db(&self) -> Option<f32> {
        (self.ride.voice_s > 0.0).then_some(self.ride.lift_db)
    }

    pub(crate) fn expect_lift_db(&mut self, lift_db: f32) {
        self.ride.expected_lift_db =
            finite_clamp(lift_db, 0.0, -MOST_DROP_DB, MOST_EXPECTED_LIFT_DB);
    }

    /// The linear gain of the next frame, which only frames already heard
    /// decide.
    #[inline]
    pub(crate) fn gain(&self) -> f32 {
        self.gain
    }

    /// Hear the frame that got [`Self::gain`], as it was before it.
    #[inline]
    pub(crate) fn hear(&mut self, l: f32, r: f32) {
        let mono = 0.5 * (l + r);
        let [weighted] = self
            .high_pass
            .process(self.shelf.process([f64::from(mono)]));
        self.sum += weighted * weighted;
        if !self.told {
            self.ride.pitch.hear(mono);
        }
        self.gain += self.ramp;
        self.left -= 1;
        if self.left == 0 {
            self.step();
        }
    }

    fn step(&mut self) {
        let power = self.sum / f64::from(STEP);
        self.sum = 0.0;
        self.left = STEP;
        let share = self.share / WHOLE_SHARE;
        self.block_sum += power;
        self.steps_left -= 1;
        if self.steps_left == 0 {
            self.steps_left = self.block_steps;
            let block = self.block_sum / f64::from(self.block_steps);
            self.block_sum = 0.0;
            if !self.told {
                self.ride.hear(block, way(self.share, self.ride_whole));
            }
        }
        self.press(power as f32, (PRESSED * share).min(MOST_PRESSED));
        let total_db = self.ride.lift_db + self.pressed_db;
        let next = if total_db.abs() < 1e-3 {
            1.0
        } else {
            db_to_gain(total_db)
        };
        // Landing on the target keeps rounding from adding up over the ramps.
        if self.ramp != 0.0 && next == 1.0 && (self.gain - 1.0).abs() < 1e-3 {
            self.gain = 1.0;
        }
        self.ramp = (next - self.gain) / STEP as f32;
    }

    /// Take `part` of what the voice, after the ride, has over the threshold.
    fn press(&mut self, power: f32, part: f32) {
        self.power = flush_denormal(power + self.power_coef * (self.power - power));
        let level = lufs(f64::from(self.power.max(1e-12))) + self.ride.lift_db;
        let over = level - TARGET_LUFS - THRESHOLD_DB;
        let half = KNEE_DB / 2.0;
        let over = if over < -half {
            0.0
        } else if over < half {
            (over + half).powi(2) / (2.0 * KNEE_DB)
        } else {
            over
        };
        let target = -part * over;
        let coef = if target < self.pressed_db {
            self.attack_coef
        } else {
            self.release_coef
        };
        self.pressed_db = flush_denormal(target + coef * (self.pressed_db - target));
    }

    pub(crate) fn reset(&mut self) {
        self.shelf = WideBiquads::new(self.weighting.0);
        self.high_pass = WideBiquads::new(self.weighting.1);
        self.sum = 0.0;
        self.left = STEP;
        self.block_sum = 0.0;
        self.steps_left = self.block_steps;
        self.ride.reset();
        self.power = 0.0;
        self.pressed_db = 0.0;
        self.gain = 1.0;
        self.ramp = 0.0;
    }
}

/// Recovers the voice that entered Even out from what
/// [`LoudnessProcessor`](crate::LoudnessProcessor) played with its other
/// stages at rest: the same compressor hears the recovered voice and gives the
/// gain to divide by. The ride's part is told ([`Self::set_lift_db`]), as the
/// sound played no longer holds it.
#[derive(Debug)]
pub struct EvenUndo {
    evener: Evener,
    later_volume: f32,
}

impl EvenUndo {
    /// For the share `even` ([`EVEN`]).
    #[must_use]
    pub fn new(sample_rate: f32, even: f32) -> Self {
        let mut evener = Evener::new(sample_rate);
        evener.set(even, false);
        evener.told = true;
        Self {
            evener,
            later_volume: 1.0,
        }
    }

    /// How far the ride moves the voice now
    /// ([`LoudnessProcessor::even_lift_db`](crate::LoudnessProcessor::even_lift_db)).
    pub fn set_lift_db(&mut self, lift_db: f32) {
        self.evener.ride.lift_db = lift_db;
    }

    /// The linear volume something applies after the processor. It is no part
    /// of what is undone, so the sound recovered keeps it. A volume of 0
    /// leaves nothing to recover and is ignored.
    pub fn set_later_volume(&mut self, volume: f32) {
        if volume > 0.0 {
            self.later_volume = volume;
        }
    }

    /// The sample that is heard as `played`.
    #[inline]
    pub fn process(&mut self, played: f32) -> f32 {
        let sample = finite_clamp(
            played / (self.evener.gain() * self.later_volume),
            0.0,
            -INPUT_LIMIT,
            INPUT_LIMIT,
        );
        self.evener.hear(sample, sample);
        sample * self.later_volume
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f32 = 48_000.0;

    /// Fills `samples` with 160 ms of `sound` and 80 ms of silence in turn, of
    /// levels up to 6 dB under `peak_db`.
    fn syllables(seconds: f32, peak_db: f32, sound: impl Fn(usize) -> f32) -> Vec<f32> {
        let mut next = random();
        let mut level = 0.0;
        (0..(seconds * SR) as usize)
            .map(|n| {
                let at = n % 11_520;
                if at == 0 {
                    level = db_to_gain(peak_db - 3.0 - 3.0 * next());
                }
                if at < 7_680 { level * sound(n) } else { 0.0 }
            })
            .collect()
    }

    fn random() -> impl FnMut() -> f32 {
        let mut seed = 7_u32;
        move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / (1 << 23) as f32 - 1.0
        }
    }

    /// Ten harmonics of 120 Hz, as the vocal folds sound.
    fn voice(seconds: f32, peak_db: f32) -> Vec<f32> {
        syllables(seconds, peak_db, |n| {
            let turn = (n % 400) as f32 / 400.0 * std::f32::consts::TAU;
            (1..=10).map(|k| (k as f32 * turn).cos()).sum::<f32>() / 10.0
        })
    }

    fn evened(share: f32, input: &[f32]) -> Vec<f32> {
        let mut evener = Evener::new(SR);
        evener.set(share, false);
        input
            .iter()
            .map(|&sample| {
                let played = sample * evener.gain();
                evener.hear(sample, sample);
                played
            })
            .collect()
    }

    fn rms_db(samples: &[f32]) -> f32 {
        10.0 * (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32)
            .max(1e-12)
            .log10()
    }

    fn seconds(from: f32, to: f32) -> std::ops::Range<usize> {
        (from * SR) as usize..(to * SR) as usize
    }

    /// The gain `output` got over `input`, in dB, each 10 ms of voice.
    fn gains(input: &[f32], output: &[f32]) -> Vec<f32> {
        input
            .chunks(480)
            .zip(output.chunks(480))
            .filter(|(before, _)| rms_db(before) > -60.0)
            .map(|(before, after)| rms_db(after) - rms_db(before))
            .collect()
    }

    /// A 997 Hz sine reads its RMS level in LUFS (BS.1770) and has no pitch of
    /// a voice, so a 332 Hz one stands for it, whose K-weighting is within
    /// 0.7 dB of the other's, with the pauses that tell a voice from a hum.
    #[test]
    fn any_voice_reaches_the_target() {
        for peak_db in [-48.0, -16.0, -9.0, -2.0] {
            let input: Vec<f32> = (0..(12.0 * SR) as usize)
                .map(|n| {
                    if n % 11_520 >= 7_680 {
                        return 0.0;
                    }
                    let turns = (n as f64 * 332.0 / f64::from(SR)).fract();
                    db_to_gain(peak_db) * (turns * std::f64::consts::TAU).sin() as f32
                })
                .collect();
            let output = evened(0.64, &input);
            // It sounds two thirds of the time.
            let level = rms_db(&output[384_000..568_320]) + 1.76;
            assert!(
                (level - TARGET_LUFS).abs() < 1.0,
                "{peak_db} dBFS ends at {level}"
            );
        }
    }

    /// Words of one distance, 6 dB apart, keep their shape: the gain moves
    /// less than 1.5 dB between one syllable and the next.
    #[test]
    fn syllables_keep_their_shape() {
        let input = voice(12.0, -20.0);
        let output = evened(0.64, &input);
        let gains = gains(&input[seconds(4.0, 12.0)], &output[seconds(4.0, 12.0)]);
        let most = gains
            .windows(24)
            .map(|near| {
                near.iter().copied().fold(f32::MIN, f32::max)
                    - near.iter().copied().fold(f32::MAX, f32::min)
            })
            .fold(0.0, f32::max);
        assert!(most < 1.5, "{most} dB");
    }

    /// How far under a voice of 12 s another plays, `softer_db` under it, over
    /// each of the spans of its own time `spans`.
    fn under(softer_db: f32, spans: [(f32, f32); 2]) -> [f32; 2] {
        let mut input = voice(12.0, -20.0);
        input.extend(voice(8.0, -20.0 - softer_db));
        let output = evened(0.64, &input);
        let first = rms_db(&output[seconds(6.0, 12.0)]);
        spans.map(|(from, to)| first - rms_db(&output[seconds(12.0 + from, 12.0 + to)]))
    }

    /// Somebody farther away who says a phrase stays as far, and one who goes
    /// on speaking, as the same person leaning back does, is brought up. A
    /// syllable and its pause last 240 ms, of which 160 are voice.
    #[test]
    fn softer_voice_waits_its_turn() {
        for softer_db in [8.0, 14.0, 20.0] {
            let [phrase, later] = under(softer_db, [(0.0, 2.0), (5.0, 8.0)]);
            assert!(softer_db - phrase < 2.0, "{softer_db} dB: {phrase}");
            assert!(later.abs() < 2.0, "{softer_db} dB: {later}");
        }
    }

    /// A louder phrase plays near the voice's loudness, and the voice after it
    /// as before it.
    #[test]
    fn loud_phrase_leaves_the_level() {
        let mut input = voice(12.0, -30.0);
        input.extend(voice(2.0, -16.0));
        input.extend(voice(4.0, -30.0));
        let output = evened(0.64, &input);
        let before = rms_db(&output[seconds(6.0, 12.0)]);
        let phrase = rms_db(&output[seconds(12.5, 14.0)]) - before;
        let after = rms_db(&output[seconds(14.5, 18.0)]) - before;
        assert!(phrase.abs() < 3.0, "phrase {phrase} dB over");
        assert!(after.abs() < 2.0, "after it {after} dB over");
    }

    /// The first word of a recording plays at the lift the last one ended with,
    /// and a pause before it at none.
    #[test]
    fn recording_starts_from_the_last_lift() {
        let lifted = |expected_db| {
            let mut evener = Evener::new(SR);
            evener.set(0.64, false);
            evener.expect_lift_db(expected_db);
            for _ in 0..SR as usize {
                evener.hear(0.0, 0.0);
            }
            assert_eq!(evener.lift_db(), None);
            for sample in voice(0.16, -32.0) {
                evener.hear(sample, sample);
            }
            evener.lift_db().unwrap()
        };
        assert_eq!(lifted(0.0), 0.0);
        let near_last = lifted(12.0);
        assert!((3.0..=12.0).contains(&near_last), "{near_last} dB");
        assert!(lifted(f32::NAN).abs() < 0.01);
    }

    /// The ride asked for whole brings a voice to the target at a share of 0,
    /// where nothing presses it.
    #[test]
    fn whole_ride_needs_no_share() {
        let input = voice(12.0, -40.0);
        let mut evener = Evener::new(SR);
        evener.set(0.0, true);
        for &sample in &input {
            evener.hear(sample, sample);
        }
        assert_eq!(evener.pressed_db, 0.0);
        let mut shared = Evener::new(SR);
        shared.set(WHOLE_SHARE, false);
        for &sample in &input {
            shared.hear(sample, sample);
        }
        assert_eq!(evener.lift_db(), shared.lift_db());
    }

    /// Breaths and keys, which have no pitch, and silence leave the lift where
    /// the voice left it.
    #[test]
    fn only_a_voice_moves_the_lift() {
        let mut next = random();
        let noise: Vec<f32> = (0..SR as usize).map(|_| next()).collect();
        let breaths = syllables(4.0, -22.0, |n| noise[n % noise.len()]);
        for between in [breaths, vec![0.0; 4 * SR as usize]] {
            let mut evener = Evener::new(SR);
            evener.set(0.64, false);
            for sample in voice(6.0, -30.0) {
                evener.hear(sample, sample);
            }
            let lift_db = evener.lift_db().unwrap();
            assert!(lift_db > 6.0, "{lift_db} dB");
            for sample in between {
                evener.hear(sample, sample);
            }
            assert!((evener.lift_db().unwrap() - lift_db).abs() < 0.5);
        }
    }

    /// Noise 20 dB under a soft voice ends no louder than [`MOST_NOISE_LUFS`].
    #[test]
    fn lift_leaves_the_noise_low() {
        let mut next = random();
        let input: Vec<f32> = voice(10.0, -36.0)
            .into_iter()
            .map(|sample| sample + db_to_gain(-62.0) * next())
            .collect();
        let mut evener = Evener::new(SR);
        evener.set(0.64, false);
        for &sample in &input {
            evener.hear(sample, sample);
        }
        // Uniform noise is 4.8 dB under its peak; the weighting adds under 4 dB.
        assert!(
            (8.0..18.0).contains(&evener.lift_db().unwrap()),
            "{}",
            evener.lift_db().unwrap()
        );
    }

    #[test]
    fn off_changes_nothing() {
        let input = voice(1.0, -12.0);
        assert_eq!(evened(0.0, &input), input);
        let mut evener = Evener::new(SR);
        evener.set(1.0, false);
        for &sample in &voice(5.0, -12.0) {
            evener.hear(sample, sample);
        }
        evener.set(0.0, false);
        for _ in 0..SR as usize * 4 {
            evener.hear(0.0, 0.0);
        }
        assert!(evener.idle());
    }

    /// The undo hears the voice from its start, or joins 5 s later.
    #[test]
    fn undo_recovers_the_voice() {
        for (peak_db, joined) in [(-30.0, 0.0), (-6.0, 0.0), (-30.0, 5.0), (-6.0, 5.0)] {
            let input = voice(20.0, peak_db);
            let mut evener = Evener::new(SR);
            evener.set(0.9, false);
            let mut undo = EvenUndo::new(SR, 0.9);
            undo.set_later_volume(0.5);
            let mut recovered = Vec::new();
            for (n, &sample) in input.iter().enumerate() {
                let played = sample * evener.gain();
                evener.hear(sample, sample);
                if n >= (joined * SR) as usize {
                    undo.set_lift_db(evener.lift_db().unwrap_or(0.0));
                    recovered.push(undo.process(played * 0.5) / 0.5);
                }
            }
            let last = (10.0 * SR) as usize;
            let wrong =
                rms_db(&recovered[recovered.len() - last..]) - rms_db(&input[input.len() - last..]);
            assert!(
                wrong.abs() < 0.1,
                "{peak_db} dBFS joined at {joined} s: {wrong} dB off"
            );
        }
    }
}
