//! What "Type of device" offers: the five device targets, each a bundled
//! profile of BigSound, and Original sound, which plays without
//! BigSound's graph; and how a profile name reads on screen.
use crate::{n, naming, tr};
pub use bigsound_core::profiles::ORIGINAL;
use bigsound_core::profiles::Target as Bundled;
use bigsound_core::state::State;
use gtk::gio;

/// One target: the profile behind it and the words of its choice, which
/// can differ on a Bluetooth device.
pub struct Target {
    pub profile: &'static str,
    title: &'static str,
    subtitle: &'static str,
    /// What the Listen card of Home says while Automatic picks it.
    automatic: &'static str,
    /// The icon of its card on Listen, then fallbacks.
    pub icons: &'static [&'static str],
    bluetooth_subtitle: Option<&'static str>,
}

/// The targets in the order they show.
pub const TARGETS: [Target; 6] = [
    Target {
        profile: Bundled::Notebook.bundled_profile(),
        title: n("Laptop speakers"),
        subtitle: n("Stronger bass and steady volume for small speakers"),
        automatic: n("Automatic: tuned for laptop speakers"),
        icons: naming::LAPTOP_ICONS,
        bluetooth_subtitle: None,
    },
    Target {
        profile: Bundled::Headphones.bundled_profile(),
        title: n("Headphones"),
        subtitle: n("Sound in front of you, as from speakers"),
        automatic: n("Automatic: tuned for headphones"),
        icons: naming::HEADPHONE_ICONS,
        bluetooth_subtitle: None,
    },
    Target {
        profile: Bundled::Bluetooth.bundled_profile(),
        title: n("Bluetooth speaker"),
        subtitle: n("More bass and treble, without distortion at full volume"),
        automatic: n("Automatic: tuned for a Bluetooth speaker"),
        icons: naming::BLUETOOTH_ICONS,
        bluetooth_subtitle: None,
    },
    Target {
        profile: Bundled::Tv.bundled_profile(),
        title: n("TV or monitor"),
        subtitle: n("Light enhancement that leaves a soundbar or receiver alone"),
        automatic: n("Automatic: tuned for a TV or monitor"),
        icons: naming::SCREEN_ICONS,
        bluetooth_subtitle: None,
    },
    Target {
        profile: Bundled::Speakers.bundled_profile(),
        title: n("Speakers"),
        subtitle: n("Balanced enhancement for desktop, USB and other speakers"),
        automatic: n("Automatic: tuned for speakers"),
        icons: naming::SPEAKER_ICONS,
        bluetooth_subtitle: None,
    },
    Target {
        profile: ORIGINAL,
        title: n("Original sound (no enhancements)"),
        subtitle: n("BigSound leaves the sound of this device alone; no delay"),
        automatic: n("Automatic: original sound"),
        icons: &["audio-card-symbolic"],
        // BigSound's configuration keeps the limiter on Bluetooth, which distorts at full
        // volume without it.
        bluetooth_subtitle: Some(n(
            "No enhancements; only Bluetooth's protection against distortion stays",
        )),
    },
];

impl Target {
    pub fn title(&self) -> String {
        tr(self.title)
    }

    /// What the target does on a `bluetooth` device, or on another.
    pub fn subtitle(&self, bluetooth: bool) -> String {
        match self.bluetooth_subtitle {
            Some(subtitle) if bluetooth => tr(subtitle),
            _ => tr(self.subtitle),
        }
    }

    pub fn automatic(&self) -> String {
        tr(self.automatic)
    }
}

/// The target a profile stands for.
pub fn of_profile(profile: &str) -> Option<&'static Target> {
    TARGETS.iter().find(|target| target.profile == profile)
}

/// How a profile reads on screen: a target's title, else the preset's name.
pub fn title(profile: &str) -> String {
    of_profile(profile).map_or_else(|| profile.to_string(), Target::title)
}

/// What Original sound turns off on the device in use of `state`, and why
/// where the person cannot choose otherwise.
pub fn original_detail(state: &State) -> String {
    if state.device_multichannel {
        tr("More than two channels: BigSound plays each one as it comes")
    } else {
        tr("No enhancements: night mode, equalizer and adjustments are off")
    }
}

/// Why the device in use of `state`, in Original sound, plays no correction.
pub fn no_correction(state: &State) -> String {
    if state.device_multichannel {
        tr("BigSound corrects only outputs with two channels")
    } else {
        tr("Original sound plays no correction; choose another optimization to use one")
    }
}

/// The icon of a saved preset's tile.
pub const PRESET_ICON: &str = "starred-symbolic";

/// The equalizer's icon, which only some themes carry, then a fallback.
pub const EQUALIZER_ICONS: [&str; 2] =
    ["multimedia-equalizer-symbolic", "audio-x-generic-symbolic"];

pub fn equalizer_icon() -> gio::ThemedIcon {
    gio::ThemedIcon::from_names(&EQUALIZER_ICONS)
}
