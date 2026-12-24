//! Adjust volume: the dialog in which the microphone app's calibration
//! pass sets one microphone's volume while the person speaks, its bar
//! filling with the speech the pass hears. Once the volume is set, the pass
//! goes on to learn the timbre of the voice, which the person may end at
//! once. It runs `calibrate quick` of the
//! app's command line for that microphone; Cancel, or closing the dialog,
//! sends it SIGTERM, on which the pass puts back the volume it found. A
//! window that goes while it runs leaves the pass to end by itself, which
//! saves what it heard or puts the volume back.
use crate::client::{Client, refresh};
use crate::layout::centered;
use crate::tr;
use big_gtk_kit::dialog::{Dialog, WeakDialog};
use bigsound_core::microphone_leveling::{VOICE_CURVES, learned_voice_dir};
use gtk::prelude::*;
use gtk::{gio, glib};
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

/// The pages, by name.
const PREPARE: &str = "prepare";
const LISTENING: &str = "listening";
const ADJUSTED: &str = "adjusted";
const FAILED: &str = "failed";
/// The share of the bar that setting the volume fills; learning the timbre
/// fills the rest.
const VOLUME_SHARE: f64 = 0.25;

/// What the dialog shows and the pass it runs.
struct Calibration {
    dialog: WeakDialog,
    pages: gtk::Stack,
    start: gtk::Button,
    /// What the pass's meter hears, once it says.
    metered: gtk::Label,
    hearing: gtk::Label,
    progress: gtk::ProgressBar,
    cancel: gtk::Button,
    done: gtk::Button,
    /// Whether the timbre of the voice was saved, and where.
    timbre: gtk::Label,
    cause: gtk::Label,
    try_again: gtk::Button,
    /// The microphone's `node.name`.
    microphone: String,
    client: Weak<Client>,
    /// The pass running, with the task that waits for it.
    pass: RefCell<Option<(glib::JoinHandle<()>, gio::Subprocess)>>,
    cancelling: Cell<bool>,
    /// The volume is set and stays; the pass learns the timbre of the voice.
    learning: Cell<bool>,
}

/// The file that keeps the timbre of the voice, as the person reads it.
fn timbre_file() -> String {
    learned_voice_dir().map_or_else(String::new, |dir| {
        let file = dir.join(VOICE_CURVES);
        crate::report::doctor::shortened(&file.to_string_lossy(), &glib::home_dir())
    })
}

/// What the automatic volume keeps of the voice, and where.
pub(crate) fn timbre_notice() -> String {
    tr("Learns the timbre of your voice and saves it in {file}. It is not sent anywhere.")
        .replace("{file}", &timbre_file())
}

/// A vertical page of `spacing`, its children centered.
fn page(spacing: i32) -> gtk::Box {
    gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(spacing)
        .margin_top(12)
        .margin_bottom(18)
        .margin_start(18)
        .margin_end(18)
        .build()
}

/// An icon `name` of 64 pixels, `class` its color.
pub(crate) fn big_icon(name: &str, class: &str) -> gtk::Image {
    gtk::Image::builder()
        .icon_name(name)
        .pixel_size(64)
        .css_classes([class])
        .accessible_role(gtk::AccessibleRole::Presentation)
        .build()
}

/// A tip the person keeps in view.
fn tip(title: &str) -> gtk::Label {
    centered(title, &["dim-label", "caption-heading"])
}

