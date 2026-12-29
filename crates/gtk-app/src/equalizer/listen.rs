//! The Equalizer page of Listen: which curve plays (Standard, the type of
//! sound's own; Flat; or Custom, the person's), the panel of the twelve
//! points over the spectrum of what the output in use plays after
//! BigSound's graph, which BigLoud hands over through `big_tap`'s ring, and
//! "Correct my headphones" while the output in use may have headphones on it.
use super::{EqPanel, Loud, Shaped, kept};
use crate::audio::Audio;
use crate::client::{Client, Command, drag_all, send};
use crate::devices::headphone_correction::HeadphoneCorrection;
use crate::eq_graph::Limits;
use crate::layout::set_usable;
use crate::naming::{LAPTOP_ICONS, SCREEN_ICONS, naming};
use crate::processing::OriginalNote;
use crate::{targets, tr};
use big_eq::parametric::Band;
use big_eq::{LISTEN_POINTS, POINT_FREQ_HZ, POINT_GAIN_DB, POINT_Q};
use big_tap::TapReader;
use bigsound_audio::{AudioCommand, GlobalId, Graph, Spectrum};
use bigsound_core::change::Curve;
use bigsound_core::controls::{AUTO_VOLUME, POINT_CONTROLS, VOICE};
use bigsound_core::metadata::{METADATA, TAP};
use bigsound_core::state::State;
use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

/// How often the ring is read: the pace of a level meter.
const READ_EVERY: Duration = Duration::from_millis(40);
/// Samples the spectrum takes from the ring each read.
const WINDOW: usize = 4096;
/// The protection lowering the volume less than this, in dB, is a peak it
/// rounds off, nothing to warn of.
const PROTECTION_DB: f32 = 2.0;
/// A sample this loud reached full scale.
const FULL_SCALE: f32 = 0.999;

const LIMITS: Limits = Limits {
    gain: POINT_GAIN_DB.max as f32,
    freq: (POINT_FREQ_HZ.min as f32, POINT_FREQ_HZ.max as f32),
    q: (POINT_Q.min as f32, POINT_Q.max as f32),
};

/// The points `curve`, by control, sets; `None` when it lacks one.
fn points_of(curve: &BTreeMap<String, f64>) -> Option<Vec<Band>> {
    LISTEN_POINTS
        .iter()
        .zip(POINT_CONTROLS)
        .map(|(point, [freq, q, gain])| {
            Some(Band {
                freq_hz: *curve.get(freq)? as f32,
                q: *curve.get(q)? as f32,
                gain_db: *curve.get(gain)? as f32,
                ..*point
            })
        })
        .collect()
}

/// The points of the controls `parameters` holds.
fn points_in(parameters: &std::collections::HashMap<String, f64>) -> Vec<Band> {
    let curve: BTreeMap<String, f64> = POINT_CONTROLS
        .as_flattened()
        .iter()
        .filter_map(|name| Some(((*name).to_owned(), *parameters.get(*name)?)))
        .collect();
    points_of(&curve).unwrap_or_else(|| LISTEN_POINTS.to_vec())
}

/// Whether `points` are Flat's: every point at 0 dB where it starts.
fn is_flat(points: &[Band]) -> bool {
    points.iter().zip(&LISTEN_POINTS).all(|(point, start)| {
        point.gain_db == 0.0 && point.freq_hz == start.freq_hz && point.q == start.q
    })
}

/// Standard, Flat while it differs from Standard (`flat`), and Custom, in
/// `curve`.
fn add_curves(curve: &adw::ToggleGroup, flat: bool) {
    let flat = flat.then(|| ("flat", tr("Flat")));
    let curves = [
        Some(("standard", tr("Standard"))),
        flat,
        Some(("custom", tr("Custom"))),
    ];
    for (name, label) in curves.into_iter().flatten() {
        curve.add(adw::Toggle::builder().name(name).label(label).build());
    }
}

/// The toggle of the curve `points` are, `standard` being Standard's:
/// "standard", "flat" or "custom", which every curve is without the headphone
/// voicing Standard plays (`voiced` false).
fn curve_name(points: &[Band], standard: &[Band], voiced: bool) -> &'static str {
    if !voiced {
        "custom"
    } else if points == standard {
        "standard"
    } else if is_flat(points) {
        "flat"
    } else {
        "custom"
    }
}

/// The output read after its graph: the ring, the spectrum it feeds, and
/// the timer that reads them while the page shows.
struct Tap {
    node: GlobalId,
    reader: TapReader,
    spectrum: Spectrum,
    samples: Vec<f32>,
    timer: glib::SourceId,
    /// When the ring last had new frames.
    heard: Instant,
}

