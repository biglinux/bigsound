//! What the microphones' graphs play, rendered from the settings into the
//! keys of BigSound's `bigsound-devices` mirror that `processing.lua` reads:
//! the `microphone` switch, the `capture` entry every microphone without
//! an entry of its own plays, the `echo-cancel` entry of what the echo
//! canceler `processing.lua` loads is asked, the `leveling` entry of the
//! microphones the automatic volume follows, and the `voice-filter` entry
//! of the Voice filter (see [`super::voice_filter`]). The keys and the graph are described where
//! they are read: the head of `configs/wireplumber/scripts/bigsound/
//! processing.lua` and `bigsound.capture-graphs` in
//! `configs/wireplumber/80-bigsound.conf.in`, whose controls are what
//! [`every_microphone`] renders for the default settings.
//!
//! The microphone app is the only writer of these keys, `capture.<key>`
//! included: [`capture_writes`] writes one for each microphone with its
//! own chain in BigSound's files (see
//! [`crate::config::MicrophoneChain::over`]) and removes every other.
//!
//! Each setting maps onto a control of the graph:
//!
//! - the noise model and its strength, quiet pauses and silence floor onto
//!   `voice:`, as the old chain's denoiser took them, except its startup
//!   mute, which the graph's text holds at 0, and its voice gate, which
//!   mutes the pauses whenever the noise filter runs;
//! - Only my voice onto VoxLock in `voxlock:`, after the noise filter or in
//!   its place while it is off, which runs the voice gate on its `Raw` input
//!   (see `voxlock_controls`);
//! - the high-pass onto `hpf_pre:` and `hpf:` (5 Hz while off) and the
//!   volume gate onto PipeWire's builtin `noisegate` in `gate:` (see
//!   `gate_controls`), which only the Voice filter sets;
//! - the equalizer onto BigEq's twelve points in `voiceeq:` (see
//!   `equalizer_controls`);
//! - the compressor and gain safety onto BigLoud in `bigloud:` (see
//!   `loudness_controls`).

use std::collections::BTreeMap;

use bigsound_core::metadata::{
    CALIBRATING, ECHO_CANCEL, EVERY_MICROPHONE, FALLBACK, FOR_LEVELING, LEVELING,
    MICROPHONE_PREFIX, MICROPHONE_SWITCH, ORIGINAL_GRAPH, VOICE_FILTER, microphone_key,
};
use bigsound_core::microphone_leveling::leveled_by_default;
use serde_json::{Value, json};

use crate::config::{
    AppSettings, CompressorConfig, EchoMode, EqualizerConfig, GainSafety, GateConfig, NoiseModel,
    NoiseReductionConfig, VOICE_SENSITIVITY_MAX,
};
use crate::services::audio_monitor::BeforeEvening;
use big_eq::parametric::{BAND_PORTS, PREAMP_PORT};
use bigsound_core::microphone_chains::voice_bands;

/// The graph of BigSound's filters, in an entry's `graph`.
pub const VOICE_GRAPH: &str = "voice";

/// The voice graph of Only my voice while the noise filter is off, in an
/// entry's `model`.
pub const VOXLOCK_GRAPH: &str = "voxlock";

/// The voice graph of `model` with Only my voice after it.
fn chained_graph(model: NoiseModel) -> &'static str {
    match model {
        NoiseModel::Dfn3 => "dfn3-voxlock",
        NoiseModel::Dpdfnet => "dpdfnet-voxlock",
        NoiseModel::VoiceIsolator => "voice-isolator-voxlock",
        NoiseModel::VoiceIsolatorVulkan => "voice-isolator-vulkan-voxlock",
    }
}

/// What the voice graph `graph`, an entry's `model`, runs: its noise model,
/// none for VoxLock alone, and whether VoxLock runs. `None` for a name no
/// voice graph has.
#[must_use]
pub fn graph_parts(graph: &str) -> Option<(Option<NoiseModel>, bool)> {
    if graph == VOXLOCK_GRAPH {
        return Some((None, true));
    }
    NoiseModel::ALL.into_iter().find_map(|model| {
        if graph == model.word() {
            Some((Some(model), false))
        } else if graph == chained_graph(model) {
            Some((Some(model), true))
        } else {
            None
        }
    })
}

/// What a microphone with Only my voice on lacks to play it (see
/// [`crate::services::voice_print::missing`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Missing {
    Plugin,
    Voice,
}

impl Missing {
    /// The word its capture entry, and `capturing` after it, tell it by.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Self::Plugin => bigsound_core::metadata::FALLBACK_PLUGIN_MISSING,
            Self::Voice => bigsound_core::metadata::FALLBACK_VOICE_MISSING,
        }
    }
}