/// Before the pass: what it does, the microphone, and Start.
fn prepare_page(device: &str) -> (gtk::Box, gtk::Button) {
    let body = page(14);
    // Centered, as the pages after it.
    body.append(&centered(
        &tr("Adjust the volume for your voice"),
        &["title-1"],
    ));
    body.append(&centered(&tr("Talk normally, and keep talking until the bar fills. The program will set the volume for this microphone."), &["dim-label"]));
    let microphone = adw::ActionRow::builder()
        .title(device)
        .use_markup(false)
        .activatable(false)
        .focusable(false)
        .build();
    microphone.add_prefix(&gtk::Image::from_icon_name(
        "audio-input-microphone-symbolic",
    ));
    let group = adw::PreferencesGroup::builder()
        .title(tr("Microphone"))
        .build();
    group.add(&microphone);
    body.append(&group);
    body.append(&tip(&tr(
        "Speak at the volume and distance you normally use in calls and recordings.",
    )));
    let kept = centered(
        &tr("BigSound also learns the timbre of your voice, to recognize you when the microphone's own volume is turned down. It saves only a summary of the tones of your voice, never a recording or what you say, in {file}. It stays on this computer and is not sent anywhere. To forget it, delete the file.")
            .replace("{file}", &timbre_file()),
        &["caption"],
    );
    kept.set_selectable(true);
    body.append(&kept);
    let start = gtk::Button::builder()
        .label(tr("Start"))
        .css_classes(["pill", "suggested-action"])
        .build();
    body.append(&start);
    (body, start)
}

/// While the pass listens: what its meter hears, the speech it heard so far
/// and Cancel.
fn listening_page() -> (
    gtk::Box,
    gtk::Label,
    gtk::Label,
    gtk::ProgressBar,
    gtk::Button,
) {
    let body = page(12);
    body.append(&centered(&tr("Keep talking"), &["title-1"]));
    let metered = centered("", &["dim-label"]);
    body.append(&metered);
    body.append(&big_icon("audio-input-microphone-symbolic", "accent"));
    let hearing = centered(&tr("Waiting for your voice"), &["heading"]);
    body.append(&hearing);
    let progress = gtk::ProgressBar::new();
    progress.update_property(&[gtk::accessible::Property::Label(&tr("Adjust volume"))]);
    body.append(&progress);
    body.append(&tip(&tr(
        "Speak at the volume and distance you normally use.",
    )));
    let cancel = gtk::Button::builder()
        .label(tr("Cancel"))
        .halign(gtk::Align::Center)
        .css_classes(["pill"])
        .build();
    body.append(&cancel);
    (body, metered, hearing, progress, cancel)
}

/// After a pass that set the volume: what became of the timbre, Done and
/// Adjust again.
fn adjusted_page() -> (gtk::Box, gtk::Label, gtk::Button, gtk::Button) {
    let body = page(14);
    body.append(&big_icon("object-select-symbolic", "success"));
    body.append(&centered(&tr("Your microphone is adjusted"), &["title-1"]));
    body.append(&centered(
        &tr("The volume was set for your voice and this microphone."),
        &["dim-label"],
    ));
    let timbre = centered("", &["caption"]);
    timbre.set_selectable(true);
    body.append(&timbre);
    let done = gtk::Button::builder()
        .label(tr("Done"))
        .css_classes(["pill", "suggested-action"])
        .build();
    let again = gtk::Button::builder()
        .label(tr("Adjust again"))
        .css_classes(["pill"])
        .build();
    let buttons = gtk::Box::builder()
        .spacing(12)
        .halign(gtk::Align::Center)
        .homogeneous(true)
        .build();
    buttons.append(&done);
    buttons.append(&again);
    body.append(&buttons);
    (body, timbre, done, again)
}

/// After a pass that did not: why, and Try again.
fn failed_page() -> (gtk::Box, gtk::Label, gtk::Button) {
    let body = page(12);
    body.append(&big_icon("dialog-warning-symbolic", "warning"));
    body.append(&centered(
        &tr("I could not adjust the microphone"),
        &["title-1"],
    ));
    let cause = centered("", &[]);
    cause.set_selectable(true);
    body.append(&cause);
    body.append(&centered(
        &tr("Check that the right microphone is selected and try again while speaking normally."),
        &["caption", "dim-label"],
    ));
    let again = gtk::Button::builder()
        .label(tr("Try again"))
        .halign(gtk::Align::Center)
        .css_classes(["pill", "suggested-action"])
        .build();
    body.append(&again);
    (body, cause, again)
}

/// How a pass ends its error where somebody else moved the volume meanwhile.
const LEFT_AS_SET: &str =
    "; initial volume NOT restored: last applied volume is unknown; preserving external ownership";