/// How long the ring may go without new frames before the output counts as
/// stopped: longer than PipeWire's largest quantum, 8192 frames at 48 kHz
/// (171 ms), so a read between two quanta is no silence.
const STOPPED_AFTER: Duration = Duration::from_millis(200);

pub struct ListenEqualizer {
    pub page: adw::PreferencesPage,
    /// Why nothing here plays: the device plays Original sound, or
    /// processing is off.
    notes: (OriginalNote, gtk::Box),
    /// The curve's choice and the points, unavailable in either case.
    controls: gtk::Box,
    head: gtk::Label,
    curve: adw::ToggleGroup,
    panel: Rc<EqPanel>,
    /// The curves Standard and Custom play, as the state last said.
    curves: RefCell<(Vec<Band>, Option<Vec<Band>>)>,
    /// Whether the headphone voicing plays as Standard has it.
    voiced: Cell<bool>,
    /// The points last shown or sent: an edit sends only the fields that
    /// differ, so one it leaves alone keeps what another writer set since.
    sent: RefCell<Vec<Band>>,
    client: Weak<Client>,
    audio: Weak<Audio>,
    tap: RefCell<Option<Tap>>,
    /// Set while the page shows a value, which it then does not write.
    updating: Cell<bool>,
    /// "Correct my headphones", in a group of its own under the points.
    correction: Rc<HeadphoneCorrection>,
    correction_group: adw::PreferencesGroup,
    /// The output in use, by name, and whether it may have headphones on it:
    /// not a laptop's speakers or a screen.
    output: RefCell<(String, bool)>,
    state: RefCell<State>,
}

impl ListenEqualizer {
    pub fn new(audio: &Rc<Audio>, client: &Weak<Client>) -> Rc<Self> {
        let curve = adw::ToggleGroup::builder()
            .homogeneous(true)
            .css_classes(["round"])
            .build();
        add_curves(&curve, true);
        curve
            .upcast_ref::<gtk::Widget>()
            .update_property(&[gtk::accessible::Property::Label(&tr("Curve"))]);
        let panel = EqPanel::new(
            LISTEN_POINTS.to_vec(),
            LIMITS,
            &tr(
                "Lowers the volume as much as the points raise it, so a boost changes the tone and not the loudness",
            ),
        );
        let equalizer = Rc::new(ListenEqualizer {
            page: adw::PreferencesPage::new(),
            notes: (OriginalNote::new(), crate::processing::off_line()),
            controls: gtk::Box::builder()
                .orientation(gtk::Orientation::Vertical)
                .spacing(10)
                .build(),
            head: gtk::Label::builder()
                .xalign(0.0)
                .wrap(true)
                .css_classes(["dim-label"])
                .build(),
            curve,
            panel,
            curves: RefCell::new((LISTEN_POINTS.to_vec(), None)),
            voiced: Cell::new(true),
            sent: RefCell::new(LISTEN_POINTS.to_vec()),
            client: client.clone(),
            audio: Rc::downgrade(audio),
            tap: RefCell::new(None),
            updating: Cell::new(false),
            correction: HeadphoneCorrection::new(client),
            correction_group: adw::PreferencesGroup::new(),
            output: RefCell::default(),
            state: RefCell::default(),
        });
        equalizer.assemble();
        equalizer.connect();
        // A window that ended on the page left its entry, and that output
        // writes the ring for nobody until the entry goes.
        audio.send(AudioCommand::SetMetadata {
            name: METADATA.to_owned(),
            key: TAP.to_owned(),
            value: None,
        });
        equalizer
    }

    fn assemble(&self) {
        let top = adw::PreferencesGroup::new();
        top.add(&self.notes.0.root);
        top.add(&self.notes.1);
        self.controls.append(&self.head);
        self.controls.append(&self.curve);
        top.add(&self.controls);
        self.page.add(&top);
        for group in &self.panel.groups {
            self.page.add(group);
        }
        self.correction_group.add(&self.correction.row);
        self.page.add(&self.correction_group);
    }

    /// The output in use in `graph`, which "Correct my headphones" names and
    /// shows for.
    pub fn show_output(&self, graph: Option<&Graph>) {
        let output = graph
            .and_then(|graph| graph.default_sink().map(|node| naming(graph, node)))
            .map(|named| {
                let speaker = [LAPTOP_ICONS, SCREEN_ICONS].contains(&named.icons);
                (named.name, !speaker)
            })
            .unwrap_or_default();
        if *self.output.borrow() != output {
            self.output.replace(output);
            self.show_correction();
        }
    }

