//! The graph of a parametric equalizer: the sum of its points' filters as a
//! curve over a grid in dB and hertz, the live spectrum of what comes out
//! behind it, and a handle for each point.
//!
//! A handle moves its point: across in frequency, up and down in gain, and
//! the scroll wheel widens or narrows it; a double click puts its gain back
//! to 0 dB. From the keyboard the arrows move the chosen point, Page Up and
//! Page Down change its width, and Ctrl with Left or Right chooses the
//! point before or after it in frequency. The owner hears each change
//! through [`EqGraph::connect_changed`] and shows the chosen point's numbers
//! beside the graph, where they can be typed.
//!
//! The curve is computed only when a point or the size changes; a spectrum
//! reading redraws the cached curve.
use crate::controls::{Unit, decimal, with_unit};
use crate::tr;
use big_bass::biquad::BiquadCoeffs;
use gtk::gdk::RGBA;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{glib, graphene, gsk};
use libadwaita as adw;
use std::cell::{Cell, RefCell};

/// The filter a point plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    LowShelf,
    Peak,
    HighShelf,
}

/// One point: its filter, its frequency in Hz, its gain in dB and its
/// width as the filter's Q.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub shape: Shape,
    pub freq: f32,
    pub gain: f32,
    pub q: f32,
}

/// The values a point can take.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    /// The largest boost or cut, in dB.
    pub gain: f32,
    pub freq: (f32, f32),
    pub q: (f32, f32),
}

/// What hears a point the person moves, and one they choose.
type Changed = Box<dyn Fn(usize, Point)>;
type Chosen = Box<dyn Fn(usize)>;

/// The ends of the frequency axis, in Hz.
const AXIS_HZ: (f32, f32) = (20.0, 20_000.0);
/// The rate the curve is computed at, the one the filters run at.
const RATE: f32 = 48_000.0;
/// The spectrum's scale: its floor at the bottom, full scale at the top,
/// as OBS Studio's meters run.
const SPECTRUM_FLOOR_DB: f32 = -60.0;
/// Where the spectrum turns from green to yellow, and from yellow to red,
/// in dBFS: the zones of OBS Studio's meters, which people who tune sound
/// know.
const SPECTRUM_ZONES_DB: (f32, f32) = (-20.0, -9.0);
/// While the sound reaches full scale, the bands this close to the
/// loudest are marked red: a spread spectrum clips with each band low.
const CLIPPING_RANGE_DB: f32 = 6.0;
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
const HANDLE: f32 = 9.0;
/// How near a press must land to take a handle, in pixels.
const REACH: f32 = 18.0;
/// The lines across the frequencies; the decades among them are written.
const GRID_HZ: [f32; 9] = [
    50.0, 100.0, 200.0, 500.0, 1_000.0, 2_000.0, 5_000.0, 10_000.0, 20_000.0,
];
const WRITTEN_HZ: [f32; 3] = [100.0, 1_000.0, 10_000.0];
/// One semitone: a step of the arrows across.
const SEMITONE: f32 = 1.059_463_1;

/// The summed gain in dB of `points` at `freq`.
pub fn response_db(points: &[Point], freq: f32) -> f64 {
    points
        .iter()
        .filter(|point| point.gain != 0.0)
        .map(|point| coefficients(point).db_at(RATE, freq))
        .sum()
}

