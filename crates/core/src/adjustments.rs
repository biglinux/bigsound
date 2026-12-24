//! Per listening device: whether the person chose its profile or it plays
//! what Automatic picks, that profile, and the controls and head model the
//! person changed on it. Only the differences are kept, so a device follows updates of its
//! profile in every control the person left alone. Per output on one
//! Route: whether the person said it is a headphone or a speaker, or
//! dismissed the question.

use crate::correction::Corrections;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Devices remembered, most recently adjusted first.
pub const LIMIT: usize = 16;

/// Outputs remembered, most recently answered first.
const OUTPUTS_LIMIT: usize = 32;

/// Version 1: the limiter release is a control; devices adjusted before
/// keep the release they played with.
/// Version 2: entries record whether the profile was chosen; outputs record
/// whether they are headphones.
/// Version 3: the speakers' angle is a control of its own; an entry that
/// changed the HRTF voicing holds the angle that voicing played at.
/// Version 4: the equalizer has twelve points; a change of one of its six
/// gains is a change of the point at its frequency and width.
/// Version 5: the bundled profiles that played with the limiter play
/// without it but Bluetooth; a device adjusted on one keeps the limiter, so a
/// gain raised under it does not start to clip.
/// Version 6: the curve of the Headphones profile is its headphone voicing,
/// not its equalizer's points; an equalizer shaped over that curve holds it
/// and plays without the voicing, which would add it a second time.
pub(crate) const VERSION: u32 = 6;

/// The bundled profiles whose limiter version 5 turned off.
const UNLIMITED_IN_5: [&str; 4] = ["BigSound", "Laptop Speaker", "Headphones", "HDMI / TV"];

/// What one device plays and what the person changed on it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Adjustment {
    /// The device's key, its `node.name`, `::` and its active Route.
    pub device: String,
    /// The profile it plays: the one chosen, or Automatic's pick.
    pub profile: String,
    /// The controls that differ from `profile`, by name.
    #[serde(default)]
    pub changes: BTreeMap<String, f64>,
    /// The head model the person chose, when it is not the profile's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head_model: Option<crate::head_model::HeadModel>,
    /// The person chose `profile`; `false` when Automatic picked it. `None`
    /// in entries written before version 2: chosen when `profile` is not
    /// what Automatic picks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chosen: Option<bool>,
    /// What corrects the device's headphones, whatever profile it plays.
    #[serde(default, skip_serializing_if = "Corrections::is_empty")]
    pub corrections: Corrections,
    /// The equalizer points the person last shaped on the device, by
    /// control, kept while it plays another curve; empty until they do.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub custom_curve: BTreeMap<String, f64>,
}

impl Adjustment {
    /// Whether a point of the equalizer is among the changes.
    pub(crate) fn shaped(&self) -> bool {
        crate::controls::POINT_CONTROLS
            .as_flattened()
            .iter()
            .any(|name| self.changes.contains_key(*name))
    }
}

/// The six bands of the Headphones profile before the equalizer had points,
/// by their controls; every other bundled profile had them at 0 dB.
const HEADPHONES_LEGACY: [(&str, f64); 4] = [
    ("bigeq:low", -3.0),
    ("bigeq:300", 2.0),
    ("bigeq:1k", 4.0),
    ("bigeq:3k", 1.5),
];

/// A device's changes of the six bands become the point gains that differ
/// from its profile's, each the level of the curve the device played (its
/// profile's bands with the person's changes over them) at its point; they
/// are also the person's own curve, which Custom brings back once another
/// curve played. A saved profile's own bands are not known here: they count
/// as 0 dB, as every profile's do while a headphone correction plays (see
/// `corrected_base`).
fn migrate_equalizer_changes(entry: &mut Adjustment) {
    use crate::controls::{LEGACY_EQUALIZER, legacy_points};
    let changed: Vec<(&str, f64)> = LEGACY_EQUALIZER
        .iter()
        .filter_map(|(old, _)| Some((*old, entry.changes.remove(*old)?)))
        .collect();
    if changed.is_empty() {
        return;
    }
    let corrected = entry.corrections.headphone_playing().is_some();
    let profile = |old: &str| {
        (entry.profile == "Headphones" && !corrected)
            .then(|| HEADPHONES_LEGACY.iter().find(|(name, _)| *name == old))
            .flatten()
            .map(|(_, gain)| *gain)
    };
    let played = |old: &str| {
        changed
            .iter()
            .find(|(name, _)| *name == old)
            .map(|(_, gain)| *gain)
            .or_else(|| profile(old))
    };
    let (before, now) = (legacy_points(profile), legacy_points(played));
    for ((name, gain), (_, standard)) in now.into_iter().zip(before) {
        if gain != standard {
            entry.changes.insert(name.to_string(), gain);
        }
        entry.custom_curve.insert(name.to_string(), gain);
    }
}

