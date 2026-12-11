//! Speak's first card: the microphone in use with its device menu over the
//! accent, then whether it is ready with what its level means and the level
//! in blocks, its volume with mute, Even out (the compressor, off at 0 %),
//! and the tiles "Hear my voice", "Adjust volume" and "Equalizer".
use super::{MicrophoneChain, Writer, switch_word};
use crate::audio::Audio;
use crate::client::Client;
use crate::controls::{Slider, Spec, Unit};
use crate::device_head::DeviceHead;
use crate::devices::{self, calibration, listen_back::ListenBack};
use crate::layout::{text, tile_content};
use crate::meter::{Meter, Size};
use crate::naming::naming;
use crate::processing::set_class;
use crate::tr;
use crate::volume_line::VolumeLine;
use bigsound_audio::{GlobalId, Graph, NodeKind};
use bigsound_core::microphone_chains::{COMPRESSOR, COMPRESSOR_INTENSITY};
use bigsound_core::state::State;
use gtk::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

/// How the microphone in use is, as the pill's dot colors it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Readiness {
    Ready,
    Muted,
    Missing,
}

impl Readiness {
    fn class(self) -> &'static str {
        match self {
            Readiness::Ready => "ready",
            Readiness::Muted => "muted",
            Readiness::Missing => "missing",
        }
    }
}

/// The pill: a dot, whether the microphone is ready, and what its level
/// means or why it rests.
struct Pill {
    root: gtk::Box,
    state: gtk::Label,
    detail: gtk::Label,
}

impl Pill {
    fn new() -> Self {
        let dot = gtk::Box::builder()
            .valign(gtk::Align::Center)
            .css_classes(["status-dot"])
            .accessible_role(gtk::AccessibleRole::Presentation)
            .build();
        let state = text(&["status-state"]);
        let detail = text(&[]);
        let root = gtk::Box::builder()
            .spacing(8)
            .valign(gtk::Align::Center)
            .accessible_role(gtk::AccessibleRole::Status)
            .css_classes(["status-pill"])
            .build();
        root.append(&dot);
        root.append(&state);
        root.append(&gtk::Label::new(Some("•")));
        root.append(&detail);
        Pill {
            root,
            state,
            detail,
        }
    }

    fn say(&self, readiness: Readiness, state: &str, detail: &str) {
        for each in [Readiness::Ready, Readiness::Muted, Readiness::Missing] {
            set_class(&self.root, each.class(), each == readiness);
        }
        self.state.set_text(state);
        self.detail.set_text(detail);
        self.root
            .update_property(&[gtk::accessible::Property::Label(&format!(
                "{state}, {detail}"
            ))]);
    }
}

/// A line of the card: `title` at the start, then `control`.
fn line(title: &impl IsA<gtk::Widget>, control: &impl IsA<gtk::Widget>) -> gtk::Box {
    let line = gtk::Box::builder()
        .spacing(16)
        .css_classes(["speak-line"])
        .build();
    line.append(title);
    line.append(control);
    line
}

/// The title of a line, as wide as the widest so their controls align.
fn line_title(words: &str, group: &gtk::SizeGroup) -> gtk::Label {
    let title = gtk::Label::builder().label(words).xalign(0.0).build();
    group.add_widget(&title);
    title
}

/// The ⓘ beside Even out, and what it says.
fn even_out_about() -> gtk::MenuButton {
    let about = text(&[]);
    about.set_max_width_chars(40);
    about.set_text(&tr(
        "Brings loud and quiet speech closer together, as a compressor does. At 0 % it is off.",
    ));
    about.set_margin_top(6);
    about.set_margin_bottom(6);
    about.set_margin_start(6);
    about.set_margin_end(6);
    let button = gtk::MenuButton::builder()
        .icon_name("help-about-symbolic")
        .popover(&gtk::Popover::builder().child(&about).build())
        .valign(gtk::Align::Center)
        .css_classes(["flat", "circular"])
        .build();
    big_gtk_kit::tooltip::name_control(&button, &tr("What Even out does"));
    button
}

/// A tile button showing `icon` over `label`.
fn tile(icon: &impl IsA<gtk::gio::Icon>, label: &str) -> gtk::Button {
    let (content, _) = tile_content(icon, label);
    gtk::Button::builder()
        .child(&content)
        .hexpand(true)
        .css_classes(["tile-button"])
        .build()
}

