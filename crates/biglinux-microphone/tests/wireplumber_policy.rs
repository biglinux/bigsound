#![expect(
    clippy::disallowed_methods,
    reason = "tests read only files they made, the repository holds or /proc shows"
)]

use std::fs::read_to_string;

#[test]
fn drop_in_loads_aec_policy_hook() {
    let conf =
        read_to_string("data/wireplumber/wireplumber.conf.d/60-biglinux-echo-cancel-routing.conf")
            .unwrap();

    assert!(conf.contains("biglinux/echo-cancel-routing.lua"));
    // Wanted through a virtual component: a hook that fails to load must not
    // stop WirePlumber.
    assert!(!conf.contains("hooks.biglinux.echo-cancel-routing = required"));
    assert!(conf.contains("biglinux.echo-cancel-routing = required"));
    assert!(conf.contains("wants = [ hooks.biglinux.echo-cancel-routing ]"));
    assert!(conf.contains("type = script/lua"));
    assert!(conf.contains("provides = hooks.biglinux.echo-cancel-routing"));
    assert!(conf.contains("requires = [ metadata.default ]"));
}

#[test]
fn echo_policy_targets_physical_sources() {
    let script =
        read_to_string("data/wireplumber/scripts/biglinux/echo-cancel-routing.lua").unwrap();

    assert!(script.contains("local EC_CAPTURE_NODE_NAME = \"echo-cancel-capture\""));
    assert!(!script.contains("mic-biglinux"));
    // The canceler records the microphone it is the smart filter of.
    assert!(script.contains("filter.smart.target"));
    assert!(script.contains("[\"echo-cancel-source\"] = true"));
    assert!(script.contains("default.configured.audio.source"));
    assert!(script.contains("default.audio.source"));
    assert!(script.contains("si_flags.has_defined_target = true"));
    assert!(script.contains("event:set_data (\"target\", target)"));
    assert!(script.contains("event:stop_processing ()"));
}

#[test]
fn aec_reference_pinned_to_physical_sink() {
    // The reference follows a physical ALSA or Bluetooth output after effects.
    let script =
        read_to_string("data/wireplumber/scripts/biglinux/echo-cancel-routing.lua").unwrap();

    assert!(script.contains("biglinux/echo-cancel-sink-target"));
    assert!(script.contains("lookup_physical_sink"));
    assert!(script.contains("is_physical_sink"));
    assert!(script.contains("alsa_output."));
    assert!(script.contains("bluez_output."));
    // Must claim the target at the node level so no smart filter wraps
    // the device in front of the reference.
    assert!(script.contains("si_flags.has_node_defined_target = true"));
    // Must consult `default.configured.audio.sink` first: that's what
    // `wpctl set-default` writes, and the user's choice should win
    // over priority heuristics.
    assert!(script.contains("default.configured.audio.sink"));
    assert!(script.contains("default.audio.sink"));
}

#[test]
fn jamesdsp_sink_appearance_triggers_rescan() {
    // When jamesdsp_sink materializes after WP has already linked
    // echo-cancel-sink, we need a rescan to re-run the sink-target
    // hook; otherwise the AEC reference can stay on the wrong node
    // until an unrelated event happens.
    let script =
        read_to_string("data/wireplumber/scripts/biglinux/echo-cancel-routing.lua").unwrap();

    assert!(script.contains("biglinux/jamesdsp-sink-rescan"));
    assert!(script.contains("schedule-rescan"));
}

#[test]
fn default_metadata_change_triggers_rescan() {
    // wpctl set-default (or any client writing the `default` metadata)
    // does not emit session-item-added. Without a metadata-changed
    // hook, switching the default sink leaves the AEC reference pinned
    // to the previous target.
    let script =
        read_to_string("data/wireplumber/scripts/biglinux/echo-cancel-routing.lua").unwrap();

    assert!(script.contains("biglinux/default-changed-rescan"));
    assert!(script.contains("\"event.type\", \"=\", \"metadata-changed\""));
    assert!(script.contains("\"metadata.name\", \"=\", \"default\""));
    assert!(script.contains("default.configured.audio.sink"));
    assert!(script.contains("default.configured.audio.source"));
    assert!(script.contains("default.audio.sink"));
    assert!(script.contains("default.audio.source"));
    assert!(script.contains("schedule-rescan"));
}

#[test]
fn aec_module_downmixes_to_mono() {
    // The mic is mono and the canceler expects ref and capture
    // channel counts to match. Keeping the AEC mono lets PipeWire's
    // audioconvert downmix the stereo physical sink monitor (FL+FR)
    // before it reaches the canceler, so both speaker channels are
    // averaged into the reference instead of one side being dropped.
    let conf = read_to_string("../../configs/wireplumber/80-bigsound.conf.in").unwrap();
    let conf = conf.split_once("\nbigsound.echo-cancel = {").unwrap().1;
    assert!(conf.contains("audio.channels = 1"));
    assert!(conf.contains("audio.position = [ MONO ]"));
}
