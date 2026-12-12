//! What cleans the voice on Speak: the card of "Remove background noise"
//! with Light or High quality and the "?" that tells them apart in plain
//! words first; under it the filter's intensity while it runs, "Only my
//! voice" with Record again and Delete my voice while it plays, and "Reduce
//! the echo" with what echo removal does now.
//!
//! Only my voice runs VoxLock after the noise filter, or alone while the
//! filter is off: each switch turns its own on or off.
use super::voice_print::{self, Choice, Standing};
use super::{ECHO_AUTOMATIC, ECHO_OFF, MicrophoneChain, Writer, canceler_note, echo_off};
use crate::controls::{Slider, Spec, Unit, worded_row};
use crate::home::{advice, text, titled};
use crate::programs::experimental;
use crate::tr;
use bigsound_audio::GlobalId;
use bigsound_core::metadata::{FALLBACK_PLUGIN_MISSING, FALLBACK_VOICE_MISSING};
use bigsound_core::microphone_chains::{ECHO, INTENSITY, MODEL, VoicePrint};
use bigsound_core::state::State;
use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::RefCell;
use std::rc::{Rc, Weak};

pub(super) struct Cleaning {
    /// The noise filter's card.
    pub(super) card: gtk::Box,
    /// Intensity, Only my voice and Reduce the echo.
    pub(super) list: adw::PreferencesGroup,
    noise: gtk::Switch,
    /// Light or High quality.
    quality: adw::ToggleGroup,
    voice: gtk::Switch,
    /// Why Only my voice cannot be chosen, while it cannot.
    voice_off: gtk::Box,
    voice_off_text: gtk::Label,
    /// Record again and Delete my voice, while Only my voice plays.
    voice_on: gtk::Box,
    /// While the microphone plays without Only my voice, which is on: why,
    /// with Record your voice when a voice is what it lacks.
    fallback: gtk::Box,
    fallback_text: gtk::Label,
    record: gtk::Button,
    intensity: Rc<Slider>,
    /// The intensity's row, shown while the noise filter runs.
    intensity_row: adw::PreferencesRow,
    echo: gtk::Switch,
    echo_note: gtk::Label,
    /// The last mode of echo removal other than off, which the switch turns
    /// back on.
    echo_mode: RefCell<String>,
    /// Said while the microphone in use has filters of its own.
    pub(super) scope: gtk::Label,
    writer: Rc<Writer>,
    /// Whether Only my voice can be chosen here, once asked.
    asked: Rc<voice_print::Asked>,
    /// The microphone in use: its node and `node.name`.
    pub(super) microphone: RefCell<Option<(GlobalId, String)>>,
}

/// A line of the "?": `name` in bold, then what it is.
fn said(classes: &[&str], name: &str, about: &str) -> gtk::Label {
    let label = text(classes);
    label.set_max_width_chars(44);
    label.set_markup(&format!(
        "<b>{}</b>: {}",
        glib::markup_escape_text(name),
        glib::markup_escape_text(about),
    ));
    label
}

/// The "?" beside the noise choice, and what it opens.
fn help_button() -> gtk::MenuButton {
    let heading = text(&["heading"]);
    heading.set_text(&tr("Which to choose?"));
    let column = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(8)
        .margin_top(6)
        .margin_bottom(6)
        .margin_start(6)
        .margin_end(6)
        .build();
    column.append(&heading);
    column.append(&said(&[], &tr("Light"), &tr("fast, removes common noise.")));
    column.append(&said(
        &[],
        &tr("High quality"),
        &tr("removes more, uses more of the computer."),
    ));
    column.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    column.append(&said(
        &["dim-label", "caption"],
        &tr("Technical details"),
        &tr("Light uses DeepFilterNet3 (about 40 ms of delay). High quality uses DPDFNet-2 at 48 kHz (about 60 ms; some 5 times the processing)."),
    ));
    let name = tr("What Light and High quality are");
    let button = gtk::MenuButton::builder()
        .child(&gtk::Label::new(Some("?")))
        .popover(&gtk::Popover::builder().child(&column).build())
        .valign(gtk::Align::Center)
        .css_classes(["circular"])
        .build();
    big_gtk_kit::tooltip::name_control(&button, &name);
    button
}

