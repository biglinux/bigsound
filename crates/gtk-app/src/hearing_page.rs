//! "Adjust to my hearing", a page under Listen for the output in use:
//! before a test, what it does and Start the test; after one, the switch
//! that plays it, a comparison at the same loudness, one graph per ear the
//! person can change by hand, the sounds the test did not hear, what the
//! test was taken with, Test everything again and Remove.
use crate::client::{Client, Command, Correction};
use crate::ear_graph::{EarGraph, Marks, size_text};
use crate::hearing_test::{HearingTest, band_name, ear_name};
use crate::layout::set_usable;
use crate::tr;
use bigsound_core::correction::{Answer, Headphone, Hearing, Taken};
use bigsound_core::state::State;
use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

/// How long a hand change rests before it is written: a drag writes once.
const SETTLE: Duration = Duration::from_millis(250);

/// One ear's card: its graph, the line that sums it up and the legend.
struct Ear {
    card: gtk::Box,
    summary: gtk::Label,
    graph: EarGraph,
    legend: gtk::Label,
}

fn ear_card(ear: usize) -> Ear {
    let card = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(8)
        .css_classes(["card", "ear-card"])
        .hexpand(true)
        .build();
    let title = gtk::Label::builder()
        .label(ear_name(ear))
        .xalign(0.0)
        .css_classes(["heading"])
        .build();
    let summary = gtk::Label::builder()
        .xalign(0.0)
        .wrap(true)
        .css_classes(["caption", "dim-label"])
        .build();
    let graph = EarGraph::new(&ear_name(ear));
    let legend = gtk::Label::builder()
        .xalign(0.0)
        .wrap(true)
        .css_classes(["caption", "dim-label"])
        .build();
    card.append(&title);
    card.append(&summary);
    card.append(&graph);
    card.append(&legend);
    Ear {
        card,
        summary,
        graph,
        legend,
    }
}

/// An ear's gains in a few words with the largest boost.
fn summary(gains: &[f64; 6]) -> String {
    let (band, most) =
        gains
            .iter()
            .copied()
            .enumerate()
            .fold((0, f64::NEG_INFINITY), |best, (band, gain)| {
                if gain > best.1 { (band, gain) } else { best }
            });
    if most < 2.0 {
        return tr("Barely any change");
    }
    let words = match band {
        0 | 1 => tr("Bass stronger · up to {gain}"),
        2 | 3 => tr("Voice stronger · up to {gain}"),
        _ => tr("Treble stronger · up to {gain}"),
    };
    words.replace("{gain}", &crate::ear_graph::gain_text(most))
}

pub struct HearingPage {
    pub page: gtk::Stack,
    test: Rc<HearingTest>,
    start: gtk::Button,
    /// Under Start: how long the test takes, or why it cannot start.
    start_note: gtk::Label,
    switch: adw::SwitchRow,
    compare: adw::ToggleGroup,
    compare_row: adw::ActionRow,
    ears: [Ear; 2],
    editor: adw::ActionRow,
    weaker: gtk::Button,
    stronger: gtk::Button,
    back_to_test: gtk::Button,
    again: gtk::Button,
    missed: adw::PreferencesGroup,
    missed_rows: RefCell<Vec<adw::ActionRow>>,
    /// The answers `missed_rows` show, and whether their tests are refused.
    missed_shown: RefCell<Option<([[Answer; 6]; 2], bool)>>,
    /// No sound can be tested again: the output plays Original sound, or
    /// processing is off.
    refused: Cell<bool>,
    taken: adw::ActionRow,
    redo_all: adw::ButtonRow,
    remove: adw::ButtonRow,
    /// The adjustment shown and the headphone correction it plays with.
    hearing: RefCell<Option<Hearing>>,
    headphone: RefCell<Option<Headphone>>,
    /// The output in use, as the person calls it.
    device: RefCell<String>,
    /// The point being edited: its ear and band.
    chosen: Cell<Option<(usize, usize)>>,
    /// The hand change waiting to be written.
    pending: big_gtk_kit::timer::OnceTimer,
    /// The key of the output the hand changes were made on, which they are
    /// written to even if another output is in use by then.
    edited: RefCell<Option<String>>,
    /// Hand changes written and not yet done: a state read meanwhile may
    /// predate them.
    writing: Cell<bool>,
    /// A hand change settled while a write was under way.
    queued: Cell<bool>,
    /// The key of the output whose adjustment the page shows, which its
    /// switch and Remove act on.
    shown: RefCell<Option<String>>,
    /// The state that came while a hand change waited or was written,
    /// shown once none is left.
    held: RefCell<Option<State>>,
    client: Weak<Client>,
    updating: Cell<bool>,
    this: Weak<HearingPage>,
}

