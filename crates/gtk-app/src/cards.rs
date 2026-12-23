//! The Devices page: what to look for, for a person who came from a device
//! menu not finding their device; a card for every sound card, in two columns
//! where the window is wide enough, each with the mode that decides which
//! outputs and inputs it offers; a last card that opens the desktop's
//! Bluetooth settings; "No sound device" while there is no card;
//! and under them the WirePlumber setting that plays every output in mono.
mod card;

use crate::audio::Audio;
use crate::desktop_app;
use crate::devices::{Cause, silent_cards};
use crate::layout::{centered, empty_card, scrolled_column};
use crate::naming::{card_naming, profile_naming};
use crate::tr;
use bigsound_audio::{AudioCommand, GlobalId, Graph, NodeKind};
use card::{Card, has_microphone};
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

const MONO: &str = "node.features.audio.mono";
const BLUETOOTH_MICROPHONE: &str = "bluetooth.autoswitch-to-headset-profile";
/// BigDesktop's Bluetooth settings, which open only while it runs.
const BIG_BLUETOOTH: &str = "br.com.biglinux.BigShell.Bluetooth.desktop";
/// The desktop entries that open another desktop's Bluetooth settings: Plasma's
/// module, Blueman and GNOME's panel, which starts only in GNOME.
const BLUETOOTH_SETTINGS: [&str; 3] = [
    "kcm_bluetooth.desktop",
    "blueman-manager.desktop",
    "gnome-bluetooth-panel.desktop",
];

/// The installed desktop entry that opens the Bluetooth settings, if any.
fn bluetooth_settings() -> Option<&'static str> {
    let big = big_os_kit::compositor_session::on_big_compositor().then_some(BIG_BLUETOOTH);
    big.into_iter()
        .chain(BLUETOOTH_SETTINGS)
        .find(|entry| desktop_app::installed(entry))
}

/// Open the desktop's Bluetooth settings, `entry`, when `button` is
/// clicked.
fn open_bluetooth(button: &gtk::Button, entry: &'static str) {
    button.connect_clicked(move |button| {
        desktop_app::launch(button, entry, &tr("Could not open the Bluetooth settings"));
    });
}

/// "Connect Bluetooth headphones…", the last card of the grid.
fn connect_card(entry: &'static str) -> gtk::Button {
    let title = centered(&tr("Connect Bluetooth headphones…"), &["heading"]);
    let about = crate::layout::centered(
        &tr("Opens the system's Bluetooth"),
        &["caption", "dim-label"],
    );
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .valign(gtk::Align::Center)
        .build();
    content.append(
        &gtk::Image::builder()
            .icon_name("bluetooth-symbolic")
            .halign(gtk::Align::Center)
            .css_classes(["icon-tile", "small"])
            .accessible_role(gtk::AccessibleRole::Presentation)
            .build(),
    );
    content.append(&title);
    content.append(&about);
    let button = gtk::Button::builder()
        .child(&content)
        .valign(gtk::Align::Start)
        .css_classes(["flat", "connect-card"])
        .build();
    button.update_property(&[
        gtk::accessible::Property::Label(&title.text()),
        gtk::accessible::Property::Description(&about.text()),
    ]);
    open_bluetooth(&button, entry);
    button
}

/// The button of the empty card that opens the Bluetooth settings.
fn connect_button(entry: &'static str) -> gtk::Button {
    let button = gtk::Button::builder()
        .child(
            &adw::ButtonContent::builder()
                .icon_name("bluetooth-symbolic")
                .label(tr("Connect Bluetooth headphones…"))
                .build(),
        )
        .halign(gtk::Align::Center)
        .css_classes(["suggested-action"])
        .build();
    open_bluetooth(&button, entry);
    button
}

/// "All outputs in mono", in a list of its own under the cards.
fn mono_row() -> (gtk::ListBox, adw::SwitchRow) {
    let mono = adw::SwitchRow::builder()
        .title(tr("All outputs in mono"))
        .subtitle(tr(
            "Both sides play the same sound; useful for whoever hears with one ear only",
        ))
        .build();
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .build();
    list.append(&mono);
    (list, mono)
}

