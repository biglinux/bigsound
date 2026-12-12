//! One recording program in Programs, as a card: its icon and name, what
//! it listens to ("Listening to USB microphone", "Recording what plays on
//! Speakers"), the red dot with "Recording", the level of what it
//! reads, "Record from" with the menu of where else it can record from, and
//! the volume of the recording with mute. A program recording more than
//! once is one card, which changes all its recordings together.
use super::Programs;
use super::card::{LEAD_SIZE, card_box, show_level};
use super::route::{self, RouteMenu, Section};
use super::sides::{Moved, Sides};
use crate::layout::{card_head, text};
use crate::meter::{Meter, Size};
use crate::naming::{naming, show_icon};
use crate::tr;
use crate::volume_line::{Change, VolumeLine};
use bigsound_audio::{AudioCommand, GlobalId, Graph, Node, NodeKind, Volume};
use gtk::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Whether `a` and `b` come from one process. Inside a sandbox a program
/// names its process by the sandbox's own numbers, which another sandboxed
/// program can share, so the executable must match too.
pub(super) fn same_process(a: &Node, b: &Node) -> bool {
    a.process_id.is_some() && a.process_id == b.process_id && a.app_binary == b.app_binary
}

/// The recordings of each program, oldest first. One process recording more
/// than once is one program: a call opens the microphone again to measure
/// it, or a second microphone to offer it. A recording that names no process
/// stands alone.
pub(super) fn by_process<'a>(recording: &[&'a Node]) -> Vec<Vec<&'a Node>> {
    let mut programs: Vec<Vec<&Node>> = Vec::new();
    for node in recording {
        let same = programs
            .iter()
            .position(|program| same_process(program[0], node));
        match same {
            Some(index) => programs[index].push(node),
            None => programs.push(vec![node]),
        }
    }
    programs
}

/// Each recording's volume when the card's lands on `target`, from their
/// volumes now: the loudest on it, the others in proportion, so one set
/// quieter stays quieter.
fn levels_for(volumes: &[(GlobalId, f64)], target: f64) -> Vec<(GlobalId, f64)> {
    let loudest = volumes
        .iter()
        .map(|(_, percent)| *percent)
        .fold(0.0, f64::max);
    volumes
        .iter()
        .map(|(node, percent)| {
            let level = if loudest <= 0.0 {
                target
            } else {
                percent * target / loudest
            };
            (*node, level)
        })
        .collect()
}

/// The index in `volume` of the side `moved`, among `shown` channels: by its
/// position where both say theirs, else by index where they count alike.
fn side_of(volume: &Volume, shown: usize, moved: Moved) -> Option<usize> {
    let placed = volume.positions.len() == volume.channels.len();
    if placed && moved.position != 0 {
        return volume
            .positions
            .iter()
            .position(|&each| each == moved.position);
    }
    (volume.channels.len() == shown).then_some(moved.index)
}

/// The volume a card shows for `streams`: the loudest one's, muted only
/// while every one is, since one still hearing is not silence.
fn card_volume(graph: &Graph, streams: &[GlobalId]) -> Option<Volume> {
    let volumes: Vec<&Volume> = streams
        .iter()
        .filter_map(|stream| graph.volume_of(*stream))
        .collect();
    let mut shown = volumes
        .iter()
        .copied()
        .max_by(|left, right| left.percent().total_cmp(&right.percent()))?
        .clone();
    shown.muted = volumes.iter().all(|volume| volume.muted);
    Some(shown)
}

pub(super) struct Recorder {
    pub(super) root: gtk::Box,
    /// The oldest recording, which the card is known by.
    pub(super) node: Rc<Cell<GlobalId>>,
    /// Every recording of the program, oldest first.
    streams: Rc<RefCell<Vec<GlobalId>>>,
    icon: gtk::Image,
    name: gtk::Label,
    /// What it listens to, under its name.
    listening: gtk::Label,
    /// The recording mark's word, which says whether it uses a microphone.
    mark_word: gtk::Label,
    pub(super) meter: Meter,
    /// "Record from" and the volume, side by side or stacked.
    choices: gtk::Box,
    from: Rc<RouteMenu>,
    from_word: gtk::Label,
    /// What the volume is for, over it.
    about: gtk::Label,
    pub(super) volume: Rc<VolumeLine>,
    sides: Rc<Sides>,
    /// The devices its recordings read, for its level.
    sources: RefCell<Vec<GlobalId>>,
    /// The last level read from each of them: the meter shows the loudest.
    peaks: RefCell<Vec<(GlobalId, f32)>>,
}

/// "Recording" of a program that records what plays on an output when
/// `output`, else of one that uses a microphone: a translation may say which.
pub(super) fn recording_word(output: bool) -> String {
    if output {
        gettextrs::pgettext("recording what plays", "Recording")
    } else {
        tr("Recording")
    }
}

