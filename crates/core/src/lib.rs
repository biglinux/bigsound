//! BigSound's state and its rules: what the window and the command line share.
//!
//! The person's choices are files (see [`state_files`]). [`change`] holds every
//! change to them, each made under one lock, and publishes what the devices
//! take in the `bigsound-devices` metadata, which `processing.lua` reads (see
//! [`metadata`]). [`state`] is what a program shows, from the files, what
//! `processing.lua` tells and the node of the device in use.
//!
//! Only [`sound`] talks to PipeWire, through `bigsound-audio`, and nothing here
//! talks to D-Bus or GTK. Programs start only through [`tool`], bounded in time
//! and output, and as the confined child that builds a head model (see
//! [`heads`]). `bigsound-audio`, the graph crate other programs link, never
//! depends on this one.
#![warn(missing_docs)]

/// The version BigSound tells people: the package's, which its recipe gives
/// the build in `BIGSOUND_VERSION`, else the workspace's.
pub const VERSION: &str = match option_env!("BIGSOUND_VERSION") {
    Some(package) => package,
    None => env!("CARGO_PKG_VERSION"),
};

pub mod adjustments;
pub mod assistant;
pub mod catalog;
pub mod change;
mod confine;
pub mod controls;
pub mod correction;
pub mod device_rules;
pub mod equalizer_apo;
pub mod faults;
pub mod head_model;
pub mod heads;
mod hrir;
pub mod metadata;
pub mod microphone_chains;
pub mod microphone_leveling;
pub mod presets;
pub mod profiles;
pub mod redact;
mod sofa;
pub mod sound;
pub mod state;
pub mod state_files;
pub mod tool;
pub mod voice;

/// What is wrong with a file a person imports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileFault {
    /// It is damaged, or of another kind.
    Foreign,
    /// A newer BigSound wrote it.
    Newer,
    /// It is larger than any file of its kind.
    TooLarge,
    /// This line of it, from 1, holds what BigSound does not play.
    Line(usize),
}

/// Why a change to BigSound's state, or a file read for one, did not
/// happen. The refusals a person can do something about have a variant of
/// their own, which the window says in its own words.
#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    /// What was asked for, or the file it names, is not acceptable.
    Refused(String),
    /// The file a person imports has `fault`; `said` tells it whole.
    File {
        /// What is wrong with it.
        fault: FileFault,
        /// The refusal, in English.
        said: String,
    },
    /// The file a person imports could not be opened.
    Unopened {
        /// The file.
        path: std::path::PathBuf,
        /// What the system said.
        why: String,
    },
    /// The state file at `path` cannot be parsed: nothing changed, as the
    /// default in its place would be saved over it.
    Damaged {
        /// The file.
        path: std::path::PathBuf,
        /// What the parser said.
        why: String,
    },
    /// Reading, writing or building failed.
    Failed(String),
    /// As many as are kept are there already.
    LimitsExceeded(String),
    /// The change needs the device in use, and the system output is no
    /// sound card or Bluetooth device.
    NoDevice,
    /// WirePlumber does not run BigSound's configuration: no metadata of
    /// BigSound's to read or publish into.
    NotLoaded,
    /// The file at `path` is in `version` of its format, past `newest`,
    /// the last this build knows: it is not changed.
    Newer {
        /// The file.
        path: std::path::PathBuf,
        /// Its version.
        version: u32,
        /// The newest version this build reads.
        newest: u32,
    },
    /// Another program held the lock at `path` for `waited`: nothing
    /// changed.
    Busy {
        /// The lock file; `None` when the microphone app's command line
        /// waited for it.
        path: Option<std::path::PathBuf>,
        /// How long the change waited for it.
        waited: std::time::Duration,
    },
    /// The microphone app saved its settings, but publishing them failed,
    /// so the microphones do not follow them yet: why, in its words.
    Unpublished(String),
    /// Only my voice cannot be turned on: what it lacks.
    OnlyMyVoice(microphone_chains::Unready),
    /// Another program records the voice of Only my voice.
    VoiceRecording,
    /// The microphone app's command line failed for a cause with no variant:
    /// the command and what it said.
    Microphone(String),
}

/// What [`Error::Damaged`] says around the parser's words. The microphone
/// app's command line prints it, and [`Error::damaged`] reads it back.
const DAMAGED: [&str; 2] = [
    " cannot be read (",
    "), so nothing was changed: fix the file or move it away",
];

impl Error {
    /// The damaged file `said`, an error line of the microphone app's command
    /// line, names by its absolute path; `None` when it names none.
    pub(crate) fn damaged(said: &str) -> Option<Error> {
        let (before, why) = said.strip_suffix(DAMAGED[1])?.split_once(DAMAGED[0])?;
        let line = before
            .rsplit_once("error: ")
            .map_or(before, |(_, line)| line);
        Some(Error::Damaged {
            path: line[line.find('/')?..].into(),
            why: why.to_owned(),
        })
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Refused(why)
            | Error::Failed(why)
            | Error::File { said: why, .. }
            | Error::LimitsExceeded(why)
            | Error::Unpublished(why)
            | Error::Microphone(why) => f.write_str(why),
            Error::Unopened { path, why } => write!(f, "opening {}: {why}", path.display()),
            Error::Damaged { path, why } => {
                write!(f, "{}{}{why}{}", path.display(), DAMAGED[0], DAMAGED[1])
            }
            Error::OnlyMyVoice(unready) => f.write_str(unready.cause()),
            Error::VoiceRecording => f.write_str("another voice recording is running"),
            Error::NoDevice => f.write_str(
                "no sound card or Bluetooth device is in use: the system output is something else",
            ),
            Error::NotLoaded => f.write_str(
                "WirePlumber is not running BigSound's configuration, so nothing changed; start \
                 it or run systemctl --user restart wireplumber.service",
            ),
            Error::Newer {
                path,
                version,
                newest,
            } => write!(
                f,
                "{} is in version {version} of its format, from a newer BigSound, which this one \
                 (up to version {newest}) does not change",
                path.display()
            ),
            Error::Busy {
                path: Some(path),
                waited,
            } => write!(
                f,
                "another program has been changing BigSound's settings for {} s ({} is locked); \
                 try again",
                waited.as_secs(),
                path.display()
            ),
            Error::Busy { path: None, waited } => write!(
                f,
                "another program has been changing BigSound's settings for {} s; try again",
                waited.as_secs()
            ),
        }
    }
}

impl std::error::Error for Error {}