/// What to look for, hidden, above the scrolled cards so that no scroll
/// position hides it: the note, its title and its words.
fn arrival_note() -> (adw::Clamp, gtk::Label, gtk::Label) {
    let title = crate::layout::text(&["heading"]);
    let detail = crate::layout::text(&["body"]);
    let note = crate::hero::notice(
        "note",
        "dialog-information-symbolic",
        (&title, &detail),
        None,
    );
    let clamp = adw::Clamp::builder()
        .maximum_size(880)
        .tightening_threshold(880)
        .margin_top(crate::layout::PAGE_TOP)
        .margin_start(24)
        .margin_end(24)
        .child(&note)
        .visible(false)
        .build();
    (clamp, title, detail)
}

/// The card to switch for a device of one kind the person did not find.
struct Switch {
    card: GlobalId,
    card_name: String,
    /// The mode that gives the device, as the mode selector names it.
    mode: String,
    /// The mode in use, for going back, when switching costs the music.
    back: Option<String>,
}

/// The first card that "Cards to check" would offer another mode for, a
/// card in a call mode aside: its output is already in the menu.
fn switch_for(graph: &Graph, kind: NodeKind) -> Option<Switch> {
    silent_cards(graph, kind).into_iter().find_map(|silent| {
        if silent.cause == Cause::CallQuality {
            return None;
        }
        let (_, mode) = silent.fix?;
        let card = graph.card(silent.card)?;
        let back = (silent.cause == Cause::MicrophoneOff)
            .then(|| {
                let active = graph.active_profile(card.id)?;
                let profile = graph
                    .profiles_of(card.id)
                    .find(|profile| profile.index == active)?;
                Some(profile_naming(card, profile).usage)
            })
            .flatten();
        Some(Switch {
            card: card.id,
            card_name: card_naming(graph, card).name,
            mode,
            back,
        })
    })
}

pub struct Cards {
    pub page: gtk::Box,
    grid: gtk::Grid,
    cards: RefCell<Vec<Rc<Card>>>,
    /// "Connect Bluetooth headphones…"; none without a program that opens the
    /// desktop's Bluetooth settings.
    connect: Option<gtk::Button>,
    /// How many columns the grid has: two, or one in a narrow window.
    columns: Cell<i32>,
    /// The card shown while there is no sound card, and its Bluetooth
    /// button.
    empty: gtk::Box,
    empty_title: gtk::Label,
    empty_about: gtk::Label,
    empty_connect: Option<gtk::Button>,
    mono_list: gtk::ListBox,
    mono: adw::SwitchRow,
    /// What to look for, for a person who did not find an output or a
    /// microphone in the device menu; shown from their arrival until they
    /// leave the page.
    arrival: adw::Clamp,
    arrival_title: gtk::Label,
    arrival_detail: gtk::Label,
    audio: Weak<Audio>,
    updating: Cell<bool>,
    /// Open the page of a card's output.
    open_output: Box<dyn Fn(GlobalId)>,
}

impl Cards {
    pub fn new(audio: &Rc<Audio>, open_output: impl Fn(GlobalId) + 'static) -> Rc<Self> {
        // Every card as tall as the tallest, so the grid reads as one set.
        let grid = gtk::Grid::builder()
            .column_homogeneous(true)
            .row_homogeneous(true)
            .column_spacing(12)
            .row_spacing(12)
            .build();
        let settings = bluetooth_settings();
        let (empty, empty_title, empty_about) = empty_card("audio-card-symbolic");
        let empty_connect = settings.map(connect_button);
        if let Some(button) = &empty_connect {
            empty.append(button);
        }
        let (mono_list, mono) = mono_row();
        let (arrival, arrival_title, arrival_detail) = arrival_note();
        let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
        page.append(&arrival);
        page.append(&scrolled_column(
            crate::layout::PAGE_TOP,
            &[
                grid.upcast_ref(),
                empty.upcast_ref(),
                mono_list.upcast_ref(),
            ],
        ));
        // `arrive` runs once the page is shown, so this hides only a note
        // the person has left behind.
        let note = arrival.downgrade();
        page.connect_unmap(move |_| {
            if let Some(note) = note.upgrade() {
                note.set_visible(false);
            }
        });
        let cards = Rc::new(Cards {
            page,
            grid,
            cards: RefCell::default(),
            connect: settings.map(connect_card),
            columns: Cell::new(2),
            empty,
            empty_title,
            empty_about,
            empty_connect,
            mono_list,
            mono,
            arrival,
            arrival_title,
            arrival_detail,
            audio: Rc::downgrade(audio),
            updating: Cell::new(false),
            open_output: Box::new(open_output),
        });
        let weak = Rc::downgrade(&cards);
        cards.mono.connect_active_notify(move |row| {
            if let Some(cards) = weak.upgrade()
                && !cards.updating.get()
            {
                cards.write_setting(MONO, row.is_active());
            }
        });
        cards.show(audio.graph().as_ref());
        cards
    }

