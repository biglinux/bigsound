//! Each microphone's own chain: the noise filter and the effects after it,
//! for a microphone the person tuned apart from the others. They are kept
//! in `$XDG_CONFIG_HOME/bigsound/microphone-chains.json` by the key
//! `processing.lua` gives the microphone (`<node.name>::<Route>`, or the
//! name alone), so each socket of a card has its own. A microphone without
//! one follows the microphone app's settings.
//!
//! What a chain holds is the microphone app's: the sections of its
//! settings that make up the chain, which it renders into the microphone's
//! `capture.<key>` entry of the mirror. This crate keeps them whole without
//! reading them, and asks the app's command line, found beside the running
//! executable, to show, render and change them, and the app's own chain,
//! which every microphone without one follows (see [`Owner::Every`]).

use crate::metadata::{EVERY_MICROPHONE, microphone_key};
use crate::state_files::valid_voice_program;
use crate::{Error, tool};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::Duration;

/// The format's version: an object of `version` and `microphones`.
/// Version 2: a chain's voice sensitivity is its own; before, the app's
/// applied to every chain, so a chain of version 1 keeps none and follows
/// the app's.
pub const VERSION: u32 = 2;

/// Most microphones remembered.
pub const LIMIT: usize = 64;

/// The largest file read.
pub(crate) const FILE_LIMIT: usize = 256 * 1024;

/// One microphone's chain, as the microphone app writes it.
pub type Chain = serde_json::Map<String, serde_json::Value>;

/// The chains of the microphones that have their own, by key.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MicrophoneChains(BTreeMap<String, Chain>);

#[derive(Serialize, Deserialize)]
struct OnDisk {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    microphones: BTreeMap<String, Chain>,
}

/// A key `processing.lua` can give a microphone: a name that fits a
/// metadata key and a line of text.
pub fn valid_key(key: &str) -> bool {
    valid_voice_program(key)
}

impl MicrophoneChains {
    /// The chains file `bytes` hold.
    ///
    /// # Errors
    ///
    /// When they are no such object, a key is not one a microphone has, or
    /// they hold more than [`LIMIT`] microphones.
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        let file: OnDisk = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        if let Some(key) = file.microphones.keys().find(|key| !valid_key(key)) {
            return Err(format!("'{key}' names no microphone"));
        }
        if file.microphones.len() > LIMIT {
            return Err(format!("more than {LIMIT} microphones"));
        }
        let mut microphones = file.microphones;
        if file.version < 2 {
            for chain in microphones.values_mut() {
                if let Some(serde_json::Value::Object(noise)) = chain.get_mut("noise_reduction") {
                    noise.remove("voice_sensitivity");
                }
            }
        }
        Ok(Self(microphones))
    }

    /// The file's contents.
    ///
    /// # Panics
    ///
    /// Never: every map in the file is keyed by text.
    pub fn to_json(&self) -> Vec<u8> {
        let file = OnDisk {
            version: VERSION,
            microphones: self.0.clone(),
        };
        serde_json::to_vec(&file).expect("JSON objects by text keys")
    }

    /// The chain of microphone `key`; `None` while it follows the
    /// microphone app's settings.
    pub fn get(&self, key: &str) -> Option<&Chain> {
        self.0.get(key)
    }

    /// Every microphone with its own chain, by key.
    pub fn iter(&self) -> impl Iterator<Item = (&String, &Chain)> {
        self.0.iter()
    }

    /// Give microphone `key` its own `chain`.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`] for a key no microphone has;
    /// [`Error::LimitsExceeded`] for a new one past [`LIMIT`], or for one the
    /// file could not hold within its reader's size limit, which refuses it.
    pub fn set(&mut self, key: &str, chain: Chain) -> Result<(), Error> {
        if !valid_key(key) {
            return Err(Error::Refused(
                "a microphone's key is 1 to 256 bytes without control characters".into(),
            ));
        }
        if !self.0.contains_key(key) && self.0.len() >= LIMIT {
            return Err(Error::LimitsExceeded(format!(
                "at most {LIMIT} microphones keep their own settings"
            )));
        }
        let before = self.0.insert(key.to_owned(), chain);
        if self.to_json().len() > FILE_LIMIT {
            match before {
                Some(before) => self.0.insert(key.to_owned(), before),
                None => self.0.remove(key),
            };
            return Err(Error::LimitsExceeded(format!(
                "the microphones' own settings would pass {FILE_LIMIT} bytes"
            )));
        }
        Ok(())
    }

    /// Microphone `key` follows the microphone app's settings again.
    pub fn remove(&mut self, key: &str) {
        self.0.remove(key);
    }
}