/// Whether every recording of `streams` takes what plays on an output.
pub(super) fn records_output(graph: &Graph, streams: &[&Node]) -> bool {
    !streams.is_empty()
        && streams.iter().all(|stream| {
            route::place(graph, stream, true, false)
                .0
                .and_then(|place| graph.node(place.device))
                .is_some_and(|device| device.kind == NodeKind::Sink)
        })
}

/// The red dot and "Recording", at the end of the card's head, and the word.
fn recording_mark() -> (gtk::Box, gtk::Label) {
    let mark = gtk::Box::builder()
        .spacing(10)
        .valign(gtk::Align::Center)
        .build();
    mark.append(
        &gtk::Box::builder()
            .valign(gtk::Align::Center)
            .css_classes(["recording-dot"])
            .build(),
    );
    let word = gtk::Label::builder()
        .label(recording_word(false))
        .css_classes(["caption", "recording-word"])
        .build();
    mark.append(&word);
    (mark, word)
}

/// The button of "Record from" and the word on it, which says where from.
fn from_button() -> (gtk::MenuButton, gtk::Label) {
    let word = gtk::Label::builder()
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .max_width_chars(30)
        .build();
    let content = gtk::Box::builder().spacing(6).build();
    content.append(&word);
    content.append(
        &gtk::Image::builder()
            .icon_name("pan-down-symbolic")
            .accessible_role(gtk::AccessibleRole::Presentation)
            .build(),
    );
    let button = gtk::MenuButton::builder()
        .child(&content)
        .halign(gtk::Align::Start)
        .build();
    (button, word)
}

/// A caption over `control`, in a column.
fn captioned(caption: &gtk::Label, control: &impl IsA<gtk::Widget>) -> gtk::Box {
    let column = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(4)
        .valign(gtk::Align::End)
        .build();
    column.append(caption);
    column.append(control);
    column
}

/// The card's head: the program's icon, its name over what it listens to,
/// and the recording mark, with the mark's word last.
fn head() -> (gtk::Box, gtk::Image, gtk::Label, gtk::Label, gtk::Label) {
    let icon = gtk::Image::builder()
        .pixel_size(LEAD_SIZE)
        .valign(gtk::Align::Center)
        .accessible_role(gtk::AccessibleRole::Presentation)
        .build();
    let name = text(&["heading"]);
    let listening = text(&["caption", "dim-label"]);
    let head = card_head(&icon, &name, &listening);
    let (mark, word) = recording_mark();
    head.append(&mark);
    (head, icon, name, listening, word)
}

impl Recorder {
    pub(super) fn new(page: &Rc<Programs>) -> Rc<Self> {
        let node = Rc::new(Cell::new(0));
        let streams: Rc<RefCell<Vec<GlobalId>>> = Rc::default();
        let (head, icon, name, listening, mark_word) = head();
        let (button, from_word) = from_button();
        let (audio, chosen) = (page.audio.clone(), streams.clone());
        let from = RouteMenu::new(button, move |device| {
            for stream in chosen.borrow().iter() {
                route::send(&audio, *stream, device, true);
            }
        });
        let from_caption = text(&["caption", "dim-label"]);
        from_caption.set_text(&tr("Record from"));
        let about = text(&["caption", "dim-label"]);
        let volume = volume_line(page, &streams);
        let volume_column = captioned(&about, &volume.root);
        volume_column.set_hexpand(true);
        let choices = gtk::Box::builder().spacing(18).build();
        choices.append(&captioned(&from_caption, &from.button));
        choices.append(&volume_column);
        let (audio, balanced) = (page.audio.clone(), streams.clone());
        let sides = Sides::new(move |channels, moved| {
            let Some(owner) = audio.upgrade() else {
                return;
            };
            // Each recording's own channel at the side's position takes the
            // shown level; its other channels stay.
            let writes: Vec<(GlobalId, Vec<f32>)> = {
                let graph = owner.graph();
                balanced
                    .borrow()
                    .iter()
                    .filter_map(|stream| {
                        let volume = graph.as_ref()?.volume_of(*stream)?;
                        let at = side_of(volume, channels.len(), moved)?;
                        let mut own = volume.channels.clone();
                        own[at] = moved.level;
                        Some((*stream, own))
                    })
                    .collect()
            };
            for (node, channels) in writes {
                owner.send(AudioCommand::SetChannels { node, channels });
            }
        });

        // A microphone until the source says otherwise: it warns before it clips.
        let meter = Meter::new(Size::Row, &tr("Silent"));
        let root = card_box();
        root.append(&head);
        root.append(&meter);
        root.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        root.append(&choices);
        root.append(&sides.root);
        let recorder = Rc::new(Recorder {
            root,
            node,
            streams,
            icon,
            name,
            listening,
            mark_word,
            meter,
            choices,
            from,
            from_word,
            about,
            volume,
            sides,
            sources: RefCell::default(),
            peaks: RefCell::default(),
        });
        recorder.set_narrow(page.narrow.get());
        recorder
    }

