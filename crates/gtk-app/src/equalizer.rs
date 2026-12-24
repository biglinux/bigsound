//! An equalizer's panel, the same for what one hears and for the voice: the
//! graph of its twelve points over the live spectrum of what comes out, a
//! line under it that says what the curve does or that the sound is too
//! loud where a point boosts it, with a button that lowers those points and
//! one that undoes it, the chosen point's numbers to type, and the
//! automatic volume. [`listen`] and [`voice`] put it on their pages.
pub(crate) mod listen;
pub(crate) mod voice;

use crate::choices::choices_factory;
use crate::controls::{Unit, decimal, text, with_unit};
use crate::eq_graph::{BOOST_CAUSE_DB, EqGraph, HOT_RANGE_DB, Limits, frequency_text, reach_text};
use crate::tr;
use big_eq::POINTS;
use big_eq::parametric::{Band, Response};
use bigsound_audio::{SPECTRUM_BANDS, spectrum_band_hz};
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// How long the warning stays after the sound was last too loud.
const HOT_HELD: Duration = Duration::from_secs(3);
/// How long the line that says what Lower did stays, with Undo.
const FIXED_HELD: Duration = Duration::from_secs(12);
/// How far Lower takes the curve down where the sound is too loud: what the
/// protection took, at least this much.
const LEAST_LOWERING_DB: f64 = 1.0;

/// The points before Lower and after it, and when: Undo brings the first
/// back while the curve is still the second.
struct Lowering {
    before: Vec<Band>,
    after: Vec<Band>,
    at: Instant,
}

/// Why the sound is too loud now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Loud {
    /// The protection lowers the volume this many dB to keep it whole.
    Protected(f32),
    /// The protection holds it at its limit, by an amount it does not tell.
    Limited,
    /// It reaches full scale and distorts.
    Distorting,
}

/// What the person did on the panel.
pub(crate) enum Shaped {
    /// The points as they are, while they move.
    Moving(Vec<Band>),
    /// The points as they are, the person let go of them.
    Settled(Vec<Band>),
    /// The automatic volume, on or off.
    AutoVolume(bool),
}

/// The middle of band `index` of the fine spectrum, in Hz.
fn band_center(index: usize) -> f32 {
    let (low, high) = spectrum_band_hz(index);
    (low * high).sqrt()
}

/// `band`'s frequency, Q and gain at the precision the panel shows them,
/// as they are kept: a drag's float noise is no change.
pub(crate) fn kept(band: &Band) -> (f64, f64, f64) {
    let round = |value: f32, digits: i32| {
        let scale = 10f64.powi(digits);
        (f64::from(value) * scale).round() / scale
    };
    let (freq_digits, q_digits, gain_digits) = crate::eq_graph::KEPT_DIGITS;
    (
        round(band.freq_hz, freq_digits),
        round(band.q, q_digits),
        round(band.gain_db, gain_digits),
    )
}

/// Where the points cause what is too loud: the loudest band of `held`,
/// the spectrum of what comes out, among those within [`HOT_RANGE_DB`] of
/// its loudest where `curve` boosts at least [`BOOST_CAUSE_DB`].
fn loud_boost(curve: &Response, held: &[f32; SPECTRUM_BANDS]) -> Option<f32> {
    let loudest = held.iter().copied().fold(f32::MIN, f32::max);
    (0..SPECTRUM_BANDS)
        .filter(|index| held[*index] >= loudest - HOT_RANGE_DB)
        .filter(|index| curve.db_at(band_center(*index)) >= BOOST_CAUSE_DB)
        .max_by(|a, b| held[*a].total_cmp(&held[*b]))
        .map(band_center)
}

