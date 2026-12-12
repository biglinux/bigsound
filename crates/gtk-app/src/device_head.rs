//! The head of a device card: its tile, the device in use with its
//! product, and the device menu with the list it opens. The list of outputs ends in
//! "Play on several places…", which turns it into check boxes, each
//! applied as it is checked; the list of microphones in "Adjust each
//! microphone…", which opens Microphones; both lists hold "Didn't find your
//! device?", which opens Devices.
//! Listen and Speak hold one.
use crate::audio::Audio;
use crate::client::{self, Client, Command};
use crate::devices;
use crate::layout::text;
use crate::naming::{Naming, naming, on_bluetooth, show_icon};
use crate::tr;
use bigsound_audio::{AudioCommand, GlobalId, Graph, NodeKind};
use bigsound_core::state::State;
use gtk::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

/// The page of the list with one place, and the one with check boxes.
const ONE: &str = "one";
const SEVERAL: &str = "several";
/// The action that opens Microphones, every microphone with its settings.
pub const MICROPHONES_VIEW: &str = "app.microphones-view";

/// A device the list offers: its node, `node.name`, name, product, and
/// whether it is in use and on Bluetooth.
#[derive(Clone, Debug, PartialEq)]
struct Listed {
    node: GlobalId,
    node_name: String,
    name: String,
    detail: String,
    icons: &'static [&'static str],
    in_use: bool,
    bluetooth: bool,
}

/// The small heading of a page of the list.
fn heading(label: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(label)
        .xalign(0.0)
        .css_classes(["menu-heading", "caption-heading", "dim-label"])
        .build()
}

/// What a device of the list shows: its icon, its name over its product and
/// what Bluetooth does to the sound, and a tick when `ticked`.
fn choice_content(listed: &Listed, ticked: Option<bool>) -> gtk::Box {
    let image = gtk::Image::builder()
        .valign(gtk::Align::Center)
        .css_classes(["icon-tile", "small"])
        .accessible_role(gtk::AccessibleRole::Presentation)
        .build();
    show_icon(&image, listed.icons);
    let words = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .hexpand(true)
        .valign(gtk::Align::Center)
        .build();
    words.append(
        &gtk::Label::builder()
            .label(&listed.name)
            .xalign(0.0)
            .wrap(true)
            .max_width_chars(36)
            .build(),
    );
    for (shown, classes) in [
        (listed.detail.clone(), ["dim-label", "caption"]),
        (consequence(listed), ["warning", "caption"]),
    ] {
        if !shown.is_empty() {
            let label = text(&classes);
            label.set_max_width_chars(36);
            label.set_text(&shown);
            words.append(&label);
        }
    }
    let content = gtk::Box::builder().spacing(10).build();
    content.append(&image);
    content.append(&words);
    if let Some(ticked) = ticked {
        content.append(
            &gtk::Image::builder()
                .icon_name("object-select-symbolic")
                .opacity(if ticked { 1.0 } else { 0.0 })
                .accessible_role(gtk::AccessibleRole::Presentation)
                .build(),
        );
    }
    content
}

/// What playing on a Bluetooth output costs; nothing for another.
fn consequence(listed: &Listed) -> String {
    if listed.bluetooth {
        tr("The sound arrives a little late, and the maximum volume is limited")
    } else {
        String::new()
    }
}

/// "Play on several places": the check boxes and the note.
struct Several {
    page: gtk::Box,
    list: gtk::Box,
    checks: RefCell<Vec<(Listed, gtk::CheckButton)>>,
}

impl Several {
    fn new() -> Self {
        let list = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .build();
        let note = gtk::Box::builder()
            .spacing(8)
            .css_classes(["picker-note"])
            .build();
        note.append(
            &gtk::Image::builder()
                .icon_name("dialog-information-symbolic")
                .valign(gtk::Align::Start)
                .accessible_role(gtk::AccessibleRole::Presentation)
                .build(),
        );
        let said = text(&["caption"]);
        said.set_text(&tr("The sound may be a little out of sync between them."));
        note.append(&said);
        let page = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .build();
        page.append(&heading(&tr("Play on several places")));
        page.append(&list);
        page.append(&note);
        Several {
            page,
            list,
            checks: RefCell::default(),
        }
    }

