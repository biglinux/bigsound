//! The Equalizer page of Listen: which curve plays, the graph of its twelve
//! points over the live spectrum of what comes out, and the chosen point's
//! numbers to type.
use crate::choices::choices_factory;
use crate::client::{Client, Command, send};
use crate::eq_graph::{EqGraph, Limits, Point, Shape, frequency_text};
use crate::{targets, tr};
use bigsound_audio::{
    CLIP_LEVEL, GlobalId, SPECTRUM_FINE_BANDS, SPECTRUM_FINE_HIGH_HZ, SPECTRUM_FINE_LOW_HZ,
};
use bigsound_core::state::State;
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::Cell;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

/// The twelve points as they start: each at 0 dB, a low shelf and a high
/// shelf among peaks. Six of them are the bands profiles name (see
/// [`NAMED`]).
const LAYOUT: [(Shape, f32, f32); 12] = [
    (Shape::Peak, 32.0, 1.0),
    (Shape::Peak, 64.0, 1.0),
    (Shape::LowShelf, 100.0, 0.707),
    (Shape::Peak, 200.0, 1.0),
    (Shape::Peak, 300.0, 1.0),
    (Shape::Peak, 600.0, 1.0),
    (Shape::Peak, 1_000.0, 1.0),
    (Shape::Peak, 2_000.0, 1.0),
    (Shape::Peak, 3_000.0, 1.0),
    (Shape::Peak, 6_000.0, 1.0),
    (Shape::HighShelf, 12_000.0, 0.707),
    (Shape::Peak, 16_000.0, 1.0),
];

/// The points profiles set, by their control.
const NAMED: [(usize, &str); 6] = [
    (2, "bigeq:low"),
    (4, "bigeq:300"),
    (6, "bigeq:1k"),
    (8, "bigeq:3k"),
    (9, "bigeq:6k"),
    (10, "bigeq:high"),
];

/// How long the warning stays after the sound last reached full scale.
const CLIP_HELD: Duration = Duration::from_secs(3);

const LIMITS: Limits = Limits {
    gain: 12.0,
    freq: (20.0, 20_000.0),
    q: (0.3, 8.0),
};

fn layout() -> Vec<Point> {
    LAYOUT
        .iter()
        .map(|&(shape, freq, q)| Point {
            shape,
            freq,
            gain: 0.0,
            q,
        })
        .collect()
}

pub struct Equalizer {
    pub page: adw::PreferencesPage,
    graph: EqGraph,
    curve: adw::ToggleGroup,
    head: gtk::Label,
    /// Which point the numbers under it are: a choice of the twelve.
    point: adw::ComboRow,
    reset: gtk::Button,
    frequency: adw::SpinRow,
    gain: adw::SpinRow,
    width: adw::SpinRow,
    legend: gtk::Label,
    /// Said while what comes out reaches full scale, near which frequency,
    /// in place of the legend.
    clipped: gtk::Stack,
    clipped_text: gtk::Label,
    /// When it last reached full scale.
    clipped_at: Cell<Option<Instant>>,
    client: Weak<Client>,
    /// Set while the page shows a value, which it then does not write.
    updating: Cell<bool>,
    /// The output whose spectrum the graph draws, while the page shows.
    analyzed: Cell<Option<GlobalId>>,
}

/// A row to type one number of the chosen point.
fn spin(title: &str, range: (f64, f64), step: f64, digits: u32) -> adw::SpinRow {
    let row = adw::SpinRow::with_range(range.0, range.1, step);
    row.set_title(title);
    row.set_digits(digits);
    row
}