    /// What to look for, for a person who did not find a device of `kind` in
    /// the device menu. A card whose mode gives no such device while another
    /// of its modes does is named, with that mode, and its mode selector
    /// takes the focus; with none, the note says to plug the device in or
    /// turn it on, and the focus goes to connecting Bluetooth headphones.
    pub fn arrive(&self, kind: NodeKind) {
        let Some(audio) = self.audio.upgrade() else {
            return;
        };
        let graph = audio.graph();
        let found = graph.as_ref().and_then(|graph| switch_for(graph, kind));
        let title = if kind == NodeKind::Source {
            tr("Looking for a microphone?")
        } else {
            tr("Looking for where the sound plays?")
        };
        let detail = match &found {
            Some(found) => {
                let choose = tr("On “{card}”, choose “{mode}” in Mode of this device.")
                    .replace("{card}", &found.card_name)
                    .replace("{mode}", &found.mode);
                match &found.back {
                    Some(back) => format!(
                        "{choose} {}",
                        tr("The music plays a little worse; to go back, choose “{mode}”.")
                            .replace("{mode}", back)
                    ),
                    None => choose,
                }
            }
            None if kind == NodeKind::Source => tr(
                "Plug in the microphone and check its cable. Bluetooth headphones must be on and connected.",
            ),
            None => tr(
                "Turn on the TV, the monitor or the speakers and check the cable. Bluetooth headphones must be on and connected.",
            ),
        };
        self.arrival_title.set_text(&title);
        self.arrival_detail.set_text(&detail);
        self.arrival.set_visible(true);
        let target: Option<gtk::Widget> = match &found {
            Some(found) => self
                .cards
                .borrow()
                .iter()
                .find(|card| card.id.get() == found.card)
                .map(|card| card.mode_selector()),
            None => self
                .connect
                .iter()
                .chain(&self.empty_connect)
                .find(|button| button.is_mapped())
                .map(|button| button.clone().upcast()),
        };
        // Focus moves into the page either way: the menu that led here is
        // on the page just hidden.
        let focused = match target {
            Some(target) => target.grab_focus().then_some(target),
            None => None,
        };
        let focused = focused.unwrap_or_else(|| {
            self.page.child_focus(gtk::DirectionType::TabForward);
            self.page.upcast_ref::<gtk::Widget>().clone()
        });
        // The note sits before the focus, so Orca would never read it.
        crate::announce(&focused, &format!("{title} {detail}"));
    }

    /// Write WirePlumber's setting `key`.
    fn write_setting(&self, key: &str, value: bool) {
        if let Some(audio) = self.audio.upgrade() {
            audio.send(AudioCommand::SetSetting {
                key: key.to_owned(),
                value,
            });
        }
    }

    /// The cards side by side in two columns, or one under the other when
    /// `narrow`.
    pub fn set_narrow(&self, narrow: bool) {
        let columns = if narrow { 1 } else { 2 };
        if self.columns.replace(columns) != columns {
            self.place();
        }
    }