impl HearingPage {
    pub fn new(client: &Weak<Client>, test: &Rc<HearingTest>) -> Rc<Self> {
        let start = gtk::Button::builder()
            .label(tr("Start the test"))
            .halign(gtk::Align::Center)
            .css_classes(["suggested-action", "pill"])
            .build();
        let first = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(8)
            .halign(gtk::Align::Center)
            .build();
        first.append(&start);
        let start_note = crate::layout::centered(
            &tr("It takes about 4 minutes. It is not a medical exam."),
            &["caption", "dim-label"],
        );
        first.append(&start_note);
        let status = adw::StatusPage::builder()
            .icon_name("audio-headphones-symbolic")
            .title(tr("Adjust the sound to your hearing"))
            .description(tr("You hear some beeps through the headphones and press a button when you hear them. In the end, BigSound strengthens the sounds each ear hears less. This changes only the sound of these headphones, and you can turn it off whenever you like."))
            .child(&first)
            .build();
        let switch = adw::SwitchRow::builder()
            .title(tr("Use the adjustment to my hearing"))
            .build();
        let compare = adw::ToggleGroup::builder()
            .valign(gtk::Align::Center)
            .build();
        compare.add(
            adw::Toggle::builder()
                .name("with")
                .label(tr("With adjustment"))
                .build(),
        );
        compare.add(
            adw::Toggle::builder()
                .name("without")
                .label(tr("Without adjustment"))
                .build(),
        );
        compare.set_active_name(Some("with"));
        compare
            .upcast_ref::<gtk::Widget>()
            .update_property(&[gtk::accessible::Property::Label(&tr("Compare"))]);
        let compare_row = adw::ActionRow::builder()
            .title(tr("Compare"))
            .subtitle(tr("Leave something playing and switch"))
            .build();
        compare_row.add_suffix(&compare);
        let top = adw::PreferencesGroup::new();
        top.add(&switch);
        top.add(&compare_row);
        let ears = [ear_card(0), ear_card(1)];
        // One above the other: side by side, each plot is too narrow to
        // read its tones.
        let graphs = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(12)
            .build();
        for ear in &ears {
            graphs.append(&ear.card);
        }
        let graphs_group = adw::PreferencesGroup::new();
        graphs_group.add(&graphs);
        let step = |icon: &str| {
            gtk::Button::builder()
                .icon_name(icon)
                .valign(gtk::Align::Center)
                .build()
        };
        let weaker = step("list-remove-symbolic");
        let stronger = step("list-add-symbolic");
        let editor = adw::ActionRow::builder()
            .title(tr("Touch a point to change it"))
            .build();
        editor.add_suffix(&weaker);
        editor.add_suffix(&stronger);
        let back_to_test = gtk::Button::builder()
            .label(tr("Back to the test's value"))
            .valign(gtk::Align::Center)
            .build();
        let again = gtk::Button::builder()
            .label(tr("Test this sound again"))
            .valign(gtk::Align::Center)
            .build();
        let buttons = gtk::Box::builder()
            .spacing(12)
            .halign(gtk::Align::End)
            .margin_top(6)
            .margin_bottom(6)
            .margin_end(12)
            .build();
        buttons.append(&back_to_test);
        buttons.append(&again);
        let editor_group = adw::PreferencesGroup::new();
        editor_group.add(&editor);
        editor_group.add(&buttons);
        let missed = adw::PreferencesGroup::new();
        let taken = adw::ActionRow::builder().use_markup(false).build();
        let redo_all = adw::ButtonRow::builder()
            .title(tr("Take the whole test again"))
            .build();
        let remove = adw::ButtonRow::builder()
            .title(tr("Remove the adjustment"))
            .build();
        remove.add_css_class("destructive-action");
        let about = adw::PreferencesGroup::builder()
            .title(tr("About this adjustment"))
            .build();
        about.add(&taken);
        about.add(&redo_all);
        about.add(&remove);
        let note = gtk::Label::builder()
            .label(tr(
                "This is not a medical exam. If you feel you hear less, see a health professional.",
            ))
            .wrap(true)
            .xalign(0.0)
            .css_classes(["caption", "dim-label"])
            .build();
        let note_group = adw::PreferencesGroup::new();
        note_group.add(&note);
        let result = adw::PreferencesPage::new();
        for group in [
            &top,
            &graphs_group,
            &editor_group,
            &missed,
            &about,
            &note_group,
        ] {
            result.add(group);
        }
        let page = gtk::Stack::new();
        page.add_named(&status, Some("first"));
        page.add_named(&result, Some("result"));
        let hearing_page = Rc::new_cyclic(|this| HearingPage {
            page,
            test: test.clone(),
            start,
            start_note,
            switch,
            compare,
            compare_row,
            ears,
            editor,
            weaker,
            stronger,
            back_to_test,
            again,
            missed,
            missed_rows: RefCell::default(),
            missed_shown: RefCell::default(),
            refused: Cell::new(false),
            taken,
            redo_all,
            remove,
            hearing: RefCell::default(),
            headphone: RefCell::default(),
            device: RefCell::default(),
            chosen: Cell::new(None),
            pending: big_gtk_kit::timer::OnceTimer::new(),
            edited: RefCell::default(),
            writing: Cell::new(false),
            queued: Cell::new(false),
            shown: RefCell::new(None),
            held: RefCell::default(),
            client: client.clone(),
            updating: Cell::new(false),
            this: this.clone(),
        });
        hearing_page.connect();
        hearing_page
    }

