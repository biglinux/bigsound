// SPDX-License-Identifier: GPL-3.0-or-later
//! Who is recording, and what each recorder hears: a microphone, or what an
//! output plays.
//!
//! Noise reduction, echo cancellation and equalizers publish a source of their
//! own, so the walk from a recorder goes through them to the source behind and
//! names them on the way: "USB microphone → Noise reduction → Discord".

use crate::graph::{GlobalId, Graph, Node, NodeKind};

/// How far a walk may go before the graph is assumed to be lying. A real chain
/// is two or three hops; ten leaves room for an unusual one and stops a graph
/// with a loop in it.
const DEEPEST: usize = 10;

/// What a recording is of, at the end of its chain.
///
/// Non-exhaustive: a reader that does not know a later variant shows the
/// recording plainly.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Origin {
    /// A real input of this computer: the only origin the microphone indicator
    /// shows.
    Microphone(String),
    /// What something is playing: a sink's monitor, or a stream that asked to
    /// capture a sink. Recording the speakers is not recording the room.
    Monitor(String),
    /// Another program's sound, arriving through the graph.
    Program(String),
    /// A source with nothing recognizable behind it, said as virtual.
    Virtual(String),
    /// Connected to nothing. A stream that has opened and not been wired yet,
    /// which is a normal moment and not an error.
    Nothing,
}

impl Origin {
    /// Whether this is the kind of recording the microphone indicator is for.
    #[must_use]
    pub const fn is_a_microphone(&self) -> bool {
        matches!(self, Self::Microphone(_))
    }

    /// What to call it in one phrase.
    #[must_use]
    pub fn label(&self) -> &str {
        match self {
            Self::Microphone(name) | Self::Monitor(name) | Self::Program(name) => name,
            Self::Virtual(name) => name,
            Self::Nothing => "",
        }
    }
}

/// One program recording something, with the path the sound took to reach it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recording {
    /// The capture stream, as this reading numbered it.
    pub id: GlobalId,
    /// Who is recording, named as a person would name them.
    pub who: String,
    /// What they are recording.
    pub origin: Origin,
    /// The whole path in the order the sound travels, filters included, ending
    /// with the recorder: `["USB microphone", "Noise reduction", "Discord"]`.
    pub chain: Vec<String>,
    /// The node of this computer the sound comes from, past the filters
    /// between: the microphone itself. Two cards of one model have the same
    /// description, so the label does not tell which microphone is recorded.
    pub from: Option<GlobalId>,
}

impl Graph {
    /// Every program recording right now, each with what it is recording.
    ///
    /// Left out:
    /// - the meters of `ours`, by identity: showing a level is not recording;
    /// - nodes with no client, which a PipeWire module made: a filter chain
    ///   holds the microphone open for as long as it is loaded.
    #[must_use]
    pub fn recordings(&self, ours: &crate::Identity) -> Vec<Recording> {
        let mut found: Vec<Recording> = self
            .nodes()
            .filter(|node| {
                node.kind == NodeKind::CaptureStream
                    // Everything below reads a property whose ABSENCE decides
                    // something, and a node that has not described itself yet is
                    // absent in every one of them.
                    && node.described
                    && node.client_id.is_some()
                    // A filter's own input belongs to its link group, whoever
                    // created it: the echo canceler's is a `Stream/Input/Audio`
                    // with a client.
                    && node.link_group.is_none()
                    && !node.is_ours(ours)
                    && node.media_role.as_deref() != Some("monitor")
            })
            .map(|node| {
                let (origin, mut chain, from) = self.walk_back(node);
                chain.push(node.program_name());
                Recording {
                    id: node.id,
                    who: node.program_name(),
                    origin,
                    chain,
                    from,
                }
            })
            .collect();
        // In one order whatever the order of the graph's map.
        found.sort_by(|left, right| left.who.cmp(&right.who).then(left.id.cmp(&right.id)));
        found
    }

