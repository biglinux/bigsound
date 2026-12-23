//! One ear's hearing adjustment as the equalizer draws its points: the
//! curve through six points at the test's tones, from −20 to +20 dB, the
//! vertical axis in words, the tones by name under it. A point moves only
//! up and down: dragged, or with the arrows once it has the focus, Left and
//! Right choosing its neighbor. A point the person changed is filled, with
//! a dash at the test's value; one the test got no sure answer for has a
//! dashed ring. Each point is a slider to assistive technology.
use crate::eq_graph::{Align, caption, line, write};
use crate::hearing_test::band_name;
use crate::tr;
use big_eq::parametric::Response;
use bigsound_core::correction::{HEARING_GAIN_LIMIT, HEARING_HZ, hearing_bands};
use gtk::gdk::RGBA;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{glib, graphene, gsk};
use libadwaita as adw;
use std::cell::{Cell, RefCell};

/// Room around the plot: the tones under it, the numbers above the highest
/// point; the axis words take a column of their own on the right.
const LEFT: f32 = 8.0;
const TOP: f32 = 22.0;
const BOTTOM: f32 = 44.0;
/// Between the plot and the axis words.
const GUTTER: f32 = 8.0;
/// A point's radius, the equalizer's handle.
const POINT: f32 = 9.0;
/// How far the pointer moves, in pixels, before a press on a point drags it.
const DRAG_START: f64 = 3.0;
const RANGE: f32 = HEARING_GAIN_LIMIT as f32;
const SHORT: [&str; 6] = ["250", "500", "1k", "2k", "4k", "8k"];

/// How each point is marked.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Marks {
    /// The person changed it: the test's value, for the dash.
    pub test_db: Option<f64>,
    /// The test got no sure answer here.
    pub unsure: bool,
}

type Changed = Box<dyn Fn(usize, f64)>;
type Chosen = Box<dyn Fn(usize)>;

/// A point: a slider to assistive technology, drawn by the graph.
mod point {
    use super::*;

    #[derive(Default)]
    pub struct Point {
        pub(super) index: Cell<usize>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Point {
        const NAME: &'static str = "BigSoundEarPoint";
        type Type = super::Point;
        type ParentType = gtk::Widget;
        // GTK exposes a value to AT-SPI only from an accessible range.
        type Interfaces = (gtk::AccessibleRange,);

        fn class_init(class: &mut Self::Class) {
            class.set_css_name("earpoint");
            class.set_accessible_role(gtk::AccessibleRole::Slider);
        }
    }

    impl ObjectImpl for Point {}
    impl WidgetImpl for Point {}
    impl AccessibleImpl for Point {}

