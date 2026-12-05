//! Adjust to my taste, for the output in use: what the person changed with
//! Back to normal, then each sound once, its amount on top and its finer
//! settings under it: bass, enveloping sound, the equalizer, stereo and
//! protection, and the profiles the person saved.
use crate::angle::Angle;
use crate::client::{Client, Command, send};
use crate::controls::{
    Controls, Slider, Spec, Unit, slider_row, switch_row, titled_row, worded_row,
};
use crate::head_models::HeadModels;
use crate::presets::Presets;
use crate::processing::{back_to_normal, changed_groups, way_row};
use crate::{n, targets, tr};
use big_bass::control::{Control, hrtf};
use bigsound_core::state::State;
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

/// The detailed controls: parameter, title, subtitle, the module's range,
/// the step shown, the factor from the parameter's value to the number
/// shown, and the unit.
type Detail = (
    &'static str,
    &'static str,
    &'static str,
    Control,
    f64,
    f64,
    Unit,
);
const DETAILED: [Detail; 7] = [
    (
        "bigbass:target_freq",
        n("Bass frequency"),
        n("Where the speaker stops playing bass; below it the bass is recreated from harmonics"),
        big_bass::TARGET_FREQ,
        1.0,
        1.0,
        Unit::Hz,
    ),
    (
        "bigclarity:target_freq",
        n("Clarity frequency"),
        n("From here up, treble harmonics add brightness"),
        big_clarity::TARGET_FREQ,
        0.1,
        0.001,
        Unit::KHz,
    ),
    (
        "bigspace:width",
        n("Stereo width"),
        n("Opens the sides; 1.0 leaves it as it is. Raise it with care."),
        big_space::WIDTH,
        0.01,
        1.0,
        Unit::Times,
    ),
    (
        "bigspace:bass_keep_hz",
        n("Bass center"),
        n("Below this frequency the bass stays in the center, without widening"),
        big_space::BASS_KEEP_HZ,
        1.0,
        1.0,
        Unit::Hz,
    ),
    (
        "bigbass:loudness_db",
        n("Input gain"),
        n("Volume before the protection; careful with distortion"),
        big_bass::LOUDNESS_DB,
        0.5,
        1.0,
        Unit::Db,
    ),
    (
        "bigloud:ceiling_db",
        n("Output ceiling"),
        n("The highest level that reaches the output"),
        big_loud::CEILING_DB,
        0.1,
        1.0,
        Unit::Db,
    ),
    (
        "bigloud:release_ms",
        n("Protection release"),
        n("Shorter sounds denser and louder, longer sounds cleaner"),
        big_loud::RELEASE_MS,
        1.0,
        1.0,
        Unit::Ms,
    ),
];

fn detail(param: &str) -> Spec {
    let (param, title, subtitle, control, step, factor, unit) = *DETAILED
        .iter()
        .find(|detail| detail.0 == param)
        .expect("a detailed control");
    let (min, max) = (control.min * factor, control.max * factor);
    Spec::new(param, title, subtitle, min, max, step, factor, unit)
}

/// The row of the detailed control `param`.
fn detail_row(controls: &Controls, param: &str) -> adw::PreferencesRow {
    value_row(&controls.slider(detail(param), gtk::Orientation::Horizontal, true))
}

/// A row of a detailed control: the title and the number on one line, the
/// slider under them.
fn value_row(slider: &Slider) -> adw::PreferencesRow {
    slider.hint.set_halign(gtk::Align::End);
    slider_row(
        &slider.spec.title,
        &slider.spec.subtitle,
        &slider.value,
        &slider.scale,
        Some(&slider.hint),
    )
}

/// The finer settings of a sound, closed: `title` over `subtitle`.
fn fine_settings(title: &str, subtitle: &str) -> adw::ExpanderRow {
    let row = adw::ExpanderRow::builder()
        .title(title)
        .subtitle(subtitle)
        .build();
    // AdwExpanderRow (libadwaita 1.10) names its header, not the list
    // item that holds it.
    row.update_property(&[gtk::accessible::Property::Label(title)]);
    row
}

/// The names and descriptions of the values 0 to 3 of Enveloping sound.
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

/// The head: the output the settings apply to over what the person
/// changed, Back to normal, and the notes of Original sound and of
/// processing off.
fn head_group() -> (
    adw::PreferencesGroup,
    adw::ActionRow,
    gtk::Button,
    gtk::Box,
    gtk::Box,
) {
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
    let head = adw::ActionRow::builder().use_markup(false).build();
    head.add_suffix(&restore);
    let group = adw::PreferencesGroup::new();
    group.add(&head);
    let original = crate::processing::original_note();
    let off = crate::processing::off_line();
    group.add(&original);
    group.add(&off);
    (group, head, restore, original, off)
}

