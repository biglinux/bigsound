//! What Listen changes of BigSound's processing: "Improve the sound" and
//! "Night mode", clearer voices and even volume with what the person
//! changed, the questions about the device in use, the banner of what keeps
//! processing from running, and "Adjust to my taste" with bass, Enveloping
//! sound, the type of sound and the ways to the equalizer, the advanced
//! settings and each output.
mod card;
mod device_kind;
mod kind_prompt;
mod target_tiles;

use card::{EnhanceCard, feature_card};
use device_kind::DeviceKind;
use kind_prompt::KindPrompt;
use target_tiles::{Targets, Tile, tile};

use crate::client::{Client, Command, send};
use crate::controls::{Controls, Slider, Spec, quick_row, worded_row};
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

/// The names and descriptions of the depth values 0 to 3.
fn depths() -> [(String, String); 4] {
    [
        (
            gettextrs::pgettext("depth", "Off"),
            tr("Sound as it was recorded"),
        ),
        (tr("Soft"), tr("Like two speakers in front of you")),
        (
            tr("Natural"),
            tr("Fuller sound from the front, each side in its place"),
        ),
        (
            tr("Intense"),
            tr("The sound seems to come from the front, more open"),
        ),
    ]
}

/// The icon of the device in use: the kind Automatic takes it for. Sound
/// original says nothing of the kind.
fn device_icon(state: &State) -> gio::ThemedIcon {
    match targets::of_profile(&state.auto_profile)
        .filter(|target| target.profile != targets::ORIGINAL)
    {
        Some(target) => target.icon(),
        None if state.device_bluetooth => {
            gio::ThemedIcon::from_names(&["bluetooth-symbolic", "bluetooth-active-symbolic"])
        }
        None => gio::ThemedIcon::new("audio-speakers-symbolic"),
    }
}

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

/// What "Type of sound" plays: the type chosen, or what Automatic picks.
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
    /// Enveloping sound's card, in Adjust to my taste.
    surround: gtk::Box,
    depth: adw::ToggleGroup,
    depth_hint: gtk::Label,
    /// "Looks like headphones?" and "Do you record or stream with this
    /// device?", which Listen shows under its first card.
    pub prompts: gtk::Box,
    questions: [KindPrompt; 2],
    /// Type of sound: the targets and the saved presets.
    pub kind_page: adw::PreferencesPage,
    /// Type of device, on the page of the output in use.
    pub device_kind: Rc<DeviceKind>,
    /// Adjust to my taste.
    pub taste_page: adw::PreferencesPage,
    /// The row of Listen that opens Adjust to my taste.
    pub taste_row: gtk::ListBox,
    /// The row into Type of sound, which says what it plays.
    kind: adw::ActionRow,
    /// The notes that the settings wait for processing to be on, and that
    /// the device in use plays Original sound, on each subpage.
    off_notes: [adw::PreferencesGroup; 2],
    original_notes: [gtk::Box; 2],
    /// What the person changed, with Save as preset.
    adjusted: adw::PreferencesGroup,
    /// Back to normal, in the status row.
    restore: gtk::Button,
    save: gtk::Button,
    targets: Targets,
    presets: RefCell<Vec<Tile>>,
    quick: adw::PreferencesGroup,
    /// The sliders of the page: what the person changed waits for their
    /// handle to be let go.
    scales: Vec<Rc<Slider>>,
    /// The row into Advanced settings, unavailable while Original sound
    /// plays.
    advanced: adw::ActionRow,
    /// Whether the settings differ from the optimization's.
    modified: Cell<bool>,
    /// Which of them, in the adjusted group.
    adjusted_note: gtk::Label,
    /// The person picked Choose and has not chosen a tile yet: the
    /// device still plays Automatic's pick.
    choosing: Cell<bool>,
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

/// [`off_line`] in a group of its own, hidden.
fn off_note() -> adw::PreferencesGroup {
    let note = off_line();
    note.set_visible(true);
    // A hidden group keeps no room between its neighbors.
    let group = adw::PreferencesGroup::builder().visible(false).build();
    group.add(&note);
    group
}

