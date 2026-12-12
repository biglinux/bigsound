//! What Listen changes of BigSound's processing: "Improve the sound" and
//! "Night mode", clearer voices and even volume with what the person
//! changed, the questions about the device in use, the banner of what keeps
//! processing from running, the way to "Adjust to my taste", the type of
//! the output in use, and the profiles the person saved.
mod card;
mod device_kind;
mod kind_prompt;
mod profile_tiles;

use card::{EnhanceCard, feature_card};
use device_kind::DeviceKind;
use kind_prompt::KindPrompt;
use profile_tiles::{Tile, tile, tile_box};

use crate::client::{Client, Command, send};
use crate::controls::{Controls, Slider, Spec, worded_row};
use crate::mixer;
use crate::presets::Presets;
use crate::report::Fix;
use crate::running::{Fault, Running};
use crate::targets;
use crate::{icon_tile, n, tr};
use bigsound_core::state::{HEAD_MODEL, State};
use gtk::prelude::*;
use gtk::{gio, glib};
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

/// What "Improve the sound" says under its title while processing is
/// `running`.
fn enhance_note(running: Running) -> String {
    match running {
        Running::Off => gettextrs::pgettext("processing", "Off"),
        Running::Live | Running::Waiting => {
            tr("Clear voices and a similar volume from one video to the next")
        }
        Running::NoDevice => tr(
            "The system output is not a sound card or Bluetooth device. Choose one in the system sound menu.",
        ),
        Running::Original => tr("No enhancements on this device, by your choice."),
        Running::NotLoaded | Running::Faulted | Running::Stopped => tr("Stopped"),
    }
}

/// What the output in use plays: the type chosen, or what Automatic picks.
pub(crate) fn kind_note(state: &State) -> String {
    if state.chosen {
        return targets::title(&state.profile);
    }
    targets::of_profile(&state.auto_profile).map_or_else(
        || targets::title(&state.profile),
        targets::Target::automatic,
    )
}

pub struct Processing {
    pub banner: adw::Banner,
    /// What the banner's button does, for the problem it shows.
    banner_fix: Cell<Option<Fix>>,
    /// The banner's button, which waits while its fix runs.
    fix_action: gio::SimpleAction,
    /// Improve the sound and Night mode, side by side.
    pub cards: gtk::Box,
    enhance: EnhanceCard,
    night: gtk::Switch,
    /// Clearer voices, even volume, and what the person changed.
    pub sound: adw::PreferencesGroup,
    /// What the person changed, or that nothing is.
    status: adw::ActionRow,
    /// "Looks like headphones?" and "Do you record or stream with this
    /// device?", which Listen shows under its first card.
    pub prompts: gtk::Box,
    questions: [KindPrompt; 2],
    /// Type of device, on the page of the output in use and on Listen.
    pub device_kind: Rc<DeviceKind>,
    pub listen_kind: Rc<DeviceKind>,
    /// The row of Listen that opens Adjust to my taste.
    pub taste_row: gtk::ListBox,
    /// Saved profiles: their tiles, what the page says without any, and
    /// Import.
    pub profiles_page: adw::PreferencesPage,
    profiles_box: gtk::FlowBox,
    profiles_empty: gtk::Label,
    import: gtk::Button,
    /// Back to normal, in the status row.
    restore: gtk::Button,
    presets: RefCell<Vec<Tile>>,
    /// The sliders of the page: what the person changed waits for their
    /// handle to be let go.
    scales: Vec<Rc<Slider>>,
    /// What the person changed, as the status row says it; empty when
    /// nothing is.
    changed: RefCell<String>,
    /// A preset just imported, whose tile takes the focus once it shows.
    revealing: RefCell<Option<String>>,
    /// The device in use as the graph names it, with its product; the
    /// state's description until a reading has it.
    device_line: RefCell<Option<String>>,
    state: Rc<RefCell<State>>,
    presets_dialogs: Rc<Presets>,
    client: Weak<Client>,
    updating: Rc<Cell<bool>>,
}

/// A note of `text` over settings that wait for something.
pub fn info_note(text: &str) -> gtk::Box {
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
    note.append(
        &gtk::Label::builder()
            .label(text)
            .wrap(true)
            .xalign(0.0)
            .build(),
    );
    note
}

/// The note that the settings wait for processing to be on, hidden.
pub fn off_line() -> gtk::Box {
    let note = info_note(&tr(
        "Turn on Improve the sound to choose the optimization and the other settings.",
    ));
    note.set_visible(false);
    note
}

/// Why the settings of a device playing Original sound are unavailable: the
/// state refuses to change them.
pub fn original_note() -> gtk::Box {
    let note = info_note(&tr("This device plays the original sound."));
    note.set_visible(false);
    note
}

