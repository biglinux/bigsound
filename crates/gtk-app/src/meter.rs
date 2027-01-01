//! The level meter every page draws a device's or a program's sound with:
//! a slim track filled in the color of its zone, a thin tick at the peak
//! that holds for a while and turns red after the sound reached full
//! scale, and the word that says what the level means. At rest the track
//! is empty and the word is the owner's ("Nothing playing").
//!
//! It draws only when a reading changes what it shows, and runs no timer:
//! readings arrive while the owner meters the node, the tick falls as they
//! come, and once it rests on the level a silent reading changes nothing.
use crate::{n, tr};
use bigsound_audio::{
    ALMOST_TOO_LOUD_DBFS, CLIP_LEVEL, PEAK_FALL_DB_PER_SECOND, PEAK_HOLD, TOO_LOUD_DBFS, peak_dbfs,
};
use gtk::glib;
use gtk::gsk;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use std::cell::{Cell, RefCell};
use std::time::Instant;

/// The bottom of the scale: quieter than this draws nothing.
pub(crate) const FLOOR_DB: f64 = -60.0;
/// How far the tick reaches above and below the track.
const OVERHANG: i32 = 4;
const TICK_WIDTH: f32 = 2.0;
/// Between the track and the word: beside it, or above it.
const GAP: i32 = 12;
const GAP_UNDER: i32 = 6;
const MIN_TRACK: i32 = 40;
/// The blocks of a segmented meter, the room between them, and the levels
/// its scale names under them.
const SEGMENTS: usize = 16;
const SEGMENT_GAP: f32 = 5.0;
const SEGMENT_WIDTH: i32 = 16;
const SCALE_DB: [i32; 4] = [-30, -20, -10, 0];

/// Where the meter sits: a program's row, a card, or a page of its own.
/// Each has its own thickness and puts the word beside the track, or under
/// it on a card; `Segments` draws lit blocks over a scale in dB and leaves
/// the word to its owner (see [`Meter::word`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Size {
    Row,
    #[default]
    Card,
    Page,
    Segments,
}

impl Size {
    fn thickness(self) -> i32 {
        match self {
            Size::Row => 4,
            Size::Card => 6,
            Size::Page => 10,
            Size::Segments => 16,
        }
    }

    fn class(self) -> &'static str {
        match self {
            Size::Row => "size-row",
            Size::Card => "size-card",
            Size::Page => "size-page",
            Size::Segments => "size-segments",
        }
    }
}

/// What the held level means.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Zone {
    Low,
    Good,
    AlmostTooLoud,
    TooLoud,
}

/// The held level, in dBFS, under which the sound is Low.
const LOW_DB: f64 = -42.0;

impl Zone {
    pub(crate) fn of(held_db: f64) -> Self {
        if held_db > TOO_LOUD_DBFS {
            Zone::TooLoud
        } else if held_db > ALMOST_TOO_LOUD_DBFS {
            Zone::AlmostTooLoud
        } else if held_db < LOW_DB {
            Zone::Low
        } else {
            Zone::Good
        }
    }

    /// What the held level means for sound that plays: loud mastered
    /// music peaks close to full scale, which BigSound's limiter holds, so it
    /// is too loud only once it clips.
    fn of_played(held_db: f64, clipped: bool) -> Self {
        if clipped {
            Zone::TooLoud
        } else if held_db < LOW_DB {
            Zone::Low
        } else {
            Zone::Good
        }
    }

    pub(crate) fn word(self) -> String {
        tr(match self {
            Zone::Low => n("Low"),
            Zone::Good => n("Good level"),
            Zone::AlmostTooLoud => n("Almost too loud"),
            Zone::TooLoud => n("Too loud"),
        })
    }

    /// The CSS class that colors the fill and the word.
    pub(crate) fn class(self) -> &'static str {
        match self {
            Zone::Low => "low",
            Zone::Good => "good",
            Zone::AlmostTooLoud => "mid",
            Zone::TooLoud => "high",
        }
    }
}

const ZONES: [Zone; 4] = [Zone::Low, Zone::Good, Zone::AlmostTooLoud, Zone::TooLoud];

