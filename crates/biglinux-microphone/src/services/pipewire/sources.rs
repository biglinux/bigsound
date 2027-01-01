//! Discover and manage hardware audio capture devices.
//!
//! The mic-picker UI needs three things: enumerate every real
//! `Audio/Source`, know which one is the system default, and let the
//! user switch + adjust its volume. PipeWire exposes all three through
//! `pw-cli ls Node` (enumeration) and `wpctl` (default + volume).
//!
//! Our own virtual sources (`echo-cancel-source`, `output-biglinux*`,
//! `pw-loopback`) are filtered out: selecting them would create a
//! routing loop and they're not "the real microphone in use" the user
//! is choosing from.

use std::collections::{HashMap, HashSet};
use std::io;
use std::time::Duration;

use big_os_kit::subprocess::{BigSubprocessOutputMode, BigSubprocessSpec};
use log::{debug, warn};
use serde_json::Value;

use crate::pipeline::{EC_CAPTURE_NODE_NAME, EC_SOURCE_NAME, OUTPUT_NODE_NAME};
use crate::services::audio_monitor::METER_NODE_NAME;

/// One hardware capture source visible in the PipeWire graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub node_id: u32,
    /// A global ID can be recycled. Serial + core cookie identify its generation.
    pub object_serial: Option<String>,
    pub core_cookie: Option<u32>,
    /// Stable internal identifier (`alsa_input.usb-…`), the value
    /// `default.audio.source` holds in `pw-metadata`.
    pub node_name: String,
    /// Human-friendly name (`AKG C44-USB Microphone …`). Falls back to
    /// `node_name` when no description is published.
    pub description: String,
}

impl Source {
    #[must_use]
    pub fn same_generation(&self, other: &Self) -> bool {
        self.node_id == other.node_id
            && self.node_name == other.node_name
            && self.object_serial.is_some()
            && self.object_serial == other.object_serial
            && self.core_cookie.is_some()
            && self.core_cookie == other.core_cookie
    }
}

/// Our own nodes link to each other whether or not anybody is listening, so
/// membership here is what separates "the chain is wired up" from "somebody is
/// actually recording". The AGC's own analyzer belongs in this list for a
/// sharper reason: if it counted as a consumer it would be its own justification
/// for staying open, and the microphone would never be released.
pub(super) const CHAIN_NODES: [&str; 3] = [EC_CAPTURE_NODE_NAME, EC_SOURCE_NAME, METER_NODE_NAME];

/// The properties of each node of a `pw-dump` graph, by its id.
pub(crate) fn node_properties(graph: &[Value]) -> HashMap<u64, &Value> {
    graph
        .iter()
        .filter(|object| object["type"] == "PipeWire:Interface:Node")
        .filter_map(|node| Some((node["id"].as_u64()?, &node["info"]["props"])))
        .collect()
}

/// The nodes each link of a `pw-dump` graph goes from and to.
pub(crate) fn node_links(graph: &[Value]) -> Vec<(u64, u64)> {
    graph
        .iter()
        .filter(|object| object["type"] == "PipeWire:Interface:Link")
        .filter_map(|link| {
            let node = |end: &str| link["info"][end].as_u64();
            Some((node("output-node-id")?, node("input-node-id")?))
        })
        .collect()
}

/// Whether a program records from the echo canceler, by the rule of the
/// routing hook's gate: a recording stream that is no volume meter, linked to
/// its source or to that of a filter which records it.
pub(crate) fn canceler_recorded(nodes: &HashMap<u64, &Value>, links: &[(u64, u64)]) -> bool {
    let mut sources: Vec<u64> = nodes
        .iter()
        .filter(|(_, props)| props["node.name"] == EC_SOURCE_NAME)
        .map(|(id, _)| *id)
        .collect();
    let mut heard = HashSet::new();
    while let Some(source) = sources.pop() {
        if !heard.insert(source) {
            continue;
        }
        let recorders = links
            .iter()
            .filter(|(output, _)| *output == source)
            .filter_map(|(_, input)| nodes.get(input));
        for props in recorders {
            let group = &props["node.link-group"];
            if !group.is_null() {
                let of_group = nodes
                    .iter()
                    .filter(|(_, other)| other["node.link-group"] == *group);
                sources.extend(of_group.map(|(id, _)| *id));
            } else if props["media.class"] == "Stream/Input/Audio"
                && props["stream.monitor"] != true
                && props["node.name"]
                    .as_str()
                    .is_some_and(|name| !is_virtual_source(name))
            {
                return true;
            }
        }
    }
    false
}