/// The points that, lowered, take the curve down by `need` dB where the
/// points cause what is too loud (see [`loud_boost`]), and that frequency;
/// `None` when no point boosts there. Each boost is lowered by its share of
/// the level there: how much the curve there follows it, times its gain.
/// Only boosts are lowered, never below 0 dB, and no frequency or width
/// moves.
pub(crate) fn lowered(
    points: &[Band; POINTS],
    rate: f32,
    held: &[f32; SPECTRUM_BANDS],
    need: f64,
) -> Option<([Band; POINTS], f32)> {
    let freq = loud_boost(&big_eq::curve(rate, 0.0, points), held)?;
    let level = |points: &[Band; POINTS]| big_eq::curve(rate, 0.0, points).db_at(freq);
    let boost = level(points);
    let target = boost - need.max(LEAST_LOWERING_DB).min(boost);
    let mut lowered = *points;
    for _ in 0..3 {
        let now = level(&lowered);
        let excess = now - target;
        if excess <= 0.05 {
            break;
        }
        let shares: Vec<f64> = (0..POINTS)
            .map(|index| {
                if lowered[index].gain_db <= 0.0 {
                    return 0.0;
                }
                let mut raised = lowered;
                raised[index].gain_db += 1.0;
                let follows = (level(&raised) - now).max(0.0);
                follows * f64::from(lowered[index].gain_db)
            })
            .collect();
        let total: f64 = shares.iter().sum();
        if total <= 0.0 {
            break;
        }
        for (point, share) in lowered.iter_mut().zip(&shares) {
            if *share > 0.0 {
                let lower = (excess * share / total) as f32;
                point.gain_db = ((point.gain_db - lower) * 10.0).round().max(0.0) / 10.0;
            }
        }
    }
    (lowered != *points).then_some((lowered, freq))
}

/// The panel's line under the graph: what the curve does, the sound too
/// loud with Lower, or what Lower did with Undo. One place for the three,
/// so nothing under it moves when it changes.
struct Status {
    stack: gtk::Stack,
    legend: gtk::Label,
    hot: gtk::Label,
    lower: gtk::Button,
    fixed: gtk::Label,
    undo: gtk::Button,
}

/// A line of the status: a caution icon or none, its words, and its button.
fn status_line(icon: Option<&str>, button: &gtk::Button) -> (gtk::Box, gtk::Label) {
    let line = gtk::Box::builder().spacing(10).build();
    if let Some(icon) = icon {
        let image = gtk::Image::from_icon_name(icon);
        image.set_valign(gtk::Align::Center);
        line.append(&image);
    }
    let label = gtk::Label::builder()
        .xalign(0.0)
        .wrap(true)
        .hexpand(true)
        .valign(gtk::Align::Center)
        .build();
    line.append(&label);
    button.set_valign(gtk::Align::Center);
    line.append(button);
    (line, label)
}

impl Status {
    fn new() -> Self {
        let stack = gtk::Stack::builder().vhomogeneous(true).build();
        let legend = gtk::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .valign(gtk::Align::Center)
            .css_classes(["caption", "dim-label"])
            .build();
        stack.add_named(&legend, Some("quiet"));
        let lower = gtk::Button::with_label(&tr("Lower these points"));
        let (hot_line, hot) = status_line(Some("dialog-warning-symbolic"), &lower);
        hot_line.add_css_class("advice");
        hot_line.add_css_class("caution");
        stack.add_named(&hot_line, Some("hot"));
        let undo = gtk::Button::with_label(&tr("Undo"));
        let (fixed_line, fixed) = status_line(None, &undo);
        stack.add_named(&fixed_line, Some("fixed"));
        stack.set_visible_child_name("quiet");
        Status {
            stack,
            legend,
            hot,
            lower,
            fixed,
            undo,
        }
    }

    /// Show the line `name`; a screen reader hears a warning or what Lower
    /// did once, when it appears. The keyboard focus on the line going away
    /// moves to the new line's button, or to `graph`'s chosen point when it has none.
    fn show(&self, name: &str, graph: &EqGraph) {
        if self.stack.visible_child_name().as_deref() == Some(name) {
            return;
        }
        let focused = self
            .stack
            .root()
            .and_then(|root| root.focus())
            .is_some_and(|focus| focus.is_ancestor(&self.stack));
        self.stack.set_visible_child_name(name);
        if focused {
            match name {
                "hot" => {
                    self.lower.grab_focus();
                }
                "fixed" => {
                    self.undo.grab_focus();
                }
                _ => graph.focus_chosen(),
            }
        }
        let said = match name {
            "hot" => self.hot.text(),
            "fixed" => self.fixed.text(),
            _ => return,
        };
        crate::announce(&self.stack, &said);
    }
}