/// The points the Headphones profile had before version 6, by gain control.
fn headphones_points() -> [(&'static str, f64); big_eq::POINTS] {
    crate::controls::legacy_points(|old| {
        HEADPHONES_LEGACY
            .iter()
            .find(|(name, _)| *name == old)
            .map(|(_, gain)| *gain)
    })
}

/// The points of [`headphones_points`] a curve keeps exactly before it is
/// taken for one shaped over them: nobody draws three of them by chance.
const KEPT_POINTS: usize = 3;

/// An equalizer shaped over the curve Headphones had keeps it and turns the
/// voicing off: the person's own curve whatever the device plays now, which
/// Custom brings back later, and the changes while they play on Headphones
/// without a headphone correction, which plays neither. A curve is one of
/// these when it still holds the old points; before version 5 any shaped on
/// Headphones is.
fn keep_headphones_curve(entry: &mut Adjustment, version: u32) {
    use crate::controls::VOICE;
    let old = headphones_points();
    let kept = old
        .iter()
        .filter(|(name, gain)| *gain != 0.0 && entry.custom_curve.get(*name) == Some(gain))
        .count();
    let playing = entry.profile == "Headphones" && entry.corrections.headphone_playing().is_none();
    if kept < KEPT_POINTS && !(version < 5 && playing) {
        return;
    }
    if playing && entry.shaped() && !entry.changes.contains_key(VOICE) {
        // A point the changes leave out plays the profile's gain: the old one,
        // or in a file of version 5 perhaps none. The person's curve tells
        // which while it is what plays.
        let plays_custom = version >= 5
            && old.iter().all(|(name, _)| {
                entry
                    .changes
                    .get(*name)
                    .is_none_or(|gain| entry.custom_curve.get(*name) == Some(gain))
            });
        for (name, gain) in old {
            let custom = entry.custom_curve.get(name).filter(|_| plays_custom);
            let played = custom.copied().unwrap_or(gain);
            entry.changes.entry(name.to_string()).or_insert(played);
        }
        entry.changes.insert(VOICE.to_string(), 0.0);
    }
    if !entry.custom_curve.is_empty() {
        entry.custom_curve.insert(VOICE.to_string(), 0.0);
    }
}

/// An output's `node.name`, or its key, as they are kept: 1 to 256 bytes
/// without control characters.
pub fn valid_output_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 256 && !name.chars().any(char::is_control)
}

/// What the person said about an output on one Route, by its key.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Output {
    /// The output's key, as a device's (see [`Adjustment::device`]). Files
    /// keep it as `name`, the field that held the `node.name` before outputs
    /// had keys; on an output without a Route the two are the same.
    #[serde(rename = "name")]
    pub key: String,
    /// Automatic takes it for a headphone.
    #[serde(default)]
    pub headphone: bool,
    /// Automatic takes it for a speaker.
    #[serde(default)]
    pub speaker: bool,
    /// "Is this a speaker or headphones?", which BigSound asks of an output
    /// Automatic does not know, is not asked again.
    #[serde(default)]
    pub dismissed: bool,
}

/// Most outputs played on at once.
pub const TOGETHER_LIMIT: usize = 8;

/// The person's fine-tune of the outputs played on at once, in ms.
pub const SYNC_MS: std::ops::RangeInclusive<i32> = -200..=200;

/// The outputs the sound plays on at once (see [`crate::metadata::MULTI_OUTPUT`]).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MultiOutput {
    /// `node.name`s, 2 to [`TOGETHER_LIMIT`]; empty plays on the output in
    /// use alone.
    #[serde(default)]
    pub outputs: Vec<String>,
    /// How much later than the output in use the others play, within
    /// [`SYNC_MS`]; negative plays them earlier. Kept while empty.
    #[serde(default)]
    pub sync_ms: i32,
}

impl MultiOutput {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// The contents of `device-controls.json`: the devices and outputs
/// remembered, most recent first, at most [`LIMIT`] devices, and the
/// outputs played on at once.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Adjustments {
    /// Absent in files written before version 1.
    #[serde(default)]
    version: u32,
    #[serde(default)]
    devices: Vec<Adjustment>,
    #[serde(default)]
    outputs: Vec<Output>,
    /// Absent in files of builds without it, which drop it when they write.
    #[serde(default, skip_serializing_if = "MultiOutput::is_default")]
    pub multi_output: MultiOutput,
}

impl Default for Adjustments {
    fn default() -> Self {
        Self {
            version: VERSION,
            devices: Vec::new(),
            outputs: Vec::new(),
            multi_output: MultiOutput::default(),
        }
    }
}

impl Adjustments {
    /// What is remembered of device `device`, by its key.
    pub fn get(&self, device: &str) -> Option<&Adjustment> {
        self.devices.iter().find(|entry| entry.device == device)
    }

    /// Record `adjustment` as the newest, with the corrections the device
    /// holds (see [`Adjustments::correct`]). Returns whether anything
    /// changed.
    pub fn remember(&mut self, mut adjustment: Adjustment) -> bool {
        if let Some(entry) = self.get(&adjustment.device) {
            adjustment.corrections = entry.corrections.clone();
            if adjustment.custom_curve.is_empty() {
                adjustment.custom_curve = entry.custom_curve.clone();
            }
        }
        if self.devices.first() == Some(&adjustment) {
            return false;
        }
        self.devices
            .retain(|entry| entry.device != adjustment.device);
        self.devices.insert(0, adjustment);
        self.devices.truncate(LIMIT);
        true
    }

