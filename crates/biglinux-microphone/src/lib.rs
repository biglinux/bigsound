//! `biglinux-microphone`: AI-powered microphone noise reduction for PipeWire.
//!
//! This crate exposes the domain logic (settings model, filter-chain generator,
//! PipeWire graph manipulation, audio monitor) behind the command line
//! (`biglinux-microphone-cli`), which BigSound's window and the Plasma
//! applet run, and behind `bigsound doctor`.
//!
//! Every program the crate starts runs through `big_os_kit::subprocess`,
//! by argv within a timeout.

/// Persistent application settings: typed model + JSON load/save.
pub mod config;

/// PipeWire / WirePlumber filter-chain and routing configuration generator.
pub mod pipeline;

/// Runtime services: PipeWire client, filter-chain lifecycle, audio monitor.
pub mod services;

/// End-to-end diagnostic probe (mirrors `biglinux-microphone-cli doctor`).
pub mod diagnostics;

/// Microphone auto-gain **policy** (no PCM, no hardware I/O; off by default).
pub mod gain_policy;

/// Automatic mic-level control loop (off-RT; drives the policy + source volume).
pub mod agc;

/// The automatic equalizer: a curve learned from the voice on each microphone.
pub mod voice_curve;