pub(crate) struct EqPanel {
    /// The panel's groups, in order, for its page.
    pub(crate) groups: [adw::PreferencesGroup; 3],
    pub(crate) graph: EqGraph,
    status: Status,
    /// Which point the numbers under it are: a choice of the twelve.
    point: adw::ComboRow,
    reset: gtk::Button,
    frequency: adw::SpinRow,
    gain: adw::SpinRow,
    width: adw::SpinRow,
    auto_volume: adw::SwitchRow,
    /// When the sound was last too loud where a point boosts it, how, and
    /// near which frequency in Hz.
    loud: Cell<Option<(Instant, Loud, f32)>>,
    /// What Lower did, while Undo can take it back.
    undo: RefCell<Option<Lowering>>,
    /// The rate the filters run at.
    rate: Cell<f32>,
    /// Set while the panel shows a value, which it then does not tell.
    updating: Cell<bool>,
    on_shaped: RefCell<Option<OnShaped>>,
}

/// What hears the person shape the panel.
type OnShaped = Box<dyn Fn(Shaped)>;

/// A row to type one number of the chosen point.
fn spin(title: &str, range: (f64, f64), step: f64, digits: u32) -> adw::SpinRow {
    let row = adw::SpinRow::with_range(range.0, range.1, step);
    row.set_title(title);
    row.set_digits(digits);
    row
}

/// What `row` holds, or `exact` while the row shows `exact` at its digits: a
/// row that loses focus sets its rounded text as its value, which is no
/// change of the point.
fn typed_or(row: &adw::SpinRow, exact: f32) -> f32 {
    let scale = 10f64.powi(row.digits() as i32);
    if (row.value() * scale).round() == (f64::from(exact) * scale).round() {
        exact
    } else {
        row.value() as f32
    }
}

impl EqPanel {
    /// A panel of `points` within `limits`, whose automatic volume `about`
    /// explains.
    pub(crate) fn new(points: Vec<Band>, limits: Limits, about: &str) -> Rc<Self> {
        let numbers: Vec<String> = (1..=points.len()).map(|n| n.to_string()).collect();
        let numbers: Vec<&str> = numbers.iter().map(String::as_str).collect();
        // Every point can be chosen; the factory names each item for a
        // screen reader, as every choice row's does (clippy.toml).
        let choices = Rc::default();
        let point = adw::ComboRow::builder()
            .title(tr("Point"))
            .model(&gtk::StringList::new(&numbers))
            .factory(&choices_factory(&choices))
            .list_factory(&choices_factory(&choices))
            .build();
        let reset = gtk::Button::builder()
            .label(tr("Back to 0 dB"))
            .valign(gtk::Align::Center)
            .build();
        point.add_suffix(&reset);
        let gain = f64::from(limits.gain);
        let freq = (f64::from(limits.freq.0), f64::from(limits.freq.1));
        let q = (f64::from(limits.q.0), f64::from(limits.q.1));
        let titled = |title: String, unit| format!("{title} ({})", with_unit("", unit).trim());
        let frequency = spin(&titled(tr("Frequency"), Unit::Hz), freq, 1.0, 0);
        let gain = spin(&titled(tr("Gain"), Unit::Db), (-gain, gain), 0.1, 1);
        let width = spin(&tr("Width"), q, 0.01, 2);
        let auto_volume = adw::SwitchRow::builder()
            .use_markup(false)
            .title(tr("Automatic volume"))
            .subtitle(about)
            .build();
        let graph = EqGraph::new(points, limits);
        let status = Status::new();

        let card = gtk::Box::builder()
            .css_classes(["card", "eq-graph-card"])
            .build();
        graph.set_hexpand(true);
        card.append(&graph);
        let column = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(8)
            .build();
        column.append(&card);
        column.append(&status.stack);
        let graph_group = adw::PreferencesGroup::new();
        graph_group.add(&column);
        let point_group = adw::PreferencesGroup::new();
        for row in [
            point.upcast_ref::<gtk::Widget>(),
            frequency.upcast_ref(),
            gain.upcast_ref(),
            width.upcast_ref(),
        ] {
            point_group.add(row);
        }
        let volume_group = adw::PreferencesGroup::new();
        volume_group.add(&auto_volume);

        let panel = Rc::new(EqPanel {
            groups: [graph_group, point_group, volume_group],
            graph,
            status,
            point,
            reset,
            frequency,
            gain,
            width,
            auto_volume,
            loud: Cell::new(None),
            undo: RefCell::new(None),
            rate: Cell::new(48_000.0),
            updating: Cell::new(false),
            on_shaped: RefCell::new(None),
        });
        panel.connect();
        panel.show_point();
        panel.describe();
        panel
    }