    /// The node names checked.
    fn checked(&self) -> Vec<(GlobalId, String)> {
        self.checks
            .borrow()
            .iter()
            .filter(|(_, check)| check.is_active())
            .map(|(listed, _)| (listed.node, listed.node_name.clone()))
            .collect()
    }
}

/// The device's names: its name over its product.
fn names() -> (gtk::Box, gtk::Label, gtk::Label) {
    let name = text(&["title-2"]);
    // A name breaks between words only, so its column is never narrower
    // than its longest word.
    name.set_wrap_mode(gtk::pango::WrapMode::Word);
    let model = text(&["dim-label"]);
    let names = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .hexpand(true)
        .valign(gtk::Align::Center)
        .build();
    names.append(&name);
    names.append(&model);
    (names, name, model)
}

/// The button that changes the device, "Choose another" with its arrow after
/// it, beside the device's name, and named after what it chooses for a screen
/// reader, which hears no name beside it; and the list it opens: its pages,
/// the page of one place and, for outputs, the check boxes of several.
fn picker(
    output: bool,
) -> (
    gtk::MenuButton,
    gtk::Popover,
    gtk::Stack,
    gtk::Box,
    Option<Several>,
) {
    let pages = gtk::Stack::builder()
        .vhomogeneous(false)
        .hhomogeneous(false)
        .build();
    let choices = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .build();
    pages.add_named(&choices, Some(ONE));
    let several = output.then(Several::new);
    if let Some(several) = &several {
        pages.add_named(&several.page, Some(SEVERAL));
    }
    let popover = gtk::Popover::builder()
        .child(&pages)
        .has_arrow(false)
        .css_classes(["device-picker"])
        .build();
    let change = gtk::MenuButton::builder()
        .popover(&popover)
        .valign(gtk::Align::Center)
        .css_classes(["suggested-action", "choose-device"])
        .build();
    change.set_label(&tr("Choose another"));
    change.set_always_show_arrow(true);
    let name = if output {
        tr("Choose another output")
    } else {
        tr("Choose another microphone")
    };
    // Named by its own words: without a label of its own, an open list's
    // contents would name it.
    change.update_property(&[gtk::accessible::Property::Label(&name)]);
    (change, popover, pages, choices, several)
}

pub struct DeviceHead {
    pub root: gtk::Box,
    pub tile: gtk::Image,
    name: gtk::Label,
    model: gtk::Label,
    pub change: gtk::MenuButton,
    popover: gtk::Popover,
    pages: gtk::Stack,
    choices: gtk::Box,
    several: Option<Several>,
    /// The devices listed; `None` until the first reading lists them.
    listed: RefCell<Option<Vec<Listed>>>,
    /// The outputs the sound plays on besides the one in use, by
    /// `node.name`, as BigSound's state says.
    together: RefCell<Vec<String>>,
    kind: NodeKind,
    /// Whether the head shows the device in use; Listen shows several places
    /// in its stead while the sound plays on them.
    own_title: Cell<bool>,
    /// The check boxes are being set to what plays, not by the person.
    checking: Cell<bool>,
    audio: Weak<Audio>,
    client: Weak<Client>,
}

impl DeviceHead {
    /// The head of the output in use for `NodeKind::Sink`, else of the
    /// microphone in use, its icon large and its name over its product.
    /// Writes go to `audio` and `client`.
    pub fn new(kind: NodeKind, (audio, client): (&Weak<Audio>, &Weak<Client>)) -> Rc<Self> {
        let output = kind == NodeKind::Sink;
        let tile = gtk::Image::builder()
            .pixel_size(56)
            .valign(gtk::Align::Center)
            .css_classes(["icon-tile", "accent-tile"])
            .accessible_role(gtk::AccessibleRole::Presentation)
            .build();
        let (names, name, model) = names();
        let (change, popover, pages, choices, several) = picker(output);
        let root = gtk::Box::builder().spacing(12).build();
        root.append(&tile);
        root.append(&names);
        root.append(&change);
        let head = Rc::new(DeviceHead {
            root,
            tile,
            name,
            model,
            change,
            popover,
            pages,
            choices,
            several,
            listed: RefCell::default(),
            together: RefCell::default(),
            kind,
            own_title: Cell::new(true),
            checking: Cell::new(false),
            audio: audio.clone(),
            client: client.clone(),
        });
        head.connect();
        head
    }

