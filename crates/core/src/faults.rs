//! The plugins' fault files (see `ladspa-wrapper`): a failed instance keeps
//! one in `$XDG_RUNTIME_DIR/bigsound/faults` until its graph reloads.
//!
//! A fault also marks its plugin in the `bigsound-devices` mirror, by
//! [`mark`], until the person resets it ([`reset`]):
//! `processing.lua` loads no graph holding a marked plugin, and marks one
//! itself when a microphone's graph holding it ended two starts in a row
//! before running cleanly, as a crash leaves no file.

use crate::Error;
use crate::metadata::Entries;
use crate::sound::Sound;
use crate::state_files::read_regular_file;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// The mirror key that marks a plugin as failed, the plugin's label after
/// it: `fault.deep_filter_net3_rs_mono`.
pub const MARK_PREFIX: &str = "fault.";

/// What a mark holds.
const MARKED: &str = "1";

/// The writes that mark each of plugin `labels` that `written`, the
/// mirror's entries, does not mark yet.
fn mark_writes(written: &Entries, labels: &[String]) -> Vec<(String, Option<String>)> {
    let mut writes: Vec<(String, Option<String>)> = Vec::new();
    for label in labels {
        let key = format!("{MARK_PREFIX}{label}");
        let due = written.get(&key).map(String::as_str) != Some(MARKED);
        if due && !writes.iter().any(|(written, _)| *written == key) {
            writes.push((key, Some(MARKED.to_owned())));
        }
    }
    writes
}

/// The writes that remove every mark `written`, the mirror's entries, holds.
fn reset_writes(written: &Entries) -> Vec<(String, Option<String>)> {
    written
        .keys()
        .filter(|key| key.starts_with(MARK_PREFIX))
        .map(|key| (key.clone(), None))
        .collect()
}

/// Whether `written`, the mirror's entries, marks a plugin.
pub fn marked(written: &Entries) -> bool {
    written.keys().any(|key| key.starts_with(MARK_PREFIX))
}

/// Mark each of plugin `labels` in the mirror, whatever the state of
/// BigSound's files: a damaged one keeps no failing plugin loaded.
///
/// # Errors
///
/// Those of [`Sound::change_device_entries`].
pub fn mark(sound: &mut Sound, labels: &[String]) -> Result<(), Error> {
    sound
        .change_device_entries(|written| mark_writes(written, labels))
        .map(drop)
}

/// Remove every fault mark from the mirror, whatever the state of
/// BigSound's files, so the graphs holding those plugins load again; a
/// plugin that fails again is marked again. `bigsound notify-faults`, told
/// of it, removes a mark it was making meanwhile and withdraws its
/// notification. The labels of the plugins reset, sorted.
///
/// # Errors
///
/// Those of [`Sound::change_device_entries`].
pub fn reset(sound: &mut Sound) -> Result<Vec<String>, Error> {
    let removed = sound.change_device_entries(|written| {
        // Before the marks go: a failed instance's file stands until its graph
        // reloads, and a notifier that wakes meanwhile would mark it again.
        // Only once the mirror answers, as the notifier gives the faults up.
        if let Some(dir) = dir() {
            tell_reset(&dir, SystemTime::now());
        }
        reset_writes(written)
    })?;
    Ok(removed
        .iter()
        .map(|(key, _)| key.trim_start_matches(MARK_PREFIX).to_owned())
        .collect())
}

/// [`reset`] without telling a notifier, for the notifier itself.
///
/// # Errors
///
/// Those of [`Sound::change_device_entries`].
pub fn remove_marks(sound: &mut Sound) -> Result<(), Error> {
    sound.change_device_entries(reset_writes).map(drop)
}

/// What the name of the file [`tell_reset`] makes starts with, before the
/// nanoseconds since the epoch.
const RESET_PREFIX: &str = "reset-";

/// Make and remove a file in the fault folder `dir` whose name tells a
/// running `bigsound notify-faults`, which watches it, that the faults
/// written until `at` are reset. Without the folder no notifier runs.
fn tell_reset(dir: &Path, at: SystemTime) {
    let nanos = at
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let file = dir.join(format!("{RESET_PREFIX}{nanos}"));
    let made = std::fs::write(&file, b"").and_then(|()| std::fs::remove_file(&file));
    if let Err(e) = made
        && e.kind() != std::io::ErrorKind::NotFound
    {
        crate::redact::warn(&format!("{}: {e}", file.display()));
    }
}