    fn connect(&self) {
        let weak = self.this.clone();
        self.start.connect_clicked(move |button| {
            if let Some(page) = weak.upgrade() {
                page.test.begin(button);
            }
        });
        let weak = self.this.clone();
        self.redo_all.connect_activated(move |row| {
            if let Some(page) = weak.upgrade() {
                page.test.begin(row);
            }
        });
        let weak = self.this.clone();
        self.switch.connect_active_notify(move |switch| {
            if let Some(page) = weak.upgrade()
                && !page.updating.get()
            {
                let output = page.shown.borrow().clone();
                let command = Command::Correct(output, Correction::PlayHearing(switch.is_active()));
                crate::client::send(&page.client, switch, command);
            }
        });
        let weak = self.this.clone();
        self.compare.connect_active_name_notify(move |compare| {
            let Some(page) = weak.upgrade() else {
                return;
            };
            let without = compare.active_name().as_deref() == Some("without");
            // The graphs dim for the comparison and for an adjustment off,
            // which show_marks weighs together.
            page.show_marks();
            page.show_editor();
            if !page.updating.get()
                && let Some(client) = page.client.upgrade()
            {
                client.compare_hearing(without);
            }
        });
        // Leaving the page ends a comparison: the switch is the lasting choice.
        let weak = self.this.clone();
        self.page.connect_unmap(move |_| {
            if let Some(page) = weak.upgrade() {
                page.compare.set_active_name(Some("with"));
            }
        });
        for (ear, card) in self.ears.iter().enumerate() {
            let weak = self.this.clone();
            card.graph.connect_chosen(move |band| {
                if let Some(page) = weak.upgrade() {
                    page.ears[1 - ear].graph.choose(None);
                    page.chosen.set(Some((ear, band)));
                    page.show_editor();
                }
            });
            let weak = self.this.clone();
            card.graph.connect_changed(move |band, db| {
                if let Some(page) = weak.upgrade() {
                    page.set_gain(ear, band, db);
                }
            });
        }
        for (button, step) in [(&self.weaker, -1.0), (&self.stronger, 1.0)] {
            let weak = self.this.clone();
            button.connect_clicked(move |_| {
                if let Some(page) = weak.upgrade()
                    && let Some((ear, band)) = page.chosen.get()
                {
                    let gain = page.gains().map_or(0.0, |gains| gains[ear][band]);
                    page.ears[ear].graph.change(band, gain + step);
                }
            });
        }
        let weak = self.this.clone();
        self.back_to_test.connect_clicked(move |_| {
            if let Some(page) = weak.upgrade()
                && let Some((ear, band)) = page.chosen.get()
                && let Some(test) = page.test_gains()
            {
                page.ears[ear].graph.change(band, test[ear][band]);
            }
        });
        let weak = self.this.clone();
        self.again.connect_clicked(move |button| {
            if let Some(page) = weak.upgrade()
                && let Some((ear, band)) = page.chosen.get()
            {
                page.test_again(button, ear, band);
            }
        });
        let weak = self.this.clone();
        self.remove.connect_activated(move |row| {
            if let Some(page) = weak.upgrade() {
                page.ask_remove(row);
            }
        });
    }

