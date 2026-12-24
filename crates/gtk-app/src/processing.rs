//! What Listen changes of BigSound's processing: the type of the output in
//! use and "Night mode", that enhancements are off with the way to turn them
//! on, the questions about the device in use, the banner of what keeps
//! processing from running, the ways to "Adjust to my taste" and to the
//! device's own settings, and the profiles the person saved. "Original
//! sound", a type of device, is how a person turns the enhancements off.
mod device_kind;
pub(crate) mod kind_card;
mod profile_tiles;

use device_kind::DeviceKind;
use kind_card::KindCard;
use profile_tiles::{Tile, tile, tile_box};

use crate::client::{Client, Command, send};
use crate::controls::{Controls, switch_row};
use crate::other_effects;
use crate::presets::Presets;
use crate::report::Fix;
use crate::running::{Fault, Running};
use crate::targets;
use crate::{icon_tile, n, tr};
use bigsound_audio::Node;
use bigsound_core::controls::VOICE;
use bigsound_core::state::{HEAD_MODEL, State};
use gtk::prelude::*;
use gtk::{gio, glib};
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

pub struct Processing {
    pub banner: adw::Banner,
    /// What the banner's button does, for the problem it shows.
    banner_fix: Cell<Option<Fix>>,
    /// The banner's button, which waits while its fix runs.
    fix_action: gio::SimpleAction,
    /// That the enhancements are off, with Turn on enhancements.
    pub off_notice: gtk::Box,
    turn_on: gtk::Button,
    /// That the system output is no device BigSound processes.
    pub no_device: gtk::Box,
    no_device_text: gtk::Label,
    /// The state knows no device BigSound processes.
    unprocessed: Cell<bool>,
    any_output: Cell<bool>,
    night: gtk::Switch,
    /// Night mode's group on Listen.
    pub night_group: adw::PreferencesGroup,
    /// The type of the output in use on Listen, or the question about it.
    pub(crate) kind_card: Rc<KindCard>,
    /// Type of device on the page of the output in use.
    pub device_kind: Rc<DeviceKind>,
    /// The rows of Listen that open Adjust to my taste and Sound outputs.
    pub taste_row: gtk::ListBox,
    /// Saved profiles: their tiles, what the page says without any, and
    /// Import.
    pub profiles_page: adw::PreferencesPage,
    profiles_box: gtk::FlowBox,
    /// Why no tile applies while the enhancements are off.
    profiles_off: gtk::Box,
    profiles_original: OriginalNote,
    profiles_empty: gtk::Label,
    import: gtk::Button,
    presets: RefCell<Vec<Tile>>,
    /// A preset just imported, whose tile takes the focus once it shows.
    revealing: RefCell<Option<String>>,
    /// The device in use as the graph names it, with its product; the
    /// state's description until a reading has it.
    device_line: RefCell<Option<String>>,
    state: Rc<RefCell<State>>,
    presets_dialogs: Rc<Presets>,
    client: Weak<Client>,
}

/// A note of `text` over settings that wait for something.
pub fn info_note(text: &str) -> gtk::Box {
    info_note_of(&gtk::Label::new(Some(text)))
}

/// [`info_note`] whose text is `label`'s.
fn info_note_of(label: &gtk::Label) -> gtk::Box {
    label.set_wrap(true);
    label.set_xalign(0.0);
    let note = gtk::Box::builder()
        .spacing(8)
        .css_classes(["off-note"])
        .build();
    note.append(
        &gtk::Image::builder()
            .icon_name("dialog-information-symbolic")
            .css_classes(["accent"])
            .accessible_role(gtk::AccessibleRole::Presentation)
            .build(),
    );
    note.append(label);
    note
}

/// The note that the settings wait for processing to be on, hidden.
pub fn off_line() -> gtk::Box {
    let note = info_note(&tr(
        "Turn on the enhancements on Listen to hear these settings.",
    ));
    note.set_visible(false);
    note
}

/// Why the settings of a device playing Original sound are unavailable: the
/// state refuses to change them.
pub struct OriginalNote {
    pub root: gtk::Box,
    label: gtk::Label,
}

