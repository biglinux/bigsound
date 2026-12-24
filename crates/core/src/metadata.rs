//! What BigSound keeps in PipeWire's metadata. BigSound's WirePlumber script
//! (`configs/wireplumber/scripts/bigsound/processing.lua`) gives every ALSA
//! and Bluetooth sink, and every echo canceler's reference stream,
//! BigSound's filter graph and its controls while the [`ENABLED`] entry of
//! the [`DEVICES`] metadata is `true`, and applies the entry of each device
//! (see [`entry_key`]) that this module renders. WirePlumber keeps
//! [`DEVICES`] across its restarts; its writer writes the entries this
//! module returns, the programs Voice remembers among them (see
//! [`crate::voice`]).
//!
//! In the [`METADATA`] metadata object `processing.lua` tells of the default
//! sink ([`Listening`]) and publishes the bounds of each kind of output
//! ([`Caps`]); the window writes its Voice choices per stream there.

use crate::adjustments::{Adjustment, Adjustments};
use crate::controls::{HRTF_MODE, all_values, correction_values, hrtf_voicing, with_defaults};
use crate::correction::Corrections;
use crate::head_model::{Angle, HeadModel};
use crate::profiles::{ORIGINAL, Profile, Target, restore};
use crate::state_files::Files;
use crate::voice;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// The metadata object BigSound's WirePlumber configuration creates.
pub const METADATA: &str = "bigsound";

/// The [`METADATA`] entry where the window names the output it reads after
/// its graph, `{"node": <node.name>, "token": <1 to 16777215>}`, while its
/// equalizer shows: `processing.lua` has that output's BigLoud write what it
/// plays, for the token, into the ring of `big_tap`.
pub const TAP: &str = "tap";

/// The metadata object `processing.lua` creates and WirePlumber keeps in its
/// state directory; only BigSound's writer writes it.
pub const DEVICES: &str = "bigsound-devices";

/// The [`DEVICES`] entry that turns processing on (`true`) or off.
pub const ENABLED: &str = "enabled";

/// The [`DEVICES`] entry every change of the files under
/// `~/.config/bigsound`, or of what the mirror renders from them, raises by
/// one (see [`mirror_writes`]), written last: a window that watches it
/// learns that another program changed them.
pub const REVISION: &str = "revision";

/// The [`DEVICES`] entry of the device whose key is `key`, the sink's
/// `node.name`, then `::` and the card's active Route: a JSON object naming
/// its graph and the values of its controls (see [`device_entry`]), which
/// `processing.lua` applies to the device's converter.
pub fn entry_key(key: &str) -> String {
    format!("{ENTRY_PREFIX}{key}")
}

/// What starts the [`DEVICES`] entries of devices (see [`entry_key`]).
pub const ENTRY_PREFIX: &str = "device.";

/// The [`DEVICES`] entry of what the person said of the output whose key
/// (see [`entry_key`]) follows: `{"headphone": <bool>, "speaker": <bool>}`,
/// which `processing.lua` reads when it picks the output's profile in
/// Automatic.
pub const ANSWER_PREFIX: &str = "output.";

/// What starts the [`DEVICES`] entry of a profile the person keeps under an
/// included one's name, which follows: a [`device_entry`], which
/// `processing.lua` plays where Automatic picks that name.
const PROFILE_PREFIX: &str = "profile.";

/// The [`DEVICES`] entry of the outputs the sound plays on at once,
/// `{"outputs": [<node.name>, ...], "sync_ms": <ms>}`, absent while it plays
/// on the output in use alone: `multi-output.lua` links every stream that
/// follows the output in use to the others too, and delays each output to
/// the slowest.
pub const MULTI_OUTPUT: &str = "multi-output";

/// The graph of a device's entry (see [`device_entry`]) for every profile
/// but Original sound: the configuration's `bigsound.filter-graph` with the
/// impulse responses of the entry's head model at its angle.
pub const CHAIN_GRAPH: &str = "chain";

/// The graph of an output playing Original sound: `processing.lua` gives its
/// converter no graph, or the one `bigsound.device-caps` names for its
/// kind of device.
pub const ORIGINAL_GRAPH: &str = "original";

/// BigLoud's ceiling, and the highest it takes while a hearing correction
/// boosts: the limiter then holds true peaks 1 dB under full scale.
const CEILING: &str = "bigloud:ceiling_db";
const HELD_CEILING_DB: f64 = -1.0;

/// The entry `processing.lua` applies to the converter of a device (see
/// [`entry_key`]) that plays `profile` with `controls` (complete, see
/// [`crate::controls::with_defaults`]), head model `model` and
/// `corrections`: for Original sound the graph, [`ORIGINAL_GRAPH`], and the
/// values the corrections set over the profile Automatic picks next; for
/// every other profile [`CHAIN_GRAPH`], the head model, angle and voicing
/// whose impulse responses it loads (no voicing: none), and the values of
/// its internal controls,
/// the corrections' among them, BigLoud's limiter on while a hearing
/// correction boosts. The script holds them within the bounds of the
/// device's kind (see [`Caps`]).
///
/// # Panics
///
/// When `controls` lacks a control, the angle's among them.
pub fn device_entry(
    profile: &str,
    model: &HeadModel,
    controls: &HashMap<String, f64>,
    corrections: &Corrections,
) -> serde_json::Value {
    if profile == ORIGINAL {
        let mut entry = serde_json::json!({ "graph": ORIGINAL_GRAPH });
        carry(&mut entry, corrections);
        return entry;
    }
    let angle = Angle::of(controls);
    let mut params: BTreeMap<String, f64> = all_values(controls)
        .into_iter()
        .map(|(name, value)| (name.to_string(), value))
        .collect();
    params.extend(correction_values(corrections.channels().as_ref()));
    if corrections.holds_peaks() {
        params.insert(crate::controls::LIMITER.to_string(), 1.0);
        let ceiling = params.entry(CEILING.to_string()).or_insert(HELD_CEILING_DB);
        *ceiling = ceiling.min(HELD_CEILING_DB);
    }
    let mut entry = serde_json::json!({
        "graph": CHAIN_GRAPH,
        "model": model.id(),
        "azimuth": angle.azimuth,
        "elevation": angle.elevation,
        "params": params,
    });
    // The graph loads the set of this voicing alone; without one it loads
    // none.
    if let Some((voicing, _)) = hrtf_voicing(controls[HRTF_MODE]) {
        entry["voicing"] = voicing.into();
    }
    carry(&mut entry, corrections);
    entry
}