/// The noise filter's intensity in words, its row and its slider.
fn intensity(writer: &Weak<Writer>) -> (adw::PreferencesRow, Rc<Slider>) {
    let mut spec = Spec::new(INTENSITY, "", "", 0.0, 100.0, 1.0, 1.0, Unit::Percent);
    spec.title = tr("Noise filter intensity");
    let writer = writer.clone();
    let slider = Slider::new(spec, gtk::Orientation::Horizontal, false, move |slider| {
        if let Some(writer) = writer.upgrade() {
            writer.drag(INTENSITY, slider.scale.value().round().to_string());
        }
    });
    (worded_row(&slider, None), slider)
}

/// The noise filter's card: its tile, which takes the accent while it runs,
/// its title over what it does, its switch, and Light or High quality with
/// the "?"; the card, the switch and the quality.
fn noise_card() -> (gtk::Box, gtk::Switch, adw::ToggleGroup) {
    let feature = tr("Remove background noise");
    let about = tr("Fan, keyboard, dog and street go away; your voice stays");
    let tile = gtk::Image::builder()
        .icon_name("microphone-sensitivity-high-symbolic")
        .pixel_size(22)
        .valign(gtk::Align::Center)
        .css_classes(["icon-tile"])
        .accessible_role(gtk::AccessibleRole::Presentation)
        .build();
    let title = text(&["title-2"]);
    title.set_text(&feature);
    let note = text(&["dim-label"]);
    note.set_text(&about);
    let switch = gtk::Switch::builder().valign(gtk::Align::Center).build();
    switch.update_property(&[
        gtk::accessible::Property::Label(&feature),
        gtk::accessible::Property::Description(&about),
    ]);
    let tinted = tile.downgrade();
    switch.connect_active_notify(move |switch| {
        if let Some(tile) = tinted.upgrade() {
            crate::processing::set_class(&tile, "accent-tile", switch.is_active());
        }
    });
    let head = gtk::Box::builder().spacing(12).build();
    head.append(&tile);
    head.append(&titled(&title, &note));
    head.append(&switch);
    let quality = crate::programs::quality_group(&tr("Noise filter quality"));
    quality.set_hexpand(true);
    let choice = gtk::Box::builder().spacing(10).build();
    choice.append(&quality);
    choice.append(&help_button());
    let card = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(16)
        .accessible_role(gtk::AccessibleRole::Group)
        .css_classes(["card", "listen-hero"])
        .build();
    card.update_property(&[gtk::accessible::Property::Label(&feature)]);
    card.append(&head);
    card.append(&choice);
    (card, switch, quality)
}

/// A row of the list holding `parts`, one under the other, that a screen
/// reader reads as `title`. The row takes the focus itself: GtkListBox
/// moves Tab to the next row only, so a row with nothing to focus, as Only
/// my voice unavailable, would end the list there.
fn filter_row(title: &str, parts: &[&gtk::Widget]) -> gtk::ListBoxRow {
    let column = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(8)
        .css_classes(["slider-row"])
        .build();
    for part in parts {
        column.append(*part);
    }
    let row = gtk::ListBoxRow::builder()
        .activatable(false)
        .child(&column)
        .build();
    row.update_property(&[gtk::accessible::Property::Label(title)]);
    row
}

/// The line that says why Only my voice cannot be chosen, hidden.
fn voice_off() -> (gtk::Box, gtk::Label) {
    let line = gtk::Box::builder()
        .spacing(8)
        .visible(false)
        .css_classes(["voice-print-off"])
        .build();
    line.append(
        &gtk::Image::builder()
            .icon_name("dialog-information-symbolic")
            .valign(gtk::Align::Start)
            .accessible_role(gtk::AccessibleRole::Presentation)
            .build(),
    );
    let said = text(&["caption"]);
    said.set_hexpand(true);
    line.append(&said);
    (line, said)
}

/// Why the microphone plays without Only my voice, with "Record your
/// voice", hidden.
fn fallback() -> (gtk::Box, gtk::Label, gtk::Button) {
    let (line, said) = advice();
    line.add_css_class("caution");
    said.set_hexpand(true);
    said.set_selectable(true);
    let record = gtk::Button::builder()
        .label(tr("Record your voice"))
        .valign(gtk::Align::Center)
        .build();
    line.append(&record);
    (line, said, record)
}

