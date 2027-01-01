// SPDX-License-Identifier: GPL-3.0-or-later
//! Following what nodes, cards and metadata say about themselves: each bound
//! proxy's events land in the graph being built.

use std::cell::Cell;
use std::rc::Rc;

use pipewire as pw;
use pw::spa::param::{ParamInfoFlags, ParamType};
use pw::spa::pod::Pod;
use pw::spa::utils::dict::DictRef;

use super::{Building, Watched, read_device, read_node, with_metadata};
use crate::graph::{GlobalId, NodeState};
use crate::{bluetooth_codec, format, profile, route};

/// Follow a node's own level and format. For a node of a card the level that
/// matters is on its route, and [`Graph::volume_of`](crate::Graph::volume_of)
/// knows which to read.
pub(super) fn watch_node(
    building: &Rc<Building>,
    core: &pw::core::CoreRc,
    registry: &pw::registry::RegistryRc,
    global: &pw::registry::GlobalObject<&DictRef>,
) {
    let Ok(node) = registry.bind::<pw::node::Node, _>(global) else {
        return;
    };
    let id = global.id;
    let listener = node
        .add_listener_local()
        // The registry global carries only a handful of the node's properties,
        // without `card.profile.device`, `application.*`, `target.object` and
        // `stream.capture.sink`. The info event carries them all.
        .info({
            let building = building.clone();
            let core = core.clone();
            move |info| read_node_info(&building, &core, id, info)
        })
        .param({
            let building = building.clone();
            let core = core.clone();
            move |_seq, kind, _index, _next, param| match (kind, param) {
                (ParamType::Props, Some(param)) => read_node_props(&building, &core, id, param),
                (ParamType::Format, Some(param)) => {
                    let format = format::format_from_pod(param);
                    if building.graph.borrow_mut().set_format(id, format) {
                        building.changed(&core);
                    }
                }
                _ => {}
            }
        })
        .register();
    // The level is asked for at once, so the reading published after this burst
    // carries it: every node marks `Props` readable. `subscribe_params` reports
    // later changes and `enum_params` the value the object already has. The
    // format waits for the info event, which says whether it may be read.
    node.subscribe_params(&[ParamType::Props]);
    node.enum_params(0, Some(ParamType::Props), 0, u32::MAX);
    building.watched.borrow_mut().insert(
        id,
        Watched::Node {
            _listener: listener,
            proxy: node,
            follows_format: Cell::new(false),
        },
    );
}

/// Follow the node's `Format` while the server lets anyone read it, and
/// never ask for it otherwise: a suspended device's format is write-only,
/// and asking anyway earns an error. The server answers a subscription with
/// the values the node already has (`node_subscribe_params` in PipeWire's
/// `impl-node.c`), then with every change of a readable one.
fn follow_format(
    building: &Building,
    core: &pw::core::CoreRc,
    id: GlobalId,
    info: &pw::node::NodeInfoRef,
) {
    let readable = info.params().iter().any(|param| {
        param.id() == ParamType::Format && param.flags().contains(ParamInfoFlags::READ)
    });
    // A format that may not be read is none: the device stopped.
    if !readable && building.graph.borrow_mut().set_format(id, None) {
        building.changed(core);
    }
    let watched = building.watched.borrow();
    let Some(Watched::Node {
        proxy,
        follows_format,
        ..
    }) = watched.get(&id)
    else {
        return;
    };
    if follows_format.replace(readable) != readable {
        if readable {
            proxy.subscribe_params(&[ParamType::Props, ParamType::Format]);
        } else {
            proxy.subscribe_params(&[ParamType::Props]);
        }
    }
}

/// A node's state, read raw: [`pw::node::NodeInfoRef::state`] dereferences
/// the error message of a node in error, which PipeWire may leave null, and
/// panics on a state it does not know.
fn node_state(raw: pw::sys::pw_node_state) -> NodeState {
    match raw {
        pw::sys::pw_node_state_PW_NODE_STATE_RUNNING => NodeState::Running,
        pw::sys::pw_node_state_PW_NODE_STATE_IDLE => NodeState::Idle,
        pw::sys::pw_node_state_PW_NODE_STATE_SUSPENDED => NodeState::Suspended,
        _ => NodeState::Unknown,
    }
}