/// A Butterworth biquad; two in a row make the 24 dB/oct high-pass.
const HPF_Q: f64 = 0.707;
/// High-pass cutoff while the high-pass is off: below anything a
/// microphone records.
const HPF_OFF_HZ: f64 = 5.0;

/// Whether `settings` ask the microphone's graph for a filter. The automatic
/// volume asks for the graph without one (see [`entry_of`]).
#[must_use]
pub fn filter_wanted(settings: &AppSettings) -> bool {
    let nr = &settings.noise_reduction;
    !settings.mic_bypass
        && (nr.enabled
            || nr.only_my_voice
            || settings.equalizer.shapes_anything()
            || settings.compressor.enabled)
}

/// Whether `settings` ask for any microphone processing: a filter of the
/// graph, or the echo canceler in any mode but off.
#[must_use]
pub fn mic_chain_wanted(settings: &AppSettings) -> bool {
    filter_wanted(settings)
        || (!settings.mic_bypass && settings.echo_cancel.mode != EchoMode::Never)
}

/// Tear down every microphone setting in one go, for the master switch.
pub fn cascade_mic_off(settings: &mut AppSettings) {
    settings.noise_reduction.enabled = false;
    settings.noise_reduction.only_my_voice = false;
    settings.echo_cancel.mode = EchoMode::Never;
    settings.stereo.enabled = false;
    settings.equalizer.enabled = false;
    settings.compressor.enabled = false;
}

/// True when the denoiser attenuates. The node itself is in every graph.
#[must_use]
pub fn ai_node_in_mic_chain(settings: &AppSettings) -> bool {
    !settings.mic_bypass && settings.noise_reduction.enabled
}

/// Whether the graph [`every_microphone`] loads for `settings`, VoxLock
/// lacking `missing`, holds the denoiser: every graph but Only my voice
/// alone, and it attenuates by 0 dB while noise reduction is off.
#[must_use]
pub fn denoiser_in_graph(settings: &AppSettings, missing: Option<Missing>) -> bool {
    filter_wanted(settings)
        && (ai_node_in_mic_chain(settings)
            || !settings.noise_reduction.only_my_voice
            || missing.is_some())
}

/// The denoiser's control that gates on its estimate of the voice over
/// the noise.
const MIN_SNR_GATE: &str = "voice:Min SNR gate (dB)";

/// The most [`MIN_SNR_GATE`] holds while the echo canceler runs upstream,
/// where a harder gate only over-suppresses double-talk (review AEC-01 /
/// VOICE-01).
const MIN_SNR_GATE_AFTER_CANCELER_DB: f64 = -20.0;

/// The denoiser's control of its voice gate's depth.
const DENOISER_GATE_DEPTH: &str = "voice:Voice gate depth (dB)";

/// The selected denoiser's controls, its voice gate muting the pauses while
/// `gate`; off, it attenuates by 0 dB, which passes the input through.
fn denoiser_controls(settings: &AppSettings, gate: bool) -> Vec<(&'static str, f64)> {
    let nr = &settings.noise_reduction;
    let atten_db = if ai_node_in_mic_chain(settings) {
        nr.model.attenuation_db(nr.strength)
    } else {
        0.0
    };
    nr.attenuation_controls(atten_db, gate)
        .into_iter()
        .chain(nr.voice_gate_controls(gate))
        .collect()
}