    impl AccessibleRangeImpl for Point {
        /// Assistive technology moves the point as the arrows do.
        fn set_current_value(&self, value: f64) -> bool {
            let Some(graph) = self.obj().parent().and_downcast::<super::EarGraph>() else {
                return false;
            };
            graph.change(self.index.get(), value.round());
            // A refusal is answered as done, the value left as it was: GTK's
            // bridge sends no reply for false, which aborts a client.
            true
        }
    }
}

glib::wrapper! {
    pub struct Point(ObjectSubclass<point::Point>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::AccessibleRange, gtk::Buildable, gtk::ConstraintTarget;
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct EarGraph {
        pub(super) gains: RefCell<[f64; 6]>,
        pub(super) marks: RefCell<[Marks; 6]>,
        pub(super) chosen: Cell<Option<usize>>,
        /// Dimmed: compared without the adjustment, or turned off.
        pub(super) dimmed: Cell<bool>,
        pub(super) ear: RefCell<String>,
        pub(super) points: RefCell<Vec<super::Point>>,
        pub(super) dragging: Cell<Option<(usize, f64)>>,
        pub(super) on_changed: RefCell<Option<Changed>>,
        pub(super) on_chosen: RefCell<Option<Chosen>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for EarGraph {
        const NAME: &'static str = "BigSoundEarGraph";
        type Type = super::EarGraph;
        type ParentType = gtk::Widget;

        fn class_init(class: &mut Self::Class) {
            class.set_css_name("eargraph");
            class.set_accessible_role(gtk::AccessibleRole::Group);
        }
    }

    impl ObjectImpl for EarGraph {
        fn dispose(&self) {
            for point in self.points.take() {
                point.unparent();
            }
        }
    }

    impl WidgetImpl for EarGraph {
        fn measure(&self, orientation: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            match orientation {
                gtk::Orientation::Horizontal => (260, 320, -1, -1),
                _ => (150, 150, -1, -1),
            }
        }

        fn size_allocate(&self, width: i32, height: i32, _baseline: i32) {
            self.obj().place_points(width as f32, height as f32);
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let graph = self.obj();
            graph.draw(snapshot);
            for point in self.points.borrow().iter() {
                graph.snapshot_child(point, snapshot);
            }
        }
    }
}

glib::wrapper! {
    /// See the module's documentation.
    pub struct EarGraph(ObjectSubclass<imp::EarGraph>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

/// Where the plot sits: left, top, width, height.
#[derive(Clone, Copy)]
struct Plot {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

impl Plot {
    /// The plot in a graph `width` by `height`, `words` wide on its right.
    fn of(width: f32, height: f32, words: f32) -> Self {
        Plot {
            x: LEFT,
            y: TOP,
            width: (width - LEFT - GUTTER - words).max(1.0),
            height: (height - TOP - BOTTOM).max(1.0),
        }
    }

    /// Where band `band`'s point sits across, a log scale from 250 Hz to
    /// 8 kHz with half a step of room at each end.
    fn x_of_band(self, band: f32) -> f32 {
        self.x + self.width * (band + 0.5) / 6.0
    }

    fn hz_at(self, x: f32) -> f32 {
        let band = (x - self.x) / self.width * 6.0 - 0.5;
        HEARING_HZ[0] as f32 * 2f32.powf(band)
    }

    fn y_of(self, db: f32) -> f32 {
        self.y + self.height * (RANGE - db.clamp(-RANGE, RANGE)) / (2.0 * RANGE)
    }
}

/// A gain in whole decibels, as the graph's numbers and the hand's steps
/// go: "+4 dB".
pub(crate) fn gain_text(db: f64) -> String {
    let whole = crate::controls::decimal(db.round(), 0);
    let signed = if db.round() > 0.0 {
        format!("+{whole}")
    } else {
        whole
    };
    crate::controls::with_unit(&signed, crate::controls::Unit::Db)
}

/// A gain in words first, the number after: "Mais forte (+4 dB)".
pub fn size_text(db: f64) -> String {
    let size = db.abs();
    let words = if size < 0.5 {
        return tr("Same (0 dB)");
    } else if db > 0.0 {
        if size <= 3.0 {
            tr("A little stronger")
        } else if size < 10.0 {
            tr("Stronger")
        } else {
            tr("Much stronger")
        }
    } else if size <= 3.0 {
        tr("A little weaker")
    } else if size < 10.0 {
        tr("Weaker")
    } else {
        tr("Much weaker")
    };
    format!("{words} ({})", gain_text(db))
}

impl EarGraph {
    /// The graph of `ear`, named as the person reads it.
    pub fn new(ear: &str) -> Self {
        let graph: Self = glib::Object::new();
        graph.imp().ear.replace(ear.to_owned());
        graph.update_property(&[gtk::accessible::Property::Label(ear)]);
        let points: Vec<Point> = (0..6).map(|index| graph.point(index)).collect();
        graph.imp().points.replace(points);
        graph.connect_drag();
        graph.show_points();
        graph
    }

    fn point(&self, index: usize) -> Point {
        let point: Point = glib::Object::new();
        point.imp().index.set(index);
        // One point of the graph is in the Tab order; the arrows reach the rest.
        point.set_focusable(index == 0);
        point.set_parent(self);
        let click = gtk::GestureClick::new();
        let weak = self.downgrade();
        click.connect_pressed(move |_, _, _, _| {
            if let Some(graph) = weak.upgrade() {
                graph.focus_point(index);
                graph.choose(index);
            }
        });
        point.add_controller(click);
        let keys = gtk::EventControllerKey::new();
        let weak = self.downgrade();
        keys.connect_key_pressed(move |_, key, _, _| {
            let Some(graph) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let gain = graph.imp().gains.borrow()[index];
            match key {
                gtk::gdk::Key::Up => {
                    graph.change(index, gain + 1.0);
                }
                gtk::gdk::Key::Down => {
                    graph.change(index, gain - 1.0);
                }
                gtk::gdk::Key::Left if index > 0 => graph.focus_point(index - 1),
                gtk::gdk::Key::Right if index < 5 => graph.focus_point(index + 1),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        point.add_controller(keys);
        let focus = gtk::EventControllerFocus::new();
        let weak = self.downgrade();
        focus.connect_enter(move |_| {
            if let Some(graph) = weak.upgrade() {
                graph.choose(index);
            }
        });
        point.add_controller(focus);
        point
    }

    fn focus_point(&self, index: usize) {
        let points = self.imp().points.borrow().clone();
        let Some(point) = points.get(index) else {
            return;
        };
        point.set_focusable(true);
        point.grab_focus();
        for other in points.iter().filter(|other| *other != point) {
            other.set_focusable(false);
        }
    }

    fn connect_drag(&self) {
        let drag = gtk::GestureDrag::new();
        let weak = self.downgrade();
        drag.connect_drag_begin(move |_, x, y| {
            let Some(graph) = weak.upgrade() else {
                return;
            };
            if graph.imp().dimmed.get() {
                return;
            }
            let plot = graph.plot();
            let gains = *graph.imp().gains.borrow();
            let near = (0..6).min_by(|a, b| {
                let distance = |band: usize| {
                    let dx = plot.x_of_band(band as f32) - x as f32;
                    let dy = plot.y_of(gains[band] as f32) - y as f32;
                    dx * dx + dy * dy
                };
                distance(*a).total_cmp(&distance(*b))
            });
            if let Some(band) = near
                && (plot.x_of_band(band as f32) - x as f32).abs() <= 2.0 * POINT
            {
                graph.imp().dragging.set(Some((band, gains[band])));
                graph.choose(band);
            }
        });
        let weak = self.downgrade();
        drag.connect_drag_update(move |_, _, dy| {
            let Some(graph) = weak.upgrade() else {
                return;
            };
            // A press that does not move leaves the point where it is; a
            // drag moves it in whole steps from there.
            if let Some((band, from)) = graph.imp().dragging.get()
                && dy.abs() >= DRAG_START
            {
                let plot = graph.plot();
                let moved = -f64::from(dy as f32 / plot.height * 2.0 * RANGE);
                graph.change(band, from + moved.round());
            }
        });
        let weak = self.downgrade();
        drag.connect_drag_end(move |_, _, _| {
            if let Some(graph) = weak.upgrade() {
                graph.imp().dragging.set(None);
            }
        });
        self.add_controller(drag);
    }

    /// Show `gains` with `marks`, a change from elsewhere: no callback runs.
    pub fn set(&self, gains: [f64; 6], marks: [Marks; 6]) {
        self.imp().gains.replace(gains);
        self.imp().marks.replace(marks);
        self.show_points();
        self.queue_allocate();
        self.queue_draw();
    }

    /// Dim the graph, and let no point move, while `dimmed`.
    pub fn set_dimmed(&self, dimmed: bool) {
        self.imp().dimmed.set(dimmed);
        for point in self.imp().points.borrow().iter() {
            point.set_sensitive(!dimmed);
        }
        self.queue_draw();
    }

    /// The point chosen, `None` while none is.
    pub fn chosen(&self) -> Option<usize> {
        self.imp().chosen.get()
    }

    /// Choose point `index`, or none.
    pub fn choose(&self, index: impl Into<Option<usize>>) {
        let index = index.into();
        if self.imp().chosen.replace(index) == index {
            return;
        }
        self.queue_draw();
        if let (Some(index), Some(chosen)) = (index, self.imp().on_chosen.borrow().as_ref()) {
            chosen(index);
        }
    }

    /// Move point `index` to `db`, within the limit, as the person's move;
    /// whether it moved. Nothing moves while the graph is dimmed.
    pub fn change(&self, index: usize, db: f64) -> bool {
        let db = db.clamp(-HEARING_GAIN_LIMIT, HEARING_GAIN_LIMIT);
        if self.imp().dimmed.get() || !db.is_finite() || self.imp().gains.borrow()[index] == db {
            return false;
        }
        self.imp().gains.borrow_mut()[index] = db;
        self.show_points();
        self.queue_allocate();
        self.queue_draw();
        if let Some(changed) = self.imp().on_changed.borrow().as_ref() {
            changed(index, db);
        }
        true
    }

    /// Run `changed` with each point the person moves.
    pub fn connect_changed(&self, changed: impl Fn(usize, f64) + 'static) {
        self.imp().on_changed.replace(Some(Box::new(changed)));
    }

    /// Run `chosen` with the point the person chooses.
    pub fn connect_chosen(&self, chosen: impl Fn(usize) + 'static) {
        self.imp().on_chosen.replace(Some(Box::new(chosen)));
    }

    /// Each point's value and name to assistive technology.
    fn show_points(&self) {
        let gains = *self.imp().gains.borrow();
        let ear = self.imp().ear.borrow().clone();
        for (band, point) in self.imp().points.borrow().iter().enumerate() {
            let gain = gains[band];
            point.update_property(&[
                gtk::accessible::Property::Label(&format!("{ear}, {}", band_name(band))),
                gtk::accessible::Property::ValueMin(-HEARING_GAIN_LIMIT),
                gtk::accessible::Property::ValueMax(HEARING_GAIN_LIMIT),
                gtk::accessible::Property::ValueNow(gain),
                gtk::accessible::Property::ValueText(&size_text(gain)),
            ]);
        }
    }

    /// The axis words, top to bottom, at the values they stand for.
    fn axis_words() -> [(f32, String); 3] {
        [
            (RANGE, tr("stronger")),
            (0.0, tr("same")),
            (-RANGE, tr("weaker")),
        ]
    }

    /// The plot in `width` by `height`, beside the column of its axis words.
    fn plot_in(&self, width: f32, height: f32) -> Plot {
        let words = Self::axis_words()
            .iter()
            .map(|(_, word)| caption(self, word).pixel_size().0)
            .max()
            .unwrap_or(0);
        Plot::of(width, height, words as f32)
    }

    fn plot(&self) -> Plot {
        self.plot_in(self.width() as f32, self.height() as f32)
    }

    fn place_points(&self, width: f32, height: f32) {
        let plot = self.plot_in(width, height);
        let gains = *self.imp().gains.borrow();
        let size = (2.0 * POINT + 4.0) as i32;
        for (band, point) in self.imp().points.borrow().iter().enumerate() {
            let x = plot.x_of_band(band as f32) - size as f32 / 2.0;
            let y = plot.y_of(gains[band] as f32) - size as f32 / 2.0;
            let place = gsk::Transform::new().translate(&graphene::Point::new(x, y));
            point.allocate(size, size, -1, Some(place));
        }
    }

    fn draw(&self, snapshot: &gtk::Snapshot) {
        let plot = self.plot();
        let dimmed = self.imp().dimmed.get();
        let ink = self.color();
        let ink = if dimmed {
            ink.with_alpha(ink.alpha() * 0.55)
        } else {
            ink
        };
        let accent = adw::StyleManager::default().accent_color_rgba();
        let curve_ink = if dimmed { ink } else { accent };
        let faint = ink.with_alpha(ink.alpha() * 0.12);
        let label = ink.with_alpha(ink.alpha() * 0.65);
        let words_x = plot.x + plot.width + GUTTER;
        for (db, word) in Self::axis_words() {
            let y = plot.y_of(db);
            line(snapshot, (plot.x, y), (plot.x + plot.width, y), &faint);
            write(self, snapshot, (words_x, y), &word, &label, Align::Start);
        }
        let under = plot.y + plot.height + 12.0;
        for (band, text) in SHORT.iter().enumerate() {
            write(
                self,
                snapshot,
                (plot.x_of_band(band as f32), under),
                text,
                &label,
                Align::Center,
            );
        }
        let words = [
            (gettextrs::pgettext("ear graph", "bass"), 0.5),
            (gettextrs::pgettext("ear graph", "voice"), 2.5),
            (gettextrs::pgettext("ear graph", "treble"), 4.5),
        ];
        for (word, band) in words {
            write(
                self,
                snapshot,
                (plot.x_of_band(band), under + 18.0),
                &word,
                &ink,
                Align::Center,
            );
        }
        let gains = *self.imp().gains.borrow();
        let response = Response::new(48_000.0, 0.0, &hearing_bands(&gains));
        let path = gsk::PathBuilder::new();
        let steps = (plot.width / 2.0).ceil().max(2.0) as u32;
        for step in 0..=steps {
            let x = plot.x + plot.width * step as f32 / steps as f32;
            let y = plot.y_of(response.db_at(plot.hz_at(x)) as f32);
            if step == 0 {
                path.move_to(x, y);
            } else {
                path.line_to(x, y);
            }
        }
        snapshot.append_stroke(&path.to_path(), &gsk::Stroke::new(2.0), &curve_ink);
        let marks = *self.imp().marks.borrow();
        let chosen = self.imp().chosen.get();
        let surface = if adw::StyleManager::default().is_dark() {
            RGBA::new(0.14, 0.14, 0.16, 1.0)
        } else {
            RGBA::WHITE
        };
        for band in 0..6 {
            let center =
                graphene::Point::new(plot.x_of_band(band as f32), plot.y_of(gains[band] as f32));
            if let Some(test_db) = marks[band].test_db {
                let y = plot.y_of(test_db as f32);
                line(
                    snapshot,
                    (center.x() - 9.0, y),
                    (center.x() + 9.0, y),
                    &label,
                );
            }
            let circle = gsk::PathBuilder::new();
            circle.add_circle(&center, POINT);
            let circle = circle.to_path();
            // As the equalizer draws its handles: a flat point faint, a
            // changed one edged in the accent, the chosen one filled with it.
            // A hand change fills in the text color, apart from the choice.
            let flat = gains[band].abs() < 0.5;
            let hand = marks[band].test_db.is_some();
            let (fill, edge) = if chosen == Some(band) && !dimmed {
                (accent, accent)
            } else if hand {
                (ink.with_alpha(ink.alpha() * 0.6), ink)
            } else if flat || dimmed {
                (surface, ink.with_alpha(ink.alpha() * 0.4))
            } else {
                (surface, accent)
            };
            snapshot.append_fill(&circle, gsk::FillRule::Winding, &fill);
            let stroke = gsk::Stroke::new(1.5);
            if marks[band].unsure {
                stroke.set_dash(&[3.0, 3.0]);
            }
            snapshot.append_stroke(&circle, &stroke, &edge);
            if gains[band].abs() >= 0.5 {
                let top = test_db_top(gains[band], marks[band].test_db);
                let number = format!("{:+.0}", gains[band]).replace('-', "\u{2212}");
                write(
                    self,
                    snapshot,
                    (center.x(), plot.y_of(top as f32) - POINT - 8.0),
                    &number,
                    &label,
                    Align::Center,
                );
            }
        }
    }
}

/// The higher of a point's value and its test value, where its number goes.
fn test_db_top(gain: f64, test_db: Option<f64>) -> f64 {
    test_db.map_or(gain, |test| test.max(gain))
}
