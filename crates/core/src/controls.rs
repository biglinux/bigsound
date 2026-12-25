//! The controls of BigSound's filter graphs: their public names and the
//! internal LADSPA controls each sets, defaults, ranges, the depth alias,
//! and the values a device's graph takes.
use crate::correction::Channel;
use crate::heads::VOICINGS;
use big_bass::control::{Control, hrtf};
use big_eq::parametric::{Band, Kind};
use big_eq::{LISTEN_POINTS, POINT_FREQ_HZ, POINT_GAIN_DB, POINT_Q, POINTS, PREAMP_DB};
use std::collections::HashMap;

/// Public alias → (internal LADSPA control IDs, range and default).
///
/// Each module crate owns the range and default of its controls; the
/// defaults are the **BigSound** profile's, the values of
/// `crates/core/data/profiles/00-default.json` and of the graph in
/// `configs/wireplumber/80-bigsound.conf.in`, which every graph starts from.
pub const PARAMS: &[(&str, &[&str], Control)] = &[
    (
        "bigbass:target_freq",
        &["bigbass:target_freq"],
        big_bass::TARGET_FREQ,
    ),
    ("bigbass:drive", &["bigbass:drive"], big_bass::DRIVE),
    ("bigbass:mix", &["bigbass:mix"], big_bass::MIX),
    (BASS_BOOST, &[BASS_BOOST], big_bass::BOOST_DB),
    (CUT_DRY_LOWS, &[CUT_DRY_LOWS], big_bass::CUT_DRY_LOWS),
    (
        "bigbass:loudness_db",
        &["bigbass:loudness_db"],
        big_bass::LOUDNESS_DB,
    ),
    (
        "bigclarity:target_freq",
        &["bigclarity:target_freq"],
        big_clarity::TARGET_FREQ,
    ),
    (
        "bigclarity:drive",
        &["bigclarity:drive"],
        big_clarity::DRIVE,
    ),
    ("bigclarity:mix", &["bigclarity:mix"], big_clarity::MIX),
    ("bigspace:width", &["bigspace:width"], big_space::WIDTH),
    (
        "bigspace:bass_keep_hz",
        &["bigspace:bass_keep_hz"],
        big_space::BASS_KEEP_HZ,
    ),
    ("bigspace:mix", &["bigspace:mix"], big_space::MIX),
    ("bigcross:amount", &["bigcross:amount"], big_cross::AMOUNT),
    (
        "bigcross:cutoff_hz",
        &["bigcross:cutoff_hz"],
        big_cross::CUTOFF_HZ,
    ),
    (
        "bigcross:delay_us",
        &["bigcross:delay_us"],
        big_cross::DELAY_US,
    ),
    (HRTF_MODE, &HRTF_GAINS, HRTF),
    (HRTF_AMOUNT, &HRTF_GAINS, hrtf::AMOUNT),
    (VOICE, &VOICE_PORTS, VOICE_SHARE),
    // The angle chooses the impulse responses a graph loads, not a graph
    // control (see `reconcile::device_entry`).
    (AZIMUTH, &[], hrtf::AZIMUTH),
    (ELEVATION, &[], hrtf::ELEVATION),
    (POINT_CONTROLS[0][0], &[POINT_PORTS[0][0]], point_freq(0)),
    (POINT_CONTROLS[0][1], &[POINT_PORTS[0][1]], point_q(0)),
    (POINT_CONTROLS[0][2], &[POINT_PORTS[0][2]], POINT_GAIN_DB),
    (POINT_CONTROLS[1][0], &[POINT_PORTS[1][0]], point_freq(1)),
    (POINT_CONTROLS[1][1], &[POINT_PORTS[1][1]], point_q(1)),
    (POINT_CONTROLS[1][2], &[POINT_PORTS[1][2]], POINT_GAIN_DB),
    (POINT_CONTROLS[2][0], &[POINT_PORTS[2][0]], point_freq(2)),
    (POINT_CONTROLS[2][1], &[POINT_PORTS[2][1]], point_q(2)),
    (POINT_CONTROLS[2][2], &[POINT_PORTS[2][2]], POINT_GAIN_DB),
    (POINT_CONTROLS[3][0], &[POINT_PORTS[3][0]], point_freq(3)),
    (POINT_CONTROLS[3][1], &[POINT_PORTS[3][1]], point_q(3)),
    (POINT_CONTROLS[3][2], &[POINT_PORTS[3][2]], POINT_GAIN_DB),
    (POINT_CONTROLS[4][0], &[POINT_PORTS[4][0]], point_freq(4)),
    (POINT_CONTROLS[4][1], &[POINT_PORTS[4][1]], point_q(4)),
    (POINT_CONTROLS[4][2], &[POINT_PORTS[4][2]], POINT_GAIN_DB),
    (POINT_CONTROLS[5][0], &[POINT_PORTS[5][0]], point_freq(5)),
    (POINT_CONTROLS[5][1], &[POINT_PORTS[5][1]], point_q(5)),
    (POINT_CONTROLS[5][2], &[POINT_PORTS[5][2]], POINT_GAIN_DB),
    (POINT_CONTROLS[6][0], &[POINT_PORTS[6][0]], point_freq(6)),
    (POINT_CONTROLS[6][1], &[POINT_PORTS[6][1]], point_q(6)),
    (POINT_CONTROLS[6][2], &[POINT_PORTS[6][2]], POINT_GAIN_DB),
    (POINT_CONTROLS[7][0], &[POINT_PORTS[7][0]], point_freq(7)),
    (POINT_CONTROLS[7][1], &[POINT_PORTS[7][1]], point_q(7)),
    (POINT_CONTROLS[7][2], &[POINT_PORTS[7][2]], POINT_GAIN_DB),
    (POINT_CONTROLS[8][0], &[POINT_PORTS[8][0]], point_freq(8)),
    (POINT_CONTROLS[8][1], &[POINT_PORTS[8][1]], point_q(8)),
    (POINT_CONTROLS[8][2], &[POINT_PORTS[8][2]], POINT_GAIN_DB),
    (POINT_CONTROLS[9][0], &[POINT_PORTS[9][0]], point_freq(9)),
    (POINT_CONTROLS[9][1], &[POINT_PORTS[9][1]], point_q(9)),
    (POINT_CONTROLS[9][2], &[POINT_PORTS[9][2]], POINT_GAIN_DB),
    (POINT_CONTROLS[10][0], &[POINT_PORTS[10][0]], point_freq(10)),
    (POINT_CONTROLS[10][1], &[POINT_PORTS[10][1]], point_q(10)),
    (POINT_CONTROLS[10][2], &[POINT_PORTS[10][2]], POINT_GAIN_DB),
    (POINT_CONTROLS[11][0], &[POINT_PORTS[11][0]], point_freq(11)),
    (POINT_CONTROLS[11][1], &[POINT_PORTS[11][1]], point_q(11)),
    (POINT_CONTROLS[11][2], &[POINT_PORTS[11][2]], POINT_GAIN_DB),
    // The preamp follows the points (see `auto_preamp`).
    (AUTO_VOLUME, &[PREAMP], AUTO),
    (LEGACY_LEVEL, &[LEGACY_LEVEL], COMPRESSOR),
    (LEVEL, &[LEVEL], EVEN_VOLUME),
    (TARGET_LUFS.0, &[TARGET_LUFS.0], big_loud::TARGET_LUFS),
    (NIGHT, &[NIGHT], big_loud::NIGHT),
    (
        "bigloud:ceiling_db",
        &["bigloud:ceiling_db"],
        big_loud::CEILING_DB,
    ),
    ("bigloud:mix", &["bigloud:mix"], big_loud::MIX),
    (
        "bigloud:release_ms",
        &["bigloud:release_ms"],
        OUTPUT_RELEASE,
    ),
    (LIMITER, &[LIMITER], OUTPUT_LIMITER),
];