/// The words of the microphone app's `set` for the chain, each a field of
/// [`ChainView`]: the noise filter, on or off.
pub const DENOISER: &str = "denoiser";
/// The noise model, `dfn3`, `dpdfnet`, `voice-isolator` or
/// `voice-isolator-vulkan`.
pub const MODEL: &str = "model";
/// Only my voice, on or off: VoxLock keeps the person's recorded voice and
/// removes other voices, after the noise filter or alone while it is off.
pub const ONLY_MY_VOICE: &str = "only-my-voice";
/// Whether the Voice Isolator rests while no one speaks, on or off.
pub const PAUSE_IN_SILENCE: &str = "pause-in-silence";
/// The noise filter's intensity, 0 to 100.
pub const INTENSITY: &str = "mic-intensity";
/// The compressor, on or off.
pub const COMPRESSOR: &str = "compressor";
/// The compressor's intensity, 0 to 100.
pub const COMPRESSOR_INTENSITY: &str = "compressor-intensity";
/// The equalizer, on or off.
pub const EQUALIZER: &str = "mic-equalizer";
/// The equalizer's preset, by a name of the engine's `eq_preset_ids`;
/// `custom` plays the points the person shaped (see [`EQUALIZER_CUSTOM`]).
pub const EQUALIZER_PRESET: &str = "mic-eq-preset";
/// The equalizer's twelve points as [`points_text`] writes them; setting
/// them makes them the person's own curve.
pub const EQUALIZER_POINTS: &str = "mic-eq-points";
/// The points the person last shaped, kept while a preset plays; shown,
/// never set.
pub const EQUALIZER_CUSTOM: &str = "mic-eq-custom";
/// Whether the equalizer's preamp takes back the loudness its points add
/// (see [`big_eq::loudness_added_db`]), on or off.
pub const EQUALIZER_AUTO_VOLUME: &str = "mic-eq-auto-volume";
/// Whether the microphone plays the curve learned from the voice on it while
/// [`EQUALIZER`] is off, on or off.
pub const EQUALIZER_AUTOMATIC: &str = "mic-eq-automatic";
/// The points learned that play in place of the equalizer's; shown, never
/// set.
pub const EQUALIZER_LEARNED: &str = "mic-eq-learned";

/// The microphone app's master switch, on or off: off, no microphone
/// plays a filter, its own chain's included, and echo cancellation stops.
pub const SWITCH: &str = "mic";
/// Echo cancellation's mode, one of [`ECHO_MODES`].
pub const ECHO: &str = "echo";
/// The modes of [`ECHO`]: automatic, always and off.
pub const ECHO_MODES: [&str; 3] = ["auto", "on", "off"];
/// How readily the voice gate of a chain hears a voice, from 1, which keeps
/// quiet voices, to [`VOICE_SENSITIVITY_MAX`], which mutes more noise.
pub const VOICE_SENSITIVITY: &str = "voice-sensitivity";
/// The strictest [`VOICE_SENSITIVITY`].
pub const VOICE_SENSITIVITY_MAX: u8 = 5;
/// DFN3's voice SNR gate in dB, or `auto`.
pub const DFN3_SNR_GATE: &str = "dfn-snr-gate";
/// DFN3's spectral post-filter, its beta from 0 (off) to 1.
pub const DFN3_POST_FILTER: &str = "dfn-post-filter";
/// How long DFN3 stays mute after it starts, in ms.
pub const DFN3_STARTUP_MUTE: &str = "dfn-startup-mute";
/// The DFN3 tunings only the command line sets, each at its recommended
/// value.
pub const DFN3_RECOMMENDED: [(&str, &str); 3] = [
    (DFN3_SNR_GATE, "auto"),
    (DFN3_POST_FILTER, "0"),
    (DFN3_STARTUP_MUTE, "1000"),
];

