//! The graph of a parametric equalizer: the sum of its points' filters as a
//! curve over a grid in dB and hertz, the live spectrum of what comes out
//! behind it, and a handle for each point.
//!
//! A handle moves its point: across in frequency, up and down in gain;
//! the scroll wheel over it, or a pinch, widens or narrows it; a double
//! click puts its gain back to 0 dB. Each handle is a slider to assistive
//! technology, and one of them, the chosen point's, takes the keyboard
//! focus: the arrows move it, Page Up and Page Down change its width, Ctrl
//! with Left or Right chooses the point before or after it in frequency,
//! Delete puts its gain back to 0 dB, and Shift makes each step finer.
//!
//! The grid, the spectrum and the curve are layers of their own, so a
//! spectrum reading, about 25 a second, redraws the spectrum alone, and
//! the curve's response is computed only when a point or the size changes.
use crate::controls::{Unit, decimal, with_unit};
use crate::tr;
use big_eq::POINTS;
use big_eq::parametric::{Band, Kind, Response};
use bigsound_audio::{SPECTRUM_BANDS, SPECTRUM_HIGH_HZ, SPECTRUM_LOW_HZ, spectrum_band_hz};
use gtk::gdk::RGBA;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{glib, graphene, gsk};
use libadwaita as adw;
use std::cell::{Cell, RefCell};
use std::time::Instant;

/// The values a point can take.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    /// The largest boost or cut, in dB.
    pub gain: f32,
    pub freq: (f32, f32),
    pub q: (f32, f32),
}

/// A drag of a point: which, the point when it began, where the pointer
/// was then in the graph's coordinates, and the axis' range, which holds
/// until the drag ends so the pointer keeps one scale.
#[derive(Clone, Copy)]
struct Drag {
    index: usize,
    start: Band,
    from: (f32, f32),
    range: f32,
}

/// The curve's points as drawn, and the plot's width and height then.
type Drawn = (f32, f32, Vec<(f32, f32)>);

/// What hears a point the person moves, and one they choose.
type Changed = Box<dyn Fn(usize, Band)>;
type Chosen = Box<dyn Fn(usize)>;
type Released = Box<dyn Fn()>;
type Limited = Box<dyn Fn(Option<usize>)>;

/// The least ratio between a point's frequency and its neighbors': a
/// twelfth of an octave, so no two points meet or cross.
const NEIGHBOR_SPACING: f32 = 1.059_463_1;

/// Halvings that find where a move stops short: nine leave a step under a
/// tenth of a dB across the whole ±20 dB.
const REACH_HALVINGS: usize = 9;

/// Decimal digits kept of a point's frequency in Hz, width and gain in dB.
pub const KEPT_DIGITS: (i32, i32, i32) = (0, 2, 1);

/// `value` to `digits` decimal digits.
fn round_to(value: f32, digits: i32) -> f32 {
    let scale = 10f32.powi(digits);
    (value * scale).round() / scale
}

/// Frequencies the axis samples the summed curve at, a log step apart, to
/// fit its range to it.
const RANGE_SAMPLES: u16 = 96;

/// The ends of the frequency axis, in Hz.
const AXIS_HZ: (f32, f32) = (20.0, 20_000.0);
/// The spectrum's scale: its floor at the bottom, full scale at the top.
pub const SPECTRUM_FLOOR_DB: f32 = -60.0;
/// Where the spectrum turns from green to yellow, and from yellow to red,
/// in dBFS of a band's power: the zones of a meter, which people who tune
/// sound know, for bands a tenth of an octave wide, where loud music reads
/// some 15 dB under its whole level.
const SPECTRUM_ZONES_DB: (f32, f32) = (-30.0, -18.0);
/// How fast a band falls once its sound has gone, in dB a second, as a
/// meter's bar falls: a reading rises at once.
const RELEASE_DB_PER_SECOND: f32 = 20.0;
/// How fast the held loudest of each band falls, in dB a second.
const HOLD_RELEASE_DB_PER_SECOND: f32 = 4.0;
/// While the sound distorts, the bands this close to the loudest where the
/// points boost at least [`BOOST_CAUSE_DB`] are marked red: there the
/// points cause it.
pub const HOT_RANGE_DB: f32 = 6.0;
/// The least the curve boosts a band for the points to be a cause of what
/// is too loud there, in dB.
pub const BOOST_CAUSE_DB: f64 = 1.0;
/// The zones' colors, soft so the curve stays in front: green, yellow, red.
const ZONE_COLORS: [RGBA; 3] = [
    RGBA::new(0.20, 0.69, 0.35, 0.45),
    RGBA::new(0.93, 0.76, 0.10, 0.5),
    RGBA::new(0.88, 0.22, 0.20, 0.55),
];
const LEFT: f32 = 40.0;
const RIGHT: f32 = 14.0;
const TOP: f32 = 12.0;
const BOTTOM: f32 = 24.0;
/// A handle's circle, and the square a press or touch takes it in.
const HANDLE: f32 = 9.0;
const HANDLE_TARGET: i32 = 36;
/// The lines across the frequencies; the decades among them are written.
const GRID_HZ: [f32; 9] = [
    50.0, 100.0, 200.0, 500.0, 1_000.0, 2_000.0, 5_000.0, 10_000.0, 20_000.0,
];
const WRITTEN_HZ: [f32; 3] = [100.0, 1_000.0, 10_000.0];
/// One semitone: a step of the arrows across.
const SEMITONE: f32 = 1.059_463_1;

/// A frequency as the axis and the numbers write it: "200 Hz", "1,5 kHz".
pub fn frequency_text(hz: f32) -> String {
    if hz < 1_000.0 {
        return with_unit(&decimal(f64::from(hz.round()), 0), Unit::Hz);
    }
    let khz = f64::from(hz) / 1_000.0;
    let digits = if khz < 10.0 { 1 } else { 0 };
    let khz = (khz * 10f64.powi(digits)).round() / 10f64.powi(digits);
    let digits = usize::from(khz.fract() != 0.0);
    with_unit(&decimal(khz, digits), Unit::KHz)
}

/// A point in words: "Point 3: 100 Hz, +2.0 dB, width 0.71".
fn point_text(index: usize, point: &Band) -> String {
    tr("Point {number}: {frequency}, {gain}, width {width}")
        .replace("{number}", &(index + 1).to_string())
        .replace("{frequency}", &frequency_text(point.freq_hz))
        .replace(
            "{gain}",
            &with_unit(&decimal(f64::from(point.gain_db), 1), Unit::Db),
        )
        .replace("{width}", &decimal(f64::from(point.q), 2))
}

/// Where the plot sits in a layer: left, top, width, height.
#[derive(Clone, Copy)]
struct Plot {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

impl Plot {
    fn of(width: f32, height: f32) -> Self {
        Plot {
            x: LEFT,
            y: TOP,
            width: (width - LEFT - RIGHT).max(1.0),
            height: (height - TOP - BOTTOM).max(1.0),
        }
    }

    fn x_of(self, hz: f32) -> f32 {
        let t = (hz / AXIS_HZ.0).ln() / (AXIS_HZ.1 / AXIS_HZ.0).ln();
        self.x + self.width * t
    }