    /// "Correct my headphones" for the output in use, as the state last said:
    /// offered on what is worn, and kept wherever one is saved, so it can be
    /// removed.
    fn show_correction(&self) {
        let (name, for_ears) = &*self.output.borrow();
        let state = self.state.borrow();
        let shown = *for_ears || state.headphone.is_some();
        self.correction_group.set_visible(shown);
        self.correction.show(shown, name, &state);
    }

    fn connect(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.panel.connect_shaped(move |shaped| {
            if let Some(equalizer) = weak.upgrade() {
                equalizer.shaped(shaped);
            }
        });
        let weak = Rc::downgrade(self);
        self.curve.connect_active_name_notify(move |toggles| {
            let (Some(equalizer), Some(name)) = (weak.upgrade(), toggles.active_name()) else {
                return;
            };
            if equalizer.updating.get() {
                return;
            }
            let curve = match name.as_str() {
                "standard" => Curve::Standard,
                "flat" => Curve::Flat,
                _ => Curve::Custom,
            };
            send(&equalizer.client, toggles, Command::Curve(curve));
        });
    }

    /// The person shaped the curve or switched the automatic volume.
    fn shaped(&self, shaped: Shaped) {
        match shaped {
            Shaped::Moving(points) | Shaped::Settled(points) => {
                let before = self.sent.replace(points.clone());
                let mut values = Vec::new();
                for ((point, old), names) in points.iter().zip(&before).zip(POINT_CONTROLS) {
                    let (freq_hz, width, gain_db) = kept(point);
                    let (old_freq_hz, old_width, old_gain_db) = kept(old);
                    let fields = [
                        (freq_hz, old_freq_hz),
                        (width, old_width),
                        (gain_db, old_gain_db),
                    ];
                    for (name, (value, old)) in names.into_iter().zip(fields) {
                        if value != old {
                            values.push((name, value));
                        }
                    }
                }
                if !values.is_empty() {
                    drag_all(&self.client, &values);
                }
                self.show_curve(&points);
            }
            Shaped::AutoVolume(on) => send(
                &self.client,
                &self.page,
                Command::Set(AUTO_VOLUME, if on { 1.0 } else { 0.0 }),
            ),
        }
    }

    /// The toggle of the curve `points` are: Standard's, Flat or Custom.
    fn show_curve(&self, points: &[Band]) {
        let (standard, custom) = &*self.curves.borrow();
        let name = curve_name(points, standard, self.voiced.get());
        let updating = self.updating.replace(true);
        // A flat Standard leaves Flat nothing of its own to choose: it goes.
        let offers_flat = !is_flat(standard);
        if self.curve.toggle_by_name("flat").is_some() != offers_flat {
            self.curve.remove_all();
            add_curves(&self.curve, offers_flat);
        }
        // Enabled first: a disabled toggle refuses to become the active one.
        if let Some(toggle) = self.curve.toggle_by_name("custom") {
            toggle.set_enabled(custom.is_some() || name == "custom");
        }
        self.curve.set_active_name(Some(name));
        self.updating.set(updating);
    }

    /// Show the equalizer `state` plays, called with the window's updating
    /// flag set.
    pub fn sync(&self, state: &State) {
        let points = points_in(&state.parameters);
        let standard = points_of(&state.standard_curve).unwrap_or_else(|| LISTEN_POINTS.to_vec());
        let custom = points_of(&state.custom_curve);
        self.curves.replace((standard, custom));
        let standard_voice = state.standard_curve.get(VOICE);
        self.voiced
            .set(standard_voice.is_none_or(|voice| state.parameters.get(VOICE) == Some(voice)));
        let auto_volume = state
            .parameters
            .get(AUTO_VOLUME)
            .is_some_and(|on| *on > 0.5);
        self.panel.show(&points, auto_volume);
        self.sent.replace(self.panel.graph.points());
        self.show_curve(&self.panel.graph.points());
        let original = state.profile == targets::ORIGINAL;
        self.notes.0.sync(state);
        self.notes.1.set_visible(!state.enabled && !original);
        let playing = state.enabled && !original;
        set_usable(&self.controls, playing);
        for group in &self.panel.groups {
            set_usable(group, playing);
        }
        self.head.set_text(
            &tr("Type of sound: {target}").replace("{target}", &targets::title(&state.profile)),
        );
        self.state.replace(state.clone());
        self.show_correction();
    }