/// Why a microphone with Only my voice on plays without it, as the
/// engine's `fallback` word names it.
fn fallback_note(word: &str) -> String {
    match word {
        FALLBACK_VOICE_MISSING => {
            tr("Other voices get through: no voice is recorded for Only my voice.")
        }
        FALLBACK_PLUGIN_MISSING => tr(
            "Other voices get through: Only my voice is not installed (the voxlock-native package).",
        ),
        other => tr("Other voices get through: {reason}").replace("{reason}", other),
    }
}

/// What Only my voice does.
fn voice_about() -> String {
    tr("Also removes other voices near you and the TV")
}

/// A filter's line, as a row's: `feature` over `note`, the title made by
/// `title`, and its switch.
fn filter_line(
    feature: &str,
    note: &str,
    title: impl FnOnce(&gtk::Label) -> gtk::Widget,
) -> (gtk::Box, gtk::Switch) {
    let switch = gtk::Switch::builder().valign(gtk::Align::Center).build();
    switch.update_property(&[
        gtk::accessible::Property::Label(feature),
        gtk::accessible::Property::Description(note),
    ]);
    let name = text(&[]);
    name.set_text(feature);
    let note_label = text(&["dim-label", "caption"]);
    note_label.set_text(note);
    let line = gtk::Box::builder().spacing(12).build();
    line.append(&titled(&title(&name), &note_label));
    line.append(&switch);
    (line, switch)
}

/// Record again and Delete my voice, hidden.
fn voice_on() -> (gtk::Box, gtk::Button, gtk::Button) {
    let button = |label: &str, icon: &str, name: &str, classes: &[&str]| {
        // Not an AdwButtonContent: it names the button after its label over
        // the name set here.
        let content = gtk::Box::builder().spacing(6).build();
        content.append(
            &gtk::Image::builder()
                .icon_name(icon)
                .accessible_role(gtk::AccessibleRole::Presentation)
                .build(),
        );
        content.append(&gtk::Label::new(Some(label)));
        let button = gtk::Button::builder()
            .child(&content)
            .css_classes(classes)
            .build();
        voice_print::named(&button, name);
        button
    };
    let record_again = button(
        &tr("Record again"),
        "media-record-symbolic",
        &tr("Record your voice again"),
        &[],
    );
    let delete = button(
        &tr("Delete my voice"),
        "user-trash-symbolic",
        &tr("Delete the recording of your voice"),
        &["flat", "destructive-action"],
    );
    let actions = gtk::Box::builder().spacing(12).visible(false).build();
    actions.append(&record_again);
    actions.append(&delete);
    (actions, record_again, delete)
}

impl Cleaning {
    pub(super) fn new(writer: &Rc<Writer>) -> Rc<Self> {
        let (card, noise, quality) = noise_card();
        let (intensity_row, intensity) = intensity(&Rc::downgrade(writer));
        let (voice_line, voice) = filter_line(&tr("Only my voice"), &voice_about(), |title| {
            experimental(title).upcast()
        });
        let (voice_off, voice_off_text) = voice_off();
        let (voice_on, record_again, delete) = voice_on();
        let (fallback, fallback_text, record) = fallback();
        let (echo_line, echo) = filter_line(
            &tr("Reduce the echo"),
            &tr("Turn it on if the person you talk to hears their own voice back"),
            |title| title.clone().upcast(),
        );
        let echo_note = text(&["dim-label", "caption"]);
        let scope = text(&["dim-label", "caption"]);
        scope.set_visible(false);

        let list = adw::PreferencesGroup::new();
        list.add(&intensity_row);
        list.add(&filter_row(
            &tr("Only my voice"),
            &[
                voice_line.upcast_ref(),
                voice_off.upcast_ref(),
                voice_on.upcast_ref(),
                fallback.upcast_ref(),
            ],
        ));
        list.add(&filter_row(
            &tr("Reduce the echo"),
            &[echo_line.upcast_ref(), echo_note.upcast_ref()],
        ));
        let cleaning = Rc::new(Cleaning {
            card,
            list,
            noise,
            quality,
            voice,
            voice_off,
            voice_off_text,
            voice_on,
            fallback,
            fallback_text,
            record,
            intensity,
            intensity_row,
            echo,
            echo_note,
            scope,
            writer: writer.clone(),
            asked: Rc::default(),
            microphone: RefCell::default(),
            echo_mode: RefCell::new(ECHO_AUTOMATIC.to_owned()),
        });
        cleaning.show_standing();
        cleaning.connect();
        cleaning.connect_voice(&record_again, &delete);
        cleaning
    }