impl OriginalNote {
    pub fn new() -> Self {
        let label = gtk::Label::new(None);
        let root = info_note_of(&label);
        root.set_visible(false);
        Self { root, label }
    }

    pub fn sync(&self, state: &State) {
        self.root.set_visible(state.profile == targets::ORIGINAL);
        self.label.set_text(&if state.device_multichannel {
            targets::original_detail(state)
        } else {
            tr("This device plays the original sound.")
        });
    }
}

/// "Enhancements are off", with the button that turns them on; hidden.
fn off_notice() -> (gtk::Box, gtk::Button) {
    let button = gtk::Button::with_label(&tr("Turn on enhancements"));
    let line = crate::hero::fixed_notice(
        "note",
        "dialog-information-symbolic",
        (
            &tr("Enhancements are off"),
            &tr("Every device plays the original sound"),
        ),
        &button,
    );
    line.set_visible(false);
    (line, button)
}

/// The banner of what keeps processing from running, with its fix.
pub(crate) fn fault_banner() -> adw::Banner {
    let banner = adw::Banner::builder().css_classes(["error"]).build();
    banner.set_button_style(adw::BannerButtonStyle::Suggested);
    banner
}

/// Show `said`, a title and the button's label if any, on `banner`, or hide
/// it for `None`. One that comes or changes in sight is told to a screen
/// reader, and the focus it takes away goes to the next control.
pub(crate) fn say_fault(banner: &adw::Banner, said: Option<(&str, Option<&str>)>) {
    let focus = banner.root().and_then(|root| root.focus());
    let held = focus.is_some_and(|focus| focus.is_ancestor(banner));
    let news = if let Some((title, button)) = said {
        // A banner's title is markup.
        let title = glib::markup_escape_text(title);
        let news = !banner.is_revealed() || banner.title() != title;
        banner.set_title(&title);
        banner.set_button_label(button);
        news
    } else {
        false
    };
    banner.set_revealed(said.is_some());
    let buttonless = said.is_none_or(|(_, button)| button.is_none());
    if !banner.is_mapped() || !(news || held && buttonless) {
        return;
    }
    let (weak, said) = (
        banner.downgrade(),
        said.filter(|_| news).map(|(title, _)| title.to_owned()),
    );
    // Once the rest of the window took the same change, which can rest the
    // control that has the focus.
    glib::idle_add_local_once(move || {
        let Some(banner) = weak.upgrade() else {
            return;
        };
        let focus = || {
            let focus = banner.root().and_then(|root| root.focus());
            focus.filter(|focus| focus.is_sensitive() && focus.is_mapped())
        };
        if focus().is_none_or(|focus| buttonless && focus.is_ancestor(&banner))
            && !(!buttonless && banner.child_focus(gtk::DirectionType::TabForward))
            && let Some(page) = banner.parent()
            && !page.child_focus(gtk::DirectionType::TabForward)
            && let Some(root) = banner.root()
        {
            // Every control past the banner rests: from the window's first.
            root.set_focus(None::<&gtk::Widget>);
            root.child_focus(gtk::DirectionType::TabForward);
        }
        if let (Some(focus), Some(said)) = (focus(), said) {
            crate::announce(&focus, &said);
        }
    });
}

/// A row that pushes subpage `tag`, with `icon`, `title` and `subtitle`.
pub(crate) fn way_row(
    tag: &str,
    icon: Option<&gio::ThemedIcon>,
    title: &str,
    subtitle: &str,
) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .use_markup(false)
        .title(title)
        .subtitle(subtitle)
        .activatable(true)
        .action_name("navigation.push")
        .action_target(&tag.to_variant())
        .build();
    if let Some(icon) = icon {
        row.add_prefix(&icon_tile(icon));
    }
    row.add_suffix(
        &gtk::Image::builder()
            .icon_name("go-next-symbolic")
            .accessible_role(gtk::AccessibleRole::Presentation)
            .build(),
    );
    row
}