/// Why the settings of a device playing Original sound are unavailable: the
/// state refuses to change them.
pub fn original_note() -> gtk::Box {
    let note = info_note(&tr("This device plays the original sound."));
    note.set_visible(false);
    note
}

/// Enveloping sound: its card, the four values and the line that describes
/// the one chosen. Amount is in Advanced settings, with the angles.
fn surround_card() -> (gtk::Box, adw::ToggleGroup, gtk::Label) {
    let title = tr("Enveloping sound");
    let depth = adw::ToggleGroup::new();
    for (index, (name, about)) in depths().iter().enumerate() {
        depth.add(
            adw::Toggle::builder()
                .name(index.to_string())
                .label(name)
                .tooltip(about)
                .build(),
        );
    }
    depth
        .upcast_ref::<gtk::Widget>()
        .update_property(&[gtk::accessible::Property::Label(&title)]);
    let hint = crate::home::centered("", &["caption", "dim-label"]);
    let heading = crate::home::text(&["heading"]);
    heading.set_text(&title);
    let card = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(10)
        .hexpand(true)
        .css_classes(["card", "listen-block"])
        .build();
    card.append(&heading);
    card.append(&depth);
    card.append(&hint);
    // The toggles are read with the line that describes the value chosen.
    let described = depth.downgrade();
    hint.connect_label_notify(move |hint| {
        if let Some(depth) = described.upgrade() {
            depth
                .upcast_ref::<gtk::Widget>()
                .update_property(&[gtk::accessible::Property::Description(&hint.label())]);
        }
    });
    (card, depth, hint)
}