    /// Read `node`, the output in use, after its graph while the page
    /// shows; `None` stops reading.
    pub fn analyzed(self: &Rc<Self>, node: Option<GlobalId>) {
        if self.tap.borrow().as_ref().map(|tap| tap.node) == node {
            return;
        }
        self.stop_tap();
        if let Some(node) = node {
            self.start_tap(node);
        }
    }

    fn start_tap(self: &Rc<Self>, node: GlobalId) {
        let Some(audio) = self.audio.upgrade() else {
            return;
        };
        let Some(name) = audio
            .graph()
            .as_ref()
            .and_then(|graph| Some(graph.node(node)?.name.clone()))
        else {
            return;
        };
        // A token of this window and output: another window, one left by a
        // window that ended, or the output this window read before, writes
        // for another. The control carries it as an f32, exact to 2^24.
        let token = (std::process::id().wrapping_mul(2_654_435_761) ^ node.wrapping_mul(40_503))
            % 16_777_215
            + 1;
        let reader = match TapReader::open(token) {
            Ok(reader) => reader,
            Err(error) => {
                eprintln!("bigsound-app: the equalizer cannot read what the output plays: {error}");
                return;
            }
        };
        audio.send(AudioCommand::SetMetadata {
            name: METADATA.to_owned(),
            key: TAP.to_owned(),
            value: Some(serde_json::json!({ "node": name, "token": token }).to_string()),
        });
        let weak = Rc::downgrade(self);
        let timer = glib::timeout_add_local(READ_EVERY, move || {
            let Some(equalizer) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            equalizer.read();
            glib::ControlFlow::Continue
        });
        self.tap.replace(Some(Tap {
            node,
            reader,
            spectrum: Spectrum::new(),
            samples: vec![0.0; WINDOW],
            timer,
            heard: Instant::now(),
        }));
    }

    fn stop_tap(&self) {
        let Some(tap) = self.tap.take() else {
            return;
        };
        big_gtk_kit::source::remove(tap.timer);
        if let Some(audio) = self.audio.upgrade() {
            audio.send(AudioCommand::SetMetadata {
                name: METADATA.to_owned(),
                key: TAP.to_owned(),
                value: None,
            });
        }
        self.panel.spectrum(None);
    }

    /// One read of the ring: the spectrum of what the output plays, and
    /// whether it is too loud.
    fn read(&self) {
        let mut guard = self.tap.borrow_mut();
        let Some(tap) = guard.as_mut() else {
            return;
        };
        let Some(reading) = tap.reader.read(&mut tap.samples) else {
            // Nothing writes for this window yet: the graph loads, or the
            // output plays Original sound.
            drop(guard);
            self.panel.spectrum(None);
            return;
        };
        if reading.playing {
            tap.heard = Instant::now();
        } else if tap.heard.elapsed() < STOPPED_AFTER {
            return;
        } else {
            if self.panel.graph.spectrum_at_rest() {
                drop(guard);
                self.panel.loudness(None);
                return;
            }
            tap.samples.fill(0.0);
        }
        tap.spectrum.push_mono(&tap.samples);
        let bands = tap.spectrum.bands(reading.rate);
        drop(guard);
        self.panel.set_sample_rate(reading.rate as f32);
        self.panel.spectrum(Some(&bands));
        let protected = -20.0 * reading.gain.max(1e-6).log10();
        let loud = if reading.peak >= FULL_SCALE {
            Some(Loud::Distorting)
        } else if protected >= PROTECTION_DB {
            Some(Loud::Protected(protected))
        } else {
            None
        };
        self.panel.loudness(loud);
    }
}

impl Drop for ListenEqualizer {
    fn drop(&mut self) {
        self.stop_tap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The points of a curve read back from its controls; a curve that
    /// lacks a control is no curve.
    #[test]
    fn points_read_from_controls() {
        let mut curve = BTreeMap::new();
        for (point, [freq, q, gain]) in LISTEN_POINTS.iter().zip(POINT_CONTROLS) {
            curve.insert(freq.to_owned(), f64::from(point.freq_hz));
            curve.insert(q.to_owned(), f64::from(point.q));
            curve.insert(gain.to_owned(), 0.0);
        }
        curve.insert("bigeq:7_gain".to_owned(), 3.0);
        let points = points_of(&curve).unwrap();
        assert_eq!(points[6].gain_db, 3.0);
        assert_eq!(points[2].kind, LISTEN_POINTS[2].kind);
        curve.remove("bigeq:12_q");
        assert_eq!(points_of(&curve), None);
    }
}
