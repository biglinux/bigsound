//! Each microphone's volume as the microphone app levels it: whether a
//! calibration pass set it for somebody's voice, whether its level daemon
//! moves it with the voice, and the limits it keeps to. The app keeps both
//! in its settings by the microphone's `node.name`; this crate reads them
//! through the app's command line, found beside the running executable.

use crate::{Error, tool};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

/// The file of [`learned_voice_dir`] that keeps the average voice and the
/// equalizer points learned from it, by microphone.
pub const VOICE_CURVES: &str = "voice-curves.json";

/// Where the microphone app keeps what it learned of the person's voice;
/// `None` without a state folder.
#[must_use]
pub fn learned_voice_dir() -> Option<PathBuf> {
    big_os_kit::settings::state_home_checked().map(|state| state.join("biglinux-microphone"))
}

/// How one microphone's volume is leveled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Leveling {
    /// A calibration pass set the volume for somebody's voice.
    pub calibrated: bool,
    /// The level daemon moves the volume with the voice.
    pub automatic: bool,
    /// The lowest and highest volume, in percent, the level daemon keeps
    /// to; `None` without limits.
    pub range: Option<(u32, u32)>,
}

impl Leveling {
    /// The leveling of the microphone `name`, a `node.name` the app keeps
    /// nothing for.
    #[must_use]
    pub fn unset(name: &str) -> Self {
        Leveling {
            calibrated: false,
            automatic: leveled_by_default(name),
            range: None,
        }
    }
}

/// Whether the level daemon moves the volume of the microphone `name`, a
/// `node.name`, until somebody chooses. Not in a pro-audio profile, whose
/// person sets levels by hand.
#[must_use]
pub fn leveled_by_default(name: &str) -> bool {
    !name.contains(".pro-input-")
}

#[derive(Deserialize)]
struct Settings {
    #[serde(default)]
    mic_calibration: Calibrations,
}

#[derive(Default, Deserialize)]
struct Calibrations {
    #[serde(default)]
    devices: BTreeMap<String, Calibration>,
}

/// What the app keeps of a pass, as `wpctl` volume fractions, 0 to 3.
#[derive(Deserialize)]
struct Calibration {
    #[serde(default)]
    volume: f64,
    automatic: Option<bool>,
    min_volume: Option<f64>,
    max_volume: Option<f64>,
}

impl Calibration {
    fn leveling(&self, name: &str) -> Leveling {
        let sane = |fraction: &f64| (0.0..=3.0).contains(fraction);
        let bounds = self
            .min_volume
            .filter(sane)
            .zip(self.max_volume.filter(sane))
            .filter(|(low, high)| low <= high);
        let percent = |fraction: f64| (fraction * 100.0).round() as u32;
        // Bounds that round to one percentage are one level, no range.
        let range = bounds
            .map(|(low, high)| (percent(low), percent(high)))
            .filter(|(low, high)| low < high);
        Leveling {
            calibrated: self.volume.is_finite() && self.volume > 0.0,
            automatic: self
                .automatic
                .unwrap_or_else(|| bounds.is_some() || leveled_by_default(name)),
            range,
        }
    }
}

/// How long reading the settings may take.
const READ_TIMEOUT: Duration = Duration::from_secs(5);

/// How long writing a range may take: it waits for the settings' lock.
const CHANGE_TIMEOUT: Duration = Duration::from_secs(15);

/// The leveling of each microphone the app keeps one for, by `node.name`,
/// from the settings `printed`.
fn parse(printed: &[u8]) -> Result<BTreeMap<String, Leveling>, String> {
    let settings: Settings = serde_json::from_slice(printed).map_err(|e| e.to_string())?;
    Ok(settings
        .mic_calibration
        .devices
        .iter()
        .map(|(name, calibration)| (name.clone(), calibration.leveling(name)))
        .collect())
}