/// What a pass that exited `succeeded`, having printed `stdout` and
/// `stderr`, did: `Ok` when it set the volume, holding whether it saved the
/// timbre of the voice, else why not, in the command line's words.
fn outcome(succeeded: bool, stdout: &str, stderr: &str) -> Result<bool, String> {
    // Its log, when one is asked for, goes to stderr before the error line.
    let said = stderr
        .lines()
        .rev()
        .find_map(|line| line.strip_prefix("error: "))
        .unwrap_or(stderr)
        .trim();
    // A pass that changed the volume puts it back before it says why it
    // stopped, or leaves the one somebody else set; one that could not leaves
    // the whole line to the log.
    let said = said
        .trim_suffix("; initial volume restored and verified")
        .trim_suffix(LEFT_AS_SET);
    let printed: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap_or_default();
    if !succeeded && printed["heard_speech"] == false {
        return Err(tr("No voice was heard while it listened"));
    }
    if !succeeded {
        // The causes biglinux-microphone's calibration words; its other
        // words go to the log.
        return Err(match said {
            "" => tr("The microphone app stopped without saying why"),
            "no speech was heard; nothing was saved" => tr("No voice was heard while it listened"),
            "the microphone sent no audio" => tr("The microphone sent no sound"),
            "microphone audio stalled for 3 seconds" => {
                tr("The microphone's sound stopped for 3 seconds")
            }
            "microphone or meter changed during calibration" => {
                tr("The microphone changed while it listened")
            }
            "the microphone is muted" => tr("Unmute the microphone to adjust its volume"),
            "the microphone is at zero volume" => tr(
                "The microphone is muted or its volume is at zero. Raise the volume and try again.",
            ),
            "external volume/mute change interrupted calibration"
            | "microphone volume or mute changed outside calibration"
            | "microphone changed before calibration completed" => {
                tr("The volume was changed while it listened")
            }
            "another volume adjustment is running" => tr("Another volume adjustment is running"),
            "too little speech was heard" => {
                tr("Too little voice was heard: keep talking until the bar fills")
            }
            _ => {
                eprintln!("bigsound-app: adjusting the volume: {said}");
                tr("The microphone app could not adjust the volume")
            }
        });
    }
    if printed["heard_speech"] == true {
        Ok(printed["timbre_saved"] == true)
    } else {
        Err(tr("The microphone app printed no result"))
    }
}

/// Open Adjust volume over `parent` for the microphone whose `node.name`
/// is `microphone`, named `device`; the levels read again through `client`
/// once a pass sets the volume.
pub(crate) fn open(
    parent: &impl IsA<gtk::Widget>,
    microphone: &str,
    device: &str,
    client: &Weak<Client>,
) {
    let (prepare, start) = prepare_page(device);
    let (listening, metered, hearing, progress, cancel) = listening_page();
    let (adjusted, timbre, done, again) = adjusted_page();
    let (failed, cause, try_again) = failed_page();
    let pages = gtk::Stack::builder().vhomogeneous(false).build();
    for (child, name) in [
        (&prepare, PREPARE),
        (&listening, LISTENING),
        (&adjusted, ADJUSTED),
        (&failed, FAILED),
    ] {
        pages.add_named(child, Some(name));
    }
    let dialog = Dialog::builder(Some(parent))
        .title(tr("Adjust volume"))
        .content_width(520)
        .child(&content(&pages))
        .build();
    let calibration = Rc::new(Calibration {
        dialog: dialog.downgrade(),
        pages,
        start,
        metered,
        hearing,
        progress,
        cancel,
        done,
        timbre,
        cause,
        try_again,
        microphone: microphone.to_owned(),
        client: client.clone(),
        pass: RefCell::default(),
        cancelling: Cell::new(false),
        learning: Cell::new(false),
    });
    calibration.connect(&again);
    dialog.dialog().set_default_widget(Some(&calibration.start));
    adw::prelude::AdwDialogExt::set_focus(dialog.dialog(), Some(&calibration.start));
    dialog.connect_closed(move |_| calibration.stop());
    dialog.present();
}

