//! The microphone app: the settings of the microphones, what their graphs play,
//! and the services that measure, level and record them. Its command line,
//! `biglinux-microphone-cli`, is what BigSound's window and the Plasma applet
//! run; `bigsound doctor` uses the crate itself.
//!
//! Every program the crate starts runs through `big_os_kit::subprocess`, by
//! argv within a timeout.

/// Persistent application settings: typed model + JSON load/save.
pub mod config;

/// PipeWire / WirePlumber filter-chain and routing configuration generator.
pub mod pipeline;

/// Runtime services: PipeWire client, filter-chain lifecycle, audio monitor.
pub mod services;

/// End-to-end diagnostic probe (mirrors `biglinux-microphone-cli doctor`).
pub mod diagnostics;

/// The level policy of a calibration pass, without PCM or hardware I/O.
pub mod gain_policy;

/// Automatic mic-level control loop (off-RT; drives the policy + source volume).
pub mod agc;

/// The automatic equalizer: a curve learned from the voice on each microphone.
pub mod voice_curve;