    fn hz_at(self, x: f32) -> f32 {
        let t = ((x - self.x) / self.width).clamp(0.0, 1.0);
        AXIS_HZ.0 * (AXIS_HZ.1 / AXIS_HZ.0).powf(t)
    }

    fn y_of(self, db: f32, range: f32) -> f32 {
        self.y + self.height * (range - db) / (2.0 * range)
    }

    fn db_at(self, y: f32, range: f32) -> f32 {
        range - (y - self.y) / self.height * 2.0 * range
    }

    fn spectrum_y(self, db: f32) -> f32 {
        let t = ((db - SPECTRUM_FLOOR_DB) / -SPECTRUM_FLOOR_DB).clamp(0.0, 1.0);
        self.y + self.height * (1.0 - t)
    }
}

/// The spectrum as shown: each band's reading, falling as a meter's bar
/// falls, and its loudest held.
struct Spectrum {
    shown: [f32; SPECTRUM_BANDS],
    held: [f32; SPECTRUM_BANDS],
    at: Instant,
}

/// A layer of the graph: what `draw` paints over the whole graph, redrawn
/// only when its owner asks.
mod layer {
    use super::*;

    pub(super) type Draw = Box<dyn Fn(&gtk::Snapshot, f32, f32)>;

    #[derive(Default)]
    pub(crate) struct Layer {
        pub(super) draw: RefCell<Option<Draw>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Layer {
        const NAME: &'static str = "BigSoundEqLayer";
        type Type = super::Layer;
        type ParentType = gtk::Widget;

        fn class_init(class: &mut Self::Class) {
            // A drawing is no control: assistive technology skips it.
            class.set_accessible_role(gtk::AccessibleRole::Presentation);
        }
    }

    impl ObjectImpl for Layer {
        fn constructed(&self) {
            self.parent_constructed();
            // Presses reach the handles and the graph beneath.
            self.obj().set_can_target(false);
        }
    }

