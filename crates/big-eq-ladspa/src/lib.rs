//! LADSPA wrappers around BigEq's parametric bands: `big_eq`, the twelve
//! points on two channels (an output's equalizer); `big_eq_mono`, the same
//! on one (a microphone's); and `big_correction`, the per-channel
//! correction of an output. Each takes a preamp, then for every band its
//! kind, frequency, Q and gain, named as [`BAND_PORTS`] names them.
//!
//! WirePlumber's `processing.lua` loads them into the converter of each
//! device as nodes of the graphs in `configs/wireplumber/80-bigsound.conf.in`.
//! The C-ABI scaffolding lives in `ladspa-wrapper`.

use big_eq::correction;
use big_eq::parametric::{BAND_PORTS, Band, KIND, Kind, PREAMP_PORT, Parametric, Ranges};
use big_eq::{POINTS, RANGES, equalizer};
use ladspa_wrapper::{Descriptor, Plugin, Port, PortTable, Ports, c_ulong, c_void};

/// The number of ports of a plugin with `bands` bands on `channels`
/// channels: the preamp, four per band, then the audio in and out.
const fn port_count(bands: usize, channels: usize) -> usize {
    1 + 4 * bands + 2 * channels
}

/// The first audio port: the inputs, then the outputs.
const fn audio_port(bands: usize) -> usize {
    1 + 4 * bands
}

/// The ports of a plugin of `B` bands within `ranges`, then `audio`.
const fn port_list<const N: usize, const B: usize>(ranges: Ranges, audio: &[Port]) -> [Port; N] {
    let mut ports = [Port::audio_input(c"Input"); N];
    let (preamp, freq, q, gain) = (ranges.preamp_db, ranges.freq_hz, ranges.q, ranges.gain_db);
    ports[0] = Port::control(PREAMP_PORT, preamp.min, preamp.max, preamp.default);
    let mut band = 0;
    while band < B {
        let names = BAND_PORTS[band];
        let first = 1 + 4 * band;
        ports[first] = Port::control(names[0], KIND.min, KIND.max, KIND.default);
        ports[first + 1] = Port::control(names[1], freq.min, freq.max, freq.default);
        ports[first + 2] = Port::control(names[2], q.min, q.max, q.default);
        ports[first + 3] = Port::control(names[3], gain.min, gain.max, gain.default);
        band += 1;
    }
    let mut index = 0;
    while index < audio.len() {
        ports[audio_port(B) + index] = audio[index];
        index += 1;
    }
    ports
}

const STEREO: [Port; 4] = [
    Port::audio_input(c"Input_L"),
    Port::audio_input(c"Input_R"),
    Port::audio_output(c"Output_L"),
    Port::audio_output(c"Output_R"),
];
const MONO: [Port; 2] = [Port::audio_input(c"Input"), Port::audio_output(c"Output")];

const EQ_PORTS: usize = port_count(POINTS, 2);
const EQ_MONO_PORTS: usize = port_count(POINTS, 1);
const CORRECTION_PORTS: usize = port_count(correction::BANDS, 1);

static EQ_TABLE: PortTable<EQ_PORTS> =
    PortTable::new(port_list::<EQ_PORTS, POINTS>(RANGES, &STEREO));
static EQ_MONO_TABLE: PortTable<EQ_MONO_PORTS> =
    PortTable::new(port_list::<EQ_MONO_PORTS, POINTS>(RANGES, &MONO));
static CORRECTION_TABLE: PortTable<CORRECTION_PORTS> = PortTable::new(port_list::<
    CORRECTION_PORTS,
    { correction::BANDS },
>(correction::RANGES, &MONO));

static EQ: Descriptor = ladspa_wrapper::descriptor::<Instance<2, POINTS>, EQ_PORTS>(
    7782,
    c"big_eq",
    c"BigEq - twelve-point parametric equalizer",
    &EQ_TABLE,
);
static EQ_MONO: Descriptor = ladspa_wrapper::descriptor::<Instance<1, POINTS>, EQ_MONO_PORTS>(
    7785,
    c"big_eq_mono",
    c"BigEq - twelve-point parametric equalizer, one channel",
    &EQ_MONO_TABLE,
);
static CORRECTION: Descriptor =
    ladspa_wrapper::descriptor::<Instance<1, { correction::BANDS }>, CORRECTION_PORTS>(
        7784,
        c"big_correction",
        c"BigSound correction - preamp and 16 parametric bands, one channel",
        &CORRECTION_TABLE,
    );