pub use big_eq::POINT_CONTROLS;

/// The graph controls of [`POINT_CONTROLS`], the plugin's ports.
const POINT_PORTS: [[&str; 3]; POINTS] = [
    ["bigeq:1 freq", "bigeq:1 q", "bigeq:1 gain"],
    ["bigeq:2 freq", "bigeq:2 q", "bigeq:2 gain"],
    ["bigeq:3 freq", "bigeq:3 q", "bigeq:3 gain"],
    ["bigeq:4 freq", "bigeq:4 q", "bigeq:4 gain"],
    ["bigeq:5 freq", "bigeq:5 q", "bigeq:5 gain"],
    ["bigeq:6 freq", "bigeq:6 q", "bigeq:6 gain"],
    ["bigeq:7 freq", "bigeq:7 q", "bigeq:7 gain"],
    ["bigeq:8 freq", "bigeq:8 q", "bigeq:8 gain"],
    ["bigeq:9 freq", "bigeq:9 q", "bigeq:9 gain"],
    ["bigeq:10 freq", "bigeq:10 q", "bigeq:10 gain"],
    ["bigeq:11 freq", "bigeq:11 q", "bigeq:11 gain"],
    ["bigeq:12 freq", "bigeq:12 q", "bigeq:12 gain"],
];

/// The six bands BigEq had before it had points, by their controls: a low
/// shelf at 100 Hz, peaks at 300 Hz, 1, 3 and 6 kHz and a high shelf at
/// 12 kHz, each adding its gain to the others'.
pub(crate) const LEGACY_EQUALIZER: [(&str, Band); 6] = [
    ("bigeq:low", legacy_band(Kind::LowShelf, 100.0, 0.707)),
    ("bigeq:300", legacy_band(Kind::Peaking, 300.0, 1.0)),
    ("bigeq:1k", legacy_band(Kind::Peaking, 1000.0, 1.0)),
    ("bigeq:3k", legacy_band(Kind::Peaking, 3000.0, 1.0)),
    ("bigeq:6k", legacy_band(Kind::Peaking, 6000.0, 1.0)),
    ("bigeq:high", legacy_band(Kind::HighShelf, 12000.0, 0.707)),
];

const fn legacy_band(kind: Kind, freq_hz: f32, q: f32) -> Band {
    Band {
        kind,
        freq_hz,
        q,
        gain_db: 0.0,
    }
}

