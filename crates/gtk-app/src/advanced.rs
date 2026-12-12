//! Advanced settings: every control of the chain a person tunes, in the
//! order the sound passes through them, the equalizer's by its way to the
//! Equalizer page.
use crate::angle::Angle;
use crate::client::Client;
use crate::controls::{Controls, Slider, Spec, Unit, slider_row, switch_row};
use crate::head_models::HeadModels;
use crate::presets::Presets;
use crate::{icon_tile, n, targets, tr};
use big_bass::control::{Control, hrtf};
use bigsound_core::state::State;
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::Cell;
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

/// The page's head: which device the settings apply to, which the label it
/// returns says, Save as preset, and the note of Original sound, which it
/// returns too.
fn intro_group(
    presets: &Rc<Presets>,
) -> (adw::PreferencesGroup, gtk::Label, gtk::Button, gtk::Box) {
    let intro = gtk::Label::builder()
        .xalign(0.0)
        .wrap(true)
        .hexpand(true)
        .css_classes(["dim-label"])
        .build();
    let save = gtk::Button::builder()
        .child(
            &adw::ButtonContent::builder()
                .icon_name("document-save-symbolic")
                .label(tr("Save as profile…"))
                .build(),
        )
        .valign(gtk::Align::Center)
        .build();
    let weak = Rc::downgrade(presets);
    save.connect_clicked(move |button| {
        if let Some(presets) = weak.upgrade() {
            presets.save(button.upcast_ref());
        }
    });
    let head = gtk::Box::builder().spacing(12).build();
    head.append(&intro);
    head.append(&save);
    let top = adw::PreferencesGroup::new();
    top.add(&head);
    let original = crate::processing::original_note();
    top.add(&original);
    (top, intro, save, original)
}