/// Bass in words, and under it its fine settings: the frequency and Filter
/// original bass; the group and the slider of Bass.
fn bass_group(controls: &Controls) -> (adw::PreferencesGroup, Rc<Slider>) {
    let bass = controls.slider(
        Spec::amount(
            "bigbass:mix",
            n("Bass"),
            n("Strengthens the bass the speaker plays and recreates what it cannot"),
        ),
        gtk::Orientation::Horizontal,
        false,
    );
    let fine = fine_settings(
        &tr("Fine bass settings"),
        &tr("Where the speaker stops playing bass"),
    );
    fine.add_row(&detail_row(controls, "bigbass:target_freq"));
    fine.add_row(&switch_row(
        &controls.switch("bigbass:cut_dry_lows"),
        &tr("Filter original bass"),
        &tr("Removes the bass the speaker cannot play, after recreating it"),
    ));
    let group = adw::PreferencesGroup::new();
    group.add(&worded_row(&bass, None));
    group.add(&fine);
    (group, bass)
}

/// Amount: how much of the HRTF plays against the direct sound, its
/// row and its slider.
fn amount_row(controls: &Controls) -> (adw::PreferencesRow, gtk::Scale) {
    let spec = Spec::new(
        "bighrtf:amount",
        n("Amount"),
        n(
            "How far the sound moves out of your head: the direct sound mixed with the virtual speakers",
        ),
        hrtf::AMOUNT.min * 100.0,
        hrtf::AMOUNT.max * 100.0,
        1.0,
        100.0,
        Unit::Percent,
    );
    let slider = controls.slider(spec, gtk::Orientation::Horizontal, true);
    // Out of its group, "Amount" alone would not say of what.
    slider
        .scale
        .update_property(&[gtk::accessible::Property::Label(&tr("Amount of depth"))]);
    (value_row(&slider), slider.scale.clone())
}

/// Enveloping sound's parts: its group, the four values with the line that
/// describes the one chosen, and its fine settings: the head model,
/// Amount, Speaker angle and Speaker height.
struct Surround {
    group: adw::PreferencesGroup,
    depth: adw::ToggleGroup,
    hint: gtk::Label,
    head_models: Rc<HeadModels>,
    amount: (adw::PreferencesRow, gtk::Scale),
    angles: [Rc<Angle>; 2],
}

impl Surround {
    fn new(controls: &Controls, client: &Weak<Client>, updating: &Rc<Cell<bool>>) -> Self {
        let title = tr("Enveloping sound");
        let depth = adw::ToggleGroup::builder().hexpand(true).build();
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
        let hint = crate::home::text(&["caption", "dim-label"]);
        let values = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(8)
            .css_classes(["slider-row"])
            .build();
        values.append(&depth);
        values.append(&hint);
        let head_models = HeadModels::new(client, updating);
        let amount = amount_row(controls);
        let angles = [
            Angle::new(
                (
                    "bighrtf:azimuth",
                    &hrtf::AZIMUTHS,
                    &[15.0, hrtf::NATURAL_AZIMUTH, hrtf::INTENSE_AZIMUTH, 90.0],
                ),
                &tr("Speaker angle"),
                &tr(
                    "How far to each side of the front the virtual speakers stand: wider opens the stage. Changing it pauses the sound for a moment.",
                ),
                client,
                updating,
            ),
            Angle::new(
                ("bighrtf:elevation", &hrtf::ELEVATIONS, &hrtf::ELEVATIONS),
                &tr("Speaker height"),
                &tr(
                    "How far above or below your ears the virtual speakers stand. Changing it pauses the sound for a moment.",
                ),
                client,
                updating,
            ),
        ];
        let fine = fine_settings(
            &tr("Fine enveloping sound settings"),
            &tr("Head model, angle and height of the speakers"),
        );
        fine.add_row(&head_models.row);
        fine.add_row(&amount.0);
        for angle in &angles {
            fine.add_row(&angle.row);
        }
        let group = adw::PreferencesGroup::builder().title(&title).build();
        group.add(&titled_row(&title, &values));
        group.add(&fine);
        // The toggles are read with the line that describes the value chosen.
        let described = depth.downgrade();
        hint.connect_label_notify(move |hint| {
            if let Some(depth) = described.upgrade() {
                depth
                    .upcast_ref::<gtk::Widget>()
                    .update_property(&[gtk::accessible::Property::Description(&hint.label())]);
            }
        });
        Surround {
            group,
            depth,
            hint,
            head_models,
            amount,
            angles,
        }
    }
}