/// Give `entry` the [`carried_values`] of `corrections`, when there are any.
fn carry(entry: &mut serde_json::Value, corrections: &Corrections) {
    if !corrections.is_empty() {
        entry["carried"] = serde_json::json!(carried_values(corrections));
    }
}

/// The values `corrections` set over whichever profile plays: the
/// correction nodes, the equalizer curve and headphone voicing off under a
/// headphone correction (see `crate::profiles::corrected_base`), and the
/// limiter on while they hold peaks. `processing.lua` lays them over
/// Automatic's pick when it is another profile than the entry plays, and
/// with the limiter on holds the pick's ceiling at [`HELD_CEILING_DB`] or
/// below.
fn carried_values(corrections: &Corrections) -> BTreeMap<String, f64> {
    let mut carried: BTreeMap<String, f64> = correction_values(corrections.channels().as_ref())
        .into_iter()
        .collect();
    if corrections.headphone_playing().is_some() {
        let flat = with_defaults(&HashMap::new());
        for (name, value) in all_values(&flat) {
            if name.starts_with("bigeq:") || name.starts_with("bigvoice:") {
                carried.insert(name.to_string(), value);
            }
        }
    }
    if corrections.holds_peaks() {
        carried.insert(crate::controls::LIMITER.to_string(), 1.0);
    }
    carried
}

/// The [`device_entry`] of a device that plays `profile`, marked for
/// `processing.lua`: `chosen` when the person chose it, else `automatic`,
/// the profile, which the script plays only while Automatic picks it.
///
/// # Panics
///
/// As [`device_entry`].
pub fn choice_entry(
    profile: &str,
    chosen: bool,
    model: &HeadModel,
    controls: &HashMap<String, f64>,
    corrections: &Corrections,
) -> serde_json::Value {
    let mut entry = device_entry(profile, model, controls, corrections);
    if chosen {
        entry["chosen"] = true.into();
    } else {
        entry["automatic"] = profile.into();
    }
    entry
}

/// The writes that bring `written`, the subject-0 entries of [`DEVICES`],
/// in line with `devices`, the entry of each device by its [`entry_key`],
/// and with what the person said of each output in `adjustments`: each
/// entry `written` holds otherwise, as `(name, Some(value))`, then each
/// entry to remove, as `(name, None)`. Removed are the entries of devices
/// neither in `devices` nor remembered in `adjustments` (see
/// [`crate::adjustments::LIMIT`]), and the answers of outputs the person no
/// longer said anything of, and the profiles that are gone.
///
/// # Panics
///
/// Never: the multi-output entry holds only text and an integer.
pub fn entry_writes(
    written: &BTreeMap<String, String>,
    mut devices: BTreeMap<String, serde_json::Value>,
    adjustments: &Adjustments,
) -> Vec<(String, Option<String>)> {
    for output in adjustments.outputs() {
        if output.headphone || output.speaker {
            let said = serde_json::json!({
                "headphone": output.headphone,
                "speaker": output.speaker,
            });
            devices.insert(format!("{ANSWER_PREFIX}{}", output.key), said);
        }
    }
    let together = &adjustments.multi_output;
    if !together.outputs.is_empty() {
        let value = serde_json::to_value(together).expect("plain strings and an integer");
        devices.insert(MULTI_OUTPUT.to_owned(), value);
    }
    let mut writes = Vec::new();
    for (name, value) in &devices {
        let current = written
            .get(name)
            .and_then(|text| serde_json::from_str::<serde_json::Value>(text).ok());
        if current.as_ref() != Some(value) {
            writes.push((name.clone(), Some(value.to_string())));
        }
    }
    for name in written.keys() {
        let stale = !devices.contains_key(name)
            && match name.strip_prefix(ENTRY_PREFIX) {
                Some(key) => adjustments.get(key).is_none(),
                None => {
                    name.starts_with(ANSWER_PREFIX)
                        || name.starts_with(PROFILE_PREFIX)
                        || name == MULTI_OUTPUT
                }
            };
        if stale {
            writes.push((name.clone(), None));
        }
    }
    writes
}

/// The entry of every device `files` remember whose profile is there, by its
/// [`entry_key`] (see [`remembered_entry`]).
fn remembered_entries(
    files: &Files,
    profiles: &HashMap<String, Profile>,
    playable: &impl Fn(&HeadModel) -> HeadModel,
) -> BTreeMap<String, serde_json::Value> {
    files
        .adjustments
        .devices()
        .iter()
        .filter_map(|entry| {
            let value = remembered_entry(entry, profiles, playable)?;
            Some((entry_key(&entry.device), value))
        })
        .collect()
}

/// The entry of the device remembered as `entry` (see [`restore`]), with a
/// SOFA head model as `playable` makes it (one whose sets are missing cannot
/// load); `None` while its profile is not there.
pub(crate) fn remembered_entry(
    entry: &Adjustment,
    profiles: &HashMap<String, Profile>,
    playable: &impl Fn(&HeadModel) -> HeadModel,
) -> Option<serde_json::Value> {
    let base = profiles.get(&entry.profile)?;
    let (profile, chosen) = restore(profiles, Some(entry), base);
    // An entry from before version 2 counts as chosen whenever Automatic
    // picks something else, and as Automatic's own pick when it picks
    // this: either way the output plays this profile, as a chosen
    // entry always does, and `processing.lua` alone knows the pick.
    let chosen = chosen || entry.chosen.is_none();
    let controls = with_defaults(&profile.params);
    let model = if profile.name == ORIGINAL {
        profile.hrtf.model.clone()
    } else {
        playable(&profile.hrtf.model)
    };
    Some(choice_entry(
        &profile.name,
        chosen,
        &model,
        &controls,
        &entry.corrections,
    ))
}

/// The entry of each profile of the person's that takes an included one's
/// name, by its key (see [`PROFILE_PREFIX`]).
fn included_copies(
    profiles: &HashMap<String, Profile>,
    playable: &impl Fn(&HeadModel) -> HeadModel,
) -> BTreeMap<String, serde_json::Value> {
    Target::PROCESSED
        .iter()
        .filter_map(|target| profiles.get(target.bundled_profile()))
        .filter(|profile| profile.own)
        .map(|profile| {
            let entry = device_entry(
                &profile.name,
                &playable(&profile.hrtf.model),
                &with_defaults(&profile.params),
                &Corrections::default(),
            );
            (format!("{PROFILE_PREFIX}{}", profile.name), entry)
        })
        .collect()
}