/// The point gains that play the six bands at `gain` (each by its control,
/// 0 dB where it has none): every point the level of their summed curve at
/// its frequency, within the points' range.
pub(crate) fn legacy_points(gain: impl Fn(&str) -> Option<f64>) -> [(&'static str, f64); POINTS] {
    let bands = LEGACY_EQUALIZER.map(|(name, band)| Band {
        gain_db: gain(name).unwrap_or(0.0) as f32,
        ..band
    });
    let old = big_eq::parametric::Response::new(48000.0, 0.0, &bands);
    std::array::from_fn(|index| {
        let level = old.db_at(LISTEN_POINTS[index].freq_hz);
        let clamped = f64::from(POINT_GAIN_DB.sanitize(level as f32));
        (POINT_CONTROLS[index][2], (clamped * 10.0).round() / 10.0)
    })
}

/// BigBass's bass shelf, which a profile from before it plays at 0 dB.
pub(crate) const BASS_BOOST: &str = "bigbass:boost_db";
/// Night mode: loud bursts come down while dialogue stays in front; 1 is on.
pub const NIGHT: &str = "bigloud:night";
/// Even volume: how close BigLoud brings what plays to its loudness target.
pub const LEVEL: &str = "bigloud:level";
/// What Even volume was before it was [`LEVEL`]: BigLoud's compressor with
/// its makeup, which an output no longer runs.
pub(crate) const LEGACY_LEVEL: &str = "bigloud:amount";
/// Even volume's loudness target, and where state saved before it was a
/// control starts it.
pub(crate) const TARGET_LUFS: (&str, f64) = ("bigloud:target_lufs", -16.0);
/// Even volume on an output, starting where the BigSound profile has it.
const EVEN_VOLUME: Control = Control::new(big_loud::LEVEL.min, big_loud::LEVEL.max, 0.4);
/// BigLoud's compressor on an output: off unless set by hand.
const COMPRESSOR: Control = Control::new(big_loud::AMOUNT.min, big_loud::AMOUNT.max, 0.0);

/// Whether the equalizer lowers its preamp by the loudness its points add
/// (see [`auto_preamp`]): 1 on, 0 off.
pub const AUTO_VOLUME: &str = "bigeq:auto_volume";
const AUTO: Control = Control::new(0.0, 1.0, 0.0);
/// The equalizer's preamp, which only [`AUTO_VOLUME`] sets.
const PREAMP: &str = "bigeq:preamp";

/// Point `index`'s frequency control, starting where
/// [`big_eq::LISTEN_POINTS`] puts it.
const fn point_freq(index: usize) -> Control {
    let default = LISTEN_POINTS[index].freq_hz as f64;
    Control::new(POINT_FREQ_HZ.min, POINT_FREQ_HZ.max, default)
}

/// Point `index`'s width control, starting at its width in
/// [`big_eq::LISTEN_POINTS`], rounded to the thousandth it is written with.
const fn point_q(index: usize) -> Control {
    let default = (LISTEN_POINTS[index].q as f64 * 1000.0).round() / 1000.0;
    Control::new(POINT_Q.min, POINT_Q.max, default)
}

/// The points `controls` (complete, see [`with_defaults`]) set.
pub fn listen_points(controls: &HashMap<String, f64>) -> [Band; POINTS] {
    std::array::from_fn(|index| {
        let [freq, q, gain] = POINT_CONTROLS[index];
        Band {
            kind: LISTEN_POINTS[index].kind,
            freq_hz: controls[freq] as f32,
            q: controls[q] as f32,
            gain_db: controls[gain] as f32,
        }
    })
}

/// The preamp that takes back the loudness `points` add, never more than
/// they add: they then change the tone and not the volume, and BigLoud's
/// limiter has less to catch. Loudness is read as BS.1770 does, over pink
/// noise, so a bass boost costs less than a boost where the ear is keen.
pub fn auto_preamp(points: &[Band; POINTS]) -> f64 {
    let added = big_eq::loudness_added_db(points);
    (-added.max(0.0)).max(PREAMP_DB.min)
}

/// The limiter release every graph played before it was a control: state
/// saved before then keeps it.
pub(crate) const FIXED_RELEASE: (&str, f64) = ("bigloud:release_ms", 50.0);

/// 0 off, 1 and 3 separated, 2 intense: the voicing of the HRTF path,
/// whose set the graph loads (see [`hrtf_voicing`]). 1 is the Soft depth,
/// which plays the separated set with less of it (see [`SOFT_AMOUNT`]).
pub(crate) const HRTF_MODE: &str = "bighrtf:mode";
/// The range of [`HRTF_MODE`]; the BigSound profile plays separated, the
/// Natural depth.
const HRTF: Control = Control::new(0.0, 3.0, 3.0);
/// How much of the HRTF path plays against the dry one while a voicing
/// is on (see [`hrtf::blend_gains`]).
pub(crate) const HRTF_AMOUNT: &str = "bighrtf:amount";
/// The angle of the virtual speakers, snapped to the grid of [`hrtf`].
pub(crate) const AZIMUTH: &str = "bighrtf:azimuth";
pub(crate) const ELEVATION: &str = "bighrtf:elevation";
/// Whether BigLoud's limiter is on: 1 on, 0 off.
pub const LIMITER: &str = "bigloud:limiter";
/// BigLoud's limiter on an output: off unless set by hand, since holding
/// the peaks took the impact out of loud tracks; a Bluetooth output holds it
/// on (see `bigsound.device-caps`).
const OUTPUT_LIMITER: Control = Control::new(big_loud::LIMITER.min, big_loud::LIMITER.max, 0.0);
/// The limiter release on an output: at 50 ms a sustained bass that keeps
/// the limiter working distorts less than half as much as at 10 ms.
const OUTPUT_RELEASE: Control =
    Control::new(big_loud::RELEASE_MS.min, big_loud::RELEASE_MS.max, 50.0);
/// Whether BigBass cuts the lows of the dry signal: 1 on, 0 off.
pub(crate) const CUT_DRY_LOWS: &str = "bigbass:cut_dry_lows";
/// How much of the headphone voicing's own curve plays, 0 to 1, while the
/// HRTF plays the intense or the separated set.
pub const VOICE: &str = "bighrtf:voice";
const VOICE_SHARE: Control = Control::new(0.0, 1.0, 0.0);
/// The headphone voicing's curve at the points of [`LISTEN_POINTS`]: the
/// part of the reference timbre that `scripts/make-hrir.py` (`MONO_DB`)
/// leaves out of the intense and separated sets, played after the blend.
const VOICE_CURVE_DB: [f64; POINTS] = [
    -2.9, -2.5, -1.2, 1.2, 2.4, 2.5, 4.4, 2.1, 2.0, 0.5, 0.1, 0.0,
];
/// The gain of each point of `bigvoice`, BigEq's instance that plays that
/// curve. Its preamp stays at 0 dB: taking back the loudness the curve adds
/// made the voicing sound less immersive, and the limiter holds the peaks.
const VOICE_PORTS: [&str; POINTS] = [
    "bigvoice:1 gain",
    "bigvoice:2 gain",
    "bigvoice:3 gain",
    "bigvoice:4 gain",
    "bigvoice:5 gain",
    "bigvoice:6 gain",
    "bigvoice:7 gain",
    "bigvoice:8 gain",
    "bigvoice:9 gain",
    "bigvoice:10 gain",
    "bigvoice:11 gain",
    "bigvoice:12 gain",
];
pub(crate) const HRTF_GAINS: [&str; 14] = [
    "hrtf_l:Gain 1",
    "hrtf_l:Gain 2",
    "hrtf_l:Gain 3",
    "hrtf_l:Gain 4",
    "hrtf_l:Gain 5",
    "hrtf_l:Gain 6",
    "hrtf_l:Gain 7",
    "hrtf_r:Gain 1",
    "hrtf_r:Gain 2",
    "hrtf_r:Gain 3",
    "hrtf_r:Gain 4",
    "hrtf_r:Gain 5",
    "hrtf_r:Gain 6",
    "hrtf_r:Gain 7",
];

/// The set HRTF `mode` plays, a name of [`crate::heads::VOICINGS`], and its
/// blend constants; `None` when the mode plays none.
pub(crate) fn hrtf_voicing(mode: f64) -> Option<(&'static str, &'static hrtf::Voicing)> {
    match mode {
        2.0 => Some((VOICINGS[0], &hrtf::INTENSE)),
        1.0 | 3.0 => Some((VOICINGS[1], &hrtf::SEPARATED)),
        _ => None,
    }
}

/// Gains of each mixer's inputs at HRTF `mode` and `amount`: the dry path
/// (delayed to the set's alignment), then the set from the left and right
/// speaker, then the sets of the side and rear speakers, which only the
/// graph of a headphone shown as 7.1 feeds.
pub(crate) fn hrtf_gains(mode: f64, amount: f64) -> [f64; 7] {
    let Some((_, voicing)) = hrtf_voicing(mode) else {
        return [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
    };
    let (dry, wet) = hrtf::blend_gains(voicing, amount);
    let around = hrtf::surround_gain(voicing, amount);
    [dry, wet, wet, around, around, around, around]
}

/// The internal control values that set `public` to its value in
/// `controls`, validated and complete: the HRTF gains follow the mode and
/// the amount together.
pub(crate) fn internal_values(
    public: &str,
    controls: &HashMap<String, f64>,
) -> Vec<(&'static str, f64)> {
    let internals = resolve_internal(public).unwrap_or_default();
    if public == AUTO_VOLUME {
        let on = controls[AUTO_VOLUME] > 0.5;
        let preamp = if on {
            auto_preamp(&listen_points(controls))
        } else {
            0.0
        };
        vec![(PREAMP, preamp)]
    } else if public == VOICE {
        voice_values(controls)
    } else if public == HRTF_MODE || public == HRTF_AMOUNT {
        let gains = hrtf_gains(controls[HRTF_MODE], controls[HRTF_AMOUNT]);
        internals
            .iter()
            .zip(gains.iter().cycle())
            .map(|(&internal, &gain)| (internal, gain))
            .collect()
    } else {
        internals
            .iter()
            .map(|&internal| (internal, controls[public]))
            .collect()
    }
}

/// `bigvoice`'s gains for `controls`: [`VOICE`]'s share of the headphone
/// curve while the HRTF plays a voicing, none while it is off.
fn voice_values(controls: &HashMap<String, f64>) -> Vec<(&'static str, f64)> {
    let share = if hrtf_voicing(controls[HRTF_MODE]).is_some() {
        controls[VOICE]
    } else {
        0.0
    };
    // Adding 0 turns the -0 of a cut times no share into 0.
    let gains = VOICE_CURVE_DB.iter().map(|gain| gain * share + 0.0);
    VOICE_PORTS.iter().copied().zip(gains).collect()
}

/// The internal LADSPA controls public control `name` sets; `None` for a
/// name that is no control.
pub fn resolve_internal(name: &str) -> Option<&'static [&'static str]> {
    PARAMS
        .iter()
        .find(|(public, _, _)| *public == name)
        .map(|(_, internals, _)| *internals)
}

/// Public alias over the HRTF mode: 0 Off, 1 Soft, 2 Natural, 3 Intense;
/// Soft and Natural play the separated voicing, Intense the intense one
/// (see `DEPTH_MODES`). Profiles hold the controls it sets, never the alias.
pub const DEPTH: &str = "depth";

/// The [`HRTF_MODE`] of each depth. The modes keep their numbers, which
/// saved profiles hold.
const DEPTH_MODES: [f64; 4] = [0.0, 1.0, 3.0, 2.0];

/// The crossfeed, which no depth plays: Soft played it before it played a
/// voicing.
const CROSSFEED: &str = "bigcross:amount";

/// The HRTF amount of the Soft depth: the separated voicing with more of
/// the direct sound.
const SOFT_AMOUNT: f64 = 0.3;

/// The controls that set the depth to `value`, or `None` outside 0..=3. The
/// value rounds to a whole depth, as the HRTF mode does. Every depth turns
/// the crossfeed off. Soft, Natural and Intense are presets of the HRTF
/// stage: their voicing with the speakers at [`hrtf::INTENSE_AZIMUTH`], the
/// elevation kept, and their amount, 0.3 for Soft and the default for the
/// other two.
pub fn depth_controls(value: f64) -> Option<HashMap<String, f64>> {
    let rounded = value.round();
    if !(0.0..=3.0).contains(&rounded) {
        return None;
    }
    let mode = DEPTH_MODES[rounded as usize];
    let mut set = HashMap::from([(CROSSFEED.to_string(), 0.0), (HRTF_MODE.to_string(), mode)]);
    if mode > 0.0 {
        let amount = if mode == 1.0 {
            SOFT_AMOUNT
        } else {
            hrtf::AMOUNT.default
        };
        set.insert(AZIMUTH.to_string(), hrtf::INTENSE_AZIMUTH);
        set.insert(HRTF_AMOUNT.to_string(), amount);
    }
    Some(set)
}

/// The depth whose HRTF mode `controls` play. Crossfeed without an HRTF
/// mode, a Soft saved before, reads as Soft, so that Off still turns it off.
pub fn depth(controls: &HashMap<String, f64>) -> f64 {
    let mode = controls[HRTF_MODE];
    if mode == 0.0 && controls[CROSSFEED] > 0.0 {
        return 1.0;
    }
    DEPTH_MODES
        .iter()
        .position(|&depth_mode| depth_mode == mode)
        .map_or(0.0, |depth| depth as f64)
}

/// The range of control `name`, its module's.
pub(crate) fn parameter_range(name: &str) -> Option<(f64, f64)> {
    PARAMS
        .iter()
        .find(|(public, _, _)| *public == name)
        .map(|(_, _, control)| (control.min, control.max))
}

/// The value a control takes, or `None` outside its finite range. The HRTF
/// mode rounds to a whole mode; the azimuth and the elevation snap to the
/// nearest angle of the grid; a switch is 1 above 0.5, else 0, so the
/// plugin, which reads any value above 0 as on, plays what status says.
pub fn control_value(name: &str, value: f64) -> Option<f64> {
    // Adding 0.0 turns a rounded -0.0 into 0.0.
    let value = if name == HRTF_MODE {
        value.round() + 0.0
    } else {
        value
    };
    if !value.is_finite()
        || !parameter_range(name).is_some_and(|(low, high)| (low..=high).contains(&value))
    {
        return None;
    }
    Some(match name {
        AZIMUTH => hrtf::snap(&hrtf::AZIMUTHS, value),
        ELEVATION => hrtf::snap(&hrtf::ELEVATIONS, value),
        LIMITER | CUT_DRY_LOWS | AUTO_VOLUME if value > 0.5 => 1.0,
        LIMITER | CUT_DRY_LOWS | AUTO_VOLUME => 0.0,
        _ => value,
    })
}

/// The internal control values of every control in `controls`, which is
/// complete (see [`with_defaults`]).
pub(crate) fn all_values(controls: &HashMap<String, f64>) -> Vec<(&'static str, f64)> {
    let mut values = Vec::new();
    for (public, _, _) in PARAMS {
        // The mode's entry sets the gains both share.
        if *public != HRTF_AMOUNT {
            values.extend(internal_values(public, controls));
        }
    }
    values
}

/// The two instances of the correction label, left and right channel (see
/// [`crate::correction`]).
pub const CORRECTION_NODES: [&str; 2] = ["correction_l", "correction_r"];

/// The internal controls of [`CORRECTION_NODES`] for `channels`. Flat, only
/// each preamp and band gain at 0 dB: the bands settle silent whatever
/// shape they hold.
pub(crate) fn correction_values(channels: Option<&[Channel; 2]>) -> Vec<(String, f64)> {
    use big_eq::correction::{BAND_PORTS, Band, PREAMP_PORT};
    let port = |node: &str, name: &std::ffi::CStr| {
        format!("{node}:{}", name.to_str().expect("ASCII port names"))
    };
    let mut values = Vec::new();
    for (side, node) in CORRECTION_NODES.iter().enumerate() {
        let channel = channels.map(|channels| &channels[side]);
        values.push((
            port(node, PREAMP_PORT),
            channel.map_or(0.0, |channel| channel.preamp_db),
        ));
        for (band, [kind, freq, q, gain]) in BAND_PORTS.iter().enumerate() {
            let Some(channel) = channel else {
                values.push((port(node, gain), 0.0));
                continue;
            };
            let off = Band::OFF;
            let (kind_value, freq_value, q_value, gain_value) = match channel.filters.get(band) {
                Some(filter) => (
                    filter.kind.control(),
                    filter.freq_hz,
                    filter.q,
                    filter.gain_db,
                ),
                None => (
                    off.kind.control(),
                    f64::from(off.freq_hz),
                    f64::from(off.q),
                    0.0,
                ),
            };
            values.push((port(node, kind), kind_value));
            values.push((port(node, freq), freq_value));
            values.push((port(node, q), q_value));
            values.push((port(node, gain), gain_value));
        }
    }
    values
}

/// The controls every graph starts from, with `params` over them.
pub fn with_defaults(params: &HashMap<String, f64>) -> HashMap<String, f64> {
    let mut controls: HashMap<String, f64> = PARAMS
        .iter()
        .map(|(name, _, control)| (name.to_string(), control.default))
        .collect();
    controls.extend(params.iter().map(|(name, value)| (name.clone(), *value)));
    controls
}

#[cfg(test)]
mod tests {
    #![expect(
        clippy::disallowed_methods,
        reason = "tests read only files they made, the repository holds or /proc shows"
    )]
    use super::*;

    /// Guards: regression: the Headphones profile plays, in its voicing's
    /// own equalizer, the curve its equalizer held before (oracle: that
    /// profile's points as the release before shipped them), with its own
    /// equalizer flat and the voicing's preamp at 0 dB, as that release's
    /// was; Soft plays it too, and Off plays it flat.
    #[test]
    fn headphone_voicing_holds_its_curve() {
        const BEFORE: [f64; POINTS] = [
            -2.9, -2.5, -1.2, 1.2, 2.4, 2.5, 4.4, 2.1, 2.0, 0.5, 0.1, 0.0,
        ];
        let profile = &crate::profiles::bundled_profiles()["Headphones"];
        let mut controls = with_defaults(&profile.params);
        let values = |controls: &HashMap<String, f64>| -> HashMap<&str, f64> {
            all_values(controls).into_iter().collect()
        };
        let played = values(&controls);
        for (index, before) in BEFORE.iter().enumerate() {
            let number = index + 1;
            assert_eq!(played[format!("bigvoice:{number} gain").as_str()], *before);
            assert_eq!(played[format!("bigeq:{number} gain").as_str()], 0.0);
        }
        assert_eq!(played.get("bigvoice:preamp"), None);
        controls.insert(HRTF_MODE.into(), 1.0);
        assert_eq!(values(&controls), played, "Soft plays the curve too");
        controls.insert(HRTF_MODE.into(), 0.0);
        let flat = values(&controls);
        assert!(VOICE_PORTS.iter().all(|port| flat[port] == 0.0));
    }

    /// The depth alias, from the specification: Off turns the HRTF stage
    /// off; Soft, Natural and Intense set the separated, separated and
    /// intense voicings at 47°, keep the elevation, and set the amount to
    /// 0.3, 0.5 and 0.5. Every depth turns the crossfeed off.
    #[test]
    fn depth_presets_set_voicing_and_angle() {
        let mut from = with_defaults(&HashMap::new());
        from.insert(AZIMUTH.into(), 60.0);
        from.insert(ELEVATION.into(), 15.0);
        from.insert("bigcross:amount".into(), 0.4);
        // (depth, amount before, mode, azimuth, amount set)
        let table = [
            (0.0, 0.75, 0.0, None, None),
            (1.0, 0.0, 1.0, Some(47.0), Some(0.3)),
            (1.0, 0.75, 1.0, Some(47.0), Some(0.3)),
            (2.0, 0.0, 3.0, Some(47.0), Some(0.5)),
            (2.0, 0.75, 3.0, Some(47.0), Some(0.5)),
            (3.0, 0.3, 2.0, Some(47.0), Some(0.5)),
        ];
        for (value, amount, mode, azimuth, amount_set) in table {
            from.insert(HRTF_AMOUNT.into(), amount);
            let set = depth_controls(value).unwrap();
            let row = format!("depth {value} from amount {amount}");
            assert_eq!(set[HRTF_MODE], mode, "{row}");
            assert_eq!(set["bigcross:amount"], 0.0, "{row}");
            assert_eq!(set.get(AZIMUTH).copied(), azimuth, "{row}");
            assert_eq!(set.get(HRTF_AMOUNT).copied(), amount_set, "{row}");
            assert!(!set.contains_key(ELEVATION), "{row}");
            let mut after = from.clone();
            after.extend(set);
            assert_eq!(depth(&after), value, "{row}");
        }
        assert_eq!(depth_controls(2.6).unwrap()[HRTF_MODE], 2.0);
        // The crossfeed Soft played before: Soft until Off turns it off.
        let mut crossfeed = from.clone();
        crossfeed.insert(HRTF_MODE.into(), 0.0);
        assert_eq!(depth(&crossfeed), 1.0);
        crossfeed.extend(depth_controls(0.0).unwrap());
        assert_eq!(depth(&crossfeed), 0.0);
        for value in [f64::NAN, f64::INFINITY, -0.6, 3.5] {
            assert!(depth_controls(value).is_none(), "{value}");
        }
    }

    /// The grid of the specification: azimuth 15 to 45 and 50 to 90 in
    /// steps of 5, and 47; the elevations SADIE II measures in -20..40. A
    /// value halfway between two points takes the lower one.
    #[test]
    fn angles_snap_to_the_grid() {
        let table = [
            (AZIMUTH, 15.0, Some(15.0)),
            (AZIMUTH, 17.5, Some(15.0)),
            (AZIMUTH, 17.6, Some(20.0)),
            (AZIMUTH, 33.0, Some(35.0)),
            (AZIMUTH, 46.0, Some(45.0)),
            (AZIMUTH, 46.1, Some(47.0)),
            (AZIMUTH, 48.5, Some(47.0)),
            (AZIMUTH, 48.6, Some(50.0)),
            (AZIMUTH, 88.0, Some(90.0)),
            (AZIMUTH, 90.0, Some(90.0)),
            (AZIMUTH, 14.9, None),
            (AZIMUTH, 90.1, None),
            (AZIMUTH, f64::NAN, None),
            (ELEVATION, -15.0, Some(-15.0)),
            (ELEVATION, -7.5, Some(-15.0)),
            (ELEVATION, -7.4, Some(0.0)),
            (ELEVATION, 5.0, Some(0.0)),
            (ELEVATION, 22.5, Some(15.0)),
            (ELEVATION, 30.0, Some(30.0)),
            (ELEVATION, -15.1, None),
            (ELEVATION, 30.1, None),
            (ELEVATION, f64::INFINITY, None),
        ];
        for (name, value, snapped) in table {
            assert_eq!(control_value(name, value), snapped, "{name} {value}");
        }
        assert_eq!(control_value(HRTF_AMOUNT, 0.3), Some(0.3));
        assert_eq!(control_value(HRTF_AMOUNT, 1.1), None);
    }

    /// A switch saved between 0 and 1 plays as status reads it: on above
    /// 0.5, where the plugin alone would read on above 0.
    #[test]
    fn switches_are_whole() {
        for name in [LIMITER, CUT_DRY_LOWS, AUTO_VOLUME] {
            for (value, played) in [(0.0, 0.0), (0.25, 0.0), (0.5, 0.0), (0.75, 1.0), (1.0, 1.0)] {
                assert_eq!(control_value(name, value), Some(played), "{name} {value}");
            }
        }
    }

    #[test]
    fn invalid_controls_are_rejected() {
        for value in [f64::NAN, f64::INFINITY, -0.1, 1.1] {
            assert_eq!(control_value("bigloud:amount", value), None);
        }
        assert_eq!(control_value("unknown", 0.5), None);
    }

    #[test]
    fn hrtf_mode_rounds_to_mixer_gains() {
        assert_eq!(control_value(HRTF_MODE, 1.4), Some(1.0));
        assert_eq!(control_value(HRTF_MODE, 2.6), Some(3.0));
        assert_eq!(control_value(HRTF_MODE, 3.6), None);
        assert!(control_value(HRTF_MODE, -0.4).unwrap().is_sign_positive());
        // The whole HRTF path, as every graph played before the amount.
        let mut controls = with_defaults(&HashMap::new());
        controls.insert(HRTF_AMOUNT.into(), 1.0);
        // Every voicing plays through inputs 2 and 3, from the set the
        // graph loads for it, and the speakers around through 4 to 7, at
        // the level of the whole HRTF path.
        let level = |voicing: &hrtf::Voicing| voicing.power.sqrt();
        for (mode, playing, voicing, around) in [
            (0.0, "1", None, 0.0),
            (1.0, "23", Some("separated"), level(&hrtf::SEPARATED)),
            (2.0, "23", Some("intense"), level(&hrtf::INTENSE)),
            (3.0, "23", Some("separated"), level(&hrtf::SEPARATED)),
        ] {
            controls.insert(HRTF_MODE.into(), mode);
            assert_eq!(hrtf_voicing(mode).map(|(name, _)| name), voicing);
            let gains = internal_values(HRTF_AMOUNT, &controls);
            assert_eq!(gains, internal_values(HRTF_MODE, &controls));
            assert_eq!(gains.len(), 14);
            for (internal, gain) in gains {
                let input = internal.chars().last().unwrap();
                let wanted = match input {
                    '4'..='7' => around,
                    _ if playing.contains(input) => 1.0,
                    _ => 0.0,
                };
                assert!((gain - wanted).abs() < 1e-9, "mode {mode} {internal}");
            }
        }
        // No HRTF path: the dry one alone, whatever the voicing.
        controls.insert(HRTF_AMOUNT.into(), 0.0);
        for mode in [1.0, 2.0, 3.0] {
            assert_eq!(hrtf_gains(mode, 0.0)[..3], [1.0, 0.0, 0.0]);
        }
        controls.insert("bigeq:3_gain".into(), -12.0);
        assert_eq!(
            internal_values("bigeq:3_gain", &controls),
            [("bigeq:3 gain", -12.0)]
        );
        assert!(internal_values(AZIMUTH, &controls).is_empty());
        assert_eq!(control_value("bigeq:10_gain", 20.5), None);
    }

    /// The `<node>:<control>` values of the `control` blocks in section
    /// `section` of the WirePlumber configuration, sorted.
    fn configured_controls(config: &str, section: &str) -> Vec<(String, f64)> {
        let start = config
            .find(&format!("\n{section} = {{"))
            .unwrap_or_else(|| panic!("no section {section}"));
        let body = &config[start + 1..];
        let body = &body[..body.find("\n}").unwrap()];
        let mut graph = Vec::new();
        let (mut node, mut in_control) = ("", false);
        for line in body.lines().map(str::trim) {
            if let Some(name) = line.strip_prefix("name") {
                node = name.trim_start().trim_start_matches('=').trim();
            } else if line.starts_with("control") {
                in_control = true;
            } else if line == "}" {
                in_control = false;
            } else if in_control {
                let (control, value) = line.split_once('=').unwrap();
                let control = control.trim().trim_matches('"');
                graph.push((format!("{node}:{control}"), value.trim().parse().unwrap()));
            }
        }
        graph.sort_by(|a, b| a.0.cmp(&b.0));
        graph
    }

    /// The limiter graph of Original sound on Bluetooth holds what BigLoud
    /// holds on a Bluetooth output with the compressor off: the limiter
    /// within the bounds of `bigsound.device-caps` for `bluez5`, the rest at
    /// the defaults. The bounds keep the ceiling at most at -1.5 dBTP,
    /// where AAC stops clipping, and the limiter on.
    #[test]
    fn limiter_graph_holds_bluetooth_ceiling() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../configs/wireplumber/80-bigsound.conf.in"
        );
        let config = std::fs::read_to_string(path).unwrap();
        let caps: HashMap<String, crate::metadata::Caps> = config
            .split_once("\nbigsound.device-caps = ")
            .and_then(|(_, rest)| rest.split_once("\n}\n"))
            .map(|(body, _)| serde_json::from_str(&format!("{body}\n}}")).unwrap())
            .expect("a bigsound.device-caps section");
        let bluetooth = &caps["bluez5"];
        assert_eq!(bluetooth.hold("bigloud:ceiling_db", 0.0), -1.5);
        assert_eq!(bluetooth.hold(LIMITER, 0.0), 1.0);
        // The limiter graph evens nothing: Even volume and the compressor off.
        let limiter_only = with_defaults(&HashMap::from([
            (LEGACY_LEVEL.into(), 0.0),
            (LEVEL.into(), 0.0),
        ]));
        let mut wanted: Vec<(String, f64)> = all_values(&limiter_only)
            .into_iter()
            .filter(|(internal, _)| internal.starts_with("bigloud:"))
            .map(|(internal, value)| (internal.to_string(), bluetooth.hold(internal, value)))
            .collect();
        wanted.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(
            configured_controls(&config, "bigsound.limiter-graph"),
            wanted
        );
    }

    /// The graph WirePlumber loads starts every control where an entry
    /// would set it from the defaults: the values in its `control` blocks
    /// are the BigSound profile's, as the modules own them.
    #[test]
    fn graph_config_starts_at_defaults() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../configs/wireplumber/80-bigsound.conf.in"
        );
        let config = std::fs::read_to_string(path).unwrap();
        let graph = configured_controls(&config, "bigsound.filter-graph");
        let mut wanted: Vec<(String, f64)> = all_values(&with_defaults(&HashMap::new()))
            .into_iter()
            .map(|(internal, value)| (internal.to_string(), value))
            .collect();
        // The dry paths' delay, which no entry sets: DRY_DELAY
        // samples at 48 kHz and half a sample, as PipeWire truncates it to
        // whole samples at the graph rate.
        let dry_delay = (hrtf::DRY_DELAY as f64 + 0.5) / 48000.0;
        for node in ["hrtf_dry_l", "hrtf_dry_r"] {
            wanted.push((format!("{node}:Delay (s)"), dry_delay));
        }
        // The kind of each equalizer point, which no entry sets, the
        // places of the voicing's points, which stay those of an output,
        // and the voicing's preamp at 0 dB.
        wanted.push(("bigvoice:preamp".to_string(), 0.0));
        for (index, point) in LISTEN_POINTS.iter().enumerate() {
            let number = index + 1;
            wanted.push((format!("bigeq:{number} kind"), point.kind.control()));
            wanted.push((format!("bigvoice:{number} kind"), point.kind.control()));
            wanted.push((format!("bigvoice:{number} freq"), point_freq(index).default));
            wanted.push((format!("bigvoice:{number} q"), point_q(index).default));
        }
        // The correction starts flat, as a device without one renders it.
        wanted.extend(correction_values(None));
        wanted.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(graph, wanted);
        // processing.lua loads the files of the grid's angles, and names
        // the graph above with the default angle.
        let numbers = |key: &str| -> Vec<f64> {
            let line = config
                .lines()
                .map(str::trim)
                .find_map(|line| line.strip_prefix(key)?.trim().strip_prefix('='))
                .unwrap_or_else(|| panic!("{key} in bigsound.hrtf-angles"));
            line.trim()
                .trim_matches(['[', ']'])
                .split_whitespace()
                .map(|value| value.parse().unwrap())
                .collect()
        };
        assert_eq!(numbers("azimuths"), hrtf::AZIMUTHS);
        assert_eq!(numbers("elevations"), hrtf::ELEVATIONS);
        assert_eq!(numbers("azimuth "), [hrtf::AZIMUTH.default]);
        assert_eq!(numbers("elevation "), [hrtf::ELEVATION.default]);
        // Its four convolvers hold the set of the default mode's voicing.
        let (voicing, _) = hrtf_voicing(HRTF.default).unwrap();
        let template = format!(
            "sadie-d2-az{}-el{}-{voicing}.wav",
            hrtf::AZIMUTH.default,
            hrtf::ELEVATION.default
        );
        assert_eq!(config.matches(&template).count(), 4);
        assert_eq!(config.matches("sadie-d2-az").count(), 4);
    }
}
