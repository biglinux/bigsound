//! Which nodes the window taps: what the page in view shows playing or
//! recorded, and nothing for the pages out of sight.
use super::{LISTEN_PAGE, PROGRAMS_PAGE, SPEAK_PAGE};
use crate::audio::Audio;
use crate::devices::Devices;
use crate::equalizer::listen::ListenEqualizer;
use crate::hero::Hero;
use crate::programs::Programs;
use crate::speak::Speak;
use gtk::glib;
use std::rc::Rc;

/// The sidebar page in view, `None` while the window is out of sight, and
/// the subpage tag each navigation shows.
pub(super) struct InView {
    pub(super) page: Option<u32>,
    pub(super) listen: Option<glib::GString>,
    pub(super) speak: Option<glib::GString>,
}

impl InView {
    fn listen_shows(&self, tag: &str) -> bool {
        self.page == Some(LISTEN_PAGE) && self.listen.as_deref() == Some(tag)
    }

    fn speak_shows(&self, tag: &str) -> bool {
        self.page == Some(SPEAK_PAGE) && self.speak.as_deref() == Some(tag)
    }
}

/// The pages whose meters tap a node.
pub(super) struct Meters {
    pub(super) hero: Rc<Hero>,
    pub(super) outputs: Rc<Devices>,
    pub(super) inputs: Rc<Devices>,
    pub(super) programs: Rc<Programs>,
    pub(super) speak: Rc<Speak>,
    pub(super) equalizer: Rc<ListenEqualizer>,
}

impl Meters {
    /// Tap what the page in `view` shows playing or recorded, and rest the
    /// meters of every other page.
    pub(super) fn follow(&self, view: &InView, audio: &Audio) {
        let graph = audio.graph();
        let listened = graph
            .as_ref()
            .filter(|_| view.listen_shows("listen"))
            .and_then(|graph| self.hero.metered(graph));
        // The equalizer draws the spectrum of what the output in use plays
        // after its graph, which it reads itself.
        let equalized = graph
            .as_ref()
            .filter(|_| view.listen_shows("equalizer"))
            .and_then(|graph| self.hero.metered(graph));
        // The voice's equalizer draws the spectrum of the microphone in use,
        // which a microphone's tap hears after its graph.
        let voice_equalized = view.speak_shows("voice-equalizer");
        let spoken = graph
            .as_ref()
            .filter(|_| view.speak_shows("speak") || voice_equalized)
            .and_then(|_| self.speak.metered());
        // A microphone's equalizer opened over Microphones draws its own.
        let microphone_equalized = graph
            .as_ref()
            .filter(|_| view.speak_shows("microphones"))
            .and_then(|graph| self.inputs.equalized(graph));
        let nodes = match (view.page, graph.as_ref()) {
            (Some(SPEAK_PAGE), Some(graph)) if view.speak_shows("microphones") => {
                self.inputs.metered(graph)
            }
            (Some(PROGRAMS_PAGE), Some(graph)) => self.programs.metered(graph),
            (Some(LISTEN_PAGE), Some(graph)) if view.listen_shows("outputs") => {
                self.outputs.metered(graph)
            }
            _ => listened
                .map(|node| (node, true))
                .into_iter()
                .chain(spoken.map(|node| (node, false)))
                .collect(),
        };
        drop(graph);
        let only = |shown: bool| if shown { &nodes[..] } else { &[] };
        let programs_shown = view.page == Some(PROGRAMS_PAGE);
        self.hero.meter(listened);
        self.speak.meter(spoken);
        self.outputs
            .silence_except(only(view.listen_shows("outputs")));
        self.inputs
            .silence_except(only(view.speak_shows("microphones")));
        self.programs.silence_except(only(programs_shown));
        self.programs.follow_players(programs_shown);
        audio.watch(nodes);
        // Speak reads its microphone also while nothing records it.
        audio.wake(spoken);
        self.equalizer.analyzed(equalized);
        if !voice_equalized || spoken.is_none() {
            self.speak.voice_equalizer.spectrum(None);
        }
        audio.watch_spectrum(spoken.filter(|_| voice_equalized).or(microphone_equalized));
    }
}