    /// Follow the sound back from a recorder to where it comes from: the
    /// origin, the path to it, source first, and the origin's node.
    fn walk_back(&self, recorder: &Node) -> (Origin, Vec<String>, Option<GlobalId>) {
        // A stream that asked for a sink's output has said what it is recording
        // and needs no walk at all: the answer is in the request.
        if recorder.capture_sink {
            let of = self
                .links_into(recorder.id)
                .find_map(|link| self.node(link.output_node))
                .map_or_else(String::new, |node| node.label.clone());
            // A monitor is a recording of something being played, so there is no
            // microphone of ours to name.
            return (Origin::Monitor(of.clone()), vec![of], None);
        }
        let mut entered = Vec::new();
        self.trace_back(recorder.id, &mut entered, DEEPEST)
            .unwrap_or((Origin::Nothing, Vec::new(), None))
    }

    /// Where the sound arriving at `at` comes from, or `None` when nothing
    /// feeds it.
    ///
    /// A mix has several inputs, and a microphone behind any of them wins, so a
    /// recorded microphone is never missed; otherwise the first input answers,
    /// in the order of [`Graph::feeding`]. `entered` holds the most depth each
    /// node was entered with: a node is entered again only with more, so a
    /// branch that reaches a shared filter after a longer one still looks
    /// behind it, and a cycle ends.
    fn trace_back(
        &self,
        at: GlobalId,
        entered: &mut Vec<(GlobalId, usize)>,
        depth: usize,
    ) -> Option<(Origin, Vec<String>, Option<GlobalId>)> {
        if depth == 0 {
            return None;
        }
        // A filter's several nodes are one hop: the sound goes in one and comes
        // out another with no link between them, so the whole group's inputs
        // are this one's.
        let family = self.link_family(at);
        for &member in &family {
            enter(entered, member, depth);
        }
        let mut first = None;
        for link in self.feeding(&family) {
            let Some(node) = self.node(link.output_node) else {
                continue;
            };
            let label = node.label.clone();
            let found = if self.port(link.output_port).is_some_and(|port| port.monitor) {
                // A monitor port is the answer whatever the node on the other
                // side calls itself: this is a recording of something being played.
                (Origin::Monitor(label.clone()), vec![label], None)
            } else {
                match node.kind {
                    // A source with a card behind it is a real input of this
                    // computer.
                    NodeKind::Source if node.device_id.is_some() => (
                        Origin::Microphone(label.clone()),
                        vec![label],
                        Some(node.id),
                    ),
                    // One application receiving another is not a microphone of
                    // ours. A playback stream in a link group is the far side
                    // of a loopback, and the walk goes on to what feeds it.
                    NodeKind::PlaybackStream if node.link_group.is_none() => {
                        (Origin::Program(label.clone()), vec![label], None)
                    }
                    // Anything else is on the way: a filter chain's source, a
                    // loopback, a virtual device. Where the graph ends, the
                    // last node seen is the answer, said as virtual.
                    _ if !enter(entered, node.id, depth - 1) => continue,
                    _ => match self.trace_back(node.id, entered, depth - 1) {
                        Some((origin, mut chain, from)) => {
                            chain.push(label);
                            (origin, chain, from)
                        }
                        None => (Origin::Virtual(label.clone()), vec![label], None),
                    },
                }
            };
            if found.0.is_a_microphone() {
                return Some(found);
            }
            first.get_or_insert(found);
        }
        first
    }

    /// The links into any node of `family`, in the order the walk tries them:
    /// the real inputs, then the monitors, each by id so that two readings
    /// agree.
    ///
    /// An echo canceler has two inputs, the microphone it cleans and the
    /// monitor of an output, and the monitor may have the lower id. A filter
    /// fed by both is cleaning a microphone.
    fn feeding(&self, family: &[GlobalId]) -> Vec<&crate::graph::Link> {
        let mut feeding: Vec<&crate::graph::Link> = family
            .iter()
            .flat_map(|node| self.links_into(*node))
            .collect();
        feeding.sort_by_key(|link| {
            let reference = self.port(link.output_port).is_some_and(|port| port.monitor);
            (reference, link.output_node, link.id)
        });
        feeding
    }
}

