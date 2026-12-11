//! What cleans the voice on Speak, a card each: "Reduce background noise"
//! with Off, Economical or High quality, its intensity and how readily its
//! voice detector hears a voice; "Reduce room echo" with Automatic, Always
//! or Off and what echo removal does now; "Only my voice" with Record
//! again and Delete my voice while it plays; and "Silence when I'm not
//! speaking".
//!
//! Only my voice runs VoxLock after the noise filter, or alone while the
//! filter is off: each choice turns its own on or off. Echo removal and
//! the silence are every microphone's; the voice detection, like the
//! intensity, is the microphone's chain's.
use super::voice_print::{self, Choice, Standing};
use super::{MicrophoneChain, Writer, canceler_note, echo_off, switch_word};
use crate::controls::{Slider, Spec, Unit, inline_slider_row, slider_row};
use crate::layout::{advice, text, titled};
use crate::programs::experimental;
use crate::tr;
use bigsound_audio::GlobalId;
use bigsound_core::metadata::{FALLBACK_PLUGIN_MISSING, FALLBACK_VOICE_MISSING};
use bigsound_core::microphone_chains::{
    DFN3_RECOMMENDED, ECHO, ECHO_MODES, INTENSITY, MODEL, VOICE_GATE, VOICE_SENSITIVITY,
    VOICE_SENSITIVITY_MAX, VoicePrint,
};
use bigsound_core::state::State;
use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The noise filter's choices, in the dropdown's order: off, then each
/// model by the word the microphone app's `set model` takes.
const NOISE_MODELS: [Option<&str>; 3] = [None, Some("dfn3"), Some("dpdfnet")];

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

