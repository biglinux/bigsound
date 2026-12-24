//! The hearing test's dialog, opened from "Adjust to my hearing": with
//! headphones, the person sets the volume against a reference beep, then
//! presses Heard as pulsed beeps rise in one ear, then the other (see
//! `ascent`). The output plays through a neutral chain meanwhile, so each
//! beep reaches one ear as the headphones play it. A change of the volume
//! puts it back and pauses; a change of the output or its socket stops the
//! test. Nothing is kept before the person chooses "Use this adjustment".
//! The same dialog retakes one tone at the volume of the test.

mod ascent;

use crate::audio::{Audio, GraphFollower};
use crate::client::{Client, Command, Correction};
use crate::hearing::tone_on;
use crate::layout::centered;
use crate::naming::naming;
use crate::tr;
use ascent::{After, Ascent, Session};
use big_gtk_kit::dialog::Dialog;
use bigsound_audio::{AudioCommand, GlobalId, Graph, Node, Volume, channel_abbreviation};
use bigsound_core::correction::{Answer, Headphone, Hearing, Taken};
use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

/// The level of the reference beep the volume is set against, in dBFS:
/// set "quiet, but easy to hear", it puts thresholds near −75 dBFS for any
/// hearing and headphone.
const REFERENCE_DB: f64 = -45.0;
/// A beep: three pulses of 225 ms, 225 ms apart.
const BEEP: Duration = Duration::from_millis(1125);
/// How long after a beep a press still answers it.
const REACTION: Duration = Duration::from_millis(1000);
/// Beeps in a row that never showed in the graph before the test stops: a busy
/// computer may show one too late.
const LOST_BEEPS: u32 = 3;
/// The silence after the reaction, drawn at random so the next beep cannot
/// be timed: 1.2 to 2.5 s from the beep's end in all.
const SILENCE_MS: (i32, i32) = (200, 1500);
/// How often the reference beep plays while the volume is set.
const REFERENCE_EVERY: Duration = Duration::from_millis(1600);
/// About how long a tone takes, to say how long is left.
const TONE_SECONDS: usize = 14;
/// The output volumes the test plays at, in percent: its volume page's range.
const VOLUME_PERCENT: (f64, f64) = (0.0, 100.0);

/// The plain name of each band of the test, the number for those who look
/// for it.
pub(crate) fn band_name(band: usize) -> String {
    match band {
        0 => tr("Bass (250 Hz)"),
        1 => tr("Low mids (500 Hz)"),
        2 => tr("Voice (1 kHz)"),
        3 => tr("Clear voice (2 kHz)"),
        4 => tr("Treble (4 kHz)"),
        _ => tr("Fine treble (8 kHz)"),
    }
}

/// An ear's name: 0 the left.
pub(crate) fn ear_name(ear: usize) -> String {
    if ear == 0 {
        tr("Left ear")
    } else {
        tr("Right ear")
    }
}

/// The output as the test found it: a change of its node or socket stops
/// the test.
#[derive(Clone, Debug, PartialEq)]
struct Seen {
    node: GlobalId,
    /// Another node may take the id of one that is gone, never its serial.
    serial: Option<u64>,
    /// The positions of its left and right channels.
    ears: [u32; 2],
    route: Option<i32>,
}

impl Seen {
    /// `node` as `graph` has it; `None` without a left and a right channel.
    fn of(graph: &Graph, node: &Node) -> Option<Self> {
        let volume = graph.volume_of(node.id)?;
        let position = |name: &str| {
            volume
                .positions
                .iter()
                .copied()
                .find(|&position| channel_abbreviation(position) == Some(name))
        };
        Some(Seen {
            node: node.id,
            serial: node.serial,
            ears: [position("FL")?, position("FR")?],
            route: graph.route_of(node.id).map(|route| route.index),
        })
    }
}

/// What the dialog is for: the whole test, or one tone of `kept` again.
#[derive(Clone, Debug)]
enum Purpose {
    Whole,
    Again {
        ear: usize,
        band: usize,
        kept: Box<Hearing>,
    },
}

/// Where the test is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Prepare,
    Volume,
    /// A beep plays, or the person may still answer it.
    Listening,
    /// The silence after a beep's window: a press here is too early.
    Silent,
    Paused,
    /// A page that waits for a button: the other ear, nothing heard, the end.
    Waiting,
}

/// The widgets of the dialog.
struct Pages {
    stack: gtk::Stack,
    cancel: gtk::Button,
    pause: gtk::Button,
    prepare_go: gtk::Button,
    volume: gtk::Scale,
    volume_value: gtk::Label,
    volume_note: gtk::Label,
    volume_muted: gtk::Label,
    volume_go: gtk::Button,
    progress: gtk::ProgressBar,
    left: gtk::Label,
    ear_drawn: Rc<Cell<usize>>,
    figure: gtk::DrawingArea,
    ear: gtk::Label,
    count: gtk::Label,
    say: gtk::Label,
    heard: gtk::Button,
    paused_note: gtk::Label,
    paused_stop: gtk::Button,
    paused_go: gtk::Button,
    other_go: gtk::Button,
    silent_ear: gtk::Label,
    silent_go: gtk::Button,
    silent_retry: gtk::Button,
    end_title: gtk::Label,
    end_text: gtk::Label,
    end_note: gtk::Label,
    end_discard: gtk::Button,
    end_use: gtk::Button,
}

/// One opening of the dialog.
struct Run {
    dialog: Dialog,
    pages: Pages,
    purpose: Purpose,
    stage: Cell<Stage>,
    seen: RefCell<Option<Seen>>,
    /// The volume locked for the test, in percent.
    locked: Cell<Option<f64>>,
    /// The volume the output had before the test set its own.
    before: Cell<Option<f64>>,
    /// The test's volume slider took the mute off the output.
    unmuted: Cell<bool>,
    /// The volume slider shows a reading, which it then does not write.
    following: Cell<bool>,
    session: RefCell<Session>,
    ascent: RefCell<Ascent>,
    /// Each scheduled step carries the run's step number; a later one
    /// makes it stale.
    step: Cell<u64>,
    pressed: Cell<bool>,
    /// The beep showed in the graph: one that never does did not play.
    tone_seen: Cell<bool>,
    /// The beeps in a row that never did.
    lost: Cell<u32>,
    /// The reference beep goes to this ear next.
    reference_ear: Cell<usize>,
    /// The least minutes said so far: the estimate only goes down.
    minutes: Cell<usize>,
    /// What the test found, kept until the person chooses.
    found: RefCell<Option<Hearing>>,
    /// The test ended: kept, discarded or stopped.
    over: Cell<bool>,
    /// The waiting page a pause came from, which Continue goes back to.
    paused_from: RefCell<Option<String>>,
    _follower: Rc<GraphFollower>,
}

