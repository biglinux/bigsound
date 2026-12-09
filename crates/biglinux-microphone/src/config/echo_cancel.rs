//! Acoustic echo cancellation settings.
//!
//! BigSound's WirePlumber script loads `libpipewire-module-echo-cancel` with
//! the GTCRN engine as the smart filter of the microphone in use, from the
//! `echo-cancel` entry `pipeline::capture` renders of these settings. Residual
//! echo may still reach the downstream denoiser.
//!
//! The choice is contextual rather than a switch: cancellation is
//! worth its cost when the microphone can hear the speakers, and worth nothing when
//! the sound is going to headphones. So the mode, automatic by default, is a rule
//! about which state to be in; the script, which sees the output in use, applies
//! it, and tells whether the canceler runs in the `canceller` runtime entry. A
//! settings file of an older release holds an `enabled` flag that whoever applied
//! the rule wrote; it is read only to keep an explicit off (see
//! `AppSettings::load_from_strict`).

use serde::{Deserialize, Serialize};

/// What somebody asked for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum EchoMode {
    /// Cancel when the microphone can hear the speakers, and not otherwise.
    #[default]
    #[serde(rename = "auto")]
    Automatic,
    #[serde(rename = "on")]
    Always,
    #[serde(rename = "off")]
    Never,
}

impl EchoMode {
    /// Parse the word a command line or a settings file carries.
    #[must_use]
    pub fn parse(word: &str) -> Option<Self> {
        Some(match word {
            "auto" | "automatic" => Self::Automatic,
            "on" | "true" | "yes" => Self::Always,
            "off" | "false" | "no" => Self::Never,
            _ => return None,
        })
    }

    /// The word a command line takes for it, as the settings file holds it.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Self::Automatic => "auto",
            Self::Always => "on",
            Self::Never => "off",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EchoCancelConfig {
    /// What was asked for. Defaulted, so a settings file written before this
    /// existed loads as automatic rather than failing and taking the rest with it.
    pub mode: EchoMode,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_json_reads_default() {
        let c: EchoCancelConfig = serde_json::from_str("{}").unwrap();
        assert_eq!(c, EchoCancelConfig::default());
    }
}

#[cfg(test)]
mod old_settings {
    use super::*;

    /// Guards: persisted format: a file holding the experimental switches
    /// releases before this one wrote still loads, with its mode.
    #[test]
    fn retired_switches_are_ignored() {
        let config: EchoCancelConfig = serde_json::from_str(
            r#"{"mode":"on","gtcrn_track_delay":true,"gtcrn_async_delay":true}"#,
        )
        .unwrap();
        assert_eq!(config.mode, EchoMode::Always);
    }
}
