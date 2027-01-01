//! Listen to the microphone, in a microphone's ⌄ on Microphones, and "Hear my
//! voice" on Speak and in the help: while it is on, the microphone app's
//! `listen-back` plays the microphone through the output in use two seconds
//! late. One microphone plays back at a time, and every control of it shows
//! that. It stays on until the person turns it off or the control that turned
//! it on goes, either of which closes the command's input, on which it stops;
//! a crash closes that input too. When the command ends on its own (a filter
//! loading again, the microphone gone for a moment), it starts again.
use crate::controls::switch_row;
use crate::tr;
use gtk::prelude::*;
use gtk::{gio, glib};
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

/// A command that played this long ended for a new reason: the wait before
/// starting again goes back to its shortest.
const STEADY: Duration = Duration::from_secs(10);
/// The longest wait before starting again; it doubles from one second.
const LONGEST_WAIT: Duration = Duration::from_secs(16);

/// What the row says while it is off and nothing went wrong.
fn warning() -> String {
    tr(
        "Plays it 2 s later through the output in use. Use headphones: on speakers the sound goes back into the microphone.",
    )
}

/// What turns it on and off: Microphones' switch in its row, or the
/// button of Home and Speak, which says why it stopped on a line of its
/// own.
enum Control {
    Switch(gtk::Switch),
    Button(gtk::ToggleButton, gtk::Label, String),
}

/// The microphone the person asked to hear.
struct Asked {
    /// Its `node.name`.
    microphone: String,
    /// The control turned on: when it comes to stand for another microphone,
    /// that one plays back, and nothing does once it goes.
    by: Weak<ListenBack>,
}

/// The one microphone the window plays back, which every [`ListenBack`] turns
/// on and off.
pub(crate) struct PlayedBack {
    asked: RefCell<Option<Asked>>,
    /// The command playing the microphone back, the task that waits for
    /// it and when it started.
    running: RefCell<Option<(glib::JoinHandle<()>, gio::Subprocess, Instant)>>,
    /// The start waiting after the command ended on its own.
    again: big_gtk_kit::timer::OnceTimer,
    /// The ends in a row, each before [`STEADY`]: the next wait doubles.
    ends: Cell<u32>,
    /// Why a microphone, by its `node.name`, stopped playing back.
    stopped: RefCell<Option<(String, String)>>,
    controls: RefCell<Vec<Weak<ListenBack>>>,
}

pub(crate) struct ListenBack {
    /// Microphones' row; the button's owner places the button instead.
    pub(super) row: adw::ActionRow,
    control: Control,
    /// The microphone's `node.name`.
    microphone: RefCell<String>,
    played: Rc<PlayedBack>,
    updating: Cell<bool>,
}

impl ListenBack {
    /// The row with its switch.
    pub(crate) fn new(played: &Rc<PlayedBack>) -> Rc<Self> {
        let switch = gtk::Switch::new();
        let row = switch_row(&switch, &tr("Listen to the microphone"), &warning());
        let listen = Self::with(played, row, Control::Switch(switch.clone()));
        let weak = Rc::downgrade(&listen);
        switch.connect_active_notify(move |switch| {
            if let Some(listen) = weak.upgrade() {
                listen.turned(switch.is_active());
            }
        });
        listen
    }

    /// The same button as "Listen", for a row that says the rest.
    pub(crate) fn short_button(played: &Rc<PlayedBack>) -> Rc<Self> {
        let off = gettextrs::pgettext("hear yourself", "Listen");
        let button = gtk::ToggleButton::builder()
            .child(
                &adw::ButtonContent::builder()
                    .icon_name("audio-headphones-symbolic")
                    .label(&off)
                    .build(),
            )
            .halign(gtk::Align::Start)
            .build();
        Self::with_button(played, button, off)
    }

    /// The same button as a tile, its icon over "Hear my voice".
    pub(crate) fn tile(played: &Rc<PlayedBack>) -> Rc<Self> {
        let off = tr("Hear my voice");
        let (content, _) = crate::layout::tile_content(
            &gtk::gio::ThemedIcon::new("audio-headphones-symbolic"),
            &off,
        );
        let button = gtk::ToggleButton::builder()
            .child(&content)
            .css_classes(["tile-button"])
            .build();
        Self::with_button(played, button, off)
    }

    /// `button`, saying `off` while it does not play the microphone back.
    fn with_button(played: &Rc<PlayedBack>, button: gtk::ToggleButton, off: String) -> Rc<Self> {
        button.set_tooltip_text(Some(&warning()));
        let said = gtk::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .selectable(true)
            .visible(false)
            .css_classes(["dim-label", "caption"])
            .build();
        let control = Control::Button(button.clone(), said, off);
        let listen = Self::with(played, adw::ActionRow::new(), control);
        let weak = Rc::downgrade(&listen);
        button.connect_toggled(move |button| {
            if let Some(listen) = weak.upgrade() {
                listen.label_button(button);
                listen.turned(button.is_active());
            }
        });
        listen
    }

