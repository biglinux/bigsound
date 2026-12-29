//! Speak's first card: the microphone in use with its device menu over the
//! accent, then whether it is ready with what its level means and the level
//! in blocks, its volume with mute and whether it follows the voice, Even out
//! (the compressor, off at 0 %),
//! and the tiles "Hear my voice", "Adjust volume" and "Equalizer".
use super::{ECHO_OFF, MicrophoneChain, Writer, switch_word};
use crate::audio::Audio;
use crate::client::{Client, Command, send};
use crate::controls::{Slider, Spec, Unit};
use crate::device_card::{
    Pill, Readiness, in_use_card, line, line_title, status_line, tile, tiles,
};
use crate::device_head::DeviceHead;
use crate::devices::{
    calibration,
    listen_back::{ListenBack, PlayedBack},
};
use crate::layout::text;
use crate::meter::{Meter, Size};
use crate::naming::naming;
use crate::tr;
use crate::volume_line::VolumeLine;
use bigsound_audio::{GlobalId, Graph, NodeKind};
use bigsound_core::microphone_chains::{COMPRESSOR, COMPRESSOR_INTENSITY, Owner};
use bigsound_core::microphone_leveling::Leveling;
use bigsound_core::state::State;
use gtk::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

/// The ⓘ beside Even out, and what it says.
fn even_out_about() -> gtk::MenuButton {
    let about = text(&[]);
    about.set_max_width_chars(40);
    about.set_text(&tr(
        "Brings your voice to the ideal volume, as on the radio: raises it when it is low and lowers it when it is loud. At 0% it is off.",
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

pub(super) struct MicrophoneCard {
    pub(super) root: gtk::Box,
    head: Rc<DeviceHead>,
    pill: Pill,
    meter: Meter,
    volume: Rc<VolumeLine>,
    /// The volume follows the voice, whichever filters are on.
    automatic: gtk::Switch,
    /// Even out: the compressor's intensity, off at 0.
    even_out: Rc<Slider>,
    /// Whether the compressor of the chain shown runs, and whose chain that is.
    compressing: Cell<bool>,
    compressing_of: RefCell<Option<Owner>>,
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
    pub(super) fn new(
        audio: &Weak<Audio>,
        client: &Weak<Client>,
        writer: &Rc<Writer>,
        played: &Rc<PlayedBack>,
    ) -> Rc<Self> {
        let head = DeviceHead::new(NodeKind::Source, (audio, client));
        let pill = Pill::new();
        let meter = Meter::new(Size::Segments, &tr("Microphone not in use now"));
        meter.set_valign(gtk::Align::Center);
        let status = status_line(&pill, &meter);
        let titles = gtk::SizeGroup::new(gtk::SizeGroupMode::Horizontal);
        let volume = VolumeLine::new(false, audio);
        let volume_line = line(&line_title(&tr("Volume"), &titles), &volume.root);
        let automatic = gtk::Switch::builder().valign(gtk::Align::Center).build();
        let automatic_words = tr("Adjust the volume automatically");
        automatic.update_property(&[gtk::accessible::Property::Label(&automatic_words)]);
        let automatic_title = gtk::Label::builder()
            .label(automatic_words)
            .xalign(0.0)
            .hexpand(true)
            .wrap(true)
            .build();
        let kept = gtk::Label::builder()
            .label(calibration::timbre_notice())
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .css_classes(["dim-label", "caption"])
            .build();
        automatic
            .bind_property("active", &kept, "visible")
            .sync_create()
            .build();
        let automatic_words = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .hexpand(true)
            .build();
        automatic_words.append(&automatic_title);
        automatic_words.append(&kept);
        let automatic_line = line(&automatic_words, &automatic);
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
        let listen = ListenBack::tile(played);
        let adjust = tile(
            &gtk::gio::ThemedIcon::new("audio-input-microphone-symbolic"),
            &tr("Adjust volume"),
        );
        let equalizer = tile(
            &crate::targets::equalizer_icon(),
            &gettextrs::pgettext("voice", "Equalizer"),
        );
        equalizer.set_action_name(Some("app.voice-equalizer-view"));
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
        let root = in_use_card(
            &tr("Microphone in use"),
            &head.root,
            &[
                status.upcast_ref(),
                volume_line.upcast_ref(),
                automatic_line.upcast_ref(),
                gtk::Separator::new(gtk::Orientation::Horizontal).upcast_ref(),
                even_line.upcast_ref(),
                gtk::Separator::new(gtk::Orientation::Horizontal).upcast_ref(),
                tiles(&[
                    listened.upcast_ref(),
                    adjust.upcast_ref(),
                    equalizer.upcast_ref(),
                ])
                .upcast_ref(),
            ],
        );
        let card = Rc::new(MicrophoneCard {
            root,
            head,
            pill,
            meter,
            volume,
            automatic,
            even_out,
            compressing: Cell::new(false),
            compressing_of: RefCell::default(),
            adjust,
            listen,
            microphone: RefCell::default(),
            metered: Cell::new(None),
            stopped: Cell::new(false),
        });
        card_weak.replace(Rc::downgrade(&card));
        let (weak, adjusted) = (Rc::downgrade(&card), client.clone());
        card.adjust.connect_clicked(move |button| {
            if let Some(card) = weak.upgrade() {
                let (name, device) = card.microphone.borrow().clone();
                calibration::open(button, &name, &device, &adjusted);
            }
        });
        let (weak, client) = (Rc::downgrade(&card), client.clone());
        let writer = Rc::downgrade(writer);
        card.automatic.connect_active_notify(move |automatic| {
            if let (Some(card), Some(writer)) = (weak.upgrade(), writer.upgrade())
                && !writer.updating.get()
            {
                let microphone = card.microphone.borrow().0.clone();
                let command = Command::AutomaticVolume(microphone, automatic.is_active());
                send(&client, automatic, command);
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
        // With the app's filters off it showed 0: moving it turns them on,
        // as the other filters do.
        let asleep = writer
            .chain
            .borrow()
            .as_ref()
            .filter(|chain| on && !chain.filters_on && writer.owner().is_some())
            .cloned();
        if let Some(chain) = asleep {
            chain.wake(&writer.client, &slider.scale, COMPRESSOR, ECHO_OFF);
        }
        writer.chain(&slider.scale, sets);
    }

    /// The outputs BigSound's `state` plays on together, which the device menu
    /// keeps for Listen's head.
    pub(super) fn sync(&self, state: &State) {
        self.head.sync(state);
    }

    /// Even out as `chain` has it, moved when the settings are `fresh`; a
    /// `settled` state, read once every write ended, is what compresses.
    pub(super) fn show_chain(&self, chain: Option<&MicrophoneChain>, fresh: bool, settled: bool) {
        self.even_out.offer(chain.is_some());
        let Some(chain) = chain else {
            return;
        };
        // Whether it compresses follows the slider: a reading that leaves the
        // slider keeps the intent of a move whose write is on its way, unless
        // the chain is another microphone's or every write ended.
        let compressing = chain.filters_on && chain.view.compressor;
        let other = self
            .compressing_of
            .replace(Some(chain.owner.clone()))
            .as_ref()
            != Some(&chain.owner);
        let moved = fresh && !crate::mixer::held(&self.even_out.scale);
        if moved || other || settled {
            self.compressing.set(compressing);
        }
        if moved {
            // On at 0 still compresses a little: the slider's 0 is off.
            let value = if compressing {
                f64::from(chain.view.compressor_intensity.max(1))
            } else {
                0.0
            };
            self.even_out.scale.set_value(value);
        }
    }

    /// Whether the volume of the microphone in use follows the voice, as
    /// `state` tells.
    pub(super) fn show_automatic(&self, state: &State) {
        let name = &self.microphone.borrow().0;
        let leveling = state.levels.get(name).copied();
        let automatic = leveling.unwrap_or_else(|| Leveling::unset(name)).automatic;
        // With the settings unread, the switch would show a default as the
        // person's choice.
        self.automatic
            .set_sensitive(!name.is_empty() && state.levels_error.is_none());
        big_gtk_kit::switch::set_active(&self.automatic, !name.is_empty() && automatic);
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

    /// The microphone worth metering: the one in use, not muted, which
    /// its tap keeps running while nothing records it.
    pub(super) fn metered(&self) -> Option<GlobalId> {
        self.volume.node().filter(|_| !self.volume.muted())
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
        } else if !self.volume.heard() {
            (Readiness::Muted, tr("Volume at 0%"))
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
