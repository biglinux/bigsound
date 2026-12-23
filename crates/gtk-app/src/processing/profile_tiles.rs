//! The tiles of Saved profiles: a tile per profile the person saved, which
//! applies it.
use crate::targets::PRESET_ICON;
use crate::tr;
use gtk::gio;
use gtk::prelude::*;

/// One tile and the profile it applies.
pub(super) struct Tile {
    pub(super) profile: String,
    pub(super) child: gtk::FlowBoxChild,
    body: gtk::Box,
}

impl Tile {
    /// Whether choosing the tile applies its profile; its menu, which
    /// renames, exports and deletes it, works either way.
    pub(super) fn set_usable(&self, usable: bool) {
        self.body.set_sensitive(usable);
        self.child
            .update_state(&[gtk::accessible::State::Disabled(!usable)]);
    }
}

/// The title of a tile over its subtitle.
fn tile_titles(title: &str, subtitle: &str) -> gtk::Box {
    let titles = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(1)
        .hexpand(true)
        .valign(gtk::Align::Center)
        .build();
    // Wrapped inside a word too: a name of one long word fits the tile.
    for (words, classes) in [
        (title, &["heading"][..]),
        (subtitle, &["caption", "dim-label"]),
    ] {
        let label = crate::layout::text(classes);
        label.set_label(words);
        titles.append(&label);
    }
    titles
}

/// The tile of the profile `name` the person saved: its icon and name, a
/// check mark while it plays, and `menu` at its end.
pub(super) fn tile(name: &str, menu: &gtk::MenuButton) -> Tile {
    let subtitle = tr("Profile saved by you");
    let image = gtk::Image::builder()
        .gicon(&gio::ThemedIcon::new(PRESET_ICON))
        .pixel_size(20)
        .valign(gtk::Align::Center)
        .css_classes(["icon-tile", "small"])
        .accessible_role(gtk::AccessibleRole::Presentation)
        .build();
    let titles = tile_titles(name, &subtitle);
    let mark = gtk::Image::builder()
        .icon_name("object-select-symbolic")
        .pixel_size(12)
        .halign(gtk::Align::End)
        .valign(gtk::Align::Start)
        .margin_top(6)
        .margin_end(6)
        .css_classes(["tile-mark"])
        .accessible_role(gtk::AccessibleRole::Presentation)
        .build();
    let body = gtk::Box::builder()
        .spacing(12)
        .css_classes(["tile"])
        .build();
    body.append(&image);
    body.append(&titles);
    // The mark and the menu float over the corners, so the text keeps the width.
    let layers = gtk::Overlay::builder().child(&body).build();
    layers.add_overlay(&mark);
    menu.set_halign(gtk::Align::End);
    menu.set_valign(gtk::Align::End);
    menu.set_margin_end(4);
    menu.set_margin_bottom(4);
    body.add_css_class("with-menu");
    layers.add_overlay(menu);
    let child = gtk::FlowBoxChild::builder().child(&layers).build();
    child.update_property(&[
        gtk::accessible::Property::Label(name),
        gtk::accessible::Property::Description(&subtitle),
    ]);
    Tile {
        profile: name.to_string(),
        child,
        body,
    }
}

pub(super) fn tile_box() -> gtk::FlowBox {
    gtk::FlowBox::builder()
        .min_children_per_line(2)
        .max_children_per_line(2)
        .homogeneous(true)
        .column_spacing(8)
        .row_spacing(8)
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["tiles"])
        .build()
}