/// Bass, its group and its slider.
fn quick_group(controls: &Controls) -> (adw::PreferencesGroup, Rc<Slider>) {
    let quick = adw::PreferencesGroup::new();
    let slider = controls.slider(
        Spec::amount("bigbass:mix", n("Bass"), n("Fuller bass on small speakers")),
        gtk::Orientation::Horizontal,
        true,
    );
    quick.add(&quick_row(&slider, None));
    (quick, slider)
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

/// The row of Listen into Adjust to my taste.
fn taste_row() -> gtk::ListBox {
    way_list(&[&way_row(
        "taste",
        Some(&gio::ThemedIcon::new("emblem-system-symbolic")),
        &tr("Adjust to my taste"),
        &tr("Bass, enveloping sound and equalizer"),
    )])
}

/// What the person changed from the optimization, with Save as preset.
fn adjusted_group() -> (adw::PreferencesGroup, gtk::Label, gtk::Button) {
    let save = gtk::Button::builder()
        .child(
            &adw::ButtonContent::builder()
                .icon_name("document-save-symbolic")
                .label(tr("Save as profile…"))
                .build(),
        )
        .build();
    let line = adw::WrapBox::builder()
        .child_spacing(8)
        .line_spacing(6)
        .build();
    let note = info_note("");
    note.set_valign(gtk::Align::Center);
    let said = note
        .last_child()
        .and_downcast::<gtk::Label>()
        .expect("an info note ends with its label");
    line.append(&note);
    save.set_valign(gtk::Align::Center);
    line.append(&save);
    let group = adw::PreferencesGroup::builder().visible(false).build();
    group.add(&line);
    (group, said, save)
}

/// The groups of settings `changes` falls in, in the order the pages show
/// them, as a sentence goes on: "clearer voices, equalizer".
fn changed_groups(changes: &[String]) -> String {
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

/// The rows of Adjust to my taste into the equalizer, Type of sound,
/// Advanced settings and each output: the group, Type of sound and Advanced
/// settings.
fn more_group() -> (adw::PreferencesGroup, adw::ActionRow, adw::ActionRow) {
    let equalizer = way_row(
        "equalizer",
        Some(&crate::targets::equalizer_icon()),
        &tr("Equalizer"),
        &tr("Draw the sound's curve, point by point"),
    );
    let kind = way_row(
        "kind",
        Some(&gio::ThemedIcon::new("audio-speakers-symbolic")),
        &tr("Type of sound"),
        "",
    );
    kind.set_tooltip_text(Some(&tr("Choose the type: speakers, headphones, TV…")));
    let advanced = way_row(
        "advanced",
        Some(&gio::ThemedIcon::new("emblem-system-symbolic")),
        &tr("Advanced settings"),
        &tr("Bass boost, clarity, stereo, depth and protection"),
    );
    let outputs = way_row(
        "outputs",
        Some(&gio::ThemedIcon::new("audio-speakers-symbolic")),
        &tr("Sound outputs"),
        &tr(
            "Each side's volume, connector, sync with the picture, formats, and the corrections of headphones and hearing",
        ),
    );
    let more = adw::PreferencesGroup::builder()
        .title(tr("More options"))
        .build();
    more.add(&equalizer);
    more.add(&kind);
    more.add(&advanced);
    more.add(&outputs);
    (more, kind, advanced)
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
        let (surround, depth, depth_hint) = surround_card();
        let cards = gtk::Box::builder().spacing(12).homogeneous(true).build();
        cards.append(&enhance.root);
        cards.append(&night_card);
        let (sound, mut scales, status, restore) = sound_group(controls);
        let prompts = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(12)
            .build();
        // An answer gives the focus to the switch, as the question goes.
        let questions = KindPrompt::both(&prompts, client, state, enhance.switch.upcast_ref());
        let kind_page = adw::PreferencesPage::new();
        let off_notes = [off_note(), off_note()];
        let original_notes = [original_note(), original_note()];
        kind_page.add(&off_notes[0]);
        let targets = Targets::new();
        let original_group = adw::PreferencesGroup::new();
        original_group.add(&original_notes[0]);
        kind_page.add(&original_group);
        kind_page.add(&targets.group);
        let taste_page = adw::PreferencesPage::new();
        let (adjusted, adjusted_note, save) = adjusted_group();
        taste_page.add(&adjusted);
        taste_page.add(&off_notes[1]);
        let original_group = adw::PreferencesGroup::new();
        original_group.add(&original_notes[1]);
        taste_page.add(&original_group);
        let (quick, bass) = quick_group(controls);
        scales.push(bass);
        taste_page.add(&quick);
        let surround_group = adw::PreferencesGroup::new();
        surround_group.add(&surround);
        taste_page.add(&surround_group);
        let (more, kind, advanced) = more_group();
        taste_page.add(&more);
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
            surround,
            depth,
            depth_hint,
            prompts,
            questions,
            kind_page,
            device_kind: DeviceKind::new(client, updating),
            taste_page,
            taste_row: taste_row(),
            kind,
            off_notes,
            original_notes,
            adjusted,
            adjusted_note,
            restore,
            save,
            targets,
            presets: RefCell::new(Vec::new()),
            quick,
            scales,
            advanced,
            modified: Cell::new(false),
            choosing: Cell::new(false),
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

    /// The switch, Back to default and Save as preset.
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
                let state = page.state.borrow();
                let command = if !state.chosen {
                    Command::Automatic
                } else {
                    Command::Profile(state.profile.clone())
                };
                drop(state);
                send(&page.client, button, command);
                if let Some(first) = page.scales.first() {
                    first.scale.grab_focus();
                }
            }
        });
        let weak = Rc::downgrade(self);
        self.save.connect_clicked(move |button| {
            if let Some(page) = weak.upgrade() {
                page.presets_dialogs.save(button.upcast_ref());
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

    /// Automatic or Choose, the depth, and the tiles.
    fn connect_choices(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.targets.mode.connect_active_name_notify(move |mode| {
            let Some(page) = weak.upgrade() else {
                return;
            };
            if page.updating.get() {
                return;
            }
            let choose = mode.active_name().as_deref() == Some("escolher");
            page.choosing.set(choose);
            page.targets
                .stack
                .set_visible_child_name(if choose { "escolher" } else { "auto" });
            if !choose && page.state.borrow().chosen {
                send(&page.client, mode, Command::Automatic);
            }
        });

        let weak = Rc::downgrade(self);
        self.depth.connect_active_name_notify(move |depth| {
            let Some(page) = weak.upgrade() else {
                return;
            };
            let index = depth.active() as usize;
            if let Some((_, about)) = depths().get(index) {
                page.depth_hint.set_text(about);
            }
            if !page.updating.get() && index < depths().len() {
                send(&page.client, depth, Command::Set("depth", index as f64));
            }
        });

        // A click, Enter or Space chooses; the arrows only move the focus.
        for list in [&self.targets.list, &self.targets.presets_box] {
            let weak = Rc::downgrade(self);
            list.connect_child_activated(move |_, child| {
                if let Some(page) = weak.upgrade() {
                    page.choose(child);
                }
            });
        }
    }

    /// Apply the profile of tile `child`, also the profile in use, which
    /// Automatic was playing, as the person's choice.
    fn choose(&self, child: &gtk::FlowBoxChild) {
        let tiles = self.presets.borrow();
        let Some(tile) = self
            .targets
            .tiles
            .iter()
            .chain(tiles.iter())
            .find(|tile| &tile.child == child)
        else {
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
        let focused = self.targets.presets_box.focus_child().is_some();
        for tile in presets.drain(..) {
            self.targets.presets_box.remove(&tile.child);
        }
        for name in names {
            let options = tr("Options of {preset}").replace("{preset}", name);
            let menu = gtk::MenuButton::builder()
                .icon_name("view-more-symbolic")
                .popover(&crate::presets::tile_menu())
                .css_classes(["flat", "circular"])
                .build();
            big_gtk_kit::tooltip::name_control(&menu, &options);
            let tile = tile(
                name,
                &gio::ThemedIcon::new(targets::PRESET_ICON),
                name,
                &tr("Profile saved by you"),
                Some(menu.upcast_ref()),
            );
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
            self.targets.presets_box.append(&tile.child);
            presets.push(tile);
        }
        focused
    }

    /// What the person changed, while the settings differ from the
    /// optimization's. The line is above the sliders: it changes once their
    /// handle is let go, so a dragged slider stays under the pointer.
    fn show_adjusted(&self) {
        if self.scales.iter().any(|slider| mixer::held(&slider.scale)) {
            return;
        }
        let modified = self.modified.get();
        self.adjusted.set_visible(modified);
        self.restore.set_visible(modified);
        let title = if modified {
            self.adjusted_note.text().to_string()
        } else {
            tr("Everything at normal")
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
        for question in &self.questions {
            question.show(state);
        }
        // An empty box would still take the column's spacing twice.
        self.prompts
            .set_visible(self.questions.iter().any(KindPrompt::shown));
        for note in &self.off_notes {
            note.set_visible(!state.enabled);
        }
        let settings = state.enabled && device_known;
        self.kind.set_sensitive(settings);
        self.targets.group.set_sensitive(settings);
        self.quick.set_visible(state.enabled);
        self.sound.set_visible(state.enabled);
        // BigSound refuses every write but the choice of optimization
        // while the device plays Original sound.
        let original = state.profile == targets::ORIGINAL;
        for note in &self.original_notes {
            note.set_visible(original && settings);
        }
        // A screen reader hears the toggles disabled only when they are.
        self.depth.set_sensitive(settings && !original);
        self.surround.set_sensitive(settings && !original);
        self.night.set_sensitive(settings && !original);
        for slider in &self.scales {
            slider.offer(!original);
        }
        self.advanced.set_sensitive(!original);
        self.show_targets(state);
        self.show_tiles(state);
        let depth = state.parameters.get("depth").copied().unwrap_or_default();
        self.depth
            .set_active_name(Some(&(depth.round().clamp(0.0, 3.0) as u32).to_string()));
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
    /// that brings it back, what Type of sound plays, and whether the
    /// settings are the optimization's.
    fn show_enhance(&self, state: &State) {
        let running = Running::of(state, crate::client::away(&self.client));
        self.show_banner(state);
        big_gtk_kit::switch::set_active(&self.enhance.switch, state.enabled);
        self.enhance.say(&enhance_note(running));
        set_class(&self.enhance.note, "error", running.blocked());
        let detail = (running == Running::NotLoaded).then_some(crate::client::RESTART_WIREPLUMBER);
        self.enhance.detail.set_visible(detail.is_some());
        self.enhance.detail.set_text(detail.unwrap_or_default());
        self.kind
            .set_subtitle(&glib::markup_escape_text(&kind_note(state)));
        let changed = changed_groups(&state.profile_changes);
        self.modified.set(!changed.is_empty());
        let said = tr("You changed: {settings}").replace("{settings}", &changed);
        self.adjusted_note.set_text(&said);
        self.show_adjusted();
    }

    /// Automatic or a chosen optimization, and what Automatic picks.
    fn show_targets(&self, state: &State) {
        if self.state.borrow().device != state.device {
            self.choosing.set(false);
        }
        let choose = state.chosen || self.choosing.get();
        self.targets
            .mode
            .set_active_name(Some(if choose { "escolher" } else { "auto" }));
        self.targets
            .stack
            .set_visible_child_name(if choose { "escolher" } else { "auto" });
        match targets::of_profile(&state.auto_profile) {
            Some(automatic) => {
                self.targets.auto_icon.set_from_gicon(&automatic.icon());
                self.targets.auto_row.set_title(&automatic.title());
                self.targets
                    .auto_row
                    .set_tooltip_text(Some(&automatic.subtitle(state.device_bluetooth)));
            }
            None => {
                self.targets.auto_icon.set_from_gicon(&device_icon(state));
                // A preset's name as it is: a row's title is markup.
                self.targets
                    .auto_row
                    .set_title(&glib::markup_escape_text(&targets::title(&state.profile)));
                self.targets.auto_row.set_tooltip_text(None);
            }
        }
    }

    /// The tiles of the optimizations and presets, the one playing chosen.
    fn show_tiles(&self, state: &State) {
        let focus_lost = self.sync_presets(&state.user_profiles);
        self.targets
            .presets_head
            .set_visible(!state.user_profiles.is_empty());
        self.targets
            .presets_box
            .set_visible(!state.user_profiles.is_empty());
        for (tile, target) in self.targets.tiles.iter().zip(&targets::TARGETS) {
            tile.describe(&target.subtitle(state.device_bluetooth));
        }
        let presets = self.presets.borrow();
        for tile in self.targets.tiles.iter().chain(presets.iter()) {
            tile.caption.set_visible(tile.profile == state.auto_profile);
            // The boxes select nothing themselves, since their arrows would
            // choose each tile they pass: the profile in use is marked here.
            let chosen = tile.profile == state.profile;
            if chosen {
                tile.child.set_state_flags(gtk::StateFlags::SELECTED, false);
            } else {
                tile.child.unset_state_flags(gtk::StateFlags::SELECTED);
            }
            tile.child
                .update_state(&[gtk::accessible::State::Selected(Some(chosen))]);
        }
        // A tile that held the focus went: the chosen tile takes it.
        if focus_lost {
            let chosen = self
                .targets
                .tiles
                .iter()
                .chain(presets.iter())
                .find(|tile| tile.child.state_flags().contains(gtk::StateFlags::SELECTED));
            if let Some(tile) = chosen.or(self.targets.tiles.first()) {
                tile.child.grab_focus();
            }
        }
        drop(presets);
        self.focus_revealed();
    }

    /// Show Choose with the tile of preset `name`, just imported, focused
    /// once the state lists it.
    pub fn reveal_preset(&self, name: &str) {
        self.choosing.set(true);
        let updating = self.updating.replace(true);
        self.targets.mode.set_active_name(Some("escolher"));
        self.updating.set(updating);
        self.targets.stack.set_visible_child_name("escolher");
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