impl Equalizer {
    pub fn new(client: &Weak<Client>) -> Rc<Self> {
        let curve = adw::ToggleGroup::builder()
            .homogeneous(true)
            .css_classes(["round"])
            .build();
        for (name, label) in [
            ("standard", tr("Standard")),
            ("flat", tr("Flat")),
            ("custom", tr("Custom")),
        ] {
            curve.add(adw::Toggle::builder().name(name).label(label).build());
        }
        let (line, said) = crate::home::advice();
        line.add_css_class("caution");
        line.set_visible(true);
        if let Some(icon) = line.first_child() {
            icon.set_valign(gtk::Align::Center);
        }
        let stack = gtk::Stack::builder().vhomogeneous(true).build();
        stack.add_named(&line, Some("clipped"));
        let clipped = (stack, said);
        let equalizer = Rc::new(Equalizer {
            page: adw::PreferencesPage::new(),
            graph: EqGraph::new(layout(), LIMITS),
            curve,
            head: gtk::Label::builder()
                .xalign(0.0)
                .wrap(true)
                .css_classes(["dim-label"])
                .build(),
            point: {
                let numbers: Vec<String> = (1..=LAYOUT.len()).map(|n| n.to_string()).collect();
                let numbers: Vec<&str> = numbers.iter().map(String::as_str).collect();
                // Every point can be chosen; the factory names each item.
                let choices = Rc::default();
                adw::ComboRow::builder()
                    .title(tr("Point"))
                    .model(&gtk::StringList::new(&numbers))
                    .factory(&choices_factory(&choices))
                    .list_factory(&choices_factory(&choices))
                    .build()
            },
            reset: gtk::Button::builder()
                .label(tr("Back to 0 dB"))
                .valign(gtk::Align::Center)
                .build(),
            frequency: spin(&tr("Frequency"), (20.0, 20_000.0), 1.0, 0),
            gain: spin(&tr("Gain"), (-12.0, 12.0), 0.1, 1),
            width: spin(&tr("Width"), (0.3, 8.0), 0.01, 2),
            legend: gtk::Label::builder()
                .xalign(0.0)
                .wrap(true)
                .css_classes(["caption", "dim-label"])
                .build(),
            clipped: clipped.0,
            clipped_text: clipped.1,
            clipped_at: Cell::new(None),
            client: client.clone(),
            updating: Cell::new(false),
            analyzed: Cell::new(None),
        });
        equalizer.assemble();
        equalizer.connect();
        equalizer.show_point();
        equalizer
    }

    fn assemble(&self) {
        let top = adw::PreferencesGroup::new();
        let head = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(10)
            .build();
        head.append(&self.head);
        head.append(&self.curve);
        top.add(&head);
        self.page.add(&top);

        let card = gtk::Box::builder()
            .css_classes(["card", "eq-graph-card"])
            .build();
        self.graph.set_hexpand(true);
        card.append(&self.graph);
        let graph_group = adw::PreferencesGroup::new();
        let column = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(8)
            .build();
        column.append(&card);
        // The legend and the warning share one place: the warning takes the
        // legend's while the sound clips, so nothing under them moves.
        self.clipped.add_named(&self.legend, Some("quiet"));
        self.clipped.set_visible_child_name("quiet");
        column.append(&self.clipped);
        graph_group.add(&column);
        self.page.add(&graph_group);

        let point_group = adw::PreferencesGroup::new();
        self.point.add_suffix(&self.reset);
        point_group.add(&self.point);
        point_group.add(&self.frequency);
        point_group.add(&self.gain);
        point_group.add(&self.width);
        self.page.add(&point_group);
    }

    fn connect(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.graph.connect_changed(move |index, point| {
            if let Some(equalizer) = weak.upgrade() {
                equalizer.moved(index, point);
            }
        });
        let weak = Rc::downgrade(self);
        self.graph.connect_chosen(move |_| {
            if let Some(equalizer) = weak.upgrade() {
                equalizer.show_point();
            }
        });
        for row in [&self.frequency, &self.gain, &self.width] {
            let weak = Rc::downgrade(self);
            row.connect_value_notify(move |_| {
                if let Some(equalizer) = weak.upgrade()
                    && !equalizer.updating.get()
                {
                    equalizer.typed();
                }
            });
        }
        let weak = Rc::downgrade(self);
        self.point.connect_selected_notify(move |row| {
            if let Some(equalizer) = weak.upgrade()
                && !equalizer.updating.get()
            {
                equalizer.graph.choose(row.selected() as usize);
            }
        });
        let weak = Rc::downgrade(self);
        self.reset.connect_clicked(move |_| {
            if let Some(equalizer) = weak.upgrade() {
                let index = equalizer.graph.chosen();
                if let Some(point) = equalizer.graph.points().get(index).copied() {
                    equalizer.graph.change(index, Point { gain: 0.0, ..point });
                }
            }
        });
    }

    /// The person moved point `index` to `point`: the curve is theirs now.
    fn moved(&self, index: usize, point: Point) {
        self.show_point();
        self.describe();
        if self.updating.get() {
            return;
        }
        self.curve.set_active_name(Some("custom"));
        if let Some((_, param)) = NAMED.iter().find(|(named, _)| *named == index) {
            send(
                &self.client,
                &self.graph,
                Command::Set(param, f64::from(point.gain)),
            );
        }
    }

