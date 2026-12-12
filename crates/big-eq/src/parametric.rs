//! Parametric bands after a preamp: each band a peak or a shelf with its own
//! frequency, width (Q) and gain. BigEq's points and the per-channel
//! correction both run on it.
//!
//! Every value ramps with the 20 ms time constant of BigSound's controls:
//! the preamp and the gains in dB, the frequency in octaves and the width
//! in its logarithm, so a point dragged across the graph glides. A moving
//! band's coefficients follow every [`UPDATE_SAMPLES`] samples and its
//! filter state carries over. A band that changes kind ramps to 0 dB, where
//! every kind is an identity, takes the new kind there and ramps back. With
//! the preamp at 0 dB and every band settled at 0 dB or off, the audio
//! passes untouched and no filter runs.

use big_bass::biquad::{Angle, INPUT_LIMIT, WideBiquads, WideCoeffs, finite_clamp};
use big_bass::control::Control;
use big_bass::smooth::Smoothed;
use std::ffi::CStr;

/// Coefficients follow the ramps this often. At 32 samples, as for
/// frequency ramps elsewhere, a 3 dB ramp at 3 kHz doubles the output's
/// largest second difference; at 8 it stays at the steady signal's.
pub const UPDATE_SAMPLES: u32 = 8;

/// The kind of a band as a control: 0 off, 1 peaking, 2 low shelf, 3 high
/// shelf.
pub const KIND: Control = Control::new(0.0, 3.0, 0.0);

/// The LADSPA port of the preamp.
pub const PREAMP_PORT: &CStr = c"preamp";

/// The LADSPA ports of each band, for as many bands as a plugin has: kind,
/// frequency, Q and gain.
pub const BAND_PORTS: [[&CStr; 4]; 16] = [
    [c"1 kind", c"1 freq", c"1 q", c"1 gain"],
    [c"2 kind", c"2 freq", c"2 q", c"2 gain"],
    [c"3 kind", c"3 freq", c"3 q", c"3 gain"],
    [c"4 kind", c"4 freq", c"4 q", c"4 gain"],
    [c"5 kind", c"5 freq", c"5 q", c"5 gain"],
    [c"6 kind", c"6 freq", c"6 q", c"6 gain"],
    [c"7 kind", c"7 freq", c"7 q", c"7 gain"],
    [c"8 kind", c"8 freq", c"8 q", c"8 gain"],
    [c"9 kind", c"9 freq", c"9 q", c"9 gain"],
    [c"10 kind", c"10 freq", c"10 q", c"10 gain"],
    [c"11 kind", c"11 freq", c"11 q", c"11 gain"],
    [c"12 kind", c"12 freq", c"12 q", c"12 gain"],
    [c"13 kind", c"13 freq", c"13 q", c"13 gain"],
    [c"14 kind", c"14 freq", c"14 q", c"14 gain"],
    [c"15 kind", c"15 freq", c"15 q", c"15 gain"],
    [c"16 kind", c"16 freq", c"16 q", c"16 gain"],
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Off,
    Peaking,
    LowShelf,
    HighShelf,
}

impl Kind {
    /// The kind a control value names, clamped into [`KIND`] and rounded;
    /// off for one not finite.
    pub fn from_control(value: f32) -> Self {
        let value = KIND.sanitize(value).round();
        if value == 1.0 {
            Self::Peaking
        } else if value == 2.0 {
            Self::LowShelf
        } else if value == 3.0 {
            Self::HighShelf
        } else {
            Self::Off
        }
    }