pub(crate) struct HearingTest {
    client: Weak<Client>,
    audio: Weak<Audio>,
    /// The headphone correction playing on the output in use.
    headphone: RefCell<Option<Headphone>>,
    run: RefCell<Option<Rc<Run>>>,
    this: Weak<HearingTest>,
}

/// The headphones drawn from the front, the side in `ear` filled.
fn headphones(ear: &Rc<Cell<usize>>) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::builder()
        .content_width(120)
        .content_height(64)
        .halign(gtk::Align::Center)
        .accessible_role(gtk::AccessibleRole::Presentation)
        .build();
    let ear = ear.clone();
    area.set_draw_func(move |area, cairo, width, height| {
        let ink = area.color();
        let accent = adw::StyleManager::default().accent_color_rgba();
        let paint = |color: &gtk::gdk::RGBA, alpha: f32| {
            cairo.set_source_rgba(
                f64::from(color.red()),
                f64::from(color.green()),
                f64::from(color.blue()),
                f64::from(color.alpha() * alpha),
            );
        };
        let (w, h) = (f64::from(width), f64::from(height));
        cairo.set_line_width(3.0);
        paint(&ink, 0.55);
        cairo.move_to(w * 0.18, h * 0.62);
        cairo.curve_to(w * 0.18, 0.0, w * 0.82, 0.0, w * 0.82, h * 0.62);
        let _ = cairo.stroke();
        for side in 0..2 {
            let x = if side == 0 { w * 0.08 } else { w * 0.72 };
            let (cup_w, cup_h) = (w * 0.2, h * 0.47);
            let y = h - cup_h - 2.0;
            let r = cup_w / 2.5;
            cairo.new_sub_path();
            cairo.arc(x + cup_w - r, y + r, r, -std::f64::consts::FRAC_PI_2, 0.0);
            cairo.arc(
                x + cup_w - r,
                y + cup_h - r,
                r,
                0.0,
                std::f64::consts::FRAC_PI_2,
            );
            cairo.arc(
                x + r,
                y + cup_h - r,
                r,
                std::f64::consts::FRAC_PI_2,
                std::f64::consts::PI,
            );
            cairo.arc(
                x + r,
                y + r,
                r,
                std::f64::consts::PI,
                1.5 * std::f64::consts::PI,
            );
            cairo.close_path();
            if side == ear.get() {
                paint(&accent, 1.0);
                let _ = cairo.fill_preserve();
            } else {
                paint(&ink, 1.0);
            }
            let _ = cairo.stroke();
        }
    });
    area
}

/// A page of the dialog: its parts in a column.
fn column(parts: &[&gtk::Widget]) -> gtk::Box {
    let page = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .build();
    for part in parts {
        page.append(*part);
    }
    page
}

/// Buttons under a page's text, centered as the text is.
fn actions(buttons: &[&gtk::Button]) -> gtk::Box {
    let row = gtk::Box::builder()
        .spacing(12)
        .homogeneous(true)
        .halign(gtk::Align::Center)
        .margin_top(12)
        .build();
    for button in buttons {
        row.append(*button);
    }
    row
}

fn button(label: &str, suggested: bool) -> gtk::Button {
    let button = gtk::Button::builder().label(label).build();
    if suggested {
        button.add_css_class("suggested-action");
    }
    button
}