/// The rows of a page into its subpages, `rows`, in a list of their own.
pub(crate) fn way_list(rows: &[&adw::ActionRow]) -> gtk::ListBox {
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list", "listen-taste"])
        .build();
    for row in rows {
        list.append(*row);
    }
    list
}

/// What brings the settings of the output in use back to its profile's.
pub(crate) fn back_to_normal(state: &State) -> Command {
    if state.chosen {
        Command::Profile(state.profile.clone())
    } else {
        Command::Automatic
    }
}

/// Saved profiles: the profiles the person saved as tiles, what the page
/// says without any, with the enhancements off and on an output of more than
/// two channels, and Import; the page, the tiles' box, those three lines and
/// the button.
fn profiles_page() -> (
    adw::PreferencesPage,
    gtk::FlowBox,
    gtk::Label,
    gtk::Box,
    OriginalNote,
    gtk::Button,
) {
    let tiles = tile_box();
    tiles.update_property(&[gtk::accessible::Property::Label(&tr("My profiles"))]);
    let empty = crate::layout::text(&["dim-label"]);
    empty.set_text(&tr(
        "No profile saved yet. Save one in Adjust to my taste once the sound is as you like it.",
    ));
    let import = gtk::Button::builder()
        .child(
            &adw::ButtonContent::builder()
                .icon_name("document-open-symbolic")
                .label(tr("Import…"))
                .build(),
        )
        .valign(gtk::Align::Center)
        .build();
    let group = adw::PreferencesGroup::builder()
        .title(tr("My profiles"))
        .header_suffix(&import)
        .build();
    let off = off_line();
    group.add(&empty);
    let original = OriginalNote::new();
    group.add(&off);
    group.add(&original.root);
    group.add(&tiles);
    let page = adw::PreferencesPage::new();
    page.add(&group);
    (page, tiles, empty, off, original, import)
}

/// The rows of Listen into Adjust to my taste and into the settings of
/// each output, in Sound outputs.
fn taste_row() -> gtk::ListBox {
    way_list(&[
        &way_row(
            "taste",
            Some(&gio::ThemedIcon::new("emblem-system-symbolic")),
            &tr("Adjust to my taste"),
            &tr("Voices, volume, bass, enveloping sound and equalizer"),
        ),
        &way_row(
            "outputs",
            Some(&gio::ThemedIcon::new("audio-card-symbolic")),
            &tr("Settings of each output"),
            &tr("Volume of each side and sound delay"),
        ),
    ])
}

/// The groups of settings `changes` falls in, in the order the pages show
/// them, as a sentence goes on: "clearer voices, equalizer".
pub(crate) fn changed_groups(changes: &[String]) -> String {
    let group = |name: &str| match name {
        "bigclarity:mix" => 0,
        "bigloud:level" => 1,
        VOICE => 4,
        bigsound_core::controls::NIGHT => 2,
        "bigbass:mix" => 3,
        HEAD_MODEL => 5,
        name if name.starts_with("bigeq:") => 4,
        name if name.starts_with("bighrtf:") || name.starts_with("bigcross:") => 5,
        _ => 6,
    };
    let names = [
        n("clearer voices"),
        n("steady volume"),
        n("night mode"),
        n("bass"),
        n("equalizer"),
        n("enveloping sound"),
        n("other settings"),
    ];
    let mut changed = [false; 7];
    for name in changes {
        changed[group(name)] = true;
    }
    let said: Vec<String> = names
        .iter()
        .zip(changed)
        .filter(|(_, changed)| *changed)
        .map(|(name, _)| tr(name))
        .collect();
    said.join(", ")
}

