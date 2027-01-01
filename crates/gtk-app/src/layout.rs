//! What every page builds itself from: its scrolled column, the labels of
//! its cards, a card's head and its line of an enhancement, a block of
//! advice, a row that leads to another page, the card of an empty page and the
//! way back of a subpage.
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::ActionRowExt as _;

/// A label of `classes`, wrapped, at the start of its line.
pub(crate) fn text(classes: &[&str]) -> gtk::Label {
    gtk::Label::builder()
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .css_classes(classes)
        .build()
}

/// A label of `words` with `classes`, wrapped and centered on its line.
pub(crate) fn centered(words: &str, classes: &[&str]) -> gtk::Label {
    let label = text(classes);
    label.set_label(words);
    label.set_xalign(0.5);
    label.set_justify(gtk::Justification::Center);
    label
}

/// Whether the controls inside `widget` can be used. GTK tells a screen reader
/// only of the widget it dims, so each one inside is told on its own.
pub(crate) fn set_usable(widget: &impl IsA<gtk::Widget>, usable: bool) {
    widget.set_sensitive(usable);
    for inner in big_gtk_kit::widget_tree::descendants(widget) {
        inner.update_state(&[gtk::accessible::State::Disabled(!inner.is_sensitive())]);
    }
}

/// `title` over `note`, which take the rest of their line.
pub(crate) fn titled(title: &impl IsA<gtk::Widget>, note: &impl IsA<gtk::Widget>) -> gtk::Box {
    let words = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(2)
        .hexpand(true)
        .build();
    words.append(title);
    words.append(note);
    words
}

/// A card's head: `lead`, then `title` over `under`, which take the
/// rest of the line.
pub(crate) fn card_head(
    lead: &impl IsA<gtk::Widget>,
    title: &gtk::Label,
    under: &gtk::Label,
) -> gtk::Box {
    let words = titled(title, under);
    words.set_valign(gtk::Align::Center);
    let row = gtk::Box::builder().spacing(12).build();
    row.append(lead);
    row.append(&words);
    row
}

/// A card's line of an enhancement: its title over its `note`, and its
/// switch.
pub(crate) fn feature_line(feature: &str, note: &str) -> (gtk::Box, gtk::Switch, gtk::Label) {
    let switch = gtk::Switch::builder().valign(gtk::Align::Start).build();
    switch.update_property(&[
        gtk::accessible::Property::Label(feature),
        gtk::accessible::Property::Description(note),
    ]);
    let title = text(&["heading"]);
    title.set_text(feature);
    let note_label = text(&["dim-label", "caption"]);
    note_label.set_text(note);
    let line = gtk::Box::builder().spacing(12).build();
    line.append(&titled(&title, &note_label));
    line.append(&switch);
    (line, switch, note_label)
}

/// A row that leads somewhere else: `title`, what is there, and the arrow.
pub(crate) fn leading_row(title: &str, subtitle: &str) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(title)
        .subtitle(subtitle)
        .use_markup(false)
        .activatable(true)
        .build();
    row.add_suffix(
        &gtk::Image::builder()
            .icon_name("go-next-symbolic")
            .accessible_role(gtk::AccessibleRole::Presentation)
            .build(),
    );
    row
}

/// A tinted block of advice inside a card, hidden until it applies: the
/// block, read as a status, and its words.
pub(crate) fn advice() -> (gtk::Box, gtk::Label) {
    let line = gtk::Box::builder()
        .spacing(8)
        .visible(false)
        .accessible_role(gtk::AccessibleRole::Status)
        .css_classes(["advice"])
        .build();
    line.append(
        &gtk::Image::builder()
            .icon_name("dialog-warning-symbolic")
            .valign(gtk::Align::Start)
            .accessible_role(gtk::AccessibleRole::Presentation)
            .build(),
    );
    let said = text(&[]);
    line.append(&said);
    (line, said)
}