    /// Run `shaped` with what the person does on the panel.
    pub(crate) fn connect_shaped(&self, shaped: impl Fn(Shaped) + 'static) {
        self.on_shaped.replace(Some(Box::new(shaped)));
    }

    fn tell(&self, shaped: Shaped) {
        let edit = !matches!(shaped, Shaped::AutoVolume(_));
        if let Some(on_shaped) = self.on_shaped.borrow().as_ref() {
            on_shaped(shaped);
        }
        // An edit after Lower ends its Undo, also while no reading comes.
        if edit && self.undo.borrow().is_some() {
            self.show_status();
        }
    }

    fn connect(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.graph.connect_changed(move |_, _| {
            if let Some(panel) = weak.upgrade() {
                panel.moved();
            }
        });
        let weak = Rc::downgrade(self);
        self.graph.connect_released(move || {
            if let Some(panel) = weak.upgrade()
                && !panel.updating.get()
            {
                panel.tell(Shaped::Settled(panel.graph.points()));
            }
        });
        let weak = Rc::downgrade(self);
        self.graph.connect_limited(move |limited| {
            if let Some(panel) = weak.upgrade() {
                panel.describe();
                // A key that moves nothing is otherwise silent, and a
                // loudness warning may hold the line's place on screen.
                if limited.is_some() {
                    crate::announce(&panel.status.stack, &panel.status.legend.text());
                }
            }
        });
        let weak = Rc::downgrade(self);
        self.graph.connect_chosen(move |_| {
            if let Some(panel) = weak.upgrade() {
                panel.show_point();
            }
        });
        for row in [&self.frequency, &self.gain, &self.width] {
            let weak = Rc::downgrade(self);
            row.connect_value_notify(move |_| {
                if let Some(panel) = weak.upgrade()
                    && !panel.updating.get()
                {
                    panel.typed();
                }
            });
        }
        let weak = Rc::downgrade(self);
        self.point.connect_selected_notify(move |row| {
            if let Some(panel) = weak.upgrade()
                && !panel.updating.get()
            {
                panel.graph.choose(row.selected() as usize);
            }
        });
        let weak = Rc::downgrade(self);
        self.reset.connect_clicked(move |_| {
            if let Some(panel) = weak.upgrade() {
                // The button turns insensitive under the focus: the point
                // shaped takes it.
                panel.graph.focus_chosen();
                let index = panel.graph.chosen();
                if let Some(point) = panel.graph.points().get(index).copied()
                    && panel.graph.change(
                        index,
                        Band {
                            gain_db: 0.0,
                            ..point
                        },
                    )
                {
                    panel.tell(Shaped::Settled(panel.graph.points()));
                }
            }
        });
        let weak = Rc::downgrade(self);
        self.auto_volume.connect_active_notify(move |row| {
            if let Some(panel) = weak.upgrade()
                && !panel.updating.get()
            {
                panel.tell(Shaped::AutoVolume(row.is_active()));
            }
        });
        let weak = Rc::downgrade(self);
        self.status.lower.connect_clicked(move |_| {
            if let Some(panel) = weak.upgrade() {
                panel.lower();
            }
        });
        let weak = Rc::downgrade(self);
        self.status.undo.connect_clicked(move |_| {
            if let Some(panel) = weak.upgrade() {
                // Undo hides itself under the focus: the point shaped takes it.
                panel.graph.focus_chosen();
                panel.take_back();
            }
        });
    }

