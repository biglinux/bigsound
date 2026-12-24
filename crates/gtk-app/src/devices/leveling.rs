//! The volume rows of a microphone's ⌄ on Microphones: whether the microphone
//! app's level daemon moves the volume with the voice nearest the
//! microphone, the limits it keeps to when somebody drew them, and Adjust
//! volume, which measures a voice once (see [`super::calibration`]). The
//! daemon levels the microphone in use. The app keeps all three by the
//! microphone's `node.name` (see [`bigsound_core::microphone_leveling`]).
use super::calibration;
use crate::client::{Client, Command, send};
use crate::controls::switch_row;
use crate::tr;
use bigsound_core::microphone_leveling::Leveling as Kept;
use bigsound_core::state::State;
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

/// The highest volume the level daemon sets, in percent: its
/// `agc::control::MAX_VOL_DB`, 60 log10(3) dB of cubic volume.
const MAX_PERCENT: f64 = 300.0;

/// How far around the volume in use the limits start, in percent.
const AROUND: f64 = 20.0;

pub(super) struct Leveling {
    /// The rows of a microphone's ⌄, in order.
    pub(super) rows: Vec<gtk::Widget>,
    adjusted: adw::ActionRow,
    adjust: gtk::Button,
    automatic_row: adw::ActionRow,
    automatic: gtk::Switch,
    /// The limits, on while there are any.
    limits_row: adw::ExpanderRow,
    low: gtk::SpinButton,
    high: gtk::SpinButton,
    apply: gtk::Button,
    /// The microphone's `node.name` and the name it shows.
    microphone: RefCell<(String, String)>,
    /// The microphone and its leveling the limits were last set from.
    shown: RefCell<Option<(String, Kept)>>,
    updating: Cell<bool>,
    client: Weak<Client>,
}

/// A row of a volume limit in percent, from `lower` to `upper`, and its
/// spin button, named after it.
fn limit_row(title: &str, lower: f64, upper: f64) -> (adw::ActionRow, gtk::SpinButton) {
    let spin = gtk::SpinButton::with_range(lower, upper, 1.0);
    spin.set_valign(gtk::Align::Center);
    spin.update_property(&[gtk::accessible::Property::Label(title)]);
    let row = adw::ActionRow::builder()
        .use_markup(false)
        .title(title)
        .build();
    row.add_suffix(&spin);
    row.set_activatable_widget(Some(&spin));
    (row, spin)
}

/// The row of Apply volume limits.
fn apply_row() -> (gtk::ListBoxRow, gtk::Button) {
    let apply = gtk::Button::builder()
        .label(tr("Apply volume limits"))
        .halign(gtk::Align::End)
        .margin_top(6)
        .margin_bottom(6)
        .margin_end(12)
        .css_classes(["suggested-action"])
        .build();
    let row = gtk::ListBoxRow::builder()
        .activatable(false)
        .focusable(false)
        .child(&apply)
        .build();
    row.update_property(&[gtk::accessible::Property::Label(
        &apply.label().unwrap_or_default(),
    )]);
    (row, apply)
}

impl Leveling {
    pub(super) fn new(client: &Weak<Client>) -> Rc<Self> {
        let adjusted = adw::ActionRow::builder()
            .title(tr("Volume for your voice"))
            .activatable(false)
            .build();
        adjusted.set_subtitle_lines(2);
        let adjust = gtk::Button::builder()
            .label(tr("Adjust volume"))
            .valign(gtk::Align::Center)
            .build();
        adjusted.add_suffix(&adjust);
        let automatic = gtk::Switch::new();
        let automatic_row = switch_row(&automatic, &tr("Adjust the volume automatically"), "");
        automatic_row.set_subtitle_lines(0);
        let limits_row = crate::layout::expander(
            &tr("Keep the volume between two limits"),
            &tr(
                "While Even out is on, the volume goes no higher than 100%, and stays at 100% on a microphone with no volume control of its own",
            ),
        );
        limits_row.set_show_enable_switch(true);
        limits_row.set_enable_expansion(false);
        let (low_row, low) = limit_row(&tr("Minimum volume (%)"), 0.0, MAX_PERCENT - 1.0);
        let (high_row, high) = limit_row(&tr("Maximum volume (%)"), 1.0, MAX_PERCENT);
        let (apply_row, apply) = apply_row();
        let rows = vec![
            automatic_row.clone().upcast(),
            limits_row.clone().upcast(),
            adjusted.clone().upcast(),
        ];
        limits_row.add_row(&low_row);
        limits_row.add_row(&high_row);
        limits_row.add_row(&apply_row);
        let leveling = Rc::new(Leveling {
            rows,
            adjusted,
            adjust,
            automatic_row,
            automatic,
            limits_row,
            low,
            high,
            apply,
            microphone: RefCell::default(),
            shown: RefCell::default(),
            updating: Cell::new(false),
            client: client.clone(),
        });
        leveling.connect();
        leveling
    }