/// The writes that bring the Voice entries of `written`, the subject-0
/// entries of [`DEVICES`], in line with `programs`: one per remembered
/// program, then the removal of each program not remembered.
fn voice_writes(
    written: &BTreeMap<String, String>,
    programs: &BTreeSet<String>,
) -> Vec<(String, Option<String>)> {
    let mut writes = Vec::new();
    for program in programs {
        let key = voice::program_key(program);
        if written.get(&key).map(String::as_str) != Some(voice::CHOSEN) {
            writes.push((key, Some(voice::CHOSEN.to_owned())));
        }
    }
    for key in written.keys() {
        let stale = key
            .strip_prefix(voice::PROGRAM_PREFIX)
            .is_some_and(|program| !programs.contains(program));
        if stale {
            writes.push((key.clone(), None));
        }
    }
    writes
}

/// The writes that bring `written`, the subject-0 entries of [`DEVICES`],
/// in line with `files`, in this order: `extra`, the writes of keys no file
/// of BigSound renders itself, the entry of every device they remember, of
/// each profile of the person's under an included one's name and what the
/// person said of each output (see [`entry_writes`]),
/// the programs Voice remembers (see [`crate::voice`]), then [`ENABLED`],
/// before which a device in Original sound never gets the chain, then, when
/// `files` changed (see [`Files::changed`]) or any of these writes is due,
/// [`REVISION`] one above what `written` holds: the same files rendered
/// again with other profiles, or into a mirror WirePlumber lost, change
/// what a window shows too. Every writer of the files publishes these under
/// the lock (see [`crate::state_files::write`]).
pub fn mirror_writes(
    written: &BTreeMap<String, String>,
    extra: Vec<(String, Option<String>)>,
    files: &Files,
    profiles: &HashMap<String, Profile>,
    playable: impl Fn(&HeadModel) -> HeadModel,
) -> Vec<(String, Option<String>)> {
    let mut devices = remembered_entries(files, profiles, &playable);
    devices.extend(included_copies(profiles, &playable));
    let mut writes = extra;
    writes.extend(entry_writes(written, devices, &files.adjustments));
    writes.extend(voice_writes(written, &files.voice_programs));
    let enabled = files.enabled.to_string();
    if written.get(ENABLED) != Some(&enabled) {
        writes.push((ENABLED.to_string(), Some(enabled)));
    }
    if files.changed() || !writes.is_empty() {
        let revision = written
            .get(REVISION)
            .and_then(|text| text.parse::<u64>().ok())
            .unwrap_or(0);
        let next = revision.saturating_add(1).to_string();
        writes.push((REVISION.to_string(), Some(next)));
    }
    writes
}

/// The subject-0 entries of a metadata object, by key.
pub type Entries = BTreeMap<String, String>;

/// The [`METADATA`] entry where `processing.lua` tells of the default sink
/// once its graph is applied (see [`Listening`]); absent while the default
/// sink is no device.
pub const LISTENING: &str = "listening";

/// What `processing.lua` tells of the default sink in [`LISTENING`].
#[derive(Debug, Default, Deserialize, PartialEq)]
pub struct Listening {
    /// The sink's `node.name`, then `::` and the card's active Route, the
    /// one pipewire-pulse reports as its active port.
    pub key: String,
    /// The sink's `node.description`, else its `node.name`.
    #[serde(default)]
    pub description: String,
    /// The graph its converter holds: `original` for none, `off` while
    /// processing is off.
    #[serde(default)]
    pub graph: String,
    /// The profile Automatic picks for it; absent without the rules.
    #[serde(default)]
    pub automatic: Option<String>,
    /// Automatic plays Original sound on it because no rule knows what it
    /// is: BigSound asks the person.
    #[serde(default)]
    pub unknown: bool,
    /// It has more than two channels, so it plays Original sound whatever
    /// the person chose.
    #[serde(default)]
    pub multichannel: bool,
    /// It is a headphone that shows itself as 7.1, which its graph plays
    /// around the listener.
    #[serde(default)]
    pub surround: bool,
    /// The label of a failed plugin its graph would hold, which keeps the
    /// graph out until the person resets the faults (see [`crate::faults`]).
    #[serde(default)]
    pub fault: Option<String>,
}

impl Listening {
    /// What `runtime`, the entries of [`METADATA`], tells in [`LISTENING`];
    /// `None` while it tells of no device, or what it tells does not parse.
    pub fn told(runtime: &Entries) -> Option<Self> {
        serde_json::from_str(runtime.get(LISTENING)?).ok()
    }

    /// Whether the output told of is the sink named `name`: its key is the
    /// name alone, or the name before `::` and a port.
    pub fn is_of(&self, name: &str) -> bool {
        self.key
            .strip_prefix(name)
            .is_some_and(|port| port.is_empty() || port.starts_with("::"))
    }

    /// Whether the sink's converter holds a graph: not while `graph` tells
    /// Original sound's none, processing off, or nothing.
    pub fn holds_graph(&self) -> bool {
        !matches!(self.graph.as_str(), "" | ORIGINAL_GRAPH | "off")
    }
}

/// The [`DEVICES`] entry that turns the microphones' graphs on ("1"); the
/// microphone app writes it, with [`EVERY_MICROPHONE`].
pub const MICROPHONE_SWITCH: &str = "microphone";

/// The [`DEVICES`] entry every ALSA microphone without one of its own
/// plays: a JSON object naming its graph, `voice` or `original`, its noise
/// model and the values of its controls.
pub const EVERY_MICROPHONE: &str = "capture";

/// What starts the [`DEVICES`] entry of one microphone, whose key follows
/// as [`entry_key`] has it: the same object as [`EVERY_MICROPHONE`].
pub const MICROPHONE_PREFIX: &str = "capture.";

/// The [`DEVICES`] entry of microphone `key`.
pub fn microphone_key(key: &str) -> String {
    format!("{MICROPHONE_PREFIX}{key}")
}

/// The keys of the microphones with an entry of their own in `devices`.
pub fn microphones_of(devices: &Entries) -> impl Iterator<Item = &str> {
    devices
        .keys()
        .filter_map(|entry| entry.strip_prefix(MICROPHONE_PREFIX))
}

