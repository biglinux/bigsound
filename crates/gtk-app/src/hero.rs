//! Listen's first card, in the form of Speak's: where the sound plays over the
//! accent with its device menu, whether it plays with the program it plays and
//! its level in blocks, why there is no sound with its fix, the advice when it
//! is too loud, the volume with mute, and the tiles "Adjust to my hearing" and
//! "Equalizer". While the sound plays on several outputs it shows a volume for
//! each and "Fix the sync".
use crate::audio::Audio;
use crate::client::{self, Client, Command};
use crate::controls::{Unit, number_label, typed_number};
use crate::device_card::{Pill, Readiness, in_use_card, line, line_title, tile, tiles};
use crate::device_head::DeviceHead;
use crate::devices;
use crate::layout::text;
use crate::meter::{Meter, Size};
use crate::naming::{naming, places, show_icon};
use crate::running::Running;
use crate::silence::{self, ProgramName, Said};
use crate::tr;
use crate::volume_line::VolumeLine;
use bigsound_audio::{AudioCommand, GlobalId, Graph, NodeKind};
use bigsound_core::adjustments::SYNC_MS;
use bigsound_core::state::State;
use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

/// One of several outputs the sound plays on: its line and its volume.
struct Place {
    node: GlobalId,
    root: gtk::Box,
    tile: gtk::Image,
    name: gtk::Label,
    /// "In use" under the name of the output in use, which the sync's
    /// negative values play later.
    in_use: gtk::Label,
    volume: Rc<VolumeLine>,
}

/// "Too loud: it may distort.", with what to do about it.
fn advice() -> gtk::Box {
    let (line, said) = crate::layout::advice();
    said.set_markup(&format!(
        "<b>{}</b> {}",
        glib::markup_escape_text(&tr("Too loud: it may distort.")),
        glib::markup_escape_text(&tr(
            "Turn it down here and up on the receiver or the speaker."
        )),
    ));
    line
}

/// Why there is no sound, and the button that fixes it.
fn problem_line() -> (adw::WrapBox, gtk::Label, gtk::Button) {
    let line = adw::WrapBox::builder()
        .child_spacing(8)
        .line_spacing(6)
        .visible(false)
        .build();
    let warning = gtk::Box::builder()
        .spacing(6)
        .valign(gtk::Align::Center)
        .css_classes(["status-note", "problem-note"])
        .build();
    warning.append(
        &gtk::Image::builder()
            .icon_name("dialog-warning-symbolic")
            .accessible_role(gtk::AccessibleRole::Presentation)
            .build(),
    );
    let said = text(&[]);
    warning.append(&said);
    line.append(&warning);
    let fix = silence::fix_button();
    line.append(&fix);
    (line, said, fix)
}

/// The value "Fix the sync" shows, as `+20 ms`.
fn sync_text(ms: i32) -> String {
    let signed = format!("{ms:+}").replace('-', "\u{2212}");
    crate::controls::with_unit(&signed, crate::controls::Unit::Ms)
}

/// "Fix the sync": its line, its slider and the value it shows,
/// which can be typed.
fn sync_line() -> (gtk::Box, gtk::Scale, gtk::EditableLabel) {
    let scale = big_gtk_kit::slider::with_range(
        gtk::Orientation::Horizontal,
        f64::from(*SYNC_MS.start()),
        f64::from(*SYNC_MS.end()),
        10.0,
    );
    scale.set_draw_value(false);
    scale.set_hexpand(true);
    scale.add_mark(0.0, gtk::PositionType::Bottom, None);
    let about = tr("Positive plays the other places later; negative plays the output in use later");
    scale.update_property(&[
        gtk::accessible::Property::Label(&tr("Fix the sync")),
        gtk::accessible::Property::Description(&about),
    ]);
    let hint = gtk::Revealer::builder().halign(gtk::Align::End).build();
    let value = number_label();
    value.set_valign(gtk::Align::Center);
    let (min, max) = (f64::from(*SYNC_MS.start()), f64::from(*SYNC_MS.end()));
    typed_number(
        (min, max),
        10.0,
        Unit::Ms,
        &value,
        &hint,
        &scale.adjustment(),
    );
    // Room for the sign the shown value takes.
    value.set_width_chars(value.width_chars() + 1);
    value.set_max_width_chars(value.width_chars());
    value.update_property(&[gtk::accessible::Property::Label(&tr(
        "Fix the sync, in milliseconds",
    ))]);
    let title = text(&[]);
    title.set_text(&tr("Fix the sync"));
    title.set_hexpand(false);
    let slider = gtk::Box::builder().spacing(10).build();
    slider.append(&title);
    slider.append(&scale);
    slider.append(&value);
    let note = text(&["dim-label", "caption"]);
    note.set_text(&about);
    let line = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(2)
        .build();
    line.append(&slider);
    line.append(&hint);
    line.append(&note);
    (line, scale, value)
}

