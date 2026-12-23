//! Speak, the page of the microphone in use: its card (the microphone with
//! the device menu, whether it is ready and its level, its volume with mute,
//! Even out, and the tiles "Hear my voice", "Adjust volume" and
//! "Equalizer", which opens the voice's equalizer), then the cards of the
//! noise filter, echo removal and Only my voice. The device menu leads on
//! to Microphones.
//!
//! The controls change the chain the microphone in use plays: its own when
//! it has one, else every microphone's (see [`MicrophoneChain`]). Echo
//! removal and the filters' master switch are every microphone's.
mod card;
mod cleaning;
pub(crate) mod voice_print;

use crate::audio::Audio;
use crate::client::{Client, Command, drag_chain, send};
use crate::equalizer::voice::{VoiceEqualizer, Writes};
use crate::naming::naming;
use crate::report::Fix;
use crate::running::Fault;
use crate::tr;
use bigsound_audio::{GlobalId, Graph, SPECTRUM_BANDS};
use bigsound_core::metadata::{Capturing, Hosted};
use bigsound_core::microphone_chains::{
    COMPRESSOR, ChainView, DENOISER, ECHO, EQUALIZER, ONLY_MY_VOICE, Owner, SWITCH, SharedView,
};
use bigsound_core::state::State;
use card::MicrophoneCard;
use cleaning::Cleaning;
use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

/// The chain a microphone plays, its own or every microphone's, as the
/// microphone app shows it, and whether the app's filters are on.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MicrophoneChain {
    owner: Owner,
    view: ChainView,
    filters_on: bool,
}

impl MicrophoneChain {
    /// The chain the microphone `name` plays; `None` while the app's
    /// settings are unread.
    pub(crate) fn of(state: &State, name: &str) -> Option<Self> {
        let shared = state.shared.as_ref()?;
        let own = Capturing::of(&state.microphones, name).and_then(|(key, _)| {
            let view = state.chains.get(key).filter(|view| view.own)?;
            Some((Owner::Microphone(key.clone()), view.clone()))
        });
        let (owner, view) = own.unwrap_or_else(|| (Owner::Every, shared.chain.clone()));
        Some(MicrophoneChain {
            owner,
            view,
            filters_on: shared.mic,
        })
    }

    /// Whether its noise filter runs.
    pub(crate) fn noise_on(&self) -> bool {
        self.filters_on && self.view.denoiser
    }

    /// Turn its noise filter on or off, the app's filters on with it when
    /// they are off.
    pub(crate) fn write_noise(
        &self,
        client: &Weak<Client>,
        widget: &impl IsA<gtk::Widget>,
        on: bool,
    ) {
        self.write_switch(client, widget, DENOISER, on);
    }

    /// Turn Only my voice on or off, as [`Self::write_noise`].
    pub(crate) fn write_voice(
        &self,
        client: &Weak<Client>,
        widget: &impl IsA<gtk::Widget>,
        on: bool,
    ) {
        self.write_switch(client, widget, ONLY_MY_VOICE, on);
    }

    /// Turn the chain's switch `word` on or off, the app's filters on with
    /// it when they are off (see [`Self::wake`]).
    fn write_switch(
        &self,
        client: &Weak<Client>,
        widget: &impl IsA<gtk::Widget>,
        word: &'static str,
        on: bool,
    ) {
        if on && !self.filters_on {
            self.wake(client, widget, word, ECHO_AUTOMATIC);
            return;
        }
        let sets = vec![(word, switch_word(on))];
        send(client, widget, Command::Chain(self.owner.clone(), sets));
    }

    /// Turn the app's filters on for `word` alone, echo removal in `echo`
    /// mode when it is `word`: while they were off every switch showed off,
    /// so every other switch of this microphone's chain stays off whatever it
    /// held. A chain of its own changes first, then the shared one, which a
    /// failure of the first never reaches: the filters never go on with its
    /// old choices.
    pub(crate) fn wake(
        &self,
        client: &Weak<Client>,
        widget: &impl IsA<gtk::Widget>,
        word: &'static str,
        echo: &str,
    ) {
        let echo = if word == ECHO { echo } else { ECHO_OFF };
        let shared = self.owner == Owner::Every;
        let chosen = |owned: bool| {
            [DENOISER, COMPRESSOR, EQUALIZER, ONLY_MY_VOICE]
                .into_iter()
                .map(move |each| (each, switch_word(owned && each == word)))
        };
        let mut chains = Vec::new();
        if !shared {
            chains.push((self.owner.clone(), chosen(true).collect()));
        }
        let mut every = vec![(SWITCH, switch_word(true)), (ECHO, echo.to_owned())];
        every.extend(chosen(shared));
        chains.push((Owner::Every, every));
        send(client, widget, Command::Chains(chains));
    }