/// A node's info event: what it is doing, and everything it says about itself.
fn read_node_info(
    building: &Building,
    core: &pw::core::CoreRc,
    id: GlobalId,
    info: &pw::node::NodeInfoRef,
) {
    // What it is doing arrives in its own event, and separately from the
    // properties: the two masks are read one after the other and neither may
    // blank the other.
    if info.change_mask().contains(pw::node::NodeChangeMask::STATE) {
        let state = node_state(info.as_raw().state);
        let mut graph = building.graph.borrow_mut();
        if graph.node(id).map(|node| node.state) != Some(state) {
            graph.set_state(id, state);
            drop(graph);
            building.changed(core);
        }
    }
    if info
        .change_mask()
        .contains(pw::node::NodeChangeMask::PARAMS)
    {
        follow_format(building, core, id, info);
    }
    // An info event fires for a change of state too, and its `props()` is then
    // empty, not unchanged.
    if !info.change_mask().contains(pw::node::NodeChangeMask::PROPS) {
        return;
    }
    let Some(props) = info.props() else { return };
    let mut fresh = building.with_process(read_node(id, props));
    // This is the event the rest of the node comes in; from here on its
    // absences mean something.
    fresh.described = true;
    // Replacing the node wholesale would put every device back to Unknown,
    // without a format, whenever anything about it changed name.
    let mut graph = building.graph.borrow_mut();
    if let Some(known) = graph.node(id) {
        fresh.state = known.state;
        fresh.format.clone_from(&known.format);
    }
    if graph.node(id) == Some(&fresh) {
        return;
    }
    graph.upsert_node(fresh);
    drop(graph);
    building.changed(core);
}

/// A node's `Props`: its own level, and its monitor ports' when it has them.
fn read_node_props(building: &Building, core: &pw::core::CoreRc, id: GlobalId, param: &Pod) {
    let monitor = route::monitor_volume_from_pod(param)
        .is_some_and(|volume| building.graph.borrow_mut().set_monitor_volume(id, volume));
    if monitor {
        building.changed(core);
    }
    // Storing a node's missing level as zero would draw a slider at the bottom
    // under a device that is playing.
    let Some(volume) = route::volume_from_pod(param) else {
        return;
    };
    // Props come again for keys that are not the level, and each change
    // republishes the whole graph.
    if building.graph.borrow_mut().set_volume(id, volume) {
        building.changed(core);
    }
}

/// What a card is asked about: the socket and profile in use, and the ones it
/// could use. A socket not in use has no node, so only `EnumRoute` shows it.
const PARAMS: [ParamType; 4] = [
    ParamType::Route,
    ParamType::EnumRoute,
    ParamType::Profile,
    ParamType::EnumProfile,
];

/// A BlueZ card is also asked which codecs it offers and which one it uses;
/// other cards publish no codec, so they are not asked.
const BLUETOOTH_PARAMS: [ParamType; 6] = [
    ParamType::Route,
    ParamType::EnumRoute,
    ParamType::Profile,
    ParamType::EnumProfile,
    ParamType::PropInfo,
    ParamType::Props,
];