/// Enumerate every real `Audio/Source` node, that is hardware mics,
/// excluding our own virtual nodes and the pw-loopback bridge.
pub fn list_sources() -> io::Result<Vec<Source>> {
    let stdout = pw_cli_ls_node()?;
    Ok(parse_sources(&stdout))
}

/// Return the `node.name` of the current default source, or `None`
/// when `pw-metadata` returns no value (e.g. fresh session).
#[must_use]
pub fn default_source_name() -> Option<String> {
    let output = BigSubprocessSpec::builder()
        .program("/usr/bin/pw-metadata")
        .args(["0", "default.audio.source"])
        .stderr(BigSubprocessOutputMode::Null)
        .allow_list(["/usr/bin/pw-metadata"])
        .unix_process_group(true)
        .build()
        .run()
        .ok()?;
    if !output.status.success() || output.stdout_truncated {
        return None;
    }
    bigsound_audio::metadata_name(&output.stdout_lossy())
}

/// Promote `node_id` to the system default source. WirePlumber rules
/// pick this up live: every app following `default.audio.source`
/// switches over without restart.
pub(crate) fn set_default_source(node_id: u32) -> io::Result<()> {
    wpctl(&["set-default", &node_id.to_string()])?;
    debug!("sources: set default → {node_id}");
    Ok(())
}

/// A volume or default is written in milliseconds when idle; a loaded session
/// takes over a second.
const WRITE_LIMIT: Duration = Duration::from_secs(3);
/// The volume the level daemon may raise a weak microphone to.
const MOST_VOLUME: f32 = 3.0;

/// Set `source`'s loudest channel to `volume`, at most 3.0, and the others
/// to their part of it in `balance`; every channel to `volume` without
/// one. The write is asynchronous: read the volume back.
pub(crate) fn set_source_volume(
    source: &Source,
    balance: Option<&[f32]>,
    volume: f32,
) -> io::Result<()> {
    if !volume.is_finite() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "volume must be finite",
        ));
    }
    let volume = volume.clamp(0.0, MOST_VOLUME);
    let Some(balance) = balance else {
        return wpctl(&[
            "set-volume",
            &source.node_id.to_string(),
            &format!("{volume:.2}"),
            "--limit",
            &MOST_VOLUME.to_string(),
        ]);
    };
    // `wpctl` writes one volume to every channel.
    let levels: Vec<String> = balance
        .iter()
        .map(|part| pulse_volume(volume * part))
        .collect();
    let mut args = vec!["--", "set-source-volume", &source.node_name];
    args.extend(levels.iter().map(String::as_str));
    session_command(super::cards::PACTL, &args, WRITE_LIMIT)
}

/// `volume` in `pactl`'s own unit, which no locale's decimal comma changes.
fn pulse_volume(volume: f32) -> String {
    const FULL: f32 = 65536.0;
    format!("{:.0}", volume * FULL)
}

/// Run `wpctl` with `args`; an error names them when it fails.
fn wpctl(args: &[&str]) -> io::Result<()> {
    session_command("/usr/bin/wpctl", args, WRITE_LIMIT)
}

/// Run `program`, a client of the sound session, with `args`; an error names
/// both when it fails.
pub(super) fn session_command(program: &str, args: &[&str], limit: Duration) -> io::Result<()> {
    let output = BigSubprocessSpec::builder()
        .program(program)
        .args(args)
        .stdout(BigSubprocessOutputMode::Null)
        .allow_list([program])
        .timeout(limit)
        .unix_process_group(true)
        .build()
        .run()
        .map_err(io::Error::other)?;
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "{program} {} {}",
            args.join(" "),
            super::ended(output.status)
        )));
    }
    Ok(())
}

/// The graph as `pw-cli ls Node` renders it.
///
/// `pw-cli ls Node` output can exceed 64 KiB on a busy graph; the shared spec
/// drains stdout/stderr concurrently, avoiding the pipe-fill deadlock.
pub(crate) fn pw_cli_ls_node() -> io::Result<String> {
    let output = BigSubprocessSpec::builder()
        .program("/usr/bin/pw-cli")
        .args(["ls", "Node"])
        .stderr(BigSubprocessOutputMode::Null)
        .allow_list(["/usr/bin/pw-cli"])
        .unix_process_group(true)
        .build()
        .run()
        .map_err(io::Error::other)?;
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "pw-cli ls Node {}",
            super::ended(output.status)
        )));
    }
    if output.stdout_truncated {
        return Err(io::Error::other(
            "pw-cli ls Node printed more than can be read",
        ));
    }
    Ok(output.stdout_lossy())
}