    /// The chosen point's numbers were typed.
    fn typed(&self) {
        let index = self.graph.chosen();
        let Some(point) = self.graph.points().get(index).copied() else {
            return;
        };
        self.graph.change(
            index,
            Point {
                freq: self.frequency.value() as f32,
                gain: self.gain.value() as f32,
                q: self.width.value() as f32,
                ..point
            },
        );
    }

    /// The chosen point's name and numbers.
    fn show_point(&self) {
        let index = self.graph.chosen();
        let Some(point) = self.graph.points().get(index).copied() else {
            return;
        };
        self.updating.set(true);
        self.point.set_selected(index as u32);
        self.point.set_subtitle(&match point.shape {
            Shape::LowShelf => tr("{frequency} and everything below it")
                .replace("{frequency}", &frequency_text(point.freq)),
            Shape::HighShelf => tr("{frequency} and everything above it")
                .replace("{frequency}", &frequency_text(point.freq)),
            Shape::Peak => frequency_text(point.freq),
        });
        self.frequency.set_value(f64::from(point.freq));
        self.gain.set_value(f64::from(point.gain));
        self.width.set_value(f64::from(point.q));
        self.reset.set_sensitive(point.gain != 0.0);
        self.updating.set(false);
    }

    /// How far the curve goes up and down.
    fn describe(&self) {
        let points = self.graph.points();
        let (mut low, mut high) = (f64::MAX, f64::MIN);
        for step in 0..=400 {
            let t = f64::from(step) / 400.0;
            let freq = 20.0 * 1000f64.powf(t);
            let db = crate::eq_graph::response_db(&points, freq as f32);
            low = low.min(db);
            high = high.max(db);
        }
        let round = |db: f64| (db * 10.0).round() / 10.0;
        let text = if high - low < 0.05 {
            tr("Flat: the sound passes unchanged.")
        } else {
            tr("Together the points go from {low} to {high}.")
                .replace(
                    "{low}",
                    &crate::controls::text(round(low), crate::controls::Unit::Db),
                )
                .replace(
                    "{high}",
                    &crate::controls::text(round(high), crate::controls::Unit::Db),
                )
        };
        self.legend.set_text(&text);
    }

    /// Draw the spectrum of `node`, the output in use while the page
    /// shows; `None` clears it.
    pub fn analyzed(&self, node: Option<GlobalId>) {
        if self.analyzed.replace(node) != node && node.is_none() {
            self.graph.set_spectrum(None);
            self.clipped.set_visible_child_name("quiet");
            self.graph.set_clipping(false);
        }
    }

    /// A reading of the level of `node`, a linear peak: reaching full scale
    /// says so, near the loudest frequency, until it has not for a while.
    pub fn level(&self, node: GlobalId, peak: f32) {
        if self.analyzed.get() != Some(node) {
            return;
        }
        let now = Instant::now();
        if peak >= CLIP_LEVEL {
            self.clipped_at.set(Some(now));
            let near = self
                .graph
                .loudest()
                .map_or_else(String::new, frequency_text);
            self.clipped_text.set_text(
                &tr("The sound is reaching full scale near {frequency}. Lower the points above 0 dB there, or the volume.")
                    .replace("{frequency}", &near),
            );
            self.clipped.set_visible_child_name("clipped");
            self.graph.set_clipping(true);
        } else if self
            .clipped_at
            .get()
            .is_some_and(|at| now.duration_since(at) > CLIP_HELD)
        {
            self.clipped_at.set(None);
            self.clipped.set_visible_child_name("quiet");
            self.graph.set_clipping(false);
        }
    }

    /// A reading of the spectrum of `node`.
    pub fn spectrum(&self, node: GlobalId, bands: &[f32; SPECTRUM_FINE_BANDS]) {
        if self.analyzed.get() == Some(node) {
            self.graph.set_spectrum(Some((
                &bands[..],
                SPECTRUM_FINE_LOW_HZ,
                SPECTRUM_FINE_HIGH_HZ,
            )));
        }
    }

    /// Show the equalizer `state` plays, called with the window's updating
    /// flag set.
    pub fn sync(&self, state: &State) {
        self.updating.set(true);
        let mut points = self.graph.points();
        for (index, param) in NAMED {
            let gain = state.parameters.get(param).copied().unwrap_or_default();
            if let Some(point) = points.get_mut(index) {
                point.gain = gain as f32;
            }
        }
        self.graph.set_points(&points);
        let original = state.profile == targets::ORIGINAL;
        self.page.set_sensitive(state.enabled && !original);
        self.head.set_text(
            &tr("Type of sound: {target}").replace("{target}", &targets::title(&state.profile)),
        );
        self.updating.set(false);
        self.show_point();
        self.describe();
    }
}