/// Follow a card's routes, which is to say the volume and mute of everything
/// with real hardware behind it.
pub(super) fn watch_device(
    building: &Rc<Building>,
    core: &pw::core::CoreRc,
    registry: &pw::registry::RegistryRc,
    global: &pw::registry::GlobalObject<&DictRef>,
) {
    let Ok(device) = registry.bind::<pw::device::Device, _>(global) else {
        return;
    };
    let id = global.id;
    let params: &'static [ParamType] = if global
        .props
        .is_some_and(|props| props.get(*pw::keys::DEVICE_API) == Some("bluez5"))
    {
        &BLUETOOTH_PARAMS
    } else {
        &PARAMS
    };
    let listener = device
        .add_listener_local()
        // A card does not push its routes: after a write to one, from here or
        // from `wpctl`, only an info event arrives, saying the params moved.
        .info({
            let building = building.clone();
            let core = core.clone();
            move |info| read_device_info(&building, &core, id, info, params)
        })
        .param({
            let building = building.clone();
            let core = core.clone();
            move |_seq, kind, _index, _next, param| {
                if let Some(param) = param
                    && read_device_param(&building, id, kind, param)
                {
                    building.changed(&core);
                }
            }
        })
        .register();
    device.subscribe_params(params);
    for kind in params {
        device.enum_params(0, Some(*kind), 0, u32::MAX);
    }
    building.watched.borrow_mut().insert(
        id,
        Watched::Device {
            _listener: listener,
            proxy: device,
        },
    );
}

/// A card's info event: what it says about itself, and that its params moved,
/// which is when to ask for them again.
fn read_device_info(
    building: &Building,
    core: &pw::core::CoreRc,
    id: GlobalId,
    info: &pw::device::DeviceInfoRef,
    params: &[ParamType],
) {
    // As with nodes, the registry global is the poor relation: the card's
    // description and form factor are in the info.
    if info
        .change_mask()
        .contains(pw::device::DeviceChangeMask::PROPS)
        && let Some(props) = info.props()
        && let Some(device) = read_device(id, props)
    {
        building.graph.borrow_mut().upsert_device(device);
        building.changed(core);
    }
    if !info
        .change_mask()
        .contains(pw::device::DeviceChangeMask::PARAMS)
    {
        return;
    }
    let watched = building.watched.borrow();
    if let Some(Watched::Device { proxy, .. }) = watched.get(&id) {
        // A change of profile moves all four: the active route, the active
        // profile, and which sockets can be reached.
        for kind in params {
            proxy.enum_params(0, Some(*kind), 0, u32::MAX);
        }
    }
}

/// One param a card sent, straight into the graph. Whether it was one this
/// crate reads. The lists arrive one entry per event, with no start and no end.
fn read_device_param(building: &Building, id: GlobalId, kind: ParamType, param: &Pod) -> bool {
    let mut graph = building.graph.borrow_mut();
    match kind {
        ParamType::Route => {
            if let Some(route) = route::route_from_pod(param) {
                graph.upsert_route(id, route);
            }
        }
        ParamType::EnumRoute => {
            if let Some(route) = route::route_from_pod(param) {
                graph.upsert_offered_route(id, route);
            }
        }
        ParamType::Profile => {
            if let Some(profile) = profile::profile_from_pod(param) {
                graph.set_active_profile(id, profile.index);
            }
        }
        ParamType::EnumProfile => {
            if let Some(profile) = profile::profile_from_pod(param) {
                graph.upsert_profile(id, profile);
            }
        }
        ParamType::PropInfo => {
            if let Some(codecs) = bluetooth_codec::bluetooth_codecs_from_pod(param) {
                graph.set_bluetooth_codecs(id, codecs);
            }
        }
        ParamType::Props => {
            if let Some(codec) = bluetooth_codec::bluetooth_codec_from_pod(param) {
                graph.set_bluetooth_codec(id, codec);
            }
        }
        _ => return false,
    }
    true
}

