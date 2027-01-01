//! What cleans the voice on Speak, a card each: "Reduce background noise"
//! with its switch, the quality of its AI model, its intensity and how
//! readily its voice detector hears a voice; "Reduce room echo" with Automatic, Always
//! or Off and what echo removal does now; "Only my voice" with Record
//! again and Delete my voice while it plays. The noise filter's voice gate
//! mutes the pauses while it runs.
//!
//! Only my voice runs VoxLock after the noise filter, or alone while the
//! filter is off: each choice turns its own on or off. Echo removal is
//! every microphone's; the voice detection, like the intensity, is the
//! microphone's chain's.
use super::voice_print::{self, Choice, Standing};
use super::{MicrophoneChain, Writer, canceler_note, echo_off};
use crate::controls::{Slider, Spec, Unit, inline_slider_row, slider_row};
use crate::layout::{advice, text, titled};
use crate::programs::experimental;
use crate::stacking::Stacking;
use crate::tr;
use bigsound_audio::GlobalId;
use bigsound_core::metadata::{FALLBACK_PLUGIN_MISSING, FALLBACK_VOICE_MISSING};
use bigsound_core::microphone_chains::{
    DFN3_RECOMMENDED, ECHO, ECHO_MODES, INTENSITY, MODEL, PAUSE_IN_SILENCE, VOICE_SENSITIVITY,
    VOICE_SENSITIVITY_MAX, VoicePrint,
};
use bigsound_core::state::State;
use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use std::cell::RefCell;
use std::rc::Rc;

/// A dropdown of `choices` at the end of a row, read as "`name`: choice".
fn choice_menu(choices: &[String], name: &str) -> gtk::DropDown {
    let words: Vec<&str> = choices.iter().map(String::as_str).collect();
    let menu = big_gtk_kit::dropdown::named_drop_down(
        gtk::DropDown::builder().model(&gtk::StringList::new(&words)),
        name,
    );
    menu.set_valign(gtk::Align::Center);
    menu
}

/// The head row of a card: `icon`, the `title` widget over `about`, and
/// `control` at the end; the row takes the focus itself, as GtkListBox
/// moves Tab to the next row only.
fn head_row(
    icon: &str,
    (title, about): (&gtk::Widget, &str),
    control: &impl IsA<gtk::Widget>,
) -> gtk::Box {
    let note = text(&["dim-label"]);
    note.set_text(about);
    let line = gtk::Box::builder()
        .spacing(14)
        .css_classes(["speak-head-row"])
        .build();
    line.append(
        &gtk::Image::builder()
            .icon_name(icon)
            .valign(gtk::Align::Center)
            .accessible_role(gtk::AccessibleRole::Presentation)
            .build(),
    );
    line.append(&titled(title, &note));
    line.append(control);
    line
}