    /// Show the recordings `streams` of `graph`, oldest first, of the
    /// program `name` with the `icons` it may have, and the `sections` of
    /// where it can record from.
    pub(super) fn show(
        self: &Rc<Self>,
        graph: &Graph,
        streams: &[&Node],
        (name, icons): (&str, &[&str]),
        sections: &[Section],
    ) {
        let ids: Vec<GlobalId> = streams.iter().map(|stream| stream.id).collect();
        self.node.set(ids[0]);
        let label = tr("recording of {program}").replace("{program}", name);
        self.root
            .update_property(&[gtk::accessible::Property::Label(&label)]);
        if self.name.text() != name {
            self.name.set_text(name);
        }
        show_icon(&self.icon, icons);
        let volume = card_volume(graph, &ids);
        self.volume.name(Some(&label));
        self.volume.show(Some(ids[0]), volume.as_ref());
        // One balance for recordings with as many channels, or none.
        let balanced = volume.as_ref().filter(|volume| {
            ids.iter().all(|stream| {
                graph
                    .volume_of(*stream)
                    .is_some_and(|each| each.channels.len() == volume.channels.len())
            })
        });
        self.sides.show(balanced, &label);
        self.meter
            .update_property(&[gtk::accessible::Property::Label(
                &tr("Sound level of {device}").replace("{device}", &label),
            )]);
        self.streams.replace(ids);
        self.show_source(graph, streams, name, sections);
    }

    /// What the recordings of the program `name` read, said under the name
    /// and on "Record from", and what its volume is for.
    fn show_source(
        self: &Rc<Self>,
        graph: &Graph,
        streams: &[&Node],
        name: &str,
        sections: &[Section],
    ) {
        let mut sources: Vec<route::Place> = Vec::new();
        let mut chosen: Vec<String> = Vec::new();
        for stream in streams {
            let (place, pinned) = route::place(graph, stream, true, false);
            if !chosen.contains(&pinned) {
                chosen.push(pinned);
            }
            if let Some(place) = place
                && !sources.iter().any(|each| each.device == place.device)
            {
                sources.push(place);
            }
        }
        let devices: Vec<GlobalId> = sources.iter().map(|place| place.device).collect();
        self.peaks
            .borrow_mut()
            .retain(|(device, _)| devices.contains(device));
        self.sources.replace(devices);
        let monitor = |place: &route::Place| {
            graph
                .node(place.device)
                .is_some_and(|source| source.kind == NodeKind::Sink)
        };
        // What plays on an output peaks near full scale without clipping.
        let output = !sources.is_empty() && sources.iter().all(monitor);
        self.meter.set_played(output);
        self.mark_word.set_text(&recording_word(output));
        let listening = match sources.as_slice() {
            [] => String::new(),
            [one] => {
                let device = graph.node(one.device).map_or_else(
                    || one.naming.name.clone(),
                    |source| naming(graph, source).name,
                );
                if monitor(one) {
                    tr("Recording what plays on {device}").replace("{device}", &device)
                } else {
                    tr("Listening to {microphone}").replace("{microphone}", &device)
                }
            }
            several => {
                let inputs: Vec<&str> = several
                    .iter()
                    .map(|place| place.naming.name.as_str())
                    .collect();
                tr("Recording from more than one input: {inputs}")
                    .replace("{inputs}", &inputs.join(", "))
            }
        };
        if self.listening.text() != listening {
            self.listening.set_text(&listening);
        }
        self.root
            .update_property(&[gtk::accessible::Property::Description(&listening)]);
        let about = if !sources.is_empty() && sources.iter().all(monitor) {
            tr("Volume of this recording · How much {program} hears of what plays")
        } else {
            tr("Volume of this recording · How much {program} hears of you")
        }
        .replace("{program}", name);
        if self.about.text() != about {
            self.about.set_text(&about);
            self.volume
                .scale
                .update_property(&[gtk::accessible::Property::Description(&about)]);
        }
        let from = match sources.as_slice() {
            [] => tr("None"),
            [one] => one.naming.name.clone(),
            _ => tr("More than one input"),
        };
        if self.from_word.text() != from {
            self.from_word.set_text(&from);
        }
        let button = &self.from.button;
        self.from.set_usable(!sources.is_empty());
        let said = tr("Record from: {device}").replace("{device}", &from);
        big_gtk_kit::tooltip::name_control(button, &said);
        // Recordings sent to different places tick no choice.
        let ticked = match chosen.as_slice() {
            [one] => Some(one.as_str()),
            _ => None,
        };
        self.from.show(sections, ticked);
    }