/// Follow which output and input everything uses by default: the current keys.
/// `default.audio.sink` is what the session manager settled on, while
/// `default.configured.audio.sink` is what somebody asked for and may name a
/// device that is not plugged in.
pub(super) fn watch_defaults(
    building: &Rc<Building>,
    core: &pw::core::CoreRc,
    registry: &pw::registry::RegistryRc,
    global: &pw::registry::GlobalObject<&DictRef>,
) {
    let Ok(metadata) = registry.bind::<pw::metadata::Metadata, _>(global) else {
        return;
    };
    let listener = metadata
        .add_listener_local()
        .property({
            let building = building.clone();
            let core = core.clone();
            let replayed = Cell::new(false);
            move |subject, key, _type, value| {
                // A new listener is first told, in one go, every key the
                // object holds: one told before and not among them is gone.
                if !replayed.replace(true) {
                    building.graph.borrow_mut().forget_defaults();
                    building.changed(&core);
                }
                match key {
                    Some("default.audio.sink") => {
                        let name = value.and_then(crate::metadata_name);
                        building.graph.borrow_mut().set_default_sink(name);
                    }
                    Some("default.audio.source") => {
                        let name = value.and_then(crate::metadata_name);
                        building.graph.borrow_mut().set_default_source(name);
                    }
                    // Where a stream has been told to play (see the `targets`
                    // field of [`Graph`]). It is a bare string, `-1` or a
                    // node's name or serial, not the `{"name":…}` of the
                    // default keys. `target.node` is the deprecated spelling
                    // and is left alone.
                    Some("target.object") => {
                        building
                            .graph
                            .borrow_mut()
                            .set_target(subject, value.map(str::to_owned));
                    }
                    _ => return 0,
                }
                building.changed(&core);
                0
            }
        })
        .register();
    building.watched.borrow_mut().insert(
        global.id,
        Watched::Metadata {
            _listener: listener,
            proxy: metadata,
            name: "default".into(),
        },
    );
    // A default output chosen before the metadata existed waits for a publish
    // to be named, and metadata that binds empty sets no key to bring one.
    building.changed(core);
}

/// Follow WirePlumber's settings. `sm-settings` lists every one, defaults
/// included, and changes as they are written.
pub(super) fn watch_settings(
    building: &Rc<Building>,
    core: &pw::core::CoreRc,
    registry: &pw::registry::RegistryRc,
    global: &pw::registry::GlobalObject<&DictRef>,
) {
    let Ok(metadata) = registry.bind::<pw::metadata::Metadata, _>(global) else {
        return;
    };
    let listener = metadata
        .add_listener_local()
        .property({
            let building = building.clone();
            let core = core.clone();
            move |_subject, key, _type, value| {
                // No key clears the whole object, as when WirePlumber leaves.
                let Some(key) = key else {
                    return 0;
                };
                building
                    .graph
                    .borrow_mut()
                    .set_setting(key, value.map(str::to_owned));
                building.changed(&core);
                0
            }
        })
        .register();
    building.watched.borrow_mut().insert(
        global.id,
        Watched::Metadata {
            _listener: listener,
            proxy: metadata,
            name: "sm-settings".into(),
        },
    );
}

/// The key where WirePlumber keeps the level of notification sounds, which
/// pavucontrol calls System Sounds.
const SYSTEM_SOUNDS: &str = "restore.stream.Output/Audio.media.role:Notification";

/// Follow the level the session manager gives notification sounds.
pub(super) fn watch_route_settings(
    building: &Rc<Building>,
    core: &pw::core::CoreRc,
    registry: &pw::registry::RegistryRc,
    global: &pw::registry::GlobalObject<&DictRef>,
) {
    let Ok(metadata) = registry.bind::<pw::metadata::Metadata, _>(global) else {
        return;
    };
    // A new object, as after WirePlumber restarted, echoes no older write.
    building.system_sounds_written.replace(None);
    let listener = metadata
        .add_listener_local()
        .property({
            let building = building.clone();
            let core = core.clone();
            move |_subject, key, _type, value| {
                // No key clears the whole object.
                if key.is_some_and(|key| key != SYSTEM_SOUNDS) {
                    return 0;
                }
                {
                    let mut written = building.system_sounds_written.borrow_mut();
                    if let Some(text) = written.as_deref() {
                        if value != Some(text) {
                            return 0;
                        }
                        *written = None;
                    }
                }
                building
                    .graph
                    .borrow_mut()
                    .set_system_sounds(value.and_then(crate::Volume::from_stored));
                building.changed(&core);
                0
            }
        })
        .register();
    building
        .graph
        .borrow_mut()
        .set_route_settings(Some(global.id));
    building.changed(core);
    building.watched.borrow_mut().insert(
        global.id,
        Watched::Metadata {
            _listener: listener,
            proxy: metadata,
            name: "route-settings".into(),
        },
    );
}