/// When [`reset`] was asked for, from the name of the file it makes in the
/// fault folder; `None` for any other file.
pub fn reset_time(name: &str) -> Option<SystemTime> {
    let nanos = name.strip_prefix(RESET_PREFIX)?.parse().ok()?;
    SystemTime::UNIX_EPOCH.checked_add(Duration::from_nanos(nanos))
}

/// Forget the starts `processing.lua` counted in its `bigsound-canary` state
/// before a restart the person asked for: stopping the sound service within
/// its grace period of a start is no crash, and two such stops would mark the
/// plugin failed.
///
/// # Errors
///
/// [`Error::Failed`] when the state exists and cannot be removed.
pub fn forget_unclean_starts() -> Result<(), Error> {
    let Some(state) = big_os_kit::settings::state_home_checked() else {
        return Ok(());
    };
    let canary = state.join("wireplumber/bigsound-canary");
    match std::fs::remove_file(&canary) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(Error::Failed(format!(
            "removing {}: {error}",
            canary.display()
        ))),
    }
}

/// One file per failed instance, `<pid>-<instance>`, holding the plugin
/// label.
pub fn dir() -> Option<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR").map(|dir| PathBuf::from(dir).join("bigsound/faults"))
}

/// Where the echo canceler's plugin leaves its notice that PipeWire's
/// echo-cancel module hands the reference late, one file per instance.
pub fn canceler_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR").map(|dir| PathBuf::from(dir).join("bigsound/canceler"))
}

/// Whether a notice of a canceler whose process still runs stands in `dir`;
/// the notices of processes that are gone are removed, as [`standing`]
/// removes fault files.
pub fn canceler_notice_stands(dir: &Path) -> bool {
    !sweep(dir).is_empty()
}

/// Remove the canceler's notices in `dir`.
pub fn take_canceler_notices(dir: &Path) {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        // No canceler left one yet.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
        Err(e) => {
            crate::redact::warn(&format!("reading {}: {e}", dir.display()));
            return;
        }
    };
    for entry in entries.take(1024).flatten() {
        match std::fs::remove_file(entry.path()) {
            // Its instance went meanwhile and took it.
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                crate::redact::warn(&format!("removing {}: {e}", entry.path().display()));
            }
            _ => {}
        }
    }
}

/// The labels of the failed plugin instances in `dir` whose process still
/// runs, sorted. The files of processes that are gone are removed, before
/// another process can take their id.
pub fn read(dir: &Path) -> Vec<String> {
    standing(dir).into_iter().map(|fault| fault.label).collect()
}

/// The fault file of one failed plugin instance whose process still runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fault {
    /// `<pid>-<instance>` in the fault folder.
    pub file: PathBuf,
    /// When the instance wrote it: an instance failing again under the same
    /// name writes a newer one.
    pub written: Option<SystemTime>,
    /// The plugin's LADSPA label, `unknown` when the file holds none.
    pub label: String,
}

/// As [`read`], with each fault's file, sorted by label.
pub fn standing(dir: &Path) -> Vec<Fault> {
    let mut faults = sweep(dir);
    faults.retain_mut(|fault| {
        if !fault.label.is_empty() {
            return true;
        }
        fault.label = "unknown".into();
        let age = fault.written.and_then(|written| written.elapsed().ok());
        age.is_none_or(|age| age >= BEING_WRITTEN)
    });
    faults.sort_by(|left, right| left.label.cmp(&right.label));
    faults
}

/// [`scan`], removing the files of processes that are gone.
fn sweep(dir: &Path) -> Vec<Fault> {
    let (faults, stale) = scan(dir);
    for file in stale {
        match std::fs::remove_file(&file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                crate::redact::warn(&format!("removing {}: {e}", file.display()));
            }
            _ => {}
        }
    }
    faults
}

/// The module plugin `label` names, as control names start with it
/// (`big_loud` is `bigloud`); a module names itself.
pub fn module(label: &str) -> String {
    label.replace('_', "")
}

/// The modules plugin `labels` name (see [`module`]), sorted, once each.
pub fn modules(labels: &[String]) -> Vec<String> {
    let mut modules: Vec<String> = labels.iter().map(|label| module(label)).collect();
    modules.sort();
    modules.dedup();
    modules
}