pub(super) struct MicrophoneCard {
    pub(super) root: gtk::Box,
    head: Rc<DeviceHead>,
    pill: Pill,
    meter: Meter,
    volume: Rc<VolumeLine>,
    /// Even out: the compressor's intensity, off at 0.
    even_out: Rc<Slider>,
    /// Whether the compressor of the chain shown runs.
    compressing: Cell<bool>,
    adjust: gtk::Button,
    listen: Rc<ListenBack>,
    /// The microphone in use: its `node.name` and its name.
    microphone: RefCell<(String, String)>,
    /// The microphone metered now; `None` while nothing records it.
    metered: Cell<Option<GlobalId>>,
    /// The meter at rest says there is no sound service.
    stopped: Cell<bool>,
}

impl MicrophoneCard {
    pub(super) fn new(audio: &Weak<Audio>, client: &Weak<Client>, writer: &Rc<Writer>) -> Rc<Self> {
        let head = DeviceHead::new(NodeKind::Source, None, (audio, client));
        head.tile.set_pixel_size(56);
        head.root.add_css_class("speak-head");
        let pill = Pill::new();
        let meter = Meter::new(Size::Segments, &tr("Microphone not in use now"));
        meter.set_hexpand(true);
        meter.set_halign(gtk::Align::End);
        meter.set_valign(gtk::Align::Center);
        let status = gtk::Box::builder().spacing(16).build();
        status.append(&pill.root);
        status.append(&meter);
        let titles = gtk::SizeGroup::new(gtk::SizeGroupMode::Horizontal);
        let volume = VolumeLine::new(false, audio);
        // The pill says when it is muted; the sidebar and the system menu mute it.
        volume.mute.set_visible(false);
        let volume_line = line(&line_title(&tr("Volume"), &titles), &volume.root);
        let weak_writer = Rc::downgrade(writer);
        let mut spec = Spec::new(
            COMPRESSOR_INTENSITY,
            "",
            "",
            0.0,
            100.0,
            1.0,
            1.0,
            Unit::Percent,
        );
        spec.title = tr("Even out");
        let card_weak: Rc<RefCell<Weak<MicrophoneCard>>> = Rc::default();
        let moved = card_weak.clone();
        let even_out = Slider::new(spec, gtk::Orientation::Horizontal, false, move |slider| {
            if let (Some(card), Some(writer)) = (moved.borrow().upgrade(), weak_writer.upgrade()) {
                card.even_out_moved(&writer, slider);
            }
        });
        even_out.scale.set_hexpand(true);
        let even_title = gtk::Box::builder().spacing(4).build();
        even_title.append(&gtk::Label::new(Some(&tr("Even out"))));
        even_title.append(&even_out_about());
        titles.add_widget(&even_title);
        let even_control = gtk::Box::builder().spacing(10).hexpand(true).build();
        even_control.append(&even_out.scale);
        even_control.append(&even_out.value);
        let even_line = line(&even_title, &even_control);
        // Both sliders end where their numbers, as wide as the widest, start.
        let numbers = gtk::SizeGroup::new(gtk::SizeGroupMode::Horizontal);
        numbers.add_widget(&volume.percent);
        numbers.add_widget(&even_out.value);
        let listen = ListenBack::tile();
        let adjust = tile(
            &gtk::gio::ThemedIcon::new("audio-input-microphone-symbolic"),
            &tr("Adjust volume"),
        );
        let equalizer = tile(
            &crate::targets::equalizer_icon(),
            &gettextrs::pgettext("voice", "Equalizer"),
        );
        equalizer.set_action_name(Some("app.voice-equalizer-view"));
        let tiles = gtk::Box::builder()
            .spacing(12)
            .homogeneous(true)
            .css_classes(["speak-tiles"])
            .build();
        let listened = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .build();
        if let Some((button, said)) = listen.button_parts() {
            button.set_hexpand(true);
            button.set_vexpand(true);
            listened.append(button);
            listened.append(said);
        }
        tiles.append(&listened);
        tiles.append(&adjust);
        tiles.append(&equalizer);
        let body = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["speak-body"])
            .build();
        body.append(&status);
        body.append(&volume_line);
        body.append(
            &volume
                .root
                .next_sibling()
                .unwrap_or_else(|| gtk::Separator::new(gtk::Orientation::Horizontal).upcast()),
        );
        body.append(&even_line);
        body.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        body.append(&tiles);
        let root = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .accessible_role(gtk::AccessibleRole::Group)
            .css_classes(["card", "speak-card"])
            .build();
        root.update_property(&[gtk::accessible::Property::Label(&tr("Microphone in use"))]);
        root.append(&head.root);
        root.append(&body);
        let card = Rc::new(MicrophoneCard {
            root,
            head,
            pill,
            meter,
            volume,
            even_out,
            compressing: Cell::new(false),
            adjust,
            listen,
            microphone: RefCell::default(),
            metered: Cell::new(None),
            stopped: Cell::new(false),
        });
        card_weak.replace(Rc::downgrade(&card));
        let (weak, client) = (Rc::downgrade(&card), client.clone());
        card.adjust.connect_clicked(move |button| {
            if let Some(card) = weak.upgrade() {
                let (name, device) = card.microphone.borrow().clone();
                calibration::open(button, &name, &device, &client);
            }
        });
        card
    }

    /// Even out moved to `slider`'s value: 0 turns the compressor off, and
    /// moving off 0 turns it on at that intensity.
    fn even_out_moved(&self, writer: &Writer, slider: &Slider) {
        let value = slider.scale.value().round();
        let on = value > 0.0;
        if on == self.compressing.get() {
            if on {
                writer.drag(COMPRESSOR_INTENSITY, value.to_string());
            }
            return;
        }
        let mut sets = vec![(COMPRESSOR, switch_word(on))];
        if on {
            sets.push((COMPRESSOR_INTENSITY, value.to_string()));
        }
        if writer.owner().is_some() {
            self.compressing.set(on);
        }
        writer.chain(&slider.scale, sets);
    }

    /// The outputs BigSound's `state` plays on together, which the device menu
    /// keeps for Listen's head.
    pub(super) fn sync(&self, state: &State) {
        self.head.sync(state);
    }

    /// Even out as `chain` has it, moved when the settings are `fresh`.
    pub(super) fn show_chain(&self, chain: Option<&MicrophoneChain>, fresh: bool) {
        self.even_out.offer(chain.is_some());
        let Some(chain) = chain else {
            return;
        };
        self.compressing.set(chain.view.compressor);
        let value = if chain.view.compressor {
            f64::from(chain.view.compressor_intensity)
        } else {
            0.0
        };
        if fresh && !crate::mixer::held(&self.even_out.scale) {
            self.even_out.scale.set_value(value);
        }
    }

    /// The microphone in use in `graph`, or that PipeWire is away.
    pub(super) fn show(self: &Rc<Self>, graph: Option<&Graph>) {
        self.stopped.set(graph.is_none());
        if let Some(graph) = graph {
            self.head.show(graph);
        }
        let in_use = graph.and_then(|graph| graph.default_source().map(|node| (graph, node)));
        let (name, device) = in_use
            .map(|(graph, node)| (node.name.clone(), naming(graph, node).name))
            .unwrap_or_default();
        let meter_name = if in_use.is_some() {
            tr("Sound level of {device}").replace("{device}", &device)
        } else {
            tr("No sound input")
        };
        self.meter
            .update_property(&[gtk::accessible::Property::Label(&meter_name)]);
        self.volume
            .name(in_use.is_some().then_some(device.as_str()));
        self.volume.show(
            in_use.map(|(_, node)| node.id),
            in_use.and_then(|(graph, node)| graph.volume_of(node.id)),
        );
        self.listen
            .show(in_use.is_some().then_some((name.as_str(), device.as_str())));
        self.adjust
            .set_sensitive(in_use.is_some() && !self.volume.muted());
        self.adjust.set_tooltip_text(
            self.volume
                .muted()
                .then(|| tr("Unmute the microphone to adjust its volume"))
                .as_deref(),
        );
        self.microphone.replace((name, device));
        if self.metered.get().is_none() {
            self.meter(None);
        } else {
            self.say();
        }
    }

    /// The microphone worth metering: the one in use while a program
    /// records it, not muted.
    pub(super) fn metered(&self, graph: &Graph) -> Option<GlobalId> {
        self.volume
            .node()
            .filter(|node| devices::recorded(graph, *node) && !self.volume.muted())
    }

    /// The meter rests unless `node` is metered, saying why.
    pub(super) fn meter(&self, node: Option<GlobalId>) {
        self.metered.set(node);
        if node.is_none() {
            self.meter.rest(&tr("Not in use now"));
        }
        self.say();
    }

    /// The pill: how the microphone is, and what the meter says.
    fn say(&self) {
        let (readiness, state) = if self.stopped.get() {
            (Readiness::Missing, tr("No sound service"))
        } else if self.volume.node().is_none() {
            (Readiness::Missing, tr("No input"))
        } else if self.volume.muted() {
            (Readiness::Muted, tr("Muted"))
        } else {
            (Readiness::Ready, tr("Ready"))
        };
        let detail = if readiness == Readiness::Ready {
            self.meter.word()
        } else {
            tr("Not in use now")
        };
        self.pill.say(readiness, &state, &detail);
    }

    /// A reading of the sound arriving at `node`.
    pub(super) fn level(&self, node: GlobalId, peak: f32) {
        if self.metered.get() != Some(node) {
            return;
        }
        let before = self.meter.word();
        self.meter.take(peak);
        if self.meter.word() != before {
            self.say();
        }
    }
}