/// The most a point boosts or cuts, in dB.
pub const EQUALIZER_LIMIT_DB: f64 = 20.0;

/// Where the limiter at the end of a microphone's chain holds the peaks, in
/// dBFS: one decibel under full scale, so the int16 conversion of most
/// recorders never clips on rounding.
pub const LIMIT_CEILING_DB: f64 = -1.0;

/// One point of the voice equalizer: the level of its curve at a frequency,
/// and how wide the curve turns there (see [`voice_bands`]).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct EqPoint {
    /// Its center in Hz.
    pub freq: f64,
    /// Its width, as the cookbook's Q.
    pub q: f64,
    /// Its gain in dB.
    pub gain: f64,
}

impl EqPoint {
    /// `self` within the ranges a point takes; `None` for a value not
    /// finite.
    #[must_use]
    pub fn valid(self) -> Option<Self> {
        let finite = [self.freq, self.q, self.gain].iter().all(|v| v.is_finite());
        let (freq, q) = (big_eq::POINT_FREQ_HZ, big_eq::POINT_Q);
        finite.then(|| Self {
            freq: self.freq.clamp(freq.min, freq.max),
            q: self.q.clamp(q.min, q.max),
            gain: self.gain.clamp(-EQUALIZER_LIMIT_DB, EQUALIZER_LIMIT_DB),
        })
    }
}

/// The voice equalizer's points as they start, each at 0 dB (see
/// [`big_eq::VOICE_POINTS`]), with the frequencies and widths as written
/// there rather than their nearest `f32`.
#[must_use]
pub fn voice_points() -> Vec<EqPoint> {
    let written = |value: f32| (f64::from(value) * 1000.0).round() / 1000.0;
    big_eq::VOICE_POINTS
        .iter()
        .map(|point| EqPoint {
            freq: written(point.freq_hz),
            q: written(point.q),
            gain: 0.0,
        })
        .collect()
}

/// `points` as BigEq's points, each of the kind its place in
/// [`big_eq::VOICE_POINTS`] gives it; `None` when they are not twelve.
#[must_use]
pub fn voice_bands(points: &[EqPoint]) -> Option<[big_eq::parametric::Band; big_eq::POINTS]> {
    let points: &[EqPoint; big_eq::POINTS] = points.try_into().ok()?;
    Some(std::array::from_fn(|index| big_eq::parametric::Band {
        kind: big_eq::VOICE_POINTS[index].kind,
        freq_hz: points[index].freq as f32,
        q: points[index].q as f32,
        gain_db: points[index].gain as f32,
    }))
}

/// `points` as [`EQUALIZER_POINTS`] takes them: `freq/q/gain` for each,
/// separated by commas.
#[must_use]
pub fn points_text(points: &[EqPoint]) -> String {
    points
        .iter()
        .map(|point| format!("{}/{}/{}", point.freq, point.q, point.gain))
        .collect::<Vec<_>>()
        .join(",")
}

/// The points [`points_text`] wrote, each within its ranges.
///
/// # Errors
///
/// For a text that is not twelve points of three numbers.
pub fn parse_points(text: &str) -> Result<Vec<EqPoint>, String> {
    let points: Vec<EqPoint> = text
        .split(',')
        .map(|point| {
            let numbers: Vec<f64> = point
                .split('/')
                .map(|number| number.trim().parse::<f64>())
                .collect::<Result<_, _>>()
                .map_err(|_| format!("`{point}` is not three numbers"))?;
            let [freq, q, gain] = numbers[..] else {
                return Err(format!("`{point}` is not frequency/width/gain"));
            };
            EqPoint { freq, q, gain }
                .valid()
                .ok_or_else(|| format!("`{point}` is not finite"))
        })
        .collect::<Result<_, _>>()?;
    if points.len() != big_eq::POINTS {
        return Err(format!("expected {} points", big_eq::POINTS));
    }
    Ok(points)
}