/// A tinted notice of `kind` (`note` or `caution`): its icon, `title` over
/// `detail`, and `action`, if any, at the end. The notice is named by
/// `title`, whatever text it is given later.
pub(crate) fn notice(
    kind: &str,
    icon: &str,
    (title, detail): (&gtk::Label, &gtk::Label),
    action: Option<&gtk::Widget>,
) -> gtk::Box {
    let line = gtk::Box::builder()
        .spacing(12)
        .accessible_role(gtk::AccessibleRole::Group)
        .css_classes(["advice", kind])
        .build();
    line.append(
        &gtk::Image::builder()
            .icon_name(icon)
            .valign(gtk::Align::Center)
            .accessible_role(gtk::AccessibleRole::Presentation)
            .build(),
    );
    big_gtk_kit::accessible::relate(
        &line,
        gtk::AccessibleRelation::LabelledBy,
        &[title.upcast_ref()],
    );
    line.append(&crate::layout::titled(title, detail));
    if let Some(action) = action {
        action.set_valign(gtk::Align::Center);
        line.append(action);
    }
    line
}

/// A [`notice`] whose words never change: `title` as a heading over the
/// caption `detail`.
pub(crate) fn fixed_notice(
    kind: &str,
    icon: &str,
    (title, detail): (&str, &str),
    action: &impl IsA<gtk::Widget>,
) -> gtk::Box {
    let title_label = text(&["heading"]);
    title_label.set_text(title);
    let detail_label = text(&["caption"]);
    detail_label.set_text(detail);
    notice(
        kind,
        icon,
        (&title_label, &detail_label),
        Some(action.upcast_ref()),
    )
}

/// A Bluetooth headset in use whose microphone a program records from: the
/// card is in its call mode, which plays music muffled.
#[derive(Clone, Debug, PartialEq)]
struct Call {
    card: GlobalId,
    /// The programs recording from the headset's microphone.
    streams: Vec<GlobalId>,
    /// The microphone to use instead, with its name.
    other: GlobalId,
    other_name: String,
    /// The headset's best mode without a microphone, for music.
    music: Option<i32>,
}

/// The call the headset in use is in, when another microphone can take it.
fn call_on_headset(graph: &Graph) -> Option<Call> {
    let sink = graph.default_sink()?;
    if !crate::naming::on_bluetooth(graph, sink) {
        return None;
    }
    let card = sink.device_id?;
    let on_card = |node: Option<GlobalId>| {
        node.and_then(|node| graph.node(node))
            .is_some_and(|node| node.kind == NodeKind::Source && node.device_id == Some(card))
    };
    let streams: Vec<GlobalId> = graph
        .recordings(&crate::audio::BIGSOUND)
        .into_iter()
        .filter(|recording| on_card(recording.from))
        .map(|recording| recording.id)
        .collect();
    if streams.is_empty() {
        return None;
    }
    let other = devices::devices(graph, NodeKind::Source)
        .into_iter()
        .find(|node| node.device_id != Some(card) && !crate::naming::on_bluetooth(graph, node))?;
    let music = graph.active_profile(card).and_then(|active| {
        crate::devices::silent::best_profile(graph, card, active, NodeKind::Sink)
            .filter(|profile| profile.sources == 0)
            .map(|profile| profile.index)
    });
    Some(Call {
        card,
        streams,
        other: other.id,
        other_name: naming(graph, other).name,
        music,
    })
}