    /// Forget what the person chose and changed on each device, what they
    /// said of each output and the outputs playing together, as on first
    /// use. A device's corrections, measured for it, stay, in Automatic on
    /// the profile it played, and so does the answer that it is a headphone,
    /// without which an output Automatic does not know plays none of them.
    pub fn reset_keeping_corrections(&mut self) {
        self.multi_output = MultiOutput::default();
        self.devices.retain(|entry| !entry.corrections.is_empty());
        self.outputs = self
            .devices
            .iter()
            .map(|entry| self.output(&entry.device))
            .filter(|output| output.headphone)
            .map(|output| Output {
                dismissed: false,
                ..output
            })
            .collect();
        for entry in &mut self.devices {
            entry.changes.clear();
            entry.head_model = None;
            entry.chosen = Some(false);
            entry.custom_curve.clear();
        }
    }

    /// Keep `curve` as the equalizer points the person shaped on device
    /// `device`, which is remembered; nothing for a device not remembered.
    pub fn keep_curve(&mut self, device: &str, curve: BTreeMap<String, f64>) {
        if let Some(entry) = self.devices.iter_mut().find(|entry| entry.device == device) {
            entry.custom_curve = curve;
        }
    }

    /// Set the corrections of device `device`, which is remembered. Returns
    /// whether anything changed; `false` for a device not remembered.
    pub fn correct(&mut self, device: &str, corrections: Corrections) -> bool {
        let Some(entry) = self.devices.iter_mut().find(|entry| entry.device == device) else {
            return false;
        };
        if entry.corrections == corrections {
            return false;
        }
        entry.corrections = corrections;
        true
    }

    /// Point the devices that play profile `old` to `new`. Returns whether
    /// any did.
    pub fn rename_profile(&mut self, old: &str, new: &str) -> bool {
        let mut renamed = false;
        for entry in &mut self.devices {
            if entry.profile == old {
                entry.profile = new.to_string();
                renamed = true;
            }
        }
        renamed
    }

    /// What the person said about the output whose key is `key`; nothing,
    /// until they answer.
    pub fn output(&self, key: &str) -> Output {
        // An answer saved before outputs had keys names the node alone.
        let node = key.split_once("::").map_or(key, |(node, _)| node);
        let said = |name: &str| self.outputs.iter().find(|output| output.key == name);
        let mut output = said(key)
            .or_else(|| said(node))
            .cloned()
            .unwrap_or_default();
        output.key = key.to_string();
        output
    }

    /// The devices remembered, most recently adjusted first.
    pub fn devices(&self) -> &[Adjustment] {
        &self.devices
    }

    /// The outputs the person said something of, most recently first.
    pub fn outputs(&self) -> &[Output] {
        &self.outputs
    }

    /// Record `output` as the newest answer. Returns whether anything changed.
    pub fn set_output(&mut self, output: Output) -> bool {
        // An answer for the node alone, saved before outputs had keys, gives
        // way to the one given now.
        let node = output.key.split_once("::").map(|(node, _)| node);
        let legacy = self
            .outputs
            .iter()
            .any(|entry| Some(entry.key.as_str()) == node);
        if !legacy && self.output(&output.key) == output {
            return false;
        }
        self.outputs
            .retain(|entry| entry.key != output.key && Some(entry.key.as_str()) != node);
        if output.headphone || output.speaker || output.dismissed {
            self.outputs.insert(0, output);
            self.outputs.truncate(OUTPUTS_LIMIT);
        }
        true
    }