/// The way to the Equalizer page, with the label that says what the
/// equalizer plays.
fn equalizer_group() -> (adw::PreferencesGroup, gtk::Label) {
    let equalizer = gtk::Label::builder()
        .css_classes(["dim-label"])
        .valign(gtk::Align::Center)
        .build();
    let row = adw::ActionRow::builder()
        .title(tr("Equalizer"))
        .subtitle(tr(
            "Raises or lowers what is already in the music, with twelve points",
        ))
        .activatable(true)
        .action_name("navigation.push")
        .action_target(&"equalizer".to_variant())
        .build();
    row.add_prefix(&icon_tile(&targets::equalizer_icon()));
    row.add_suffix(&equalizer);
    row.add_suffix(
        &gtk::Image::builder()
            .icon_name("go-next-symbolic")
            .accessible_role(gtk::AccessibleRole::Presentation)
            .build(),
    );
    let group = adw::PreferencesGroup::new();
    group.add(&row);
    (group, equalizer)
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

/// Depth: the head model, Amount, then Speaker angle and Speaker height, the
/// angle of the virtual speakers; with the row and slider of Amount.
fn head_and_angles(
    controls: &Controls,
    client: &Weak<Client>,
    updating: &Rc<Cell<bool>>,
) -> (
    adw::PreferencesGroup,
    Rc<HeadModels>,
    (adw::PreferencesRow, gtk::Scale),
    [Rc<Angle>; 2],
) {
    let depth = adw::PreferencesGroup::builder().title(tr("Depth")).build();
    let head_models = HeadModels::new(client, updating);
    depth.add(&head_models.row);
    let amount = amount_row(controls);
    depth.add(&amount.0);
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
    for angle in &angles {
        depth.add(&angle.row);
    }
    (depth, head_models, amount, angles)
}

/// Volume and protection: the input gain, the clipping protection's switch, and
/// the ceiling and the release, which apply with it on: each row and its
/// slider.
fn protection_group(
    controls: &Controls,
) -> (
    adw::PreferencesGroup,
    gtk::Switch,
    [(adw::PreferencesRow, gtk::Scale); 2],
) {
    let protection = adw::PreferencesGroup::builder()
        .title(tr("Volume and protection"))
        .build();
    protection.add(&detail_row(controls, "bigbass:loudness_db"));
    let limiter = controls.switch("bigloud:limiter");
    protection.add(&switch_row(
        &limiter,
        &tr("Clipping protection"),
        &tr("Holds peaks before they distort"),
    ));
    let limited = ["bigloud:ceiling_db", "bigloud:release_ms"].map(|param| {
        let slider = controls.slider(detail(param), gtk::Orientation::Horizontal, true);
        let row = value_row(&slider);
        protection.add(&row);
        (row, slider.scale.clone())
    });
    (protection, limiter, limited)
}

pub struct Advanced {
    pub page: adw::PreferencesPage,
    /// Clipping protection, where the note above 100 % leads.
    pub limiter: gtk::Switch,
    intro: gtk::Label,
    save: gtk::Button,
    /// Why the settings are unavailable while the device plays Original sound.
    original_note: gtk::Box,
    /// Why nothing here is heard while processing is off.
    off_note: gtk::Box,
    /// The groups of settings under the head, unavailable in either case.
    groups: Vec<adw::PreferencesGroup>,
    equalizer: gtk::Label,
    /// Ceiling and release, which apply with the protection on: each row
    /// and its slider.
    limited: [(adw::PreferencesRow, gtk::Scale); 2],
    protection: adw::PreferencesGroup,
    depth: adw::PreferencesGroup,
    head_models: Rc<HeadModels>,
    /// Amount's row and slider.
    amount: (adw::PreferencesRow, gtk::Scale),
    /// Speaker angle and Speaker height.
    angles: [Rc<Angle>; 2],
}

impl Advanced {
    pub fn new(
        controls: &Controls,
        presets: &Rc<Presets>,
        client: &Weak<Client>,
        updating: &Rc<Cell<bool>>,
    ) -> Self {
        let page = adw::PreferencesPage::new();
        let (top, intro, save, original_note) = intro_group(presets);
        let off_note = crate::processing::off_line();
        top.add(&off_note);
        page.add(&top);
        let group = |title: &str| adw::PreferencesGroup::builder().title(title).build();

        let bass = group(&tr("Bass boost"));
        bass.add(&detail_row(controls, "bigbass:target_freq"));
        bass.add(&switch_row(
            &controls.switch("bigbass:cut_dry_lows"),
            &tr("Filter original bass"),
            &tr("Removes the bass the speaker cannot play, after recreating it"),
        ));
        page.add(&bass);

        let clarity = group(&tr("Clarity"));
        clarity.add(&detail_row(controls, "bigclarity:target_freq"));
        page.add(&clarity);

        let stereo = group(&tr("Stereo"));
        stereo.add(&detail_row(controls, "bigspace:width"));
        stereo.add(&detail_row(controls, "bigspace:bass_keep_hz"));
        page.add(&stereo);

        let (depth, head_models, amount, angles) = head_and_angles(controls, client, updating);
        page.add(&depth);

        let (equalizer_group, equalizer) = equalizer_group();
        page.add(&equalizer_group);

        let (protection, limiter, limited) = protection_group(controls);
        page.add(&protection);

        Advanced {
            page,
            limiter,
            intro,
            save,
            original_note,
            off_note,
            groups: vec![
                bass,
                clarity,
                stereo,
                depth.clone(),
                equalizer_group,
                protection.clone(),
            ],
            equalizer,
            limited,
            protection,
            depth,
            head_models,
            amount,
            angles,
        }
    }

    /// Name the device the settings apply to, by the name the status card
    /// gives it.
    pub fn show_device(&self, name: &str) {
        self.intro.set_text(
            &tr("They apply to {device}. The groups follow the order the sound passes through them.")
                .replace("{device}", name),
        );
    }

    /// Show `state`, whose optimization sets `reference`; called with the
    /// shared `updating` flag set.
    pub fn sync(&self, state: &State) {
        // BigSound refuses every write while the device plays Original
        // sound, and nothing here is heard while processing is off.
        let original = state.profile == targets::ORIGINAL;
        self.original_note.set_visible(original);
        self.off_note.set_visible(!state.enabled && !original);
        let settings = state.enabled && !original;
        self.save.set_sensitive(settings);
        for group in &self.groups {
            group.set_sensitive(settings);
        }
        self.equalizer
            .set_text(&crate::equalizer::listen::curve_title(state));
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
        self.head_models.sync(state);
        // The angle places the speakers of a voicing: Natural or Intense.
        let voiced = state
            .parameters
            .get("bighrtf:mode")
            .is_some_and(|mode| *mode > 0.5);
        for angle in &self.angles {
            angle.sync(state, voiced);
        }
        let (row, scale) = &self.amount;
        row.set_sensitive(voiced);
        // A screen reader hears a slider disabled only when the slider
        // itself is insensitive, not its row.
        scale.set_sensitive(voiced);
        self.depth.set_description(
            (!voiced)
                .then(|| {
                    tr("Amount, speaker angle and height apply with Soft, Natural or Intense depth")
                })
                .as_deref(),
        );
    }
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