    fn with(played: &Rc<PlayedBack>, row: adw::ActionRow, control: Control) -> Rc<Self> {
        let listen = Rc::new(ListenBack {
            row,
            control,
            microphone: RefCell::default(),
            played: played.clone(),
            updating: Cell::new(false),
        });
        played.controls.borrow_mut().push(Rc::downgrade(&listen));
        listen
    }

    /// The button and its line, for the owner of [`ListenBack::tile`] or
    /// [`ListenBack::short_button`] to place.
    pub(crate) fn button_parts(&self) -> Option<(&gtk::ToggleButton, &gtk::Label)> {
        match &self.control {
            Control::Button(button, said, _) => Some((button, said)),
            Control::Switch(_) => None,
        }
    }

    fn label_button(&self, button: &gtk::ToggleButton) {
        let Control::Button(_, _, off) = &self.control else {
            return;
        };
        let label = if button.is_active() {
            tr("Stop listening")
        } else {
            off.clone()
        };
        let Some(child) = button.child() else {
            return;
        };
        if let Some(content) = child.downcast_ref::<adw::ButtonContent>() {
            content.set_label(&label);
        } else if let Some(words) = big_gtk_kit::widget_tree::subtree(&child)
            .find_map(|each| each.downcast::<gtk::Label>().ok())
        {
            // A tile: its label under the icon.
            words.set_label(&label);
        }
    }

    /// The person turned it on or off.
    fn turned(self: &Rc<Self>, on: bool) {
        if self.updating.get() {
            return;
        }
        self.played.ask(on.then(|| Asked {
            microphone: self.microphone.borrow().clone(),
            by: Rc::downgrade(self),
        }));
    }

    /// Why playing back stopped, or `None` for the warning: the row's
    /// subtitle; a button says the warning in its tooltip, and only why it
    /// stopped on its line.
    fn say(&self, said: Option<&str>) {
        match &self.control {
            Control::Switch(_) => self
                .row
                .set_subtitle(&said.map_or_else(warning, str::to_owned)),
            Control::Button(_, line, _) => {
                line.set_visible(said.is_some());
                line.set_text(said.unwrap_or_default());
            }
        }
    }

    fn control(&self) -> &gtk::Widget {
        match &self.control {
            Control::Switch(switch) => switch.upcast_ref(),
            Control::Button(button, ..) => button.upcast_ref(),
        }
    }

    /// Show `microphone`, its node name and what the person calls it.
    /// While this control is what turned it on, another microphone plays back
    /// in place of the last, and none pauses it until one comes back; else
    /// none leaves the control unusable under the last one's name.
    pub(crate) fn show(&self, microphone: Option<(&str, &str)>) {
        let control = self.control();
        let asked_here = self.played.asked_by(self);
        control.set_sensitive(microphone.is_some() || asked_here);
        let Some((name, device)) = microphone else {
            if asked_here {
                self.played.stop();
            }
            return;
        };
        let another = *self.microphone.borrow() != name;
        if another {
            name.clone_into(&mut self.microphone.borrow_mut());
        }
        if asked_here {
            self.played.play(name);
        } else if another {
            self.refresh();
        }
        big_gtk_kit::accessible::name(
            control,
            &tr("Listen to {device}").replace("{device}", device),
        );
    }

    /// Show whether this control's microphone plays back, or why it stopped.
    fn refresh(&self) {
        let microphone = self.microphone.borrow();
        self.set_active(self.played.plays(&microphone));
        let stopped = self.played.stopped.borrow();
        self.say(
            stopped
                .as_ref()
                .filter(|(name, _)| *name == *microphone)
                .map(|(_, said)| said.as_str()),
        );
    }

    fn set_active(&self, active: bool) {
        self.updating.set(true);
        match &self.control {
            Control::Switch(switch) => big_gtk_kit::switch::set_active(switch, active),
            Control::Button(button, ..) => {
                button.set_active(active);
                self.label_button(button);
            }
        }
        self.updating.set(false);
    }
}

impl Drop for ListenBack {
    fn drop(&mut self) {
        if self.played.asked_by(self) {
            self.played.ask(None);
        }
    }
}

impl PlayedBack {
    pub(crate) fn new() -> Rc<Self> {
        Rc::new(PlayedBack {
            asked: RefCell::default(),
            running: RefCell::default(),
            again: big_gtk_kit::timer::OnceTimer::new(),
            ends: Cell::new(0),
            stopped: RefCell::default(),
            controls: RefCell::default(),
        })
    }

    fn asked_by(&self, control: &ListenBack) -> bool {
        let asked = self.asked.borrow();
        asked
            .as_ref()
            .is_some_and(|asked| std::ptr::eq(asked.by.as_ptr(), control))
    }

    fn plays(&self, microphone: &str) -> bool {
        let asked = self.asked.borrow();
        asked
            .as_ref()
            .is_some_and(|asked| asked.microphone == microphone)
    }