    /// Parse the saved file, keeping at most [`LIMIT`] devices and
    /// 32 outputs, and bring it to the current version.
    ///
    /// # Errors
    ///
    /// When the bytes are not the file's JSON.
    pub fn parse(bytes: &[u8]) -> serde_json::Result<Self> {
        let mut adjustments: Self = serde_json::from_slice(bytes)?;
        adjustments.devices.truncate(LIMIT);
        adjustments.outputs.truncate(OUTPUTS_LIMIT);
        let together = &mut adjustments.multi_output;
        let mut kept = Vec::new();
        for name in std::mem::take(&mut together.outputs) {
            if valid_output_name(&name) && !kept.contains(&name) && kept.len() < TOGETHER_LIMIT {
                kept.push(name);
            }
        }
        together.outputs = if kept.len() >= 2 { kept } else { Vec::new() };
        together.sync_ms = together.sync_ms.clamp(*SYNC_MS.start(), *SYNC_MS.end());
        for entry in &mut adjustments.devices {
            let read = std::mem::take(&mut entry.corrections);
            entry.corrections = read.clone().valid_only();
            if entry.corrections != read {
                crate::redact::warn(&format!(
                    "device-controls.json: a correction of '{}' is out of range; \
                     it is not played",
                    crate::state::printable(&entry.device)
                ));
            }
        }
        if adjustments.version < 1 {
            let (name, release) = crate::controls::FIXED_RELEASE;
            for entry in &mut adjustments.devices {
                entry.changes.entry(name.to_string()).or_insert(release);
            }
        }
        if adjustments.version < 3 {
            use crate::controls::{AZIMUTH, HRTF_MODE};
            for entry in &mut adjustments.devices {
                let azimuth = entry
                    .changes
                    .get(HRTF_MODE)
                    .and_then(|&mode| crate::profiles::legacy_azimuth(mode));
                if let Some(azimuth) = azimuth {
                    entry.changes.entry(AZIMUTH.to_string()).or_insert(azimuth);
                }
            }
        }
        if adjustments.version < 4 {
            use crate::controls::{LEGACY_LEVEL, LEVEL};
            for entry in &mut adjustments.devices {
                migrate_equalizer_changes(entry);
                // Even volume moves from the compressor to the leveler.
                if !entry.changes.contains_key(LEVEL)
                    && let Some(amount) = entry.changes.remove(LEGACY_LEVEL)
                {
                    entry.changes.insert(LEVEL.to_string(), amount);
                }
            }
        }
        if adjustments.version < 5 {
            use crate::controls::{FIXED_RELEASE, LIMITER};
            for entry in &mut adjustments.devices {
                let adjusted = entry.changes.keys().any(|name| name != FIXED_RELEASE.0);
                if adjusted && UNLIMITED_IN_5.contains(&entry.profile.as_str()) {
                    entry.changes.entry(LIMITER.to_string()).or_insert(1.0);
                }
            }
        }
        if adjustments.version < 6 {
            for entry in &mut adjustments.devices {
                keep_headphones_curve(entry, adjustments.version);
            }
        }
        adjustments.version = VERSION;
        Ok(adjustments)
    }

    /// The text of the file, which [`Adjustments::parse`] reads.
    ///
    /// # Panics
    ///
    /// Never: it holds plain strings and finite numbers.
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("plain strings and finite numbers")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adjustment(device: &str, mix: f64) -> Adjustment {
        Adjustment {
            device: device.into(),
            profile: "Headphones".into(),
            changes: [("bigbass:mix".to_string(), mix)].into(),
            head_model: None,
            chosen: Some(false),
            corrections: Corrections::default(),
            custom_curve: BTreeMap::new(),
        }
    }

    #[test]
    fn newest_device_first_and_bounded() {
        let mut adjustments = Adjustments::default();
        for i in 0..20 {
            assert!(adjustments.remember(adjustment(&format!("sink{i}"), 0.1)));
        }
        assert!(adjustments.remember(adjustment("sink5", 0.2)));
        assert!(!adjustments.remember(adjustment("sink5", 0.2)));
        assert_eq!(adjustments.devices.len(), LIMIT);
        assert_eq!(adjustments.devices[0], adjustment("sink5", 0.2));
        assert_eq!(adjustments.devices[1].device, "sink19");
        assert!(adjustments.get("sink0").is_none());
    }

    #[test]
    fn saved_file_keeps_the_bound() {
        let mut adjustments = Adjustments::default();
        for i in 0..40 {
            adjustments
                .devices
                .push(adjustment(&format!("sink{i}"), 0.1));
            adjustments.outputs.push(Output {
                key: format!("sink{i}"),
                headphone: true,
                ..Output::default()
            });
        }
        let parsed = Adjustments::parse(adjustments.to_json().as_bytes()).unwrap();
        assert_eq!(parsed.devices.len(), LIMIT);
        assert_eq!(parsed.outputs.len(), OUTPUTS_LIMIT);
        assert!(Adjustments::parse(b"[1, 2]").is_err());
    }