/// "The headset's microphone is in a call", hidden, with the button that
/// moves the call to another microphone.
fn call_notice() -> (gtk::Box, gtk::Button) {
    let button = gtk::Button::new();
    let line = fixed_notice(
        "caution",
        "dialog-warning-symbolic",
        (
            &tr("The headset's microphone is in a call"),
            &tr("Meanwhile, music on the headset sounds muffled"),
        ),
        &button,
    );
    line.set_visible(false);
    (line, button)
}

/// The volume of each place, that they may play out of sync with "Adjust
/// the sync", and its slider, hidden until the sound plays on several: the
/// part, the box of the places, the sync's slider, its value and what
/// reveals it.
fn several_places() -> (
    gtk::Box,
    gtk::Box,
    gtk::Scale,
    gtk::EditableLabel,
    gtk::ToggleButton,
) {
    let places = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .margin_top(6)
        .build();
    let (sync, scale, value) = sync_line();
    let adjust = gtk::ToggleButton::builder()
        .label(tr("Adjust the sync"))
        .build();
    let warned = fixed_notice(
        "note",
        "dialog-information-symbolic",
        (
            &tr("The places may play a little out of sync"),
            &tr("Adjust it if one of them sounds ahead of the other"),
        ),
        &adjust,
    );
    let revealer = gtk::Revealer::builder().child(&sync).build();
    adjust
        .bind_property("active", &revealer, "reveal-child")
        .sync_create()
        .build();
    let several = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(10)
        .visible(false)
        .build();
    several.append(&places);
    several.append(&warned);
    several.append(&revealer);
    (several, places, scale, value, adjust)
}

pub struct Hero {
    pub root: gtk::Box,
    head: Rc<DeviceHead>,
    pill: Pill,
    meter: Meter,
    /// The program that plays into the output in use, as the last reading of
    /// the graph has it, which the pill names.
    playing: RefCell<Option<String>>,
    advice: gtk::Box,
    problem: adw::WrapBox,
    problem_text: gtk::Label,
    fix: gtk::Button,
    /// The line of the volume of the output in use.
    single: gtk::Box,
    volume: Rc<VolumeLine>,
    /// Adjust to my hearing and Equalizer, which Original sound turns off; a
    /// screen reader hears a button off only when the button itself is.
    adjustments: [gtk::Button; 2],
    /// The volume of each place while the sound plays on several.
    several: gtk::Box,
    places_box: gtk::Box,
    places: RefCell<Vec<Place>>,
    /// One width for their names, so their volumes line up.
    places_names: gtk::SizeGroup,
    sync_scale: gtk::Scale,
    sync_value: gtk::EditableLabel,
    /// Reveals the sync's slider.
    adjust_sync: gtk::ToggleButton,
    /// The sync of the last state reading, in ms; `None` before the first.
    sync_ms: Cell<Option<i32>>,
    /// What Bluetooth does to the sound.
    held: gtk::Label,
    /// The headset's microphone in a call, and the way out of it.
    call_line: gtk::Box,
    call_use: gtk::Button,
    call: RefCell<Option<Call>>,
    said: RefCell<Option<Said>>,
    /// The output metered now; `None` while nothing plays into it.
    metered: Cell<Option<GlobalId>>,
    /// The outputs the sound plays on besides the one in use, as
    /// BigSound's state says.
    together: RefCell<Vec<String>>,
    /// How many places the sound plays on, as shown last.
    places_count: Cell<usize>,
    /// The words of the meter at rest when there is no sound service.
    stopped: Cell<bool>,
    updating: Cell<bool>,
    audio: Weak<Audio>,
    client: Weak<Client>,
    program_name: ProgramName,
}