    /// The devices its recordings read.
    pub(super) fn sources(&self) -> Vec<GlobalId> {
        self.sources.borrow().clone()
    }

    /// A reading of `peak` arriving at the device `node`: the meter shows
    /// the loudest device the program reads.
    pub(super) fn level(&self, node: GlobalId, peak: f32) {
        if !self.sources.borrow().contains(&node) {
            return;
        }
        let loudest = {
            let mut peaks = self.peaks.borrow_mut();
            match peaks.iter_mut().find(|(device, _)| *device == node) {
                Some(each) => each.1 = peak,
                None => peaks.push((node, peak)),
            }
            peaks.iter().map(|(_, peak)| *peak).fold(0.0, f32::max)
        };
        show_level(&self.meter, &self.volume, Some(loudest));
    }

    /// Forget the devices not `metered`, and rest the meter when none of
    /// those it reads is.
    pub(super) fn rest_unmetered(&self, metered: impl Fn(GlobalId) -> bool) {
        self.peaks
            .borrow_mut()
            .retain(|(device, _)| metered(*device));
        if !self.sources.borrow().iter().any(|device| metered(*device)) {
            show_level(&self.meter, &self.volume, None);
        }
    }

    /// In a `narrow` page the volume goes under "Record from".
    pub(super) fn set_narrow(&self, narrow: bool) {
        self.choices.set_orientation(if narrow {
            gtk::Orientation::Vertical
        } else {
            gtk::Orientation::Horizontal
        });
    }
}

/// The volume of the card's recordings: each moves with it, in proportion,
/// and mute silences them all.
fn volume_line(page: &Rc<Programs>, streams: &Rc<RefCell<Vec<GlobalId>>>) -> Rc<VolumeLine> {
    let (audio, streams) = (page.audio.clone(), streams.clone());
    VolumeLine::writing(true, move |change| {
        let Some(owner) = audio.upgrade() else {
            return;
        };
        let commands: Vec<AudioCommand> = match change {
            Change::Muted(muted) => streams
                .borrow()
                .iter()
                .map(|node| AudioCommand::SetMuted { node: *node, muted })
                .collect(),
            Change::Volume(target) => {
                let graph = owner.graph();
                let Some(graph) = graph.as_ref() else {
                    return;
                };
                let volumes: Vec<(GlobalId, f64)> = streams
                    .borrow()
                    .iter()
                    .filter_map(|node| {
                        graph
                            .volume_of(*node)
                            .map(|volume| (*node, volume.percent()))
                    })
                    .collect();
                levels_for(&volumes, target)
                    .into_iter()
                    .map(|(node, percent)| AudioCommand::SetVolume { node, percent })
                    .collect()
            }
        };
        for command in commands {
            owner.send(command);
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A side moves the same channel of each recording: found by position
    /// where both say theirs, by index where only the counts match.
    #[test]
    fn side_follows_channel_position() {
        let (fl, fr) = (3, 4);
        let volume = |positions: Vec<u32>| Volume {
            channels: vec![1.0; 2],
            muted: false,
            positions,
        };
        let left = Moved {
            index: 0,
            position: fl,
            level: 0.5,
        };
        assert_eq!(side_of(&volume(vec![fl, fr]), 2, left), Some(0));
        assert_eq!(side_of(&volume(vec![fr, fl]), 2, left), Some(1));
        assert_eq!(side_of(&volume(Vec::new()), 2, left), Some(0));
        assert_eq!(side_of(&volume(Vec::new()), 3, left), None);
    }

    fn recording(id: GlobalId, process: Option<u32>) -> Node {
        Node {
            id,
            process_id: process,
            ..Node::default()
        }
    }

    /// A call that opens two microphones and another program that records:
    /// two programs, each in the order it started.
    #[test]
    fn recordings_join_by_process() {
        let nodes = [
            recording(1, Some(70)),
            recording(2, Some(80)),
            recording(3, Some(70)),
            recording(4, None),
            recording(5, None),
        ];
        let refs: Vec<&Node> = nodes.iter().collect();
        let ids: Vec<Vec<GlobalId>> = by_process(&refs)
            .iter()
            .map(|program| program.iter().map(|node| node.id).collect())
            .collect();
        assert_eq!(ids, [vec![1, 3], vec![2], vec![4], vec![5]]);
    }

    /// Oracle: the loudest takes the target, the others keep their share of
    /// it; recordings all at zero all take it.
    #[test]
    fn card_volume_keeps_proportions() {
        assert_eq!(
            levels_for(&[(1, 80.0), (2, 40.0)], 50.0),
            [(1, 50.0), (2, 25.0)]
        );
        assert_eq!(
            levels_for(&[(1, 0.0), (2, 0.0)], 30.0),
            [(1, 30.0), (2, 30.0)]
        );
    }
}
