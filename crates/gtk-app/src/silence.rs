//! Why there is no sound, read from the graph the window already follows:
//! the one sentence the status card and the sound test say, and the action
//! that fixes it. None of these found, nothing keeps the device in use from
//! being heard but what lies past the computer: the TV, the speaker or the
//! headphones themselves.
use crate::audio::Audio;
use crate::devices::{self, Cause, silent_cards};
use crate::naming::{card_naming, naming};
use crate::tr;
use bigsound_audio::{AudioCommand, GlobalId, Graph, Node, NodeKind};
use gtk::prelude::*;
use std::rc::{Rc, Weak};

/// What a program playing is called, as its strip in Programs names it.
pub type ProgramName = Rc<dyn Fn(&Node) -> String>;

/// Why there is no sound, the first of these that holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Silence {
    /// No sound card or Bluetooth output, and no card a profile would give
    /// one.
    NoOutput,
    /// No output, and the card `card` gives none in its profile: off
    /// ([`Cause::Off`]) or only recording ([`Cause::OtherDirection`]).
    /// Sound outputs's "Cards to check" offers the profile that would.
    CardOff(GlobalId, Cause),
    /// The device in use, `node`, plays where nothing is plugged in.
    Unplugged(GlobalId),
    /// The device in use, `node`, is muted.
    Muted(GlobalId),
    /// The device in use, `node`, is at 0 %.
    Zero(GlobalId),
    /// The one program playing, `stream`, is muted.
    ProgramMuted(GlobalId),
    /// The one program playing, `stream`, is at 0 %.
    ProgramZero(GlobalId),
}

/// Whether `graph` says enough to judge a silence: the first reading after
/// connecting lists the nodes before any of them describes itself, and
/// every server has its driver nodes, so a reading with no node described
/// is one still arriving, not one without devices.
pub fn described(graph: &Graph) -> bool {
    graph.nodes().any(|node| node.described)
}

/// Why there is no sound in `graph`, or `None` when nothing in it explains
/// silence. A default output that is not a sound card or Bluetooth device
/// (a filter, a network sink) is not judged.
pub fn silence(graph: &Graph) -> Option<Silence> {
    let outputs = devices::devices(graph, NodeKind::Sink);
    if outputs.is_empty() {
        let card = silent_cards(graph, NodeKind::Sink)
            .into_iter()
            .find(|silent| matches!(silent.cause, Cause::Off | Cause::OtherDirection));
        return Some(card.map_or(Silence::NoOutput, |silent| {
            Silence::CardOff(silent.card, silent.cause)
        }));
    }
    let in_use = graph.default_sink()?;
    if !outputs.iter().any(|output| output.id == in_use.id) {
        return None;
    }
    let unplugged = silent_cards(graph, NodeKind::Sink)
        .iter()
        .any(|silent| silent.cause == Cause::Unplugged && Some(silent.card) == in_use.device_id);
    if unplugged {
        return Some(Silence::Unplugged(in_use.id));
    }
    if let Some(volume) = graph.volume_of(in_use.id) {
        if volume.muted {
            return Some(Silence::Muted(in_use.id));
        }
        // The number Sound outputs shows rounds to 0 %.
        if volume.percent() < 0.5 {
            return Some(Silence::Zero(in_use.id));
        }
    }
    silent_program(graph)
}

/// The one program playing, when it is muted or at 0 %.
fn silent_program(graph: &Graph) -> Option<Silence> {
    let [program] = crate::programs::playing(graph)[..] else {
        return None;
    };
    let volume = graph.volume_of(program.id)?;
    if volume.muted {
        Some(Silence::ProgramMuted(program.id))
    } else {
        (volume.percent() < 0.5).then_some(Silence::ProgramZero(program.id))
    }
}

/// Where the focus goes in Listen for an action that opens it: the parameter
/// of `app.output-focus`.
pub const FOCUS_VOLUME: &str = "volume";
pub const FOCUS_DEVICES: &str = "devices";
pub const FOCUS_CARDS: &str = "cards";
/// The further settings of the output in use, in Sound outputs.
pub const FOCUS_SETTINGS: &str = "settings";