impl Hero {
    pub fn new(audio: &Rc<Audio>, client: &Weak<Client>, program_name: &ProgramName) -> Rc<Self> {
        let weak_audio = Rc::downgrade(audio);
        let head = DeviceHead::new(NodeKind::Sink, (&weak_audio, client));
        let pill = Pill::new();
        let meter = Meter::of_played(Size::Segments, &tr("Nothing playing"));
        meter.set_hexpand(true);
        meter.set_halign(gtk::Align::End);
        meter.set_valign(gtk::Align::Center);
        let status = gtk::Box::builder().spacing(16).build();
        status.append(&pill.root);
        status.append(&meter);
        let (problem, problem_text, fix) = problem_line();
        let volume = VolumeLine::new(true, &weak_audio);
        volume.click_through(&weak_audio);
        let titles = gtk::SizeGroup::new(gtk::SizeGroupMode::Horizontal);
        let single = line(&line_title(&tr("Volume"), &titles), &volume.root);
        let hearing = tile(
            &gtk::gio::ThemedIcon::new("preferences-desktop-accessibility-symbolic"),
            &tr("Adjust to my hearing"),
        );
        let equalizer = tile(&crate::targets::equalizer_icon(), &tr("Equalizer"));
        for (button, tag) in [(&hearing, "hearing"), (&equalizer, "equalizer")] {
            button.set_action_name(Some("navigation.push"));
            button.set_action_target_value(Some(&tag.to_variant()));
        }
        let tiles_line = tiles(&[hearing.upcast_ref(), equalizer.upcast_ref()]);
        let (several, places_box, sync_scale, sync_value, adjust_sync) = several_places();
        let held = text(&["dim-label", "caption"]);
        held.set_text(&tr("Bluetooth: the maximum volume is limited and the sound arrives a little late. To play or record live, use a cable."));
        held.set_visible(false);
        let advice = advice();
        let (call_line, call_use) = call_notice();
        let root = in_use_card(
            &tr("Where the sound plays"),
            &head.root,
            &[
                status.upcast_ref(),
                problem.upcast_ref(),
                advice.upcast_ref(),
                single.upcast_ref(),
                several.upcast_ref(),
                held.upcast_ref(),
                call_line.upcast_ref(),
                gtk::Separator::new(gtk::Orientation::Horizontal).upcast_ref(),
                tiles_line.upcast_ref(),
            ],
        );
        let hero = Rc::new(Hero {
            root,
            head,
            pill,
            meter,
            playing: RefCell::default(),
            advice,
            problem,
            problem_text,
            fix,
            single,
            volume,
            adjustments: [hearing, equalizer],
            several,
            places_box,
            places: RefCell::default(),
            places_names: gtk::SizeGroup::new(gtk::SizeGroupMode::Horizontal),
            sync_scale,
            sync_value,
            adjust_sync,
            sync_ms: Cell::new(None),
            held,
            call_line,
            call_use,
            call: RefCell::default(),
            said: RefCell::default(),
            metered: Cell::new(None),
            together: RefCell::default(),
            places_count: Cell::new(1),
            stopped: Cell::new(false),
            updating: Cell::new(false),
            audio: weak_audio,
            client: client.clone(),
            program_name: program_name.clone(),
        });
        hero.connect();
        hero.show(audio.graph().as_ref());
        hero
    }

