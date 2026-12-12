//! Whether a volume the person changes now plays its click
//! ([`bigsound_audio::AudioCommand::VolumeClick`]): 40% on headphones and
//! 40% on speakers differ, and only the sound says how loud it is. On
//! BigDesktop the click follows that desktop's own setting, which its bar's
//! click follows too; elsewhere it always plays.
use std::cell::Cell;
use std::time::{Duration, Instant};

/// Clicks closer than this are heard as one sound: a drag plays one per
/// burst, as BigDesktop's bar does.
const APART: Duration = Duration::from_millis(120);

/// The most of BigDesktop's settings file read; it holds every setting of
/// the shell.
const SETTINGS_BYTES: u64 = 4 * 1024 * 1024;

/// How long BigDesktop's setting, once read, stands for: a drag changes the
/// volume dozens of times a second.
const SETTING_KEPT: Duration = Duration::from_secs(1);

thread_local! {
    static LAST: Cell<Option<Instant>> = const { Cell::new(None) };
    /// BigDesktop's setting and when it was read.
    static READ: Cell<Option<(Instant, bool)>> = const { Cell::new(None) };
}

/// Whether to click for a change now, which then counts as the last click.
pub fn click_now() -> bool {
    let at = Instant::now();
    let close = LAST
        .get()
        .is_some_and(|last| at.duration_since(last) < APART);
    if close {
        return false;
    }
    let wanted = match READ.get() {
        Some((read, wanted)) if at.duration_since(read) < SETTING_KEPT => wanted,
        _ => {
            let wanted = wanted();
            READ.set(Some((at, wanted)));
            wanted
        }
    };
    if !wanted {
        return false;
    }
    LAST.set(Some(at));
    true
}

/// BigDesktop's "volume feedback" when this runs on it, else on.
fn wanted() -> bool {
    let on_bigdesktop = std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|desktops| {
        desktops
            .split(':')
            .any(|desktop| desktop == "big-compositor")
    });
    if !on_bigdesktop {
        return true;
    }
    // The shell writes this file; without it, or without the key, the
    // shell's own default holds: on.
    let path = big_os_kit::settings::config_home()
        .join("big-shell")
        .join("settings.json");
    let text = match big_os_kit::file_io::read_bounded(&path, SETTINGS_BYTES) {
        Ok(text) => text,
        Err(big_os_kit::file_io::BigBoundedReadError::Io(error))
            if error.kind() == std::io::ErrorKind::NotFound =>
        {
            return true;
        }
        Err(error) => {
            eprintln!(
                "bigsound-app: {}: {error}; the volume clicks",
                path.display()
            );
            return true;
        }
    };
    match serde_json::from_slice::<serde_json::Value>(&text) {
        Ok(settings) => settings
            .pointer("/settings/shell_config/audio/volume_feedback")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(true),
        Err(error) => {
            eprintln!(
                "bigsound-app: {}: {error}; the volume clicks",
                path.display()
            );
            true
        }
    }
}
