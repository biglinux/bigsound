//! The voice's equalizer: which curve the microphone plays (Natural,
//! Podcast or Custom, the person's) and the panel of its twelve points
//! over the spectrum of what the microphone records after its filters. Speak shows it for the microphone in use; a microphone's own
//! chain shows it for that microphone.
use super::{EqPanel, Loud, Shaped, kept};
use crate::eq_graph::Limits;
use crate::tr;
use big_eq::parametric::Band;
use big_eq::{POINT_FREQ_HZ, POINT_Q};
use bigsound_audio::SPECTRUM_BANDS;
use bigsound_core::microphone_chains::{
    ChainView, EQUALIZER, EQUALIZER_AUTO_VOLUME, EQUALIZER_AUTOMATIC, EQUALIZER_LIMIT_DB,
    EQUALIZER_POINTS, EQUALIZER_PRESET, EqPoint, LIMIT_CEILING_DB, points_text, voice_bands,
    voice_points,
};
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The ready-made sounds of the voice, by the equalizer preset each plays.
pub(crate) const NATURAL: &str = "flat";
pub(crate) const PODCAST: &str = "podcast";
pub(crate) const CUSTOM: &str = "custom";

/// A sample this loud reached full scale; the limiter's ceiling the same
/// fraction of it.
const FULL_SCALE: f32 = 0.999;

const LIMITS: Limits = Limits {
    gain: EQUALIZER_LIMIT_DB as f32,
    freq: (POINT_FREQ_HZ.min as f32, POINT_FREQ_HZ.max as f32),
    q: (POINT_Q.min as f32, POINT_Q.max as f32),
};