/// VoxLock's controls: its voice gate listens on `Raw`, the microphone as
/// it arrives, which leads its input by `lead` samples, the delay of a
/// denoiser before it. In a chain it runs the gate in the denoiser's place,
/// whose look-ahead would add to the delay.
fn voxlock_controls(nr: &NoiseReductionConfig, lead: u32) -> [(&'static str, f64); 3] {
    [
        ("Raw lead (samples)", f64::from(lead)),
        ("Voice gate depth (dB)", nr.gate_depth(true)),
        (
            "Voice sensitivity (1 sensitive, 3 normal, 5 strict)",
            f64::from(nr.voice_sensitivity.clamp(1, VOICE_SENSITIVITY_MAX)),
        ),
    ]
}

/// The entry every microphone without one of its own plays: `original`
/// while the master switch is off, else the voice graph of the chosen
/// model, with VoxLock after it for Only my voice or alone while the noise
/// filter is off, with every control of [`params`] the graph has and
/// VoxLock's, and in `canceller` the controls that take other values while
/// the graph runs after the echo canceler. Only my voice while VoxLock lacks
/// `missing` plays without it, and the entry's [`FALLBACK`] tells which (see
/// [`Missing::word`]). The Voice Isolator plays as [`NoiseModel::played`]
/// says.
#[must_use]
pub fn every_microphone(settings: &AppSettings, missing: Option<Missing>) -> Value {
    let chosen = settings.noise_reduction.model;
    let model = chosen.played(ai_node_in_mic_chain(settings));
    if model == chosen {
        return entry_of(settings, missing);
    }
    let mut played = settings.clone();
    played.noise_reduction.model = model;
    entry_of(&played, missing)
}

/// [`every_microphone`] of `settings` whose model plays as chosen.
///
/// One that asks for no filter is marked [`FOR_LEVELING`]: the automatic volume
/// brings a voice to its loudness in the graph.
fn entry_of(settings: &AppSettings, missing: Option<Missing>) -> Value {
    if settings.mic_bypass {
        return json!({ "graph": ORIGINAL_GRAPH });
    }
    let nr = &settings.noise_reduction;
    let voice = !settings.mic_bypass && nr.only_my_voice;
    let fallback = missing.filter(|_| voice);
    let mut params = params(settings, ai_node_in_mic_chain(settings));
    let mut voxlock = |lead| {
        for (control, value) in voxlock_controls(nr, lead) {
            params.insert(format!("voxlock:{control}"), value);
        }
    };
    let model = if !voice || fallback.is_some() {
        nr.model.word()
    } else if ai_node_in_mic_chain(settings) {
        voxlock(nr.model.delay_samples());
        if nr.model.has_voice_gate() {
            params.insert(DENOISER_GATE_DEPTH.to_owned(), 0.0);
        }
        chained_graph(nr.model)
    } else {
        voxlock(0);
        params.retain(|key, _| !key.starts_with("voice:"));
        VOXLOCK_GRAPH
    };
    let mut canceler: BTreeMap<String, f64> = params
        .get(MIN_SNR_GATE)
        .map(|gate| {
            (
                MIN_SNR_GATE.to_owned(),
                gate.min(MIN_SNR_GATE_AFTER_CANCELER_DB),
            )
        })
        .into_iter()
        .collect();
    if let Some(points) = &settings.equalizer.canceled_points {
        let mut after = settings.equalizer.clone();
        after.points.clone_from(points);
        canceler.extend(
            equalizer_controls(&after)
                .into_iter()
                .filter(|(control, value)| params.get(control) != Some(value)),
        );
    }
    let mut entry = json!({
        "graph": VOICE_GRAPH,
        "model": model,
        "params": params,
        "canceller": canceler,
    });
    if let Some(missing) = fallback {
        entry[FALLBACK] = missing.word().into();
    }
    if !filter_wanted(settings) {
        entry[FOR_LEVELING] = true.into();
    }
    entry
}

/// The microphones whose automatic volume is not as
/// [`leveled_by_default`] has it, and whether it is on.
fn leveling(settings: &AppSettings) -> Value {
    let calibration = &settings.mic_calibration;
    calibration
        .devices
        .keys()
        .map(|name| (name, calibration.follows(name)))
        .filter(|(name, follows)| *follows != leveled_by_default(name))
        .map(|(name, follows)| (name.clone(), follows.into()))
        .collect::<serde_json::Map<_, _>>()
        .into()
}

/// What the echo canceler is asked: its mode, `off` while the
/// microphone's master switch is off.
#[must_use]
pub fn echo_request(settings: &AppSettings) -> Value {
    let echo = &settings.echo_cancel;
    let mode = if settings.mic_bypass {
        EchoMode::Never
    } else {
        echo.mode
    };
    json!({
        "mode": mode,
    })
}

/// The writes that bring the microphones' keys of `written`, the mirror's
/// entries now, in line with `settings` and `own`, what each microphone with
/// an entry of its own plays, by its key, each `(key, value)`, a `None`
/// value removing the key: the switch on, [`every_microphone`],
/// [`echo_request`], the Voice filter's [`super::voice_filter::request`],
/// and the entry of each microphone of `own` and of no other; `missing` is
/// what Only my voice lacks here. The entry of `calibrated`, a key of
/// `own`, carries [`CALIBRATING`], which the script echoes once it plays.
#[must_use]
pub fn capture_writes(
    written: &BTreeMap<String, String>,
    settings: &AppSettings,
    own: &BTreeMap<String, AppSettings>,
    missing: Option<Missing>,
    calibrated: Option<&str>,
) -> Vec<(String, Option<String>)> {
    let mut wanted: Vec<(String, Value)> = vec![
        (MICROPHONE_SWITCH.to_owned(), json!(1)),
        (
            EVERY_MICROPHONE.to_owned(),
            every_microphone(settings, missing),
        ),
        (ECHO_CANCEL.to_owned(), echo_request(settings)),
        (LEVELING.to_owned(), leveling(settings)),
        (
            VOICE_FILTER.to_owned(),
            super::voice_filter::request(settings),
        ),
    ];
    for (key, played) in own {
        let mut entry = every_microphone(played, missing);
        if calibrated == Some(key.as_str()) {
            entry[CALIBRATING] = json!(true);
        }
        wanted.push((microphone_key(key), entry));
    }
    let mut writes = Vec::new();
    for (key, value) in &wanted {
        let current = written
            .get(key)
            .and_then(|text| serde_json::from_str::<Value>(text).ok());
        if current.as_ref() != Some(value) {
            writes.push((key.clone(), Some(value.to_string())));
        }
    }
    for key in written.keys() {
        if key.starts_with(MICROPHONE_PREFIX) && !wanted.iter().any(|(own, _)| own == key) {
            writes.push((key.clone(), None));
        }
    }
    writes
}

/// Every control of the voice graph for `settings`, keyed
/// `<node>:<control>` as the graph names them, the denoiser's voice gate
/// muting the pauses while `voice_gate`.
#[must_use]
pub fn params(settings: &AppSettings, voice_gate: bool) -> BTreeMap<String, f64> {
    let mut params = BTreeMap::new();
    let mut put = |node: &str, controls: &[(&str, f64)]| {
        for (control, value) in controls {
            params.insert(format!("{node}:{control}"), *value);
        }
    };
    let hpf = if settings.hpf.enabled {
        f64::from(settings.hpf.frequency)
    } else {
        HPF_OFF_HZ
    };
    for node in ["hpf_pre", "hpf"] {
        put(node, &[("Freq", hpf), ("Q", HPF_Q)]);
    }
    put("voice", &denoiser_controls(settings, voice_gate));
    put("gate", &gate_controls(settings.gate));
    put(
        "bigloud",
        &loudness_controls(settings.compressor, settings.gain_safety),
    );
    params.extend(equalizer_controls(&settings.equalizer));
    params
}

/// The equalizer as BigEq's points in `voiceeq:`, at 0 dB while the
/// equalizer is off, and the preamp that takes back the loudness they add
/// while the automatic volume is on.
fn equalizer_controls(equalizer: &EqualizerConfig) -> Vec<(String, f64)> {
    let port =
        |name: &std::ffi::CStr| format!("voiceeq:{}", name.to_str().expect("ASCII port names"));
    let points = equalizer.effective_points();
    let bands = voice_bands(&points).expect("effective points are twelve");
    let preamp = if equalizer.auto_volume {
        -big_eq::loudness_added_db(&bands).max(0.0)
    } else {
        0.0
    };
    let mut controls = vec![(port(PREAMP_PORT), preamp)];
    for ((point, band), [kind, freq, q, gain]) in points.iter().zip(bands).zip(BAND_PORTS) {
        controls.push((port(kind), band.kind.control()));
        controls.push((port(freq), point.freq));
        controls.push((port(q), point.q));
        controls.push((port(gain), point.gain));
    }
    controls
}

/// The gate's slider as PipeWire's builtin `noisegate`: its threshold in dB
/// as both linear thresholds and its timings in seconds; off, both
/// thresholds are 0, which no level is under.
fn gate_controls(gate: GateConfig) -> [(&'static str, f64); 5] {
    let derived = gate.ladspa_controls();
    let threshold = if gate.enabled {
        10_f64.powf(derived.threshold_db / 20.0)
    } else {
        0.0
    };
    [
        ("Open Threshold", threshold),
        ("Close Threshold", threshold),
        ("Attack (s)", derived.attack_ms / 1000.0),
        ("Hold (s)", derived.hold_ms / 1000.0),
        ("Release (s)", derived.release_ms / 1000.0),
    ]
}

/// BigLoud's Even out for the compressor; 0 while off. The root gives the
/// middle of the slider most of the evening, as speech needs.
fn even_share(compressor: CompressorConfig) -> f64 {
    if !compressor.enabled || compressor.intensity.is_nan() {
        return 0.0;
    }
    0.9 * f64::from(compressor.intensity.clamp(0.0, 1.0)).sqrt()
}

/// Recovers the voice before `compressor` and the ride of the automatic volume
/// from what the voice graph plays at `sample_rate` on the microphone named
/// `node_name`.
pub(crate) fn even_undo(
    compressor: CompressorConfig,
    sample_rate: u32,
    node_name: &str,
) -> BeforeEvening {
    BeforeEvening::new(sample_rate as f32, even_share(compressor) as f32, node_name)
}

/// The compressor and gain safety as BigLoud: the slider as Even out, and gain
/// safety as its limiter. `processing.lua` turns its `ride` on where the
/// automatic volume is.
fn loudness_controls(compressor: CompressorConfig, safety: GainSafety) -> [(&'static str, f64); 6] {
    let limiter = match safety {
        GainSafety::Automatic => 1.0,
        GainSafety::Unrestricted => 0.0,
    };
    [
        ("amount", 0.0),
        ("even", even_share(compressor)),
        ("ceiling_db", super::gain_safety::CEILING_DB),
        ("mix", 1.0),
        ("release_ms", super::gain_safety::RELEASE_S * 1000.0),
        ("limiter", limiter),
    ]
}

#[cfg(test)]
mod tests;
