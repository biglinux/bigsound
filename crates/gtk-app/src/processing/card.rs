//! Listen's feature cards, side by side: "Improve the sound", the switch
//! that turns processing on and off with what it does now under its title
//! and the command that brings it back when WirePlumber did not load it,
//! and "Night mode".
use crate::layout::{text, titled};
use crate::tr;
use gtk::prelude::*;

/// A card of a feature turned on and off by `switch`: its icon in a tile
/// that takes the accent while the feature is on, `title` over `note`, and
/// the switch; the card and the note.
pub(super) fn feature_card(
    icon: &str,
    title: &str,
    note: &str,
    switch: &gtk::Switch,
) -> (gtk::Box, gtk::Label) {
    let tile = gtk::Image::builder()
        .icon_name(icon)
        .pixel_size(22)
        .valign(gtk::Align::Center)
        .css_classes(["icon-tile"])
        .accessible_role(gtk::AccessibleRole::Presentation)
        .build();
    let heading = text(&["heading"]);
    heading.set_text(title);
    let said = text(&["dim-label", "caption"]);
    said.set_text(note);
    switch.set_valign(gtk::Align::Center);
    switch.update_property(&[
        gtk::accessible::Property::Label(title),
        gtk::accessible::Property::Description(note),
    ]);
    let head = gtk::Box::builder().spacing(12).build();
    head.append(&tile);
    head.append(&titled(&heading, &said));
    head.append(switch);
    let tinted = tile.downgrade();
    switch.connect_active_notify(move |switch| {
        if let Some(tile) = tinted.upgrade() {
            crate::processing::set_class(&tile, "accent-tile", switch.is_active());
        }
    });
    let root = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .hexpand(true)
        .css_classes(["card", "listen-feature"])
        .build();
    root.append(&head);
    (root, said)
}

pub(super) struct EnhanceCard {
    pub(super) root: gtk::Box,
    pub(super) switch: gtk::Switch,
    /// What processing does now, under the title.
    pub(super) note: gtk::Label,
    /// What keeps processing from running, as text to copy: the command
    /// that restarts WirePlumber.
    pub(super) detail: gtk::Label,
}

impl EnhanceCard {
    pub(super) fn new() -> Self {
        let switch = gtk::Switch::new();
        let (root, note) = feature_card("starred-symbolic", &tr("Improve the sound"), "", &switch);
        let detail = text(&["monospace"]);
        detail.set_selectable(true);
        detail.set_visible(false);
        root.append(&detail);
        EnhanceCard {
            root,
            switch,
            note,
            detail,
        }
    }

    /// Say `note` under the title and to a screen reader on the switch.
    pub(super) fn say(&self, note: &str) {
        if self.note.text() != note {
            self.note.set_text(note);
            self.switch
                .update_property(&[gtk::accessible::Property::Description(note)]);
        }
    }
}