/// The [`DEVICES`] entry of the microphones whose automatic volume the person
/// set another way than [`crate::microphone_leveling::leveled_by_default`]:
/// `{"<node.name>": <bool>, ...}`. While it is on, `processing.lua` has the
/// microphone's BigLoud bring the voice all the way to its loudness.
pub const LEVELING: &str = "leveling";

/// The field of a microphone's entry whose graph only the automatic volume
/// asks for: `processing.lua` loads it where that is on.
pub const FOR_LEVELING: &str = "for-leveling";

/// The [`METADATA`] entry where `processing.lua` tells what each ALSA
/// microphone's converter holds, by its key (see [`Capturing`]); absent
/// while the [`MICROPHONE_SWITCH`] is off.
pub const CAPTURING: &str = "capturing";

/// What `processing.lua` tells of one microphone in [`CAPTURING`].
#[derive(Debug, Default, Deserialize, PartialEq, Eq, Clone)]
pub struct Capturing {
    /// `voice` for BigSound's filters, `original` for none.
    #[serde(default)]
    pub graph: String,
    /// The models of a `voice` graph: the noise model, `voxlock` for Only my
    /// voice alone, or the noise model then VoxLock (`dfn3-voxlock`).
    #[serde(default)]
    pub model: Option<String>,
    /// The label of a failed plugin that keeps the `voice` graph out.
    #[serde(default)]
    pub fault: Option<String>,
    /// The echo canceler's converter holds the `voice` graph, after the
    /// echo is taken out.
    #[serde(default, rename = "canceller")]
    pub canceler: bool,
    /// Why `model` lacks Only my voice, which the person chose (see [`FALLBACK`]); a
    /// value that is no word reads as none.
    #[serde(default, deserialize_with = "word")]
    pub fallback: Option<String>,
    /// The controls of the microphone's entry marked `calibrating` went out:
    /// a calibration measures through them from here on, and the automatic
    /// volume bounds itself by them.
    #[serde(default)]
    pub calibrating: bool,
    /// Whether the microphone's card has a volume, from its Route; `None`
    /// where no Route tells. Without one PipeWire applies all of it.
    #[serde(default)]
    pub hardware_volume: Option<bool>,
}

/// A string, or `None` for any other JSON value.
fn word<'de, D: serde::Deserializer<'de>>(value: D) -> Result<Option<String>, D::Error> {
    let value = serde_json::Value::deserialize(value)?;
    Ok(value.as_str().map(str::to_owned))
}

impl Capturing {
    /// What `runtime`, the entries of [`METADATA`], tells in [`CAPTURING`],
    /// by microphone key; empty while it tells nothing or does not parse.
    pub fn told(runtime: &Entries) -> BTreeMap<String, Self> {
        runtime
            .get(CAPTURING)
            .map_or_default(|text| Self::parse(text))
    }

    /// What the text of a [`CAPTURING`] entry tells, by microphone key;
    /// empty when it does not parse.
    #[must_use]
    pub fn parse(text: &str) -> BTreeMap<String, Self> {
        serde_json::from_str(text).unwrap_or_default()
    }

    /// The key and what `capturing` tells of the microphone whose
    /// `node.name` is `name`, keyed by its name alone or by its name and
    /// Route.
    pub fn of<'a>(
        capturing: &'a BTreeMap<String, Self>,
        name: &str,
    ) -> Option<(&'a String, &'a Self)> {
        capturing.iter().find(|(key, _)| {
            key.strip_prefix(name)
                .is_some_and(|route| route.is_empty() || route.starts_with("::"))
        })
    }
}

/// The field of a microphone's entry, which `processing.lua` passes on in
/// [`CAPTURING`], that says why it plays without Only my voice, which the
/// person turned on: VoxLock's plugin or a recorded voice is missing.
pub const FALLBACK: &str = "fallback";

/// The field of a microphone's entry a calibration marks, which
/// `processing.lua` passes on in [`CAPTURING`] as [`Capturing::calibrating`]
/// once the entry's controls went out.
pub const CALIBRATING: &str = "calibrating";

/// The [`FALLBACK`] of a microphone whose VoxLock plugin is not installed.
pub const FALLBACK_PLUGIN_MISSING: &str = "voxlock-plugin-missing";

/// The [`FALLBACK`] of a microphone with no voice recorded for VoxLock.
pub const FALLBACK_VOICE_MISSING: &str = "voxlock-voice-missing";

/// The filters a [`Capturing::model`] runs, as the command line and the
/// doctor say them: the noise model, Only my voice (`voxlock`), or the noise
/// model then Only my voice (`dfn3-voxlock`), as the microphone app's
/// capture pipeline names its graphs.
pub fn describe_model(model: &str) -> String {
    let model = crate::state::printable(model);
    if model == "voxlock" {
        return "only my voice".to_owned();
    }
    match model.strip_suffix("-voxlock") {
        Some(noise) => format!("noise model {noise}, then only my voice"),
        None => format!("noise model {model}"),
    }
}

/// A [`FALLBACK`] word as the command line and the doctor say it.
pub fn describe_fallback(word: &str) -> String {
    match word {
        FALLBACK_PLUGIN_MISSING => "VoxLock's package, voxlock-native, is not installed".to_owned(),
        FALLBACK_VOICE_MISSING => {
            "no voice is recorded for VoxLock; run biglinux-microphone-cli voice-print record <microphone>"
                .to_owned()
        }
        other => crate::state::printable(other),
    }
}

/// The [`DEVICES`] entry of what the microphone app asks of the echo
/// canceler `processing.lua` loads: a JSON object of its `mode`, `auto`,
/// `on` or `off`.
pub const ECHO_CANCEL: &str = "echo-cancel";

/// The [`DEVICES`] entry `bigsound notify-faults` writes anew, `<boot
/// id>:<milliseconds since boot>` and at most once in ten minutes, when the echo canceler left
/// its notice that the host hands its reference late (see
/// [`crate::faults::take_canceler_notices`]): `processing.lua` loads the
/// canceler again on each new value, which realigns the host's buffers.
pub const CANCELER_RESTART: &str = "canceller-restart";

/// The [`METADATA`] entry where `processing.lua` tells whether it loaded
/// the echo canceler, and why (see [`Hosted`]): loaded, `on` (asked
/// always) or `speakers` (automatic, the output can be heard); otherwise
/// `off`, `headphones`, `fault`, `no-microphone` or `failed`.
pub const CANCELER: &str = "canceller";