/// A row of a card holding `parts`, one under the other, that a screen
/// reader reads as `title`.
fn card_row(title: &str, parts: &[&gtk::Widget]) -> gtk::ListBoxRow {
    let column = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(8)
        .css_classes(["card-row"])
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

/// A card of rows.
fn card(rows: &[&gtk::Widget]) -> gtk::ListBox {
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list", "speak-filter"])
        .build();
    for row in rows {
        list.append(*row);
    }
    list
}

/// A title label of `words`.
fn title(words: &str) -> gtk::Label {
    let label = text(&[]);
    label.set_text(words);
    label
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
    tr("Removes the voices of other people")
}

/// Record again and Delete my voice, hidden.
fn voice_on() -> (gtk::Box, gtk::Button, gtk::Button) {
    let button = |label: &str, icon: &str, name: &str, classes: &[&str]| {
        let (button, _) = crate::layout::icon_button(icon, label);
        button.set_valign(gtk::Align::Fill);
        for class in classes {
            button.add_css_class(class);
        }
        big_gtk_kit::tooltip::name_control(&button, name);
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

/// The note shown while command-line DFN3 tunings replace the recommended
/// ones, with its Back to default button.
fn tuned() -> (gtk::Box, gtk::Button) {
    let said = text(&["caption"]);
    said.set_hexpand(true);
    said.set_text(&tr(
        "Values set on the command line replace the recommended ones for the DFN3 model.",
    ));
    let restore = gtk::Button::builder()
        .label(tr("Back to default"))
        .valign(gtk::Align::Center)
        .build();
    let line = gtk::Box::builder().spacing(12).build();
    line.append(&said);
    line.append(&restore);
    (line, restore)
}

/// "Voice detection": how readily the noise filter's voice gate, which
/// mutes the pauses while the filter runs, hears a voice.
struct VoiceDetection {
    scale: gtk::Scale,
    row: adw::PreferencesRow,
    level: gtk::Label,
}

impl VoiceDetection {
    fn new() -> Self {
        let scale = big_gtk_kit::slider::with_range(
            gtk::Orientation::Horizontal,
            1.0,
            f64::from(VOICE_SENSITIVITY_MAX),
            1.0,
        );
        scale.set_digits(0);
        scale.set_round_digits(0);
        scale.set_draw_value(false);
        for level in 1..=VOICE_SENSITIVITY_MAX {
            scale.add_mark(f64::from(level), gtk::PositionType::Bottom, None);
        }
        let title = tr("Voice detection");
        scale.update_property(&[gtk::accessible::Property::Label(&title)]);
        let level = gtk::Label::new(None);
        let row = slider_row(
            &title,
            &tr(
                "Mutes the sound while no one speaks. 1 keeps quiet voices; 5 mutes more and may cut faint words.",
            ),
            &level,
            &scale,
            None,
        );
        // Not a number to type: the accent is the typed numbers'.
        level.remove_css_class("control-value");
        level.add_css_class("numeric");
        VoiceDetection { scale, row, level }
    }

    /// The sensitivity the slider holds.
    fn sensitivity(&self) -> u8 {
        (self.scale.value().round() as u8).clamp(1, VOICE_SENSITIVITY_MAX)
    }

    /// Say the sensitivity the slider holds.
    fn show_level(&self) {
        let level = self.sensitivity().to_string();
        self.level.set_text(&level);
        self.scale
            .update_property(&[gtk::accessible::Property::ValueText(&level)]);
    }
}

/// "Pause in silence": whether Maximum's model rests while no one speaks.
fn pause() -> (gtk::Switch, gtk::ListBoxRow) {
    let name = tr("Pause in silence");
    let about =
        tr("Saves processing and battery while no one speaks. A very quiet voice may be cut.");
    let switch = gtk::Switch::builder().valign(gtk::Align::Center).build();
    switch.update_property(&[
        gtk::accessible::Property::Label(&name),
        gtk::accessible::Property::Description(&about),
    ]);
    let note = text(&["caption", "dim-label"]);
    note.set_text(&about);
    let line = gtk::Box::builder().spacing(12).build();
    line.append(&titled(&title(&name), &note));
    line.append(&switch);
    (switch, card_row(&name, &[line.upcast_ref()]))
}

/// What the noise filter's AI model `model` costs and gives, by the word
/// the microphone app's `set model` takes.
fn model_note(model: &str) -> String {
    match model {
        "dpdfnet" => tr("AI model DPDFNet: removes more noise, using about 5 times the processor"),
        "voice-isolator" => tr(
            "AI model Voice Isolator: removes everything but your voice, using about 4 processor cores",
        ),
        "voice-isolator-vulkan" => tr(
            "AI model Voice Isolator: removes everything but your voice, using the graphics card",
        ),
        _ => tr("AI model DFN3: light on the processor"),
    }
}

pub(super) struct Cleaning {
    /// The cards, in the page's order.
    pub(super) noise_card: gtk::ListBox,
    pub(super) echo_card: gtk::ListBox,
    pub(super) voice_card: gtk::ListBox,
    /// The noise filter's switch, its tile in the accent while it runs, and
    /// what it does then or while it is off.
    noise: gtk::Switch,
    noise_icon: gtk::Image,
    noise_about: gtk::Label,
    /// Light or High quality, each an AI model, with what the one chosen
    /// costs and gives.
    quality: adw::ToggleGroup,
    quality_note: gtk::Label,
    intensity: Rc<Slider>,
    /// The rows shown while the noise filter runs, with the voice
    /// detection's: the quality and the intensity.
    quality_row: gtk::ListBoxRow,
    intensity_row: adw::PreferencesRow,
    /// Command-line DFN3 tunings, while they replace the recommended ones.
    tuned: gtk::ListBoxRow,
    restore: gtk::Button,
    echo: gtk::DropDown,
    echo_note: gtk::Label,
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
    detection: VoiceDetection,
    /// Whether the Voice Isolator rests while no one speaks, in the voice
    /// detection's place.
    pause: gtk::Switch,
    pause_row: gtk::ListBoxRow,
    /// Said while the microphone in use has filters of its own.
    pub(super) scope: gtk::Label,
    writer: Rc<Writer>,
    /// Whether Only my voice can be chosen here, once asked.
    asked: Rc<voice_print::Asked>,
    /// The microphone in use: its node and `node.name`.
    pub(super) microphone: RefCell<Option<(GlobalId, String)>>,
}

impl Cleaning {
    pub(super) fn new(writer: &Rc<Writer>) -> Rc<Self> {
        let noise_title = tr("Reduce background noise");
        let noise = gtk::Switch::builder().valign(gtk::Align::Center).build();
        noise.update_property(&[gtk::accessible::Property::Label(&noise_title)]);
        let noise_icon = gtk::Image::builder()
            .icon_name("microphone-sensitivity-high-symbolic")
            .pixel_size(22)
            .valign(gtk::Align::Center)
            .css_classes(["icon-tile"])
            .accessible_role(gtk::AccessibleRole::Presentation)
            .build();
        let noise_name = text(&["title-3"]);
        noise_name.set_text(&noise_title);
        let noise_about = text(&["dim-label"]);
        let noise_words = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(2)
            .hexpand(true)
            .valign(gtk::Align::Center)
            .build();
        noise_words.append(&noise_name);
        noise_words.append(&noise_about);
        let noise_head = gtk::Box::builder().spacing(12).build();
        noise_head.append(&noise_icon);
        noise_head.append(&noise_words);
        noise_head.append(&noise);
        let quality_title = tr("Quality");
        let quality = crate::programs::quality_group(&quality_title, true);
        let quality_note = text(&["caption", "dim-label"]);
        quality_note.set_hexpand(true);
        let quality_line = gtk::Box::builder().spacing(12).build();
        let quality_name = title(&quality_title);
        // A label that wraps narrows to fill the height of stacked choices.
        quality_name.set_wrap(false);
        quality_line.append(&quality_name);
        quality_line.append(&Stacking::new(&quality));
        let quality_row = card_row(
            &quality_title,
            &[quality_line.upcast_ref(), quality_note.upcast_ref()],
        );
        let weak = Rc::downgrade(writer);
        let mut spec = Spec::new(INTENSITY, "", "", 0.0, 100.0, 1.0, 1.0, Unit::Percent);
        spec.title = tr("Intensity");
        let intensity = Slider::new(spec, gtk::Orientation::Horizontal, false, move |slider| {
            if let Some(writer) = weak.upgrade() {
                writer.drag(INTENSITY, slider.scale.value().round().to_string());
            }
        });
        let intensity_row = inline_slider_row(&tr("Intensity"), &intensity.value, &intensity.scale);
        let (tuned_line, restore) = tuned();
        let tuned = card_row(&noise_title, &[tuned_line.upcast_ref()]);
        tuned.set_visible(false);
        let detection = VoiceDetection::new();
        let (pause, pause_row) = pause();
        let noise_card = card(&[
            card_row(&noise_title, &[noise_head.upcast_ref()]).upcast_ref(),
            quality_row.upcast_ref(),
            intensity_row.upcast_ref(),
            detection.row.upcast_ref(),
            pause_row.upcast_ref(),
            tuned.upcast_ref(),
        ]);

        let echo_title = tr("Reduce room echo");
        let echo_words: Vec<String> = ECHO_MODES
            .iter()
            .map(|mode| match *mode {
                "auto" => tr("Automatic"),
                "on" => tr("Always"),
                _ => echo_off(),
            })
            .collect();
        let echo = choice_menu(&echo_words, &echo_title);
        let echo_note = gtk::Label::builder()
            .valign(gtk::Align::Center)
            .css_classes(["status-tag", "caption"])
            .build();
        let echo_named = gtk::Box::builder().spacing(8).build();
        echo_named.append(&title(&echo_title));
        echo_named.append(&echo_note);
        let echo_head = head_row(
            "audio-speakers-symbolic",
            (
                echo_named.upcast_ref(),
                &tr(
                    "Removes from the recording the sound you hear on speakers connected to the computer",
                ),
            ),
            &echo,
        );
        let echo_card = card(&[card_row(&echo_title, &[echo_head.upcast_ref()]).upcast_ref()]);

        let voice_title = tr("Only my voice");
        let voice = gtk::Switch::builder().valign(gtk::Align::Center).build();
        voice.update_property(&[
            gtk::accessible::Property::Label(&voice_title),
            gtk::accessible::Property::Description(&voice_about()),
        ]);
        let voice_head = head_row(
            "system-users-symbolic",
            (
                experimental(&title(&voice_title)).upcast_ref(),
                &voice_about(),
            ),
            &voice,
        );
        let (voice_off, voice_off_text) = voice_off();
        let (voice_on, record_again, delete) = voice_on();
        let (fallback, fallback_text, record) = fallback();
        let voice_card = card(&[card_row(
            &voice_title,
            &[
                voice_head.upcast_ref(),
                voice_off.upcast_ref(),
                voice_on.upcast_ref(),
                fallback.upcast_ref(),
            ],
        )
        .upcast_ref()]);

        let scope = text(&["dim-label", "caption"]);
        scope.set_visible(false);
        let cleaning = Rc::new(Cleaning {
            noise_card,
            echo_card,
            voice_card,
            noise,
            noise_icon,
            noise_about,
            quality,
            quality_note,
            intensity,
            quality_row,
            intensity_row,
            tuned,
            restore,
            echo,
            echo_note,
            voice,
            voice_off,
            voice_off_text,
            voice_on,
            fallback,
            fallback_text,
            record,
            detection,
            pause,
            pause_row,
            scope,
            writer: writer.clone(),
            asked: Rc::default(),
            microphone: RefCell::default(),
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

    /// What the choices and the switches do.
    fn connect(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.noise.connect_active_notify(move |switch| {
            if let Some(cleaning) = weak
                .upgrade()
                .filter(|cleaning| !cleaning.writer.updating.get())
            {
                cleaning.noise_switched(switch);
            }
        });
        let weak = Rc::downgrade(self);
        self.quality.connect_active_name_notify(move |quality| {
            let (Some(cleaning), Some(model)) = (weak.upgrade(), quality.active_name()) else {
                return;
            };
            cleaning.quality_note.set_text(&model_note(&model));
            cleaning.offer_detection(cleaning.noise.is_active());
            if !cleaning.writer.updating.get() && cleaning.noise.is_active() {
                cleaning
                    .writer
                    .chain(quality, vec![(MODEL, model.to_string())]);
            }
        });
        let weak = Rc::downgrade(&self.writer);
        self.echo.connect_selected_notify(move |menu| {
            let mode = ECHO_MODES.get(menu.selected() as usize);
            if let (Some(writer), Some(mode)) = (weak.upgrade(), mode) {
                let chain = writer.chain.borrow().clone();
                match chain {
                    // The filters of every microphone off: on again for it alone.
                    Some(chain) if *mode != super::ECHO_OFF && !chain.filters_on => {
                        if !writer.updating.get() {
                            chain.wake(&writer.client, menu, ECHO, mode);
                        }
                    }
                    _ => writer.every(menu, vec![(ECHO, (*mode).to_owned())]),
                }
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
        self.detection.scale.connect_value_changed(move |_| {
            if let Some(cleaning) = weak.upgrade() {
                cleaning.detection.show_level();
                let level = cleaning.detection.sensitivity().to_string();
                cleaning.writer.drag(VOICE_SENSITIVITY, level);
            }
        });
        let weak = Rc::downgrade(&self.writer);
        self.pause.connect_active_notify(move |switch| {
            if let Some(writer) = weak.upgrade().filter(|writer| !writer.updating.get()) {
                let word = super::switch_word(switch.is_active());
                writer.chain(switch, vec![(PAUSE_IN_SILENCE, word)]);
            }
        });
        let weak = Rc::downgrade(&self.writer);
        self.restore.connect_clicked(move |restore| {
            if let Some(writer) = weak.upgrade() {
                let sets = DFN3_RECOMMENDED
                    .iter()
                    .map(|(word, value)| (*word, (*value).to_owned()))
                    .collect();
                writer.every(restore, sets);
            }
        });
    }

    /// The person turned the noise filter on or off with `switch`; on, it
    /// plays the model of the quality shown.
    fn noise_switched(&self, switch: &gtk::Switch) {
        let on = switch.is_active();
        self.offer_noise_controls(on);
        let writer = &self.writer;
        let Some(chain) = writer.chain.borrow().clone() else {
            return;
        };
        if let Some(model) = self.quality.active_name().filter(|_| on) {
            writer.chain(switch, vec![(MODEL, model.to_string())]);
        }
        // Each change carries the filter's state: an earlier change's write
        // may still be queued, or fail.
        chain.write_noise(&writer.client, switch, on);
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

    /// The voice detection, shown while the noise filter is `on` with a
    /// quality whose model has the voice gate; Maximum has none, and shows the
    /// pause in silence.
    fn offer_detection(&self, on: bool) {
        let gated = !self
            .quality
            .active_name()
            .is_some_and(|model| crate::programs::is_voice_isolator(&model));
        self.detection.row.set_visible(on && gated);
        self.pause_row.set_visible(on && !gated);
    }

    /// The quality, the intensity and the voice detection shown while the
    /// noise filter is `on`, from the switch on: they wait for no write; the tile
    /// takes the accent and the card says what the filter does.
    fn offer_noise_controls(&self, on: bool) {
        self.quality_row.set_visible(on);
        self.intensity_row.set_visible(on);
        self.offer_detection(on);
        crate::processing::set_class(&self.noise_icon, "accent-tile", on);
        self.noise_about.set_text(&if on {
            tr("Removes fan, keyboard, traffic and room noise")
        } else {
            tr("Off: background noise stays, good for music")
        });
    }

    /// Show the noise filter and Only my voice of `chain`, the one the
    /// microphone in use, called `device`, plays, why it plays without Only
    /// my voice when the engine's `fallback` says, and echo removal and the
    /// silence as `state` tells; the intensity moves when the settings are
    /// `fresh`.
    pub(super) fn show(
        &self,
        state: &State,
        (chain, fresh): (Option<&MicrophoneChain>, bool),
        (device, fallback): (Option<&str>, Option<&str>),
    ) {
        self.noise.set_sensitive(chain.is_some());
        self.quality.set_sensitive(chain.is_some());
        let voxlock = chain.is_some_and(MicrophoneChain::only_my_voice);
        let noise_on = chain.is_some_and(MicrophoneChain::noise_on);
        self.offer_noise_controls(noise_on);
        // Without a microphone nobody chose to leave the noise in.
        self.noise_about.set_visible(chain.is_some());
        big_gtk_kit::switch::set_active(&self.noise, noise_on);
        if let Some(chain) = chain {
            let model = chain.view.model.as_str();
            if self.quality.active_name().as_deref() != Some(model) {
                crate::programs::show_quality(&self.quality, model);
            }
            self.quality_note.set_text(&model_note(model));
            let scale = &self.intensity.scale;
            if fresh && !crate::mixer::held(scale) {
                scale.set_value(f64::from(chain.view.mic_intensity));
            }
            let detection = &self.detection.scale;
            if fresh && !crate::mixer::held(detection) {
                detection.set_value(f64::from(chain.view.voice_sensitivity));
            }
            self.detection.show_level();
            big_gtk_kit::switch::set_active(&self.pause, chain.view.pause_in_silence);
        }
        big_gtk_kit::switch::set_active(&self.voice, voxlock);
        self.show_standing();
        let fallback = fallback.filter(|_| voxlock);
        self.voice_on.set_visible(voxlock && fallback.is_none());
        self.fallback.set_visible(fallback.is_some());
        self.fallback_text
            .set_text(&fallback.map(fallback_note).unwrap_or_default());
        self.record
            .set_visible(fallback == Some(FALLBACK_VOICE_MISSING));
        let own = chain.is_some_and(|chain| chain.view.own);
        self.scope.set_visible(own);
        if let Some(device) = device.filter(|_| own) {
            self.scope.set_text(
                &tr("Only for {device}, which has filters of its own").replace("{device}", device),
            );
        }
        let shared = state.shared.as_ref();
        self.tuned
            .set_visible(shared.is_some_and(|shared| shared.dfn3_tuned));
        self.echo.set_sensitive(shared.is_some());
        if let Some(mode) = shared.and_then(|shared| {
            let off = !shared.mic;
            ECHO_MODES.iter().position(|mode| {
                *mode
                    == if off {
                        super::ECHO_OFF
                    } else {
                        shared.echo.as_str()
                    }
            })
        }) {
            self.echo
                .set_selected(u32::try_from(mode).unwrap_or_default());
        }
        let note = match (shared, &state.shared_error) {
            (None, Some(error)) => crate::unread_cause(error),
            (None, None) => tr("Reading the settings"),
            (Some(shared), _) if shared.echo == super::ECHO_OFF => echo_off(),
            (Some(shared), _) => {
                canceler_note(shared, state.canceler.as_ref(), state.configuration_loaded)
            }
        };
        self.echo_note.set_text(&note);
        self.echo
            .update_property(&[gtk::accessible::Property::Description(&note)]);
    }
}