impl Graph {
    /// Every node that is part of the same published thing as this one: the
    /// members of its `node.link-group`, or just itself.
    fn link_family(&self, node: GlobalId) -> Vec<GlobalId> {
        let Some(group) = self.node(node).and_then(|node| node.link_group.clone()) else {
            return vec![node];
        };
        let mut family: Vec<GlobalId> = self
            .nodes()
            .filter(|other| other.link_group.as_deref() == Some(group.as_str()))
            .map(|other| other.id)
            .collect();
        family.sort_unstable();
        family
    }
}

/// Record that the walk enters `node` with `depth` left; false when it was
/// already entered with as much.
fn enter(entered: &mut Vec<(GlobalId, usize)>, node: GlobalId, depth: usize) -> bool {
    match entered.iter_mut().find(|(id, _)| *id == node) {
        Some((_, most)) if *most >= depth => false,
        Some((_, most)) => {
            *most = depth;
            true
        }
        None => {
            entered.push((node, depth));
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{Link, Port, PortDirection};

    const OURS: &crate::Identity = &crate::TEST_PROGRAM;

    fn node(id: GlobalId, kind: NodeKind, label: &str) -> Node {
        Node {
            id,
            kind,
            name: String::from(label),
            label: String::from(label),
            client_id: Some(900),
            // Described, as every node is by the time anything asks about it:
            // the untold case has a test of its own below.
            described: true,
            ..Node::default()
        }
    }

    /// Wire `from` into `to`, through a monitor port when asked.
    fn wire(graph: &mut Graph, from: GlobalId, to: GlobalId, monitor: bool) {
        let out = from * 100 + to;
        let into = out + 1;
        graph.upsert_port(Port {
            id: out,
            node_id: from,
            direction: PortDirection::Output,
            monitor,
            channel: None,
        });
        graph.upsert_port(Port {
            id: into,
            node_id: to,
            direction: PortDirection::Input,
            monitor: false,
            channel: None,
        });
        graph.upsert_link(Link {
            id: out + 2,
            output_node: from,
            output_port: out,
            input_node: to,
            input_port: into,
        });
    }

    fn device(id: GlobalId, label: &str) -> Node {
        Node {
            device_id: Some(1),
            ..node(id, NodeKind::Source, label)
        }
    }

    /// Mic → app. The plain case, and the sentence the indicator is for.
    #[test]
    fn direct_microphone_is_a_microphone() {
        let mut graph = Graph::default();
        graph.upsert_node(device(1, "Microfone USB"));
        graph.upsert_node(node(2, NodeKind::CaptureStream, "Discord"));
        wire(&mut graph, 1, 2, false);

        let recordings = graph.recordings(OURS);
        assert_eq!(recordings.len(), 1);
        assert_eq!(
            recordings[0].origin,
            Origin::Microphone(String::from("Microfone USB"))
        );
        assert!(recordings[0].origin.is_a_microphone());
        assert_eq!(recordings[0].chain, vec!["Microfone USB", "Discord"]);
    }

    /// A mix of a program and the microphone, built from loopbacks for a
    /// recorder: the microphone is being recorded, whichever leg comes first.
    #[test]
    fn mixed_microphone_is_a_microphone() {
        // Each leg and the bus are loopbacks: a capture side and a playback side
        // sharing a group, as `pw-loopback` builds them.
        let looped = |id, kind, label: &str, group: &str| Node {
            link_group: Some(String::from(group)),
            ..node(id, kind, label)
        };
        let mut graph = Graph::default();
        graph.upsert_node(node(1, NodeKind::PlaybackStream, "Spotify"));
        graph.upsert_node(looped(3, NodeKind::CaptureStream, "send Spotify", "a"));
        graph.upsert_node(looped(30, NodeKind::PlaybackStream, "send Spotify", "a"));
        graph.upsert_node(device(4, "Microfone USB"));
        graph.upsert_node(looped(
            6,
            NodeKind::CaptureStream,
            "send Microfone USB",
            "b",
        ));
        graph.upsert_node(looped(
            60,
            NodeKind::PlaybackStream,
            "send Microfone USB",
            "b",
        ));
        graph.upsert_node(looped(5, NodeKind::CaptureStream, "Áudio para OBS", "c"));
        graph.upsert_node(looped(50, NodeKind::Source, "Áudio para OBS", "c"));
        graph.upsert_node(node(9, NodeKind::CaptureStream, "OBS"));
        wire(&mut graph, 1, 3, false);
        wire(&mut graph, 30, 5, false);
        wire(&mut graph, 4, 6, false);
        wire(&mut graph, 60, 5, false);
        wire(&mut graph, 50, 9, false);

        let recordings = graph.recordings(OURS);
        assert_eq!(recordings.len(), 1, "the mix's own legs are not recorders");
        assert_eq!(
            recordings[0].origin,
            Origin::Microphone(String::from("Microfone USB"))
        );
        assert_eq!(recordings[0].from, Some(4));
        assert_eq!(
            recordings[0].chain,
            vec![
                "Microfone USB",
                "send Microfone USB",
                "Áudio para OBS",
                "OBS"
            ]
        );

        // Without the microphone the program is the origin, under its own name.
        graph.remove(4);
        assert_eq!(
            graph.recordings(OURS)[0].origin,
            Origin::Program(String::from("Spotify"))
        );
    }

    /// EasyEffects → app: the filter is named on the way, and the origin is the
    /// microphone behind it.
    #[test]
    fn filter_is_on_the_path() {
        let mut graph = Graph::default();
        graph.upsert_node(device(1, "Microfone USB"));
        graph.upsert_node(node(2, NodeKind::Source, "Redução de ruído"));
        graph.upsert_node(node(3, NodeKind::CaptureStream, "Discord"));
        wire(&mut graph, 1, 2, false);
        wire(&mut graph, 2, 3, false);

        let recordings = graph.recordings(OURS);
        assert_eq!(recordings.len(), 1, "one recorder, not one per hop");
        assert_eq!(
            recordings[0].origin,
            Origin::Microphone(String::from("Microfone USB"))
        );
        assert_eq!(
            recordings[0].chain,
            vec!["Microfone USB", "Redução de ruído", "Discord"]
        );
    }

    /// Two filters, one after the other.
    #[test]
    fn nested_filters_are_named_in_passing() {
        let mut graph = Graph::default();
        graph.upsert_node(device(1, "Microfone interno"));
        graph.upsert_node(node(2, NodeKind::Other, "echo-cancel"));
        graph.upsert_node(node(3, NodeKind::Source, "mic-biglinux"));
        graph.upsert_node(node(4, NodeKind::CaptureStream, "Zoom"));
        wire(&mut graph, 1, 2, false);
        wire(&mut graph, 2, 3, false);
        wire(&mut graph, 3, 4, false);

        let found = &graph.recordings(OURS)[0];
        assert_eq!(
            found.origin,
            Origin::Microphone(String::from("Microfone interno"))
        );
        assert_eq!(
            found.chain,
            vec!["Microfone interno", "echo-cancel", "mic-biglinux", "Zoom"]
        );
    }

    /// Monitor sink → app. Recording the speakers is not
    /// recording the room, and the indicator must not say it is.
    #[test]
    fn monitor_port_means_the_speakers() {
        let mut graph = Graph::default();
        graph.upsert_node(node(1, NodeKind::Sink, "Alto-falantes"));
        graph.upsert_node(node(2, NodeKind::CaptureStream, "OBS Studio"));
        wire(&mut graph, 1, 2, true);

        let found = &graph.recordings(OURS)[0];
        assert_eq!(found.origin, Origin::Monitor(String::from("Alto-falantes")));
        assert!(!found.origin.is_a_microphone());
    }

    /// A stream that asked for a sink's output has said what it is recording,
    /// and the answer needs no walk.
    #[test]
    fn sink_capture_request_needs_no_walk() {
        let mut graph = Graph::default();
        let mut recorder = node(2, NodeKind::CaptureStream, "OBS Studio");
        recorder.capture_sink = true;
        graph.upsert_node(node(1, NodeKind::Sink, "Fones"));
        graph.upsert_node(recorder);
        wire(&mut graph, 1, 2, false);

        let found = &graph.recordings(OURS)[0];
        assert_eq!(found.origin, Origin::Monitor(String::from("Fones")));
    }

    /// App → mix → OBS. One program receiving another is a recording of a
    /// program, not of a person.
    #[test]
    fn program_upstream_is_named() {
        let mut graph = Graph::default();
        graph.upsert_node(node(1, NodeKind::PlaybackStream, "Firefox"));
        graph.upsert_node(node(2, NodeKind::Source, "Mixagem virtual"));
        graph.upsert_node(node(3, NodeKind::CaptureStream, "OBS Studio"));
        wire(&mut graph, 1, 2, false);
        wire(&mut graph, 2, 3, false);

        let found = &graph.recordings(OURS)[0];
        assert_eq!(found.origin, Origin::Program(String::from("Firefox")));
        assert!(!found.origin.is_a_microphone());
    }

    /// A virtual source with nothing behind it is said as what it is.
    #[test]
    fn bare_source_is_virtual() {
        let mut graph = Graph::default();
        graph.upsert_node(node(1, NodeKind::Source, "EasyEffects Source"));
        graph.upsert_node(node(2, NodeKind::CaptureStream, "Audacity"));
        wire(&mut graph, 1, 2, false);

        let found = &graph.recordings(OURS)[0];
        assert_eq!(
            found.origin,
            Origin::Virtual(String::from("EasyEffects Source"))
        );
    }

    /// A recorder wired to nothing yet is a normal moment, not an error.
    #[test]
    fn a_recorder_connected_to_nothing_says_so() {
        let mut graph = Graph::default();
        graph.upsert_node(node(1, NodeKind::CaptureStream, "Audacity"));
        let found = &graph.recordings(OURS)[0];
        assert_eq!(found.origin, Origin::Nothing);
        assert_eq!(found.chain, vec!["Audacity"]);
    }

    /// A source heard both directly and through a filter on its monitor
    /// port: the direct link still names the microphone.
    #[test]
    fn monitor_leg_keeps_direct_microphone() {
        let mut graph = Graph::default();
        graph.upsert_node(device(10, "Microfone USB"));
        graph.upsert_node(node(2, NodeKind::Other, "Filtro"));
        graph.upsert_node(node(3, NodeKind::CaptureStream, "OBS"));
        wire(&mut graph, 10, 2, true);
        wire(&mut graph, 2, 3, false);
        wire(&mut graph, 10, 3, false);

        let found = &graph.recordings(OURS)[0];
        assert_eq!(
            found.origin,
            Origin::Microphone(String::from("Microfone USB"))
        );
    }

    /// A filter first reached at the end of a long branch is entered again
    /// from a short one, where the microphone behind it is within reach.
    #[test]
    fn shared_filter_reached_again_closer() {
        let mut graph = Graph::default();
        let recorder = 100;
        let shared = 50;
        graph.upsert_node(device(60, "Microfone USB"));
        graph.upsert_node(node(shared, NodeKind::Other, "Filtro"));
        graph.upsert_node(node(recorder, NodeKind::CaptureStream, "Gravador"));
        wire(&mut graph, 60, shared, false);
        // The long branch takes every hop but the last before it reaches the
        // filter, and has the lower ids, so the walk tries it first.
        let long = GlobalId::try_from(DEEPEST - 1).unwrap();
        for hop in 1..=long {
            graph.upsert_node(node(hop, NodeKind::Other, "Mixagem"));
            let into = if hop == 1 { recorder } else { hop - 1 };
            wire(&mut graph, hop, into, false);
        }
        wire(&mut graph, shared, long, false);
        wire(&mut graph, shared, recorder, false);

        let found = &graph.recordings(OURS)[0];
        assert_eq!(
            found.origin,
            Origin::Microphone(String::from("Microfone USB"))
        );
        assert_eq!(found.chain, vec!["Microfone USB", "Filtro", "Gravador"]);
    }

    /// The walk ends on a cycle.
    #[test]
    fn cycle_walk_terminates() {
        let mut graph = Graph::default();
        graph.upsert_node(node(1, NodeKind::Other, "A"));
        graph.upsert_node(node(2, NodeKind::Other, "B"));
        graph.upsert_node(node(3, NodeKind::CaptureStream, "Gravador"));
        wire(&mut graph, 1, 2, false);
        wire(&mut graph, 2, 1, false);
        wire(&mut graph, 2, 3, false);

        let found = &graph.recordings(OURS)[0];
        assert!(found.chain.len() <= DEEPEST + 1, "{:?}", found.chain);
    }

    /// The two exclusions, and both were real: our own meter would light the
    /// indicator from the very screen showing the level, and the filter that
    /// holds the microphone open all session would light it forever.
    #[test]
    fn own_meters_and_clientless_are_excluded() {
        let mut graph = Graph::default();
        graph.upsert_node(device(1, "Microfone"));

        let mut ours = node(2, NodeKind::CaptureStream, "Medidor");
        ours.app_id = Some(String::from(OURS.app_id));
        graph.upsert_node(ours);
        wire(&mut graph, 1, 2, false);

        let mut filter = node(3, NodeKind::CaptureStream, "mic-biglinux");
        filter.client_id = None;
        graph.upsert_node(filter);
        wire(&mut graph, 1, 3, false);

        let mut marked = node(4, NodeKind::CaptureStream, "Espectro");
        marked.media_role = Some(String::from("monitor"));
        graph.upsert_node(marked);
        wire(&mut graph, 1, 4, false);

        assert!(graph.recordings(OURS).is_empty());
    }

    /// An echo canceler as `pw-dump` reports it: it reads the microphone on one
    /// node and publishes a source on another, joined by `node.link-group` and
    /// by no link. The walk crosses the group, and the canceler's own input is
    /// no recorder.
    #[test]
    fn link_group_bridges_to_microphone() {
        let mut graph = Graph::default();
        graph.upsert_node(device(77, "AKG C44-USB Microphone"));

        let group = String::from("echo-cancel-1967-21");
        let mut reads_the_mic = node(44, NodeKind::CaptureStream, "Echo-Cancel Capture");
        reads_the_mic.link_group = Some(group.clone());
        let mut published = node(45, NodeKind::Source, "BigLinux Echo-Cancelled Mic");
        published.link_group = Some(group);
        graph.upsert_node(reads_the_mic);
        graph.upsert_node(published);
        graph.upsert_node(node(50, NodeKind::CaptureStream, "Discord"));

        wire(&mut graph, 77, 44, false);
        // Nothing joins 44 to 45 in the graph, exactly as measured.
        wire(&mut graph, 45, 50, false);

        let recordings = graph.recordings(OURS);
        assert_eq!(
            recordings.len(),
            1,
            "the canceler is not a second recorder: {:?}",
            recordings
                .iter()
                .map(|found| &found.who)
                .collect::<Vec<_>>()
        );
        assert_eq!(recordings[0].who, "Discord");
        assert_eq!(
            recordings[0].origin,
            Origin::Microphone(String::from("AKG C44-USB Microphone")),
            "the walk crossed the filter by its group"
        );
        // The filter is named once, by the source it publishes, which is the
        // name the person chose it under.
        assert_eq!(
            recordings[0].chain,
            vec![
                "AKG C44-USB Microphone",
                "BigLinux Echo-Cancelled Mic",
                "Discord"
            ]
        );
    }

    /// The echo canceler's reference, the monitor of an output, has a lower
    /// node id than the microphone it cleans.
    #[test]
    fn echo_reference_is_excluded() {
        let mut graph = Graph::default();
        // The sink whose monitor is the reference, on the lower id.
        graph.upsert_node(node(60, NodeKind::Sink, "Áudio interno Estéreo"));
        graph.upsert_node(device(77, "AKG C44-USB Microphone"));

        let group = String::from("echo-cancel-1967-21");
        let mut reads_the_mic = node(59, NodeKind::CaptureStream, "Echo-Cancel Capture");
        reads_the_mic.link_group = Some(group.clone());
        let mut reads_the_room = node(153, NodeKind::Sink, "Echo-Cancel Sink");
        reads_the_room.link_group = Some(group.clone());
        let mut published = node(154, NodeKind::Source, "BigLinux Echo-Cancelled Mic");
        published.link_group = Some(group);
        graph.upsert_node(reads_the_mic);
        graph.upsert_node(reads_the_room);
        graph.upsert_node(published);
        graph.upsert_node(node(200, NodeKind::CaptureStream, "pw-record"));

        wire(&mut graph, 60, 153, true);
        wire(&mut graph, 77, 59, false);
        wire(&mut graph, 154, 200, false);

        let recordings = graph.recordings(OURS);
        assert_eq!(recordings.len(), 1, "{recordings:?}");
        assert_eq!(
            recordings[0].origin,
            Origin::Microphone(String::from("AKG C44-USB Microphone")),
            "the monitor leg is the echo reference; the microphone is the subject"
        );
        assert!(
            recordings[0].origin.is_a_microphone(),
            "and this is the boolean the microphone indicator is"
        );
    }

    /// With a monitor and nothing else the monitor is the answer: recording the
    /// speakers is not recording the room.
    #[test]
    fn lone_monitor_leg_is_speakers() {
        let mut graph = Graph::default();
        graph.upsert_node(node(1, NodeKind::Sink, "Alto-falantes"));
        graph.upsert_node(node(2, NodeKind::Other, "filtro"));
        graph.upsert_node(node(3, NodeKind::CaptureStream, "OBS Studio"));
        wire(&mut graph, 1, 2, true);
        wire(&mut graph, 2, 3, false);

        let found = &graph.recordings(OURS)[0];
        assert_eq!(found.origin, Origin::Monitor(String::from("Alto-falantes")));
        assert!(!found.origin.is_a_microphone());
    }

    /// The registry announces a stream a roundtrip before its properties
    /// arrive, and every exclusion reads a property: a node not described yet
    /// is not a recorder.
    #[test]
    fn undescribed_node_is_skipped() {
        let mut graph = Graph::default();
        graph.upsert_node(device(1, "Microfone"));
        let mut arriving = node(2, NodeKind::CaptureStream, "Discord");
        arriving.described = false;
        graph.upsert_node(arriving);
        wire(&mut graph, 1, 2, false);
        assert!(graph.recordings(OURS).is_empty());

        // And the moment it does describe itself, it is judged.
        let mut told = node(2, NodeKind::CaptureStream, "Discord");
        told.described = true;
        graph.upsert_node(told);
        assert_eq!(graph.recordings(OURS).len(), 1);
    }

    /// Two programs on the same microphone are two recordings, in a stable
    /// order.
    #[test]
    fn recorders_keep_a_stable_order() {
        let mut graph = Graph::default();
        graph.upsert_node(device(1, "Microfone"));
        graph.upsert_node(node(2, NodeKind::CaptureStream, "Zoom"));
        graph.upsert_node(node(3, NodeKind::CaptureStream, "Discord"));
        wire(&mut graph, 1, 2, false);
        wire(&mut graph, 1, 3, false);

        let recordings = graph.recordings(OURS);
        let names: Vec<&str> = recordings.iter().map(|found| found.who.as_str()).collect();
        assert_eq!(names, vec!["Discord", "Zoom"]);
    }
}