impl Processing {
    pub fn new(
        controls: &Controls,
        presets: &Rc<Presets>,
        state: &Rc<RefCell<State>>,
        client: &Weak<Client>,
        updating: &Rc<Cell<bool>>,
    ) -> Rc<Self> {
        let night = controls.switch(bigsound_core::controls::NIGHT);
        let night_row = switch_row(
            &night,
            &tr("Night mode"),
            &tr("Explosions and jump scares quieter, voices up front"),
        );
        // One stop for Tab, the switch, which a screen reader hears named.
        night_row.set_focusable(false);
        let night_group = adw::PreferencesGroup::new();
        night_group.add(&night_row);
        let (off_notice, turn_on) = off_notice();
        let no_device_text = gtk::Label::new(None);
        let no_device = info_note_of(&no_device_text);
        no_device.set_visible(false);
        let (profiles_page, profiles_box, profiles_empty, profiles_off, profiles_original, import) =
            profiles_page();
        let banner = fault_banner();
        let fix_action = gio::SimpleAction::new("fix", None);
        let banner_actions = gio::SimpleActionGroup::new();
        banner_actions.add_action(&fix_action);
        banner.insert_action_group("banner", Some(&banner_actions));
        banner.set_action_name(Some("banner.fix"));
        let processing = Rc::new(Processing {
            banner,
            banner_fix: Cell::new(None),
            fix_action,
            off_notice,
            turn_on,
            no_device,
            no_device_text,
            unprocessed: Cell::new(false),
            any_output: Cell::new(false),
            night,
            night_group,
            kind_card: KindCard::new(client, state),
            device_kind: DeviceKind::new(client, updating),
            taste_row: taste_row(),
            profiles_page,
            profiles_box,
            profiles_off,
            profiles_original,
            profiles_empty,
            import,
            presets: RefCell::new(Vec::new()),
            revealing: RefCell::default(),
            device_line: RefCell::default(),
            state: state.clone(),
            presets_dialogs: presets.clone(),
            client: client.clone(),
        });
        processing.connect();
        processing
    }

    fn connect(self: &Rc<Self>) {
        self.connect_enhance();
        self.connect_banner();
        self.connect_choices();
    }

    /// Turn on enhancements and Import.
    fn connect_enhance(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.turn_on.connect_clicked(move |button| {
            if let Some(page) = weak.upgrade() {
                send(&page.client, button, Command::Enabled(true));
            }
        });
        let weak = Rc::downgrade(self);
        self.import.connect_clicked(move |button| {
            if let Some(page) = weak.upgrade() {
                page.presets_dialogs.import(button.upcast_ref());
            }
        });
    }

    /// The banner's button carries out the fix of the problem it shows; a
    /// failure shows over the banner.
    fn connect_banner(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.fix_action.connect_activate(move |_, _| {
            let Some(page) = weak.upgrade() else {
                return;
            };
            let (Some(fix), Some(client)) = (page.banner_fix.get(), page.client.upgrade()) else {
                return;
            };
            let enabled = page.state.borrow().enabled;
            fix.press(client, enabled, page.banner.clone());
        });
    }

    /// A click, Enter or Space on a profile's tile applies it; the arrows
    /// only move the focus.
    fn connect_choices(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.profiles_box.connect_child_activated(move |_, child| {
            if let Some(page) = weak.upgrade() {
                page.choose(child);
            }
        });
    }

    /// Apply the profile of tile `child`, unless it plays already.
    fn choose(&self, child: &gtk::FlowBoxChild) {
        let tiles = self.presets.borrow();
        let Some(tile) = tiles.iter().find(|tile| &tile.child == child) else {
            return;
        };
        let state = self.state.borrow();
        let usable = state.enabled && !state.device.is_empty();
        if !usable || tile.profile == state.profile && state.chosen {
            return;
        }
        send(&self.client, child, Command::Profile(tile.profile.clone()));
    }