/// The properties of one `pw-cli ls Node` entry read so far.
#[derive(Default)]
struct ListedNode {
    id: Option<u32>,
    name: Option<String>,
    description: Option<String>,
    nick: Option<String>,
    media_class: Option<String>,
}

impl ListedNode {
    /// The real microphone this entry describes, if it is one.
    fn into_source(self) -> Option<Source> {
        let (Some(node_id), Some(node_name), Some(class)) = (self.id, self.name, self.media_class)
        else {
            return None;
        };
        if class != "Audio/Source" || is_virtual_source(&node_name) {
            return None;
        }
        let description = self
            .description
            .or(self.nick)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| node_name.clone());
        Some(Source {
            node_id,
            object_serial: None,
            core_cookie: None,
            node_name,
            description,
        })
    }
}

fn parse_sources(stdout: &str) -> Vec<Source> {
    let mut out = Vec::new();
    let mut node = ListedNode::default();
    for line in stdout.lines() {
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed.strip_prefix("id ") {
            out.extend(std::mem::take(&mut node).into_source());
            let token = rest.split(',').next().unwrap_or("").trim();
            node.id = token.parse().ok();
        } else if let Some(v) = property_value(trimmed, "node.name") {
            node.name = Some(v);
        } else if let Some(v) = property_value(trimmed, "node.description") {
            node.description = Some(v);
        } else if let Some(v) = property_value(trimmed, "node.nick") {
            node.nick = Some(v);
        } else if let Some(v) = property_value(trimmed, "media.class") {
            node.media_class = Some(v);
        }
    }
    out.extend(node.into_source());
    out
}

/// Identify nodes the picker must hide: our virtual endpoints and any
/// pw-loopback monitor port.
pub(super) fn is_virtual_source(node_name: &str) -> bool {
    node_name == EC_SOURCE_NAME
        || node_name == OUTPUT_NODE_NAME
        || node_name.starts_with("input.pw-loopback")
        || node_name.starts_with("output.pw-loopback")
}

fn property_value(line: &str, key: &str) -> Option<String> {
    let after_key = line.strip_prefix(key)?.trim_start();
    let after_eq = after_key.strip_prefix('=')?.trim_start();
    let inside = after_eq.strip_prefix('"')?;
    inside.strip_suffix('"').map(str::to_owned)
}

/// Convenience wrapper for the UI: read sources + the current default
/// id in one pass, logging any errors instead of bubbling them up.
#[must_use]
pub fn snapshot() -> (Vec<Source>, Option<u32>) {
    match super::live::graph_snapshot() {
        Ok(graph) => sources_from_graph(&graph),
        Err(error) => {
            warn!("sources: graph snapshot failed: {error}");
            (Vec::new(), None)
        }
    }
}

/// One coherent JSON snapshot replaces two unrelated process snapshots. The
/// metadata selector rejects ambiguous defaults; a node without generation
/// information can be displayed but cannot authorize an AGC write.
fn sources_from_graph(graph: &[serde_json::Value]) -> (Vec<Source>, Option<u32>) {
    let mut cores = graph
        .iter()
        .filter(|o| o["type"] == "PipeWire:Interface:Core");
    let cookie = cores
        .next()
        .and_then(|o| o["info"]["cookie"].as_u64())
        .and_then(|n| u32::try_from(n).ok());
    let cookie = if cores.next().is_none() { cookie } else { None };
    let refs: Vec<_> = graph.iter().collect();
    let default = crate::services::microphone::default_name(&refs, "default.audio.source");
    let sources: Vec<Source> = graph
        .iter()
        .filter(|o| o["type"] == "PipeWire:Interface:Node")
        .filter_map(|node| graph_source(node, cookie))
        .collect();
    let mut matches = sources
        .iter()
        .filter(|s| Some(s.node_name.as_str()) == default.as_deref());
    let first = matches.next().map(|s| s.node_id);
    let default_id = if matches.next().is_none() {
        first
    } else {
        None
    };
    (sources, default_id)
}

