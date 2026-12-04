//! Speak's card Voice sound: Natural, Podcast or Custom, a line that says
//! what the one chosen does, Cut excess bass, and the way to the voice's
//! equalizer (see [`crate::equalizer::voice`]). Each sound is a preset of
//! the microphone app's equalizer on the chain the microphone in use
//! plays.
use super::{MicrophoneChain, Writer};
use crate::equalizer::voice::{
    CUSTOM, NATURAL, PODCAST, rumble_row, sound_sets, sound_toggles, voice_sound,
};
use crate::home::text;
use crate::processing::{way_list, way_row};
use crate::tr;
use bigsound_core::microphone_chains::CUT_RUMBLE;
use gtk::prelude::*;
use libadwaita as adw;
use std::rc::Rc;

/// What the sound `name` does.
fn about(name: &str) -> String {
    match name {
        NATURAL => tr("Your voice as it is"),
        PODCAST => tr("More body and presence, as on the radio"),
        CUSTOM => tr("Shaped by you in the equalizer"),
        _ => String::new(),
    }
}

pub(super) struct VoiceSound {
    pub(super) root: gtk::Box,
    sound: adw::ToggleGroup,
    about: gtk::Label,
    rumble: adw::SwitchRow,
}

impl VoiceSound {
    pub(super) fn new(writer: &Rc<Writer>) -> Rc<Self> {
        let title = tr("Voice sound");
        let sound = sound_toggles();
        let heading = text(&["heading"]);
        heading.set_text(&title);
        let about = text(&["caption", "dim-label"]);
        let rumble = rumble_row();
        let equalizer = way_row(
            "voice-equalizer",
            None,
            &tr("Equalizer"),
            &tr("Shape the voice point by point, over what the microphone records"),
        );
        let rows = way_list(&[&equalizer]);
        rows.prepend(&rumble);
        let root = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(10)
            .accessible_role(gtk::AccessibleRole::Group)
            .css_classes(["card", "listen-block"])
            .build();
        root.update_property(&[gtk::accessible::Property::Label(&title)]);
        root.append(&heading);
        root.append(&sound);
        root.append(&about);
        root.append(&rows);
        let voice = Rc::new(VoiceSound {
            root,
            sound,
            about,
            rumble,
        });
        voice.connect(writer);
        voice
    }

    fn connect(self: &Rc<Self>, writer: &Rc<Writer>) {
        let (weak, writer_weak) = (Rc::downgrade(self), Rc::downgrade(writer));
        self.sound.connect_active_name_notify(move |sound| {
            let (Some(voice), Some(writer), Some(name)) =
                (weak.upgrade(), writer_weak.upgrade(), sound.active_name())
            else {
                return;
            };
            voice.show_sound(&name);
            writer.chain(sound, sound_sets(&name));
        });
        let writer = Rc::downgrade(writer);
        self.rumble.connect_active_notify(move |row| {
            if let Some(writer) = writer.upgrade() {
                let on = if row.is_active() { "on" } else { "off" };
                writer.chain(row, vec![(CUT_RUMBLE, on.to_owned())]);
            }
        });
    }

    /// What the sound `name` does.
    fn show_sound(&self, name: &str) {
        let about = about(name);
        self.about.set_text(&about);
        self.sound
            .upcast_ref::<gtk::Widget>()
            .update_property(&[gtk::accessible::Property::Description(&about)]);
    }

    /// Show the sound of `chain`, the one the microphone in use plays.
    pub(super) fn show(&self, chain: Option<&MicrophoneChain>) {
        self.root.set_sensitive(chain.is_some());
        let Some(chain) = chain else {
            return;
        };
        let name = voice_sound(&chain.view);
        self.sound.set_active_name(Some(name));
        if let Some(toggle) = self.sound.toggle_by_name(CUSTOM) {
            toggle.set_enabled(!chain.view.mic_eq_custom.is_empty() || name == CUSTOM);
        }
        self.show_sound(name);
        self.rumble.set_active(chain.view.cut_rumble);
    }
}