/// Makes settings of a microphone's chain, each a word and its value, as
/// a change of `widget`'s.
pub(crate) type Write = Box<dyn Fn(&gtk::Widget, Vec<(&'static str, String)>)>;

/// Where a page's changes go: `chain` makes settings of the microphone's
/// chain, `drag` moves one while it is dragged.
pub(crate) struct Writes {
    pub(crate) chain: Write,
    pub(crate) drag: Box<dyn Fn(&'static str, String)>,
}

/// The ready-made sound of the voice `chain` plays: Natural with the
/// equalizer off or flat, Podcast with its curve, Custom with any other.
pub(crate) fn voice_sound(chain: &ChainView) -> &'static str {
    if !chain.mic_equalizer || chain.mic_eq_preset == NATURAL {
        NATURAL
    } else if chain.mic_eq_preset == PODCAST {
        PODCAST
    } else {
        CUSTOM
    }
}

/// What choosing the sound `name` sets: its preset and the equalizer on, or
/// for Natural off.
pub(crate) fn sound_sets(name: &str) -> Vec<(&'static str, String)> {
    let on = if name == NATURAL { "off" } else { "on" };
    vec![
        (EQUALIZER_PRESET, name.to_owned()),
        (EQUALIZER, on.to_owned()),
    ]
}

/// What the automatic tone turned `on` or off sets. The tone learned plays only
/// with the person's own equalizer off, one left on and flat included.
fn automatic_sets(on: bool) -> Vec<(&'static str, String)> {
    let automatic = if on { "on" } else { "off" };
    let mut sets = vec![(EQUALIZER_AUTOMATIC, automatic.to_owned())];
    if on {
        sets.push((EQUALIZER, "off".to_owned()));
    }
    sets
}

fn bands_of(points: &[EqPoint]) -> Vec<Band> {
    voice_bands(points).map_or_else(Vec::new, |bands| bands.to_vec())
}

/// `bands` as the microphone app keeps points: each value at the precision
/// the panel shows it.
fn points_of(bands: &[Band]) -> Vec<EqPoint> {
    bands
        .iter()
        .map(|band| {
            let (freq, q, gain) = kept(band);
            EqPoint { freq, q, gain }
        })
        .collect()
}

/// Why a voice whose peak is `peak` is too loud: it reached full scale,
/// or with the `limiter` on, its ceiling, where it is held.
fn loud_of(peak: f32, limiter: bool) -> Option<Loud> {
    let ceiling = 10f32.powf(LIMIT_CEILING_DB as f32 / 20.0) * FULL_SCALE;
    if peak >= FULL_SCALE {
        Some(Loud::Distorting)
    } else if limiter && peak >= ceiling {
        Some(Loud::Limited)
    } else {
        None
    }
}

pub(crate) struct VoiceEqualizer {
    pub(crate) page: adw::PreferencesPage,
    sound: adw::ToggleGroup,
    /// Shown with Natural, the sound it acts on.
    automatic: adw::SwitchRow,
    panel: Rc<EqPanel>,
    /// The chain shown last.
    shown: RefCell<Option<ChainView>>,
    writes: Writes,
    /// Set while the page shows a value, which it then does not write.
    updating: Cell<bool>,
    /// The limiter holds the voice's peaks: a voice at its ceiling is held
    /// there, not distorting.
    limiter: Cell<bool>,
}

/// The toggles of the voice's sounds, labeled.
pub(crate) fn sound_toggles() -> adw::ToggleGroup {
    let sound = adw::ToggleGroup::builder()
        .homogeneous(true)
        .css_classes(["round"])
        .build();
    for (name, label) in [
        (NATURAL, tr("Natural")),
        (PODCAST, tr("Podcast")),
        (CUSTOM, tr("Custom")),
    ] {
        sound.add(adw::Toggle::builder().name(name).label(label).build());
    }
    sound
        .upcast_ref::<gtk::Widget>()
        .update_property(&[gtk::accessible::Property::Label(&tr("Voice sound"))]);
    sound
}

impl VoiceEqualizer {
    pub(crate) fn new(writes: Writes) -> Rc<Self> {
        let panel = EqPanel::new(
            bands_of(&voice_points()),
            LIMITS,
            &tr(
                "Lowers the voice as much as the points raise it, so a boost changes the tone and not the loudness",
            ),
        );
        let voice = Rc::new(VoiceEqualizer {
            page: adw::PreferencesPage::new(),
            sound: sound_toggles(),
            automatic: adw::SwitchRow::builder()
                .use_markup(false)
                .title(tr("Automatic tone"))
                .subtitle(tr(
                    "Learns your voice on this microphone and corrects a boomy, muffled or harsh sound in the next recordings",
                ))
                .build(),
            panel,
            shown: RefCell::new(None),
            writes,
            updating: Cell::new(false),
            limiter: Cell::new(true),
        });
        let top = adw::PreferencesGroup::new();
        top.add(&voice.sound);
        voice.page.add(&top);
        let automatic = adw::PreferencesGroup::new();
        automatic.add(&voice.automatic);
        voice.page.add(&automatic);
        for group in &voice.panel.groups {
            voice.page.add(group);
        }
        voice.connect();
        voice
    }

    fn connect(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.panel.connect_shaped(move |shaped| {
            if let Some(voice) = weak.upgrade() {
                voice.shaped(shaped);
            }
        });
        let weak = Rc::downgrade(self);
        self.automatic.connect_active_notify(move |row| {
            if let Some(voice) = weak.upgrade()
                && !voice.updating.get()
            {
                let on = row.is_active();
                if let Some(view) = voice.shown.borrow_mut().as_mut() {
                    view.mic_eq_automatic = on;
                    view.mic_equalizer &= !on;
                }
                (voice.writes.chain)(row.upcast_ref(), automatic_sets(on));
            }
        });
        let weak = Rc::downgrade(self);
        self.sound.connect_active_name_notify(move |toggles| {
            let (Some(voice), Some(name)) = (weak.upgrade(), toggles.active_name()) else {
                return;
            };
            voice.automatic.set_visible(name == NATURAL);
            if !voice.updating.replace(true) {
                // The next reading waits for every write queued.
                let mut learned = false;
                if let Some(view) = voice.shown.borrow_mut().as_mut() {
                    view.mic_equalizer = name != NATURAL;
                    learned = view.mic_eq_automatic && !view.mic_equalizer;
                }
                voice.automatic.set_active(learned);
                voice.updating.set(false);
                (voice.writes.chain)(toggles.upcast_ref(), sound_sets(&name));
            }
        });
    }

    /// The person shaped the curve or switched the automatic volume.
    fn shaped(&self, shaped: Shaped) {
        let widget = self.page.upcast_ref::<gtk::Widget>();
        match shaped {
            Shaped::Moving(bands) | Shaped::Settled(bands) => {
                let enabled = self
                    .shown
                    .borrow()
                    .as_ref()
                    .is_some_and(|view| view.mic_equalizer);
                // A curve shaped is a curve to hear.
                if !enabled {
                    (self.writes.chain)(widget, vec![(EQUALIZER, "on".to_owned())]);
                    if let Some(view) = self.shown.borrow_mut().as_mut() {
                        view.mic_equalizer = true;
                    }
                }
                (self.writes.drag)(EQUALIZER_POINTS, points_text(&points_of(&bands)));
                let updating = self.updating.replace(true);
                self.sound.set_active_name(Some(CUSTOM));
                self.updating.set(updating);
            }
            Shaped::AutoVolume(on) => {
                let on = if on { "on" } else { "off" };
                (self.writes.chain)(widget, vec![(EQUALIZER_AUTO_VOLUME, on.to_owned())]);
            }
        }
    }

    /// Give the keyboard focus to the voice's sounds, the page's first choice.
    pub(crate) fn focus_sound(&self) {
        self.sound.grab_focus();
    }

    /// Show the chain `view`, the one the microphone plays; `None` while
    /// unread.
    pub(crate) fn show(&self, view: Option<&ChainView>) {
        crate::layout::set_usable(&self.page, view.is_some());
        let Some(view) = view else {
            return;
        };
        self.shown.replace(Some(view.clone()));
        let updating = self.updating.replace(true);
        let sound = voice_sound(view);
        // Enabled first: a disabled toggle refuses to become the active one.
        if let Some(toggle) = self.sound.toggle_by_name(CUSTOM) {
            toggle.set_enabled(!view.mic_eq_custom.is_empty() || sound == CUSTOM);
        }
        self.sound.set_active_name(Some(sound));
        let points = if view.mic_equalizer {
            bands_of(&view.mic_eq_points)
        } else if !view.mic_eq_learned.is_empty() {
            bands_of(&view.mic_eq_learned)
        } else {
            bands_of(&voice_points())
        };
        self.automatic.set_visible(sound == NATURAL);
        self.automatic
            .set_active(view.mic_eq_automatic && !view.mic_equalizer);
        self.panel.show(&points, view.mic_eq_auto_volume);
        self.updating.set(updating);
    }

    /// Take a reading of the spectrum of what the microphone records;
    /// `None` while nothing is measured.
    pub(crate) fn spectrum(&self, bands: Option<&[f32; SPECTRUM_BANDS]>) {
        self.panel.spectrum(bands);
    }

    /// Whether the limiter holds the voice's peaks, as the microphone app's
    /// settings say.
    pub(crate) fn set_limiter(&self, on: bool) {
        self.limiter.set(on);
    }

    /// A reading of the level of what the microphone records, a linear
    /// peak.
    pub(crate) fn level(&self, peak: f32) {
        self.panel.loudness(loud_of(peak, self.limiter.get()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Natural for an equalizer off or flat, Podcast for its curve, Custom
    /// for any other preset.
    #[test]
    fn voice_sound_reads_the_equalizer() {
        let chain = |on: bool, preset: &str| ChainView {
            mic_equalizer: on,
            mic_eq_preset: preset.into(),
            ..ChainView::default()
        };
        let rows = [
            (false, "podcast", NATURAL),
            (true, "flat", NATURAL),
            (true, "podcast", PODCAST),
            (true, "custom", CUSTOM),
            (true, "voice_boost", CUSTOM),
        ];
        for (on, preset, sound) in rows {
            assert_eq!(voice_sound(&chain(on, preset)), sound, "{on} {preset}");
        }
    }

    /// Oracle: the ceiling is −1 dBFS, a peak of 0.891; full scale is 1.
    #[test]
    fn loud_follows_the_limiter() {
        let rows = [
            (0.80, true, None),
            (0.90, true, Some(Loud::Limited)),
            (0.90, false, None),
            (1.00, true, Some(Loud::Distorting)),
            (1.00, false, Some(Loud::Distorting)),
        ];
        for (peak, limiter, loud) in rows {
            assert_eq!(loud_of(peak, limiter), loud, "{peak} {limiter}");
        }
    }

    /// A sound sets its preset and the equalizer, off for Natural alone.
    #[test]
    fn sound_sets_preset_and_switch() {
        assert_eq!(
            sound_sets(PODCAST),
            [
                (EQUALIZER_PRESET, "podcast".to_owned()),
                (EQUALIZER, "on".to_owned())
            ]
        );
        assert_eq!(sound_sets(NATURAL)[1], (EQUALIZER, "off".to_owned()));
        assert_eq!(
            sound_sets(CUSTOM)[0],
            (EQUALIZER_PRESET, "custom".to_owned())
        );
    }

    #[test]
    fn automatic_tone_ends_a_flat_equalizer() {
        let sets = |on| {
            automatic_sets(on)
                .into_iter()
                .map(|(key, value)| format!("{key} {value}"))
                .collect::<Vec<_>>()
        };
        assert_eq!(sets(true), ["mic-eq-automatic on", "mic-equalizer off"]);
        assert_eq!(sets(false), ["mic-eq-automatic off"]);
    }
}