/// The card a page shows in place of its cards while it has none: the tile
/// of `icon`, its title and what it says under it.
pub(crate) fn empty_card(icon: &str) -> (gtk::Box, gtk::Label, gtk::Label) {
    let tile = gtk::Image::builder()
        .icon_name(icon)
        .pixel_size(32)
        .halign(gtk::Align::Center)
        .css_classes(["icon-tile", "accent-tile"])
        .accessible_role(gtk::AccessibleRole::Presentation)
        .build();
    let title = gtk::Label::builder()
        .wrap(true)
        .justify(gtk::Justification::Center)
        .css_classes(["title-2"])
        .build();
    let about = gtk::Label::builder()
        .wrap(true)
        .max_width_chars(48)
        .halign(gtk::Align::Center)
        .justify(gtk::Justification::Center)
        .css_classes(["dim-label"])
        .build();
    let card = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(10)
        .css_classes(["card", "empty-card"])
        .build();
    card.append(&tile);
    card.append(&title);
    card.append(&about);
    (card, title, about)
}

/// How far under the header bar a page's content starts.
pub(crate) const PAGE_TOP: i32 = 22;

/// The page: `parts` one under the other, at most 880 px wide, scrolled,
/// `top` pixels under the header bar.
pub(crate) fn scrolled_column(top: i32, parts: &[&gtk::Widget]) -> gtk::ScrolledWindow {
    let column = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(18)
        .margin_top(top)
        .margin_bottom(28)
        .margin_start(24)
        .margin_end(24)
        .build();
    for part in parts {
        column.append(*part);
    }
    gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(
            &adw::Clamp::builder()
                .maximum_size(880)
                .tightening_threshold(880)
                .child(&column)
                .build(),
        )
        .build()
}

/// What a tile button shows: `icon` over `label`; the box and the label.
pub(crate) fn tile_content(icon: &impl IsA<gtk::gio::Icon>, label: &str) -> (gtk::Box, gtk::Label) {
    let words = gtk::Label::builder()
        .label(label)
        .wrap(true)
        .justify(gtk::Justification::Center)
        .build();
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(4)
        .valign(gtk::Align::Center)
        .build();
    content.append(
        &gtk::Image::builder()
            .gicon(icon)
            .pixel_size(20)
            .accessible_role(gtk::AccessibleRole::Presentation)
            .build(),
    );
    content.append(&words);
    (content, words)
}

/// Give a subpage's `header` the way back as the arrow and "Back", in place
/// of the header's own arrow alone: a word is read where an arrow is missed.
pub(crate) fn back_with_word(header: &adw::HeaderBar) {
    header.set_show_back_button(false);
    let back = gtk::Button::builder()
        .child(
            &adw::ButtonContent::builder()
                .icon_name("go-previous-symbolic")
                .label(crate::tr("Back"))
                .build(),
        )
        .action_name("navigation.pop")
        .build();
    header.pack_start(&back);
}

/// A button showing `icon` before `label`, and the label, for a button the
/// caller names for a screen reader: an `AdwButtonContent` names its button
/// after its own label again each time it enters a window.
pub(crate) fn icon_button(icon: &str, label: &str) -> (gtk::Button, gtk::Label) {
    let word = gtk::Label::new(Some(label));
    let content = gtk::Box::builder().spacing(6).build();
    content.append(
        &gtk::Image::builder()
            .icon_name(icon)
            .accessible_role(gtk::AccessibleRole::Presentation)
            .build(),
    );
    content.append(&word);
    let button = gtk::Button::builder()
        .child(&content)
        .valign(gtk::Align::Center)
        .build();
    (button, word)
}

/// A closed expander row of `title` over `subtitle`, named after its title:
/// AdwExpanderRow (libadwaita 1.10) names its header, not the list item a
/// screen reader reaches.
pub(crate) fn expander(title: &str, subtitle: &str) -> adw::ExpanderRow {
    let row = adw::ExpanderRow::builder()
        .use_markup(false)
        .title(title)
        .subtitle(subtitle)
        .build();
    row.update_property(&[gtk::accessible::Property::Label(title)]);
    row
}