/// What the meter shows, from the readings so far.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Shown {
    pub(crate) level_db: f64,
    pub(crate) held_db: f64,
    pub(crate) clipped: bool,
    pub(crate) zone: Zone,
}

/// The readings and the peak they hold. `None` at rest.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Reading {
    level_db: f64,
    /// The peak held, from `held_at` on, before it falls.
    peak_db: f64,
    held_at: Instant,
    clipped: bool,
}

impl Reading {
    pub(crate) fn first(peak: f32, now: Instant) -> Self {
        let level_db = level_db(peak);
        Reading {
            level_db,
            peak_db: level_db,
            held_at: now,
            clipped: peak >= CLIP_LEVEL,
        }
    }

    /// Where the tick is at `now`: the peak until [`PEAK_HOLD`] passed, then
    /// falling, never below the level.
    fn held_db(&self, now: Instant) -> f64 {
        let falling = now
            .saturating_duration_since(self.held_at)
            .saturating_sub(PEAK_HOLD);
        (self.peak_db - PEAK_FALL_DB_PER_SECOND * falling.as_secs_f64()).max(self.level_db)
    }

    /// Take the reading `peak`, a linear peak, at `now`. One at or above
    /// the tick is held from now, and it alone decides the clip's red: a
    /// tick that fell onto the level rides it.
    pub(crate) fn take(&mut self, peak: f32, now: Instant) {
        self.level_db = level_db(peak);
        if self.level_db >= self.held_db(now) {
            self.peak_db = self.level_db;
            self.held_at = now;
            self.clipped = peak >= CLIP_LEVEL;
        }
    }

    pub(crate) fn shown(&self, now: Instant) -> Shown {
        let held_db = self.held_db(now);
        Shown {
            level_db: self.level_db,
            held_db,
            clipped: self.clipped,
            zone: Zone::of(held_db),
        }
    }
}

/// A linear peak in dB, from [`FLOOR_DB`] up.
fn level_db(peak: f32) -> f64 {
    f64::from(peak_dbfs(peak)).max(FLOOR_DB)
}