    /// What Record again `again`, Record your voice and Delete my voice
    /// `delete` do.
    fn connect_voice(self: &Rc<Self>, again: &gtk::Button, delete: &gtk::Button) {
        let weak = Rc::downgrade(self);
        delete.connect_clicked(move |button| {
            let weak = weak.clone();
            voice_print::delete(button, move || {
                if let Some(cleaning) = weak.upgrade() {
                    crate::client::refresh(&cleaning.writer.client);
                    cleaning.check();
                    cleaning.voice.grab_focus();
                }
            });
        });
        for button in [again, &self.record] {
            let weak = Rc::downgrade(self);
            button.connect_clicked(move |button| {
                if let Some(choice) = weak.upgrade().and_then(|cleaning| cleaning.choice()) {
                    voice_print::record(button, choice);
                }
            });
        }
    }

    /// What the switches and the noise choice do.
    fn connect(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.noise.connect_active_notify(move |switch| {
            let Some(cleaning) = weak.upgrade() else {
                return;
            };
            let writer = &cleaning.writer;
            let chain = writer.chain.borrow().clone();
            if let (Some(chain), false) = (chain, writer.updating.get()) {
                let on = switch.is_active();
                chain.write_noise(&writer.client, switch, on);
                cleaning.offer_noise_controls(on);
            }
        });
        let weak = Rc::downgrade(self);
        self.quality.connect_active_name_notify(move |quality| {
            if let (Some(cleaning), Some(model)) = (weak.upgrade(), quality.active_name()) {
                cleaning
                    .writer
                    .chain(quality, vec![(MODEL, model.to_string())]);
            }
        });
        let weak = Rc::downgrade(self);
        self.voice.connect_active_notify(move |switch| {
            if let Some(cleaning) = weak
                .upgrade()
                .filter(|cleaning| !cleaning.writer.updating.get())
            {
                cleaning.voice_switched(switch);
            }
        });
        let weak = Rc::downgrade(self);
        self.echo.connect_active_notify(move |switch| {
            let Some(cleaning) = weak.upgrade() else {
                return;
            };
            if cleaning.writer.updating.get() {
                return;
            }
            let on = switch.is_active();
            // On again, it takes back the mode More options set.
            let mode = cleaning.echo_mode.borrow().clone();
            let chain = cleaning.writer.chain.borrow().clone();
            match chain {
                Some(chain) if on && !chain.filters_on => {
                    chain.wake(&cleaning.writer.client, switch, ECHO, &mode);
                }
                _ => {
                    let mode = if on { mode } else { ECHO_OFF.to_owned() };
                    cleaning.writer.every(switch, vec![(ECHO, mode)]);
                }
            }
        });
    }