/// The real microphone a graph node describes, if it is one, from the core
/// whose `cookie` it was read under.
fn graph_source(node: &serde_json::Value, cookie: Option<u32>) -> Option<Source> {
    let props = &node["info"]["props"];
    let name = props["node.name"].as_str().filter(|n| !n.is_empty())?;
    if props["media.class"] != "Audio/Source" || is_virtual_source(name) {
        return None;
    }
    let id = node["id"].as_u64().and_then(|n| u32::try_from(n).ok())?;
    let serial = props["object.serial"]
        .as_u64()
        .map(|n| n.to_string())
        .or_else(|| {
            props["object.serial"]
                .as_str()
                .and_then(|s| s.parse::<u64>().ok())
                .map(|n| n.to_string())
        });
    let description = props["node.description"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| props["node.nick"].as_str().filter(|s| !s.is_empty()))
        .unwrap_or(name);
    Some(Source {
        node_id: id,
        node_name: name.to_owned(),
        description: description.to_owned(),
        object_serial: serial,
        core_cookie: cookie,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture() -> &'static str {
        "\tid 67, type PipeWire:Interface:Node/3\n\
         \t\tnode.name = \"alsa_input.lenovo\"\n\
         \t\tnode.description = \"Lenovo FHD Webcam Audio\"\n\
         \t\tmedia.class = \"Audio/Source\"\n\
         \tid 72, type PipeWire:Interface:Node/3\n\
         \t\tnode.name = \"alsa_input.usb-AKG\"\n\
         \t\tnode.description = \"AKG C44-USB Microphone\"\n\
         \t\tnode.nick = \"AKG C44\"\n\
         \t\tmedia.class = \"Audio/Source\"\n\
         \tid 89, type PipeWire:Interface:Node/3\n\
         \t\tnode.name = \"echo-cancel-source\"\n\
         \t\tmedia.class = \"Audio/Source\"\n\
         \tid 94, type PipeWire:Interface:Node/3\n\
         \t\tnode.name = \"input.pw-loopback-1\"\n\
         \t\tmedia.class = \"Audio/Source\"\n\
         \tid 74, type PipeWire:Interface:Node/3\n\
         \t\tnode.name = \"alsa_output.pch\"\n\
         \t\tmedia.class = \"Audio/Sink\"\n"
    }

    #[test]
    fn listing_keeps_real_microphones() {
        let parsed = parse_sources(fixture());
        let names: Vec<_> = parsed.iter().map(|s| s.node_name.as_str()).collect();
        assert_eq!(names, ["alsa_input.lenovo", "alsa_input.usb-AKG"]);
    }

    #[test]
    fn listing_prefers_description_then_nick() {
        let parsed = parse_sources(fixture());
        assert_eq!(parsed[0].description, "Lenovo FHD Webcam Audio");
        assert_eq!(parsed[1].description, "AKG C44-USB Microphone");
    }

    #[test]
    fn listing_falls_back_to_nick() {
        let stdout = "\tid 5, type PipeWire:Interface:Node\n\
                      \t\tnode.name = \"alsa_input.x\"\n\
                      \t\tnode.nick = \"Webcam\"\n\
                      \t\tmedia.class = \"Audio/Source\"\n";
        let parsed = parse_sources(stdout);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].description, "Webcam");
    }

    #[test]
    fn listing_falls_back_to_node_name() {
        let stdout = "\tid 5, type PipeWire:Interface:Node\n\
                      \t\tnode.name = \"alsa_input.x\"\n\
                      \t\tmedia.class = \"Audio/Source\"\n";
        let parsed = parse_sources(stdout);
        assert_eq!(parsed[0].description, "alsa_input.x");
    }

    #[test]
    fn listing_skips_unnamed_node() {
        let stdout = "\tid 5, type PipeWire:Interface:Node\n\
                      \t\tmedia.class = \"Audio/Source\"\n";
        assert_eq!(parse_sources(stdout), []);
    }

    #[test]
    fn default_source_reads_name_field() {
        let stdout = "Found \"settings\" metadata 30\nupdate: id:0 \
                      key:'default.audio.source' value:'{ \"name\": \
                      \"alsa_input.usb-AKG\" }' type:'Spa:String:JSON'\n";
        assert_eq!(
            bigsound_audio::metadata_name(stdout),
            Some("alsa_input.usb-AKG".into())
        );
        // A choice WirePlumber restored at boot, in SPA JSON without a colon.
        let restored = "update: id:0 key:'default.audio.source' \
                        value:'{ \"name\"\"alsa_input.usb-AKG\" }' type:'Spa:String:JSON'\n";
        assert_eq!(
            bigsound_audio::metadata_name(restored),
            Some("alsa_input.usb-AKG".into())
        );
    }

    #[test]
    fn default_source_absent_without_value() {
        assert_eq!(bigsound_audio::metadata_name("nothing here"), None);
    }

    #[test]
    fn non_finite_volume_refused_before_spawning() {
        let source = Source {
            node_id: u32::MAX,
            object_serial: None,
            core_cookie: None,
            node_name: "alsa_input.test".into(),
            description: "test".into(),
        };
        for volume in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(
                set_source_volume(&source, None, volume).unwrap_err().kind(),
                io::ErrorKind::InvalidInput
            );
        }
    }

    /// The canceler heard by `recorders`, each a node's properties, and by
    /// the capture side of a filter whose source node 4 is.
    fn canceler_graph(recorders: &[Value]) -> Vec<Value> {
        let node = |id: usize, props: &Value| json!({"id": id, "type": "PipeWire:Interface:Node", "info": {"props": props}});
        let link = |from: usize, to: usize| {
            json!({"type": "PipeWire:Interface:Link",
                   "info": {"output-node-id": from, "input-node-id": to}})
        };
        let mut graph = vec![
            node(
                1,
                &json!({"node.name": "alsa_input.test", "media.class": "Audio/Source"}),
            ),
            node(
                2,
                &json!({"node.name": EC_SOURCE_NAME, "node.link-group": "echo-cancel-1"}),
            ),
            node(
                3,
                &json!({"node.link-group": "filter-1", "media.class": "Stream/Input/Audio"}),
            ),
            node(
                4,
                &json!({"node.link-group": "filter-1", "media.class": "Audio/Source"}),
            ),
            link(2, 3),
        ];
        for (index, props) in recorders.iter().enumerate() {
            graph.push(node(10 + index, props));
            graph.push(link(2, 10 + index));
        }
        graph
    }

    /// As the routing hook's gate, which leaves the reference unlinked for
    /// what is no recorder.
    #[test]
    fn only_recorders_use_the_canceler() {
        let recorded =
            |graph: &[Value]| canceler_recorded(&node_properties(graph), &node_links(graph));
        let stream = json!({"node.name": "Firefox", "media.class": "Stream/Input/Audio"});
        let mut meter = stream.clone();
        meter["stream.monitor"] = json!(true);
        assert!(!recorded(&[]));
        assert!(!recorded(&canceler_graph(&[])));
        assert!(!recorded(&canceler_graph(std::slice::from_ref(&meter))));
        assert!(recorded(&canceler_graph(&[meter, stream.clone()])));

        for (from, wanted) in [(1, false), (4, true)] {
            let mut graph = canceler_graph(&[]);
            graph.push(
                json!({"id": 10, "type": "PipeWire:Interface:Node", "info": {"props": stream}}),
            );
            graph.push(json!({"type": "PipeWire:Interface:Link",
                              "info": {"output-node-id": from, "input-node-id": 10}}));
            assert_eq!(recorded(&graph), wanted, "{from}");
        }
    }

    fn graph_fixture() -> Vec<serde_json::Value> {
        serde_json::from_value(serde_json::json!([
            {"id":0,"type":"PipeWire:Interface:Core","info":{"cookie":123}},
            {"id":1,"type":"PipeWire:Interface:Metadata","props":{"metadata.name":"default"},
             "metadata":[{"subject":0,"key":"default.audio.source","value":{"name":"alsa_input.test"}}]},
            {"id":7,"type":"PipeWire:Interface:Node","info":{"props":{
                "node.name":"alsa_input.test","media.class":"Audio/Source","object.serial":91}}}
        ])).unwrap()
    }

    #[test]
    fn snapshot_keeps_generation_refuses_duplicates() {
        let mut graph = graph_fixture();
        let (sources, default) = sources_from_graph(&graph);
        assert_eq!(default, Some(7));
        assert_eq!(sources[0].object_serial.as_deref(), Some("91"));
        assert_eq!(sources[0].core_cookie, Some(123));
        let mut replacement = sources[0].clone();
        replacement.object_serial = Some("92".into());
        assert!(!sources[0].same_generation(&replacement));
        replacement = sources[0].clone();
        replacement.core_cookie = Some(124);
        assert!(!sources[0].same_generation(&replacement));
        graph.push(graph[2].clone());
        assert_eq!(sources_from_graph(&graph).1, None);
    }

    #[test]
    fn absent_generation_never_same_source() {
        let mut graph = graph_fixture();
        graph[2]["info"]["props"]["object.serial"] = serde_json::Value::Null;
        let source = sources_from_graph(&graph).0.remove(0);
        assert!(!source.same_generation(&source));
    }
}