/// The status row: what the person changed, or that nothing is, with Back
/// to normal while something is.
fn status_row() -> (adw::ActionRow, gtk::Button) {
    let restore = gtk::Button::builder()
        .child(
            &adw::ButtonContent::builder()
                .icon_name("edit-undo-symbolic")
                .label(tr("Back to normal"))
                .build(),
        )
        .valign(gtk::Align::Center)
        .visible(false)
        .build();
    let row = adw::ActionRow::builder()
        .title(tr("Everything at normal"))
        .use_markup(false)
        .build();
    row.add_suffix(&restore);
    (row, restore)
}

/// Clearer voices and even volume, in words, and the status row: the
/// group, its sliders, the row and Back to normal.
fn sound_group(
    controls: &Controls,
) -> (
    adw::PreferencesGroup,
    Vec<Rc<Slider>>,
    adw::ActionRow,
    gtk::Button,
) {
    let group = adw::PreferencesGroup::new();
    let mut scales = Vec::new();
    for (spec, tooltip) in [
        (
            Spec::amount("bigclarity:mix", n("Make voices clearer"), ""),
            None,
        ),
        // The technical words only in the tooltip, for whoever knows them.
        (
            Spec::amount("bigloud:level", n("Make the volume even"), ""),
            Some(tr(
                "A leveler of perceived loudness (EBU R128): raises quiet passages and lowers loud ones over a few seconds",
            )),
        ),
    ] {
        let slider = controls.slider(spec, gtk::Orientation::Horizontal, false);
        group.add(&worded_row(&slider, tooltip.as_deref()));
        scales.push(slider);
    }
    let (status, restore) = status_row();
    group.add(&status);
    (group, scales, status, restore)
}

/// The banner of what keeps processing from running, with its fix.
pub(crate) fn fault_banner() -> adw::Banner {
    let banner = adw::Banner::builder().css_classes(["error"]).build();
    banner.set_button_style(adw::BannerButtonStyle::Suggested);
    banner
}

/// A row that pushes subpage `tag`, with `icon`, `title` and `subtitle`.
pub(crate) fn way_row(
    tag: &str,
    icon: Option<&gio::ThemedIcon>,
    title: &str,
    subtitle: &str,
) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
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
/// says without any, and Import; the page, the tiles' box, that line and
/// the button.
fn profiles_page() -> (adw::PreferencesPage, gtk::FlowBox, gtk::Label, gtk::Button) {
    let tiles = tile_box();
    tiles.update_property(&[gtk::accessible::Property::Label(&tr("My profiles"))]);
    let empty = crate::home::text(&["dim-label"]);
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
    group.add(&empty);
    group.add(&tiles);
    let page = adw::PreferencesPage::new();
    page.add(&group);
    (page, tiles, empty, import)
}

/// The row of Listen into Adjust to my taste.
fn taste_row() -> gtk::ListBox {
    way_list(&[&way_row(
        "taste",
        Some(&gio::ThemedIcon::new("emblem-system-symbolic")),
        &tr("Adjust to my taste"),
        &tr("Bass, enveloping sound and equalizer"),
    )])
}