/// The preamp and the bands as the ports hold them, each value its port's
/// default while unconnected; the processor clamps them.
///
/// # Safety
/// As for [`Plugin::run`].
unsafe fn controls<const N: usize, const B: usize>(
    ports: &Ports<N>,
    ranges: Ranges,
) -> (f32, [Band; B]) {
    // SAFETY: the host keeps the control ports live through `run`.
    let read = |port: usize, default: f64| unsafe { ports.control(port, default as f32) };
    let preamp = read(0, ranges.preamp_db.default);
    let bands = std::array::from_fn(|band| {
        let first = 1 + 4 * band;
        Band {
            kind: Kind::from_control(read(first, KIND.default)),
            freq_hz: read(first + 1, ranges.freq_hz.default),
            q: read(first + 2, ranges.q.default),
            gain_db: read(first + 3, ranges.gain_db.default),
        }
    });
    (preamp, bands)
}

/// The audio ports of `C` channels after `B` bands: inputs, then outputs.
const fn audio<const C: usize, const B: usize>() -> ([usize; C], [usize; C]) {
    let mut inputs = [0; C];
    let mut outputs = [0; C];
    let mut channel = 0;
    while channel < C {
        inputs[channel] = audio_port(B) + channel;
        outputs[channel] = audio_port(B) + C + channel;
        channel += 1;
    }
    (inputs, outputs)
}

/// One plugin of `B` bands on `C` channels.
struct Instance<const C: usize, const B: usize> {
    processor: Parametric<C, B>,
    ranges: Ranges,
    /// The preamp and bands last handed to the processor.
    last: Option<(f32, [Band; B])>,
}

impl<const C: usize, const B: usize> Instance<C, B> {
    /// # Safety
    /// As for [`Plugin::run`].
    unsafe fn play<const N: usize>(&mut self, ports: &Ports<N>, n: usize, reset: bool) {
        // SAFETY: as for this function.
        let now = unsafe { controls::<N, B>(ports, self.ranges) };
        if self.last != Some(now) {
            self.processor.set(now.0, &now.1);
            self.last = Some(now);
        }
        if reset {
            self.processor.reset();
        }
        let (inputs, outputs) = audio::<C, B>();
        // SAFETY: the host keeps the audio ports live for `n` samples through `run`.
        unsafe {
            ports.process(inputs, outputs, n, |frame| {
                *frame = self.processor.process(*frame);
            });
        }
    }

    /// # Safety
    /// As for [`Plugin::run`].
    unsafe fn copy<const N: usize>(ports: &Ports<N>, n: usize) {
        let (inputs, outputs) = audio::<C, B>();
        // SAFETY: the host keeps the audio ports live for `n` samples through `run`.
        unsafe { ports.copy(inputs, outputs, n, [1.0; C]) };
    }
}

impl Plugin<EQ_PORTS> for Instance<2, POINTS> {
    fn new(sample_rate: f32) -> Self {
        Self {
            processor: equalizer(sample_rate),
            ranges: RANGES,
            last: None,
        }
    }

    unsafe fn run(&mut self, ports: &Ports<EQ_PORTS>, n: usize, reset: bool) {
        // SAFETY: as for this function.
        unsafe { self.play(ports, n, reset) };
    }

    unsafe fn pass_through(ports: &Ports<EQ_PORTS>, n: usize) {
        // SAFETY: as for this function.
        unsafe { Self::copy(ports, n) };
    }
}

impl Plugin<EQ_MONO_PORTS> for Instance<1, POINTS> {
    fn new(sample_rate: f32) -> Self {
        Self {
            processor: equalizer(sample_rate),
            ranges: RANGES,
            last: None,
        }
    }

    unsafe fn run(&mut self, ports: &Ports<EQ_MONO_PORTS>, n: usize, reset: bool) {
        // SAFETY: as for this function.
        unsafe { self.play(ports, n, reset) };
    }

    unsafe fn pass_through(ports: &Ports<EQ_MONO_PORTS>, n: usize) {
        // SAFETY: as for this function.
        unsafe { Self::copy(ports, n) };
    }
}

impl Plugin<CORRECTION_PORTS> for Instance<1, { correction::BANDS }> {
    fn new(sample_rate: f32) -> Self {
        Self {
            processor: correction::processor(sample_rate),
            ranges: correction::RANGES,
            last: None,
        }
    }

    unsafe fn run(&mut self, ports: &Ports<CORRECTION_PORTS>, n: usize, reset: bool) {
        // SAFETY: as for this function.
        unsafe { self.play(ports, n, reset) };
    }

    unsafe fn pass_through(ports: &Ports<CORRECTION_PORTS>, n: usize) {
        // SAFETY: as for this function.
        unsafe { Self::copy(ports, n) };
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn ladspa_descriptor(index: c_ulong) -> *const c_void {
    // SAFETY: every descriptor listed is a static of this crate.
    unsafe { ladspa_wrapper::descriptor_or_null(index, &[&EQ, &CORRECTION, &EQ_MONO]) }
}
