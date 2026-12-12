//! What is wrong with the sound service, in the banner over every page:
//! PipeWire not answering, or WirePlumber restarting in a loop, with the
//! action that repairs it. Faults of the enhancements are the banners of
//! Listen and Speak, and a silence is Listen's first card.
use crate::audio::{Audio, DEPARTURES_WINDOW, Departures};
use crate::client::Client;
use crate::tr;
use bigsound_audio::Graph;
use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

/// How many times WirePlumber leaves within [`DEPARTURES_WINDOW`] before
/// the banner says it restarts in a loop: one crash is a crash, three in a
/// minute is a loop systemd keeps feeding.
const LOOP_DEPARTURES: usize = 3;

/// WirePlumber restarting in a loop, from when the banner says so until it
/// has run for [`DEPARTURES_WINDOW`].
#[derive(Clone, Copy, Debug, PartialEq)]
struct Restarting {
    /// The most departures within the window it has seen.
    count: usize,
    /// The departures counted when a restart from the banner ended.
    restarted: Option<u64>,
}

impl Restarting {
    /// The loop as `departures` show it at `now`, after `before`.
    fn follow(before: Option<Self>, departures: &Departures, now: Instant) -> Option<Self> {
        let recent = departures.recent(now);
        match before {
            None => (recent >= LOOP_DEPARTURES).then_some(Restarting {
                count: recent,
                restarted: None,
            }),
            Some(_)
                if departures
                    .up_for(now)
                    .is_some_and(|up| up >= DEPARTURES_WINDOW) =>
            {
                None
            }
            Some(before) => Some(Restarting {
                count: before.count.max(recent),
                ..before
            }),
        }
    }

    /// The banner's situation for it, with `total` departures counted so
    /// far.
    fn situation(self, total: u64) -> Situation {
        if self.restarted.is_some_and(|at| total > at) {
            Situation::StillRestarting
        } else {
            Situation::Restarting(self.count)
        }
    }
}

/// How the sound service is, the first of these that holds.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Situation {
    /// The graph was not read yet, or PipeWire answers and stays up.
    Running,
    /// PipeWire does not answer.
    Stopped,
    /// WirePlumber left this many times within a minute (see
    /// [`Restarting`]).
    Restarting(usize),
    /// It went on leaving after a restart from the banner.
    StillRestarting,
}

impl Situation {
    /// From the reading of the graph, `None` while PipeWire is away;
    /// `heard` once the graph was read or found away; `looping` while
    /// WirePlumber restarts in a loop.
    fn of(graph: Option<&Graph>, heard: bool, looping: Option<Self>) -> Self {
        if !heard {
            Situation::Running
        } else if graph.is_none() {
            Situation::Stopped
        } else {
            looping.unwrap_or(Situation::Running)
        }
    }

    /// What the banner says, `None` while all runs.
    fn sentence(self) -> Option<String> {
        match self {
            Situation::Running => None,
            Situation::Stopped => Some(tr("The sound service stopped")),
            Situation::Restarting(count) => Some(
                gettextrs::ngettext(
                    "The sound service went down {count} time in the last minute",
                    "The sound service went down {count} times in the last minute",
                    u32::try_from(count).unwrap_or(u32::MAX),
                )
                .replace("{count}", &count.to_string()),
            ),
            Situation::StillRestarting => {
                Some(tr("The sound service keeps going down after restarting"))
            }
        }
    }

    /// The button's label: once restarting did not help, asking for help
    /// is the next step.
    fn action(self) -> String {
        match self {
            Situation::StillRestarting => tr("Ask an AI for help"),
            _ => tr("Restart the sound service"),
        }
    }
}

pub struct Status {
    /// One banner per page, each saying the same.
    banners: RefCell<Vec<adw::Banner>>,
    /// WirePlumber restarting in a loop, while the banner says so.
    looping: Cell<Option<Restarting>>,
    /// Ends the loop's state once WirePlumber has run for a minute; armed
    /// only while that state shows and WirePlumber runs.
    calm: big_gtk_kit::timer::OnceTimer,
    situation: Cell<Situation>,
    audio: Weak<Audio>,
    client: Weak<Client>,
}

impl Status {
    pub fn new(audio: &Rc<Audio>, client: &Weak<Client>) -> Rc<Self> {
        Rc::new(Status {
            banners: RefCell::default(),
            looping: Cell::new(None),
            calm: big_gtk_kit::timer::OnceTimer::new(),
            situation: Cell::new(Situation::Running),
            audio: Rc::downgrade(audio),
            client: client.clone(),
        })
    }

    /// A banner for one more page, saying what the others say.
    pub fn banner(self: &Rc<Self>) -> adw::Banner {
        let banner = crate::processing::fault_banner();
        let status = Rc::downgrade(self);
        banner.connect_button_clicked(move |banner| {
            if let Some(status) = status.upgrade() {
                status.repair(banner);
            }
        });
        self.banners.borrow_mut().push(banner.clone());
        self.say(&banner);
        banner
    }