    impl WidgetImpl for Layer {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let layer = self.obj();
            if let Some(draw) = self.draw.borrow().as_ref() {
                draw(snapshot, layer.width() as f32, layer.height() as f32);
            }
        }
    }
}

glib::wrapper! {
    pub(crate) struct Layer(ObjectSubclass<layer::Layer>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Layer {
    fn new(draw: impl Fn(&gtk::Snapshot, f32, f32) + 'static) -> Self {
        let layer: Self = glib::Object::new();
        layer.imp().draw.replace(Some(Box::new(draw)));
        layer
    }
}

/// A point's handle: a slider to assistive technology, whose value is the
/// point's gain.
mod handle {
    use super::*;

    #[derive(Default)]
    pub(crate) struct Handle {
        pub(super) index: Cell<usize>,
        /// The point is the chosen one, filled with the accent.
        pub(super) chosen: Cell<bool>,
        /// The point is at 0 dB, drawn hollow.
        pub(super) flat: Cell<bool>,
        pub(super) hovered: Cell<bool>,
        /// The circle's radius while neither chosen nor hovered: smaller
        /// where a neighbor sits closer than two full circles.
        pub(super) radius: Cell<f32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Handle {
        const NAME: &'static str = "BigSoundEqHandle";
        type Type = super::Handle;
        type ParentType = gtk::Widget;
        // GTK exposes a value to AT-SPI only from an accessible range.
        type Interfaces = (gtk::AccessibleRange,);

        fn class_init(class: &mut Self::Class) {
            class.set_css_name("eqhandle");
            class.set_accessible_role(gtk::AccessibleRole::Slider);
        }
    }

    impl ObjectImpl for Handle {}

    impl WidgetImpl for Handle {
        /// A spot within reach of several handles belongs to the nearest.
        fn contains(&self, x: f64, y: f64) -> bool {
            let Some(graph) = self.obj().parent().and_downcast::<super::EqGraph>() else {
                return false;
            };
            let graph = graph.imp();
            let centers = graph.centers.borrow();
            let index = self.index.get();
            let Some(&(center_x, center_y)) = centers.get(index) else {
                return false;
            };
            let half = HANDLE_TARGET as f32 / 2.0;
            let at = (center_x - half + x as f32, center_y - half + y as f32);
            nearest(&centers, at, graph.chosen.get()) == Some(index)
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let handle = self.obj();
            let (width, height) = (handle.width() as f32, handle.height() as f32);
            let center = graphene::Point::new(width / 2.0, height / 2.0);
            let radius = if self.hovered.get() {
                HANDLE + 2.0
            } else if self.chosen.get() {
                HANDLE
            } else {
                self.radius.get()
            };
            let ink = handle.color();
            let accent = adw::StyleManager::default().accent_color_rgba();
            let surface = if adw::StyleManager::default().is_dark() {
                RGBA::new(0.14, 0.14, 0.16, 1.0)
            } else {
                RGBA::WHITE
            };
            let (fill, edge, number) = if self.chosen.get() {
                (accent, accent, RGBA::WHITE)
            } else if self.flat.get() {
                (
                    surface,
                    ink.with_alpha(ink.alpha() * 0.4),
                    ink.with_alpha(ink.alpha() * 0.7),
                )
            } else {
                (surface, accent, ink)
            };
            let circle = gsk::PathBuilder::new();
            circle.add_circle(&center, radius);
            let circle = circle.to_path();
            snapshot.append_fill(&circle, gsk::FillRule::Winding, &fill);
            snapshot.append_stroke(&circle, &gsk::Stroke::new(1.5), &edge);
            if handle.has_focus() {
                let ring = gsk::PathBuilder::new();
                ring.add_circle(&center, radius + 3.0);
                snapshot.append_stroke(&ring.to_path(), &gsk::Stroke::new(2.0), &accent);
            }
            // A smaller circle has no room for its number.
            if radius >= HANDLE {
                write(
                    &*handle,
                    snapshot,
                    (center.x(), center.y()),
                    &(self.index.get() + 1).to_string(),
                    &number,
                    Align::Center,
                );
            }
        }
    }

    impl AccessibleImpl for Handle {}

    impl AccessibleRangeImpl for Handle {
        /// Assistive technology sets the point's gain, as the arrows do.
        fn set_current_value(&self, value: f64) -> bool {
            let Some(graph) = self.obj().parent().and_downcast::<super::EqGraph>() else {
                return false;
            };
            let index = self.index.get();
            let Some(point) = graph.imp().points.borrow().get(index).copied() else {
                return false;
            };
            if graph.change(
                index,
                Band {
                    gain_db: value as f32,
                    ..point
                },
            ) {
                graph.released();
            } else {
                graph.limited_again(index);
            }
            // A refusal is answered as done, the value left as it was: GTK's
            // bridge sends no reply for false, which aborts a client.
            true
        }
    }
}

glib::wrapper! {
    pub(crate) struct Handle(ObjectSubclass<handle::Handle>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::AccessibleRange, gtk::Buildable, gtk::ConstraintTarget;
}

/// The farthest band on the way from `from` to `to` (gain in a line,
/// frequency and width in steps of octaves) at which the curve still
/// passes through every one of `points` with point `index` there; `from`
/// when none past it does. Assumes the curve misses at `to`.
fn farthest_reached(
    rate: f32,
    mut points: [Band; POINTS],
    index: usize,
    from: Band,
    to: Band,
) -> Band {
    // Each value at the precision it is kept (see [`KEPT_DIGITS`]), rounded
    // back toward `from`, so the band saved is the band solved.
    let kept = |value: f32, start: f32, end: f32, digits: i32| {
        let scale = 10f32.powi(digits);
        if end > start {
            ((value * scale).floor() / scale).max(start)
        } else {
            ((value * scale).ceil() / scale).min(start)
        }
    };
    let (freq_digits, q_digits, gain_digits) = KEPT_DIGITS;
    let toward = |share: f32| Band {
        kind: to.kind,
        freq_hz: kept(
            from.freq_hz * (to.freq_hz / from.freq_hz).powf(share),
            from.freq_hz,
            to.freq_hz,
            freq_digits,
        ),
        gain_db: kept(
            from.gain_db + (to.gain_db - from.gain_db) * share,
            from.gain_db,
            to.gain_db,
            gain_digits,
        ),
        q: kept(from.q * (to.q / from.q).powf(share), from.q, to.q, q_digits),
    };
    let (mut reached, mut missed) = (0.0, 1.0);
    for _ in 0..REACH_HALVINGS {
        let share = (reached + missed) / 2.0;
        points[index] = toward(share);
        if big_eq::sections::solve(rate, &points).reached {
            reached = share;
        } else {
            missed = share;
        }
    }
    toward(reached)
}

/// The point whose center at `centers` is nearest `at` within a handle's
/// reach, the chosen one on a tie; `None` past every handle's reach.
fn nearest(centers: &[(f32, f32)], at: (f32, f32), chosen: usize) -> Option<usize> {
    let reach = HANDLE_TARGET as f32 / 2.0;
    let mut best: Option<(usize, f32)> = None;
    for (index, &(x, y)) in centers.iter().enumerate() {
        let distance = (x - at.0).hypot(y - at.1);
        let closer = match best {
            None => distance <= reach,
            Some((_, least)) => distance < least || (distance == least && index == chosen),
        };
        if closer {
            best = Some((index, distance));
        }
    }
    best.map(|(index, _)| index)
}

/// Where a text stands against the point it is written at.
#[derive(Clone, Copy)]
pub(crate) enum Align {
    Start,
    Center,
    End,
}

/// `text` laid out at a caption's size, as the graphs write it.
pub(crate) fn caption(widget: &impl IsA<gtk::Widget>, text: &str) -> gtk::pango::Layout {
    let layout = widget.create_pango_layout(Some(text));
    let mut font = layout.context().font_description().unwrap_or_default();
    // GTK gives the size in pixels, the text's scale in it: set in points it
    // would be scaled again.
    font.set_absolute_size(f64::from(font.size()) * 0.8);
    layout.set_font_description(Some(&font));
    layout
}

/// `text` at `at` in `color`, a caption's size, placed by `align` across
/// and centered up and down.
pub(crate) fn write(
    widget: &impl IsA<gtk::Widget>,
    snapshot: &gtk::Snapshot,
    at: (f32, f32),
    text: &str,
    color: &RGBA,
    align: Align,
) {
    let layout = caption(widget, text);
    let (width, height) = layout.pixel_size();
    let x = match align {
        Align::Start => at.0,
        Align::Center => at.0 - width as f32 / 2.0,
        Align::End => at.0 - width as f32,
    };
    snapshot.save();
    snapshot.translate(&graphene::Point::new(x, at.1 - height as f32 / 2.0));
    snapshot.append_layout(&layout, color);
    snapshot.restore();
}

pub(crate) fn line(snapshot: &gtk::Snapshot, from: (f32, f32), to: (f32, f32), color: &RGBA) {
    let builder = gsk::PathBuilder::new();
    builder.move_to(from.0, from.1);
    builder.line_to(to.0, to.1);
    snapshot.append_stroke(&builder.to_path(), &gsk::Stroke::new(1.0), color);
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct EqGraph {
        pub(super) points: RefCell<Vec<Band>>,
        pub(super) limits: Cell<Option<Limits>>,
        /// The rate the filters run at, which the curve is computed at.
        pub(super) sample_rate: Cell<f32>,
        pub(super) chosen: Cell<usize>,
        /// The point being dragged.
        pub(super) dragging: Cell<Option<Drag>>,
        /// The width when a pinch began.
        pub(super) pinched: Cell<Option<f32>>,
        pub(super) spectrum: RefCell<Option<Spectrum>>,
        /// The sound is too loud: its loudest bands turn red.
        pub(super) hot: Cell<bool>,
        /// The curve's points as drawn, for the size they were drawn at.
        pub(super) curve: RefCell<Option<Drawn>>,
        pub(super) grid: RefCell<Option<super::Layer>>,
        pub(super) spectrum_layer: RefCell<Option<super::Layer>>,
        pub(super) curve_layer: RefCell<Option<super::Layer>>,
        pub(super) handles: RefCell<Vec<super::Handle>>,
        /// Each handle's center as placed, in the graph's coordinates.
        pub(super) centers: RefCell<Vec<(f32, f32)>>,
        pub(super) on_changed: RefCell<Option<Changed>>,
        pub(super) on_chosen: RefCell<Option<Chosen>>,
        pub(super) on_released: RefCell<Option<Released>>,
        /// The point whose last move stopped short where its neighbors hold
        /// the curve.
        pub(super) limited: Cell<Option<usize>>,
        pub(super) on_limited: RefCell<Option<Limited>>,
        /// The style manager's handlers that redraw on a change of theme or
        /// accent.
        pub(super) theme: RefCell<Vec<glib::SignalHandlerId>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for EqGraph {
        const NAME: &'static str = "BigSoundEqGraph";
        type Type = super::EqGraph;
        type ParentType = gtk::Widget;

        fn class_init(class: &mut Self::Class) {
            class.set_css_name("eqgraph");
            class.set_accessible_role(gtk::AccessibleRole::Group);
        }
    }

    impl ObjectImpl for EqGraph {
        fn dispose(&self) {
            for theme in self.theme.take() {
                adw::StyleManager::default().disconnect(theme);
            }
            for layer in [&self.grid, &self.spectrum_layer, &self.curve_layer] {
                if let Some(layer) = layer.take() {
                    layer.unparent();
                }
            }
            for handle in self.handles.take() {
                handle.unparent();
            }
        }
    }

    impl WidgetImpl for EqGraph {
        fn measure(&self, orientation: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            match orientation {
                gtk::Orientation::Horizontal => (280, 560, -1, -1),
                _ => (240, 300, -1, -1),
            }
        }

        fn size_allocate(&self, width: i32, height: i32, _baseline: i32) {
            self.curve.replace(None);
            for layer in [&self.grid, &self.spectrum_layer, &self.curve_layer] {
                if let Some(layer) = layer.borrow().as_ref() {
                    layer.allocate(width, height, -1, None);
                }
            }
            self.obj().place_handles();
        }
    }
}

glib::wrapper! {
    /// See the module's documentation.
    pub struct EqGraph(ObjectSubclass<imp::EqGraph>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl EqGraph {
    /// The graph of `points`, each kept within `limits`, as filters that
    /// run at 48 kHz until [`Self::set_sample_rate`] says otherwise.
    pub fn new(points: Vec<Band>, limits: Limits) -> Self {
        let graph: Self = glib::Object::new();
        let imp = graph.imp();
        imp.limits.set(Some(limits));
        imp.sample_rate.set(48_000.0);
        imp.points.replace(points);
        graph.update_property(&[gtk::accessible::Property::Label(&tr("Equalizer curve"))]);
        let weak = graph.downgrade();
        let grid = Layer::new(move |snapshot, width, height| {
            if let Some(graph) = weak.upgrade() {
                graph.grid(snapshot, Plot::of(width, height));
            }
        });
        let weak = graph.downgrade();
        let spectrum = Layer::new(move |snapshot, width, height| {
            if let Some(graph) = weak.upgrade() {
                graph.spectrum(snapshot, Plot::of(width, height));
            }
        });
        let weak = graph.downgrade();
        let curve = Layer::new(move |snapshot, width, height| {
            if let Some(graph) = weak.upgrade() {
                graph.curve(snapshot, Plot::of(width, height));
            }
        });
        for layer in [&grid, &spectrum, &curve] {
            layer.set_parent(&graph);
        }
        imp.grid.replace(Some(grid));
        imp.spectrum_layer.replace(Some(spectrum));
        imp.curve_layer.replace(Some(curve));
        let count = imp.points.borrow().len();
        let handles: Vec<Handle> = (0..count).map(|index| graph.handle(index)).collect();
        imp.handles.replace(handles);
        graph.connect_pinch();
        graph.show_handles();
        // The theme's colors change the grid's ink, the accent the curve and
        // the handles.
        let styles = adw::StyleManager::default();
        let redraw = |graph: &Self| {
            let weak = graph.downgrade();
            move |_: &adw::StyleManager| {
                if let Some(graph) = weak.upgrade() {
                    graph.redraw_all();
                }
            }
        };
        imp.theme.replace(vec![
            styles.connect_dark_notify(redraw(&graph)),
            styles.connect_accent_color_rgba_notify(redraw(&graph)),
        ]);
        graph
    }

    /// The rate the filters run at, which the curve is computed at.
    pub fn set_sample_rate(&self, rate: f32) {
        if rate > 0.0 && self.imp().sample_rate.replace(rate) != rate {
            self.curve_changed();
        }
    }

    /// Show `points` as they are now, a change from elsewhere: no callback
    /// runs.
    pub fn set_points(&self, points: &[Band]) {
        if *self.imp().points.borrow() == points {
            return;
        }
        self.imp().points.replace(points.to_vec());
        self.set_limited(None);
        self.curve_changed();
    }

    pub fn points(&self) -> Vec<Band> {
        self.imp().points.borrow().clone()
    }

    pub fn chosen(&self) -> usize {
        self.imp().chosen.get()
    }

    /// Give the keyboard focus to the chosen point's handle.
    pub fn focus_chosen(&self) {
        if let Some(handle) = self.imp().handles.borrow().get(self.chosen()) {
            handle.grab_focus();
        }
    }

    /// Choose point `index`, whose numbers the owner shows.
    pub fn choose(&self, index: usize) {
        if index >= self.imp().points.borrow().len() || index == self.chosen() {
            return;
        }
        let focused = self
            .imp()
            .handles
            .borrow()
            .iter()
            .any(|handle| handle.has_focus());
        self.imp().chosen.set(index);
        self.show_handles();
        if focused && let Some(handle) = self.imp().handles.borrow().get(index) {
            handle.grab_focus();
        }
        if let Some(chosen) = self.imp().on_chosen.borrow().as_ref() {
            chosen(index);
        }
    }

    /// Take a reading of the spectrum of what comes out, [`SPECTRUM_BANDS`]
    /// bands in dBFS: each band rises at once and falls at
    /// [`RELEASE_DB_PER_SECOND`]; `None` while nothing is measured.
    pub fn set_spectrum(&self, bands: Option<&[f32; SPECTRUM_BANDS]>) {
        let now = Instant::now();
        {
            let mut spectrum = self.imp().spectrum.borrow_mut();
            match (bands, spectrum.as_mut()) {
                (None, None) => return,
                (None, Some(_)) => *spectrum = None,
                (Some(bands), None) => {
                    *spectrum = Some(Spectrum {
                        shown: *bands,
                        held: *bands,
                        at: now,
                    });
                }
                (Some(bands), Some(shown)) => {
                    let seconds = now.duration_since(shown.at).as_secs_f32();
                    shown.at = now;
                    let fall = RELEASE_DB_PER_SECOND * seconds;
                    let held_fall = HOLD_RELEASE_DB_PER_SECOND * seconds;
                    for ((reading, band), held) in
                        bands.iter().zip(&mut shown.shown).zip(&mut shown.held)
                    {
                        *band = reading.max(*band - fall);
                        *held = reading.max(*held - held_fall);
                    }
                }
            }
        }
        if let Some(layer) = self.imp().spectrum_layer.borrow().as_ref() {
            layer.queue_draw();
        }
    }

    /// Whether the spectrum shows silence, every band and every band's
    /// loudest of the last seconds under the floor: more silence changes
    /// nothing drawn.
    pub fn spectrum_at_rest(&self) -> bool {
        self.imp()
            .spectrum
            .borrow()
            .as_ref()
            .is_some_and(|spectrum| {
                spectrum
                    .shown
                    .iter()
                    .chain(&spectrum.held)
                    .all(|db| *db <= SPECTRUM_FLOOR_DB)
            })
    }

    /// Each band's loudest of the last seconds, in dBFS; `None` while
    /// nothing is measured.
    pub fn held_spectrum(&self) -> Option<[f32; SPECTRUM_BANDS]> {
        self.imp()
            .spectrum
            .borrow()
            .as_ref()
            .map(|spectrum| spectrum.held)
    }

    /// Whether the person holds a point: drags it or pinches it.
    pub fn is_held(&self) -> bool {
        self.imp().dragging.get().is_some() || self.imp().pinched.get().is_some()
    }

    /// Whether the sound distorts, which marks in red where the points cause
    /// it (see [`HOT_RANGE_DB`]).
    pub fn set_hot(&self, hot: bool) {
        if self.imp().hot.replace(hot) != hot
            && let Some(layer) = self.imp().spectrum_layer.borrow().as_ref()
        {
            layer.queue_draw();
        }
    }

    /// Run `changed` with each point the person moves, as it moves.
    pub fn connect_changed(&self, changed: impl Fn(usize, Band) + 'static) {
        self.imp().on_changed.replace(Some(Box::new(changed)));
    }

    /// Run `chosen` with the point the person chooses.
    pub fn connect_chosen(&self, chosen: impl Fn(usize) + 'static) {
        self.imp().on_chosen.replace(Some(Box::new(chosen)));
    }

    /// Run `released` when the person lets go of a point they dragged.
    pub fn connect_released(&self, released: impl Fn() + 'static) {
        self.imp().on_released.replace(Some(Box::new(released)));
    }

    /// Run `limited` with the point whose move stops short where its
    /// neighbors hold the curve, and with `None` once a move goes where asked.
    pub fn connect_limited(&self, limited: impl Fn(Option<usize>) + 'static) {
        self.imp().on_limited.replace(Some(Box::new(limited)));
    }

    /// The point whose last move stopped short (see [`Self::connect_limited`]).
    pub fn limited(&self) -> Option<usize> {
        self.imp().limited.get()
    }

    /// Tell the owner again that point `index` is limited, for a key that
    /// moved nothing: a drag stays quiet past the first time.
    fn limited_again(&self, index: usize) {
        if self.limited() == Some(index)
            && let Some(on_limited) = self.imp().on_limited.borrow().as_ref()
        {
            on_limited(Some(index));
        }
    }

    fn set_limited(&self, limited: Option<usize>) {
        if self.imp().limited.replace(limited) != limited
            && let Some(on_limited) = self.imp().on_limited.borrow().as_ref()
        {
            on_limited(limited);
        }
    }

    /// Set point `index` to `point`, kept within the limits and between its
    /// neighbors, and tell the owner, as a move of the person's; whether the
    /// point moved. A value that is not a number is refused. A move the curve
    /// cannot pass through every point after (see [`big_eq::sections::solve`])
    /// goes as far toward `point` as the curve still reaches, and the point
    /// counts as limited.
    pub fn change(&self, index: usize, point: Band) -> bool {
        let Some(limits) = self.imp().limits.get() else {
            return false;
        };
        let Ok(mut points) = <[Band; POINTS]>::try_from(self.imp().points.borrow().as_slice())
        else {
            return false;
        };
        let Some(slot) = points.get(index).copied() else {
            return false;
        };
        let lowest = index.checked_sub(1).map_or(limits.freq.0, |below| {
            points[below].freq_hz * NEIGHBOR_SPACING
        });
        let highest = points
            .get(index + 1)
            .map_or(limits.freq.1, |above| above.freq_hz / NEIGHBOR_SPACING);
        let (freq_digits, q_digits, gain_digits) = KEPT_DIGITS;
        let point = Band {
            kind: point.kind,
            freq_hz: round_to(
                point
                    .freq_hz
                    .clamp(lowest, highest.max(lowest))
                    // The limits outrank neighbors that leave no room within them.
                    .clamp(limits.freq.0, limits.freq.1),
                freq_digits,
            ),
            gain_db: round_to(point.gain_db, gain_digits).clamp(-limits.gain, limits.gain),
            q: round_to(point.q, q_digits).clamp(limits.q.0, limits.q.1),
        };
        let finite = [point.freq_hz, point.gain_db, point.q]
            .iter()
            .all(|value| value.is_finite());
        if !finite || slot == point {
            return false;
        }
        points[index] = point;
        let rate = self.imp().sample_rate.get();
        let point = if big_eq::sections::solve(rate, &points).reached {
            self.set_limited(None);
            point
        } else {
            self.set_limited(Some(index));
            let reached = farthest_reached(rate, points, index, slot, point);
            if reached == slot {
                return false;
            }
            reached
        };
        if let Some(slot) = self.imp().points.borrow_mut().get_mut(index) {
            *slot = point;
        }
        self.curve_changed();
        if let Some(changed) = self.imp().on_changed.borrow().as_ref() {
            changed(index, point);
        }
        true
    }

    /// The curve the points make, through each of them.
    pub fn response(&self) -> Response {
        let rate = self.imp().sample_rate.get();
        match <[Band; POINTS]>::try_from(self.imp().points.borrow().as_slice()) {
            Ok(points) => big_eq::curve(rate, 0.0, &points),
            // No points yet: the flat line.
            Err(_) => Response::new(rate, 0.0, &[]),
        }
    }

    fn redraw_all(&self) {
        let imp = self.imp();
        for layer in [&imp.grid, &imp.spectrum_layer, &imp.curve_layer] {
            if let Some(layer) = layer.borrow().as_ref() {
                layer.queue_draw();
            }
        }
        for handle in imp.handles.borrow().iter() {
            handle.queue_draw();
        }
    }

    /// The points moved: the curve again, the handles where they are, and
    /// the axis, whose range follows the curve.
    fn curve_changed(&self) {
        let imp = self.imp();
        imp.curve.replace(None);
        for layer in [&imp.curve_layer, &imp.grid] {
            if let Some(layer) = layer.borrow().as_ref() {
                layer.queue_draw();
            }
        }
        self.show_handles();
        self.queue_allocate();
    }

    /// The gain the axis shows above and below 0 dB: the limits' when they
    /// are small, else 12 dB, widened in steps of 12 dB where the points or
    /// their sum reach past it.
    fn range(&self) -> f32 {
        if let Some(held) = self.imp().dragging.get() {
            return held.range;
        }
        let least = match self.imp().limits.get() {
            Some(limits) if limits.gain <= 15.0 => limits.gain,
            _ => 12.0,
        };
        let response = self.response();
        let (low, high) = (AXIS_HZ.0.log2(), AXIS_HZ.1.log2());
        let summed = (0..=RANGE_SAMPLES).map(|step| {
            let hz = (low + (high - low) * f32::from(step) / f32::from(RANGE_SAMPLES)).exp2();
            response.db_at(hz).abs() as f32
        });
        let largest = self
            .imp()
            .points
            .borrow()
            .iter()
            .map(|point| point.gain_db.abs())
            .chain(summed)
            .fold(0.0, f32::max);
        if largest <= least {
            least
        } else {
            (largest / 12.0).ceil() * 12.0
        }
    }

    fn plot(&self) -> Plot {
        Plot::of(self.width() as f32, self.height() as f32)
    }

    /// The handle of point `index`.
    fn handle(&self, index: usize) -> Handle {
        let handle: Handle = glib::Object::new();
        handle.imp().index.set(index);
        handle.set_parent(self);
        handle.set_has_tooltip(true);
        handle.update_property(&[gtk::accessible::Property::Label(
            &tr("Point {number}").replace("{number}", &(index + 1).to_string()),
        )]);
        let weak = self.downgrade();
        handle.connect_query_tooltip(move |handle, _, _, _, tooltip| {
            let Some(graph) = weak.upgrade() else {
                return false;
            };
            let index = handle.imp().index.get();
            let Some(point) = graph.imp().points.borrow().get(index).copied() else {
                return false;
            };
            tooltip.set_text(Some(&point_text(index, &point)));
            true
        });
        self.connect_handle(&handle, index);
        handle
    }

    fn connect_handle(&self, handle: &Handle, index: usize) {
        let drag = gtk::GestureDrag::new();
        drag.connect_drag_begin(glib::clone!(
            #[weak(rename_to = graph)]
            self,
            move |drag, x, y| {
                // A touch on a handle moves it, not the page.
                drag.set_state(gtk::EventSequenceState::Claimed);
                graph.choose(index);
                let handles = graph.imp().handles.borrow();
                let Some(handle) = handles.get(index) else {
                    return;
                };
                handle.grab_focus();
                let at = graphene::Point::new(x as f32, y as f32);
                let Some(from) = handle.compute_point(&graph, &at) else {
                    return;
                };
                let start = graph.imp().points.borrow()[index];
                let range = graph.range();
                graph.imp().dragging.set(Some(Drag {
                    index,
                    start,
                    from: (from.x(), from.y()),
                    range,
                }));
            }
        ));
        drag.connect_drag_update(glib::clone!(
            #[weak(rename_to = graph)]
            self,
            move |drag, dx, dy| {
                let Some(held) = graph.imp().dragging.get() else {
                    return;
                };
                // The handle moved with the point: the pointer is read in the
                // graph's coordinates, where the drag began.
                let Some((x, y)) = drag.start_point() else {
                    return;
                };
                let now = graphene::Point::new((x + dx) as f32, (y + dy) as f32);
                let handles = graph.imp().handles.borrow();
                let Some(now) = handles
                    .get(held.index)
                    .and_then(|handle| handle.compute_point(&graph, &now))
                else {
                    return;
                };
                drop(handles);
                // Shift moves a quarter as far, for fine steps.
                let fine = drag
                    .current_event_state()
                    .contains(gtk::gdk::ModifierType::SHIFT_MASK);
                let scale = if fine { 0.25 } else { 1.0 };
                let plot = graph.plot();
                let x = plot.x_of(held.start.freq_hz) + (now.x() - held.from.0) * scale;
                let y = plot.y_of(held.start.gain_db, held.range) + (now.y() - held.from.1) * scale;
                let point = Band {
                    freq_hz: plot.hz_at(x),
                    gain_db: plot.db_at(y, held.range),
                    ..held.start
                };
                graph.change(held.index, point);
            }
        ));
        drag.connect_drag_end(glib::clone!(
            #[weak(rename_to = graph)]
            self,
            move |_, _, _| {
                // A press that moved nothing changes nothing.
                let Some(held) = graph.imp().dragging.take() else {
                    return;
                };
                if graph.range() != held.range {
                    graph.curve_changed();
                }
                if graph.imp().points.borrow().get(held.index) != Some(&held.start) {
                    graph.released();
                }
            }
        ));
        handle.add_controller(drag.clone());

        let click = gtk::GestureClick::new();

        click.connect_pressed(glib::clone!(
            #[weak(rename_to = graph)]
            self,
            move |_, presses, _, _| {
                if presses == 2 {
                    let point = graph.imp().points.borrow()[index];
                    if graph.change(
                        index,
                        Band {
                            gain_db: 0.0,
                            ..point
                        },
                    ) {
                        graph.released();
                    }
                }
            }
        ));
        handle.add_controller(click.clone());
        // One group, so the drag's claim of a press leaves the click
        // counting a double one.
        click.group_with(&drag);

        let motion = gtk::EventControllerMotion::new();
        motion.connect_enter(glib::clone!(
            #[weak]
            handle,
            move |_, _, _| {
                handle.imp().hovered.set(true);
                handle.set_cursor_from_name(Some("grab"));
                handle.queue_draw();
            }
        ));
        motion.connect_leave(glib::clone!(
            #[weak]
            handle,
            move |_| {
                handle.imp().hovered.set(false);
                handle.queue_draw();
            }
        ));
        handle.add_controller(motion);

        let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        scroll.connect_scroll(glib::clone!(
            #[weak(rename_to = graph)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, _, dy| {
                graph.choose(index);
                let point = graph.imp().points.borrow()[index];
                let q = point.q * 1.1f32.powf(-dy as f32);
                if graph.change(index, Band { q, ..point }) {
                    graph.released();
                }
                glib::Propagation::Stop
            }
        ));
        handle.add_controller(scroll);

        let keys = gtk::EventControllerKey::new();
        keys.connect_key_pressed(glib::clone!(
            #[weak(rename_to = graph)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, key, _, modifiers| graph.key(index, key, modifiers)
        ));
        handle.add_controller(keys);
    }

    /// A pinch over the graph widens or narrows the chosen point.
    fn connect_pinch(&self) {
        let zoom = gtk::GestureZoom::new();
        zoom.connect_begin(glib::clone!(
            #[weak(rename_to = graph)]
            self,
            move |_, _| {
                let q = graph.imp().points.borrow().get(graph.chosen()).map(|p| p.q);
                graph.imp().pinched.set(q);
            }
        ));
        zoom.connect_scale_changed(glib::clone!(
            #[weak(rename_to = graph)]
            self,
            move |_, scale| {
                let Some(start) = graph.imp().pinched.get() else {
                    return;
                };
                let index = graph.chosen();
                let Some(point) = graph.imp().points.borrow().get(index).copied() else {
                    return;
                };
                // Fingers apart widen the point: a smaller Q.
                let q = start / scale.max(0.1) as f32;
                graph.change(index, Band { q, ..point });
            }
        ));
        zoom.connect_end(glib::clone!(
            #[weak(rename_to = graph)]
            self,
            move |_, _| {
                let start = graph.imp().pinched.take();
                let now = graph.imp().points.borrow().get(graph.chosen()).map(|p| p.q);
                if start.is_some() && now != start {
                    graph.released();
                }
            }
        ));
        self.add_controller(zoom);
    }

    /// The keyboard on point `index`'s handle: see the module's
    /// documentation.
    fn key(
        &self,
        index: usize,
        key: gtk::gdk::Key,
        modifiers: gtk::gdk::ModifierType,
    ) -> glib::Propagation {
        use gtk::gdk::{Key, ModifierType};
        let Some(point) = self.imp().points.borrow().get(index).copied() else {
            return glib::Propagation::Proceed;
        };
        let fine = modifiers.contains(ModifierType::SHIFT_MASK);
        if modifiers.contains(ModifierType::CONTROL_MASK) {
            let next = match key {
                Key::Left => self.neighbor(index, false),
                Key::Right => self.neighbor(index, true),
                _ => return glib::Propagation::Proceed,
            };
            if let Some(next) = next {
                self.choose(next);
            }
            return glib::Propagation::Stop;
        }
        let across = if fine { SEMITONE.powf(0.25) } else { SEMITONE };
        let step = if fine { 0.1 } else { 0.5 };
        let width = if fine { 1.02 } else { 1.1 };
        let moved = match key {
            // At least a hertz, the step a frequency is kept at, so a fine
            // step low down still moves.
            Key::Left => Band {
                freq_hz: (point.freq_hz / across).min(point.freq_hz - 1.0),
                ..point
            },
            Key::Right => Band {
                freq_hz: (point.freq_hz * across).max(point.freq_hz + 1.0),
                ..point
            },
            Key::Up => Band {
                gain_db: point.gain_db + step,
                ..point
            },
            Key::Down => Band {
                gain_db: point.gain_db - step,
                ..point
            },
            Key::Page_Up => Band {
                q: point.q * width,
                ..point
            },
            Key::Page_Down => Band {
                q: point.q / width,
                ..point
            },
            Key::Delete | Key::BackSpace => Band {
                gain_db: 0.0,
                ..point
            },
            _ => return glib::Propagation::Proceed,
        };
        if self.change(index, moved) {
            self.released();
        } else {
            self.limited_again(index);
        }
        glib::Propagation::Stop
    }

    /// The person let go of a point they moved.
    fn released(&self) {
        if let Some(released) = self.imp().on_released.borrow().as_ref() {
            released();
        }
    }

    /// The point next to `index` in frequency, above it when `up`.
    fn neighbor(&self, index: usize, up: bool) -> Option<usize> {
        let points = self.imp().points.borrow();
        let mut order: Vec<usize> = (0..points.len()).collect();
        order.sort_by(|a, b| points[*a].freq_hz.total_cmp(&points[*b].freq_hz));
        let at = order.iter().position(|each| *each == index)?;
        let next = if up {
            at.checked_add(1)?
        } else {
            at.checked_sub(1)?
        };
        order.get(next).copied()
    }

    /// Each handle's state and words: the chosen one takes the keyboard
    /// focus in Tab's order, the others are reached from it.
    fn show_handles(&self) {
        let imp = self.imp();
        let points = imp.points.borrow();
        let limits = imp.limits.get();
        for (index, handle) in imp.handles.borrow().iter().enumerate() {
            let Some(point) = points.get(index) else {
                continue;
            };
            let chosen = index == imp.chosen.get();
            handle.imp().chosen.set(chosen);
            handle.imp().flat.set(point.gain_db == 0.0);
            handle.set_focusable(chosen);
            let range = limits.map_or(12.0, |limits| limits.gain);
            handle.update_property(&[
                gtk::accessible::Property::ValueMin(f64::from(-range)),
                gtk::accessible::Property::ValueMax(f64::from(range)),
                gtk::accessible::Property::ValueNow(f64::from(point.gain_db)),
                gtk::accessible::Property::ValueText(&point_text(index, point)),
            ]);
            handle.queue_draw();
        }
        // The chosen handle last of the children, drawn over its neighbors.
        let handles = imp.handles.borrow();
        if let Some(handle) = handles.get(imp.chosen.get())
            && self.last_child().as_ref() != Some(handle.upcast_ref())
        {
            handle.insert_before(self, None::<&gtk::Widget>);
        }
    }

    /// Each handle over its point, its circle as large as its nearest
    /// neighbor leaves room for.
    fn place_handles(&self) {
        let imp = self.imp();
        let (plot, range) = (self.plot(), self.range());
        let centers: Vec<(f32, f32)> = imp
            .points
            .borrow()
            .iter()
            .map(|point| {
                let y = plot.y_of(point.gain_db.clamp(-range, range), range);
                (plot.x_of(point.freq_hz), y)
            })
            .collect();
        let half = HANDLE_TARGET as f32 / 2.0;
        for (index, (handle, &(x, y))) in imp.handles.borrow().iter().zip(&centers).enumerate() {
            let spacing = centers
                .iter()
                .enumerate()
                .filter(|&(other, _)| other != index)
                .map(|(_, &(other_x, other_y))| (other_x - x).hypot(other_y - y))
                .fold(f32::INFINITY, f32::min);
            // Two circles a stroke apart.
            let radius = ((spacing - 2.0) / 2.0).clamp(HANDLE / 2.0, HANDLE);
            if handle.imp().radius.replace(radius) != radius {
                handle.queue_draw();
            }
            let at = gsk::Transform::new().translate(&graphene::Point::new(x - half, y - half));
            handle.allocate(HANDLE_TARGET, HANDLE_TARGET, -1, Some(at));
        }
        imp.centers.replace(centers);
    }

    /// The lines every 6 dB (12 on a wider axis) with their numbers at the
    /// left, 0 dB stronger, and the frequencies across the bottom.
    fn grid(&self, snapshot: &gtk::Snapshot, plot: Plot) {
        let range = self.range();
        let ink = self.color();
        let step = if range > 15.0 { 12.0 } else { 6.0 };
        let faint = ink.with_alpha(ink.alpha() * 0.1);
        let zero = ink.with_alpha(ink.alpha() * 0.3);
        let label = ink.with_alpha(ink.alpha() * 0.6);
        let mut db = -range;
        while db <= range + 0.01 {
            let y = plot.y_of(db, range);
            let color = if db == 0.0 { &zero } else { &faint };
            line(snapshot, (plot.x, y), (plot.x + plot.width, y), color);
            let number = if db > 0.0 {
                format!("+{}", decimal(f64::from(db), 0))
            } else {
                decimal(f64::from(db), 0)
            };
            write(
                self,
                snapshot,
                (plot.x - 6.0, y),
                &number,
                &label,
                Align::End,
            );
            db += step;
        }
        for hz in GRID_HZ {
            let x = plot.x_of(hz);
            line(snapshot, (x, plot.y), (x, plot.y + plot.height), &faint);
            let bottom = plot.y + plot.height + BOTTOM / 2.0 + 2.0;
            if WRITTEN_HZ.contains(&hz) {
                write(
                    self,
                    snapshot,
                    (x, bottom),
                    &frequency_text(hz),
                    &label,
                    Align::Center,
                );
            }
        }
    }

    /// The spectrum as a filled shape from the bottom through the middle of
    /// each band, colored by zone as a meter is; while the sound is too
    /// loud its loudest bands are red from top to bottom.
    fn spectrum(&self, snapshot: &gtk::Snapshot, plot: Plot) {
        let spectrum = self.imp().spectrum.borrow();
        let Some(spectrum) = spectrum.as_ref() else {
            return;
        };
        let bands = &spectrum.shown;
        let bottom = plot.y + plot.height;
        let builder = gsk::PathBuilder::new();
        builder.move_to(plot.x_of(SPECTRUM_LOW_HZ), bottom);
        for (index, db) in bands.iter().enumerate() {
            let (start, end) = spectrum_band_hz(index);
            let middle = (plot.x_of(start) + plot.x_of(end)) / 2.0;
            builder.line_to(middle, plot.spectrum_y(*db));
        }
        builder.line_to(plot.x_of(SPECTRUM_HIGH_HZ), bottom);
        builder.close();
        let shape = builder.to_path();
        // The same shape in each zone's strip, as a meter's bar is.
        let yellow = plot.spectrum_y(SPECTRUM_ZONES_DB.0);
        let red = plot.spectrum_y(SPECTRUM_ZONES_DB.1);
        let strips = [(yellow, bottom), (red, yellow), (plot.y, red)];
        for ((top, end), color) in strips.into_iter().zip(&ZONE_COLORS) {
            snapshot.push_clip(&graphene::Rect::new(plot.x, top, plot.width, end - top));
            snapshot.append_fill(&shape, gsk::FillRule::Winding, color);
            snapshot.pop();
        }
        if !self.imp().hot.get() {
            return;
        }
        // The shape itself in red over each run of those bands, so its
        // outline stays and no seam shows between neighbors.
        let loudest = bands.iter().copied().fold(SPECTRUM_FLOOR_DB, f32::max);
        let response = self.response();
        let mut runs: Vec<(f32, f32)> = Vec::new();
        for (index, db) in bands.iter().enumerate() {
            let (start, end) = spectrum_band_hz(index);
            let boost = response.db_at((start * end).sqrt());
            if *db < loudest - HOT_RANGE_DB || boost < BOOST_CAUSE_DB {
                continue;
            }
            let (x1, x2) = (plot.x_of(start), plot.x_of(end));
            match runs.last_mut() {
                Some(run) if (run.1 - x1).abs() < 0.5 => run.1 = x2,
                _ => runs.push((x1, x2)),
            }
        }
        for (x1, x2) in runs {
            snapshot.push_clip(&graphene::Rect::new(x1, plot.y, x2 - x1, plot.height));
            snapshot.append_fill(&shape, gsk::FillRule::Winding, &ZONE_COLORS[2]);
            snapshot.pop();
        }
    }

    /// The summed curve, filled toward 0 dB, as computed for this size.
    fn curve(&self, snapshot: &gtk::Snapshot, plot: Plot) {
        let range = self.range();
        let accent = adw::StyleManager::default().accent_color_rgba();
        let mut cached = self.imp().curve.borrow_mut();
        let fresh = cached
            .as_ref()
            .is_some_and(|(width, height, _)| *width == plot.width && *height == plot.height);
        if !fresh {
            let response = self.response();
            let steps = (plot.width / 2.0).ceil().max(2.0) as u32;
            let along = (0..=steps)
                .map(|step| {
                    let x = plot.x + plot.width * step as f32 / steps as f32;
                    let db = response.db_at(plot.hz_at(x)) as f32;
                    (x, plot.y_of(db.clamp(-range, range), range))
                })
                .collect();
            cached.replace((plot.width, plot.height, along));
        }
        let Some((_, _, along)) = cached.as_ref() else {
            return;
        };
        let (Some(first), Some(last)) = (along.first(), along.last()) else {
            return;
        };
        let line = gsk::PathBuilder::new();
        let area = gsk::PathBuilder::new();
        let zero = plot.y_of(0.0, range);
        line.move_to(first.0, first.1);
        area.move_to(first.0, zero);
        for (x, y) in along {
            line.line_to(*x, *y);
            area.line_to(*x, *y);
        }
        area.line_to(last.0, zero);
        area.close();
        snapshot.append_fill(
            &area.to_path(),
            gsk::FillRule::Winding,
            &accent.with_alpha(0.14),
        );
        let stroke = gsk::Stroke::new(2.0);
        stroke.set_line_join(gsk::LineJoin::Round);
        snapshot.append_stroke(&line.to_path(), &stroke, &accent);
    }
}

/// The shelf a point's kind plays, in words for the numbers under the graph:
/// "100 Hz and everything below it".
pub fn reach_text(point: &Band) -> String {
    let frequency = frequency_text(point.freq_hz);
    match point.kind {
        Kind::LowShelf => {
            tr("{frequency} and everything below it").replace("{frequency}", &frequency)
        }
        Kind::HighShelf => {
            tr("{frequency} and everything above it").replace("{frequency}", &frequency)
        }
        Kind::Peaking | Kind::Off => frequency,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A press goes to the nearest center within reach, the chosen point on
    /// a tie. Oracle: distances by hand, centers 20 px apart, reach 18 px.
    #[test]
    fn press_takes_nearest_point() {
        let centers = [(100.0, 50.0), (120.0, 50.0), (200.0, 50.0)];
        assert_eq!(nearest(&centers, (108.0, 50.0), 2), Some(0));
        assert_eq!(nearest(&centers, (112.0, 50.0), 2), Some(1));
        assert_eq!(nearest(&centers, (110.0, 50.0), 1), Some(1));
        assert_eq!(nearest(&centers, (110.0, 50.0), 2), Some(0));
        assert_eq!(nearest(&centers, (120.0, 67.0), 0), Some(1));
        assert_eq!(nearest(&centers, (160.0, 50.0), 0), None);
    }

    /// A move past what the curve reaches stops at the last value, at the
    /// precision kept, where it still passes through every point: a tenth
    /// of a dB more misses, and a move from there goes nowhere. Cases: a
    /// raise between neighbors at -12 dB and at -4 dB, and a boosted low
    /// point moved down toward its neighbor.
    #[test]
    fn move_stops_where_curve_reaches() {
        let rate = 48_000.0;
        let raise = |neighbors: f32, start: f32| {
            let mut points = big_eq::VOICE_POINTS;
            points[6].gain_db = neighbors;
            points[8].gain_db = neighbors;
            points[7].gain_db = start;
            (
                points,
                7,
                Band {
                    gain_db: 20.0,
                    ..points[7]
                },
            )
        };
        let mut low = big_eq::VOICE_POINTS;
        low[2].gain_db = 10.0;
        let cases = [
            raise(-12.0, 0.0),
            raise(-4.0, -20.0),
            (
                low,
                2,
                Band {
                    freq_hz: 67.0,
                    ..low[2]
                },
            ),
        ];
        for (points, index, to) in cases {
            let from = points[index];
            let stop = farthest_reached(rate, points, index, from, to);
            assert_ne!(stop, from, "{to:?}");
            assert_eq!(stop.freq_hz, stop.freq_hz.round(), "{stop:?}");
            assert_eq!(
                stop.gain_db,
                (stop.gain_db * 10.0).round() / 10.0,
                "{stop:?}"
            );
            let mut at = points;
            at[index] = stop;
            assert!(big_eq::sections::solve(rate, &at).reached, "{stop:?}");
            if to.gain_db != from.gain_db {
                at[index].gain_db = stop.gain_db + 0.1;
                assert!(!big_eq::sections::solve(rate, &at).reached, "{stop:?}");
            }
            at[index] = stop;
            assert_eq!(farthest_reached(rate, at, index, stop, to), stop);
        }
    }

    #[test]
    fn frequencies_written_as_the_axis() {
        assert_eq!(frequency_text(50.0), "50 Hz");
        assert_eq!(frequency_text(1_000.0), "1 kHz");
        assert_eq!(frequency_text(1_520.0), "1.5 kHz");
        assert_eq!(frequency_text(12_000.0), "12 kHz");
    }

    /// The fine spectrum's bands tile its range: the first starts at its
    /// low end, each ends where the next starts, the last at its high end.
    #[test]
    fn spectrum_bands_tile_the_range() {
        assert!((spectrum_band_hz(0).0 - SPECTRUM_LOW_HZ).abs() < 1e-3);
        for index in 1..SPECTRUM_BANDS {
            let (previous, this) = (spectrum_band_hz(index - 1), spectrum_band_hz(index));
            assert!((previous.1 / this.0 - 1.0).abs() < 1e-4, "{index}");
        }
        let last = spectrum_band_hz(SPECTRUM_BANDS - 1).1;
        assert!((last / SPECTRUM_HIGH_HZ - 1.0).abs() < 1e-3, "{last}");
    }
}