    /// Play back what the person asked for, in place of the last, or nothing.
    fn ask(self: &Rc<Self>, asked: Option<Asked>) {
        self.stop();
        self.ends.set(0);
        let start = asked.is_some();
        self.asked.replace(asked);
        if start {
            self.start();
        } else {
            self.tell(None);
        }
    }

    /// Play `microphone` back for the control turned on: it starts unless it
    /// plays already or waits to start again.
    fn play(self: &Rc<Self>, microphone: &str) {
        if !self.plays(microphone) {
            self.stop();
            if let Some(asked) = self.asked.borrow_mut().as_mut() {
                microphone.clone_into(&mut asked.microphone);
            }
        }
        if self.running.borrow().is_none() && !self.again.is_pending() {
            self.start();
        }
    }

    /// Show every control what plays back, and why it stopped: `stopped`.
    fn tell(&self, stopped: Option<(String, String)>) {
        self.stopped.replace(stopped);
        let controls: Vec<Rc<ListenBack>> = {
            let mut controls = self.controls.borrow_mut();
            controls.retain(|control| control.strong_count() > 0);
            controls.iter().filter_map(Weak::upgrade).collect()
        };
        for control in controls {
            control.refresh();
        }
    }

    /// Say `said` from the control turned on.
    fn announce(&self, said: &str) {
        let by = self
            .asked
            .borrow()
            .as_ref()
            .and_then(|asked| asked.by.upgrade());
        if let Some(by) = by {
            crate::announce(by.control(), said);
        }
    }

    /// Start playing back the microphone asked for.
    fn start(self: &Rc<Self>) {
        self.stop();
        let Some(microphone) = self
            .asked
            .borrow()
            .as_ref()
            .map(|asked| asked.microphone.clone())
        else {
            return;
        };
        self.tell(None);
        let flags = gio::SubprocessFlags::STDIN_PIPE | gio::SubprocessFlags::STDERR_PIPE;
        let started = crate::microphone_cli(&["listen-back", &microphone], flags);
        let command = match started {
            Ok(command) => command,
            Err(cause) => return self.give_up(microphone, &cause),
        };
        let weak = Rc::downgrade(self);
        let task = glib::spawn_future_local({
            let command = command.clone();
            let said = crate::command_lines::drain_stderr(&command);
            async move {
                let waited = command.wait_future().await;
                let said = said.await.unwrap_or_default();
                let said = said.trim();
                let Some(played) = weak.upgrade() else {
                    return;
                };
                let since = played
                    .running
                    .replace(None)
                    .map_or_else(Instant::now, |(_, _, since)| since);
                let cause = match waited {
                    Err(error) => error.message().to_owned(),
                    Ok(()) if said.is_empty() => {
                        tr("The microphone app stopped without saying why")
                    }
                    Ok(()) => {
                        // The command line's own words go to the log; the row
                        // says it in the person's language.
                        eprintln!("bigsound-app: {said}");
                        tr("playing it back ended unexpectedly")
                    }
                };
                played.ended(since, &microphone, &cause);
            }
        });
        self.running.replace(Some((task, command, Instant::now())));
    }

    /// Stop playing back: the command's input closes, on which it stops,
    /// and a start waiting to come is dropped.
    fn stop(&self) {
        self.again.cancel();
        if let Some((task, command, _)) = self.running.take() {
            task.abort();
            if let Some(input) = command.stdin_pipe() {
                // Closing a pipe does not block; a failure leaves the
                // command to stop with the window.
                let _ = input.close(gio::Cancellable::NONE);
            }
        }
    }

    /// The command that started at `since` for `microphone` ended on its own
    /// for `cause`: it starts again after a wait that doubles while it keeps
    /// ending soon.
    fn ended(self: &Rc<Self>, since: Instant, microphone: &str, cause: &str) {
        eprintln!("bigsound-app: hear my voice starts again: {cause}");
        // It stays on, so the line says why nothing plays until it starts.
        let said = tr("Stopped: {cause}").replace("{cause}", cause);
        let steady = since.elapsed() >= STEADY;
        // The first stop of a run of them; the restarts after it go unsaid.
        if self.ends.get() == 0 || steady {
            self.announce(&said);
        }
        self.tell(Some((microphone.to_owned(), said)));
        let ends = if steady {
            1
        } else {
            self.ends.get().saturating_add(1)
        };
        self.ends.set(ends);
        let wait = Duration::from_secs(1u64 << ends.saturating_sub(1).min(4)).min(LONGEST_WAIT);
        let weak = Rc::downgrade(self);
        self.again.arm(wait, move || {
            if let Some(played) = weak.upgrade() {
                played.start();
            }
        });
    }

    /// The command could not start for `microphone`, for `cause`: its controls
    /// go off, and say why until one is turned on again.
    fn give_up(&self, microphone: String, cause: &str) {
        let said = tr("Stopped: {cause}").replace("{cause}", cause);
        self.announce(&said);
        self.asked.replace(None);
        self.tell(Some((microphone, said)));
    }
}

impl Drop for PlayedBack {
    fn drop(&mut self) {
        self.stop();
    }
}