    /// The tiles of the saved presets, each with its menu; whether the
    /// focus was in a tile that went.
    fn sync_presets(&self, names: &[String]) -> bool {
        let mut presets = self.presets.borrow_mut();
        if presets.iter().map(|tile| &tile.profile).eq(names.iter()) {
            return false;
        }
        let focused = self.profiles_box.focus_child().is_some();
        for tile in presets.drain(..) {
            self.profiles_box.remove(&tile.child);
        }
        for name in names {
            let options = tr("Options of {preset}").replace("{preset}", name);
            let menu = gtk::MenuButton::builder()
                .icon_name("view-more-symbolic")
                .menu_model(&crate::presets::tile_menu())
                .css_classes(["flat", "circular"])
                .build();
            big_gtk_kit::tooltip::name_control(&menu, &options);
            let tile = tile(name, &menu);
            tile.child.insert_action_group(
                "tile",
                Some(&self.presets_dialogs.tile_actions(name, &menu)),
            );
            // A right click opens the same menu.
            let click = gtk::GestureClick::builder().button(3).build();
            let weak = menu.downgrade();
            click.connect_pressed(move |_, _, _, _| {
                if let Some(menu) = weak.upgrade() {
                    menu.popup();
                }
            });
            tile.child.add_controller(click);
            self.profiles_box.append(&tile.child);
            presets.push(tile);
        }
        focused
    }

    /// Name the device in use as the graph does: "Laptop speakers ·
    /// Realtek ALC257".
    pub fn set_device_line(&self, line: Option<String>) {
        self.device_line.replace(line);
        self.name_device(&self.state.borrow());
    }

    /// Name the device in use where its type is asked and its profiles are
    /// saved.
    fn name_device(&self, state: &State) {
        let name = self.device_name(state);
        self.kind_card.name_device(&name);
        self.presets_dialogs.name_device(&name);
    }

    /// The device in use of `state` as the person calls it, the one name
    /// every page shows it by: the graph's "Alto-falantes · Realtek
    /// ALC257", else the state's description until a reading has it.
    pub fn device_name(&self, state: &State) -> String {
        self.device_line
            .borrow()
            .clone()
            .unwrap_or_else(|| state.device_description.clone())
    }

    /// Show `state`, naming its device by `device_line`; called with the
    /// shared `updating` flag set.
    pub fn sync(&self, state: &State, device_line: Option<String>) {
        let device_known = !state.device.is_empty();
        self.device_line.replace(device_line);
        self.name_device(state);
        self.show_enhance(state);
        self.device_kind.sync(state);
        self.kind_card.sync(state);
        let settings = state.enabled && device_known;
        // A saved profile takes a stereo output out of Original sound, and no
        // other.
        self.profiles_original.sync(state);
        self.profiles_original
            .root
            .set_visible(state.device_multichannel);
        self.profiles_off
            .set_visible(!state.enabled && !state.device_multichannel);
        // BigSound refuses every write but the choice of profile while the
        // device plays Original sound.
        let original = state.profile == targets::ORIGINAL;
        self.night.set_sensitive(settings && !original);
        self.show_profiles(state);
    }

    /// The banner: what keeps processing from running, else a failed
    /// plugin that keeps BigSound's graph out of the device in use, else
    /// the modules that failed, and the action that fixes it. The sound
    /// service stopped is the banner over every page.
    fn show_banner(&self, state: &State) {
        let away = crate::client::away(&self.client);
        // WirePlumber in a loop loads nothing: the banner over every page
        // says that.
        let looping = crate::client::looping(&self.client);
        let problem = Fault::of_output(state, away)
            .filter(|fault| *fault != Fault::Stopped && !(looping && *fault == Fault::NotLoaded));
        // An update to finish is no failure.
        set_class(&self.banner, "error", problem != Some(Fault::Outdated));
        let problem = problem.map(|fault| (fault.sentence(), fault.fix()));
        self.banner_fix.set(problem.as_ref().map(|(_, fix)| *fix));
        if let Some((title, fix)) = problem {
            let waiting =
                fix == Fix::RestartSoundService && crate::client::restarting(&self.client);
            // While it restarts, the title says so and no button waits
            // disabled.
            let title = if waiting {
                tr("Restarting the sound service…")
            } else {
                title
            };
            let label = (!waiting).then(|| fix.label());
            say_fault(&self.banner, Some((&title, label.as_deref())));
            self.fix_action.set_enabled(!waiting);
        } else {
            say_fault(&self.banner, None);
        }
    }