fn coefficients(point: &Point) -> BiquadCoeffs {
    match point.shape {
        Shape::LowShelf => BiquadCoeffs::low_shelf(RATE, point.freq, point.q, point.gain),
        Shape::Peak => BiquadCoeffs::peaking(RATE, point.freq, point.q, point.gain),
        Shape::HighShelf => BiquadCoeffs::high_shelf(RATE, point.freq, point.q, point.gain),
    }
}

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

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct EqGraph {
        pub(super) points: RefCell<Vec<Point>>,
        pub(super) limits: Cell<Option<Limits>>,
        pub(super) chosen: Cell<usize>,
        pub(super) hovered: Cell<Option<usize>>,
        /// The point being dragged, and its point when the drag began.
        pub(super) dragging: Cell<Option<(usize, Point)>>,
        /// The spectrum's bands in dBFS, the lowest first, and the
        /// frequency each starts and ends at.
        pub(super) spectrum: RefCell<Option<(Vec<f32>, f32, f32)>>,
        /// What comes out reaches full scale: its loudest bands turn red.
        pub(super) clipping: Cell<bool>,
        /// The curve's points as drawn, for the size they were drawn at.
        pub(super) curve: RefCell<Option<(f32, f32, Vec<(f32, f32)>)>>,
        pub(super) on_changed: RefCell<Option<Changed>>,
        pub(super) on_chosen: RefCell<Option<Chosen>>,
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
        fn constructed(&self) {
            self.parent_constructed();
            let graph = self.obj();
            graph.set_focusable(true);
            graph.set_has_tooltip(true);
            graph.connect_gestures();
        }
    }

    impl WidgetImpl for EqGraph {
        fn measure(&self, orientation: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            match orientation {
                gtk::Orientation::Horizontal => (280, 560, -1, -1),
                _ => (240, 300, -1, -1),
            }
        }

        fn size_allocate(&self, _width: i32, _height: i32, _baseline: i32) {
            self.curve.replace(None);
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let graph = self.obj();
            let Some(limits) = self.limits.get() else {
                return;
            };
            let plot = graph.plot();
            let ink = graph.color();
            let accent = adw::StyleManager::default().accent_color_rgba();
            graph.grid(snapshot, &plot, &ink, limits);
            graph.spectrum(snapshot, &plot);
            graph.curve(snapshot, &plot, &accent, limits);
            graph.handles(snapshot, &plot, (&ink, &accent), limits);
        }
    }
}