/// The [`DEVICES`] entry of what the microphone app asks of the Voice filter
/// `processing.lua` loads (see [`crate::voice`]): a JSON object of
/// the noise `model`, `channels`, `intensity`, the sink's `description` and
/// the `params` of the filter's graph.
pub const VOICE_FILTER: &str = "voice-filter";

/// The settings of the Voice filter as [`VOICE_FILTER`] holds them.
#[derive(Debug, Default, Deserialize, PartialEq, Eq, Clone)]
pub struct VoiceFilter {
    /// `dfn3` or `dpdfnet`.
    pub model: String,
    /// `mono` or `stereo`.
    pub channels: String,
    /// 0 to 100.
    pub intensity: u8,
}

impl VoiceFilter {
    /// What `devices`, the entries of [`DEVICES`], hold in
    /// [`VOICE_FILTER`]; `None` while they hold nothing or it does not
    /// parse.
    pub fn told(devices: &Entries) -> Option<Self> {
        serde_json::from_str(devices.get(VOICE_FILTER)?).ok()
    }
}

/// The [`METADATA`] entry where `processing.lua` tells whether it loaded
/// the Voice filter, and why (see [`Hosted`]): loaded, `chosen` (a program or
/// stream plays through it); otherwise `none` (nothing chosen), `fault` or
/// `failed`.
pub const CLEANING: &str = "cleaning";

/// What `processing.lua` tells of a module it hosts inside WirePlumber, in
/// [`CANCELER`] or [`CLEANING`].
#[derive(Debug, Default, Deserialize, PartialEq, Eq, Clone)]
pub struct Hosted {
    /// Whether the module is loaded.
    pub loaded: bool,
    /// Why it is loaded or not, a word of its entry.
    #[serde(default)]
    pub reason: String,
    /// The label of the failed plugin that keeps it out.
    #[serde(default)]
    pub fault: Option<String>,
}

impl Hosted {
    /// What `runtime`, the entries of [`METADATA`], tells in `key`;
    /// `None` while it tells nothing or does not parse.
    pub fn told(runtime: &Entries, key: &str) -> Option<Self> {
        serde_json::from_str(runtime.get(key)?).ok()
    }
}

/// The [`METADATA`] entry where `processing.lua` publishes the
/// configuration's `bigsound.device-caps`: by `device.api`, the [`Caps`]
/// of the outputs.
pub const CAPS: &str = "device-caps";

/// The [`METADATA`] entry where `processing.lua` publishes its
/// [`SCRIPTS_VERSION`], before [`CAPS`].
pub const SCRIPTS: &str = "scripts";

/// The scripts these programs were written for: raised here and in
/// `processing.lua` when a program asks something that the scripts of
/// earlier releases ignore.
pub const SCRIPTS_VERSION: u32 = 2;

/// Whether WirePlumber still runs the scripts of an earlier release, by the
/// entries `runtime` they published: it keeps them until it restarts.
pub fn scripts_outdated(runtime: &Entries) -> bool {
    runtime.contains_key(CAPS)
        && runtime
            .get(SCRIPTS)
            .and_then(|version| version.parse::<u32>().ok())
            .is_none_or(|version| version < SCRIPTS_VERSION)
}

/// What the graph of an output holds whatever its entry asks: each control
/// in `max` at most its value, each in `min` at least. [`Caps::hold`] is the
/// one place that bound is applied.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Caps {
    #[serde(default)]
    max: BTreeMap<String, f64>,
    #[serde(default)]
    min: BTreeMap<String, f64>,
}

impl Caps {
    /// What `runtime`, the entries of [`METADATA`], publishes in [`CAPS`]
    /// for the outputs whose `device.api` is `api`; no bound while it
    /// publishes none.
    pub fn told(runtime: &Entries, api: &str) -> Self {
        runtime
            .get(CAPS)
            .and_then(|value| serde_json::from_str::<HashMap<String, Caps>>(value).ok())
            .and_then(|mut caps| caps.remove(api))
            .unwrap_or_default()
    }

    /// The value control `name` holds when it is sent `value`.
    pub fn hold(&self, name: &str, value: f64) -> f64 {
        let value = self.max.get(name).map_or(value, |most| value.min(*most));
        self.min.get(name).map_or(value, |least| value.max(*least))
    }

    /// Whether the limiter of a graph sent `controls` (complete, see
    /// [`with_defaults`]) is on, and its ceiling in dB, held within these
    /// bounds.
    ///
    /// # Panics
    ///
    /// When `controls` lacks the limiter or its ceiling.
    pub fn limiter(&self, controls: &HashMap<String, f64>) -> (bool, f64) {
        let on = self.hold(crate::controls::LIMITER, controls[crate::controls::LIMITER]);
        (on > 0.5, self.hold(CEILING, controls[CEILING]))
    }
}

