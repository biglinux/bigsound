//! The microphone app: the settings of the microphones, what their graphs play,
//! and the services that measure, level and record them. Its command line,
//! `biglinux-microphone-cli`, is what BigSound's window and the Plasma applet
//! run; `bigsound doctor` uses the crate itself.
//!
//! Every program the crate starts runs through `big_os_kit::subprocess`, by
//! argv within a timeout.

/// The settings, their file and each microphone's own chain.
pub mod config;

/// What the graphs play, rendered from the settings into BigSound's metadata.
pub mod pipeline;

/// What talks to PipeWire, WirePlumber and systemd.
pub mod services;

/// The `doctor` command: one check per layer of the filters.
pub mod diagnostics;

/// The level policy of a calibration pass, without PCM or hardware I/O.
pub mod gain_policy;

/// The daemon of the automatic volume.
pub mod agc;

/// The automatic equalizer: a curve learned from the voice on each microphone.
pub mod voice_curve;