    fn connect(self: &Rc<Self>) {
        // A list opened while the sound plays on several places shows them
        // checked.
        let weak = Rc::downgrade(self);
        self.popover.connect_show(move |_| {
            if let Some(head) = weak.upgrade() {
                let several = !head.together.borrow().is_empty();
                head.open_page(if several { SEVERAL } else { ONE });
            }
        });
    }

    /// Show `page` of the list, the check boxes as the sound plays now.
    fn open_page(&self, page: &str) {
        if let Some(several) = self.several.as_ref().filter(|_| page == SEVERAL) {
            self.show_playing(several);
        }
        self.pages.set_visible_child_name(page);
    }

    /// Check the outputs the sound plays on, and only those.
    fn show_playing(&self, several: &Several) {
        let together = self.together.borrow();
        let applying = self.checking.replace(true);
        for (listed, check) in several.checks.borrow().iter() {
            check.set_active(listed.in_use || together.contains(&listed.node_name));
        }
        self.checking.set(applying);
    }

    /// Play on every output checked, the first of them in use when the one
    /// in use is not, as soon as `check` changes; the last one checked stays.
    fn play_checked(&self, check: &gtk::CheckButton) {
        let Some(several) = &self.several else {
            return;
        };
        let checked = several.checked();
        if checked.is_empty() {
            self.checking.set(true);
            check.set_active(true);
            self.checking.set(false);
            return;
        }
        let in_use = self
            .listed
            .borrow()
            .iter()
            .flatten()
            .find(|listed| listed.in_use)
            .map(|listed| listed.node);
        if let (Some((first, _)), false) = (
            checked.first(),
            checked.iter().any(|(node, _)| Some(*node) == in_use),
        ) && let Some(audio) = self.audio.upgrade()
        {
            audio.send(AudioCommand::SetDefaultSink { node: *first });
        }
        let names: Vec<String> = if checked.len() >= 2 {
            checked.into_iter().map(|(_, name)| name).collect()
        } else {
            Vec::new()
        };
        // Boxes built again before the state comes back keep this choice.
        self.together.replace(names.clone());
        client::send(&self.client, check, Command::PlayTogether(names));
    }

    /// The outputs BigSound's `state` plays on together, checked on the
    /// boxes while they are shown.
    pub fn sync(&self, state: &State) {
        self.together.replace(state.multi_output.outputs.clone());
        if let Some(several) = &self.several
            && self.popover.is_visible()
            && self.pages.visible_child_name().as_deref() == Some(SEVERAL)
        {
            self.show_playing(several);
        }
    }

    /// Show the device in use in `graph`, and the devices to change to,
    /// built again only when they change.
    pub fn show(self: &Rc<Self>, graph: &Graph) {
        let in_use = if self.kind == NodeKind::Sink {
            graph.default_sink()
        } else {
            graph.default_source()
        };
        if self.own_title.get() {
            self.show_device(in_use.map(|node| naming(graph, node)).as_ref());
        }
        let listed: Vec<Listed> = devices::devices(graph, self.kind)
            .into_iter()
            .map(|node| {
                let named = naming(graph, node);
                Listed {
                    node: node.id,
                    node_name: node.name.clone(),
                    name: named.name,
                    detail: named.detail,
                    icons: named.icons,
                    in_use: in_use.is_some_and(|in_use| in_use.id == node.id),
                    bluetooth: self.kind == NodeKind::Sink && on_bluetooth(graph, node),
                }
            })
            .collect();
        // Empty, the list still leads to Devices, which says what to look for.
        if self.listed.borrow().as_ref() != Some(&listed) {
            self.list(&listed);
            self.listed.replace(Some(listed));
        }
    }