/// The dialog's widgets and its content: the header and the pages.
fn pages() -> (Pages, adw::ToolbarView) {
    let ear_drawn = Rc::new(Cell::new(0));
    let volume = big_gtk_kit::slider::with_range(
        gtk::Orientation::Horizontal,
        VOLUME_PERCENT.0,
        VOLUME_PERCENT.1,
        1.0,
    );
    volume.set_hexpand(true);
    volume.update_property(&[gtk::accessible::Property::Label(&tr("Headphone volume"))]);
    let pages = Pages {
        stack: gtk::Stack::builder().vhomogeneous(false).build(),
        cancel: button(&tr("Cancel"), false),
        pause: gtk::Button::builder()
            .child(
                &adw::ButtonContent::builder()
                    .icon_name("media-playback-pause-symbolic")
                    .label(tr("Pause"))
                    .build(),
            )
            .build(),
        prepare_go: button(&tr("Continue"), true),
        volume,
        volume_value: gtk::Label::builder().css_classes(["numeric"]).build(),
        volume_note: centered(
            &tr("After this, do not touch the volume until the test ends."),
            &["caption", "dim-label"],
        ),
        volume_muted: crate::layout::centered("", &["warning"]),
        volume_go: button(&tr("Ready, start"), true),
        progress: gtk::ProgressBar::new(),
        left: gtk::Label::builder()
            .xalign(0.0)
            .css_classes(["caption", "dim-label"])
            .build(),
        figure: headphones(&ear_drawn),
        ear_drawn,
        ear: centered("", &["title-2"]),
        count: centered("", &["caption", "dim-label"]),
        say: centered("", &[]),
        heard: gtk::Button::builder()
            .label(tr("Heard"))
            .css_classes(["suggested-action", "pill"])
            .height_request(48)
            .build(),
        paused_note: centered("", &[]),
        paused_stop: button(&tr("Stop the test"), false),
        paused_go: button(&tr("Continue"), true),
        other_go: button(&tr("Continue"), true),
        silent_ear: centered("", &["title-2"]),
        silent_go: button(&tr("Go on anyway"), false),
        silent_retry: button(&tr("Check and try again"), true),
        end_title: centered("", &["title-3"]),
        end_text: centered("", &[]),
        end_note: centered(
            &tr("Nothing is kept before you choose."),
            &["caption", "dim-label"],
        ),
        end_discard: button(&tr("Discard"), false),
        end_use: button(&tr("Use this adjustment"), true),
    };
    pages.volume_muted.set_visible(false);
    let volume_line = gtk::Box::builder().spacing(12).build();
    volume_line.append(&pages.volume);
    volume_line.append(&pages.volume_value);
    let prepare = column(&[
        centered(
            &tr("Put on the headphones: the side marked L on the left ear, R on the right. Stay somewhere quiet and pause music and videos."),
            &[],
        )
        .upcast_ref(),
        actions(&[&pages.prepare_go]).upcast_ref(),
    ]);
    let volume_page = column(&[
        centered(
            &tr("You are hearing beeps on both sides. Change the volume until the beep is quiet, but easy to hear."),
            &[],
        )
        .upcast_ref(),
        volume_line.upcast_ref(),
        pages.volume_muted.upcast_ref(),
        pages.volume_note.upcast_ref(),
        actions(&[&pages.volume_go]).upcast_ref(),
    ]);
    let test = column(&[
        pages.progress.upcast_ref(),
        pages.left.upcast_ref(),
        pages.figure.upcast_ref(),
        pages.ear.upcast_ref(),
        pages.count.upcast_ref(),
        pages.say.upcast_ref(),
        pages.heard.upcast_ref(),
        centered(&tr("Or press the space bar"), &["caption", "dim-label"]).upcast_ref(),
    ]);
    let paused = column(&[
        pages.paused_note.upcast_ref(),
        actions(&[&pages.paused_stop, &pages.paused_go]).upcast_ref(),
    ]);
    let other = column(&[
        centered(&tr("Left ear noted. Now the right ear."), &["title-3"]).upcast_ref(),
        actions(&[&pages.other_go]).upcast_ref(),
    ]);
    let silent = column(&[
        pages.silent_ear.upcast_ref(),
        centered(
            &tr("You did not mark the first two sounds on this side"),
            &["title-3"],
        )
        .upcast_ref(),
        centered(
            &tr("Check that the headphone is on and well placed. If you already know you hear little on this side, you can go on: for the sounds you do not hear, the adjustment strengthens this side with care, without overdoing it."),
            &[],
        )
        .upcast_ref(),
        actions(&[&pages.silent_go, &pages.silent_retry]).upcast_ref(),
    ]);
    let end = column(&[
        pages.end_title.upcast_ref(),
        pages.end_text.upcast_ref(),
        centered(
            &tr("Nothing gets louder than these headphones already played: the adjustment lowers the rest to make room."),
            &[],
        )
        .upcast_ref(),
        pages.end_note.upcast_ref(),
        actions(&[&pages.end_discard, &pages.end_use]).upcast_ref(),
    ]);
    for (name, page) in [
        ("prepare", &prepare),
        ("volume", &volume_page),
        ("test", &test),
        ("paused", &paused),
        ("other", &other),
        ("silent", &silent),
        ("end", &end),
    ] {
        pages.stack.add_named(page, Some(name));
    }
    let header = big_gtk_kit::window_handle::header_bar(
        adw::HeaderBar::builder()
            .show_start_title_buttons(false)
            .show_end_title_buttons(false),
    );
    header.pack_start(&pages.cancel);
    header.pack_end(&pages.pause);
    pages
        .progress
        .update_property(&[gtk::accessible::Property::Label(&tr("Hearing test"))]);
    // Read once, as Heard takes the focus: a line spoken at each change
    // would cover the beeps.
    pages
        .heard
        .update_property(&[gtk::accessible::Property::Description(&format!(
            "{} {}",
            tr("The beeps start faint and get stronger. Press Heard as soon as you hear the beep."),
            tr("Or press the space bar"),
        ))]);
    pages.stack.set_margin_top(12);
    pages.stack.set_margin_bottom(24);
    pages.stack.set_margin_start(24);
    pages.stack.set_margin_end(24);
    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    view.set_content(Some(&pages.stack));
    (pages, view)
}

/// The end page's title and text for what the test found, said as what the
/// adjustment does, never what the ear is.
fn summary(hearing: &Hearing, headphone: Option<&Headphone>) -> (String, String) {
    let gains = hearing.gains(headphone);
    let mut most = (0, 0, 0.0_f64);
    for (ear, bands) in gains.iter().enumerate() {
        for (band, gain) in bands.iter().enumerate() {
            if *gain > most.2 {
                most = (ear, band, *gain);
            }
        }
    }
    let title = if most.2 < 2.0 {
        tr("Both sides answered alike. The adjustment barely changes the sound.")
    } else {
        match (most.0, most.1) {
            (0, 0 | 1) => tr("The adjustment will make the bass stronger on the left side"),
            (0, 2 | 3) => tr("The adjustment will make the voice stronger on the left side"),
            (0, _) => tr("The adjustment will make the treble stronger on the left side"),
            (_, 0 | 1) => tr("The adjustment will make the bass stronger on the right side"),
            (_, 2 | 3) => tr("The adjustment will make the voice stronger on the right side"),
            _ => tr("The adjustment will make the treble stronger on the right side"),
        }
    };
    let missed: Vec<(usize, usize)> = hearing
        .results
        .iter()
        .enumerate()
        .flat_map(|(ear, answers)| {
            answers
                .iter()
                .enumerate()
                .filter(|(_, answer)| **answer == Answer::AboveCeiling)
                .map(move |(band, _)| (ear, band))
        })
        .collect();
    let text = match missed.as_slice() {
        [] => String::new(),
        [(ear, band)] => if *ear == 0 {
            tr("One sound was not heard on the left side ({sound}). It may be the volume or how the headphone sits. You can test only that sound again.")
        } else {
            tr("One sound was not heard on the right side ({sound}). It may be the volume or how the headphone sits. You can test only that sound again.")
        }
        .replace("{sound}", &band_name(*band)),
        _ => gettextrs::ngettext(
            "{count} sound was not heard. It may be the volume or how the headphone sits. You can test only those sounds again.",
            "{count} sounds were not heard. It may be the volume or how the headphone sits. You can test only those sounds again.",
            u32::try_from(missed.len()).unwrap_or(u32::MAX),
        )
        .replace("{count}", &missed.len().to_string()),
    };
    (title, text)
}

impl HearingTest {
    pub(crate) fn new(client: &Weak<Client>, audio: &Weak<Audio>) -> Rc<Self> {
        Rc::new_cyclic(|this| HearingTest {
            client: client.clone(),
            audio: audio.clone(),
            headphone: RefCell::default(),
            run: RefCell::default(),
            this: this.clone(),
        })
    }