    /// The person turned Only my voice on or off with `switch`. On, it
    /// plays only with a voice recorded; otherwise the switch goes back
    /// off while the voice is recorded or the reason it cannot is said.
    fn voice_switched(self: &Rc<Self>, switch: &gtk::Switch) {
        let Some(chain) = self.writer.chain.borrow().clone() else {
            return;
        };
        let recorded = matches!(
            self.asked.standing.borrow().as_ref(),
            Some(Ok(VoicePrint { voice: true, .. }))
        );
        if !switch.is_active() || recorded {
            chain.write_voice(&self.writer.client, switch, switch.is_active());
            return;
        }
        // Turned back off once this change of the switch has run its course:
        // GtkSwitch reports the state it was turning to after its handlers.
        let weak = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            if let Some(cleaning) = weak.upgrade() {
                let updating = cleaning.writer.updating.replace(true);
                big_gtk_kit::switch::set_active(&cleaning.voice, false);
                cleaning.writer.updating.set(updating);
            }
        });
        if let Some(choice) = self.choice() {
            voice_print::choose(switch, choice);
        }
    }

    /// Only my voice for the microphone in use and the chain it plays now;
    /// `None` while either is unknown.
    fn choice(self: &Rc<Self>) -> Option<Choice> {
        let microphone = self.microphone.borrow().clone()?;
        let chain = self.writer.chain.borrow().clone()?;
        let (client, voice) = (self.writer.client.clone(), self.voice.downgrade());
        let use_it = Rc::new(move || {
            if let Some(voice) = voice.upgrade() {
                chain.write_voice(&client, &voice, true);
            }
        });
        let weak = Rc::downgrade(self);
        let told = Rc::new(move |standing: &Standing| {
            if let Some(cleaning) = weak.upgrade() {
                cleaning.asked.standing.replace(Some(standing.clone()));
                cleaning.show_standing();
            }
        });
        Some(Choice {
            microphone,
            use_it,
            told,
        })
    }

    /// Ask whether Only my voice can be chosen here, unless that is being
    /// asked already.
    pub(super) fn check(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.asked.ask(move || {
            if let Some(cleaning) = weak.upgrade() {
                cleaning.show_standing();
            }
        });
    }

    /// Only my voice offered while this computer can use it, else
    /// unavailable with the reason; unavailable while unknown, and without
    /// a chain to play it on. Playing, it stays usable to be turned off.
    fn show_standing(&self) {
        let standing = self.asked.standing.borrow();
        let reason = standing.as_ref().and_then(voice_print::unavailable);
        let usable = voice_print::offered(standing.as_ref(), self.voice.is_active());
        self.voice
            .set_sensitive(usable && self.writer.chain.borrow().is_some());
        self.voice_off.set_visible(reason.is_some());
        self.voice_off_text
            .set_text(reason.as_deref().unwrap_or_default());
        // A screen reader hears why the switch is unavailable.
        let about = reason.unwrap_or_else(voice_about);
        self.voice
            .update_property(&[gtk::accessible::Property::Description(&about)]);
    }

    /// The quality usable and the intensity shown while the noise filter is
    /// `on`, from the switch's click on: they wait for no write.
    fn offer_noise_controls(&self, on: bool) {
        self.quality.set_sensitive(on);
        self.intensity_row.set_visible(on);
    }

    /// Show the noise filter and Only my voice of `chain`, the one the
    /// microphone in use, called `device`, plays, why it plays without Only
    /// my voice when the engine's `fallback` says, and echo removal as
    /// `state` tells; the intensity moves when the settings are `fresh`.
    pub(super) fn show(
        &self,
        state: &State,
        (chain, fresh): (Option<&MicrophoneChain>, bool),
        (device, fallback): (Option<&str>, Option<&str>),
    ) {
        self.noise.set_sensitive(chain.is_some());
        let voxlock = chain.is_some_and(MicrophoneChain::only_my_voice);
        let noise_on = chain.is_some_and(MicrophoneChain::noise_on);
        self.offer_noise_controls(noise_on);
        big_gtk_kit::switch::set_active(&self.noise, noise_on);
        big_gtk_kit::switch::set_active(&self.voice, voxlock);
        self.show_standing();
        let fallback = fallback.filter(|_| voxlock);
        self.voice_on.set_visible(voxlock && fallback.is_none());
        self.fallback.set_visible(fallback.is_some());
        self.fallback_text
            .set_text(&fallback.map(fallback_note).unwrap_or_default());
        self.record
            .set_visible(fallback == Some(FALLBACK_VOICE_MISSING));
        if let Some(chain) = chain {
            self.quality.set_active_name(Some(&chain.view.model));
            let scale = &self.intensity.scale;
            if fresh && !crate::mixer::held(scale) {
                scale.set_value(f64::from(chain.view.mic_intensity));
            }
        }
        let own = chain.is_some_and(|chain| chain.view.own);
        self.scope.set_visible(own);
        if let Some(device) = device.filter(|_| own) {
            self.scope.set_text(
                &tr("Only for {device}, which has filters of its own").replace("{device}", device),
            );
        }
        let shared = state.shared.as_ref();
        if let Some(shared) = shared.filter(|shared| shared.echo != ECHO_OFF) {
            self.echo_mode.replace(shared.echo.clone());
        }
        self.echo.set_sensitive(shared.is_some());
        big_gtk_kit::switch::set_active(
            &self.echo,
            shared.is_some_and(|shared| shared.mic && shared.echo != ECHO_OFF),
        );
        let note = match (shared, &state.shared_error) {
            (None, Some(error)) => crate::unread_cause(error),
            (None, None) => tr("Reading the settings"),
            (Some(shared), _) if shared.echo == ECHO_OFF => echo_off(),
            (Some(shared), _) => canceler_note(shared, state.canceler.as_ref()),
        };
        self.echo_note.set_text(&note);
        self.echo
            .update_property(&[gtk::accessible::Property::Description(&note)]);
    }
}