    /// Retake `ear`'s `band` over `widget`.
    fn test_again(&self, widget: &impl IsA<gtk::Widget>, ear: usize, band: usize) {
        if let Some(hearing) = self.hearing.borrow().as_ref() {
            self.test.again(widget, ear, band, hearing);
        }
    }

    fn gains(&self) -> Option<[[f64; 6]; 2]> {
        let headphone = self.headphone.borrow();
        self.hearing
            .borrow()
            .as_ref()
            .map(|hearing| hearing.gains(headphone.as_ref()))
    }

    fn test_gains(&self) -> Option<[[f64; 6]; 2]> {
        let headphone = self.headphone.borrow();
        self.hearing
            .borrow()
            .as_ref()
            .map(|hearing| hearing.test_gains(headphone.as_ref()))
    }

    /// The person moved `ear`'s `band` to `db`: the hand change is the
    /// distance from the test's value, written once the point rests.
    fn set_gain(&self, ear: usize, band: usize, db: f64) {
        let Some(test) = self.test_gains() else {
            return;
        };
        if !self.pending.is_pending() && !self.writing.get() {
            self.edited.replace(self.shown.borrow().clone());
        }
        if let Some(hearing) = self.hearing.borrow_mut().as_mut() {
            hearing.offset_db[ear][band] = db - test[ear][band];
        }
        self.show_marks();
        self.show_editor();
        let weak = self.this.clone();
        self.pending.arm(SETTLE, move || {
            if let Some(page) = weak.upgrade() {
                page.write_hand_changes();
            }
        });
    }

    /// Write the hand changes as they stand; one write at a time, so an
    /// older one never lands after a newer: a change that settles while one
    /// is under way is written once it is done.
    fn write_hand_changes(&self) {
        if self.writing.get() {
            self.queued.set(true);
            return;
        }
        let (Some(hearing), Some(client)) = (self.hearing.borrow().clone(), self.client.upgrade())
        else {
            return;
        };
        self.writing.set(true);
        let weak = self.this.clone();
        let output = self.edited.borrow().clone();
        glib::spawn_future_local(async move {
            let command = Command::Correct(output, Correction::HandChanges(Box::new(hearing)));
            let done = client.call(vec![command]).await;
            let Some(page) = weak.upgrade() else {
                return;
            };
            page.writing.set(false);
            if let Err(error) = done {
                crate::show_error(
                    &page.page,
                    &tr("Could not apply the change"),
                    &crate::cause(&error),
                );
            }
            if page.queued.take() {
                page.write_hand_changes();
            } else if !page.pending.is_pending()
                && let Some(state) = page.held.take()
            {
                page.show_state(&state);
            }
        });
    }

    /// "Remove the adjustment?", then removed.
    fn ask_remove(&self, widget: &adw::ButtonRow) {
        let alert = big_gtk_kit::alert::Alert::new(
            Some(widget),
            Some(&tr("Remove the adjustment?")),
            Some(&tr(
                "The sound goes back to how it was, and the test is deleted.",
            )),
        );
        alert.add_response("cancel", &tr("Cancel"));
        alert.add_response("remove", &tr("Remove"));
        alert.set_response_appearance("remove", adw::ResponseAppearance::Destructive);
        alert.set_default_response(Some("cancel"));
        alert.set_close_response("cancel");
        let weak = self.this.clone();
        let output = self.shown.borrow().clone();
        alert.choose(move |response| {
            if let Some(page) = weak.upgrade()
                && response == "remove"
            {
                let command = Command::Correct(output, Correction::Hearing(None));
                crate::client::send(&page.client, &page.page, command);
            }
        });
    }

    /// Name the output in use as the person calls it.
    pub fn show_device(&self, name: &str) {
        name.clone_into(&mut self.device.borrow_mut());
    }

    /// Show `state`'s output in use; called with the shared `updating`
    /// flag set.
    pub fn sync(&self, state: &State) {
        self.test.sync(state);
        if self.pending.is_pending() || self.writing.get() {
            self.held.replace(Some(state.clone()));
            return;
        }
        self.show_state(state);
    }