/// One microphone's chain as the microphone app shows it, each field
/// named by the word of its `set` and holding the value it takes.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct ChainView {
    /// The microphone has its own chain; `false` while it follows the app's.
    pub own: bool,
    /// [`DENOISER`].
    pub denoiser: bool,
    /// [`MODEL`].
    pub model: String,
    /// [`INTENSITY`].
    pub mic_intensity: u8,
    /// [`ONLY_MY_VOICE`].
    pub only_my_voice: bool,
    /// [`VOICE_SENSITIVITY`].
    pub voice_sensitivity: u8,
    /// [`PAUSE_IN_SILENCE`].
    pub pause_in_silence: bool,
    /// [`COMPRESSOR`].
    pub compressor: bool,
    /// [`COMPRESSOR_INTENSITY`].
    pub compressor_intensity: u8,
    /// [`EQUALIZER`].
    pub mic_equalizer: bool,
    /// [`EQUALIZER_PRESET`]; `custom` for points the person shaped.
    pub mic_eq_preset: String,
    /// [`EQUALIZER_POINTS`], from the lowest.
    pub mic_eq_points: Vec<EqPoint>,
    /// [`EQUALIZER_CUSTOM`]; empty until the person shapes a curve.
    pub mic_eq_custom: Vec<EqPoint>,
    /// [`EQUALIZER_AUTO_VOLUME`].
    pub mic_eq_auto_volume: bool,
    /// [`EQUALIZER_AUTOMATIC`].
    pub mic_eq_automatic: bool,
    /// [`EQUALIZER_LEARNED`]; empty while none plays.
    pub mic_eq_learned: Vec<EqPoint>,
}

/// The microphone app's settings every microphone without a chain of its
/// own follows, as its command line's `show` prints them.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct SharedView {
    /// [`SWITCH`].
    pub mic: bool,
    /// [`ECHO`].
    pub echo: String,
    /// The limiter holds every chain's peaks at [`LIMIT_CEILING_DB`]; off
    /// when the settings leave the gain unrestricted.
    pub limiter: bool,
    /// DFN3 is the model chosen and a tuning of [`DFN3_RECOMMENDED`] holds
    /// another value.
    pub dfn3_tuned: bool,
    /// The app's chain, `own` false.
    pub chain: ChainView,
}

/// Whose chain a change makes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Owner {
    /// The microphone app's, which every microphone without its own
    /// follows.
    Every,
    /// One microphone's own, by its key.
    Microphone(String),
}

impl Owner {
    /// The `bigsound-devices` entry the chain plays from.
    pub fn entry_key(&self) -> String {
        match self {
            Owner::Every => EVERY_MICROPHONE.to_owned(),
            Owner::Microphone(key) => microphone_key(key),
        }
    }
}

/// The command word of the microphone app's command line for a
/// microphone's chain.
const COMMAND: &str = "microphone";

/// How long showing or rendering may take: it reads two files.
const READ_TIMEOUT: Duration = Duration::from_secs(5);

/// How long a change may take: it waits for the files' lock and publishes.
const CHANGE_TIMEOUT: Duration = Duration::from_secs(15);

/// What keeps Only my voice from turning on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unready {
    /// VoxLock's package is not installed.
    NotInstalled,
    /// This CPU is not known to run VoxLock in real time.
    NotRealtime,
    /// No voice is recorded.
    NoVoice,
}

impl Unready {
    const ALL: [Self; 3] = [Self::NotInstalled, Self::NotRealtime, Self::NoVoice];

