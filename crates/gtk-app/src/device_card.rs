//! The parts Listen's and Speak's first cards share: the card itself, its
//! device head over the accent and its body under it, the pill that says
//! whether the device in use is ready, a line titled at its start, and a tile
//! button. Each card's own module (`hero.rs`, `speak/card.rs`) fills them.
use crate::layout::{text, tile_content};
use crate::processing::set_class;
use gtk::prelude::*;

/// How the device in use is, as the pill's dot colors it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Readiness {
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

/// The pill: a dot, whether the device is ready, and what it does now or
/// why it rests.
pub(crate) struct Pill {
    pub(crate) root: gtk::Box,
    state: gtk::Label,
    detail: gtk::Label,
}

impl Pill {
    pub(crate) fn new() -> Self {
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

    pub(crate) fn say(&self, readiness: Readiness, state: &str, detail: &str) {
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
pub(crate) fn line(title: &impl IsA<gtk::Widget>, control: &impl IsA<gtk::Widget>) -> gtk::Box {
    let line = gtk::Box::builder()
        .spacing(16)
        .css_classes(["in-use-line"])
        .build();
    line.append(title);
    line.append(control);
    line
}

/// The title of a line, as wide as the widest so their controls align.
pub(crate) fn line_title(words: &str, group: &gtk::SizeGroup) -> gtk::Label {
    let title = gtk::Label::builder().label(words).xalign(0.0).build();
    group.add_widget(&title);
    title
}

/// A tile button showing `icon` over `label`.
pub(crate) fn tile(icon: &impl IsA<gtk::gio::Icon>, label: &str) -> gtk::Button {
    let (content, _) = tile_content(icon, label);
    gtk::Button::builder()
        .child(&content)
        .hexpand(true)
        .css_classes(["tile-button"])
        .build()
}

/// The card of the device in use, named `name`: `head` over the accent, then
/// `parts` one under the other.
pub(crate) fn in_use_card(name: &str, head: &gtk::Box, parts: &[&gtk::Widget]) -> gtk::Box {
    head.add_css_class("in-use-head");
    let body = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .css_classes(["in-use-body"])
        .build();
    for part in parts {
        body.append(*part);
    }
    let root = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .accessible_role(gtk::AccessibleRole::Group)
        .css_classes(["card", "in-use-card"])
        .build();
    root.update_property(&[gtk::accessible::Property::Label(name)]);
    root.append(head);
    root.append(&body);
    root
}

/// The tiles of a card, side by side and as wide as each other.
pub(crate) fn tiles(tiles: &[&gtk::Widget]) -> gtk::Box {
    let row = gtk::Box::builder()
        .spacing(12)
        .homogeneous(true)
        .css_classes(["in-use-tiles"])
        .build();
    for tile in tiles {
        row.append(*tile);
    }
    row
}