    /// Take the headphone correction of `state`'s output in use.
    pub(crate) fn sync(&self, state: &bigsound_core::state::State) {
        let playing = state.headphone.clone().filter(|headphone| !headphone.off);
        self.headphone.replace(playing);
    }

    /// Open the whole test over `parent`.
    pub(crate) fn begin(&self, parent: &impl IsA<gtk::Widget>) {
        self.open(parent, Purpose::Whole);
    }

    /// Retake `ear`'s `band` of `kept` over `parent`, at the test's volume.
    pub(crate) fn again(
        &self,
        parent: &impl IsA<gtk::Widget>,
        ear: usize,
        band: usize,
        kept: &Hearing,
    ) {
        let kept = Box::new(kept.clone());
        self.open(parent, Purpose::Again { ear, band, kept });
    }

    fn open(&self, parent: &impl IsA<gtk::Widget>, purpose: Purpose) {
        if self.run.borrow().is_some() {
            return;
        }
        let Some(audio) = self.audio.upgrade() else {
            return;
        };
        let weak = self.this.clone();
        let follower: Rc<GraphFollower> = Rc::new(move |graph| {
            if let Some(test) = weak.upgrade() {
                test.follow(graph);
            }
        });
        audio.follow(&follower);
        let (pages, content) = pages();
        let title = match &purpose {
            Purpose::Whole => tr("Hearing test"),
            Purpose::Again { band, .. } => {
                tr("Testing again: {sound}").replace("{sound}", &band_name(*band))
            }
        };
        let dialog = Dialog::builder(Some(parent))
            .title(title)
            .content_width(460)
            .child(&content)
            .build();
        // Closing goes to the pause, where stopping is a choice.
        dialog.dialog().set_can_close(false);
        let run = Rc::new(Run {
            dialog,
            pages,
            purpose,
            stage: Cell::new(Stage::Prepare),
            seen: RefCell::default(),
            locked: Cell::new(None),
            before: Cell::new(None),
            unmuted: Cell::new(false),
            following: Cell::new(false),
            session: RefCell::new(Session::new(0)),
            ascent: RefCell::new(Ascent::new(REFERENCE_DB)),
            step: Cell::new(0),
            pressed: Cell::new(false),
            tone_seen: Cell::new(false),
            lost: Cell::new(0),
            reference_ear: Cell::new(0),
            minutes: Cell::new(usize::MAX),
            found: RefCell::default(),
            over: Cell::new(false),
            paused_from: RefCell::new(None),
            _follower: follower,
        });
        self.run.replace(Some(run.clone()));
        self.connect(&run);
        run.dialog.present();
        if matches!(run.purpose, Purpose::Again { .. }) {
            self.start_again(&run);
        } else {
            self.show_page(&run, "prepare", Stage::Prepare);
        }
    }

    /// The running dialog, for a callback.
    fn running(&self) -> Option<Rc<Run>> {
        self.run.borrow().clone()
    }

    /// Run `action` on the running dialog when `button` is clicked.
    fn on_click(&self, button: &gtk::Button, action: fn(&HearingTest, &Rc<Run>)) {
        let weak = self.this.clone();
        button.connect_clicked(move |_| {
            if let Some(test) = weak.upgrade()
                && let Some(run) = test.running()
            {
                action(&test, &run);
            }
        });
    }