    fn show_state(&self, state: &State) {
        self.updating.set(true);
        // A held state is the newest: the client's reading is its.
        self.shown
            .replace(self.client.upgrade().and_then(|client| client.output_key()));
        // A state plays the adjustment as the files hold it: a comparison
        // does not outlive it, so the toggle and the sound both go back.
        if self.compare.active_name().as_deref() == Some("without") {
            self.compare.set_active_name(Some("with"));
            if let Some(client) = self.client.upgrade() {
                client.compare_hearing(false);
            }
        }
        let headphone = state.headphone.clone().filter(|headphone| !headphone.off);
        self.headphone.replace(headphone);
        self.hearing.replace(state.hearing.clone());
        let original = !state.takes_corrections();
        self.refused.set(original || !state.enabled);
        self.redo_all.set_sensitive(!original && state.enabled);
        match state.hearing.as_ref() {
            None => self.page.set_visible_child_name("first"),
            Some(hearing) => {
                self.page.set_visible_child_name("result");
                self.switch.set_active(!hearing.off);
                self.switch.set_sensitive(!original);
                self.switch.set_subtitle(&if original {
                    crate::targets::no_correction(state)
                } else if hearing.off {
                    tr("The sound is as it was before this adjustment. Your test stays kept.")
                } else {
                    tr("Nothing gets louder than these headphones already played; the sound may seem a little quieter.")
                });
                set_usable(
                    &self.compare_row,
                    !hearing.off && !original && state.enabled,
                );
                self.compare_row.set_subtitle(&if original {
                    crate::targets::no_correction(state)
                } else if !state.enabled {
                    tr("Turn on the enhancements on Listen to hear these settings.")
                } else {
                    tr("Leave something playing and switch")
                });
                self.taken
                    .set_title(&taken_title(hearing, &self.device.borrow()));
                self.taken.set_subtitle(&taken_subtitle(hearing));
                self.show_marks();
                self.show_missed(hearing);
            }
        }
        self.start
            .set_sensitive(!original && state.enabled && !state.device.is_empty());
        self.start_note.set_label(&if original {
            crate::targets::no_correction(state)
        } else if !state.enabled {
            tr("Turn on the enhancements on Listen to hear these settings.")
        } else if state.device.is_empty() {
            tr("The test needs an output with a left and a right channel.")
        } else {
            tr("It takes about 4 minutes. It is not a medical exam.")
        });
        self.show_editor();
        self.updating.set(false);
    }

    /// Each graph's gains, summary and marks.
    fn show_marks(&self) {
        let (Some(gains), Some(test)) = (self.gains(), self.test_gains()) else {
            return;
        };
        let hearing = self.hearing.borrow();
        let Some(hearing) = hearing.as_ref() else {
            return;
        };
        for (ear, card) in self.ears.iter().enumerate() {
            let marks: [Marks; 6] = std::array::from_fn(|band| Marks {
                test_db: (hearing.offset_db[ear][band] != 0.0).then_some(test[ear][band]),
                unsure: matches!(
                    hearing.results[ear][band],
                    Answer::AboveCeiling | Answer::Unconfirmed
                ),
            });
            card.graph.set(gains[ear], marks);
            card.summary.set_text(&summary(&gains[ear]));
            let mut legend = Vec::new();
            if marks.iter().any(|mark| mark.test_db.is_some()) {
                legend.push(tr("● changed by you · – the test's value"));
            }
            if marks.iter().any(|mark| mark.unsure) {
                legend.push(tr("◌ no sure answer in the test"));
            }
            card.legend.set_text(&legend.join(" · "));
            card.legend.set_visible(!legend.is_empty());
            card.graph.set_dimmed(
                hearing.off || self.compare.active_name().as_deref() == Some("without"),
            );
        }
    }