    /// What keeps processing from running, that the enhancements are off,
    /// and that the system output is no device BigSound processes.
    fn show_enhance(&self, state: &State) {
        let running = Running::of(state, crate::client::away(&self.client));
        self.show_banner(state);
        let focused = self
            .off_notice
            .root()
            .and_then(|root| root.focus())
            .is_some_and(|focus| focus.is_ancestor(&self.off_notice));
        self.off_notice.set_visible(running == Running::Off);
        // The notice goes once they are on, with the focus on its button:
        // the focus moves to the type of device, usable once this state is shown.
        if focused && running != Running::Off {
            let card = Rc::downgrade(&self.kind_card);
            glib::idle_add_local_once(move || {
                if let Some(card) = card.upgrade() {
                    card.grab_focus();
                }
            });
        }
        self.unprocessed.set(running == Running::NoDevice);
        self.show_no_device();
    }

    /// The system's `output` in use: without one, Listen's first card says so.
    pub fn show_output(&self, output: Option<&Node>) {
        self.any_output.set(output.is_some());
        self.no_device_text
            .set_text(&match output.and_then(other_effects::owner) {
                Some(program) => tr(
                    "The output in use is {program}'s, so BigSound does not process the sound. Choose another one above.",
                )
                .replace("{program}", program),
                None => tr(
                    "The output in use is not a sound card or Bluetooth device. Choose another one above.",
                ),
            });
        self.show_banner(&self.state.borrow());
        self.show_no_device();
    }

    /// That the output in use is no device BigSound processes.
    fn show_no_device(&self) {
        self.no_device
            .set_visible(self.unprocessed.get() && self.any_output.get());
    }

    /// The tiles of the saved profiles, the one playing marked, or that
    /// there are none.
    fn show_profiles(&self, state: &State) {
        let focus_lost = self.sync_presets(&state.user_profiles);
        let none = state.user_profiles.is_empty();
        self.profiles_box.set_visible(!none);
        self.profiles_empty.set_visible(none);
        let presets = self.presets.borrow();
        for tile in presets.iter() {
            // The box selects nothing itself, since its arrows would choose
            // each tile they pass: the profile in use is marked here.
            tile.set_usable(
                state.enabled && !state.device.is_empty() && !state.device_multichannel,
            );
            let chosen = state.chosen && tile.profile == state.profile;
            if chosen {
                tile.child.set_state_flags(gtk::StateFlags::SELECTED, false);
            } else {
                tile.child.unset_state_flags(gtk::StateFlags::SELECTED);
            }
            tile.child
                .update_state(&[gtk::accessible::State::Selected(Some(chosen))]);
        }
        // A tile that held the focus went: the first takes it, or Import
        // when none is left.
        if focus_lost {
            match presets.first() {
                Some(tile) => tile.child.grab_focus(),
                None => self.import.grab_focus(),
            };
        }
        drop(presets);
        self.focus_revealed();
    }

    /// Focus the tile of preset `name`, just imported, once the state
    /// lists it.
    pub fn reveal_preset(&self, name: &str) {
        self.revealing.replace(Some(name.to_string()));
        self.focus_revealed();
    }

    /// Focus the tile of the preset just imported, and say it came in.
    fn focus_revealed(&self) {
        let Some(name) = self.revealing.borrow().clone() else {
            return;
        };
        let presets = self.presets.borrow();
        let Some(tile) = presets.iter().find(|tile| tile.profile == name) else {
            return;
        };
        self.revealing.replace(None);
        tile.child.grab_focus();
        crate::announce(
            &tile.child,
            &tr("“{name}” imported to My profiles").replace("{name}", &name),
        );
    }
}

pub fn set_class(widget: &impl IsA<gtk::Widget>, class: &str, on: bool) {
    if on {
        widget.add_css_class(class);
    } else {
        widget.remove_css_class(class);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_named_by_group() {
        let changes = [
            "bigeq:3_gain",
            "bigspace:width",
            "bigbass:mix",
            "bigloud:night",
            "bigeq:7_freq",
            HEAD_MODEL,
        ]
        .map(String::from);
        assert_eq!(
            changed_groups(&changes),
            "night mode, bass, equalizer, enveloping sound, other settings"
        );
        assert_eq!(changed_groups(&[]), "");
    }
}