/// The dialog's content: its header over `pages`, which scroll when the
/// window is short.
pub(crate) fn content(pages: &gtk::Stack) -> adw::ToolbarView {
    let clamp = adw::Clamp::builder().maximum_size(520).child(pages).build();
    let scrolled = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .child(&clamp)
        .build();
    let root = adw::ToolbarView::new();
    root.add_top_bar(&big_gtk_kit::window_handle::header_bar(
        adw::HeaderBar::builder(),
    ));
    root.set_content(Some(&scrolled));
    root
}

/// Start `calibrate quick` of the microphone app's command line for
/// `microphone`.
fn start_pass(microphone: &str) -> Result<gio::Subprocess, String> {
    let flags = gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_PIPE;
    crate::microphone_cli(&["calibrate", "quick", microphone], flags)
}

/// A line `calibrate` prints while it runs.
#[derive(Debug, PartialEq)]
enum Told {
    /// It meters from here on, through the noise filter when `filtered`.
    Measuring { filtered: bool },
    /// The share of setting the volume done, from 0 to 1.
    Heard { progress: f64 },
    /// The volume is set; the share of the voice its timbre needs, from 0
    /// to 1.
    LearningTimbre { progress: f64 },
}

/// What `line` of `calibrate` tells; `None` for its report and anything
/// else.
fn told(line: &[u8]) -> Option<Told> {
    let told: serde_json::Value = serde_json::from_slice(line).ok()?;
    match told["step"].as_str()? {
        "measuring" => Some(Told::Measuring {
            filtered: told["filtered"].as_bool()?,
        }),
        "listening" => Some(Told::Heard {
            progress: told["progress"].as_f64()?,
        }),
        "timbre" => Some(Told::LearningTimbre {
            progress: told["voice_seconds"].as_f64()? / told["wanted_seconds"].as_f64()?,
        }),
        _ => None,
    }
}

/// What `pass` did, once it ended, what it told shown on `calibration`
/// meanwhile.
async fn pass_outcome(
    calibration: Weak<Calibration>,
    pass: gio::Subprocess,
) -> Result<bool, String> {
    let mut report = Vec::new();
    let said = crate::command_lines::drain_stderr(&pass);
    let whole = crate::command_lines::read_lines(&pass, |line| match told(line) {
        Some(told) => {
            if let Some(calibration) = calibration.upgrade() {
                calibration.show_told(told);
            }
        }
        None => report = line.to_vec(),
    })
    .await;
    if !whole {
        pass.send_signal(libc::SIGTERM);
    }
    let said = said.await.unwrap_or_default();
    pass.wait_future()
        .await
        .map_err(|error| error.message().to_owned())?;
    outcome(
        pass.is_successful(),
        &String::from_utf8_lossy(&report),
        &said,
    )
}

impl Calibration {
    /// What Start, Try again and Adjust `again` run, Cancel and Done do.
    fn connect(self: &Rc<Self>, again: &gtk::Button) {
        for button in [&self.start, &self.try_again, again] {
            let weak = Rc::downgrade(self);
            button.connect_clicked(move |_| {
                if let Some(calibration) = weak.upgrade() {
                    calibration.run();
                }
            });
        }
        let weak = Rc::downgrade(self);
        self.cancel.connect_clicked(move |_| {
            if let Some(calibration) = weak.upgrade() {
                calibration.stop();
            }
        });
        let shown = self.dialog.clone();
        self.done.connect_clicked(move |_| {
            if let Some(dialog) = shown.upgrade() {
                dialog.close();
            }
        });
    }

    /// Start a pass, and show it listening.
    fn run(self: &Rc<Self>) {
        let pass = match start_pass(&self.microphone) {
            Ok(pass) => pass,
            Err(cause) => return self.show(Err(cause)),
        };
        self.cancelling.set(false);
        self.learning.set(false);
        self.cancel.set_label(&tr("Cancel"));
        self.cancel.set_sensitive(true);
        self.progress.set_fraction(0.0);
        self.metered.set_visible(false);
        self.hearing.set_text(&tr("Waiting for your voice"));
        self.pages.set_visible_child_name(LISTENING);
        self.cancel.grab_focus();
        let weak = Rc::downgrade(self);
        let task = glib::spawn_future_local({
            let pass = pass.clone();
            async move {
                let result = pass_outcome(weak.clone(), pass).await;
                if let Some(calibration) = weak.upgrade() {
                    calibration.pass.replace(None);
                    calibration.finished(result);
                }
            }
        });
        self.pass.replace(Some((task, pass)));
    }