/// A part of the microphone's chain whose plugin writes fault files: not
/// one of the modules of an output's chain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// DFN3 or DPDFNet.
    NoiseFilter,
    /// VoxLock, which keeps the person's recorded voice.
    OnlyMyVoice,
    /// The look-ahead limiter of the microphone's chain.
    MicrophoneLimiter,
    /// GTCRN, which module-echo-cancel loads.
    EchoCanceler,
}

impl Part {
    /// The part plugin `name` is, by its label or by the module
    /// [`modules`] makes of it; `None` for any other plugin.
    pub fn of(name: &str) -> Option<Self> {
        match module(name).as_str() {
            "deepfilternet3rsmono"
            | "dpdfnetnative48hr"
            | "voiceisolatornative"
            | "voiceisolatorvulkan" => Some(Self::NoiseFilter),
            "voxlocknativeraw" => Some(Self::OnlyMyVoice),
            "biglinuxlookaheadlimitermono" => Some(Self::MicrophoneLimiter),
            "spaaecgtcrn" => Some(Self::EchoCanceler),
            _ => None,
        }
    }

    /// Its name in English, as the command line and the doctor print it.
    pub fn name(self) -> &'static str {
        match self {
            Self::NoiseFilter => "the noise filter",
            Self::OnlyMyVoice => "only my voice",
            Self::MicrophoneLimiter => "the microphone limiter",
            Self::EchoCanceler => "the echo canceler",
        }
    }
}

/// Plugin `label`, with the part of the microphone's chain it is.
fn named(label: &str) -> String {
    match Part::of(label) {
        Some(part) => format!("{label} ({})", part.name()),
        None => label.to_owned(),
    }
}

/// What `bigsound status` and the doctor say of the fault of plugin `label`.
pub fn describe(label: &str) -> String {
    format!(
        "fault: {} failed and passes its audio through unprocessed; \
         no graph loads it until `bigsound reset-faults`",
        named(label)
    )
}

/// What `bigsound status` and the doctor say of a device whose graph the
/// mark of plugin `label` keeps out.
pub fn describe_mark(label: &str) -> String {
    format!(
        "{} failed, so no graph holding it loads until `bigsound reset-faults`",
        named(label)
    )
}

/// How long a fault file may stay empty: a plugin makes it, then writes its
/// label, and a folder watch that another file woke can read it in between.
const BEING_WRITTEN: Duration = Duration::from_secs(1);