    /// Whether Only my voice plays.
    pub(crate) fn only_my_voice(&self) -> bool {
        self.filters_on && self.view.only_my_voice
    }
}

/// The microphone app's word for a switch.
fn switch_word(on: bool) -> String {
    if on { "on" } else { "off" }.to_owned()
}

/// Echo removal's modes off and automatic, in the microphone app's words.
const ECHO_OFF: &str = "off";
const ECHO_AUTOMATIC: &str = "auto";

/// Echo removal's mode off, as its choices and its line say it.
fn echo_off() -> String {
    gettextrs::pgettext("echo cancellation", "Off")
}

/// What echo removal does now, as `processing.lua` tells in `told`, for
/// the settings `shared`, while BigSound's configuration is `loaded`.
fn canceler_note(shared: &SharedView, told: Option<&Hosted>, loaded: bool) -> String {
    if !shared.mic {
        return tr("Off while the microphone filters are off");
    }
    let Some(told) = told else {
        // Without BigSound's configuration no answer comes.
        return if loaded {
            tr("Checking")
        } else {
            tr("Not running")
        };
    };
    match (told.loaded, told.reason.as_str()) {
        (true, _) => tr("People on the call do not hear their own voice back"),
        (false, "headphones") => tr("Off with headphones"),
        (false, "no-microphone") => tr("Not running: no microphone in use"),
        (false, "fault") => tr("Stopped working: use Try again above"),
        (false, "failed") => tr("Could not start"),
        (false, _) => tr("Not running"),
    }
}

/// Where Speak's controls write: the chain of the microphone in use, and
/// every microphone's settings.
struct Writer {
    chain: RefCell<Option<MicrophoneChain>>,
    /// Set while the page shows values, which it then does not write.
    updating: Cell<bool>,
    client: Weak<Client>,
}

impl Writer {
    /// The owner of the chain the controls change; `None` while unread or
    /// while the page shows values.
    fn owner(&self) -> Option<Owner> {
        if self.updating.get() {
            return None;
        }
        self.chain
            .borrow()
            .as_ref()
            .map(|chain| chain.owner.clone())
    }