    fn connect(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.fix.connect_clicked(move |button| {
            let Some(hero) = weak.upgrade() else {
                return;
            };
            let fix = hero.said.borrow().as_ref().map(|said| said.fix.clone());
            if let Some(fix) = fix {
                // An unmute takes the line away: the focus stays on the card.
                hero.focus_volume();
                silence::apply(&fix, &hero.audio, button);
            }
        });
        let weak = Rc::downgrade(self);
        self.call_use.connect_clicked(move |_| {
            if let Some(hero) = weak.upgrade() {
                hero.end_call();
            }
        });
        let weak = Rc::downgrade(self);
        self.sync_scale.connect_value_changed(move |scale| {
            let Some(hero) = weak.upgrade() else {
                return;
            };
            // Whole steps of the scale: f64 to i32 within SYNC_MS.
            #[expect(clippy::cast_possible_truncation, reason = "a value within SYNC_MS")]
            let ms = scale.value().round() as i32;
            hero.show_sync(ms);
            if !hero.updating.get() {
                client::send(&hero.client, scale, Command::Sync(ms));
            }
        });
        // Runs after the typed number has set the scale and written its text.
        let weak = Rc::downgrade(self);
        self.sync_value.connect_editing_notify(move |value| {
            let Some(hero) = weak.upgrade().filter(|_| !value.is_editing()) else {
                return;
            };
            #[expect(clippy::cast_possible_truncation, reason = "a value within SYNC_MS")]
            hero.show_sync(hero.sync_scale.value().round() as i32);
        });
    }

    /// Record the call from the other microphone: it becomes the one in
    /// use, the programs recording the headset follow it, and the headset
    /// goes back to its mode for music.
    fn end_call(&self) {
        let (Some(call), Some(audio)) = (self.call.borrow().clone(), self.audio.upgrade()) else {
            return;
        };
        self.focus_volume();
        audio.send(AudioCommand::SetDefaultSource { node: call.other });
        for stream in call.streams {
            audio.send(AudioCommand::RecordFrom {
                stream,
                device: None,
            });
        }
        if let Some(profile) = call.music {
            audio.send(AudioCommand::ChooseProfile {
                card: call.card,
                profile,
            });
        }
    }

    /// The sync shown as `ms`, unless the person types it.
    fn show_sync(&self, ms: i32) {
        let shown = sync_text(ms);
        self.sync_scale
            .update_property(&[gtk::accessible::Property::ValueText(&shown)]);
        if !self.sync_value.is_editing() {
            self.sync_value.set_text(&shown);
        }
    }

    /// The outputs BigSound's `state` plays on together, its sync, and what
    /// Bluetooth does to the sound of the output in use.
    pub fn sync(&self, state: &State) {
        self.head.sync(state);
        // Adjust to my hearing and Equalizer change nothing while the enhancements
        // are off, the output in use is no device or it plays Original sound, but for the
        // hearing test on an output Automatic does not know, which taking it
        // makes a headphone.
        let [hearing, equalizer] = &self.adjustments;
        let settings = state.enabled && !state.device.is_empty();
        hearing.set_sensitive(settings && state.takes_corrections());
        equalizer.set_sensitive(settings && state.profile != crate::targets::ORIGINAL);
        self.together.replace(state.multi_output.outputs.clone());
        let ms = state.multi_output.sync_ms;
        // A sync set, when first read or as it moves from 0, shows its
        // slider; one the person hid stays hidden through other changes.
        let before = self.sync_ms.replace(Some(ms));
        if ms != 0 && before.is_none_or(|before| before == 0) {
            self.adjust_sync.set_active(true);
        }
        self.updating.set(true);
        if (self.sync_scale.value() - f64::from(ms)).abs() >= 0.5 {
            self.sync_scale.set_value(f64::from(ms));
        }
        self.show_sync(ms);
        self.updating.set(false);
        self.held.set_visible(
            matches!(
                Running::of(
                    state,
                    self.audio.upgrade().is_some_and(|audio| audio.away())
                ),
                Running::Live | Running::Waiting | Running::Original
            ) && state.device_bluetooth,
        );
        if let Some(audio) = self.audio.upgrade() {
            self.show(audio.graph().as_ref());
        }
    }