    /// The banner's action: restart the sound service, or ask for help once
    /// restarting did not; a failure shows over `banner`.
    fn repair(self: &Rc<Self>, banner: &adw::Banner) {
        if self.situation.get() == Situation::StillRestarting {
            let _ = banner.activate_action("win.ask-assistant", None);
            return;
        }
        let Some(client) = self.client.upgrade() else {
            return;
        };
        let (banner, status) = (banner.clone(), Rc::downgrade(self));
        glib::spawn_future_local(async move {
            let done = client.restart_sound_service().await;
            if let Some(status) = status.upgrade()
                && done.is_ok()
            {
                status.restarted();
                status.show_again();
            }
            if let Err(error) = done {
                crate::show_error(
                    &banner,
                    &tr("Could not restart the sound service"),
                    &crate::cause(&error),
                );
            }
        });
        self.show_again();
    }

    /// A restart from the banner ended: a WirePlumber that leaves from now
    /// on was not fixed by it.
    fn restarted(&self) {
        let Some(audio) = self.audio.upgrade() else {
            return;
        };
        let total = audio.departures().total();
        self.looping
            .set(self.looping.get().map(|looping| Restarting {
                restarted: Some(total),
                ..looping
            }));
    }

    /// The loop WirePlumber restarts in now, as the banner's situation; the
    /// timeout that ends it armed while WirePlumber runs.
    fn follow_loop(&self) -> Option<Situation> {
        let audio = self.audio.upgrade()?;
        let departures = audio.departures();
        let now = Instant::now();
        let looping = Restarting::follow(self.looping.get(), &departures, now);
        self.looping.set(looping);
        self.calm.cancel();
        if let (Some(_), Some(up)) = (looping, departures.up_for(now)) {
            // A little past the minute, so the reading it asks for finds it over.
            let left = DEPARTURES_WINDOW.saturating_sub(up) + Duration::from_millis(50);
            let audio = Rc::downgrade(&audio);
            self.calm.arm(left, move || {
                if let Some(audio) = audio.upgrade() {
                    audio.repeat();
                }
            });
        }
        looping.map(|looping| looping.situation(departures.total()))
    }

    /// WirePlumber restarts in a loop: the cards' devices come and go.
    pub fn unstable(&self) -> bool {
        matches!(
            self.situation.get(),
            Situation::Restarting(_) | Situation::StillRestarting
        )
    }

    fn show_again(&self) {
        if let Some(audio) = self.audio.upgrade() {
            self.show(audio.graph().as_ref());
        }
    }

    /// A reading of the graph, or that PipeWire is away.
    pub fn show(&self, graph: Option<&Graph>) {
        let heard = self.audio.upgrade().is_some_and(|audio| audio.heard());
        let looping = self.follow_loop();
        self.situation.set(Situation::of(graph, heard, looping));
        for banner in self.banners.borrow().iter() {
            self.say(banner);
        }
    }

    /// `banner` says the situation; while the sound service restarts, its
    /// title says so and no button waits.
    fn say(&self, banner: &adw::Banner) {
        let situation = self.situation.get();
        let Some(sentence) = situation.sentence() else {
            banner.set_revealed(false);
            return;
        };
        let waiting =
            situation != Situation::StillRestarting && crate::client::restarting(&self.client);
        let title = if waiting {
            tr("Restarting the sound service…")
        } else {
            sentence
        };
        // A banner's title is markup.
        banner.set_title(&glib::markup_escape_text(&title));
        let action = (!waiting).then(|| situation.action());
        banner.set_button_label(action.as_deref());
        banner.set_revealed(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Running until the graph is heard, the service before the loop.
    #[test]
    fn situation_order() {
        let graph = Graph::default();
        let looping = Some(Situation::Restarting(3));
        assert_eq!(Situation::of(None, false, looping), Situation::Running);
        assert_eq!(Situation::of(None, true, looping), Situation::Stopped);
        assert_eq!(
            Situation::of(Some(&graph), true, looping),
            Situation::Restarting(3)
        );
        assert_eq!(Situation::of(Some(&graph), true, None), Situation::Running);
        assert_eq!(Situation::Running.sentence(), None);
    }

    /// The brief's rule: three departures within a minute start the loop,
    /// which ends once WirePlumber has run for a minute, and turns into
    /// "keeps going down after restarting" when it leaves after a restart.
    #[test]
    fn loop_starts_and_ends() {
        let start = Instant::now();
        let mut departures = Departures::default();
        let mut step = |looping: Option<Restarting>, running: bool, second: u64| {
            let now = start + Duration::from_secs(second);
            departures.see(Some(running), now);
            (
                Restarting::follow(looping, &departures, now),
                departures.total(),
            )
        };
        let mut looping = step(None, true, 0).0;
        for second in [10, 20] {
            looping = step(looping, false, second).0;
            assert_eq!(looping, None);
            looping = step(looping, true, second + 1).0;
        }
        let (seen, total) = step(looping, false, 30);
        assert_eq!(
            seen.map(|seen| seen.situation(total)),
            Some(Situation::Restarting(3))
        );
        let (up, total) = step(seen, true, 31);
        let restarted = up.map(|up| Restarting {
            restarted: Some(total),
            ..up
        });
        assert_eq!(
            restarted.map(|looping| looping.situation(total)),
            Some(Situation::Restarting(3))
        );
        let (still, total) = step(restarted, false, 40);
        assert_eq!(
            still.map(|still| still.situation(total)),
            Some(Situation::StillRestarting)
        );
        let (up, _) = step(still, true, 41);
        let (almost, _) = step(up, true, 100);
        assert!(almost.is_some(), "59 s up");
        assert_eq!(step(almost, true, 101).0, None);
    }
}