/// What fixes a silence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fix {
    /// Unmute the node, a device or a program.
    Unmute(GlobalId),
    /// Open Listen with the focus on one of the `FOCUS_*` places.
    Output(&'static str),
    /// Open Devices.
    Cards,
    /// Open Programs.
    Programs,
}

/// A silence in words: the sentence, the action's label, the action's
/// accessible name, and what it does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Said {
    pub sentence: String,
    pub action: String,
    pub action_name: String,
    pub fix: Fix,
}

impl Said {
    /// `sentence`, fixed in Listen with the focus on `focus`: the volume, or
    /// the cards to check in Sound outputs.
    fn open_output(sentence: String, focus: &'static str) -> Self {
        let action = if focus == FOCUS_VOLUME {
            tr("Show the volume")
        } else {
            tr("Check the sound card")
        };
        Said {
            sentence,
            action_name: action.clone(),
            action,
            fix: Fix::Output(focus),
        }
    }

    /// `node`, named `name`, is muted, fixed by unmuting it.
    fn muted(name: &str, node: GlobalId) -> Self {
        let sentence = tr("{program} is muted").replace("{program}", name);
        Said::unmute(sentence, name, node)
    }

    /// `sentence`, fixed by unmuting `node`, named `name`.
    fn unmute(sentence: String, name: &str, node: GlobalId) -> Self {
        Said {
            sentence,
            action: tr("Unmute"),
            action_name: tr("Unmute {name}").replace("{name}", name),
            fix: Fix::Unmute(node),
        }
    }
}

impl Silence {
    /// Say the silence of `graph`, naming a program as `program_name` does.
    pub fn say(self, graph: &Graph, program_name: &dyn Fn(&Node) -> String) -> Said {
        let device = |node: GlobalId| {
            graph
                .node(node)
                .map_or_else(String::new, |node| naming(graph, node).name)
        };
        let (open_output, unmute) = (Said::open_output, Said::unmute);
        match self {
            Silence::NoOutput => Said {
                sentence: tr("No sound device found"),
                action: tr("See the devices"),
                action_name: tr("See the devices"),
                fix: Fix::Cards,
            },
            Silence::CardOff(card, cause) => {
                let name = graph
                    .card(card)
                    .map_or_else(String::new, |card| card_naming(graph, card).name);
                let sentence = if cause == Cause::Off {
                    tr("No sound: the sound card {card} is off")
                } else {
                    tr("No sound: the sound card {card} only records now")
                };
                open_output(sentence.replace("{card}", &name), FOCUS_CARDS)
            }
            Silence::Unplugged(node) => open_output(
                tr("No sound: nothing is plugged in where {device} plays")
                    .replace("{device}", &device(node)),
                FOCUS_CARDS,
            ),
            Silence::Muted(node) => {
                let name = device(node);
                unmute(
                    tr("No sound: {device} is muted").replace("{device}", &name),
                    &name,
                    node,
                )
            }
            Silence::Zero(_) => open_output(tr("No sound: the volume is at 0%"), FOCUS_VOLUME),
            Silence::ProgramMuted(stream) => {
                let name = graph.node(stream).map_or_else(String::new, program_name);
                Said::muted(&name, stream)
            }
            Silence::ProgramZero(stream) => {
                let name = graph.node(stream).map_or_else(String::new, program_name);
                Said {
                    sentence: tr("{program} is at 0%").replace("{program}", &name),
                    action: tr("See the program in Programs"),
                    action_name: tr("See the program in Programs"),
                    fix: Fix::Programs,
                }
            }
        }
    }
}

/// Say what is silent in `graph` while another place plays too: the output in
/// use when it is muted, nothing else of it, its volume being in sight, or the
/// one program playing, silent on every place.
pub fn say_beside_another_place(
    graph: &Graph,
    program_name: &dyn Fn(&Node) -> String,
) -> Option<Said> {
    if let Some(Silence::Muted(node)) = silence(graph) {
        let name = graph.node(node).map(|node| naming(graph, node).name)?;
        return Some(Said::muted(&name, node));
    }
    silent_program(graph).map(|silence| silence.say(graph, program_name))
}

/// The button of a fix, which its owner labels from [`Said`].
pub fn fix_button() -> gtk::Button {
    gtk::Button::builder()
        .valign(gtk::Align::Center)
        .css_classes(["status-fix", "suggested-action"])
        .build()
}