    /// A reading of the graph, or that PipeWire is away.
    pub fn show(&self, graph: Option<&Graph>) {
        self.stopped.set(graph.is_none());
        let Some(graph) = graph else {
            self.volume.name(None);
            self.volume.show(None, None);
            self.playing.replace(None);
            self.show_call(None);
            self.said.replace(None);
            self.show_problem();
            return;
        };
        self.show_places(graph);
        self.head.show(graph);
        // The volume and the meter are the default sink's, a virtual one
        // included.
        let sink = graph.default_sink();
        let name = sink.map(|node| naming(graph, node).name);
        self.volume.name(name.as_deref());
        self.meter
            .update_property(&[gtk::accessible::Property::Label(
                &tr("Sound level of {device}")
                    .replace("{device}", name.as_deref().unwrap_or_default()),
            )]);
        self.volume.show(
            sink.map(|node| node.id),
            sink.and_then(|node| graph.volume_of(node.id)),
        );
        self.playing
            .replace(sink.and_then(|sink| self.program_into(graph, sink.id)));
        self.show_call(call_on_headset(graph));
        self.say();
        let silence = silence::described(graph)
            .then(|| silence::silence(graph))
            .flatten();
        let said = if self.heard_elsewhere(sink.map(|sink| sink.id)) {
            silence.and_then(|silence| silence.say_of_one_place(graph))
        } else {
            silence.map(|silence| silence.say(graph, &*self.program_name))
        };
        self.said.replace(said);
        self.show_problem();
    }

    /// The headset's microphone in a call, or nothing.
    fn show_call(&self, call: Option<Call>) {
        self.call_line.set_visible(call.is_some());
        if let Some(call) = &call {
            self.call_use
                .set_label(&tr("Use {microphone}").replace("{microphone}", &call.other_name));
        }
        self.call.replace(call);
    }

    /// Why there is no sound, with its fix.
    fn show_problem(&self) {
        let said = self.said.borrow();
        self.problem.set_visible(said.is_some());
        if let Some(said) = said.as_ref() {
            self.problem_text.set_text(&said.sentence);
            silence::label_fix(&self.fix, said);
        }
    }

    /// The places the sound plays on: a volume for each when they are two
    /// or more, the head saying how many.
    fn show_places(&self, graph: &Graph) {
        let together = self.together.borrow();
        let in_use = graph.default_sink().map(|node| node.id);
        let playing = devices::playing_together(graph, &together);
        let several = playing.len() >= 2;
        drop(together);
        self.places_count
            .set(if several { playing.len() } else { 1 });
        self.single.set_visible(!several);
        self.several.set_visible(several);
        if !several {
            self.head.show_title(None);
            return;
        }
        self.head.show_title(Some(&places(graph, &playing)));
        let ids: Vec<GlobalId> = playing.iter().map(|node| node.id).collect();
        let mut places = self.places.borrow_mut();
        if places
            .iter()
            .map(|place| place.node)
            .ne(ids.iter().copied())
        {
            for place in places.drain(..) {
                self.places_box.remove(&place.root);
            }
            for node in &ids {
                let place = self.place(*node);
                self.places_box.append(&place.root);
                places.push(place);
            }
        }
        for (place, node) in places.iter().zip(&playing) {
            let named = naming(graph, node);
            place.name.set_text(&named.name);
            place.name.set_tooltip_text(Some(&named.name));
            place.in_use.set_visible(Some(node.id) == in_use);
            show_icon(&place.tile, named.icons);
            place.volume.name(Some(&named.name));
            place.volume.show(Some(node.id), graph.volume_of(node.id));
        }
    }

    /// The program, oldest first, whose sound reaches `sink` and can be
    /// heard: the meter beside its name reads what plays.
    fn program_into(&self, graph: &Graph, sink: GlobalId) -> Option<String> {
        let upstream = graph.upstream(sink);
        let audible = |node: GlobalId| {
            graph.volume_of(node).is_none_or(|volume| {
                !volume.muted && volume.channels.iter().any(|level| *level > 0.0)
            })
        };
        crate::programs::playing(graph)
            .into_iter()
            .find(|node| upstream.contains(&node.id) && audible(node.id))
            .map(|node| (self.program_name)(node))
            .filter(|name| !name.is_empty())
    }