/// The note shown while command-line DFN3 tunings replace the recommended
/// ones, with its Back to default button.
fn tuned() -> (gtk::Box, gtk::Button) {
    let said = text(&["caption"]);
    said.set_hexpand(true);
    said.set_text(&tr(
        "Values set on the command line replace the recommended ones for the Economical noise filter.",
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

/// "Silence when I'm not speaking": the noise model's voice gate, and how
/// readily its detector hears a voice, a row of the noise filter's card.
struct VoiceGate {
    switch: gtk::Switch,
    detection: gtk::Scale,
    detection_row: adw::PreferencesRow,
    level: gtk::Label,
    /// The gate shown last: the switch moves only when it changes.
    shown: Cell<Option<bool>>,
    /// Whether a noise filter runs, which the detection is shown with.
    filtering: Cell<bool>,
}

impl VoiceGate {
    fn new() -> Self {
        let switch = gtk::Switch::builder().valign(gtk::Align::Center).build();
        let detection = big_gtk_kit::slider::with_range(
            gtk::Orientation::Horizontal,
            1.0,
            f64::from(VOICE_SENSITIVITY_MAX),
            1.0,
        );
        detection.set_digits(0);
        detection.set_round_digits(0);
        detection.set_draw_value(false);
        for level in 1..=VOICE_SENSITIVITY_MAX {
            detection.add_mark(f64::from(level), gtk::PositionType::Bottom, None);
        }
        let title = tr("Voice detection");
        detection.update_property(&[gtk::accessible::Property::Label(&title)]);
        let level = gtk::Label::new(None);
        let detection_row = slider_row(
            &title,
            &tr(
                "1 keeps quiet voices and lets more noise through; 5 mutes more noise and may cut faint words.",
            ),
            &level,
            &detection,
            None,
        );
        // Not a number to type: the accent is the typed numbers'.
        level.remove_css_class("control-value");
        level.add_css_class("numeric");
        VoiceGate {
            switch,
            detection,
            detection_row,
            level,
            shown: Cell::new(None),
            filtering: Cell::new(false),
        }
    }

    /// The sensitivity the slider holds.
    fn sensitivity(&self) -> u8 {
        (self.detection.value().round() as u8).clamp(1, VOICE_SENSITIVITY_MAX)
    }

    /// Show the sensitivity the slider holds, and the slider only while a
    /// noise filter runs with the gate on.
    fn show_level(&self) {
        let level = self.sensitivity().to_string();
        self.level.set_text(&level);
        self.detection
            .update_property(&[gtk::accessible::Property::ValueText(&level)]);
        self.detection_row.set_visible(
            self.filtering.get() && self.switch.is_sensitive() && self.switch.is_active(),
        );
    }

    /// Show the gate of every microphone's `shared` settings, offered once
    /// they are read.
    fn show(&self, shared: Option<&bigsound_core::microphone_chains::SharedView>) {
        self.switch.set_sensitive(shared.is_some());
        if let Some(shared) = shared
            && self.shown.replace(Some(shared.voice_gate)) != Some(shared.voice_gate)
        {
            big_gtk_kit::switch::set_active(&self.switch, shared.voice_gate);
        }
        self.show_level();
    }
}

pub(super) struct Cleaning {
    /// The cards, in the page's order.
    pub(super) noise_card: gtk::ListBox,
    pub(super) echo_card: gtk::ListBox,
    pub(super) voice_card: gtk::ListBox,
    pub(super) silence_card: gtk::ListBox,
    /// Off, Economical or High quality.
    model: gtk::DropDown,
    intensity: Rc<Slider>,
    /// The intensity's row, shown while the noise filter runs.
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
    gate: VoiceGate,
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
        let model = choice_menu(
            &[
                gettextrs::pgettext("noise filter", "Off"),
                tr("Economical (DFN3)"),
                tr("High quality (DPDFNet)"),
            ],
            &noise_title,
        );
        let noise_head = head_row(
            "microphone-sensitivity-high-symbolic",
            (
                title(&noise_title).upcast_ref(),
                &tr("Removes fan, keyboard, traffic and room noise"),
            ),
            &model,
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
        let gate = VoiceGate::new();
        let noise_card = card(&[
            card_row(&noise_title, &[noise_head.upcast_ref()]).upcast_ref(),
            intensity_row.upcast_ref(),
            gate.detection_row.upcast_ref(),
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

        let silence_title = tr("Silence when I'm not speaking");
        let silence_about = tr("Mutes leftover noise while you are not talking");
        gate.switch.update_property(&[
            gtk::accessible::Property::Label(&silence_title),
            gtk::accessible::Property::Description(&silence_about),
        ]);
        let silence_head = head_row(
            "audio-volume-muted-symbolic",
            (title(&silence_title).upcast_ref(), &silence_about),
            &gate.switch,
        );
        let silence_card =
            card(&[card_row(&silence_title, &[silence_head.upcast_ref()]).upcast_ref()]);

        let scope = text(&["dim-label", "caption"]);
        scope.set_visible(false);
        let cleaning = Rc::new(Cleaning {
            noise_card,
            echo_card,
            voice_card,
            silence_card,
            model,
            intensity,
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
            gate,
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
        self.model.connect_selected_notify(move |menu| {
            if let Some(cleaning) = weak.upgrade() {
                cleaning.model_chosen(menu);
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
        self.gate.switch.connect_active_notify(move |switch| {
            if let Some(cleaning) = weak.upgrade() {
                cleaning.gate.show_level();
                let sets = vec![(VOICE_GATE, switch_word(switch.is_active()))];
                cleaning.writer.every(switch, sets);
            }
        });
        let weak = Rc::downgrade(self);
        self.gate.detection.connect_value_changed(move |_| {
            if let Some(cleaning) = weak.upgrade() {
                cleaning.gate.show_level();
                let level = cleaning.gate.sensitivity().to_string();
                cleaning.writer.drag(VOICE_SENSITIVITY, level);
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

    /// The person chose Off or a model in `menu`: off turns the noise
    /// filter off; a model plays, the filter on.
    fn model_chosen(&self, menu: &gtk::DropDown) {
        let writer = &self.writer;
        let Some(choice) = NOISE_MODELS.get(menu.selected() as usize) else {
            return;
        };
        self.offer_noise_controls(choice.is_some());
        let chain = writer.chain.borrow().clone();
        let (Some(chain), false) = (chain, writer.updating.get()) else {
            return;
        };
        if let Some(model) = choice {
            writer.chain(menu, vec![(MODEL, (*model).to_owned())]);
        }
        if chain.noise_on() != choice.is_some() {
            chain.write_noise(&writer.client, menu, choice.is_some());
        }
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

    /// The intensity and the voice detection shown while the noise filter
    /// is `on`, from the choice on: they wait for no write.
    fn offer_noise_controls(&self, on: bool) {
        self.intensity_row.set_visible(on);
        self.gate.filtering.set(on);
        self.gate.show_level();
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
        self.model.set_sensitive(chain.is_some());
        let voxlock = chain.is_some_and(MicrophoneChain::only_my_voice);
        let noise_on = chain.is_some_and(MicrophoneChain::noise_on);
        self.offer_noise_controls(noise_on);
        if let Some(chain) = chain {
            let model = noise_on.then_some(chain.view.model.as_str());
            let chosen = NOISE_MODELS
                .iter()
                .position(|each| *each == model)
                .unwrap_or_default();
            self.model
                .set_selected(u32::try_from(chosen).unwrap_or_default());
            let scale = &self.intensity.scale;
            if fresh && !crate::mixer::held(scale) {
                scale.set_value(f64::from(chain.view.mic_intensity));
            }
            let detection = &self.gate.detection;
            if fresh && !crate::mixer::held(detection) {
                detection.set_value(f64::from(chain.view.voice_sensitivity));
            }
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
            (Some(shared), _) => canceler_note(shared, state.canceler.as_ref()),
        };
        self.echo_note.set_text(&note);
        self.echo
            .update_property(&[gtk::accessible::Property::Description(&note)]);
        self.gate.show(shared);
    }
}