/// Store the level of notification sounds; WirePlumber gives it to every new
/// one.
pub(super) fn write_system_sounds(building: &Building, level: Option<crate::Volume>) {
    let Some(level) = level else {
        log::info!("audio: the server keeps no level for notification sounds");
        return;
    };
    let stored = level.stored();
    // The server echoes only a change: an equal write would wait forever.
    if building
        .graph
        .borrow()
        .system_sounds()
        .map(|now| now.stored())
        == Some(stored.clone())
    {
        return;
    }
    with_metadata(building, "route-settings", |metadata| {
        metadata.set_property(0, SYSTEM_SOUNDS, Some("Spa:String:JSON"), Some(&stored));
        // The whole level is written: a change sent before the server's echo
        // comes back starts from this one, not from the level before it.
        building.system_sounds_written.replace(Some(stored));
        building.graph.borrow_mut().set_system_sounds(Some(level));
    });
}

/// Keep a metadata object to write to, without reading it.
pub(super) fn hold_metadata(
    building: &Building,
    registry: &pw::registry::RegistryRc,
    global: &pw::registry::GlobalObject<&DictRef>,
    name: &'static str,
) {
    let Ok(metadata) = registry.bind::<pw::metadata::Metadata, _>(global) else {
        return;
    };
    let listener = metadata.add_listener_local().register();
    building.watched.borrow_mut().insert(
        global.id,
        Watched::Metadata {
            _listener: listener,
            proxy: metadata,
            name: name.into(),
        },
    );
}

/// Read metadata object `name` as it is: its subject-0 entries in the
/// graph (see [`crate::Graph::metadata`]), a reading after each change that
/// reaches this proxy (see [`crate::read_metadata`] for those that do not).
pub(super) fn watch_named_metadata(
    building: &Rc<Building>,
    core: &pw::core::CoreRc,
    registry: &pw::registry::RegistryRc,
    global: &pw::registry::GlobalObject<&DictRef>,
    name: &str,
) {
    let Ok(metadata) = registry.bind::<pw::metadata::Metadata, _>(global) else {
        return;
    };
    let id = global.id;
    let listener = metadata
        .add_listener_local()
        .property({
            let building = building.clone();
            let core = core.clone();
            move |subject, key, _type, value| {
                if subject == 0
                    && building
                        .graph
                        .borrow_mut()
                        .set_metadata_entry(id, key, value)
                {
                    building.changed(&core);
                }
                0
            }
        })
        .register();
    building
        .graph
        .borrow_mut()
        .hold_metadata(id, name.to_owned());
    building.changed(core);
    building.watched.borrow_mut().insert(
        id,
        Watched::Metadata {
            _listener: listener,
            proxy: metadata,
            name: name.to_owned(),
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn node_state_reads_error_and_unknown_states_as_unknown() {
        assert_eq!(
            node_state(pw::sys::pw_node_state_PW_NODE_STATE_RUNNING),
            NodeState::Running
        );
        assert_eq!(
            node_state(pw::sys::pw_node_state_PW_NODE_STATE_IDLE),
            NodeState::Idle
        );
        assert_eq!(
            node_state(pw::sys::pw_node_state_PW_NODE_STATE_SUSPENDED),
            NodeState::Suspended
        );
        assert_eq!(
            node_state(pw::sys::pw_node_state_PW_NODE_STATE_CREATING),
            NodeState::Unknown
        );
        assert_eq!(
            node_state(pw::sys::pw_node_state_PW_NODE_STATE_ERROR),
            NodeState::Unknown
        );
        assert_eq!(node_state(7), NodeState::Unknown);
    }
}