    /// Guards: persisted data: a device adjusted while its profile played
    /// with the limiter keeps it; one left as it was, or on a profile that
    /// kept its limiter, follows the profile.
    #[test]
    fn adjusted_devices_keep_the_limiter() {
        let old = br#"{"version": 4, "devices": [
            {"device": "tuned", "profile": "Headphones", "changes": {"bigbass:mix": 0.6}},
            {"device": "untouched", "profile": "Headphones", "changes": {"bigloud:release_ms": 50.0}},
            {"device": "bluetooth", "profile": "Bluetooth", "changes": {"bigbass:mix": 0.6}},
            {"device": "studio", "profile": "Studio Reference", "changes": {"bigbass:mix": 0.6}},
            {"device": "chosen", "profile": "Laptop Speaker", "changes": {"bigloud:limiter": 0.0, "bigbass:mix": 0.6}}
        ]}"#;
        let parsed = Adjustments::parse(old).unwrap();
        let limiter = |device: &str| {
            parsed
                .get(device)
                .unwrap()
                .changes
                .get("bigloud:limiter")
                .copied()
        };
        assert_eq!(limiter("tuned"), Some(1.0));
        assert_eq!(limiter("untouched"), None);
        assert_eq!(limiter("bluetooth"), None);
        assert_eq!(limiter("studio"), None);
        assert_eq!(limiter("chosen"), Some(0.0));
        let again = Adjustments::parse(parsed.to_json().as_bytes()).unwrap();
        assert_eq!(again, parsed);
    }

    #[test]
    fn old_file_keeps_limiter_release() {
        let old = br#"{"devices": [{"device": "sink0", "profile": "Headphones",
            "changes": {"bigbass:mix": 0.1}}]}"#;
        let parsed = Adjustments::parse(old).unwrap();
        let entry = parsed.get("sink0").unwrap();
        assert_eq!(entry.changes["bigloud:release_ms"], 50.0);
        assert_eq!(entry.changes["bigbass:mix"], 0.1);
        // Written back, it reads as current: no release is added again.
        let mut current = Adjustments::default();
        current.remember(adjustment("sink0", 0.1));
        let parsed = Adjustments::parse(current.to_json().as_bytes()).unwrap();
        assert_eq!(parsed, current);
        assert_eq!(Adjustments::parse(b"{}").unwrap(), Adjustments::default());
    }

    #[test]
    fn version_one_records_no_choice() {
        let old = br#"{"version": 1, "devices": [{"device": "sink0",
            "profile": "Gaming", "changes": {}}]}"#;
        let parsed = Adjustments::parse(old).unwrap();
        assert_eq!(parsed.get("sink0").unwrap().chosen, None);
        assert!(parsed.get("sink0").unwrap().changes.is_empty());
        let written = parsed.to_json();
        assert!(written.contains("\"version\": 6") && !written.contains("chosen"));
    }

    /// Oracle: the RBJ cookbook curve of the six bands, Headphones' with the
    /// person's changes over them, at each point (computed apart, in
    /// float64): they are the changes and the person's own curve, and the
    /// voicing, the same curve again, is off.
    #[test]
    fn version_three_gains_become_points() {
        let old = br#"{"version": 3, "devices": [{"device": "sink0",
            "profile": "Headphones", "changes": {"bigeq:low": -2.0,
            "bigeq:6k": 1.5, "bigbass:mix": 0.2}}]}"#;
        let parsed = Adjustments::parse(old).unwrap();
        let played = [
            -2.0, -1.6, -0.7, 1.2, 2.4, 2.6, 4.4, 2.3, 2.4, 2.0, 0.4, 0.1,
        ];
        let gain = |index: usize| format!("bigeq:{}_gain", index + 1);
        // Adjusted on Headphones, it keeps the limiter that profile had.
        let mut wanted = BTreeMap::from([
            ("bigbass:mix".to_string(), 0.2),
            ("bigloud:limiter".to_string(), 1.0),
        ]);
        let mut custom: BTreeMap<String, f64> =
            (0..12).map(|index| (gain(index), played[index])).collect();
        custom.insert("bighrtf:voice".to_string(), 0.0);
        wanted.extend(custom.clone());
        assert_eq!(parsed.get("sink0").unwrap().changes, wanted);
        assert_eq!(parsed.get("sink0").unwrap().custom_curve, custom);
    }

    /// Guards: persisted data: an equalizer shaped over the curve Headphones
    /// had plays as it did, once; a device left on its profile, one corrected
    /// and one shaped since then keep what they play.
    #[test]
    fn headphone_curve_plays_once() {
        let device = |name: &str, changes: &str, more: &str| {
            format!(
                r#"{{"device": "{name}", "profile": "Headphones", "changes": {{{changes}}}{more}}}"#
            )
        };
        let old_curve = r#", "custom_curve": {"bigeq:1_gain": -2.9, "bigeq:2_gain": -2.5,
            "bigeq:3_gain": -1.2, "bigeq:7_gain": 6.0, "bigeq:12_gain": 0.0}"#;
        let new_curve = r#", "custom_curve": {"bigeq:1_gain": 0.0, "bigeq:7_gain": 4.4,
            "bigeq:12_gain": 0.0}"#;
        let corrected = r#", "corrections": {"headphone":
            {"name": "HD 600", "preamp_db": -3.0, "filters": []}}"#;
        let zeroed = r#", "custom_curve": {"bigeq:1_gain": -2.9, "bigeq:2_gain": -2.5,
            "bigeq:3_gain": -1.2, "bigeq:5_gain": 2.4, "bigeq:7_gain": 0.0}"#;
        let boosted = r#", "custom_curve": {"bigeq:7_gain": 6.0, "bigeq:12_gain": 3.0}"#;
        let zeros = r#", "custom_curve": {"bigeq:5_gain": 0.0, "bigeq:7_gain": 6.0}"#;
        let flat = r#""bigeq:5_gain": 0.0, "bigeq:7_gain": 0.0"#;
        let seven = r#""bigeq:7_gain": 6.0"#;
        let migrated = |version: u32, entry: String| {
            let file = format!(r#"{{"version": {version}, "devices": [{entry}]}}"#);
            let parsed = Adjustments::parse(file.as_bytes()).unwrap();
            let again = Adjustments::parse(parsed.to_json().as_bytes()).unwrap();
            assert_eq!(again, parsed);
            let entry = parsed.get("a").unwrap();
            let gain = |name: &str| entry.changes.get(name).copied();
            (
                gain("bighrtf:voice"),
                gain("bigeq:7_gain"),
                gain("bigeq:5_gain"),
                entry.custom_curve.get("bighrtf:voice").copied(),
            )
        };
        let whole = (Some(0.0), Some(6.0), Some(2.4));
        for (version, entry, wanted) in [
            (4, device("a", seven, ""), (whole.0, whole.1, whole.2, None)),
            (
                4,
                device("a", seven, old_curve),
                (whole.0, whole.1, whole.2, Some(0.0)),
            ),
            (
                5,
                device("a", seven, old_curve),
                (whole.0, whole.1, whole.2, Some(0.0)),
            ),
            (5, device("a", "", old_curve), (None, None, None, Some(0.0))),
            (5, device("a", seven, ""), (None, Some(6.0), None, None)),
            (
                5,
                device("a", seven, new_curve),
                (None, Some(6.0), None, None),
            ),
            (
                4,
                device("a", r#""bigbass:mix": 0.2"#, ""),
                (None, None, None, None),
            ),
            (
                4,
                device("a", seven, corrected),
                (None, Some(6.0), None, None),
            ),
            // Shaped over the old points and saved again since: the point the
            // person took to 0 dB is the profile's, so no change.
            (
                5,
                device("a", r#""bigeq:5_gain": 2.4"#, zeroed),
                (Some(0.0), Some(0.0), Some(2.4), Some(0.0)),
            ),
            // Shaped over a correction since removed.
            (
                4,
                device("a", seven, zeros),
                (Some(0.0), Some(6.0), Some(2.4), Some(0.0)),
            ),
            // Flat over the old points, a boost at the last one put by.
            (
                4,
                device("a", flat, boosted),
                (Some(0.0), Some(0.0), Some(0.0), Some(0.0)),
            ),
            // Another profile or a correction plays: the curve waits for Custom.
            (
                5,
                device("a", "", old_curve).replace("Headphones", "Studio Reference"),
                (None, None, None, Some(0.0)),
            ),
            (
                5,
                device("a", "", &format!("{old_curve}{corrected}")),
                (None, None, None, Some(0.0)),
            ),
            (
                6,
                device("a", seven, old_curve),
                (None, Some(6.0), None, None),
            ),
        ] {
            assert_eq!(
                migrated(version, entry.clone()),
                wanted,
                "version {version}: {entry}"
            );
        }
    }

    /// Guards: persisted data: a stored hearing correction out of its ranges
    /// is dropped on reading, never played; the headphone one stays.
    #[test]
    fn invalid_hearing_dropped() {
        let old = br#"{"version": 4, "devices": [{"device": "sink0", "profile": "Headphones",
            "corrections": {"headphone": {"name": "HD 600", "preamp_db": -3.0, "filters": []},
            "hearing": {"results": [
                [{"heard": -10.0}, {"heard": -60.0}, {"heard": -60.0}, {"heard": -60.0}, {"heard": -60.0}, {"heard": -60.0}],
                [{"heard": -60.0}, {"heard": -60.0}, {"heard": -60.0}, {"heard": -60.0}, {"heard": -60.0}, {"heard": -60.0}]]}}}]}"#;
        let parsed = Adjustments::parse(old).unwrap();
        let corrections = &parsed.get("sink0").unwrap().corrections;
        assert!(corrections.hearing.is_none());
        assert!(corrections.headphone.is_some());
    }

    /// Guards: persisted format: while its headphone correction played, a
    /// Headphones device played the person's bands over 0 dB, as a flat
    /// profile's device does, so both migrate alike.
    #[test]
    fn corrected_headphones_migrate_flat() {
        let old = br#"{"version": 3, "devices": [
            {"device": "corrected", "profile": "Headphones", "changes": {"bigeq:1k": -2.0},
             "corrections": {"headphone": {"name": "HD 600", "preamp_db": -3.0, "filters": []}}},
            {"device": "flat", "profile": "Studio Reference", "changes": {"bigeq:1k": -2.0}}]}"#;
        let parsed = Adjustments::parse(old).unwrap();
        let (corrected, flat) = (
            parsed.get("corrected").unwrap(),
            parsed.get("flat").unwrap(),
        );
        assert!(corrected.corrections.headphone_playing().is_some());
        // Only Headphones played with the limiter, which it keeps.
        let mut changes = corrected.changes.clone();
        assert_eq!(changes.remove("bigloud:limiter"), Some(1.0));
        assert_eq!(changes, flat.changes);
        assert_eq!(corrected.custom_curve, flat.custom_curve);
        assert_eq!(corrected.changes["bigeq:7_gain"], -2.0);
    }

    /// A device whose voicing the person changed before the angle was a
    /// control keeps the angle that voicing played at: Natural 30°,
    /// Intense 47°.
    #[test]
    fn version_two_voicing_keeps_its_angle() {
        let old = br#"{"version": 2, "devices": [
            {"device": "a", "profile": "Headphones", "changes": {"bighrtf:mode": 1.0}},
            {"device": "b", "profile": "Mine", "changes": {"bighrtf:mode": 2.0}},
            {"device": "c", "profile": "Headphones", "changes": {"bighrtf:mode": 0.0}},
            {"device": "d", "profile": "Headphones", "changes": {"bigbass:mix": 0.1}}]}"#;
        let parsed = Adjustments::parse(old).unwrap();
        let azimuth = |device| {
            let entry = parsed.get(device).unwrap();
            entry.changes.get("bighrtf:azimuth").copied()
        };
        assert_eq!(
            ["a", "b", "c", "d"].map(azimuth),
            [Some(30.0), Some(47.0), None, None]
        );
        let again = Adjustments::parse(parsed.to_json().as_bytes()).unwrap();
        assert_eq!(again, parsed);
    }

    #[test]
    fn output_answer_persists_until_cleared() {
        let mut adjustments = Adjustments::default();
        let headphone = Output {
            key: "bluez_output.AA.1".into(),
            headphone: true,
            ..Output::default()
        };
        let speaker = Output {
            key: "alsa_output.usb-Dac-00.analog-stereo::analog-output".into(),
            speaker: true,
            ..Output::default()
        };
        for answer in [&headphone, &speaker] {
            assert!(adjustments.set_output(answer.clone()));
            assert!(!adjustments.set_output(answer.clone()));
        }
        let parsed = Adjustments::parse(adjustments.to_json().as_bytes()).unwrap();
        assert_eq!(parsed.output(&headphone.key), headphone);
        assert_eq!(parsed.output(&speaker.key), speaker);
        assert!(!parsed.output("bluez_output.BB.1").headphone);
        assert!(
            !parsed
                .output("alsa_output.usb-Dac-00.analog-stereo::analog-output-headphones")
                .speaker
        );
        assert!(adjustments.set_output(Output {
            headphone: false,
            ..headphone
        }));
        assert!(adjustments.set_output(Output {
            speaker: false,
            ..speaker
        }));
        assert!(adjustments.outputs.is_empty());
    }

    /// A file written before the speaker answer reads every output as no
    /// speaker, keeping what else it said; a recording answer, which no
    /// output takes, reads as none.
    #[test]
    fn output_without_speaker_reads_false() {
        let old = br#"{"version": 3, "outputs": [
            {"name": "bluez_output.AA.1", "headphone": true, "dismissed": false},
            {"name": "alsa_output.usb-Mic-00.analog-stereo", "recording": true, "dismissed": true}]}"#;
        let parsed = Adjustments::parse(old).unwrap();
        let said = |key| {
            let output = parsed.output(key);
            (output.headphone, output.speaker, output.dismissed)
        };
        assert_eq!(said("bluez_output.AA.1"), (true, false, false));
        // Read by the key of the node on a Route, as outputs are now.
        assert_eq!(
            said("bluez_output.AA.1::headset-output"),
            (true, false, false)
        );
        assert_eq!(
            parsed.output("bluez_output.AA.1::headset-output").key,
            "bluez_output.AA.1::headset-output"
        );
        assert_eq!(
            said("alsa_output.usb-Mic-00.analog-stereo"),
            (false, false, true)
        );
    }

    /// Guards: persisted data: restoring the defaults forgets the choices
    /// and answers of every device and output, and keeps each device's
    /// corrections, in Automatic with nothing changed, with the answer that
    /// it is a headphone.
    #[test]
    fn reset_keeps_only_corrections() {
        let mut adjustments = Adjustments::default();
        adjustments.remember(adjustment("plain", 0.2));
        let mut measured = Adjustment {
            chosen: Some(true),
            head_model: Some(crate::head_model::HeadModel::default()),
            custom_curve: [("bigeq:1_gain".to_string(), 3.0)].into(),
            ..adjustment("measured", 0.3)
        };
        measured.corrections = corrected();
        adjustments.remember(measured);
        adjustments.set_output(Output {
            key: "plain".into(),
            headphone: true,
            ..Output::default()
        });
        let headphone = Output {
            key: "measured".into(),
            headphone: true,
            ..Output::default()
        };
        adjustments.set_output(Output {
            dismissed: true,
            ..headphone.clone()
        });
        adjustments.multi_output.outputs = vec!["a".into(), "b".into()];
        adjustments.reset_keeping_corrections();
        assert!(adjustments.get("plain").is_none());
        let kept = adjustments.get("measured").unwrap();
        assert_eq!(kept.corrections, corrected());
        assert!(kept.changes.is_empty() && kept.custom_curve.is_empty());
        assert_eq!((kept.chosen, &kept.head_model), (Some(false), &None));
        assert_eq!(adjustments.outputs(), [headphone]);
        assert_eq!(adjustments.multi_output, MultiOutput::default());
    }

    /// An answer saved under the node alone, before outputs had keys, stays
    /// with the device its Restore keeps, under the device's key, and gives
    /// way to the next answer about that output.
    #[test]
    fn legacy_answers_follow_their_output() {
        let mut adjustments = Adjustments::default();
        let mut measured = adjustment("sink::headphones", 0.3);
        measured.corrections = corrected();
        adjustments.remember(measured);
        adjustments.set_output(Output {
            key: "sink".into(),
            headphone: true,
            ..Output::default()
        });
        let mut reset = adjustments.clone();
        reset.reset_keeping_corrections();
        let kept = Output {
            key: "sink::headphones".into(),
            headphone: true,
            ..Output::default()
        };
        assert_eq!(reset.outputs(), std::slice::from_ref(&kept));
        assert!(adjustments.output("sink::headphones").headphone);
        // The same answer, given again, is kept under the key alone.
        assert!(adjustments.set_output(kept.clone()));
        assert_eq!(adjustments.outputs(), [kept]);
        adjustments.set_output(Output {
            key: "sink::headphones".into(),
            ..Output::default()
        });
        assert!(!adjustments.output("sink::headphones").headphone);
        assert!(adjustments.outputs().is_empty());
    }

    fn corrected() -> crate::correction::Corrections {
        use crate::correction::{Filter, FilterKind, Headphone};
        crate::correction::Corrections {
            headphone: Some(Headphone {
                name: "HD 600".into(),
                preamp_db: -6.2,
                filters: vec![Filter {
                    kind: FilterKind::LowShelf,
                    freq_hz: 105.0,
                    q: 0.7,
                    gain_db: 5.5,
                }],
                off: false,
            }),
            hearing: None,
        }
    }

    /// A correction stays with its device when the person changes what the
    /// device plays, and reads back from the file.
    #[test]
    fn correction_survives_other_changes() {
        let mut adjustments = Adjustments::default();
        assert!(!adjustments.correct("sink0", corrected()));
        adjustments.remember(adjustment("sink0", 0.1));
        assert!(adjustments.correct("sink0", corrected()));
        assert!(!adjustments.correct("sink0", corrected()));
        adjustments.remember(adjustment("sink0", 0.2));
        assert_eq!(adjustments.get("sink0").unwrap().corrections, corrected());
        let parsed = Adjustments::parse(adjustments.to_json().as_bytes()).unwrap();
        assert_eq!(parsed, adjustments);
        assert!(adjustments.correct("sink0", Default::default()));
        assert!(!adjustments.to_json().contains("corrections"));
    }

    /// A correction the file holds out of the label's range is not played;
    /// the rest of the device's entry is.
    #[test]
    fn out_of_range_correction_is_dropped() {
        let mut adjustments = Adjustments::default();
        adjustments.remember(adjustment("sink0", 0.1));
        adjustments.correct("sink0", corrected());
        let json = adjustments.to_json().replace("5.5", "55.0");
        let parsed = Adjustments::parse(json.as_bytes()).unwrap();
        let entry = parsed.get("sink0").unwrap();
        assert!(entry.corrections.is_empty());
        assert_eq!(entry.changes["bigbass:mix"], 0.1);
    }

    /// What a file holds of the outputs played on at once, as read.
    #[test]
    fn multi_output_read_within_bounds() {
        let sinks = |count: usize| (0..count).map(|i| format!("sink{i}")).collect::<Vec<_>>();
        let named = |names: &[&str]| {
            names
                .iter()
                .map(|name| (*name).to_owned())
                .collect::<Vec<_>>()
        };
        let cases = [
            ("{}".to_owned(), vec![], 0),
            (
                r#"{"multi_output": {"outputs": ["a", "b"], "sync_ms": 30}}"#.to_owned(),
                named(&["a", "b"]),
                30,
            ),
            (
                r#"{"multi_output": {"outputs": ["a", "a"], "sync_ms": -30}}"#.to_owned(),
                vec![],
                -30,
            ),
            (
                r#"{"multi_output": {"outputs": ["a", "", "b\u0001"]}}"#.to_owned(),
                vec![],
                0,
            ),
            (
                r#"{"multi_output": {"outputs": ["a", "b"], "sync_ms": 900}}"#.to_owned(),
                named(&["a", "b"]),
                200,
            ),
            (
                r#"{"multi_output": {"outputs": ["a", "b"], "sync_ms": -900}}"#.to_owned(),
                named(&["a", "b"]),
                -200,
            ),
            (
                serde_json::json!({"multi_output": {"outputs": sinks(10)}}).to_string(),
                sinks(TOGETHER_LIMIT),
                0,
            ),
        ];
        for (json, outputs, sync_ms) in cases {
            let parsed = Adjustments::parse(json.as_bytes()).unwrap();
            assert_eq!(parsed.multi_output.outputs, outputs, "{json}");
            assert_eq!(parsed.multi_output.sync_ms, sync_ms, "{json}");
            let again = Adjustments::parse(parsed.to_json().as_bytes()).unwrap();
            assert_eq!(again, parsed, "{json}");
        }
        assert!(!Adjustments::default().to_json().contains("multi_output"));
    }

    #[test]
    fn renamed_profile_keeps_its_devices() {
        let mut adjustments = Adjustments::default();
        adjustments.remember(adjustment("sink0", 0.1));
        assert!(adjustments.rename_profile("Headphones", "Mine"));
        assert!(!adjustments.rename_profile("Headphones", "Mine"));
        assert_eq!(adjustments.get("sink0").unwrap().profile, "Mine");
    }
}