    /// The device's name, product and icon, or that there is none.
    fn show_device(&self, named: Option<&Naming>) {
        let output = self.kind == NodeKind::Sink;
        match named {
            Some(named) => {
                self.name.set_text(&named.name);
                self.model.set_text(&named.detail);
                show_icon(&self.tile, named.icons);
            }
            None => {
                self.name.set_text(&if output {
                    tr("No output")
                } else {
                    tr("No input")
                });
                self.model.set_text("");
                self.tile.set_icon_name(Some(if output {
                    "audio-speakers-symbolic"
                } else {
                    "audio-input-microphone-symbolic"
                }));
            }
        }
        self.model.set_visible(!self.model.text().is_empty());
    }

    /// Show `title` over `detail` with `icons` in place of the device in
    /// use, as Listen does while the sound plays on several places; `None`
    /// shows the device in use again from the next reading.
    pub fn show_title(&self, title: Option<(&str, &str, &[&str])>) {
        self.own_title.set(title.is_none());
        if let Some((name, detail, icons)) = title {
            self.name.set_text(name);
            self.model.set_text(detail);
            self.model.set_visible(!detail.is_empty());
            show_icon(&self.tile, icons);
        }
    }

    /// The devices to change to, and with two or more the way to several.
    fn list(self: &Rc<Self>, listed: &[Listed]) {
        let choices = &self.choices;
        while let Some(child) = choices.first_child() {
            choices.remove(&child);
        }
        choices.append(&heading(&if self.kind == NodeKind::Sink {
            tr("Play on")
        } else {
            tr("Speak through")
        }));
        for each in listed {
            choices.append(&self.choice(each));
        }
        if let Some(several) = &self.several {
            self.list_several(several, listed);
        }
        choices.append(&self.missing_entry());
        if listed.len() >= 2 {
            choices.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
            choices.append(&self.several_entry());
        }
    }

    /// "Didn't find your device?", which opens Devices saying what to look
    /// for: a device whose mode leaves it out of the list, or not on.
    fn missing_entry(&self) -> gtk::Button {
        let content = gtk::Box::builder().spacing(10).build();
        content.append(
            &gtk::Image::builder()
                .icon_name("system-search-symbolic")
                .css_classes(["icon-tile", "small"])
                .accessible_role(gtk::AccessibleRole::Presentation)
                .build(),
        );
        let words = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .hexpand(true)
            .build();
        let title = tr("Didn't find your device?");
        let detail = tr("See all of them in Devices");
        words.append(&gtk::Label::builder().label(&title).xalign(0.0).build());
        words.append(
            &gtk::Label::builder()
                .label(&detail)
                .xalign(0.0)
                .css_classes(["caption", "dim-label"])
                .build(),
        );
        content.append(&words);
        content.append(
            &gtk::Image::builder()
                .icon_name("go-next-symbolic")
                .accessible_role(gtk::AccessibleRole::Presentation)
                .build(),
        );
        let button = gtk::Button::builder()
            .child(&content)
            .css_classes(["flat", "menu-item", "device-choice"])
            .action_name(if self.kind == NodeKind::Sink {
                "win.missing-output"
            } else {
                "win.missing-input"
            })
            .build();
        button.update_property(&[
            gtk::accessible::Property::Label(&title),
            gtk::accessible::Property::Description(&detail),
        ]);
        let popover = self.popover.downgrade();
        button.connect_clicked(move |_| {
            if let Some(popover) = popover.upgrade() {
                popover.popdown();
            }
        });
        button
    }