    /// A point moved, by the person or by Lower.
    fn moved(&self) {
        self.show_point();
        self.describe();
        if !self.updating.get() {
            self.tell(Shaped::Moving(self.graph.points()));
        }
    }

    /// The chosen point's numbers were typed.
    fn typed(&self) {
        let index = self.graph.chosen();
        let Some(point) = self.graph.points().get(index).copied() else {
            return;
        };
        let typed = Band {
            freq_hz: typed_or(&self.frequency, point.freq_hz),
            gain_db: typed_or(&self.gain, point.gain_db),
            q: typed_or(&self.width, point.q),
            ..point
        };
        if self.graph.change(index, typed) {
            self.tell(Shaped::Settled(self.graph.points()));
        } else {
            // Refused or held at a limit: the numbers show the point as it
            // stays.
            self.show_point();
        }
    }

    /// The chosen point's name and numbers.
    fn show_point(&self) {
        let index = self.graph.chosen();
        let Some(point) = self.graph.points().get(index).copied() else {
            return;
        };
        let updating = self.updating.replace(true);
        self.point.set_selected(index as u32);
        self.point.set_subtitle(&reach_text(&point));
        self.frequency.set_value(f64::from(point.freq_hz));
        self.gain.set_value(f64::from(point.gain_db));
        self.width.set_value(f64::from(point.q));
        self.reset.set_sensitive(point.gain_db != 0.0);
        self.updating.set(updating);
    }

    /// How far the curve goes up and down, or which point its neighbors
    /// hold back.
    fn describe(&self) {
        if let Some(index) = self.graph.limited() {
            self.status.legend.set_text(
                &tr("Point {number} is limited by the points beside it: move them too to take it further.")
                    .replace("{number}", &(index + 1).to_string()),
            );
            return;
        }
        let response = self.graph.response();
        let (mut low, mut high) = (f64::MAX, f64::MIN);
        for step in 0..=200 {
            let freq = 20.0 * 1000f64.powf(f64::from(step) / 200.0);
            let db = response.db_at(freq as f32);
            low = low.min(db);
            high = high.max(db);
        }
        let round = |db: f64| (db * 10.0).round() / 10.0;
        let said = if high - low < 0.05 {
            tr("Flat: the sound passes unchanged.")
        } else {
            tr("Together the points go from {low} to {high}.")
                .replace("{low}", &text(round(low), Unit::Db))
                .replace("{high}", &text(round(high), Unit::Db))
        };
        self.status.legend.set_text(&said);
    }

    /// Show `points` and the automatic volume as they play now: a change
    /// from elsewhere, which the panel does not tell. A point the person
    /// holds keeps where they hold it: a reading from before would pull it
    /// back.
    pub(crate) fn show(&self, points: &[Band], auto_volume: bool) {
        let updating = self.updating.replace(true);
        // Compared as kept: a reading of the points just saved is no change.
        let shown = self.graph.points();
        let same = shown.len() == points.len()
            && shown
                .iter()
                .zip(points)
                .all(|(shown, point)| shown.kind == point.kind && kept(shown) == kept(point));
        if !same && !self.graph.is_held() {
            self.graph.set_points(points);
            self.show_point();
            self.describe();
        }
        self.auto_volume.set_active(auto_volume);
        self.updating.set(updating);
    }

    /// The rate the filters run at, which the curve and Lower compute at.
    pub(crate) fn set_sample_rate(&self, rate: f32) {
        if rate > 0.0 {
            self.rate.set(rate);
            self.graph.set_sample_rate(rate);
        }
    }