/// Stereo and protection: the stereo width and Clipping protection, and
/// under them the fine settings, the ceiling and the release applying with
/// the protection on: the group, the switch and those two rows with their
/// sliders.
fn protection_group(
    controls: &Controls,
) -> (
    adw::PreferencesGroup,
    gtk::Switch,
    [(adw::PreferencesRow, gtk::Scale); 2],
) {
    let group = adw::PreferencesGroup::builder()
        .title(tr("Stereo and protection"))
        .build();
    group.add(&detail_row(controls, "bigspace:width"));
    let limiter = controls.switch("bigloud:limiter");
    group.add(&switch_row(
        &limiter,
        &tr("Clipping protection"),
        &tr("Holds peaks before they distort"),
    ));
    let fine = fine_settings(
        &tr("Fine settings"),
        &tr("Clarity, bass center, ceiling and recovery"),
    );
    fine.add_row(&detail_row(controls, "bigclarity:target_freq"));
    fine.add_row(&detail_row(controls, "bigspace:bass_keep_hz"));
    let limited = ["bigloud:ceiling_db", "bigloud:release_ms"].map(|param| {
        let slider = controls.slider(detail(param), gtk::Orientation::Horizontal, true);
        let row = value_row(&slider);
        fine.add_row(&row);
        (row, slider.scale.clone())
    });
    fine.add_row(&detail_row(controls, "bigbass:loudness_db"));
    group.add(&fine);
    (group, limiter, limited)
}

/// My profiles: Save as profile… and the way to the saved ones.
fn profiles_group(presets: &Rc<Presets>) -> (adw::PreferencesGroup, adw::ActionRow) {
    let save = adw::ActionRow::builder()
        .title(tr("Save as profile…"))
        .activatable(true)
        .build();
    let weak = Rc::downgrade(presets);
    save.connect_activated(move |row| {
        if let Some(presets) = weak.upgrade() {
            presets.save(row.upcast_ref());
        }
    });
    let group = adw::PreferencesGroup::builder()
        .title(tr("My profiles"))
        .build();
    group.add(&save);
    group.add(&way_row(
        "profiles",
        None,
        &tr("Saved profiles"),
        &tr("Use, rename, import or export"),
    ));
    (group, save)
}

pub struct Taste {
    pub page: adw::PreferencesPage,
    /// Clipping protection, where the note above 100 % leads.
    pub limiter: gtk::Switch,
    /// The output over what the person changed, and Back to normal.
    head: adw::ActionRow,
    restore: gtk::Button,
    /// Why the settings are unavailable while the device plays Original sound.
    original_note: gtk::Box,
    /// Why nothing here is heard while processing is off.
    off_note: gtk::Box,
    /// The groups of settings under the head, unavailable in either case.
    groups: Vec<adw::PreferencesGroup>,
    /// Save as profile, unavailable in either case too.
    save: adw::ActionRow,
    /// Bass, which a screen reader hears unavailable only when the slider
    /// itself is.
    bass: Rc<Slider>,
    /// Ceiling and release, which apply with the protection on: each row
    /// and its slider.
    limited: [(adw::PreferencesRow, gtk::Scale); 2],
    protection: adw::PreferencesGroup,
    surround: Surround,
    state: RefCell<State>,
    client: Weak<Client>,
    updating: Rc<Cell<bool>>,
}

impl Taste {
    pub fn new(
        controls: &Controls,
        presets: &Rc<Presets>,
        client: &Weak<Client>,
        updating: &Rc<Cell<bool>>,
    ) -> Rc<Self> {
        let page = adw::PreferencesPage::new();
        let (top, head, restore, original_note, off_note) = head_group();
        page.add(&top);
        let (bass, bass_slider) = bass_group(controls);
        page.add(&bass);
        let surround = Surround::new(controls, client, updating);
        page.add(&surround.group);
        let equalizer = adw::PreferencesGroup::new();
        equalizer.add(&way_row(
            "equalizer",
            Some(&targets::equalizer_icon()),
            &tr("Equalizer"),
            &tr("Draw the sound's curve, point by point"),
        ));
        page.add(&equalizer);
        let (protection, limiter, limited) = protection_group(controls);
        page.add(&protection);
        let (profiles, save) = profiles_group(presets);
        page.add(&profiles);
        let taste = Rc::new(Taste {
            page,
            limiter,
            head,
            restore,
            original_note,
            off_note,
            groups: vec![bass, surround.group.clone(), equalizer, protection.clone()],
            save,
            bass: bass_slider,
            limited,
            protection,
            surround,
            state: RefCell::default(),
            client: client.clone(),
            updating: updating.clone(),
        });
        taste.connect();
        taste
    }