    /// Make `sets` on the chain of the microphone in use.
    fn chain(&self, widget: &impl IsA<gtk::Widget>, sets: Vec<(&'static str, String)>) {
        if let Some(owner) = self.owner() {
            send(&self.client, widget, Command::Chain(owner, sets));
        }
    }

    /// A slider of the chain of the microphone in use moved to `value`.
    fn drag(&self, word: &'static str, value: String) {
        if let Some(owner) = self.owner() {
            drag_chain(&self.client, &owner, word, value);
        }
    }

    /// Make `sets` on every microphone's settings.
    fn every(&self, widget: &impl IsA<gtk::Widget>, sets: Vec<(&'static str, String)>) {
        if !self.updating.get() {
            send(&self.client, widget, Command::Chain(Owner::Every, sets));
        }
    }
}

/// The voice equalizer's writes, through `writer`.
fn writes(writer: &Rc<Writer>) -> Writes {
    let (chain, drag) = (Rc::downgrade(writer), Rc::downgrade(writer));
    Writes {
        chain: Box::new(move |widget, sets| {
            if let Some(writer) = chain.upgrade() {
                writer.chain(widget, sets);
            }
        }),
        drag: Box::new(move |word, value| {
            if let Some(writer) = drag.upgrade() {
                writer.drag(word, value);
            }
        }),
    }
}

/// The microphone in use, as Speak names it: its node, `node.name` and
/// name.
type InUse = Option<(GlobalId, String, String)>;

pub struct Speak {
    pub page: gtk::ScrolledWindow,
    /// What keeps the filters out of the microphone in use, with the button
    /// that fixes it, as Listen's banner says it.
    banner: adw::Banner,
    banner_fix: Rc<Cell<Fix>>,
    /// The voice's equalizer, a page of its own.
    pub voice_equalizer: Rc<VoiceEqualizer>,
    card: Rc<MicrophoneCard>,
    cleaning: Rc<Cleaning>,
    writer: Rc<Writer>,
    /// The chain and every microphone's settings shown last: the sliders
    /// move only when they change, so a reading during a drag, before the
    /// files have the new value, leaves them where they are.
    shown: RefCell<Option<(Option<MicrophoneChain>, Option<SharedView>)>>,
    /// The microphone in use the controls show.
    shown_in_use: RefCell<InUse>,
    state: RefCell<State>,
    audio: Weak<Audio>,
}

impl Speak {
    pub fn new(audio: &Rc<Audio>, client: &Weak<Client>) -> Rc<Self> {
        let weak_audio = Rc::downgrade(audio);
        let writer = Rc::new(Writer {
            chain: RefCell::default(),
            updating: Cell::new(false),
            client: client.clone(),
        });
        let card = MicrophoneCard::new(&weak_audio, client, &writer);
        let cleaning = Cleaning::new(&writer);
        let voice_equalizer = VoiceEqualizer::new(writes(&writer));
        let banner = crate::processing::fault_banner();
        let page = crate::layout::scrolled_column(
            crate::layout::PAGE_TOP,
            &[
                banner.upcast_ref(),
                card.root.upcast_ref(),
                cleaning.scope.upcast_ref(),
                cleaning.noise_card.upcast_ref(),
                cleaning.echo_card.upcast_ref(),
                cleaning.voice_card.upcast_ref(),
            ],
        );
        let banner_fix = Rc::new(Cell::new(Fix::TryAgain));
        let (pressed, fixing) = (Rc::clone(&banner_fix), client.clone());
        banner.connect_button_clicked(move |banner| {
            if let Some(client) = fixing.upgrade() {
                // Only Reload, no fix of a microphone, asks whether
                // processing is on.
                pressed.get().press(client, true, banner.clone());
            }
        });
        let speak = Rc::new(Speak {
            page,
            banner,
            banner_fix,
            voice_equalizer,
            card,
            cleaning,
            writer,
            shown: RefCell::default(),
            shown_in_use: RefCell::default(),
            state: RefCell::default(),
            audio: weak_audio,
        });
        speak.show(audio.graph().as_ref());
        let cleaning = Rc::downgrade(&speak.cleaning);
        speak.page.connect_map(move |_| {
            if let Some(cleaning) = cleaning.upgrade() {
                cleaning.check();
            }
        });
        speak
    }

    /// BigSound's state changed.
    pub fn sync(&self, state: &State) {
        self.state.replace(state.clone());
        self.card.sync(state);
        if let Some(audio) = self.audio.upgrade() {
            self.show_chain(audio.graph().as_ref(), true);
        }
    }

    /// A reading of the graph, or that PipeWire is away.
    pub fn show(&self, graph: Option<&Graph>) {
        self.card.show(graph);
        self.show_chain(graph, false);
    }

    /// The controls of the chain the microphone in use plays, left alone
    /// unless that microphone, its settings or `again` (a new state) say
    /// otherwise: the last state would undo a change still being written.
    fn show_chain(&self, graph: Option<&Graph>, again: bool) {
        let in_use: InUse = graph.and_then(|graph| {
            let node = graph.default_source()?;
            Some((node.id, node.name.clone(), naming(graph, node).name))
        });
        let state = self.state.borrow();
        let chain = in_use
            .as_ref()
            .and_then(|(_, name, _)| MicrophoneChain::of(&state, name));
        self.writer.chain.replace(chain.clone());
        self.cleaning
            .microphone
            .replace(in_use.as_ref().map(|(node, name, _)| (*node, name.clone())));
        let told = in_use
            .as_ref()
            .and_then(|(_, name, _)| Capturing::of(&state.microphones, name))
            .map(|(_, told)| told);
        let canceler = state.canceler.as_ref();
        let label = told
            .and_then(|told| told.fault.as_deref())
            .or_else(|| canceler?.fault.as_deref());
        // An update to finish is no failure.
        crate::processing::set_class(&self.banner, "error", !state.scripts_outdated);
        self.show_fault(if state.scripts_outdated {
            Some((Fault::Outdated.sentence(), Fault::Outdated.fix()))
        } else {
            label.map(|label| (crate::running::microphone_fault(label), Fix::TryAgain))
        });
        let fallback = told.and_then(|told| told.fallback.as_deref());
        let device = in_use.as_ref().map(|(_, _, device)| device.clone());
        let read = Some((chain.clone(), state.shared.clone()));
        let fresh = *self.shown.borrow() != read;
        let moved = *self.shown_in_use.borrow() != in_use;
        if !(again || fresh || moved) {
            return;
        }
        self.shown.replace(read);
        self.shown_in_use.replace(in_use);
        self.writer.updating.set(true);
        self.cleaning.show(
            &state,
            (chain.as_ref(), fresh),
            (device.as_deref(), fallback),
        );
        self.card.show_chain(chain.as_ref(), fresh, again);
        self.card.show_automatic(&state);
        self.voice_equalizer
            .show(chain.as_ref().map(|chain| &chain.view));
        // Unread settings are the app's defaults, the limiter on.
        self.voice_equalizer
            .set_limiter(state.shared.as_ref().is_none_or(|shared| shared.limiter));
        self.writer.updating.set(false);
    }

    /// Whether the banner shows.
    pub fn faulted(&self) -> bool {
        self.banner.is_revealed()
    }

    /// The banner with a `fault`'s sentence and fix; it takes no room
    /// without one.
    fn show_fault(&self, fault: Option<(String, Fix)>) {
        let focus = self.page.root().and_then(|root| root.focus());
        let focus_lost = fault.is_none()
            && focus
                .as_ref()
                .is_some_and(|focus| focus.is_ancestor(&self.banner));
        self.banner.set_visible(fault.is_some());
        self.banner.set_revealed(fault.is_some());
        if let Some((said, fix)) = fault {
            self.banner_fix.set(fix);
            self.banner.set_button_label(Some(&fix.label()));
            // A banner's title is markup.
            let title = glib::markup_escape_text(&said);
            if self.banner.title() != title {
                self.banner.set_title(&title);
                if let Some(focus) = focus.filter(|_| self.page.is_mapped()) {
                    crate::announce(&focus, &said);
                }
            }
        } else {
            // The same fault again is news again.
            self.banner.set_title("");
        }
        if focus_lost {
            self.page.child_focus(gtk::DirectionType::TabForward);
        }
    }

    /// The microphone worth metering while Speak shows: the one in use, not
    /// muted.
    pub fn metered(&self) -> Option<GlobalId> {
        self.card.metered()
    }

    /// The meter rests unless `node` is metered.
    pub fn meter(&self, node: Option<GlobalId>) {
        self.card.meter(node);
    }

    /// A reading of the sound arriving at `node`.
    pub fn level(&self, node: GlobalId, peak: f32) {
        self.card.level(node, peak);
        if self.in_use(node) {
            self.voice_equalizer.level(peak);
        }
        voice_print::level(node, peak);
    }

    /// A reading of the spectrum of `node`, for the voice's equalizer.
    pub fn spectrum(&self, node: GlobalId, bands: &[f32; SPECTRUM_BANDS]) {
        if self.in_use(node) {
            self.voice_equalizer.spectrum(Some(bands));
        }
    }

    /// Whether `node` is the microphone in use.
    fn in_use(&self, node: GlobalId) -> bool {
        self.shown_in_use
            .borrow()
            .as_ref()
            .is_some_and(|(in_use, _, _)| *in_use == node)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bigsound_core::microphone_chains::SharedView;

    /// Oracle: the reasons `processing.lua` gives in `canceller`, each with
    /// the owner's words for it.
    #[test]
    fn canceler_note_says_the_outcome() {
        let on = SharedView {
            mic: true,
            ..SharedView::default()
        };
        let told = |loaded, reason: &str| Hosted {
            loaded,
            reason: reason.into(),
            fault: None,
        };
        let rows = [
            (
                true,
                "on",
                "People on the call do not hear their own voice back",
            ),
            (
                true,
                "speakers",
                "People on the call do not hear their own voice back",
            ),
            (false, "headphones", "Off with headphones"),
            (false, "off", "Not running"),
            (false, "no-microphone", "Not running: no microphone in use"),
            (false, "fault", "Stopped working: use Try again above"),
            (false, "failed", "Could not start"),
        ];
        for (loaded, reason, said) in rows {
            assert_eq!(
                canceler_note(&on, Some(&told(loaded, reason)), true),
                said,
                "{reason}"
            );
        }
        assert_eq!(canceler_note(&on, None, true), "Checking");
        assert_eq!(canceler_note(&on, None, false), "Not running");
        assert_eq!(
            canceler_note(&SharedView::default(), Some(&told(true, "on")), true),
            "Off while the microphone filters are off"
        );
    }

    /// A microphone with a chain of its own plays it; any other, and one
    /// `processing.lua` does not tell of, every microphone's.
    #[test]
    fn microphone_plays_own_or_every_chain() {
        let every = ChainView {
            denoiser: true,
            ..ChainView::default()
        };
        let own = ChainView {
            own: true,
            ..ChainView::default()
        };
        let mut state = State {
            shared: Some(SharedView {
                mic: true,
                chain: every.clone(),
                ..SharedView::default()
            }),
            ..State::default()
        };
        assert_eq!(MicrophoneChain::of(&State::default(), "mic"), None);
        state.microphones.insert("mic".into(), Capturing::default());
        state.chains.insert("mic".into(), own);
        let chain = MicrophoneChain::of(&state, "mic").expect("the settings are read");
        assert_eq!(chain.owner, Owner::Microphone("mic".into()));
        assert!(!chain.noise_on());
        let other = MicrophoneChain::of(&state, "other").expect("the settings are read");
        assert_eq!((other.owner, other.view), (Owner::Every, every));
        state.chains.insert("mic".into(), ChainView::default());
        assert_eq!(
            MicrophoneChain::of(&state, "mic").map(|chain| chain.owner),
            Some(Owner::Every)
        );
    }
}