    fn connect(&self, run: &Rc<Run>) {
        let pages = &run.pages;
        self.on_click(&pages.cancel, |test, run| test.stop(run, None));
        self.on_click(&pages.pause, |test, run| {
            test.pause(run, &tr("Your answers are kept. Go on when you like."))
        });
        self.on_click(&pages.prepare_go, |test, run| test.set_volume(run));
        self.on_click(&pages.volume_go, |test, run| test.start(run));
        self.on_click(&pages.heard, |test, run| test.press(run));
        self.on_click(&pages.paused_go, |test, run| test.resume(run));
        self.on_click(&pages.paused_stop, |test, run| test.ask_stop(run));
        self.on_click(&pages.other_go, |test, run| test.start_tone(run));
        self.on_click(&pages.silent_go, |test, run| {
            let ear = run.session.borrow().tone().map_or(1, |(ear, _)| ear);
            run.session.borrow_mut().accept_silence(ear);
            test.start_tone(run);
        });
        self.on_click(&pages.silent_retry, |test, run| {
            let ear = run.session.borrow().tone().map_or(1, |(ear, _)| ear);
            let ear = if run.session.borrow().tone().is_some() {
                ear
            } else {
                1
            };
            run.session.borrow_mut().retry_ear(ear);
            test.start_tone(run);
        });
        self.on_click(&pages.end_discard, |test, run| test.stop(run, None));
        self.on_click(&pages.end_use, |test, run| test.keep(run));
        let weak = self.this.clone();
        pages.volume.connect_value_changed(move |scale| {
            let Some(test) = weak.upgrade() else {
                return;
            };
            let Some(run) = test.running() else {
                return;
            };
            run.pages
                .volume_value
                .set_text(&format!("{:.0}%", scale.value()));
            let node = run.seen.borrow().as_ref().map(|seen| seen.node);
            if run.stage.get() == Stage::Volume
                && !run.following.get()
                && let (Some(audio), Some(node)) = (test.audio.upgrade(), node)
            {
                audio.send(AudioCommand::SetVolume {
                    node,
                    percent: scale.value(),
                });
                // Turning a muted volume means to hear it.
                if run.pages.volume_muted.is_visible() {
                    audio.send(AudioCommand::SetMuted { node, muted: false });
                    run.unmuted.set(true);
                }
            }
        });
        // Space answers like Heard while a beep may be answered.
        let keys = gtk::EventControllerKey::new();
        let weak = self.this.clone();
        keys.connect_key_pressed(move |_, key, _, _| {
            let Some(test) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let Some(run) = test.running() else {
                return glib::Propagation::Proceed;
            };
            let answering = matches!(run.stage.get(), Stage::Listening | Stage::Silent);
            if key == gtk::gdk::Key::space && answering {
                test.press(&run);
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        run.dialog.add_controller(keys);
        let weak = self.this.clone();
        run.dialog.dialog().connect_close_attempt(move |_| {
            if let Some(test) = weak.upgrade()
                && let Some(run) = test.running()
            {
                match run.stage.get() {
                    Stage::Listening | Stage::Silent => {
                        test.pause(&run, &tr("Your answers are kept. Go on when you like."));
                    }
                    Stage::Paused => {}
                    // A page between tones, or the end: answers would go.
                    Stage::Waiting => test.ask_stop(&run),
                    Stage::Prepare | Stage::Volume => test.stop(&run, None),
                }
            }
        });
        let weak = self.this.clone();
        run.dialog.connect_closed(move |_| {
            if let Some(test) = weak.upgrade() {
                test.closed();
            }
        });
    }

    fn show_page(&self, run: &Rc<Run>, name: &str, stage: Stage) {
        run.stage.set(stage);
        let changed = run.pages.stack.visible_child_name().as_deref() != Some(name);
        run.pages.stack.set_visible_child_name(name);
        // Cancel while nothing is lost yet; Pause once answers are.
        let measuring = matches!(name, "test" | "other" | "silent");
        run.pages.cancel.set_visible(!measuring && name != "paused");
        run.pages.pause.set_visible(measuring);
        if name == "test" {
            run.pages.heard.grab_focus();
        } else if name == "prepare" {
            // The page the dialog opens on, of which it says nothing itself.
            run.pages.prepare_go.grab_focus();
            if let Some(page) = run.pages.stack.visible_child() {
                say_from_focus(&page, &page_text(&page));
            }
        } else if changed && let Some(page) = run.pages.stack.visible_child() {
            say_from_focus(&page, &page_text(&page));
        }
    }

    /// The step number a scheduled step must still carry to run.
    fn next_step(run: &Run) -> u64 {
        let step = run.step.get() + 1;
        run.step.set(step);
        step
    }

    /// Run `action` after `delay`, unless another step was scheduled or the
    /// test ended meanwhile.
    fn later(&self, run: &Rc<Run>, delay: Duration, action: fn(&HearingTest, &Rc<Run>)) {
        let step = Self::next_step(run);
        let weak = self.this.clone();
        // Steps count from each run's start: the run itself must match too.
        let scheduled = Rc::downgrade(run);
        glib::timeout_add_local_once(delay, move || {
            if let Some(test) = weak.upgrade()
                && let Some(run) = test.running()
                && scheduled
                    .upgrade()
                    .is_some_and(|scheduled| Rc::ptr_eq(&scheduled, &run))
                && run.step.get() == step
                && !run.over.get()
            {
                action(&test, &run);
            }
        });
    }

    /// Prepare done: the output plays through the neutral chain, and the
    /// reference beep alternates ears while the person sets the volume.
    fn set_volume(&self, run: &Rc<Run>) {
        let Some(audio) = self.audio.upgrade() else {
            return;
        };
        let graph = audio.graph();
        let Some((seen, percent)) = graph.as_ref().and_then(|graph| {
            let node = graph.default_sink()?;
            Some((Seen::of(graph, node)?, graph.volume_of(node.id)?.percent()))
        }) else {
            return self.stop(
                run,
                Some(&tr(
                    "The test needs an output with a left and a right channel.",
                )),
            );
        };
        if let Some(client) = self.client.upgrade()
            && let Err(error) = client.hearing_test_chain(true)
        {
            let detail = crate::cause(&crate::client::Failure::from(error));
            return self.stop(run, Some(&detail));
        }
        run.before.set(Some(percent));
        run.seen.replace(Some(seen));
        self.show_page(run, "volume", Stage::Volume);
        self.follow(graph.as_ref());
        self.reference(run);
    }

    /// The volume page shows the output's `volume`, whoever set it, and
    /// takes one over the test's range down to it.
    fn show_volume(&self, run: &Run, node: GlobalId, volume: &Volume, muted: Option<String>) {
        let page = &run.pages;
        let newly_muted = muted.is_some() && !page.volume_muted.is_visible();
        page.volume_muted.set_visible(muted.is_some());
        if let Some(muted) = muted {
            page.volume_muted.set_text(&muted);
            if newly_muted {
                say_from_focus(&page.volume_muted, &muted);
            }
        }
        if crate::mixer::held(&page.volume) {
            return;
        }
        let percent = volume.percent();
        let allowed = percent.clamp(VOLUME_PERCENT.0, VOLUME_PERCENT.1);
        run.following.set(true);
        page.volume.set_value(allowed);
        run.following.set(false);
        page.volume_value.set_text(&format!("{allowed:.0}%"));
        // A card may give back a volume a hair off the one it took.
        if percent - allowed >= 0.5
            && let Some(audio) = self.audio.upgrade()
        {
            audio.send(AudioCommand::SetVolume {
                node,
                percent: allowed,
            });
        }
    }

    /// One reference beep, then the next after a while, while the volume
    /// page shows.
    fn reference(&self, run: &Rc<Run>) {
        if run.stage.get() != Stage::Volume {
            return;
        }
        let ear = run.reference_ear.get();
        run.reference_ear.set(1 - ear);
        self.beep(run, ear, 2, REFERENCE_DB);
        self.later(run, REFERENCE_EVERY, |test, run| test.reference(run));
    }

    /// Play the beep of `ear`'s `band` at `level_db`.
    fn beep(&self, run: &Run, ear: usize, band: usize, level_db: f64) {
        let Some(seen) = run.seen.borrow().clone() else {
            return;
        };
        if let Some(audio) = self.audio.upgrade() {
            audio.send(AudioCommand::HearingTone {
                device: seen.node,
                position: seen.ears[ear],
                pitch_hz: ascent::pitch(band),
                level_db: level_db as f32,
            });
        }
    }

    /// The volume is set: it is locked, and the first tone starts.
    fn start(&self, run: &Rc<Run>) {
        run.locked.set(Some(run.pages.volume.value()));
        run.session.replace(Session::new(0));
        run.minutes.set(usize::MAX);
        self.start_tone(run);
    }

    /// A retaken tone: the output goes to the test's volume and through the
    /// neutral chain, and the tone starts.
    fn start_again(&self, run: &Rc<Run>) {
        let Purpose::Again { ear, band, kept } = &run.purpose else {
            return;
        };
        let Some(audio) = self.audio.upgrade() else {
            return;
        };
        let graph = audio.graph();
        let Some((seen, percent)) = graph.as_ref().and_then(|graph| {
            let node = graph.default_sink()?;
            Some((Seen::of(graph, node)?, graph.volume_of(node.id)?.percent()))
        }) else {
            return self.stop(
                run,
                Some(&tr(
                    "The test needs an output with a left and a right channel.",
                )),
            );
        };
        if let Some(client) = self.client.upgrade()
            && let Err(error) = client.hearing_test_chain(true)
        {
            let detail = crate::cause(&crate::client::Failure::from(error));
            return self.stop(run, Some(&detail));
        }
        let locked = retake_volume(kept.taken.volume, percent);
        run.before.set(Some(percent));
        run.locked.set(Some(locked));
        audio.send(AudioCommand::SetVolume {
            node: seen.node,
            percent: locked,
        });
        run.seen.replace(Some(seen));
        let start = kept.results[*ear]
            .iter()
            .filter_map(|answer| match answer {
                Answer::Heard(db) => Some(*db),
                _ => None,
            })
            .fold(f64::NAN, f64::min);
        let start = if start.is_nan() { -80.0 } else { start - 15.0 };
        run.ascent.replace(Ascent::new(start));
        run.pages.progress.set_visible(false);
        run.pages.left.set_text(
            &tr("The test uses the volume of {volume}. When you leave, the volume goes back to what it was.")
                .replace("{volume}", &format!("{locked:.0}%")),
        );
        self.show_tone(run, *ear, &band_name(*band));
        self.show_page(run, "test", Stage::Listening);
        // A retaken tone has nothing to lose yet: Cancel stays.
        run.pages.cancel.set_visible(true);
        self.present(run);
    }

    /// The ear's picture and name, and the line under them.
    fn show_tone(&self, run: &Run, ear: usize, under: &str) {
        run.pages.ear_drawn.set(ear);
        run.pages.figure.queue_draw();
        run.pages.ear.set_text(&ear_name(ear));
        run.pages.count.set_text(under);
        run.pages.say.set_text(&tr(
            "The beeps start faint and get stronger. Press Heard as soon as you hear the beep.",
        ));
    }

    /// The session's next tone.
    fn start_tone(&self, run: &Rc<Run>) {
        let (tone, start, count, progress) = {
            let session = run.session.borrow();
            (
                session.tone(),
                session.start(),
                session.count(),
                session.progress(),
            )
        };
        let Some((ear, _)) = tone else {
            return self.end(run);
        };
        run.ascent.replace(Ascent::new(start));
        run.pages.progress.set_fraction(progress);
        let left_tones = ((1.0 - progress) * 13.0).round() as usize;
        let minutes = (left_tones * TONE_SECONDS)
            .div_ceil(60)
            .min(run.minutes.get());
        run.minutes.set(minutes);
        run.pages.left.set_text(&if left_tones * TONE_SECONDS < 60 {
            tr("Almost done")
        } else {
            gettextrs::ngettext(
                "About {count} minute left",
                "About {count} minutes left",
                minutes as u32,
            )
            .replace("{count}", &minutes.to_string())
        });
        let under = if count.0 == 7 && count.1 >= 7 {
            tr("One more sound on this side, to check")
        } else {
            tr("Sound {number} of {count}")
                .replace("{number}", &count.0.to_string())
                .replace("{count}", &count.1.to_string())
        };
        self.show_tone(run, ear, &under);
        self.show_page(run, "test", Stage::Listening);
        self.present(run);
    }

    /// The ascent's next beep: the person may answer from its start to the
    /// end of the reaction time.
    fn present(&self, run: &Rc<Run>) {
        let (ear, band) = match &run.purpose {
            Purpose::Whole => match run.session.borrow().tone() {
                Some(tone) => tone,
                None => return,
            },
            Purpose::Again { ear, band, .. } => (*ear, *band),
        };
        run.pressed.set(false);
        run.tone_seen.set(false);
        run.stage.set(Stage::Listening);
        self.beep(run, ear, band, run.ascent.borrow().level());
        self.later(run, BEEP + REACTION, |test, run| test.answered(run));
    }

    /// The beep's window closed: the ascent takes the answer. One that did not
    /// play is no answer and plays again.
    fn answered(&self, run: &Rc<Run>) {
        if run.tone_seen.get() {
            run.lost.set(0);
        } else {
            run.lost.update(|lost| lost + 1);
            if run.lost.get() < LOST_BEEPS {
                return self.present_after_silence(run);
            }
            return self.stop(
                run,
                Some(&tr("The beep did not play. Check that the output is still connected, then try again.")),
            );
        }
        let answer = run.ascent.borrow_mut().presented(run.pressed.get());
        match answer {
            None => {
                if run.ascent.borrow().confirming() {
                    run.pages.say.set_text(&tr("Right. Once more, to confirm."));
                }
                self.present_after_silence(run);
            }
            Some(answer) => self.found(run, answer),
        }
    }

    /// The next beep, after a silence of no foreseeable length.
    fn present_after_silence(&self, run: &Rc<Run>) {
        run.stage.set(Stage::Silent);
        let silence = glib::random_int_range(SILENCE_MS.0, SILENCE_MS.1);
        let silence = Duration::from_millis(u64::try_from(silence).unwrap_or(500));
        self.later(run, silence, |test, run| test.present(run));
    }

    /// Heard, or Space.
    fn press(&self, run: &Rc<Run>) {
        match run.stage.get() {
            Stage::Listening => run.pressed.set(true),
            Stage::Silent => {
                // Too early: the ascent starts again.
                run.ascent.borrow_mut().restart();
                let early = tr("Wait to hear the beep before pressing Heard.");
                run.pages.say.set_text(&early);
                say_from_focus(&run.pages.say, &early);
            }
            _ => {}
        }
    }

    /// The tone is found.
    fn found(&self, run: &Rc<Run>, answer: Answer) {
        if let Purpose::Again { ear, band, kept } = &run.purpose {
            let mut found = Hearing::clone(kept);
            found.results[*ear][*band] = answer;
            found.offset_db[*ear][*band] = 0.0;
            return self.again_found(run, kept, found);
        }
        let after = run.session.borrow_mut().record(answer);
        match after {
            After::Next => self.start_tone(run),
            After::OtherEar => self.show_page(run, "other", Stage::Waiting),
            After::NothingHeard { ear } => {
                run.pages.silent_ear.set_text(&ear_name(ear));
                self.show_page(run, "silent", Stage::Waiting);
            }
            After::TooLoud => {
                run.pages
                    .volume_note
                    .set_text(&tr("The volume is high for the test. Lower it a little."));
                self.show_page(run, "volume", Stage::Volume);
                self.reference(run);
            }
            After::Done => self.end(run),
        }
    }

    /// Every tone is found: what the adjustment will do, and the choice.
    fn end(&self, run: &Rc<Run>) {
        let Some(results) = run.session.borrow().results() else {
            return;
        };
        let headphone = self.headphone.borrow().clone();
        let taken = Taken {
            correction: headphone.as_ref().map(|headphone| headphone.name.clone()),
            volume: run.locked.get(),
            date: glib::DateTime::now_local()
                .and_then(|now| now.format("%Y-%m-%d"))
                .ok()
                .map(|date| date.to_string()),
        };
        let hearing = Hearing::tested(results, taken);
        let (title, text) = summary(&hearing, headphone.as_ref());
        run.found.replace(Some(hearing));
        run.dialog.dialog().set_title(&tr("Test done"));
        run.pages.end_title.set_text(&title);
        run.pages.end_text.set_text(&text);
        run.pages.end_text.set_visible(!text.is_empty());
        self.show_page(run, "end", Stage::Waiting);
        run.pages.end_use.grab_focus();
    }

    /// A retaken tone is found: the test before and now, and the choice.
    fn again_found(&self, run: &Rc<Run>, kept: &Hearing, found: Hearing) {
        let Purpose::Again { ear, band, .. } = &run.purpose else {
            return;
        };
        let headphone = self.headphone.borrow().clone();
        let headphone = headphone.as_ref();
        let db = crate::ear_graph::gain_text;
        let before = kept.test_gains(headphone)[*ear][*band];
        let changed = kept.gains(headphone)[*ear][*band];
        let now = found.test_gains(headphone)[*ear][*band];
        let hand = kept.offset_db[*ear][*band] != 0.0;
        let title = if hand {
            tr("In the earlier test: {before} (you changed it to {changed}). In this test: {now}.")
                .replace("{changed}", &db(changed))
        } else {
            tr("In the earlier test: {before}. In this test: {now}.")
        }
        .replace("{before}", &db(before))
        .replace("{now}", &db(now));
        run.found.replace(Some(found));
        run.pages.end_title.set_text(&title);
        run.pages
            .end_text
            .set_text(&tr("If you use this one, your change at this point goes."));
        run.pages.end_text.set_visible(hand);
        run.pages.end_note.set_visible(false);
        run.pages.end_discard.set_label(&tr("Keep as it was"));
        run.pages.end_use.set_label(&tr("Use this one"));
        self.show_page(run, "end", Stage::Waiting);
        run.pages.end_use.grab_focus();
    }

    /// Pause: the beeps stop and `why` says so.
    fn pause(&self, run: &Rc<Run>, why: &str) {
        Self::next_step(run);
        let from = run.pages.stack.visible_child_name();
        let waiting = from
            .as_deref()
            .filter(|page| matches!(*page, "other" | "silent"));
        run.paused_from.replace(waiting.map(str::to_owned));
        run.pages.paused_note.set_text(why);
        self.show_page(run, "paused", Stage::Paused);
        run.pages.paused_go.grab_focus();
    }

    /// Continue: back to the waiting page the pause came from, else the
    /// tone's ascent starts again.
    fn resume(&self, run: &Rc<Run>) {
        if let Some(page) = run.paused_from.take() {
            self.show_page(run, &page, Stage::Waiting);
            return;
        }
        run.ascent.borrow_mut().restart();
        self.show_page(run, "test", Stage::Listening);
        if matches!(run.purpose, Purpose::Again { .. }) {
            run.pages.cancel.set_visible(true);
        }
        self.present(run);
    }

    /// "Stop the test?": the answers would go.
    fn ask_stop(&self, run: &Rc<Run>) {
        let alert = big_gtk_kit::alert::Alert::new(
            Some(run.dialog.dialog()),
            Some(&tr("Stop the test?")),
            Some(&tr("The answers of this test will be discarded.")),
        );
        alert.add_response("continue", &tr("Continue the test"));
        alert.add_response("stop", &tr("Discard the test"));
        alert.set_response_appearance("stop", adw::ResponseAppearance::Destructive);
        alert.set_default_response(Some("continue"));
        alert.set_close_response("continue");
        let weak = self.this.clone();
        alert.choose(move |response| {
            if let Some(test) = weak.upgrade()
                && let Some(run) = test.running()
                && response == "stop"
            {
                test.stop(&run, None);
            }
        });
    }

    /// End the test without keeping anything; `why` says what stopped it.
    fn stop(&self, run: &Rc<Run>, why: Option<&str>) {
        if run.over.replace(true) {
            return;
        }
        Self::next_step(run);
        self.restore(run);
        run.dialog.dialog().set_can_close(true);
        run.dialog.force_close();
        if let (Some(why), Some(client)) = (why, self.client.upgrade()) {
            crate::show_error(&client.ui().window, &tr("The hearing test stopped"), why);
        }
    }

    /// The person keeps what the test found.
    fn keep(&self, run: &Rc<Run>) {
        let Some(hearing) = run.found.borrow().clone() else {
            return;
        };
        if run.over.replace(true) {
            return;
        }
        Self::next_step(run);
        self.put_volume_back(run);
        run.dialog.dialog().set_can_close(true);
        run.dialog.force_close();
        let Some(client) = self.client.upgrade() else {
            return;
        };
        let tested = client.hearing_run();
        glib::spawn_future_local(async move {
            // The write publishes the output's entry from the files, the new
            // correction in it, which ends the neutral chain; a refused one
            // leaves it, so the files' entry plays again.
            let command = Command::Correct(
                client.hearing_tested(),
                Correction::Hearing(Some(Box::new(hearing))),
            );
            let done = client.call(vec![command]).await;
            let restored = match &done {
                Ok(()) => {
                    client.hearing_test_corrected(tested);
                    Ok(())
                }
                Err(_) if client.hearing_run() == tested => client.hearing_test_chain(false),
                Err(_) => Ok(()),
            };
            let window = client.ui().window.clone();
            match done {
                Ok(()) => crate::announce(&window, &tr("Adjusted to your hearing")),
                Err(error) => {
                    if let Err(refused) = restored {
                        put_back_refused(&window, refused);
                    }
                    crate::show_error(
                        &window,
                        &tr("Could not apply the change"),
                        &crate::cause(&error),
                    );
                }
            }
        });
    }

    /// Play the output as its files hold it again, at the volume it had.
    fn restore(&self, run: &Run) {
        if run.seen.borrow().is_none() {
            return;
        }
        self.put_volume_back(run);
        if let Some(client) = self.client.upgrade()
            && let Err(error) = client.hearing_test_chain(false)
        {
            put_back_refused(&client.ui().window, error);
        }
    }

    /// The test put its volume on: the output's comes back, and the mute the
    /// test took off, unless another socket of it plays, whose volume is its
    /// own.
    fn put_volume_back(&self, run: &Run) {
        let (Some(percent), Some(seen), Some(audio)) = (
            run.before.get(),
            run.seen.borrow().clone(),
            self.audio.upgrade(),
        ) else {
            return;
        };
        let same = audio.graph().as_ref().is_some_and(|graph| {
            graph
                .node(seen.node)
                .and_then(|node| Seen::of(graph, node))
                .as_ref()
                == Some(&seen)
        });
        if same {
            if run.unmuted.get() {
                audio.send(AudioCommand::SetMuted {
                    node: seen.node,
                    muted: true,
                });
            }
            audio.send(AudioCommand::SetVolume {
                node: seen.node,
                percent,
            });
        }
    }

    /// The dialog closed.
    fn closed(&self) {
        let Some(run) = self.run.take() else {
            return;
        };
        if !run.over.replace(true) {
            self.restore(&run);
        }
    }

    /// A reading of the graph while the dialog shows: a beep seen, a volume
    /// changed put back, an output changed ending the test.
    fn follow(&self, graph: Option<&Graph>) {
        let Some(run) = self.running() else {
            return;
        };
        let Some(seen) = run.seen.borrow().clone() else {
            return;
        };
        let node = graph.and_then(|graph| graph.default_sink().map(|node| (graph, node)));
        let still = node.and_then(|(graph, node)| Seen::of(graph, node));
        if still.as_ref() != Some(&seen) {
            return self.stop(
                &run,
                Some(&tr("The output or its socket changed, so the levels found no longer compare. Start again with them as they are.")),
            );
        }
        let Some((graph, node)) = node else {
            return;
        };
        if tone_on(graph, node) {
            run.tone_seen.set(true);
        }
        let Some(volume) = graph.volume_of(node.id) else {
            return;
        };
        let muted = volume.muted.then(|| {
            tr("No sound: {device} is muted").replace("{device}", &naming(graph, node).name)
        });
        if run.stage.get() == Stage::Volume {
            return self.show_volume(&run, node.id, volume, muted);
        }
        let listening = matches!(run.stage.get(), Stage::Listening | Stage::Silent);
        // A mute is the person's: the test waits for them to lift it.
        if let Some(why) = muted {
            if listening {
                self.pause(&run, &why);
            }
            return;
        }
        let percent = volume.percent();
        let measuring = listening || matches!(run.stage.get(), Stage::Paused | Stage::Waiting);
        if let Some(locked) = run.locked.get()
            && measuring
            && (percent - locked).abs() >= 1.0
        {
            if let Some(audio) = self.audio.upgrade() {
                audio.send(AudioCommand::SetVolume {
                    node: seen.node,
                    percent: locked,
                });
            }
            // No beep plays on a paused or waiting page: the volume goes back
            // and the page stays, as a pause would leave it.
            if listening {
                let why = tr("The volume changed. It is back to the test's volume ({volume}).")
                    .replace("{volume}", &format!("{locked:.0}%"));
                self.pause(&run, &why);
            }
        }
    }
}

/// Say `text` to a screen reader from the widget with the focus in
/// `widget`'s window, the only one Orca speaks from.
fn say_from_focus(widget: &impl IsA<gtk::Widget>, text: &str) {
    if let Some(focus) = widget.root().and_then(|root| root.focus()) {
        crate::announce(&focus, text);
    }
}

/// The words a page shows, in reading order, for a screen reader.
fn page_text(page: &gtk::Widget) -> String {
    let mut words = Vec::new();
    let mut stack = vec![page.clone()];
    while let Some(widget) = stack.pop() {
        if !widget.is_visible() {
            continue;
        }
        if let Some(label) = widget.downcast_ref::<gtk::Label>() {
            if !label.text().is_empty() {
                words.push(label.text().to_string());
            }
            continue;
        }
        if widget.is::<gtk::Button>() {
            continue;
        }
        let mut child = widget.last_child();
        while let Some(each) = child {
            child = each.prev_sibling();
            stack.push(each);
        }
    }
    words.join(" ")
}

/// Say over `widget` that the output tested could not be put back, for
/// `error`: it may keep the test's neutral chain.
fn put_back_refused(widget: &impl IsA<gtk::Widget>, error: bigsound_core::Error) {
    crate::show_error(
        widget,
        &tr("Could not put the output back after the hearing test"),
        &crate::cause(&error.into()),
    );
}

/// The volume a retaken tone plays at, in percent: the one its test was
/// taken at, else the output's now, within the test's range either way.
fn retake_volume(taken: Option<f64>, now: f64) -> f64 {
    taken
        .filter(|percent| percent.is_finite())
        .unwrap_or(now)
        .clamp(VOLUME_PERCENT.0, VOLUME_PERCENT.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Guards: safety: a retaken tone never plays louder than the test's
    /// volume page allows, whatever the file or the output says.
    #[test]
    fn retake_volume_within_range() {
        for (taken, now, played) in [
            (Some(40.0), 90.0, 40.0),
            (None, 70.0, 70.0),
            (Some(150.0), 30.0, 100.0),
            (None, 150.0, 100.0),
            (Some(f64::NAN), 50.0, 50.0),
            (Some(-5.0), 50.0, 0.0),
        ] {
            assert_eq!(retake_volume(taken, now), played, "{taken:?} {now}");
        }
    }
}