/// The groups of settings `changes` falls in, in the order the pages show
/// them, as a sentence goes on: "clearer voices, equalizer".
pub(crate) fn changed_groups(changes: &[String]) -> String {
    let group = |name: &str| match name {
        "bigclarity:mix" => 0,
        "bigloud:level" => 1,
        bigsound_core::controls::NIGHT => 2,
        "bigbass:mix" => 3,
        HEAD_MODEL => 5,
        name if name.starts_with("bigeq:") => 4,
        name if name.starts_with("bighrtf:") || name.starts_with("bigcross:") => 5,
        _ => 6,
    };
    let names = [
        n("clearer voices"),
        n("even volume"),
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
        let enhance = EnhanceCard::new();
        let night = controls.switch(bigsound_core::controls::NIGHT);
        let (night_card, _) = feature_card(
            "weather-clear-night-symbolic",
            &tr("Night mode"),
            &tr("Explosions and jump scares quieter, voices up front"),
            &night,
        );
        let cards = gtk::Box::builder().spacing(12).homogeneous(true).build();
        cards.append(&enhance.root);
        cards.append(&night_card);
        let (sound, scales, status, restore) = sound_group(controls);
        let prompts = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(12)
            .build();
        // An answer gives the focus to the switch, as the question goes.
        let questions = KindPrompt::both(&prompts, client, state, enhance.switch.upcast_ref());
        let (profiles_page, profiles_box, profiles_empty, import) = profiles_page();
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
            cards,
            enhance,
            night,
            sound,
            status,
            prompts,
            questions,
            device_kind: DeviceKind::new(client, updating),
            listen_kind: DeviceKind::new(client, updating),
            taste_row: taste_row(),
            profiles_page,
            profiles_box,
            profiles_empty,
            import,
            restore,
            presets: RefCell::new(Vec::new()),
            scales,
            changed: RefCell::default(),
            revealing: RefCell::default(),
            device_line: RefCell::default(),
            state: state.clone(),
            presets_dialogs: presets.clone(),
            client: client.clone(),
            updating: updating.clone(),
        });
        processing.connect();
        processing
    }

    fn connect(self: &Rc<Self>) {
        for slider in &self.scales {
            let weak = Rc::downgrade(self);
            mixer::on_release(&slider.scale, move || {
                if let Some(page) = weak.upgrade() {
                    page.show_adjusted();
                }
            });
        }
        self.connect_enhance();
        self.connect_banner();
        self.connect_choices();
    }

    /// The switch, Back to normal and Import.
    fn connect_enhance(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.enhance.switch.connect_active_notify(move |switch| {
            if let Some(page) = weak.upgrade()
                && !page.updating.get()
            {
                send(&page.client, switch, Command::Enabled(switch.is_active()));
            }
        });
        let weak = Rc::downgrade(self);
        self.restore.connect_clicked(move |button| {
            if let Some(page) = weak.upgrade() {
                let command = back_to_normal(&page.state.borrow());
                send(&page.client, button, command);
                if let Some(first) = page.scales.first() {
                    first.scale.grab_focus();
                }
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
            let banner = page.banner.clone();
            glib::spawn_future_local(async move {
                if let Err(error) = fix.apply(&client, enabled).await {
                    let title = match fix {
                        Fix::RestartWirePlumber | Fix::RestartSoundService => {
                            tr("Could not restart the sound service")
                        }
                        Fix::Reload | Fix::TryAgain => tr("Could not apply the change"),
                    };
                    crate::show_error(&banner, &title, &crate::cause(&error));
                }
            });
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
        if tile.profile == state.profile && state.chosen {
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
                .popover(&crate::presets::tile_menu())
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

    /// What the person changed, while the settings differ from the
    /// optimization's. It waits for a slider's handle to be let go, so the
    /// row does not change under a drag.
    fn show_adjusted(&self) {
        if self.scales.iter().any(|slider| mixer::held(&slider.scale)) {
            return;
        }
        let changed = self.changed.borrow();
        self.restore.set_visible(!changed.is_empty());
        let title = if changed.is_empty() {
            tr("Everything at normal")
        } else {
            tr("You changed: {settings}").replace("{settings}", &changed)
        };
        if self.status.title() != title {
            self.status.set_title(&title);
        }
    }

    /// Name the device in use as the graph does: "Laptop speakers ·
    /// Realtek ALC257".
    pub fn set_device_line(&self, line: Option<String>) {
        self.device_line.replace(line);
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
        self.show_enhance(state);
        self.device_kind.sync(state);
        self.listen_kind.sync(state);
        for question in &self.questions {
            question.show(state);
        }
        // An empty box would still take the column's spacing twice.
        self.prompts
            .set_visible(self.questions.iter().any(KindPrompt::shown));
        let settings = state.enabled && device_known;
        self.sound.set_visible(state.enabled);
        self.profiles_box.set_sensitive(settings);
        // BigSound refuses every write but the choice of profile while the
        // device plays Original sound.
        let original = state.profile == targets::ORIGINAL;
        self.night.set_sensitive(settings && !original);
        for slider in &self.scales {
            slider.offer(!original);
        }
        self.show_profiles(state);
    }

    /// The banner: what keeps processing from running, else a failed
    /// plugin that keeps BigSound's graph out of the device in use, else
    /// the modules that failed, and the action that fixes it.
    fn show_banner(&self, state: &State) {
        let away = crate::client::away(&self.client);
        let problem = Fault::of_output(state, away).map(|fault| (fault.sentence(), fault.fix()));
        self.banner.set_revealed(problem.is_some());
        self.banner_fix.set(problem.as_ref().map(|(_, fix)| *fix));
        if let Some((title, fix)) = problem {
            let waiting =
                fix == Fix::RestartSoundService && crate::client::restarting(&self.client);
            // While it restarts, the title says so and no button waits
            // disabled; a banner's title is markup.
            let title = if waiting {
                tr("Restarting the sound service…")
            } else {
                title
            };
            self.banner.set_title(&glib::markup_escape_text(&title));
            let label = (!waiting).then(|| fix.label());
            self.banner.set_button_label(label.as_deref());
            self.fix_action.set_enabled(!waiting);
        }
    }

    /// Improve the sound: the switch, what processing does now, the command
    /// that brings it back, and whether the settings are the
    /// optimization's.
    fn show_enhance(&self, state: &State) {
        let running = Running::of(state, crate::client::away(&self.client));
        self.show_banner(state);
        big_gtk_kit::switch::set_active(&self.enhance.switch, state.enabled);
        self.enhance.say(&enhance_note(running));
        set_class(&self.enhance.note, "error", running.blocked());
        let detail = (running == Running::NotLoaded).then_some(crate::client::RESTART_WIREPLUMBER);
        self.enhance.detail.set_visible(detail.is_some());
        self.enhance.detail.set_text(detail.unwrap_or_default());
        self.changed.replace(changed_groups(&state.profile_changes));
        self.show_adjusted();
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