/// Label the fix `button` with the action of `said`, named for a screen
/// reader.
pub fn label_fix(button: &gtk::Button, said: &Said) {
    button.set_label(&said.action);
    // A button names itself after its label by a relation, which outranks
    // a label, so that goes first.
    button.reset_relation(gtk::AccessibleRelation::LabelledBy);
    button.update_property(&[gtk::accessible::Property::Label(&said.action_name)]);
}

/// Carry out `fix` from `widget`, through `audio` for an unmute.
pub fn apply(fix: &Fix, audio: &Weak<Audio>, widget: &impl IsA<gtk::Widget>) {
    match fix {
        Fix::Unmute(node) => {
            if let Some(audio) = audio.upgrade() {
                audio.send(AudioCommand::SetMuted {
                    node: *node,
                    muted: false,
                });
            }
        }
        Fix::Output(focus) => {
            let _ = widget.activate_action("app.output-focus", Some(&focus.to_variant()));
        }
        Fix::Cards => {
            let _ = widget.activate_action("app.cards-view", None);
        }
        Fix::Programs => {
            let _ = widget.activate_action("app.programs-view", None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bigsound_audio::{Availability, Device, Profile, Volume};

    const SPEAKERS: &str = "alsa_output.pci-0000_00_1f.3.analog-stereo";
    const CARD: GlobalId = 40;
    const SINK: GlobalId = 50;
    const GAME: GlobalId = 60;
    const RADIO: GlobalId = 61;

    /// A stereo volume at `percent`, muted or not.
    fn volume(percent: f64, muted: bool) -> Volume {
        Volume {
            channels: vec![Volume::level_of_percent(percent); 2],
            muted,
            positions: vec![3, 4],
        }
    }

    /// An internal card on profile `active`: 0 off, 1 its speakers, 2 the
    /// speakers with nothing plugged in.
    fn card(graph: &mut Graph, active: i32) {
        graph.upsert_device(Device {
            id: CARD,
            bus: Some("pci".into()),
            description: "Áudio interno".into(),
            ..Device::default()
        });
        let profiles = [
            (0, 0, 0, Availability::Yes),
            (1, 1, 6500, Availability::Yes),
            (2, 1, 100, Availability::No),
        ];
        for (index, sinks, priority, available) in profiles {
            graph.upsert_profile(
                CARD,
                Profile {
                    index,
                    name: format!("profile-{index}"),
                    description: format!("profile {index}"),
                    available,
                    priority,
                    sinks,
                    sources: 0,
                    devices: Vec::new(),
                },
            );
        }
        graph.set_active_profile(CARD, active);
    }

    /// The card's speakers in use at `percent`.
    fn speakers(graph: &mut Graph, percent: f64, muted: bool) {
        graph.upsert_node(Node {
            id: SINK,
            kind: NodeKind::Sink,
            name: SPEAKERS.into(),
            label: "Alto-falantes".into(),
            described: true,
            device_id: Some(CARD),
            ..Node::default()
        });
        graph.set_volume(SINK, volume(percent, muted));
        graph.set_default_sink(Some(SPEAKERS.into()));
    }

    /// A program playing at `percent`, muted or not.
    fn program(graph: &mut Graph, id: GlobalId, percent: f64, muted: bool) {
        graph.upsert_node(Node {
            id,
            kind: NodeKind::PlaybackStream,
            name: format!("program-{id}"),
            described: true,
            client_id: Some(1),
            ..Node::default()
        });
        graph.set_volume(id, volume(percent, muted));
    }

    /// A graph of the table: the card's profile, the speakers in use at a
    /// volume and muted or not, and the programs playing, each at its own.
    type Setup = (
        Option<i32>,
        Option<(f64, bool)>,
        &'static [(GlobalId, f64, bool)],
    );

    fn graph_of((profile, in_use, programs): Setup) -> Graph {
        let mut graph = Graph::default();
        if let Some(profile) = profile {
            card(&mut graph, profile);
        }
        if let Some((percent, muted)) = in_use {
            speakers(&mut graph, percent, muted);
        }
        for &(id, percent, muted) in programs {
            program(&mut graph, id, percent, muted);
        }
        graph
    }

    /// Each cause over a graph made for it, and the first that holds when
    /// several do. Oracle: the order in the docs of [`silence`], applied by
    /// hand to each graph.
    #[test]
    fn silence_causes_in_order() {
        use Silence::{CardOff, Muted, NoOutput, ProgramMuted, ProgramZero, Unplugged, Zero};
        let playing = Some((72.0, false));
        let cases: [(&str, Setup, Option<Silence>); 10] = [
            ("no card at all", (None, None, &[]), Some(NoOutput)),
            (
                "card off",
                (Some(0), None, &[]),
                Some(CardOff(CARD, Cause::Off)),
            ),
            (
                "nothing plugged in",
                (Some(2), Some((50.0, false)), &[]),
                Some(Unplugged(SINK)),
            ),
            (
                "muted",
                (Some(1), Some((50.0, true)), &[]),
                Some(Muted(SINK)),
            ),
            (
                "muted at 0 %",
                (Some(1), Some((0.0, true)), &[]),
                Some(Muted(SINK)),
            ),
            (
                "at 0 %",
                (Some(1), Some((0.4, false)), &[]),
                Some(Zero(SINK)),
            ),
            ("all clear", (Some(1), Some((1.0, false)), &[]), None),
            (
                "the one program muted",
                (Some(1), playing, &[(GAME, 100.0, true)]),
                Some(ProgramMuted(GAME)),
            ),
            (
                "the one program at 0 %",
                (Some(1), playing, &[(GAME, 0.0, false)]),
                Some(ProgramZero(GAME)),
            ),
            (
                "another program plays",
                (
                    Some(1),
                    playing,
                    &[(GAME, 0.0, true), (RADIO, 100.0, false)],
                ),
                None,
            ),
        ];
        for (case, setup, expected) in cases {
            assert_eq!(silence(&graph_of(setup)), expected, "{case}");
        }
        // A reading with no node described yet is still arriving.
        assert!(!described(&graph_of((Some(1), None, &[]))));
        assert!(described(&graph_of((Some(1), Some((50.0, false)), &[]))));
        // A default output that is not a device is not judged.
        let mut filtered = graph_of((Some(1), Some((0.0, true)), &[]));
        filtered.set_default_sink(Some("filter-chain".into()));
        assert_eq!(silence(&filtered), None, "the default output not a device");
    }

    #[test]
    fn each_silence_has_its_action() {
        let mut graph = Graph::default();
        card(&mut graph, 1);
        speakers(&mut graph, 50.0, false);
        program(&mut graph, GAME, 100.0, false);
        let name = |_: &Node| String::from("Jogo");
        let fixes = [
            (Silence::NoOutput, Fix::Cards),
            (Silence::CardOff(CARD, Cause::Off), Fix::Output(FOCUS_CARDS)),
            (Silence::Unplugged(SINK), Fix::Output(FOCUS_CARDS)),
            (Silence::Muted(SINK), Fix::Unmute(SINK)),
            (Silence::Zero(SINK), Fix::Output(FOCUS_VOLUME)),
            (Silence::ProgramMuted(GAME), Fix::Unmute(GAME)),
            (Silence::ProgramZero(GAME), Fix::Programs),
        ];
        for (silence, fix) in fixes {
            let said = silence.say(&graph, &name);
            assert_eq!(said.fix, fix, "{silence:?}");
            assert!(!said.sentence.is_empty() && !said.action.is_empty());
        }
        let said = Silence::ProgramMuted(GAME).say(&graph, &name);
        assert_eq!(said.sentence, "Jogo is muted");
    }

    #[test]
    fn silent_program_told_beside_another_place() {
        let fix = |in_use, programs| {
            let graph = graph_of((Some(1), Some(in_use), programs));
            say_beside_another_place(&graph, &|_| String::from("Jogo")).map(|said| said.fix)
        };
        assert_eq!(fix((0.0, false), &[(GAME, 100.0, false)]), None);
        let muted = &[(GAME, 100.0, true)];
        assert_eq!(fix((0.0, false), muted), Some(Fix::Unmute(GAME)));
        assert_eq!(fix((50.0, false), muted), Some(Fix::Unmute(GAME)));
        assert_eq!(fix((50.0, true), muted), Some(Fix::Unmute(SINK)));
    }
}