    /// Take a reading of the spectrum of what comes out; `None` while
    /// nothing is measured.
    pub(crate) fn spectrum(&self, bands: Option<&[f32; SPECTRUM_BANDS]>) {
        self.graph.set_spectrum(bands);
        if bands.is_none() {
            self.loud.set(None);
            self.show_status();
        }
    }

    /// Whether the sound is too loud now, and why: a warning while the
    /// points cause it, which stays [`HOT_HELD`] after it was last.
    pub(crate) fn loudness(&self, loud: Option<Loud>) {
        let now = Instant::now();
        let cause = self.cause();
        match loud.zip(cause) {
            Some((loud, freq)) => self.loud.set(Some((now, loud, freq))),
            None => {
                // Held only while the points still boost where it was loud:
                // Lower has nothing to take back otherwise.
                if cause.is_none()
                    || self
                        .loud
                        .get()
                        .is_some_and(|(at, _, _)| now.duration_since(at) > HOT_HELD)
                {
                    self.loud.set(None);
                }
            }
        }
        self.show_status();
    }

    /// Where the points cause what is too loud (see [`loud_boost`]).
    fn cause(&self) -> Option<f32> {
        loud_boost(&self.graph.response(), &self.graph.held_spectrum()?)
    }

    /// The status line as things are: what Lower did while Undo holds,
    /// else the warning while the sound is too loud, else the legend.
    fn show_status(&self) {
        if self.undoable().is_some() {
            self.status.show("fixed", &self.graph);
            self.graph.set_hot(false);
            return;
        }
        self.undo.replace(None);
        let Some((_, loud, freq)) = self.loud.get() else {
            self.status.show("quiet", &self.graph);
            self.graph.set_hot(false);
            return;
        };
        let near = frequency_text(freq);
        let said = match loud {
            Loud::Protected(db) => tr(
                "Too loud near {frequency}: the protection lowers the volume by {amount} to keep it from distorting.",
            )
            .replace("{frequency}", &near)
            .replace(
                "{amount}",
                &with_unit(&decimal(f64::from(db).round().max(1.0), 0), Unit::Db),
            ),
            Loud::Limited => tr(
                "Too loud near {frequency}: the protection holds it at its limit to keep it from distorting.",
            )
            .replace("{frequency}", &near),
            Loud::Distorting => {
                tr("The sound distorts near {frequency}, where the points raise it.")
                    .replace("{frequency}", &near)
            }
        };
        self.status.hot.set_text(&said);
        self.status.show("hot", &self.graph);
        // Whole bands turn red only where the sound distorts: the protection
        // lowers the volume and cuts nothing.
        self.graph.set_hot(loud == Loud::Distorting);
    }

    /// The points before Lower, while Undo can bring them back: for
    /// [`FIXED_HELD`], and only while the curve is still what Lower made.
    fn undoable(&self) -> Option<Vec<Band>> {
        let undo = self.undo.borrow();
        let Lowering { before, after, at } = undo.as_ref()?;
        let unchanged = self
            .graph
            .points()
            .iter()
            .map(kept)
            .eq(after.iter().map(kept));
        (unchanged && at.elapsed() < FIXED_HELD).then(|| before.clone())
    }

