//! The settings file's lock, and what a save keeps of the file it replaces.
//!
//! The lock lives beside settings.json, not on its replaceable inode. Hold
//! it across read, change, save and graph reconciliation. Only worker threads
//! may acquire it: contention is bounded and never blocks the GTK main loop.

use std::fs::{File, TryLockError};
use std::io;
use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::AppSettings;

/// The settings' lock, released when dropped.
pub struct SettingsLock {
    _file: File,
}

impl SettingsLock {
    /// Take the lock, waiting up to 5 s for another program to release it.
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::WouldBlock`] when it does not; else what opening the
    /// lock file failed with.
    pub fn acquire() -> io::Result<Self> {
        Self::at(
            &super::settings_file().with_extension("lock"),
            Duration::from_secs(5),
        )
    }

    pub(crate) fn at(path: &Path, timeout: Duration) -> io::Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let file = big_os_kit::file_io::open_lock_file(path)?;
        let started = Instant::now();
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(Self { _file: file }),
                Err(TryLockError::WouldBlock) if started.elapsed() < timeout => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(TryLockError::WouldBlock) => {
                    return Err(io::Error::new(
                        io::ErrorKind::WouldBlock,
                        "Another settings change is still being applied. Try again.",
                    ));
                }
                Err(TryLockError::Error(error)) => return Err(error),
            }
        }
    }
}

/// Keep unknown schema fields, including fields within calibrations. Only maps whose keys the known model owns may lose keys:
/// user-owned maps, and `output_filter`, which refuses unknown fields on load,
/// so a key it has stopped writing was retired by a migration.
const OWNED_MAPS: [&str; 2] = ["/mic_calibration/devices", "/output_filter"];

#[expect(
    clippy::disallowed_methods,
    reason = "kept: the settings file only this program writes"
)]
pub(super) fn serialized_preserving_unknown(
    settings: &AppSettings,
    path: &Path,
) -> io::Result<Vec<u8>> {
    let known = serde_json::to_value(settings).map_err(io::Error::other)?;
    // Through a link, as the loader reads; the write replaces the link itself.
    let mut stored = match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice::<Value>(&bytes)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            Value::Object(serde_json::Map::default())
        }
        Err(error) => return Err(error),
    };
    if !stored.is_object() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "settings must be a JSON object",
        ));
    }
    for path in OWNED_MAPS {
        if let (Some(stored_map), Some(known_map)) = (
            stored.pointer_mut(path).and_then(Value::as_object_mut),
            known.pointer(path).and_then(Value::as_object),
        ) {
            stored_map.retain(|key, _| known_map.contains_key(key));
        }
    }
    overlay(&mut stored, &known);
    let mut bytes = serde_json::to_vec_pretty(&stored).map_err(io::Error::other)?;
    bytes.push(b'\n');
    Ok(bytes)
}

fn overlay(stored: &mut Value, known: &Value) {
    if let (Some(stored), Some(known)) = (stored.as_object_mut(), known.as_object()) {
        for (key, value) in known {
            overlay(stored.entry(key).or_insert(Value::Null), value);
        }
    } else {
        *stored = known.clone();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deleted_calibration_stays_gone() {
        // The overlay preserves what a newer version wrote, which means it can
        // never delete a key. For sections whose keys are the person's own
        // data that is not preservation: a reset would report success and
        // leave the calibration in the file.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(
            &path,
            br#"{"mic_calibration":{"devices":{"mic":{"volume":1.4}}},
                 "noise_reduction":{"enabled":true,"a_field_from_the_future":7}}"#,
        )
        .unwrap();

        let settings = AppSettings::default();
        let bytes = serialized_preserving_unknown(&settings, &path).unwrap();
        let written: Value = serde_json::from_slice(&bytes).unwrap();

        assert!(
            written["mic_calibration"]["devices"]
                .as_object()
                .unwrap()
                .is_empty()
        );
        // And the reason the overlay exists still holds for everything else.
        assert_eq!(written["noise_reduction"]["a_field_from_the_future"], 7);
    }

    #[cfg(not(miri))]
    #[test]
    fn lock_times_out_and_releases() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.lock");
        let first = SettingsLock::at(&path, Duration::ZERO).unwrap();
        assert!(SettingsLock::at(&path, Duration::from_millis(20)).is_err());
        drop(first);
        // A test spawning a program forks with the lock's descriptor open until
        // its exec, so the release may take a moment to show.
        assert!(SettingsLock::at(&path, Duration::from_secs(2)).is_ok());
    }

    #[test]
    fn save_keeps_extensions_refuses_corruption() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(
            &path,
            br#"{"extension":{"value":42},"noise_reduction":{"future":true}}"#,
        )
        .unwrap();
        let bytes = serialized_preserving_unknown(&AppSettings::default(), &path).unwrap();
        let value: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(value["extension"]["value"], 42);
        assert_eq!(value["noise_reduction"]["future"], true);
        for damaged in ["{broken", "[1]"] {
            std::fs::write(&path, damaged).unwrap();
            let refused = serialized_preserving_unknown(&AppSettings::default(), &path);
            assert_eq!(refused.unwrap_err().kind(), io::ErrorKind::InvalidData);
        }
    }

    #[test]
    fn save_keeps_future_calibration_fields() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, br#"{"mic_calibration":{"future":7,"devices":{"mic":{"volume":1.0,"future":8},"deleted":{"volume":1}}}}"#).unwrap();
        let mut settings = AppSettings::default();
        settings.mic_calibration.devices.insert(
            "mic".into(),
            super::super::DeviceCalibration {
                volume: 1.0,
                ..Default::default()
            },
        );
        let value: Value =
            serde_json::from_slice(&serialized_preserving_unknown(&settings, &path).unwrap())
                .unwrap();
        assert_eq!(value["mic_calibration"]["future"], 7);
        assert_eq!(value["mic_calibration"]["devices"]["mic"]["future"], 8);
        assert!(value["mic_calibration"]["devices"].get("deleted").is_none());
    }
}