/// Where `db` falls along the track, 0 to 1.
pub(crate) fn fraction(db: f64) -> f32 {
    ((db - FLOOR_DB) / -FLOOR_DB).clamp(0.0, 1.0) as f32
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Meter {
        pub(super) size: Cell<Size>,
        pub(super) word: RefCell<Option<gtk::Label>>,
        /// Children never drawn, whose CSS color is the fill's and the
        /// clipped tick's.
        pub(super) fill: RefCell<Option<gtk::Box>>,
        pub(super) clip: RefCell<Option<gtk::Box>>,
        pub(super) reading: Cell<Option<Reading>>,
        pub(super) shown: Cell<Option<Shown>>,
        /// The word at rest.
        pub(super) rest: RefCell<String>,
        /// It meters sound that plays, not a microphone.
        pub(super) played: Cell<bool>,
        /// The scale under a segmented meter, at [`SCALE_DB`].
        pub(super) marks: RefCell<Vec<gtk::Label>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Meter {
        const NAME: &'static str = "BigSoundLevelMeter";
        type Type = super::Meter;
        type ParentType = gtk::Widget;
        // GTK exposes a value to AT-SPI only from an accessible range.
        type Interfaces = (gtk::AccessibleRange,);

        fn class_init(class: &mut Self::Class) {
            class.set_css_name("levelmeter");
            class.set_accessible_role(gtk::AccessibleRole::Meter);
        }
    }

    impl ObjectImpl for Meter {
        fn constructed(&self) {
            self.parent_constructed();
            let meter = self.obj();
            let swatch = |class: &str| {
                let swatch = gtk::Box::builder()
                    .css_classes([class])
                    .can_target(false)
                    .accessible_role(gtk::AccessibleRole::Presentation)
                    .build();
                swatch.set_parent(&*meter);
                swatch
            };
            self.fill.replace(Some(swatch("fill")));
            self.clip.replace(Some(swatch("clip")));
            // The meter's value text already says the word.
            let word = gtk::Label::builder()
                .accessible_role(gtk::AccessibleRole::Presentation)
                .build();
            word.set_parent(&*meter);
            self.word.replace(Some(word));
            meter.update_property(&[
                gtk::accessible::Property::ValueMin(FLOOR_DB),
                gtk::accessible::Property::ValueMax(0.0),
            ]);
        }

        fn dispose(&self) {
            for child in [
                self.word.take().map(Cast::upcast::<gtk::Widget>),
                self.fill.take().map(Cast::upcast),
                self.clip.take().map(Cast::upcast),
            ]
            .into_iter()
            .flatten()
            {
                child.unparent();
            }
            for mark in self.marks.take() {
                mark.unparent();
            }
        }
    }

    impl AccessibleImpl for Meter {}

    impl AccessibleRangeImpl for Meter {
        /// A meter shows a level; nobody sets one. A refusal is answered as
        /// done: GTK's bridge sends no reply for false, which aborts a client.
        fn set_current_value(&self, _value: f64) -> bool {
            true
        }
    }

    impl WidgetImpl for Meter {
        fn measure(&self, orientation: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            let band = self.size.get().thickness() + 2 * OVERHANG;
            let (word_width, word_height) = self.word_size();
            let marks_height = self.marks_height();
            let size = match (self.size.get(), orientation) {
                (Size::Segments, gtk::Orientation::Horizontal) => SEGMENTS as i32 * SEGMENT_WIDTH,
                (Size::Segments, _) => self.size.get().thickness() + GAP_UNDER + marks_height,
                (Size::Card, gtk::Orientation::Horizontal) => MIN_TRACK.max(word_width),
                (Size::Card, _) => band + GAP_UNDER + word_height,
                (_, gtk::Orientation::Horizontal) => MIN_TRACK + GAP + word_width,
                (_, _) => band.max(word_height),
            };
            (size, size, -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, _baseline: i32) {
            let (word_width, word_height) = self.word_size();
            let band = self.size.get().thickness() + 2 * OVERHANG;
            if self.size.get() == Size::Segments {
                self.place_marks(width);
            }
            if let Some(word) = self
                .word
                .borrow()
                .as_ref()
                .filter(|_| self.size.get() != Size::Segments)
            {
                let place = match self.size.get() {
                    Size::Card => gtk::Allocation::new(0, band + GAP_UNDER, width, word_height),
                    _ => gtk::Allocation::new(
                        width - word_width,
                        (height - word_height) / 2,
                        word_width,
                        word_height,
                    ),
                };
                word.size_allocate(&place, -1);
            }
            for swatch in [&self.fill, &self.clip] {
                if let Some(swatch) = swatch.borrow().as_ref() {
                    swatch.size_allocate(&gtk::Allocation::new(0, 0, 0, 0), -1);
                }
            }
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            if self.size.get() == Size::Segments {
                self.snapshot_segments(snapshot);
                return;
            }
            let meter = self.obj();
            let track = self.track();
            let radius = track.height() / 2.0;
            let foreground = meter.color();
            let groove = foreground.with_alpha(foreground.alpha() * 0.1);
            let rounded = |rect: gtk::graphene::Rect| gsk::RoundedRect::from_rect(rect, radius);
            snapshot.push_rounded_clip(&rounded(track));
            snapshot.append_color(&groove, &track);
            snapshot.pop();
            if let Some(shown) = self.shown.get() {
                let filled = track.width() * fraction(shown.level_db);
                if filled > 0.0 {
                    let fill =
                        gtk::graphene::Rect::new(track.x(), track.y(), filled, track.height());
                    let color = self.fill.borrow().as_ref().map(WidgetExt::color);
                    snapshot.push_rounded_clip(&rounded(fill));
                    snapshot.append_color(&color.unwrap_or(foreground), &fill);
                    snapshot.pop();
                }
                let x = track.x() + track.width() * fraction(shown.held_db) - TICK_WIDTH / 2.0;
                let tick = gtk::graphene::Rect::new(
                    x.clamp(track.x(), track.x() + track.width() - TICK_WIDTH),
                    track.y() - OVERHANG as f32,
                    TICK_WIDTH,
                    track.height() + 2.0 * OVERHANG as f32,
                );
                let color = if shown.clipped {
                    self.clip
                        .borrow()
                        .as_ref()
                        .map_or(foreground, WidgetExt::color)
                } else {
                    foreground.with_alpha(foreground.alpha() * 0.55)
                };
                snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(tick, TICK_WIDTH / 2.0));
                snapshot.append_color(&color, &tick);
                snapshot.pop();
            }
            if let Some(word) = self.word.borrow().as_ref() {
                meter.snapshot_child(word, snapshot);
            }
        }
    }

    impl Meter {
        /// The blocks, lit up to the level, the one at the held peak half
        /// lit, and the scale under them.
        fn snapshot_segments(&self, snapshot: &gtk::Snapshot) {
            let meter = self.obj();
            let foreground = meter.color();
            let groove = foreground.with_alpha(foreground.alpha() * 0.12);
            let fill = self
                .fill
                .borrow()
                .as_ref()
                .map_or(foreground, WidgetExt::color);
            let clip = self
                .clip
                .borrow()
                .as_ref()
                .map_or(foreground, WidgetExt::color);
            let height = self.size.get().thickness() as f32;
            let count = SEGMENTS as f32;
            let width = ((meter.width() as f32 - SEGMENT_GAP * (count - 1.0)) / count).max(1.0);
            let shown = self.shown.get();
            // A block is lit once the level passes its start.
            let reached = |db: f64| (fraction(db) * count).ceil() as usize;
            let lit = shown.map_or(0, |shown| reached(shown.level_db));
            let held = shown.map_or(0, |shown| reached(shown.held_db));
            for index in 0..SEGMENTS {
                let x = index as f32 * (width + SEGMENT_GAP);
                let block = gtk::graphene::Rect::new(x, 0.0, width, height);
                let color = if index < lit {
                    fill
                } else if index + 1 == held {
                    let peak = if shown.is_some_and(|shown| shown.clipped) {
                        clip
                    } else {
                        fill
                    };
                    peak.with_alpha(peak.alpha() * 0.55)
                } else {
                    groove
                };
                snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(block, 2.0));
                snapshot.append_color(&color, &block);
                snapshot.pop();
            }
            for mark in self.marks.borrow().iter() {
                meter.snapshot_child(mark, snapshot);
            }
        }

        /// The scale's height, nothing without one.
        fn marks_height(&self) -> i32 {
            self.marks
                .borrow()
                .iter()
                .map(|mark| mark.measure(gtk::Orientation::Vertical, -1).1)
                .max()
                .unwrap_or(0)
        }

        /// Each level of the scale under where its block ends, the last one
        /// against the right edge.
        fn place_marks(&self, width: i32) {
            let top = self.size.get().thickness() + GAP_UNDER;
            let height = self.marks_height();
            for (mark, db) in self.marks.borrow().iter().zip(SCALE_DB) {
                let (_, natural, _, _) = mark.measure(gtk::Orientation::Horizontal, -1);
                let end = (width as f32 * fraction(f64::from(db))) as i32;
                let x = (end - natural).clamp(0, (width - natural).max(0));
                mark.size_allocate(&gtk::Allocation::new(x, top, natural, height), -1);
            }
        }

        /// The word's room: as wide as the widest word it can say, so the
        /// track keeps its length as the word changes.
        fn word_size(&self) -> (i32, i32) {
            let word = self.word.borrow();
            let Some(word) = word.as_ref() else {
                return (0, 0);
            };
            let rest = self.rest.borrow();
            let width = ZONES
                .iter()
                .map(|zone| zone.word())
                .chain(std::iter::once(rest.clone()))
                .map(|text| word.create_pango_layout(Some(&text)).pixel_size().0)
                .max()
                .unwrap_or_default();
            let (_, height, _, _) = word.measure(gtk::Orientation::Vertical, -1);
            (width, height)
        }

        /// The track's rectangle, without the tick's overhang.
        fn track(&self) -> gtk::graphene::Rect {
            let meter = self.obj();
            let (width, height) = (meter.width(), meter.height());
            let thickness = self.size.get().thickness();
            let (length, top) = match self.size.get() {
                Size::Card => (width, OVERHANG),
                // The room `size_allocate` gave it, so a frame lays no word out again.
                _ => {
                    let word = self.word.borrow().as_ref().map_or(0, WidgetExt::width);
                    (width - word - GAP, (height - thickness) / 2)
                }
            };
            gtk::graphene::Rect::new(0.0, top as f32, length.max(0) as f32, thickness as f32)
        }
    }
}