    /// Back to normal and the values of Enveloping sound.
    fn connect(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.restore.connect_clicked(move |button| {
            if let Some(taste) = weak.upgrade() {
                let command = back_to_normal(&taste.state.borrow());
                send(&taste.client, button, command);
                // Back to normal goes once nothing is changed.
                taste.head.grab_focus();
            }
        });
        let weak = Rc::downgrade(self);
        self.surround
            .depth
            .connect_active_name_notify(move |depth| {
                let Some(taste) = weak.upgrade() else {
                    return;
                };
                let index = depth.active() as usize;
                if let Some((_, about)) = depths().get(index) {
                    taste.surround.hint.set_text(about);
                }
                if !taste.updating.get() && index < depths().len() {
                    send(&taste.client, depth, Command::Set("depth", index as f64));
                }
            });
    }

    /// Name the output the settings apply to as the person calls it.
    pub fn show_device(&self, name: &str) {
        self.head.set_title(name);
    }

    /// Show `state`; called with the shared `updating` flag set.
    pub fn sync(&self, state: &State) {
        self.state.replace(state.clone());
        let changed = changed_groups(&state.profile_changes);
        self.head.set_subtitle(&if changed.is_empty() {
            tr("Everything at normal")
        } else {
            tr("You changed: {settings}").replace("{settings}", &changed)
        });
        self.restore.set_visible(!changed.is_empty());
        // BigSound refuses every write while the device plays Original
        // sound, and nothing here is heard while processing is off.
        let original = state.profile == targets::ORIGINAL;
        self.original_note.set_visible(original);
        self.off_note.set_visible(!state.enabled && !original);
        let settings = state.enabled && !original;
        self.save.set_sensitive(settings);
        self.restore.set_sensitive(settings);
        for group in &self.groups {
            group.set_sensitive(settings);
        }
        self.bass.offer(settings);
        let limiter = state
            .parameters
            .get("bigloud:limiter")
            .is_none_or(|on| *on > 0.5);
        for (row, scale) in &self.limited {
            row.set_sensitive(limiter);
            // GTK reports a widget disabled to a screen reader only when the
            // widget itself is insensitive, not its row.
            scale.set_sensitive(limiter);
        }
        self.protection.set_description(
            (!limiter)
                .then(|| tr("Ceiling and release apply with the protection on"))
                .as_deref(),
        );
        let surround = &self.surround;
        surround.head_models.sync(state);
        let depth = state.parameters.get("depth").copied().unwrap_or_default();
        surround
            .depth
            .set_active_name(Some(&(depth.round().clamp(0.0, 3.0) as u32).to_string()));
        // The angle places the speakers of a voicing: Natural or Intense.
        let voiced = state
            .parameters
            .get("bighrtf:mode")
            .is_some_and(|mode| *mode > 0.5);
        for angle in &surround.angles {
            angle.sync(state, voiced);
        }
        let (row, scale) = &surround.amount;
        row.set_sensitive(voiced);
        // A screen reader hears a slider disabled only when the slider
        // itself is insensitive, not its row.
        scale.set_sensitive(voiced);
        surround.group.set_description(
            (!voiced)
                .then(|| {
                    tr("Amount, speaker angle and height apply with Soft, Natural or Intense depth")
                })
                .as_deref(),
        );
    }
}

#[cfg(test)]
mod tests {
    #![expect(
        clippy::disallowed_methods,
        reason = "tests read only files they made, the repository holds or /proc shows"
    )]
    use super::*;

    /// Every bundled profile's values sit on the detailed sliders, and the
    /// bundled profiles are the targets' but Original sound, which BigSound
    /// plays without a graph, and Studio Reference, a profile of the
    /// command line and a base of presets without a tile.
    #[test]
    fn bundled_profiles_fit_the_controls() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../core/data/profiles");
        let mut found = Vec::new();
        for entry in std::fs::read_dir(dir).unwrap() {
            let profile: serde_json::Value =
                serde_json::from_slice(&std::fs::read(entry.unwrap().path()).unwrap()).unwrap();
            let name = profile["name"].as_str().unwrap();
            found.push(name.to_owned());
            for (param, _, _, control, step, factor, _) in DETAILED {
                let (min, max) = (control.min * factor, control.max * factor);
                let shown = profile["params"][param].as_f64().unwrap() * factor;
                let steps = (shown - min) / step;
                assert!((min..=max).contains(&shown), "{name} {param}");
                assert!((steps - steps.round()).abs() < 1e-6, "{name} {param}");
            }
        }
        found.sort_unstable();
        let mut expected: Vec<&str> = targets::TARGETS
            .iter()
            .map(|target| target.profile)
            .filter(|profile| *profile != targets::ORIGINAL)
            .chain(["Studio Reference"])
            .collect();
        expected.sort_unstable();
        assert_eq!(found, expected);
    }
}