    /// The cause, as the microphone app's command line names it.
    #[must_use]
    pub fn cause(self) -> &'static str {
        match self {
            Self::NotInstalled => "voxlock-not-installed",
            Self::NotRealtime => "voxlock-not-realtime",
            Self::NoVoice => "voxlock-no-voice",
        }
    }

    /// The exit status of the microphone app's command line for it.
    #[must_use]
    pub fn exit_code(self) -> u8 {
        match self {
            Self::NotInstalled => 10,
            Self::NotRealtime => 11,
            Self::NoVoice => 12,
        }
    }
}

/// The exit status of the microphone app's command line when another
/// program holds the lock of the settings it would change: nothing changed.
pub const EXIT_BUSY: u8 = 15;

/// Its exit status when it saved the settings but could not publish them:
/// the microphones do not follow them yet.
pub const EXIT_UNPUBLISHED: u8 = 16;

/// Its exit status when a settings file is damaged: no retry mends it, so its
/// reconcile unit lists it in `RestartPreventExitStatus=`.
pub const EXIT_DAMAGED: u8 = 17;

/// Its exit status when another program records the voice.
pub const EXIT_VOICE_RECORDING: u8 = 18;

/// The error behind exit status `status` of the microphone app's command
/// line, which printed `said` for `command`.
fn exit_error(status: Option<i32>, command: &str, said: &str) -> Error {
    let whole = || format!("{command}: {said}");
    let code = status.and_then(|status| u8::try_from(status).ok());
    if let Some(unready) = Unready::ALL
        .into_iter()
        .find(|unready| Some(unready.exit_code()) == code)
    {
        return Error::OnlyMyVoice(unready);
    }
    match code {
        Some(EXIT_BUSY) => Error::Busy {
            path: None,
            waited: crate::state_files::LOCK_WAIT,
        },
        Some(EXIT_UNPUBLISHED) => Error::Unpublished(whole()),
        Some(EXIT_DAMAGED) => Error::damaged(said).unwrap_or_else(|| Error::Microphone(whole())),
        Some(EXIT_VOICE_RECORDING) => Error::VoiceRecording,
        _ => Error::Microphone(whole()),
    }
}

/// What the microphone app's command line prints for `args`.
///
/// # Errors
///
/// The variant of the exit status, [`Error::Microphone`] for one without.
pub(crate) fn run(args: &[&str], timeout: Duration) -> Result<Vec<u8>, Error> {
    tool::output(tool::beside(tool::MICROPHONE_CLI)?, args, timeout).map_err(|e| {
        let status = match e {
            tool::ToolError::Exit { status, .. } => status,
            _ => None,
        };
        let command = format!("{} {}", tool::MICROPHONE_CLI, args.join(" "));
        exit_error(status, &command, &e.to_string())
    })
}

/// Publish the microphone app's saved settings again, after a change it
/// saved but could not publish ([`Error::Unpublished`]).
///
/// # Errors
///
/// [`Error::Busy`] while another program holds the microphone app's
/// settings, [`Error::Unpublished`] when it still cannot publish them, and
/// the other errors of its command line.
pub fn publish_again() -> Result<(), Error> {
    run(&["apply"], CHANGE_TIMEOUT).map(drop)
}

/// `verb` on `owner`'s chain, then each `(word, value)` of `sets` in
/// order, as arguments: the app's own words for its chain, `microphone`
/// and the key for a microphone's.
fn arguments<'a>(
    owner: &'a Owner,
    verb: &'a str,
    sets: &'a [(&'static str, String)],
) -> Vec<&'a str> {
    let mut args = match owner {
        Owner::Every => vec![verb],
        Owner::Microphone(key) => vec![COMMAND, verb, key.as_str()],
    };
    for (word, value) in sets {
        args.push(word);
        args.push(value);
    }
    args
}

/// The chain each of `keys` plays, its own or the app's.
///
/// # Errors
///
/// [`Error::Damaged`] for a settings file that cannot be parsed, and
/// [`Error::Microphone`] when the command line fails or prints what is no
/// such answer.
pub fn show(keys: &[String]) -> Result<BTreeMap<String, ChainView>, Error> {
    if keys.is_empty() {
        return Ok(BTreeMap::new());
    }
    let mut args = vec![COMMAND, "show"];
    args.extend(keys.iter().map(String::as_str));
    let printed = run(&args, READ_TIMEOUT)?;
    serde_json::from_slice(&printed)
        .map_err(|e| Error::Microphone(format!("{} {COMMAND} show: {e}", tool::MICROPHONE_CLI)))
}