    /// What the pass told: what its meter hears, or how much of it is done.
    fn show_told(&self, told: Told) {
        match told {
            Told::Measuring { filtered } => {
                self.metered.set_text(&if filtered {
                    tr("The bar fills while you talk. Only your voice counts: the noise filter and the voice detector are on while the volume is set.")
                } else {
                    tr("BigSound's filters do not reach this microphone")
                });
                self.metered.set_visible(true);
            }
            Told::Heard { progress } => {
                self.progress
                    .set_fraction(progress.clamp(0.0, 1.0) * VOLUME_SHARE);
                if !self.cancelling.get() {
                    self.hearing.set_text(&tr("Listening to your voice"));
                }
            }
            Told::LearningTimbre { progress } => {
                let rest = 1.0 - VOLUME_SHARE;
                self.progress
                    .set_fraction(VOLUME_SHARE + progress.clamp(0.0, 1.0) * rest);
                if !self.learning.replace(true) && !self.cancelling.get() {
                    let set = tr(
                        "The volume is set. Keep talking so that BigSound learns the timbre of your voice, or finish now.",
                    );
                    self.metered.set_text(&set);
                    self.hearing
                        .set_text(&tr("Learning the timbre of your voice"));
                    self.cancel.set_label(&tr("Finish now"));
                    crate::announce(&self.pages, &set);
                }
            }
        }
    }

    /// End a pass that listens: until the volume is set it puts the volume
    /// back and the dialog closes, from then on it keeps the volume, without
    /// the timbre. Nothing when none runs.
    fn stop(&self) {
        let pass = self.pass.borrow();
        let Some((_, pass)) = pass.as_ref() else {
            return;
        };
        self.cancelling.set(true);
        let ending = if self.learning.get() {
            tr("Finishing…")
        } else {
            tr("Cancelling…")
        };
        self.cancel.set_label(&ending);
        self.cancel.set_sensitive(false);
        self.hearing.set_text(&ending);
        pass.send_signal(libc::SIGTERM);
    }

    /// The pass ended with `result`.
    fn finished(&self, result: Result<bool, String>) {
        if result.is_ok() {
            refresh(&self.client);
        } else if self.cancelling.get() && !self.learning.get() {
            if let Some(dialog) = self.dialog.upgrade() {
                dialog.close();
            }
            return;
        }
        self.show(result);
    }