#[cfg(test)]
mod tests {
    #![expect(
        clippy::disallowed_methods,
        reason = "tests read only files they made, the repository holds or /proc shows"
    )]
    use super::*;
    use crate::controls::{LIMITER, with_defaults};

    /// The subject-0 entries `pairs` name, as the mirror holds them.
    fn mirror(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect()
    }

    /// The version both sides hold, and the scripts of a release that
    /// published none; nothing is said before the scripts published.
    #[test]
    fn earlier_scripts_told_apart() {
        let script = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../configs/wireplumber/scripts/bigsound/processing.lua"
        );
        let script = std::fs::read_to_string(script).unwrap();
        assert!(script.contains(&format!("local SCRIPTS_VERSION = \"{SCRIPTS_VERSION}\"\n")));

        let current = SCRIPTS_VERSION.to_string();
        let earlier = (SCRIPTS_VERSION - 1).to_string();
        let later = (SCRIPTS_VERSION + 1).to_string();
        for (runtime, outdated) in [
            (mirror(&[]), false),
            (mirror(&[(SCRIPTS, &current)]), false),
            (mirror(&[(SCRIPTS, &current), (CAPS, "{}")]), false),
            (mirror(&[(SCRIPTS, &later), (CAPS, "{}")]), false),
            (mirror(&[(SCRIPTS, &earlier), (CAPS, "{}")]), true),
            (mirror(&[(CAPS, "{}")]), true),
        ] {
            assert_eq!(scripts_outdated(&runtime), outdated, "{runtime:?}");
        }
    }

    /// `written` after the server took `writes`.
    fn publish(written: &mut BTreeMap<String, String>, writes: Vec<(String, Option<String>)>) {
        for (key, value) in writes {
            match value {
                Some(value) => written.insert(key, value),
                None => written.remove(&key),
            };
        }
    }

    /// A microphone's fallback is read by its key, and only a word counts.
    #[test]
    fn capturing_tells_fallback_by_key() {
        let runtime = mirror(&[(
            CAPTURING,
            r#"{"alsa_input.a::mic": {"graph": "voice", "model": "dfn3",
                 "fallback": "a-word"},
                "alsa_input.b": {"graph": "voice", "model": "dfn3", "fallback": 1},
                "alsa_input.c": {"graph": "original", "hardware_volume": false}}"#,
        )]);
        let told = Capturing::told(&runtime);
        assert_eq!(told["alsa_input.c"].hardware_volume, Some(false));
        assert_eq!(told["alsa_input.b"].hardware_volume, None);
        let fallback = |key| told.get(key).and_then(|told| told.fallback.as_deref());
        assert_eq!(fallback("alsa_input.a::mic"), Some("a-word"));
        for key in ["alsa_input.b", "alsa_input.c", "alsa_input.absent"] {
            assert_eq!(fallback(key), None, "{key}");
        }
        assert_eq!(told.len(), 3);
        assert!(Capturing::told(&mirror(&[])).is_empty());
    }

    /// Original sound names no graph and no control to set; every other
    /// profile, Studio Reference's neutral one included, names the chain at
    /// the default angle with every control as the profile sets it, and the
    /// voicing whose set the graph loads, none with the HRTF off: the
    /// script, not the entry, holds a Bluetooth output's limiter.
    #[test]
    fn original_has_no_graph() {
        let profiles = crate::profiles::bundled_profiles();
        for (name, graph, limiter, voicing) in [
            (ORIGINAL, "original", None, None),
            ("Studio Reference", "chain", Some((0.0, 0.0)), None),
            ("BigSound", "chain", Some((0.0, -1.0)), Some("separated")),
            ("Headphones", "chain", Some((0.0, -1.0)), Some("separated")),
        ] {
            let profile = &profiles[name];
            let controls = with_defaults(&profile.params);
            let entry = device_entry(
                name,
                &profile.hrtf.model,
                &controls,
                &Corrections::default(),
            );
            assert_eq!(entry["graph"], graph, "{name}");
            let value = |control: &str| entry["params"][control].as_f64();
            let held = value(LIMITER).zip(value("bigloud:ceiling_db"));
            assert_eq!(held, limiter, "{name}");
            assert_eq!(entry["voicing"].as_str(), voicing, "{name}");
            if name == ORIGINAL {
                assert_eq!(entry.as_object().unwrap().len(), 1, "{name}");
            } else {
                // 74 chain controls, the voicing's 12 gains, and the
                // flat correction's preamp and 16 gains per channel.
                assert_eq!(
                    entry["params"].as_object().unwrap().len(),
                    74 + 12 + 34,
                    "{name}"
                );
                assert_eq!(
                    (&entry["model"], &entry["azimuth"], &entry["elevation"]),
                    (
                        &serde_json::json!("KEMAR"),
                        &serde_json::json!(47.0),
                        &serde_json::json!(0.0)
                    ),
                    "{name}"
                );
            }
        }
    }

    /// A device left on Original sound by Automatic keeps its correction for
    /// the profile the rules pick later.
    #[test]
    fn original_carries_corrections() {
        use crate::correction::{Answer, Hearing, Taken};
        let profile = &crate::profiles::bundled_profiles()[ORIGINAL];
        let corrections = Corrections {
            headphone: None,
            hearing: Some(Hearing::tested(
                [[-40.0; 6], [-70.0; 6]].map(|ear| ear.map(Answer::Heard)),
                Taken::default(),
            )),
        };
        let controls = with_defaults(&profile.params);
        let entry = choice_entry(
            ORIGINAL,
            false,
            &profile.hrtf.model,
            &controls,
            &corrections,
        );
        assert_eq!(entry["graph"], ORIGINAL_GRAPH);
        assert_eq!(entry["carried"][LIMITER], 1.0);
        assert!(
            entry["carried"]["correction_l:1 gain"].is_number(),
            "{entry}"
        );
    }

    /// The outputs played on at once reach the mirror as one entry, which
    /// goes once they are no more than one; the fine-tune alone writes none.
    #[test]
    fn multi_output_entry_follows_files() {
        let mut adjustments = Adjustments::default();
        adjustments.multi_output.sync_ms = 40;
        assert!(entry_writes(&BTreeMap::new(), BTreeMap::new(), &adjustments).is_empty());
        adjustments.multi_output.outputs = vec!["alsa_output.a".into(), "bluez_output.b.1".into()];
        let writes = entry_writes(&BTreeMap::new(), BTreeMap::new(), &adjustments);
        let [(key, Some(value))] = writes.as_slice() else {
            panic!("one write: {writes:?}");
        };
        assert_eq!(key, MULTI_OUTPUT);
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(value).unwrap(),
            serde_json::json!({"outputs": ["alsa_output.a", "bluez_output.b.1"], "sync_ms": 40})
        );
        let mut written = BTreeMap::new();
        publish(&mut written, writes);
        assert!(entry_writes(&written, BTreeMap::new(), &adjustments).is_empty());
        adjustments.multi_output.outputs.clear();
        assert_eq!(
            entry_writes(&written, BTreeMap::new(), &adjustments),
            [(MULTI_OUTPUT.to_owned(), None)]
        );
    }

    /// An entry stays while its device is remembered, whether or not its
    /// profile is still there to render it; only the entry of a device
    /// neither rendered nor remembered goes.
    #[test]
    fn remembered_device_keeps_its_entry() {
        let mut adjustments = Adjustments::default();
        adjustments.remember(Adjustment {
            device: "alsa_output.b".into(),
            profile: "Removed preset".into(),
            ..Default::default()
        });
        let written = mirror(&[
            ("device.alsa_output.b", r#"{"graph":"chain"}"#),
            ("device.alsa_output.unplugged", r#"{"graph":"original"}"#),
        ]);
        assert_eq!(
            entry_writes(&written, BTreeMap::new(), &adjustments),
            [("device.alsa_output.unplugged".to_owned(), None)]
        );
    }

    /// A key belongs to the sink it starts with, alone or before `::` and
    /// a port, and to no sink whose name it merely starts with.
    #[test]
    fn key_names_its_own_sink() {
        let sink = "alsa_output.pci-0000_00_1f.3.analog-stereo";
        for (key, names) in [
            (sink.to_string(), true),
            (format!("{sink}::[Out] Headphones"), true),
            (format!("{sink}::analog-output-headphones"), true),
            (format!("{sink}.2::analog-output-headphones"), false),
            (format!("{sink}-x"), false),
            ("alsa_output.usb".to_string(), false),
        ] {
            let listening = Listening {
                key: key.clone(),
                ..Listening::default()
            };
            assert_eq!(listening.is_of(sink), names, "{key}");
        }
    }

    /// One microphone's name may start another's: each finds its own entry.
    #[test]
    fn capturing_found_by_whole_name() {
        let capturing: BTreeMap<String, Capturing> =
            ["alsa_input.usb-Mic", "alsa_input.usb-Mic.2::mic-input"]
                .map(|key| (key.to_owned(), Capturing::default()))
                .into();
        let found = |name: &str| Capturing::of(&capturing, name).map(|(key, _)| key.as_str());
        assert_eq!(found("alsa_input.usb-Mic"), Some("alsa_input.usb-Mic"));
        assert_eq!(
            found("alsa_input.usb-Mic.2"),
            Some("alsa_input.usb-Mic.2::mic-input")
        );
        assert_eq!(found("alsa_input.usb"), None);
    }

    /// A change writes the entry of each device remembered, removes those
    /// of devices not remembered, then `enabled`, then the revision
    /// one up, last; the same files, published again, write nothing.
    #[test]
    fn mirror_follows_files_revision_last() {
        let profiles = crate::profiles::bundled_profiles();
        let mut adjustments = Adjustments::default();
        adjustments.remember(Adjustment {
            device: "alsa_output.a::[Out] Speaker".into(),
            profile: "Headphones".into(),
            chosen: Some(true),
            ..Default::default()
        });
        let headphones = &profiles["Headphones"];
        let entry = choice_entry(
            "Headphones",
            true,
            &headphones.hrtf.model,
            &with_defaults(&headphones.params),
            &Corrections::default(),
        );
        let mut written = mirror(&[
            (ENABLED, "true"),
            (REVISION, "4"),
            ("device.alsa_output.gone", r#"{"graph":"original"}"#),
        ]);
        let files = Files::changed_to((true, Adjustments::default()), (false, adjustments.clone()));
        let writes = mirror_writes(&written, Vec::new(), &files, &profiles, Clone::clone);
        let wanted = [
            (
                "device.alsa_output.a::[Out] Speaker",
                Some(entry.to_string()),
            ),
            ("device.alsa_output.gone", None),
            (ENABLED, Some("false".to_string())),
            (REVISION, Some("5".to_string())),
        ]
        .map(|(key, value)| (key.to_string(), value));
        assert_eq!(writes, wanted);
        publish(&mut written, writes);
        let unchanged = Files::changed_to((false, adjustments.clone()), (false, adjustments));
        assert_eq!(
            mirror_writes(&written, Vec::new(), &unchanged, &profiles, Clone::clone),
            []
        );
        // The same files rendered again into a mirror that lost an entry, or
        // whose profile the package changed: the entry, then the revision.
        written.remove("device.alsa_output.a::[Out] Speaker");
        let wanted = [
            (
                "device.alsa_output.a::[Out] Speaker",
                Some(entry.to_string()),
            ),
            (REVISION, Some("6".to_string())),
        ]
        .map(|(key, value)| (key.to_string(), value));
        assert_eq!(
            mirror_writes(&written, Vec::new(), &unchanged, &profiles, Clone::clone),
            wanted
        );
        // A copy of the person's under an included name plays where
        // Automatic picks that name, until its file goes.
        publish(&mut written, wanted.to_vec());
        let mut copied = profiles.clone();
        let bluetooth = copied.get_mut("Bluetooth").unwrap();
        bluetooth.own = true;
        bluetooth.params.insert("bigbass:mix".into(), 0.9);
        let writes = mirror_writes(&written, Vec::new(), &unchanged, &copied, Clone::clone);
        let keys: Vec<&str> = writes.iter().map(|(key, _)| key.as_str()).collect();
        assert_eq!(keys, ["profile.Bluetooth", REVISION]);
        let held: serde_json::Value =
            serde_json::from_str(writes[0].1.as_deref().unwrap()).unwrap();
        assert_eq!(held["params"]["bigbass:mix"], 0.9);
        publish(&mut written, writes);
        let writes = mirror_writes(&written, Vec::new(), &unchanged, &profiles, Clone::clone);
        assert_eq!(writes[0], ("profile.Bluetooth".to_string(), None));
    }

    /// An entry saved before version 2 says nothing of who chose it; the
    /// script plays its profile either way, so it is published as chosen,
    /// never as Automatic's pick, which would lose it when the rules pick
    /// another.
    #[test]
    fn unversioned_entry_published_chosen() {
        let profiles = crate::profiles::bundled_profiles();
        let mut adjustments = Adjustments::default();
        adjustments.remember(Adjustment {
            device: "alsa_output.a".into(),
            profile: "Studio Reference".into(),
            chosen: None,
            ..Default::default()
        });
        let files = Files::changed_to((true, Adjustments::default()), (true, adjustments));
        let writes = mirror_writes(&mirror(&[]), Vec::new(), &files, &profiles, Clone::clone);
        let (_, entry) = writes
            .iter()
            .find(|(key, _)| key == "device.alsa_output.a")
            .expect("the device's entry");
        let entry: serde_json::Value =
            serde_json::from_str(entry.as_deref().expect("a value")).expect("JSON");
        assert_eq!(entry["chosen"], true, "{entry}");
        assert!(entry.get("automatic").is_none(), "{entry}");
    }

    /// voice-cleanup.lua reads `voice.program.<program>` = `1` in the
    /// mirror: one per program remembered, written before the revision,
    /// and a program forgotten loses its entry.
    #[test]
    fn mirror_holds_remembered_programs() {
        let profiles = crate::profiles::bundled_profiles();
        let written = mirror(&[
            (ENABLED, "true"),
            (REVISION, "2"),
            ("voice.program.firefox", "1"),
            ("voice.program.Old Player", "1"),
        ]);
        let mut files = Files::changed_to(
            (true, Adjustments::default()),
            (true, Adjustments::default()),
        );
        files.voice_programs = ["firefox", "Web Content"].map(String::from).into();
        let writes = mirror_writes(&written, Vec::new(), &files, &profiles, Clone::clone);
        let wanted = [
            ("voice.program.Web Content", Some("1".to_string())),
            ("voice.program.Old Player", None),
            (REVISION, Some("3".to_string())),
        ]
        .map(|(key, value)| (key.to_string(), value));
        assert_eq!(writes, wanted);
    }

    /// A hearing correction that boosts turns BigLoud's limiter on with its
    /// ceiling at most −1 dB; one cut everywhere by hand leaves both as the
    /// profile has them.
    #[test]
    fn hearing_boost_holds_peaks() {
        use crate::correction::{Answer, Hearing, Taken};
        let profile = &crate::profiles::bundled_profiles()["BigSound"];
        let mut controls = with_defaults(&profile.params);
        controls.insert("bigloud:ceiling_db".into(), 0.0);
        let render = |left: f64, offset: f64| {
            let mut hearing = Hearing::tested(
                [[left; 6], [-70.0; 6]].map(|ear| ear.map(Answer::Heard)),
                Taken::default(),
            );
            hearing.offset_db = [[offset; 6]; 2];
            let corrections = Corrections {
                headphone: None,
                hearing: Some(hearing),
            };
            device_entry("BigSound", &profile.hrtf.model, &controls, &corrections)
        };
        let boosted = render(-40.0, 0.0);
        assert_eq!(boosted["params"]["bigloud:limiter"], 1.0);
        assert_eq!(boosted["params"]["bigloud:ceiling_db"], -1.0);
        assert_eq!(boosted["carried"][LIMITER], 1.0);
        let flat = render(-70.0, -3.0);
        assert_eq!(flat["params"]["bigloud:limiter"], 0.0);
        assert_eq!(flat["params"]["bigloud:ceiling_db"], 0.0);
    }

    /// A device's correction renders into both correction nodes: every
    /// band field of its filters, the rest off; without one, only the preamp
    /// and the gains, at 0 dB.
    #[test]
    fn correction_renders_both_channels() {
        use crate::correction::{Filter, FilterKind, Headphone};
        let profiles = crate::profiles::bundled_profiles();
        let profile = &profiles["Headphones"];
        let controls = with_defaults(&profile.params);
        let corrections = Corrections {
            headphone: Some(Headphone {
                name: "HD 600".into(),
                preamp_db: -6.2,
                filters: vec![Filter {
                    kind: FilterKind::HighShelf,
                    freq_hz: 10000.0,
                    q: 0.7,
                    gain_db: -2.5,
                }],
                off: false,
            }),
            hearing: None,
        };
        let entry = device_entry("Headphones", &profile.hrtf.model, &controls, &corrections);
        let value = |name: &str| entry["params"][name].as_f64();
        for node in ["correction_l", "correction_r"] {
            let band = |field: &str| value(&format!("{node}:1 {field}"));
            assert_eq!(value(&format!("{node}:preamp")), Some(-6.2));
            assert_eq!(
                [band("kind"), band("freq"), band("q"), band("gain")],
                [Some(3.0), Some(10000.0), Some(0.7), Some(-2.5)]
            );
            assert_eq!(value(&format!("{node}:2 kind")), Some(0.0));
            assert_eq!(value(&format!("{node}:16 gain")), Some(0.0));
        }
        assert_eq!(entry["params"].as_object().unwrap().len(), 74 + 12 + 2 * 65);
        let flat = device_entry(
            "Headphones",
            &profile.hrtf.model,
            &controls,
            &Corrections::default(),
        );
        assert_eq!(flat["params"]["correction_r:16 gain"].as_f64(), Some(0.0));
        assert!(flat["params"].get("correction_r:16 kind").is_none());
        assert!(flat.get("carried").is_none());
        // What Automatic's pick plays instead of Headphones keeps the
        // correction, without a curve or voicing of its own.
        let carried = |name: &str| entry["carried"][name].as_f64();
        assert_eq!(carried("correction_l:1 gain"), Some(-2.5));
        assert_eq!(carried("bigeq:5 gain"), Some(0.0));
        assert_eq!(carried("bigvoice:5 gain"), Some(0.0));
        assert_eq!(carried(crate::controls::LIMITER), None);
    }

    /// `processing.lua` carries the limiter of a correction that holds peaks
    /// over Automatic's pick and keeps the pick's ceiling, so each profile a
    /// rule of the configuration picks has one no higher than
    /// [`device_entry`] holds.
    #[test]
    fn picked_profiles_hold_peaks_low() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../configs/wireplumber/80-bigsound.conf.in"
        );
        let config = std::fs::read_to_string(path).unwrap();
        let profiles = crate::profiles::bundled_profiles();
        let picked: BTreeSet<&str> = config
            .split("profile = \"")
            .skip(1)
            .filter_map(|rest| rest.split('"').next())
            .filter(|name| *name != ORIGINAL && profiles.contains_key(*name))
            .collect();
        assert_eq!(picked.len(), 5, "{picked:?}");
        for name in picked {
            let ceiling = with_defaults(&profiles[name].params)[CEILING];
            assert!(ceiling <= HELD_CEILING_DB, "{name}: {ceiling} dB");
        }
    }

    /// processing.lua plays a profile Automatic picks from the section
    /// `bigsound.profiles` of the WirePlumber configuration while no entry
    /// says otherwise: it holds every bundled profile as [`device_entry`]
    /// renders it.
    #[test]
    fn configuration_holds_rendered_profiles() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../configs/wireplumber/80-bigsound.conf.in"
        );
        let config = std::fs::read_to_string(path).unwrap();
        let rendered: serde_json::Map<String, serde_json::Value> =
            crate::profiles::bundled_profiles()
                .into_values()
                .map(|profile| {
                    let controls = with_defaults(&profile.params);
                    let entry = device_entry(
                        &profile.name,
                        &profile.hrtf.model,
                        &controls,
                        &Corrections::default(),
                    );
                    (profile.name, entry)
                })
                .collect();
        let wanted = serde_json::Value::Object(rendered);
        let section = config
            .split_once("\nbigsound.profiles = ")
            .and_then(|(_, rest)| rest.split_once("\n}\n"))
            .and_then(|(body, _)| serde_json::from_str(&format!("{body}\n}}")).ok());
        assert!(
            section.as_ref() == Some(&wanted),
            "bigsound.profiles in {path} must be:\n{}",
            serde_json::to_string_pretty(&wanted).unwrap()
        );
    }
}