/// The microphone app's settings every microphone without its own chain
/// follows.
///
/// # Errors
///
/// [`Error::Damaged`] for a settings file that cannot be parsed, and
/// [`Error::Microphone`] when the command line fails or prints what is no
/// such answer.
pub fn show_shared() -> Result<SharedView, Error> {
    let printed = run(&["show"], READ_TIMEOUT)?;
    serde_json::from_slice(&printed)
        .map_err(|e| Error::Microphone(format!("{} show: {e}", tool::MICROPHONE_CLI)))
}

/// The entry `owner`'s chain would play from (see [`Owner::entry_key`])
/// with `sets` made on it, as JSON text: what a slider being dragged
/// publishes before the files change.
///
/// # Errors
///
/// Those of [`show`], and [`Error::Microphone`] when the command line refuses
/// a word or value.
pub fn render(owner: &Owner, sets: &[(&'static str, String)]) -> Result<String, Error> {
    let printed = run(&arguments(owner, "render", sets), READ_TIMEOUT)?;
    Ok(String::from_utf8_lossy(&printed).trim().to_owned())
}

/// Make `sets` on `owner`'s chain under the files' lock, and publish the
/// mirror. A microphone's chain becomes its own if it was not.
///
/// # Errors
///
/// Those of [`publish_again`], and [`Error::OnlyMyVoice`] when it cannot be
/// turned on: nothing changed but with [`Error::Unpublished`].
pub fn set(owner: &Owner, sets: &[(&'static str, String)]) -> Result<(), Error> {
    run(&arguments(owner, "set", sets), CHANGE_TIMEOUT).map(drop)
}

/// Microphone `key` follows the microphone app's settings again.
///
/// # Errors
///
/// As [`set`].
pub fn reset(key: &str) -> Result<(), Error> {
    run(&[COMMAND, "reset", key], CHANGE_TIMEOUT).map(drop)
}

/// The microphone app's settings back to a first start's, published; its
/// calibrations and scenarios stay.
///
/// # Errors
///
/// As [`publish_again`].
pub fn reset_preferences() -> Result<(), Error> {
    run(&["defaults"], CHANGE_TIMEOUT).map(drop)
}

/// How long `voice-print show` may take: its first call after the plugin
/// is installed or updated measures the CPU for a few seconds.
const VOICE_PRINT_TIMEOUT: Duration = Duration::from_secs(30);

/// Whether [`ONLY_MY_VOICE`] can be turned on here, as `voice-print show`
/// tells it.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
pub struct VoicePrint {
    /// The plugin's package is installed.
    #[serde(default)]
    pub installed: bool,
    /// This CPU runs the plugin in real time; `None` without the plugin.
    #[serde(default)]
    pub realtime: Option<bool>,
    /// A voice is recorded.
    #[serde(default)]
    pub voice: bool,
    /// Why the CPU could not be measured.
    #[serde(default)]
    pub error: Option<String>,
}

/// Whether [`ONLY_MY_VOICE`] can be turned on here. It blocks for seconds
/// the first time after the plugin changes.
///
/// # Errors
///
/// [`Error::Microphone`] when the command line fails or prints no such answer.
pub fn voice_print() -> Result<VoicePrint, Error> {
    let printed = run(&["voice-print", "show"], VOICE_PRINT_TIMEOUT)?;
    serde_json::from_slice(&printed)
        .map_err(|e| Error::Microphone(format!("{} voice-print show: {e}", tool::MICROPHONE_CLI)))
}

/// The Voice Isolator's own program, of the optional voice-isolator-native.
const VOICE_ISOLATOR: &str = "/usr/bin/voice-isolator-enhance";

/// Whether the Voice Isolator runs on a graphics card here. It opens the
/// card's driver, which can take a second.
///
/// # Errors
///
/// [`Error::Failed`] with the reason it does not, or when its program is not
/// installed or predates the question.
pub fn voice_isolator_gpu() -> Result<(), Error> {
    tool::output(VOICE_ISOLATOR, &["--vulkan-device"], CHANGE_TIMEOUT)
        .map(drop)
        .map_err(|e| Error::Failed(e.to_string()))
}

/// Forget the recorded voice; every chain turns [`ONLY_MY_VOICE`] off
/// first.
///
/// # Errors
///
/// Those of [`publish_again`], and [`Error::VoiceRecording`] while another
/// program records one.
pub fn forget_voice() -> Result<(), Error> {
    run(&["voice-print", "delete"], CHANGE_TIMEOUT).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Each exit status the command line documents, with an error line as it
    /// prints one.
    #[test]
    fn exit_statuses_told_apart() {
        let error = |status, said: &str| exit_error(Some(status), "cli set", said);
        for (status, unready) in [
            (10, Unready::NotInstalled),
            (11, Unready::NotRealtime),
            (12, Unready::NoVoice),
        ] {
            assert_eq!(error(status, "error: x"), Error::OnlyMyVoice(unready));
        }
        assert!(matches!(
            error(15, "error: x"),
            Error::Busy { path: None, .. }
        ));
        assert_eq!(
            error(16, "error: x"),
            Error::Unpublished("cli set: error: x".into())
        );
        assert_eq!(error(18, "error: x"), Error::VoiceRecording);
        for status in [Some(1), Some(2), None] {
            assert_eq!(
                exit_error(status, "cli set", "error: x"),
                Error::Microphone("cli set: error: x".into())
            );
        }
        let damaged = Error::Damaged {
            path: "/home/ana/my files/settings.json".into(),
            why: "expected a map (or a list) at line 1".into(),
        };
        for before in [
            "error: ",
            "bigsound: ignoring /x: y error: microphone mic: ",
        ] {
            assert_eq!(error(17, &format!("{before}{damaged}")), damaged);
        }
        assert_eq!(
            error(17, "error: x"),
            Error::Microphone("cli set: error: x".into())
        );
    }

    fn chain(value: serde_json::Value) -> Chain {
        value.as_object().unwrap().clone()
    }

    #[test]
    fn chains_round_trip() {
        let mut chains = MicrophoneChains::default();
        chains
            .set(
                "alsa_input.usb::analog-input-mic",
                chain(json!({ "compressor": { "enabled": true } })),
            )
            .unwrap();
        chains.set("alsa_input.pci", chain(json!({}))).unwrap();
        let bytes = chains.to_json();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()["version"],
            VERSION
        );
        assert_eq!(MicrophoneChains::parse(&bytes).unwrap(), chains);
        chains.remove("alsa_input.pci");
        assert_eq!(chains.iter().count(), 1);
        let empty = MicrophoneChains::default();
        assert_eq!(MicrophoneChains::parse(&empty.to_json()).unwrap(), empty);
    }

    /// Guards: persisted data: a chain written before its sensitivity was its
    /// own keeps none, so it follows the app's as it did; one written since
    /// keeps its own.
    #[test]
    fn version_one_chains_drop_sensitivity() {
        let file = |version: u32| {
            json!({ "version": version, "microphones": { "mic": {
                "noise_reduction": { "voice_sensitivity": 5, "enabled": true } } } })
            .to_string()
        };
        let read = |version| {
            MicrophoneChains::parse(file(version).as_bytes())
                .unwrap()
                .get("mic")
                .unwrap()["noise_reduction"]
                .clone()
        };
        assert_eq!(read(1), json!({ "enabled": true }));
        assert_eq!(read(2), json!({ "voice_sensitivity": 5, "enabled": true }));
    }

    /// What no writer of this build leaves is refused whole, never read in
    /// part.
    #[test]
    fn chains_refuse_invalid_files() {
        let long = format!(r#"{{"microphones":{{"{}":{{}}}}}}"#, "x".repeat(257));
        let many = {
            let microphones: serde_json::Map<String, serde_json::Value> = (0..=LIMIT)
                .map(|n| (format!("mic{n}"), json!({})))
                .collect();
            json!({ "microphones": microphones }).to_string()
        };
        let rows: [(&str, &[u8]); 7] = [
            ("empty", b""),
            ("not JSON", b"{broken"),
            ("not an object", b"[1, 2]"),
            ("a chain that is no object", br#"{"microphones":{"mic":3}}"#),
            ("an empty key", br#"{"microphones":{"":{}}}"#),
            ("a key past 256 bytes", long.as_bytes()),
            ("more microphones than kept", many.as_bytes()),
        ];
        for (case, bytes) in rows {
            assert!(MicrophoneChains::parse(bytes).is_err(), "{case}");
        }
        assert_eq!(
            MicrophoneChains::parse(b"{}").unwrap(),
            MicrophoneChains::default()
        );
    }

    #[test]
    fn set_refuses_bad_key_past_limit() {
        let mut chains = MicrophoneChains::default();
        assert!(matches!(
            chains.set("a\nb", Chain::new()),
            Err(Error::Refused(_))
        ));
        for n in 0..LIMIT {
            chains.set(&format!("mic{n}"), Chain::new()).unwrap();
        }
        assert!(matches!(
            chains.set("one more", Chain::new()),
            Err(Error::LimitsExceeded(_))
        ));
        chains
            .set("mic0", chain(json!({ "compressor": {} })))
            .unwrap();
    }

    /// The view's fields are the words of the command line's `set`.
    #[test]
    fn view_takes_set_words() {
        let view = serde_json::to_value(ChainView::default()).unwrap();
        for word in [
            DENOISER,
            MODEL,
            INTENSITY,
            ONLY_MY_VOICE,
            PAUSE_IN_SILENCE,
            COMPRESSOR,
            COMPRESSOR_INTENSITY,
            EQUALIZER,
            EQUALIZER_PRESET,
            EQUALIZER_POINTS,
            EQUALIZER_CUSTOM,
            EQUALIZER_AUTO_VOLUME,
            EQUALIZER_AUTOMATIC,
            EQUALIZER_LEARNED,
        ] {
            assert!(view.get(word).is_some(), "{word}");
        }
    }

    /// Points written by [`points_text`] read back as they were; a text of
    /// another count, shape or a value not finite is refused, and a value
    /// out of range is held within it.
    #[test]
    fn points_round_trip_and_refuse() {
        let mut points = voice_points();
        points[3].gain = -12.5;
        points[7] = EqPoint {
            freq: 3150.0,
            q: 2.5,
            gain: 6.0,
        };
        assert_eq!(parse_points(&points_text(&points)), Ok(points.clone()));
        let text = points_text(&points);
        for bad in [
            "",
            "1/2/3",
            &text.replacen("/-12.5", "/x", 1),
            &text.replacen("/-12.5", "", 1),
            &text.replacen("/-12.5", "/NaN", 1),
            &format!("{text},100/1/0"),
        ] {
            assert!(parse_points(bad).is_err(), "{bad}");
        }
        let loud = text.replacen("/-12.5", "/90", 1);
        assert_eq!(parse_points(&loud).unwrap()[3].gain, EQUALIZER_LIMIT_DB);
    }

    /// A chain that would make the file larger than its reader takes is
    /// refused, and the earlier chain stays.
    #[test]
    fn oversized_chain_refused() {
        let mut chains = MicrophoneChains::default();
        let small: Chain = serde_json::from_str(r#"{"denoiser": true}"#).unwrap();
        chains.set("mic", small.clone()).unwrap();
        let mut large = Chain::new();
        large.insert("x".into(), "y".repeat(FILE_LIMIT).into());
        assert!(matches!(
            chains.set("mic", large),
            Err(Error::LimitsExceeded(_))
        ));
        assert_eq!(chains.get("mic"), Some(&small));
    }
}