    /// Show what a pass gave, and say it to a screen reader.
    fn show(&self, result: Result<bool, String>) {
        let (page, said, focus) = match result {
            Ok(timbre_saved) => {
                self.progress.set_fraction(1.0);
                let timbre = if timbre_saved {
                    tr("The timbre of your voice is saved in {file}. It stays on this computer and is not sent anywhere.")
                        .replace("{file}", &timbre_file())
                } else {
                    tr(
                        "The timbre of your voice was not saved. To save it, adjust again and keep talking until the bar fills.",
                    )
                };
                self.timbre.set_text(&timbre);
                let said = format!("{}. {timbre}", tr("Your microphone is adjusted"));
                (ADJUSTED, said, &self.done)
            }
            Err(cause) => {
                self.cause.set_text(&cause);
                (
                    FAILED,
                    tr("I could not adjust the microphone"),
                    &self.try_again,
                )
            }
        };
        self.pages.set_visible_child_name(page);
        // The page's selectable text takes the focus of the button that hid,
        // and selects itself whole.
        for text in [&self.timbre, &self.cause] {
            text.select_region(0, 0);
        }
        focus.grab_focus();
        crate::announce(&self.pages, &said);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Oracle: the lines `calibrate` prints while it listens, as
    /// biglinux-microphone-cli writes them, and its report, which is none.
    #[test]
    fn pass_lines_read() {
        let line =
            br#"{"step":"listening","voice_seconds":1.2,"wanted_seconds":3.0,"progress":0.4}"#;
        assert_eq!(told(line), Some(Told::Heard { progress: 0.4 }));
        let line = br#"{"step":"timbre","voice_seconds":5.0,"wanted_seconds":20.0}"#;
        assert_eq!(told(line), Some(Told::LearningTimbre { progress: 0.25 }));
        for filtered in [true, false] {
            let line = format!(r#"{{"step":"measuring","filtered":{filtered}}}"#);
            assert_eq!(told(line.as_bytes()), Some(Told::Measuring { filtered }));
        }
        let report =
            br#"{"device":"mic","volume":1.4,"heard_speech":true,"volume_restored":false}"#;
        assert_eq!(told(report), None);
        assert_eq!(told(b"not json"), None);
    }

    /// Each exit of `calibrate` against what the dialog shows. Oracle: the
    /// command line prints its report and exits 0 only once it saved a
    /// pass that heard speech, and says why on stderr otherwise.
    #[test]
    fn pass_outcomes() {
        let heard = r#"{"device":"mic","volume":1.4,"heard_speech":true,"volume_restored":false}"#;
        let silent = r#"{"device":"mic","volume":1.0,"heard_speech":false,"volume_restored":true}"#;
        assert_eq!(outcome(true, heard, ""), Ok(false));
        let learned = r#"{"device":"mic","volume":1.4,"heard_speech":true,"timbre_saved":true}"#;
        assert_eq!(outcome(true, learned, ""), Ok(true));
        assert_eq!(
            outcome(
                false,
                silent,
                "error: no speech was heard; nothing was saved\n"
            ),
            Err("No voice was heard while it listened".to_owned())
        );
        // biglinux-microphone's agc/calibration.rs words these causes.
        for (said, shown) in [
            (
                "microphone audio stalled for 3 seconds",
                "The microphone's sound stopped for 3 seconds",
            ),
            (
                "the microphone sent no audio",
                "The microphone sent no sound",
            ),
            (
                "microphone or meter changed during calibration",
                "The microphone changed while it listened",
            ),
            (
                "too little speech was heard; initial volume restored and verified",
                "Too little voice was heard: keep talking until the bar fills",
            ),
            (
                "microphone audio stalled for 3 seconds; initial volume restored and verified",
                "The microphone's sound stopped for 3 seconds",
            ),
            (
                "microphone audio stalled for 3 seconds; initial volume NOT restored: busy",
                "The microphone app could not adjust the volume",
            ),
            (
                "the microphone is muted",
                "Unmute the microphone to adjust its volume",
            ),
            (
                "the microphone is at zero volume",
                "The microphone is muted or its volume is at zero. Raise the volume and try again.",
            ),
            (
                "external volume/mute change interrupted calibration; initial volume NOT restored: busy",
                "The microphone app could not adjust the volume",
            ),
            (
                "external volume/mute change interrupted calibration; initial volume NOT restored: \
                 last applied volume is unknown; preserving external ownership",
                "The volume was changed while it listened",
            ),
            (
                "microphone volume or mute changed outside calibration",
                "The volume was changed while it listened",
            ),
            (
                "microphone changed before calibration completed",
                "The volume was changed while it listened",
            ),
            (
                "another volume adjustment is running",
                "Another volume adjustment is running",
            ),
            (
                "settings lock: Resource busy",
                "The microphone app could not adjust the volume",
            ),
        ] {
            assert_eq!(
                outcome(false, "", &format!("error: {said}\n")),
                Err(shown.to_owned())
            );
        }
        assert_eq!(
            outcome(
                false,
                "",
                "[WARN biglinux_microphone] calibration: no echo of the calibrating entry\n\
                 error: microphone audio stalled for 3 seconds\n"
            ),
            Err("The microphone's sound stopped for 3 seconds".to_owned()),
            "the error line after the log"
        );
        assert_eq!(
            outcome(false, "", ""),
            Err("The microphone app stopped without saying why".to_owned())
        );
        for printed in ["", "{broken", silent] {
            assert_eq!(
                outcome(true, printed, ""),
                Err("The microphone app printed no result".to_owned()),
                "{printed}"
            );
        }
    }
}