    pub const fn control(self) -> f64 {
        match self {
            Self::Off => 0.0,
            Self::Peaking => 1.0,
            Self::LowShelf => 2.0,
            Self::HighShelf => 3.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Band {
    pub kind: Kind,
    /// A peak's center, a shelf's corner.
    pub freq_hz: f32,
    /// A peak's bandwidth or a shelf's slope, as the cookbook's Q.
    pub q: f32,
    pub gain_db: f32,
}

impl Band {
    /// The band's filter at its own gain; an identity while off.
    pub fn coeffs(self, sample_rate: f32) -> WideCoeffs {
        let (freq, q, gain) = (self.freq_hz, self.q, self.gain_db);
        match self.kind {
            Kind::Off => WideCoeffs::PASSTHROUGH,
            Kind::Peaking => WideCoeffs::peaking(sample_rate, freq, q, gain),
            Kind::LowShelf => WideCoeffs::low_shelf(sample_rate, freq, q, gain),
            Kind::HighShelf => WideCoeffs::high_shelf(sample_rate, freq, q, gain),
        }
    }

    /// The gain the band settles at: none while off.
    fn settled_gain(self) -> f32 {
        if self.kind == Kind::Off {
            0.0
        } else {
            self.gain_db
        }
    }
}

/// The values a processor's controls take.
#[derive(Clone, Copy, Debug)]
pub struct Ranges {
    pub freq_hz: Control,
    pub q: Control,
    pub gain_db: Control,
    pub preamp_db: Control,
}

impl Ranges {
    /// `band` with each value clamped to its range.
    pub(crate) fn band(&self, band: Band) -> Band {
        Band {
            kind: band.kind,
            freq_hz: self.freq_hz.sanitize(band.freq_hz),
            q: self.q.sanitize(band.q),
            gain_db: self.gain_db.sanitize(band.gain_db),
        }
    }
}

/// The summed response of a preamp and bands, as they run at one sample
/// rate: the coefficients are computed once, each frequency costs one
/// logarithm.
#[derive(Clone, Debug)]
pub struct Response {
    sample_rate: f32,
    preamp_db: f64,
    bands: Vec<WideCoeffs>,
}

impl Response {
    pub fn new(sample_rate: f32, preamp_db: f32, bands: &[Band]) -> Self {
        Self {
            sample_rate,
            preamp_db: f64::from(preamp_db),
            bands: bands
                .iter()
                .filter(|band| band.settled_gain() != 0.0)
                .map(|band| band.coeffs(sample_rate))
                .collect(),
        }
    }

    /// The gain in dB at `freq`.
    pub fn db_at(&self, freq: f32) -> f64 {
        let angle = Angle::of(self.sample_rate, freq);
        let power: f64 = self.bands.iter().map(|band| band.power(&angle)).product();
        self.preamp_db + 10.0 * power.log10()
    }
}

fn db_to_gain(db: f32) -> f32 {
    10.0_f32.powf(db / 20.0)
}

#[derive(Clone, Copy, Debug)]
struct BandState<const C: usize> {
    /// The band asked for.
    target: Band,
    /// The kind the filter runs.
    kind: Kind,
    gain_db: Smoothed,
    octaves: Smoothed,
    log_q: Smoothed,
    filter: WideBiquads<C>,
}

impl<const C: usize> BandState<C> {
    fn new(sample_rate: f32, band: Band) -> Self {
        let ramp = |value: f32| Smoothed::stepping(sample_rate, value, UPDATE_SAMPLES);
        Self {
            target: band,
            kind: band.kind,
            gain_db: ramp(band.settled_gain()),
            octaves: ramp(band.freq_hz.log2()),
            log_q: ramp(band.q.ln()),
            filter: WideBiquads::new(band.coeffs(sample_rate)),
        }
    }

    /// Whether the band changes nothing: settled at 0 dB.
    fn is_silent(&self) -> bool {
        self.gain_db.is_settled() && self.gain_db.value() == 0.0
    }

    fn is_settled(&self) -> bool {
        self.gain_db.is_settled() && self.octaves.is_settled() && self.log_q.is_settled()
    }

    /// The band as the ramps have it now.
    fn now(&self) -> Band {
        Band {
            kind: self.kind,
            freq_hz: self.octaves.value().exp2(),
            q: self.log_q.value().exp(),
            gain_db: self.gain_db.value(),
        }
    }

    /// Ramps toward the target: straight there while its shape holds or the
    /// band is at 0 dB, which takes the new shape at once; else to 0 dB
    /// first. A frequency or width that `change` glides to is part of the
    /// shape only for [`ShapeChange::Fade`].
    fn aim(&mut self, change: ShapeChange) {
        let target = self.target;
        let (octaves, log_q) = (target.freq_hz.log2(), target.q.ln());
        let glide = change == ShapeChange::Glide;
        if glide {
            self.octaves.set(octaves);
            self.log_q.set(log_q);
        }
        let holds = target.kind == self.kind
            && (glide || (octaves == self.octaves.value() && log_q == self.log_q.value()));
        if target.kind == Kind::Off || holds {
            self.gain_db.set(target.settled_gain());
        } else if self.gain_db.value() == 0.0 {
            self.kind = target.kind;
            self.octaves = self.octaves.landed_at(octaves);
            self.log_q = self.log_q.landed_at(log_q);
            self.gain_db.set(target.gain_db);
        } else {
            self.gain_db.set(0.0);
        }
    }

    /// Advances the ramps one step of [`UPDATE_SAMPLES`] and follows them
    /// with the coefficients; whether the band filters.
    fn tick(&mut self, sample_rate: f32, change: ShapeChange) -> bool {
        if self.is_settled() {
            return !self.is_silent();
        }
        self.gain_db.tick();
        self.octaves.tick();
        self.log_q.tick();
        if self.is_silent() {
            // At 0 dB the filter holds about 1e-6 of the signal, which is
            // dropped, and the band lands where it was headed.
            self.octaves.snap();
            self.log_q.snap();
            self.filter = WideBiquads::new(WideCoeffs::PASSTHROUGH);
            self.aim(change);
            if self.is_silent() {
                return false;
            }
        }
        self.filter.set_coeffs(self.now().coeffs(sample_rate));
        true
    }
}

/// How a band takes another frequency or width.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShapeChange {
    /// Glides there: a point dragged on the graph.
    Glide,
    /// Fades to 0 dB, takes it there and fades back: a correction loaded
    /// in place of another, whose bands have nothing to do with the last.
    Fade,
}

/// A preamp and `B` bands on `C` channels, the same on each.
#[derive(Debug)]
pub struct Parametric<const C: usize, const B: usize> {
    sample_rate: f32,
    ranges: Ranges,
    change: ShapeChange,
    /// The preamp's linear gain, ramped every sample: a step in it would
    /// step the whole signal.
    preamp: Smoothed,
    bands: [BandState<C>; B],
    /// The bands that filter, as of the last step of the ramps: the first
    /// `active` of `order`, lowest first.
    order: [usize; B],
    active: usize,
    /// The bands were set since the last step of the ramps, which says
    /// which filter.
    pending: bool,
    /// Samples until the ramps take their next step.
    countdown: u32,
    /// The preamp and every band are settled at 0 dB: audio passes
    /// untouched.
    flat: bool,
    /// The bands set are points the curve passes through, each run by the
    /// section [`crate::sections::solve`] finds (see [`Self::through_points`]).
    points: bool,
    /// The section gains last solved, where the next solve starts.
    solved: [f32; B],
}

impl<const C: usize, const B: usize> Parametric<C, B> {
    /// Every band off and the preamp at 0 dB.
    ///
    /// # Panics
    /// For a sample rate outside 8000..=768000 Hz.
    pub fn new(sample_rate: f32, ranges: Ranges, change: ShapeChange) -> Self {
        assert!(
            sample_rate.is_finite() && (8000.0..=768000.0).contains(&sample_rate),
            "unsupported sample rate"
        );
        let off = Band {
            kind: Kind::Off,
            freq_hz: ranges.freq_hz.default as f32,
            q: ranges.q.default as f32,
            gain_db: 0.0,
        };
        Self {
            sample_rate,
            ranges,
            change,
            preamp: Smoothed::new(sample_rate, 1.0),
            bands: [BandState::new(sample_rate, off); B],
            order: [0; B],
            active: 0,
            pending: false,
            countdown: UPDATE_SAMPLES,
            flat: true,
            points: false,
            solved: [0.0; B],
        }
    }

    /// The processor with each band set taken as a point its curve passes
    /// through.
    #[must_use]
    pub fn through_points(mut self) -> Self {
        self.points = true;
        self
    }

    /// The preamp and the bands, each value clamped to its range; they ramp
    /// over ~20 ms. Points out of the sections' reach keep the closest
    /// curve the solve found.
    pub fn set(&mut self, preamp_db: f32, bands: &[Band; B]) {
        let preamp_db = self.ranges.preamp_db.sanitize(preamp_db);
        self.preamp.set(db_to_gain(preamp_db));
        let mut bands = bands.map(|band| self.ranges.band(band));
        if self.points {
            bands = crate::sections::solve(self.sample_rate, &bands, &self.solved).bands;
            self.solved = bands.map(|band| band.gain_db);
        }
        for (state, band) in self.bands.iter_mut().zip(bands) {
            state.target = band;
            state.aim(self.change);
        }
        self.pending = true;
        self.flat = false;
    }

    /// Clears the audio state and lands every ramp on its target.
    pub fn reset(&mut self) {
        self.preamp.snap();
        for state in &mut self.bands {
            *state = BandState::new(self.sample_rate, state.target);
        }
        self.list_active(|state| !state.is_silent());
        self.pending = false;
        self.flat = self.active == 0 && self.preamp.value() == 1.0;
        self.countdown = UPDATE_SAMPLES;
    }

    /// The bands `filters` says filter, in [`Self::order`].
    fn list_active(&mut self, mut filters: impl FnMut(&mut BandState<C>) -> bool) {
        self.active = 0;
        for (index, state) in self.bands.iter_mut().enumerate() {
            if filters(state) {
                self.order[self.active] = index;
                self.active += 1;
            }
        }
    }

    #[inline]
    pub fn process(&mut self, frame: [f32; C]) -> [f32; C] {
        let frame = frame.map(|x| finite_clamp(x, 0.0, -INPUT_LIMIT, INPUT_LIMIT));
        if self.flat {
            return frame;
        }
        self.countdown -= 1;
        if self.countdown == 0 {
            self.countdown = UPDATE_SAMPLES;
            let (rate, change) = (self.sample_rate, self.change);
            self.list_active(|state| state.tick(rate, change));
            self.pending = false;
        }
        let preamp = self.preamp.tick();
        if self.active == 0 && !self.pending && self.preamp.is_settled() && preamp == 1.0 {
            self.flat = true;
            return frame;
        }
        let mut wide = frame.map(|x| f64::from(x * preamp));
        for &index in &self.order[..self.active] {
            wide = self.bands[index].filter.process(wide);
        }
        wide.map(|x| x as f32)
    }
}