glib::wrapper! {
    /// See the module's documentation.
    pub struct Meter(ObjectSubclass<imp::Meter>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::AccessibleRange, gtk::Buildable, gtk::ConstraintTarget;
}

impl Meter {
    /// A meter of `size` at rest, saying `rest`.
    pub fn new(size: Size, rest: &str) -> Self {
        let meter: Meter = glib::Object::new();
        meter.imp().size.set(size);
        meter.add_css_class(size.class());
        if size == Size::Segments {
            let marks = SCALE_DB.map(|db| {
                let mark = gtk::Label::builder()
                    // The unit once: four of them touch each other in large text.
                    .label(if db == 0 {
                        "0 dB".to_owned()
                    } else {
                        db.to_string()
                    })
                    .css_classes(["meter-scale"])
                    .accessible_role(gtk::AccessibleRole::Presentation)
                    .build();
                mark.set_parent(&meter);
                mark
            });
            meter.imp().marks.replace(marks.to_vec());
            if let Some(word) = meter.imp().word.borrow().as_ref() {
                word.set_visible(false);
            }
        }
        if let Some(word) = meter.imp().word.borrow().as_ref() {
            word.set_xalign(if size == Size::Card { 0.0 } else { 1.0 });
        }
        meter.rest(rest);
        meter
    }

    /// A meter of sound that plays (see [`Zone::of_played`]), of `size`
    /// at rest, saying `rest`.
    pub fn of_played(size: Size, rest: &str) -> Self {
        let meter = Self::new(size, rest);
        meter.set_played(true);
        meter
    }

    /// Whether it meters sound that plays (see [`Zone::of_played`]) or
    /// sound recorded, from the next reading.
    pub fn set_played(&self, played: bool) {
        self.imp().played.set(played);
        if played {
            self.add_css_class("played");
        } else {
            self.remove_css_class("played");
        }
    }

    /// No sound to show: the track empty and `word`, which says why.
    pub fn rest(&self, word: &str) {
        let imp = self.imp();
        let unchanged = imp.reading.get().is_none() && *imp.rest.borrow() == word;
        if unchanged && self.has_css_class("rest") {
            return;
        }
        imp.reading.set(None);
        imp.shown.set(None);
        if *imp.rest.borrow() != word {
            imp.rest.replace(word.to_owned());
            self.queue_resize();
        }
        self.set_classes(None);
        self.say(word, FLOOR_DB);
        self.queue_draw();
    }

    /// A reading of the sound, as a linear peak.
    pub fn take(&self, peak: f32) {
        self.take_at(peak, Instant::now());
    }

    fn take_at(&self, peak: f32, now: Instant) {
        let imp = self.imp();
        let reading = match imp.reading.get() {
            Some(mut reading) => {
                reading.take(peak, now);
                reading
            }
            None => Reading::first(peak, now),
        };
        imp.reading.set(Some(reading));
        let mut shown = reading.shown(now);
        if imp.played.get() {
            shown.zone = Zone::of_played(shown.held_db, shown.clipped);
        }
        let before = imp.shown.replace(Some(shown));
        if before == Some(shown) {
            return;
        }
        if before.map(|before| before.zone) != Some(shown.zone) {
            self.set_classes(Some(shown.zone));
            self.say(&shown.zone.word(), shown.held_db.round());
        }
        self.queue_draw();
    }

    /// What the level means now, or why it rests: the word a segmented
    /// meter leaves to its owner to show.
    pub fn word(&self) -> String {
        self.imp()
            .word
            .borrow()
            .as_ref()
            .map(|word| word.label().to_string())
            .unwrap_or_default()
    }

    /// Whether the peak held says "Too loud".
    pub fn too_loud(&self) -> bool {
        self.imp()
            .shown
            .get()
            .is_some_and(|shown| shown.zone == Zone::TooLoud)
    }

    /// The zone's class, or `rest`, on the meter.
    fn set_classes(&self, zone: Option<Zone>) {
        for each in ZONES {
            crate::processing::set_class(self, each.class(), zone == Some(each));
        }
        crate::processing::set_class(self, "rest", zone.is_none());
    }

    fn say(&self, word: &str, db: f64) {
        if let Some(label) = self.imp().word.borrow().as_ref() {
            label.set_label(word);
        }
        self.update_property(&[
            gtk::accessible::Property::ValueNow(db),
            gtk::accessible::Property::ValueText(word),
            // GTK 4.24 gives AT-SPI no value text: the description says it.
            gtk::accessible::Property::Description(word),
        ]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// The linear peak of `db` dBFS.
    fn linear(db: f64) -> f32 {
        10f64.powf(db / 20.0) as f32
    }

    /// The thresholds of the meter the owner approved: above −3 dB too loud,
    /// above −6 almost, under −42 low.
    #[test]
    fn zones_by_held_level() {
        let cases = [
            (-60.0, Zone::Low),
            (-42.5, Zone::Low),
            (-42.0, Zone::Good),
            (-23.6, Zone::Good),
            (-6.0, Zone::Good),
            (-5.9, Zone::AlmostTooLoud),
            (-3.0, Zone::AlmostTooLoud),
            (-2.9, Zone::TooLoud),
            (0.0, Zone::TooLoud),
        ];
        for (db, zone) in cases {
            assert_eq!(Zone::of(db), zone, "{db} dB");
        }
        // What plays: loud is no warning until it clips.
        let played = [
            (-60.0, false, Zone::Low),
            (-6.0, false, Zone::Good),
            (-0.5, false, Zone::Good),
            (0.0, true, Zone::TooLoud),
        ];
        for (db, clipped, zone) in played {
            assert_eq!(
                Zone::of_played(db, clipped),
                zone,
                "{db} dB, clipped {clipped}"
            );
        }
    }

    #[test]
    fn peak_holds_then_falls() {
        let start = Instant::now();
        let mut reading = Reading::first(linear(-10.0), start);
        reading.take(linear(-30.0), start + Duration::from_millis(500));
        let shown = reading.shown(start + Duration::from_millis(500));
        assert!((shown.held_db + 10.0).abs() < 0.01, "{shown:?}");
        assert!((shown.level_db + 30.0).abs() < 0.01, "{shown:?}");
        // Half a second past the hold, the tick fell 10 dB.
        let later = start + PEAK_HOLD + Duration::from_millis(500);
        reading.take(linear(-30.0), later);
        assert!((reading.shown(later).held_db + 20.0).abs() < 0.01);
    }

    /// Once the tick reached the level, a steady reading shows the same:
    /// nothing to draw, so a silent device costs nothing.
    #[test]
    fn fallen_tick_rests() {
        let start = Instant::now();
        let mut reading = Reading::first(linear(-6.0), start);
        let mut now = start;
        let mut shown = reading.shown(now);
        for _ in 0..200 {
            now += Duration::from_millis(40);
            reading.take(0.0, now);
            shown = reading.shown(now);
        }
        assert_eq!(shown.held_db, FLOOR_DB);
        now += Duration::from_millis(40);
        reading.take(0.0, now);
        assert_eq!(reading.shown(now), shown);
    }

    #[test]
    fn clip_reddens_until_fallen() {
        let start = Instant::now();
        let mut reading = Reading::first(1.0, start);
        assert!(reading.shown(start).clipped);
        let soon = start + Duration::from_secs(1);
        reading.take(linear(-20.0), soon);
        assert!(reading.shown(soon).clipped, "red while the peak holds");
        let fallen = start + PEAK_HOLD + Duration::from_secs(2);
        reading.take(linear(-20.0), fallen);
        let shown = reading.shown(fallen);
        assert!(!shown.clipped, "{shown:?}");
        assert!((shown.held_db + 20.0).abs() < 0.01);
    }
}