    /// What Adjust volume, the automatic volume, its limits and Apply volume limits do.
    fn connect(self: &Rc<Self>) {
        let (weak, client) = (Rc::downgrade(self), self.client.clone());
        self.adjust.connect_clicked(move |button| {
            if let Some(leveling) = weak.upgrade() {
                let (name, device) = leveling.microphone.borrow().clone();
                calibration::open(button, &name, &device, &client);
            }
        });
        let weak = Rc::downgrade(self);
        self.automatic.connect_active_notify(move |automatic| {
            let Some(leveling) = weak.upgrade() else {
                return;
            };
            leveling.limits_row.set_visible(automatic.is_active());
            if leveling.updating.get() {
                return;
            }
            let microphone = leveling.microphone.borrow().0.clone();
            send(
                &leveling.client,
                automatic,
                Command::AutomaticVolume(microphone, automatic.is_active()),
            );
        });
        let weak = Rc::downgrade(self);
        self.limits_row.connect_enable_expansion_notify(move |row| {
            if let Some(leveling) = weak.upgrade()
                && !leveling.updating.get()
            {
                leveling.write(row, row.enables_expansion().then(|| leveling.limits()));
            }
        });
        // A limit moved past the other takes it along, one percent apart.
        let high = self.high.downgrade();
        self.low.connect_value_changed(move |low| {
            if let Some(high) = high.upgrade()
                && high.value() <= low.value()
            {
                high.set_value(low.value() + 1.0);
            }
        });
        let low = self.low.downgrade();
        self.high.connect_value_changed(move |high| {
            if let Some(low) = low.upgrade()
                && low.value() >= high.value()
            {
                low.set_value(high.value() - 1.0);
            }
        });
        let weak = Rc::downgrade(self);
        self.apply.connect_clicked(move |apply| {
            if let Some(leveling) = weak.upgrade() {
                leveling.write(apply, Some(leveling.limits()));
            }
        });
    }

    /// The limits the rows hold, in percent.
    fn limits(&self) -> (u32, u32) {
        let percent = |spin: &gtk::SpinButton| spin.value().round().clamp(0.0, MAX_PERCENT) as u32;
        (percent(&self.low), percent(&self.high))
    }

    /// Have the daemon keep the volume inside `range`, or drop the limits for
    /// `None`.
    fn write(&self, widget: &impl IsA<gtk::Widget>, range: Option<(u32, u32)>) {
        let microphone = self.microphone.borrow().0.clone();
        send(&self.client, widget, Command::LevelRange(microphone, range));
    }

    /// Show how the app levels the microphone `name`, called `device`, at
    /// `percent` and `muted` or not, `in_use` or not, as `state` tells.
    pub(super) fn show(
        &self,
        name: &str,
        device: &str,
        (percent, muted): (f64, bool),
        in_use: bool,
        state: &State,
    ) {
        self.microphone
            .replace((name.to_owned(), device.to_owned()));
        // GTK names a button after its label by a relation that outranks
        // the button's own name.
        self.adjust
            .reset_relation(gtk::AccessibleRelation::LabelledBy);
        self.adjust
            .update_property(&[gtk::accessible::Property::Label(
                &tr("Adjust the volume of {device}").replace("{device}", device),
            )]);
        let leveling = state
            .levels
            .get(name)
            .copied()
            .unwrap_or_else(|| Kept::unset(name));
        let subtitle = match &state.levels_error {
            Some(error) => crate::unread_cause(error),
            None if muted => tr("Unmute the microphone to adjust its volume"),
            None if leveling.calibrated => tr("Adjusted for your voice"),
            None if leveling.automatic => {
                tr("Optional: measure your voice to start from the right volume")
            }
            None => tr("Not adjusted yet: measure once for this microphone"),
        };
        self.adjusted.set_subtitle(&subtitle);
        self.adjust.set_sensitive(!muted);
        self.show_automatic(name, percent, in_use, leveling);
        // With the settings unread, the switch would show a default as the
        // person's choice.
        let read = state.levels_error.is_none();
        self.automatic_row.set_sensitive(read);
        if !read {
            self.limits_row.set_visible(false);
            self.automatic_row.set_subtitle("");
        }
    }

    /// The automatic volume of the microphone `name` at `percent`, `in_use` or
    /// not, as the app levels it.
    fn show_automatic(&self, name: &str, percent: f64, in_use: bool, leveling: Kept) {
        let fresh = self
            .shown
            .borrow()
            .as_ref()
            .is_none_or(|(shown, kept)| shown != name || *kept != leveling);
        self.updating.set(true);
        if fresh {
            // Around the volume in use until a range is kept.
            let (low, high) = leveling.range.map_or(
                (
                    (percent - AROUND).clamp(0.0, MAX_PERCENT - 1.0),
                    (percent + AROUND).clamp(1.0, MAX_PERCENT),
                ),
                |(low, high)| (f64::from(low), f64::from(high)),
            );
            self.low.set_value(low.round());
            self.high.set_value(high.round());
            self.shown.replace(Some((name.to_owned(), leveling)));
        }
        big_gtk_kit::switch::set_active(&self.automatic, leveling.automatic);
        self.limits_row.set_visible(leveling.automatic);
        let limited = leveling.range.is_some();
        if self.limits_row.enables_expansion() != limited {
            self.limits_row.set_enable_expansion(limited);
        }
        self.updating.set(false);
        let subtitle = if leveling.automatic {
            let followed = leveling.range.map_or_else(
                || tr("Follows the voice nearest the microphone and ignores quieter ones"),
                |range| follows(range, in_use),
            );
            format!("{followed}\n{}", calibration::timbre_notice())
        } else {
            tr("The volume stays where you leave it")
        };
        self.automatic_row.set_subtitle(&subtitle);
    }
}

/// What the level daemon does with a microphone kept to `(low, high)`,
/// `in_use` or not: it follows only the microphone in use.
pub(super) fn follows((low, high): (u32, u32), in_use: bool) -> String {
    let said = if in_use {
        tr("Follows your voice between {low}% and {high}%")
    } else {
        tr("Follows your voice between {low}% and {high}% while in use")
    };
    said.replace("{low}", &low.to_string())
        .replace("{high}", &high.to_string())
}