    /// Lower the points that boost where the sound is too loud, by what
    /// the protection took there, and offer to undo it.
    fn lower(self: &Rc<Self>) {
        let Some(held) = self.graph.held_spectrum() else {
            return;
        };
        let need = match self.loud.get() {
            Some((_, Loud::Protected(db), _)) => f64::from(db),
            _ => 3.0,
        };
        let Ok(before) = <[Band; POINTS]>::try_from(self.graph.points()) else {
            return;
        };
        let Some((after, _)) = lowered(&before, self.rate.get(), &held, need) else {
            return;
        };
        let changed: Vec<String> = before
            .iter()
            .zip(&after)
            .enumerate()
            .filter(|(_, (was, now))| was.gain_db != now.gain_db)
            .map(|(index, _)| (index + 1).to_string())
            .collect();
        let most = before
            .iter()
            .zip(&after)
            .map(|(was, now)| f64::from(was.gain_db - now.gain_db))
            .fold(0.0, f64::max);
        self.set_points(&after);
        self.loud.set(None);
        self.status.fixed.set_text(
            &gettextrs::ngettext(
                "Lowered point {points} by up to {amount}.",
                "Lowered points {points} by up to {amount}.",
                u32::try_from(changed.len()).unwrap_or(u32::MAX),
            )
            .replace("{points}", &changed.join(", "))
            .replace("{amount}", &with_unit(&decimal(most, 1), Unit::Db)),
        );
        self.undo.replace(Some(Lowering {
            before: before.to_vec(),
            after: after.to_vec(),
            at: Instant::now(),
        }));
        self.show_status();
        let weak = Rc::downgrade(self);
        gtk::glib::timeout_add_local_once(FIXED_HELD, move || {
            if let Some(panel) = weak.upgrade() {
                panel.show_status();
            }
        });
    }

    /// Bring back the points Lower changed.
    fn take_back(&self) {
        let Some(before) = self.undoable() else {
            return;
        };
        self.undo.replace(None);
        self.set_points(&before);
        self.show_status();
    }

    /// Play `points`, a change the panel made.
    fn set_points(&self, points: &[Band]) {
        self.graph.set_points(points);
        self.show_point();
        self.describe();
        self.tell(Shaped::Settled(points.to_vec()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use big_eq::LISTEN_POINTS;

    /// A spectrum loudest at `hz`, quiet elsewhere.
    fn loud_at(hz: f32) -> [f32; SPECTRUM_BANDS] {
        std::array::from_fn(|index| {
            let (low, high) = spectrum_band_hz(index);
            if (low..high).contains(&hz) {
                -3.0
            } else {
                -40.0
            }
        })
    }

    /// Lower takes the curve down where the sound is loudest among the
    /// boosts, from the points the curve follows there: at a point's own
    /// frequency that point alone. It leaves cuts, frequencies and widths
    /// alone and lowers no boost below 0 dB.
    #[test]
    fn lowers_the_boosts_where_loud() {
        let mut points = LISTEN_POINTS;
        points[6].gain_db = 6.0; // 1 kHz
        points[7].gain_db = 3.0; // 2 kHz
        points[1].gain_db = -4.0; // 64 Hz, a cut
        points[10].gain_db = 4.0; // the high shelf, far away
        let held = loud_at(1_000.0);
        let (after, freq) = lowered(&points, 48_000.0, &held, 3.0).unwrap();
        assert!((freq / 1_000.0 - 1.0).abs() < 0.05, "{freq}");
        let before = big_eq::curve(48_000.0, 0.0, &points).db_at(freq);
        let now = big_eq::curve(48_000.0, 0.0, &after).db_at(freq);
        assert!((before - now - 3.0).abs() < 0.2, "{before} -> {now}");
        assert!((after[6].gain_db - 3.0).abs() < 0.2, "{}", after[6].gain_db);
        assert_eq!((after[7].gain_db, after[10].gain_db), (3.0, 4.0));
        assert_eq!(after[1].gain_db, -4.0);
        for (was, now) in points.iter().zip(&after) {
            if was.gain_db >= 0.0 {
                assert!(now.gain_db >= 0.0, "{} -> {}", was.gain_db, now.gain_db);
            }
            assert_eq!(
                (was.freq_hz, was.q, was.kind),
                (now.freq_hz, now.q, now.kind)
            );
        }
    }

    /// No point boosts where the sound is loud: nothing to lower.
    #[test]
    fn nothing_to_lower_without_a_boost() {
        let mut points = LISTEN_POINTS;
        points[6].gain_db = -6.0;
        assert_eq!(lowered(&points, 48_000.0, &loud_at(1_000.0), 3.0), None);
    }
}