/// The faults of running processes, the label of an empty file empty, and
/// the files of processes that are gone or named by none, which would have
/// systemd start `bigsound notify-faults` again and again.
fn scan(dir: &Path) -> (Vec<Fault>, Vec<PathBuf>) {
    let (mut faults, mut stale) = (Vec::new(), Vec::new());
    let Ok(entries) = std::fs::read_dir(dir) else {
        return (faults, stale);
    };
    for entry in entries.take(1024).flatten() {
        let path = entry.path();
        let pid = entry
            .file_name()
            .to_str()
            .and_then(|name| name.split_once('-'))
            .and_then(|(pid, _)| pid.parse::<u32>().ok());
        match pid {
            Some(pid) if Path::new(&format!("/proc/{pid}")).exists() => {
                let gone = |e: &std::io::Error| e.kind() == std::io::ErrorKind::NotFound;
                let written = entry.metadata().and_then(|meta| meta.modified());
                let text = read_regular_file(&path, 64);
                // Removed since the folder was listed, even if made again
                // between the two: the folder watch tells of the new one.
                if written.as_ref().is_err_and(gone) || text.as_ref().is_err_and(gone) {
                    continue;
                }
                let label = text
                    .ok()
                    .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
                    .filter(|label| label.chars().all(|c| c.is_ascii_graphic()))
                    .unwrap_or_else(|| "unknown".into());
                faults.push(Fault {
                    file: path,
                    written: written.ok(),
                    label,
                });
            }
            _ => stale.push(path),
        }
    }
    (faults, stale)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canceler_notices_of_running_processes() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!canceler_notice_stands(&dir.path().join("missing")));
        take_canceler_notices(&dir.path().join("missing"));
        assert!(!canceler_notice_stands(dir.path()));
        let gone = dir.path().join(format!("{}-55aa", u32::MAX));
        std::fs::write(&gone, b"").unwrap();
        assert!(!canceler_notice_stands(dir.path()));
        assert!(!gone.exists());
        for name in ["55aa", "77bb"] {
            std::fs::write(
                dir.path().join(format!("{}-{name}", std::process::id())),
                b"",
            )
            .unwrap();
        }
        assert!(canceler_notice_stands(dir.path()));
        take_canceler_notices(dir.path());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn faults_of_running_processes_count() {
        let scratch = tempfile::tempdir().unwrap();
        let dir = scratch.path();
        let own = std::process::id();
        std::fs::write(dir.join(format!("{own}-55d0")), b"big_loud").unwrap();
        let nameless = std::fs::File::create(dir.join(format!("{own}-55e0"))).unwrap();
        nameless
            .set_modified(SystemTime::now() - 2 * BEING_WRITTEN)
            .unwrap();
        // One its plugin is still writing is told once it is whole.
        std::fs::write(dir.join(format!("{own}-55e8")), b"").unwrap();
        std::fs::write(dir.join(format!("{own}-55f0")), b"big_\x1b[2Jeq").unwrap();
        // Process ids stop below 2^22.
        std::fs::write(dir.join("4294967295-1"), b"big_eq").unwrap();
        std::fs::write(dir.join("notes"), b"big_bass").unwrap();
        assert_eq!(read(dir), ["big_loud", "unknown", "unknown"]);
        assert!(!dir.join("4294967295-1").exists(), "stale fault file kept");
        assert!(!dir.join("notes").exists(), "a file that is no fault kept");
        assert_eq!(read(dir), ["big_loud", "unknown", "unknown"]);
        let labels = ["big_loud", "unknown", "big_eq", "big_loud"].map(String::from);
        assert_eq!(modules(&labels), ["bigeq", "bigloud", "unknown"]);
    }

    #[test]
    fn fault_removed_during_scan_skipped() {
        let scratch = tempfile::tempdir().unwrap();
        let file = scratch.path().join(format!("{}-55d0", std::process::id()));
        let done = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                while !done.load(std::sync::atomic::Ordering::Relaxed) {
                    std::fs::write(&file, b"big_loud").unwrap();
                    std::fs::remove_file(&file).unwrap();
                }
            });
            let unknown = (0..5_000).find(|_| read(scratch.path()).contains(&"unknown".into()));
            done.store(true, std::sync::atomic::Ordering::Relaxed);
            assert_eq!(unknown, None);
        });
    }

    /// The labels the hardened plugins of speech-enhancement-native write.
    #[test]
    fn microphone_plugins_named() {
        assert_eq!(
            describe("spa_aec_gtcrn"),
            "fault: spa_aec_gtcrn (the echo canceler) failed and passes its audio through \
             unprocessed; no graph loads it until `bigsound reset-faults`"
        );
        assert_eq!(Part::of("dpdfnetnative48hr"), Some(Part::NoiseFilter));
        assert_eq!(Part::of("voice_isolator_native"), Some(Part::NoiseFilter));
        assert_eq!(Part::of("voice_isolator_vulkan"), Some(Part::NoiseFilter));
        assert_eq!(Part::of("voxlock_native_raw"), Some(Part::OnlyMyVoice));
        assert_eq!(
            Part::of("biglinux_lookahead_limiter_mono"),
            Some(Part::MicrophoneLimiter)
        );
        assert!(describe("big_loud").starts_with("fault: big_loud failed"));
        assert_eq!(Part::of("big_loud"), None);
    }

    #[test]
    fn marks_written_once_and_reset() {
        let written: Entries = [
            ("fault.big_loud", "1"),
            ("fault.deep_filter_net3_rs_mono", "0"),
            ("enabled", "true"),
        ]
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value.to_owned()))
        .collect();
        let labels = ["big_loud", "deep_filter_net3_rs_mono", "big_eq", "big_eq"].map(String::from);
        let mark = |key: &str| (key.to_owned(), Some("1".to_owned()));
        assert_eq!(
            mark_writes(&written, &labels),
            [mark("fault.deep_filter_net3_rs_mono"), mark("fault.big_eq")]
        );
        assert_eq!(
            reset_writes(&written),
            [
                ("fault.big_loud".to_owned(), None),
                ("fault.deep_filter_net3_rs_mono".to_owned(), None)
            ]
        );
    }
}