    /// The editor of the point chosen, or the line that invites a choice.
    fn show_editor(&self) {
        let chosen = self.chosen.get();
        let gains = self.gains();
        let hearing = self.hearing.borrow();
        let editable = hearing.as_ref().is_some_and(|hearing| !hearing.off)
            && self.compare.active_name().as_deref() != Some("without");
        let (Some((ear, band)), Some(gains), Some(hearing)) = (chosen, gains, hearing.as_ref())
        else {
            self.editor.set_title(&tr("Touch a point to change it"));
            self.editor.set_subtitle("");
            for button in [
                &self.weaker,
                &self.stronger,
                &self.back_to_test,
                &self.again,
            ] {
                button.set_visible(false);
            }
            return;
        };
        let changed = hearing.offset_db[ear][band] != 0.0;
        self.editor
            .set_title(&format!("{} · {}", ear_name(ear), band_name(band)));
        let mut parts = vec![size_text(gains[ear][band])];
        if changed {
            parts.push(tr("you changed this point"));
        }
        parts.push(tr("1 dB per press"));
        self.editor.set_subtitle(&parts.join(" · "));
        for button in [&self.weaker, &self.stronger, &self.again] {
            button.set_visible(true);
            button.set_sensitive(editable);
        }
        self.again.set_sensitive(editable && !self.refused.get());
        self.weaker
            .update_property(&[gtk::accessible::Property::Label(
                &tr("Weaker: {sound}").replace("{sound}", &band_name(band)),
            )]);
        self.stronger
            .update_property(&[gtk::accessible::Property::Label(
                &tr("Stronger: {sound}").replace("{sound}", &band_name(band)),
            )]);
        self.back_to_test.set_visible(changed);
        self.back_to_test.set_sensitive(editable);
    }

    /// A row with Test again for each sound the test got no answer for.
    /// The rows stay while they say the same: one may hold the focus.
    fn show_missed(&self, hearing: &Hearing) {
        let shown = Some((hearing.results, self.refused.get()));
        if *self.missed_shown.borrow() == shown {
            return;
        }
        self.missed_shown.replace(shown);
        for row in self.missed_rows.take() {
            self.missed.remove(&row);
        }
        let mut rows = Vec::new();
        for (ear, answers) in hearing.results.iter().enumerate() {
            for (band, answer) in answers.iter().enumerate() {
                let title = match answer {
                    Answer::AboveCeiling => tr("{sound} ({ear}): not heard in the test"),
                    Answer::Unconfirmed => tr("{sound} ({ear}): the answers differed"),
                    Answer::Heard(_) | Answer::AtOrBelowFloor => continue,
                };
                let row = adw::ActionRow::builder()
                    .title(
                        title
                            .replace("{sound}", &band_name(band))
                            .replace("{ear}", &ear_name(ear)),
                    )
                    .subtitle(tr("It may be the volume or how the headphone sits"))
                    .use_markup(false)
                    .build();
                let button = gtk::Button::builder()
                    .label(tr("Test again"))
                    .valign(gtk::Align::Center)
                    .sensitive(!self.refused.get())
                    .build();
                let weak = self.this.clone();
                button.connect_clicked(move |button| {
                    if let Some(page) = weak.upgrade() {
                        page.test_again(button, ear, band);
                    }
                });
                row.add_suffix(&button);
                self.missed.add(&row);
                rows.push(row);
            }
        }
        self.missed.set_visible(!rows.is_empty());
        self.missed_rows.replace(rows);
    }
}

/// "Made on 8 December with Headphones".
fn taken_title(hearing: &Hearing, device: &str) -> String {
    let date = hearing.taken.date.as_deref().and_then(|date| {
        let mut parts = date.split('-').map(str::parse::<i32>);
        let (Some(Ok(year)), Some(Ok(month)), Some(Ok(day))) =
            (parts.next(), parts.next(), parts.next())
        else {
            return None;
        };
        glib::DateTime::from_local(year, month, day, 0, 0, 0.0)
            .ok()?
            .format(&tr("%-d %B"))
            .ok()
    });
    match date {
        Some(date) => tr("Made on {date} with {device}")
            .replace("{date}", &date)
            .replace("{device}", device),
        None => tr("Made with {device}").replace("{device}", device),
    }
}

/// The correction and the volume the test was taken with; empty for a test
/// from before they were recorded.
fn taken_subtitle(hearing: &Hearing) -> String {
    if hearing.taken == Taken::default() {
        return String::new();
    }
    let mut parts = vec![match hearing.taken.correction.as_deref() {
        Some(name) => tr("Headphone correction: {name}").replace("{name}", name),
        None => tr("No headphone correction"),
    }];
    if let Some(volume) = hearing.taken.volume {
        parts.push(tr("test volume {volume}").replace("{volume}", &format!("{volume:.0}%")));
    }
    parts.join(" · ")
}
