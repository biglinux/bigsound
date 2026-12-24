//! What was learned of the person's voice on each microphone, kept between
//! captures in the state folder: its level here, its curve in
//! [`crate::voice_curve`]. Program state: a file or a microphone's entry that is
//! missing or does not parse only means it is learned again.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde::de::DeserializeOwned;

/// Levels closer than this are the same one: no write.
const SAME_LEVEL_DB: f64 = 0.5;
const MAX_FILE_BYTES: u64 = 256 * 1024;

const LEVELS: &str = "voice-levels.json";

/// The file `name` of this app's state folder.
fn file(name: &str) -> Option<PathBuf> {
    bigsound_core::microphone_leveling::learned_voice_dir().map(|dir| dir.join(name))
}

fn read<T: DeserializeOwned>(path: &Path) -> BTreeMap<String, T> {
    let kept: Result<BTreeMap<String, serde_json::Value>, String> =
        big_os_kit::file_io::read_bounded_if_exists(path, MAX_FILE_BYTES)
            .map_err(|error| error.to_string())
            .and_then(|text| {
                text.map_or_else(
                    || Ok(BTreeMap::new()),
                    |text| serde_json::from_slice(&text).map_err(|error| error.to_string()),
                )
            });
    let entries = kept.unwrap_or_else(|error| {
        log::warn!("level: {}: {error}; learning again", path.display());
        BTreeMap::new()
    });
    entries
        .into_iter()
        .filter_map(|(microphone, entry)| {
            serde_json::from_value(entry)
                .map_err(|error| {
                    log::warn!(
                        "level: {}: {microphone}: {error}; learning it again",
                        path.display()
                    );
                })
                .ok()
                .map(|entry| (microphone, entry))
        })
        .collect()
}

/// What the state file `name` keeps of each microphone, by its key.
pub(crate) fn kept<T: DeserializeOwned>(name: &str) -> BTreeMap<String, T> {
    file(name).map_or_else(BTreeMap::new, |path| read(&path))
}

/// Whether the state file `name` is not there; one that cannot be looked at is
/// not taken for gone.
pub(crate) fn gone(name: &str) -> bool {
    file(name).is_some_and(|path| matches!(path.try_exists(), Ok(false)))
}

/// Replace what the state file `name` keeps.
pub(crate) fn replace<T: Serialize>(name: &str, kept: &BTreeMap<String, T>) -> std::io::Result<()> {
    let path = file(name).ok_or_else(|| std::io::Error::other("there is no state folder"))?;
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    big_os_kit::storage::atomic_write_private(&path, &serde_json::to_vec(kept)?)
}

/// The voice's level at 100% volume, in dBFS, on the microphone whose key in
/// BigSound's script is `microphone`: its `node.name` and input port.
pub(super) fn recall(microphone: &str) -> Option<f64> {
    kept(LEVELS).get(microphone).copied()
}

/// Keep `level` for `microphone`.
pub(super) fn keep(microphone: &str, level: f64) {
    let mut levels = kept::<f64>(LEVELS);
    if levels
        .get(microphone)
        .is_some_and(|kept| (kept - level).abs() < SAME_LEVEL_DB)
    {
        return;
    }
    levels.insert(microphone.to_owned(), level);
    if let Err(error) = replace(LEVELS, &levels) {
        log::warn!("level: the voice's level was not kept: {error}");
    }
}

/// Forget the level kept for `microphone`: a calibration measured the voice
/// again.
pub(super) fn forget(microphone: &str) -> std::io::Result<()> {
    let mut levels = kept::<f64>(LEVELS);
    if levels.remove(microphone).is_none() {
        return Ok(());
    }
    replace(LEVELS, &levels)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Guards: persisted format: what [`keep`] writes reads back, and a
    /// damaged entry starts over alone, a damaged file whole.
    #[test]
    fn damaged_levels_learned_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("voice-levels.json");
        assert!(read::<f64>(&path).is_empty());
        std::fs::write(&path, br#"{"mic::front":-21.5}"#).unwrap();
        assert_eq!(read::<f64>(&path)["mic::front"], -21.5);
        std::fs::write(&path, br#"{"a":-20,"b":null,"c":-25}"#).unwrap();
        let levels = read::<f64>(&path);
        assert_eq!(levels, [("a".into(), -20.0), ("c".into(), -25.0)].into());
        std::fs::write(&path, br#"{"mic::front":"#).unwrap();
        assert!(read::<f64>(&path).is_empty());
    }
}