/// The leveling of each microphone the app keeps one for, by `node.name`.
///
/// # Errors
///
/// [`Error::Failed`] when the command line cannot read the settings, or
/// prints what is no such answer.
pub fn read() -> Result<BTreeMap<String, Leveling>, Error> {
    let printed = crate::microphone_chains::run(&["settings"], READ_TIMEOUT)?;
    parse(&printed).map_err(|e| Error::Failed(format!("{} settings: {e}", tool::MICROPHONE_CLI)))
}

/// The level daemon moves the volume of `microphone`, a `node.name`, with the
/// voice, or leaves it where it is.
///
/// # Errors
///
/// [`Error::Failed`] when the command line refuses the microphone or cannot
/// save: nothing changed then.
pub fn set_automatic(microphone: &str, automatic: bool) -> Result<(), Error> {
    let word = if automatic { "on" } else { "off" };
    crate::microphone_chains::run(&["automatic-volume", word, microphone], CHANGE_TIMEOUT).map(drop)
}

/// The level daemon keeps the volume of `microphone`, a `node.name`, between
/// the two volumes of `range` in percent, or has no limits for `None`.
///
/// # Errors
///
/// [`Error::Failed`] when the command line refuses the range or the
/// microphone, or cannot save: nothing changed then.
pub fn set_range(microphone: &str, range: Option<(u32, u32)>) -> Result<(), Error> {
    let bounds = range.map(|(low, high)| [low.to_string(), high.to_string()]);
    let mut args = vec!["level-range"];
    match &bounds {
        Some([low, high]) => args.extend([low.as_str(), high.as_str()]),
        None => args.push("off"),
    }
    args.push(microphone);
    crate::microphone_chains::run(&args, CHANGE_TIMEOUT).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Oracle: the microphone app's own reading of a pass, a volume above
    /// zero, and of a range, both bounds within 0 to 3 and apart once
    /// rounded to percent.
    #[test]
    fn leveling_read_from_settings() {
        let printed = br#"{"mic_calibration":{"devices":{
            "calibrated":{"volume":1.4},
            "ranged":{"volume":1.4,"min_volume":0.9,"max_volume":2.1},
            "drawn by hand":{"volume":0.0,"min_volume":0.5,"max_volume":1.0},
            "one level":{"volume":1.0,"min_volume":1.001,"max_volume":1.004},
            "half a range":{"volume":1.0,"min_volume":0.5},
            "past 300 %":{"volume":1.0,"min_volume":0.5,"max_volume":3.5},
            "still":{"volume":1.0,"automatic":false,"min_volume":0.5,"max_volume":1.0},
            "alsa_input.usb-x.pro-input-0":{"volume":1.0},
            "alsa_input.usb-w.pro-input-0":{"volume":1.0,"min_volume":1.001,"max_volume":1.004},
            "alsa_input.usb-y.pro-input-0":{"volume":1.0,"automatic":true}
        }},"noise_reduction":{"enabled":true}}"#;
        let read = parse(printed).unwrap();
        let leveling = |calibrated, range| Leveling {
            calibrated,
            automatic: true,
            range,
        };
        assert_eq!(read["calibrated"], leveling(true, None));
        assert_eq!(read["ranged"], leveling(true, Some((90, 210))));
        assert_eq!(read["drawn by hand"], leveling(false, Some((50, 100))));
        assert_eq!(read["one level"], leveling(true, None));
        assert_eq!(read["half a range"], leveling(true, None));
        assert_eq!(read["past 300 %"], leveling(true, None));
        assert!(!read["still"].automatic, "turned off, with its limits kept");
        assert!(!read["alsa_input.usb-x.pro-input-0"].automatic);
        assert!(read["alsa_input.usb-y.pro-input-0"].automatic);
        assert_eq!(read["alsa_input.usb-w.pro-input-0"], leveling(true, None));
        assert!(!Leveling::unset("alsa_input.usb-z.pro-input-0").automatic);
        assert!(Leveling::unset("alsa_input.pci-0.analog-stereo").automatic);
        assert!(parse(b"{}").unwrap().is_empty());
        assert!(parse(b"{broken").is_err());
        assert!(parse(br#"{"mic_calibration":{"devices":3}}"#).is_err());
    }
}