    /// The line of one of several places.
    fn place(&self, node: GlobalId) -> Place {
        let tile = gtk::Image::builder()
            .valign(gtk::Align::Center)
            .css_classes(["icon-tile", "small"])
            .accessible_role(gtk::AccessibleRole::Presentation)
            .build();
        let name = gtk::Label::builder()
            .xalign(0.0)
            .width_chars(10)
            .max_width_chars(18)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["heading"])
            .build();
        let in_use = gtk::Label::builder()
            .label(tr("In use"))
            .xalign(0.0)
            .css_classes(["caption", "dim-label"])
            .build();
        let names = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .valign(gtk::Align::Center)
            .build();
        names.append(&name);
        names.append(&in_use);
        self.places_names.add_widget(&names);
        let volume = VolumeLine::new(true, &self.audio);
        volume.click_through(&self.audio);
        let root = gtk::Box::builder().spacing(10).build();
        root.append(&tile);
        root.append(&names);
        root.append(&volume.root);
        Place {
            node,
            root,
            tile,
            name,
            in_use,
            volume,
        }
    }

    /// How many places the sound plays on: 1, or each of several.
    pub fn places(&self) -> usize {
        self.places_count.get()
    }

    /// The output worth metering while Listen shows: the one in use while
    /// something plays into it, not muted.
    pub fn metered(&self, graph: &Graph) -> Option<GlobalId> {
        self.volume
            .node()
            .filter(|node| graph.is_in_use(*node) && !self.volume.muted())
    }

    /// Whether nothing plays because it is muted: every place while the
    /// sound plays on several, else the output in use.
    fn muted(&self) -> bool {
        if self.several.get_visible() {
            self.places
                .borrow()
                .iter()
                .all(|place| place.volume.muted())
        } else {
            self.volume.muted()
        }
    }

    /// Whether the sound is heard on another place than `in_use`.
    fn heard_elsewhere(&self, in_use: Option<GlobalId>) -> bool {
        self.several.get_visible()
            && self
                .places
                .borrow()
                .iter()
                .any(|place| Some(place.node) != in_use && place.volume.heard())
    }

    /// The meter rests unless `node` is metered, saying why.
    pub fn meter(&self, node: Option<GlobalId>) {
        self.metered.set(node);
        self.say();
        if node.is_some() {
            return;
        }
        let word = if self.stopped.get() {
            tr("No sound service")
        } else if self.volume.muted() {
            tr("Muted")
        } else {
            tr("Nothing playing")
        };
        self.meter.rest(&word);
        self.advice.set_visible(false);
    }

    /// The pill: whether the output in use plays, and the program that plays
    /// into it.
    fn say(&self) {
        let nothing = tr("Nothing playing");
        let program = self.playing.borrow().clone();
        let (readiness, state) = if self.stopped.get() {
            (Readiness::Missing, tr("No sound service"))
        } else if self.volume.node().is_none() {
            (Readiness::Missing, tr("No output"))
        } else if self.muted() {
            (Readiness::Muted, tr("Muted"))
        // The output in use, metered, rests muted while the others play.
        } else if program.is_some() && (self.metered.get().is_some() || self.volume.muted()) {
            (Readiness::Ready, tr("Playing"))
        } else {
            (Readiness::Ready, tr("Ready"))
        };
        let detail = if readiness == Readiness::Missing {
            nothing
        } else {
            program.unwrap_or(nothing)
        };
        self.pill.say(readiness, &state, &detail);
    }

    /// A reading of the sound arriving at `node`.
    pub fn level(&self, node: GlobalId, peak: f32) {
        if self.metered.get() != Some(node) {
            return;
        }
        self.meter.take(peak);
        let loud = self.meter.too_loud();
        if self.advice.get_visible() != loud {
            self.advice.set_visible(loud);
        }
    }

    /// Put the focus on the volume of the output in use, or of the first
    /// place while the sound plays on several.
    pub fn focus_volume(&self) {
        let places = self.places.borrow();
        match places.first().filter(|_| self.several.get_visible()) {
            Some(place) => place.volume.scale.grab_focus(),
            None => self.volume.scale.grab_focus(),
        };
    }

    /// Open the device menu, to try another output.
    pub fn open_picker(&self) {
        self.head.change.grab_focus();
        self.head.change.popup();
    }
}