glib::wrapper! {
    /// See the module's documentation.
    pub struct EqGraph(ObjectSubclass<imp::EqGraph>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for EqGraph {
    fn default() -> Self {
        glib::Object::new()
    }
}

/// Where the plot sits in the widget: left, top, width, height.
#[derive(Clone, Copy)]
struct Plot {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

impl Plot {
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
}

impl EqGraph {
    /// The graph of `points`, each kept within `limits`.
    pub fn new(points: Vec<Point>, limits: Limits) -> Self {
        let graph = Self::default();
        graph.imp().limits.set(Some(limits));
        graph.imp().points.replace(points);
        graph.update_property(&[gtk::accessible::Property::Label(&tr("Equalizer curve"))]);
        graph.describe();
        graph
    }

    /// Show `points` as they are now, a change from elsewhere: no callback
    /// runs.
    pub fn set_points(&self, points: &[Point]) {
        if *self.imp().points.borrow() == points {
            return;
        }
        self.imp().points.replace(points.to_vec());
        self.imp().curve.replace(None);
        self.describe();
        self.queue_draw();
    }

    pub fn points(&self) -> Vec<Point> {
        self.imp().points.borrow().clone()
    }

    pub fn chosen(&self) -> usize {
        self.imp().chosen.get()
    }

    /// Choose point `index`, whose numbers the owner shows.
    pub fn choose(&self, index: usize) {
        if index >= self.imp().points.borrow().len() || index == self.chosen() {
            return;
        }
        self.imp().chosen.set(index);
        self.describe();
        self.queue_draw();
        if let Some(chosen) = self.imp().on_chosen.borrow().as_ref() {
            chosen(index);
        }
    }

    /// The spectrum of what comes out: `bands` in dBFS, spaced evenly on a
    /// log scale from `low` to `high` Hz; `None` while nothing is measured.
    pub fn set_spectrum(&self, spectrum: Option<(&[f32], f32, f32)>) {
        let spectrum = spectrum.map(|(bands, low, high)| (bands.to_vec(), low, high));
        if *self.imp().spectrum.borrow() == spectrum {
            return;
        }
        self.imp().spectrum.replace(spectrum);
        self.queue_draw();
    }

    /// Whether what comes out reaches full scale, which marks in red the
    /// bands within [`CLIPPING_RANGE_DB`] of the loudest.
    pub fn set_clipping(&self, clipping: bool) {
        if self.imp().clipping.replace(clipping) != clipping {
            self.queue_draw();
        }
    }

    /// The middle of the spectrum's loudest band, in Hz.
    pub fn loudest(&self) -> Option<f32> {
        let spectrum = self.imp().spectrum.borrow();
        let (bands, low, high) = spectrum.as_ref()?;
        let index = (0..bands.len()).max_by(|a, b| bands[*a].total_cmp(&bands[*b]))?;
        let ratio = (high / low).powf(1.0 / bands.len() as f32);
        Some(low * ratio.powf(index as f32 + 0.5))
    }

    /// Run `changed` with each point the person moves, as it moves.
    pub fn connect_changed(&self, changed: impl Fn(usize, Point) + 'static) {
        self.imp().on_changed.replace(Some(Box::new(changed)));
    }

    /// Run `chosen` with the point the person chooses.
    pub fn connect_chosen(&self, chosen: impl Fn(usize) + 'static) {
        self.imp().on_chosen.replace(Some(Box::new(chosen)));
    }

    /// Set point `index` to `point`, kept within the limits, and tell the
    /// owner, as a move of the person's.
    pub fn change(&self, index: usize, point: Point) {
        let Some(limits) = self.imp().limits.get() else {
            return;
        };
        let point = Point {
            shape: point.shape,
            freq: point.freq.clamp(limits.freq.0, limits.freq.1),
            gain: ((point.gain * 10.0).round() / 10.0).clamp(-limits.gain, limits.gain),
            q: point.q.clamp(limits.q.0, limits.q.1),
        };
        {
            let mut points = self.imp().points.borrow_mut();
            let Some(slot) = points.get_mut(index) else {
                return;
            };
            if *slot == point {
                return;
            }
            *slot = point;
        }
        self.imp().curve.replace(None);
        self.describe();
        self.queue_draw();
        if let Some(changed) = self.imp().on_changed.borrow().as_ref() {
            changed(index, point);
        }
    }

    fn plot(&self) -> Plot {
        let width = self.width() as f32;
        let height = self.height() as f32;
        Plot {
            x: LEFT,
            y: TOP,
            width: (width - LEFT - RIGHT).max(1.0),
            height: (height - TOP - BOTTOM).max(1.0),
        }
    }

    /// The gain the axis shows above and below 0 dB: the limits' when they
    /// are small, else enough for the points, in steps of 12 dB.
    fn range(&self, limits: Limits) -> f32 {
        if limits.gain <= 15.0 {
            return limits.gain;
        }
        let largest = self
            .imp()
            .points
            .borrow()
            .iter()
            .map(|point| point.gain.abs())
            .fold(0.0, f32::max);
        ((largest / 12.0).ceil() * 12.0).clamp(12.0, limits.gain)
    }

    /// The chosen point and how to move it, for a screen reader.
    fn describe(&self) {
        let points = self.imp().points.borrow();
        let Some(point) = points.get(self.chosen()) else {
            return;
        };
        let said = tr("Point {number}: {frequency}, {gain}, width {width}")
            .replace("{number}", &(self.chosen() + 1).to_string())
            .replace("{frequency}", &frequency_text(point.freq))
            .replace(
                "{gain}",
                &with_unit(&decimal(f64::from(point.gain), 1), Unit::Db),
            )
            .replace("{width}", &decimal(f64::from(point.q), 2));
        self.update_property(&[gtk::accessible::Property::Description(&said)]);
    }

    /// The point whose handle is nearest `(x, y)`, within reach.
    fn point_at(&self, x: f32, y: f32) -> Option<usize> {
        let limits = self.imp().limits.get()?;
        let (plot, range) = (self.plot(), self.range(limits));
        self.imp()
            .points
            .borrow()
            .iter()
            .enumerate()
            .map(|(index, point)| {
                let dx = plot.x_of(point.freq) - x;
                let dy = plot.y_of(point.gain.clamp(-range, range), range) - y;
                (index, dx.hypot(dy))
            })
            .filter(|(_, distance)| *distance <= REACH)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(index, _)| index)
    }

    fn connect_gestures(&self) {
        let drag = gtk::GestureDrag::new();
        drag.connect_drag_begin(glib::clone!(
            #[weak(rename_to = graph)]
            self,
            move |drag, x, y| {
                let Some(index) = graph.point_at(x as f32, y as f32) else {
                    drag.set_state(gtk::EventSequenceState::Denied);
                    return;
                };
                graph.grab_focus();
                graph.choose(index);
                let point = graph.imp().points.borrow()[index];
                graph.imp().dragging.set(Some((index, point)));
            }
        ));
        drag.connect_drag_update(glib::clone!(
            #[weak(rename_to = graph)]
            self,
            move |drag, dx, dy| {
                let (Some((index, start)), Some(limits)) =
                    (graph.imp().dragging.get(), graph.imp().limits.get())
                else {
                    return;
                };
                // Shift moves a quarter as far, for fine steps.
                let fine = drag
                    .current_event_state()
                    .contains(gtk::gdk::ModifierType::SHIFT_MASK);
                let scale = if fine { 0.25 } else { 1.0 };
                let (plot, range) = (graph.plot(), graph.range(limits));
                let x = plot.x_of(start.freq) + dx as f32 * scale;
                let y = plot.y_of(start.gain, range) + dy as f32 * scale;
                let point = Point {
                    freq: plot.hz_at(x),
                    gain: plot.db_at(y, range),
                    ..start
                };
                graph.change(index, point);
            }
        ));
        drag.connect_drag_end(glib::clone!(
            #[weak(rename_to = graph)]
            self,
            move |_, _, _| graph.imp().dragging.set(None)
        ));
        self.add_controller(drag);

        let click = gtk::GestureClick::new();
        click.connect_pressed(glib::clone!(
            #[weak(rename_to = graph)]
            self,
            move |_, presses, x, y| {
                if presses == 2
                    && let Some(index) = graph.point_at(x as f32, y as f32)
                {
                    let point = graph.imp().points.borrow()[index];
                    graph.change(index, Point { gain: 0.0, ..point });
                }
            }
        ));
        self.add_controller(click);

        let motion = gtk::EventControllerMotion::new();
        motion.connect_motion(glib::clone!(
            #[weak(rename_to = graph)]
            self,
            move |_, x, y| {
                let hovered = graph.point_at(x as f32, y as f32);
                if graph.imp().hovered.replace(hovered) != hovered {
                    graph.set_cursor_from_name(hovered.map(|_| "grab"));
                    graph.queue_draw();
                }
            }
        ));
        motion.connect_leave(glib::clone!(
            #[weak(rename_to = graph)]
            self,
            move |_| {
                if graph.imp().hovered.replace(None).is_some() {
                    graph.set_cursor_from_name(None);
                    graph.queue_draw();
                }
            }
        ));
        self.add_controller(motion);

        let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        scroll.connect_scroll(glib::clone!(
            #[weak(rename_to = graph)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, _, dy| {
                // Over a handle the wheel widens or narrows its point;
                // elsewhere it scrolls the page.
                let Some(index) = graph.imp().hovered.get() else {
                    return glib::Propagation::Proceed;
                };
                graph.choose(index);
                let point = graph.imp().points.borrow()[index];
                let q = point.q * 1.1f32.powf(-dy as f32);
                graph.change(index, Point { q, ..point });
                glib::Propagation::Stop
            }
        ));
        self.add_controller(scroll);

        let keys = gtk::EventControllerKey::new();
        keys.connect_key_pressed(glib::clone!(
            #[weak(rename_to = graph)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, key, _, modifiers| graph.key(key, modifiers)
        ));
        self.add_controller(keys);

        self.connect_query_tooltip(|graph, x, y, _, tooltip| {
            let Some(index) = graph.point_at(x as f32, y as f32) else {
                return false;
            };
            let point = graph.imp().points.borrow()[index];
            tooltip.set_text(Some(
                &tr("Point {number}: {frequency}, {gain}, width {width}")
                    .replace("{number}", &(index + 1).to_string())
                    .replace("{frequency}", &frequency_text(point.freq))
                    .replace(
                        "{gain}",
                        &with_unit(&decimal(f64::from(point.gain), 1), Unit::Db),
                    )
                    .replace("{width}", &decimal(f64::from(point.q), 2)),
            ));
            true
        });
    }

    /// The keyboard: the arrows move the chosen point, Page Up and Down its
    /// width, Ctrl with Left or Right chooses its neighbor in frequency,
    /// Delete puts its gain back to 0 dB. Shift makes each step finer.
    fn key(&self, key: gtk::gdk::Key, modifiers: gtk::gdk::ModifierType) -> glib::Propagation {
        use gtk::gdk::{Key, ModifierType};
        let index = self.chosen();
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
            Key::Left => Point {
                freq: point.freq / across,
                ..point
            },
            Key::Right => Point {
                freq: point.freq * across,
                ..point
            },
            Key::Up => Point {
                gain: point.gain + step,
                ..point
            },
            Key::Down => Point {
                gain: point.gain - step,
                ..point
            },
            Key::Page_Up => Point {
                q: point.q * width,
                ..point
            },
            Key::Page_Down => Point {
                q: point.q / width,
                ..point
            },
            Key::Delete | Key::BackSpace => Point { gain: 0.0, ..point },
            _ => return glib::Propagation::Proceed,
        };
        self.change(index, moved);
        glib::Propagation::Stop
    }

    /// The point next to `index` in frequency, above it when `up`.
    fn neighbor(&self, index: usize, up: bool) -> Option<usize> {
        let points = self.imp().points.borrow();
        let mut order: Vec<usize> = (0..points.len()).collect();
        order.sort_by(|a, b| points[*a].freq.total_cmp(&points[*b].freq));
        let at = order.iter().position(|each| *each == index)?;
        let next = if up {
            at.checked_add(1)?
        } else {
            at.checked_sub(1)?
        };
        order.get(next).copied()
    }

    /// `text` at `at` in `color`, a caption's size; centered on `at.0`
    /// when `centered`, else ending at it.
    fn write(
        &self,
        snapshot: &gtk::Snapshot,
        at: (f32, f32),
        text: &str,
        color: &RGBA,
        centered: bool,
    ) {
        let layout = self.create_pango_layout(Some(text));
        let mut font = layout.context().font_description().unwrap_or_default();
        font.set_size(font.size() * 4 / 5);
        layout.set_font_description(Some(&font));
        let (width, height) = layout.pixel_size();
        let x = if centered {
            at.0 - width as f32 / 2.0
        } else {
            at.0 - width as f32
        };
        snapshot.save();
        snapshot.translate(&graphene::Point::new(x, at.1 - height as f32 / 2.0));
        snapshot.append_layout(&layout, color);
        snapshot.restore();
    }

    fn line(snapshot: &gtk::Snapshot, from: (f32, f32), to: (f32, f32), color: &RGBA, width: f32) {
        let builder = gsk::PathBuilder::new();
        builder.move_to(from.0, from.1);
        builder.line_to(to.0, to.1);
        snapshot.append_stroke(&builder.to_path(), &gsk::Stroke::new(width), color);
    }

    /// The lines every 6 dB (12 on a wider axis) with their numbers at the
    /// left, 0 dB stronger, and the frequencies across the bottom.
    fn grid(&self, snapshot: &gtk::Snapshot, plot: &Plot, ink: &RGBA, limits: Limits) {
        let range = self.range(limits);
        let step = if range > 15.0 { 12.0 } else { 6.0 };
        let faint = ink.with_alpha(ink.alpha() * 0.1);
        let zero = ink.with_alpha(ink.alpha() * 0.3);
        let label = ink.with_alpha(ink.alpha() * 0.6);
        let mut db = -range;
        while db <= range + 0.01 {
            let y = plot.y_of(db, range);
            let color = if db == 0.0 { &zero } else { &faint };
            Self::line(snapshot, (plot.x, y), (plot.x + plot.width, y), color, 1.0);
            let number = if db > 0.0 {
                format!("+{}", decimal(f64::from(db), 0))
            } else {
                decimal(f64::from(db), 0)
            };
            self.write(snapshot, (plot.x - 6.0, y), &number, &label, false);
            db += step;
        }
        for hz in GRID_HZ {
            let x = plot.x_of(hz);
            Self::line(
                snapshot,
                (x, plot.y),
                (x, plot.y + plot.height),
                &faint,
                1.0,
            );
            let bottom = plot.y + plot.height + BOTTOM / 2.0 + 2.0;
            if WRITTEN_HZ.contains(&hz) {
                self.write(snapshot, (x, bottom), &frequency_text(hz), &label, true);
            }
        }
    }

    /// The spectrum as a filled shape from the bottom through the middle of
    /// each band, colored by zone as a meter: green under −20 dBFS, yellow
    /// to −9, red above.
    fn spectrum(&self, snapshot: &gtk::Snapshot, plot: &Plot) {
        let spectrum = self.imp().spectrum.borrow();
        let Some((bands, low, high)) = spectrum.as_ref() else {
            return;
        };
        if bands.is_empty() {
            return;
        }
        let y_of = |db: f32| {
            let t = ((db - SPECTRUM_FLOOR_DB) / -SPECTRUM_FLOOR_DB).clamp(0.0, 1.0);
            plot.y + plot.height * (1.0 - t)
        };
        let ratio = (high / low).powf(1.0 / bands.len() as f32);
        let bottom = plot.y + plot.height;
        let builder = gsk::PathBuilder::new();
        builder.move_to(plot.x_of(*low), bottom);
        for (index, db) in bands.iter().enumerate() {
            let start = low * ratio.powi(index as i32);
            let middle = (plot.x_of(start) + plot.x_of(start * ratio)) / 2.0;
            builder.line_to(middle, y_of(*db));
        }
        builder.line_to(plot.x_of(*high), bottom);
        builder.close();
        let shape = builder.to_path();
        // The same shape in each zone's strip, as a meter's bar is.
        let (yellow, red) = (y_of(SPECTRUM_ZONES_DB.0), y_of(SPECTRUM_ZONES_DB.1));
        let strips = [(yellow, bottom), (red, yellow), (plot.y, red)];
        for ((top, end), color) in strips.into_iter().zip(&ZONE_COLORS) {
            snapshot.push_clip(&graphene::Rect::new(plot.x, top, plot.width, end - top));
            snapshot.append_fill(&shape, gsk::FillRule::Winding, color);
            snapshot.pop();
        }
        if !self.imp().clipping.get() {
            return;
        }
        // The shape itself in red over each run of those bands, so its
        // outline stays and no seam shows between neighbors.
        let loudest = bands.iter().copied().fold(SPECTRUM_FLOOR_DB, f32::max);
        let mut runs: Vec<(f32, f32)> = Vec::new();
        for (index, db) in bands.iter().enumerate() {
            if *db < loudest - CLIPPING_RANGE_DB {
                continue;
            }
            let start = low * ratio.powi(index as i32);
            let (x1, x2) = (plot.x_of(start), plot.x_of(start * ratio));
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
    fn curve(&self, snapshot: &gtk::Snapshot, plot: &Plot, accent: &RGBA, limits: Limits) {
        let range = self.range(limits);
        let mut cached = self.imp().curve.borrow_mut();
        let fresh = cached
            .as_ref()
            .is_some_and(|(width, height, _)| *width == plot.width && *height == plot.height);
        if !fresh {
            let points = self.imp().points.borrow();
            let steps = plot.width.ceil().max(2.0) as u32;
            let along = (0..=steps)
                .map(|step| {
                    let x = plot.x + plot.width * step as f32 / steps as f32;
                    let db = response_db(&points, plot.hz_at(x)) as f32;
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
        snapshot.append_stroke(&line.to_path(), &stroke, accent);
    }

    /// A numbered handle for each point: the chosen one filled with the
    /// accent, one at 0 dB hollow, a hovered one larger.
    fn handles(
        &self,
        snapshot: &gtk::Snapshot,
        plot: &Plot,
        (ink, accent): (&RGBA, &RGBA),
        limits: Limits,
    ) {
        let range = self.range(limits);
        let points = self.imp().points.borrow();
        let (chosen, hovered) = (self.chosen(), self.imp().hovered.get());
        let background = adw::StyleManager::default();
        let surface = if background.is_dark() {
            RGBA::new(0.14, 0.14, 0.16, 1.0)
        } else {
            RGBA::WHITE
        };
        // The chosen one last, over its neighbors.
        let mut order: Vec<usize> = (0..points.len()).filter(|index| *index != chosen).collect();
        order.push(chosen);
        for index in order {
            let Some(point) = points.get(index) else {
                continue;
            };
            let (x, y) = (
                plot.x_of(point.freq),
                plot.y_of(point.gain.clamp(-range, range), range),
            );
            let radius = if hovered == Some(index) {
                HANDLE + 2.0
            } else {
                HANDLE
            };
            let circle = gsk::PathBuilder::new();
            circle.add_circle(&graphene::Point::new(x, y), radius);
            let circle = circle.to_path();
            let is_chosen = index == chosen;
            let (fill, edge, number) = if is_chosen {
                (*accent, *accent, RGBA::WHITE)
            } else if point.gain == 0.0 {
                (
                    surface,
                    ink.with_alpha(ink.alpha() * 0.4),
                    ink.with_alpha(ink.alpha() * 0.7),
                )
            } else {
                (surface, *accent, *ink)
            };
            snapshot.append_fill(&circle, gsk::FillRule::Winding, &fill);
            snapshot.append_stroke(&circle, &gsk::Stroke::new(1.5), &edge);
            self.write(snapshot, (x, y), &(index + 1).to_string(), &number, true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A peak's gain at its own frequency, and nothing far from it. Oracle:
    /// the RBJ cookbook's peaking filter is unity at DC and Nyquist and
    /// reaches its gain at the center.
    #[test]
    fn peak_reaches_its_gain() {
        let point = Point {
            shape: Shape::Peak,
            freq: 1_000.0,
            gain: 6.0,
            q: 1.0,
        };
        assert!((response_db(&[point], 1_000.0) - 6.0).abs() < 0.01);
        assert!(response_db(&[point], 20.0).abs() < 0.05);
        let flat = Point { gain: 0.0, ..point };
        assert_eq!(response_db(&[flat], 1_000.0), 0.0);
    }

    #[test]
    fn frequencies_written_as_the_axis() {
        assert_eq!(frequency_text(50.0), "50 Hz");
        assert_eq!(frequency_text(1_000.0), "1 kHz");
        assert_eq!(frequency_text(1_520.0), "1.5 kHz");
        assert_eq!(frequency_text(12_000.0), "12 kHz");
    }
}