    /// Put the cards in the grid, "Connect Bluetooth headphones…" last, each
    /// in a cell as tall as its row: Tab orders the grid's children by
    /// their middles, which cards of different heights would take out of
    /// the reading order.
    fn place(&self) {
        while let Some(cell) = self.grid.first_child() {
            if let Some(cell) = cell.downcast_ref::<adw::Bin>() {
                cell.set_child(gtk::Widget::NONE);
            }
            self.grid.remove(&cell);
        }
        let cards = self.cards.borrow();
        let placed = cards
            .iter()
            .map(|card| card.root.upcast_ref::<gtk::Widget>())
            .chain(self.connect.iter().map(|button| button.upcast_ref()));
        let columns = self.columns.get();
        let (mut column, mut row) = (0, 0);
        for widget in placed {
            let cell = adw::Bin::builder().child(widget).build();
            self.grid.attach(&cell, column, row, 1, 1);
            column += 1;
            if column == columns {
                (column, row) = (0, row + 1);
            }
        }
    }

    /// Show the empty card in place of the grid: without a `graph` the
    /// sound service stopped, with one there is no sound card.
    fn show_empty(&self, heard: bool) {
        let (title, about) = if heard {
            (
                tr("No sound device"),
                tr(
                    "The computer found no sound card, speaker or headphones. Connect speakers, headphones or Bluetooth headphones.",
                ),
            )
        } else {
            (
                tr("The sound service stopped"),
                tr("The sound service is not answering. BigSound tries again on its own."),
            )
        };
        if self.empty_title.text() != title {
            self.empty_title.set_text(&title);
            self.empty_about.set_text(&about);
        }
        if let Some(button) = &self.empty_connect {
            button.set_visible(heard);
        }
    }

    pub fn show(self: &Rc<Self>, graph: Option<&Graph>) {
        let mut found: Vec<&bigsound_audio::Device> = graph
            .map(|graph| graph.cards().collect())
            .unwrap_or_default();
        // In an order a restart keeps, unlike the ids: built-in cards
        // first, then USB and Bluetooth, each by name.
        found.sort_by_cached_key(|card| {
            let bus = match card.bus.as_deref() {
                Some("usb") => 1,
                Some("bluetooth") => 2,
                // Any other bus, and none on a SoC's platform card.
                _ => 0,
            };
            (bus, card.description.clone(), card.id)
        });
        let ids: Vec<GlobalId> = found.iter().map(|card| card.id).collect();
        let shown: Vec<GlobalId> = self
            .cards
            .borrow()
            .iter()
            .map(|card| card.id.get())
            .collect();
        if shown != ids {
            let mut old: Vec<Rc<Card>> = self.cards.borrow_mut().drain(..).collect();
            for id in &ids {
                let card = match old.iter().position(|card| card.id.get() == *id) {
                    Some(index) => old.remove(index),
                    None => Card::new(self),
                };
                self.cards.borrow_mut().push(card);
            }
            self.place();
        }
        self.grid.set_visible(!found.is_empty());
        self.empty.set_visible(found.is_empty());
        self.show_empty(graph.is_some());
        let Some(graph) = graph else {
            self.mono_list.set_visible(false);
            return;
        };
        let headsets = found
            .iter()
            .filter(|card| has_microphone(graph, card))
            .count();
        for (card, device) in self.cards.borrow().iter().zip(&found) {
            card.show(graph, device, headsets);
        }
        self.updating.set(true);
        let mono = graph.setting(MONO);
        self.mono_list.set_visible(mono.is_some());
        if let Some(on) = mono.filter(|on| self.mono.is_active() != *on) {
            self.mono.set_active(on);
        }
        self.updating.set(false);
    }

    /// Put the focus on "All outputs in mono".
    pub fn focus_mono(&self) {
        self.mono.grab_focus();
    }

    /// "3 conectados", for the sidebar.
    pub fn summary(graph: &Graph) -> String {
        let count = graph.cards().count();
        if count == 0 {
            return tr("None connected");
        }
        gettextrs::ngettext(
            "{count} connected",
            "{count} connected",
            u32::try_from(count).unwrap_or(u32::MAX),
        )
        .replace("{count}", &count.to_string())
    }
}