    /// A device of the list, a radio item to a screen reader, that makes
    /// it the device in use.
    fn choice(self: &Rc<Self>, listed: &Listed) -> gtk::Button {
        let button = gtk::Button::builder()
            .accessible_role(gtk::AccessibleRole::MenuItemRadio)
            .child(&choice_content(listed, Some(listed.in_use)))
            .css_classes(["flat", "menu-item", "device-choice"])
            .build();
        let description = [listed.detail.clone(), consequence(listed)]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(". ");
        button.update_property(&[
            gtk::accessible::Property::Label(&listed.name),
            gtk::accessible::Property::Description(&description),
        ]);
        button.update_state(&[gtk::accessible::State::Checked(if listed.in_use {
            gtk::AccessibleTristate::True
        } else {
            gtk::AccessibleTristate::False
        })]);
        let (weak, node) = (Rc::downgrade(self), listed.node);
        button.connect_clicked(move |_| {
            let Some(head) = weak.upgrade() else {
                return;
            };
            head.popover.popdown();
            if let Some(audio) = head.audio.upgrade() {
                audio.send(if head.kind == NodeKind::Sink {
                    AudioCommand::SetDefaultSink { node }
                } else {
                    AudioCommand::SetDefaultSource { node }
                });
            }
        });
        button
    }

    /// "Play on several places…", or "Adjust each
    /// microphone…", which opens Microphones.
    fn several_entry(self: &Rc<Self>) -> gtk::Button {
        let label = if self.kind == NodeKind::Sink {
            tr("Play on several places…")
        } else {
            tr("Adjust each microphone…")
        };
        let content = gtk::Box::builder().spacing(10).build();
        content.append(
            &gtk::Image::builder()
                .icon_name("view-app-grid-symbolic")
                .css_classes(["icon-tile", "small"])
                .accessible_role(gtk::AccessibleRole::Presentation)
                .build(),
        );
        content.append(
            &gtk::Label::builder()
                .label(&label)
                .xalign(0.0)
                .wrap(true)
                .hexpand(true)
                .build(),
        );
        let button = gtk::Button::builder()
            .child(&content)
            .css_classes(["flat", "menu-item", "device-choice"])
            .build();
        button.update_property(&[gtk::accessible::Property::Label(&label)]);
        let weak = Rc::downgrade(self);
        button.connect_clicked(move |button| {
            let Some(head) = weak.upgrade() else {
                return;
            };
            let Some(several) = &head.several else {
                head.popover.popdown();
                let _ = button.activate_action(MICROPHONES_VIEW, None);
                return;
            };
            head.open_page(SEVERAL);
            // The first place to add takes the focus.
            let checks = several.checks.borrow();
            let first = checks
                .iter()
                .find(|(_, check)| !check.is_active())
                .or(checks.first());
            if let Some((_, check)) = first {
                check.grab_focus();
            }
        });
        button
    }

    /// The check boxes of the outputs, the one in use and those playing
    /// together checked. The list comes anew as outputs come, go or change
    /// places, the page open or not.
    fn list_several(self: &Rc<Self>, several: &Several, listed: &[Listed]) {
        // The check with the focus keeps it as the list comes anew.
        let focused = several
            .checks
            .borrow()
            .iter()
            .find(|(_, check)| check.has_focus())
            .map(|(listed, _)| listed.node_name.clone());
        while let Some(child) = several.list.first_child() {
            several.list.remove(&child);
        }
        let together = self.together.borrow();
        let mut checks = Vec::new();
        for each in listed {
            let check = gtk::CheckButton::builder()
                .child(&choice_content(each, None))
                .css_classes(["picker-check"])
                .active(each.in_use || together.contains(&each.node_name))
                .build();
            check.update_property(&[
                gtk::accessible::Property::Label(&each.name),
                gtk::accessible::Property::Description(&each.detail),
            ]);
            let weak = Rc::downgrade(self);
            check.connect_toggled(move |check| {
                if let Some(head) = weak.upgrade().filter(|head| !head.checking.get()) {
                    head.play_checked(check);
                }
            });
            several.list.append(&check);
            if focused.as_ref() == Some(&each.node_name) {
                check.grab_focus();
            }
            checks.push((each.clone(), check));
        }
        several.checks.replace(checks);
        several.list.append(&self.missing_entry());
    }
}
