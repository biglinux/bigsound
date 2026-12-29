//! Programs: a card for every program playing, in the order they started,
//! with "Computer alerts" at the end of Playing, and a card for every
//! program recording under Recording; "Nothing playing" while there is neither.
//! "Voice" sends a playing program through the noise filter
//! WirePlumber hosts, whose settings show in a card of their own while a
//! program uses it.
mod card;
mod cover;
mod program;
mod recorder;
mod route;
mod sides;
mod titles;
mod voice_card;

use crate::audio::Audio;
use crate::client::{Client, Command};
use crate::mpris::{Player, Players};
use crate::naming::icon;
use crate::report::Fix;
use crate::tr;
use crate::voice::VoiceLink;
use crate::volume_line::{Change, VolumeLine};
use bigsound_audio::{AudioCommand, GlobalId, Graph, Node, NodeKind, NodeState, Volume};
use bigsound_core::metadata::{DEVICES, VoiceFilter};
use bigsound_core::state::State;
use bigsound_core::voice::{self, Readiness, readiness};
use card::{Card, show_level};
use cover::Covers;
use gtk::prelude::*;
use gtk::{gio, glib};
use libadwaita as adw;
use program::Program;
use recorder::Recorder;
use route::route_sections;
use sides::Sides;
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::{Rc, Weak};
use std::sync::OnceLock;
use titles::{attributed, numbered, program_icons, program_name, titles};
use voice_card::VoiceCard;

/// Whether the voice can be highlighted at all: not without BigSound's
/// WirePlumber configuration. A choice made while the filter is off or
/// refused waits for it.
fn voice_usable(readiness: &Readiness) -> bool {
    *readiness != Readiness::NotLoaded
}

/// "Voice" of one playing stream, as its card shows it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct StreamVoice {
    /// The voice can be highlighted (see [`voice_usable`]).
    usable: bool,
    /// What identifies its program (see [`voice::program`]); empty for
    /// none.
    program: String,
    /// It plays through the filter while the filter runs.
    cleaned: bool,
    /// Its program is remembered.
    remembered: bool,
}

/// What Programs shows of the voice filter beside the cards: what it can
/// do, its settings, and the programs whose voice is highlighted.
type VoiceShown = (Readiness, Option<VoiceFilter>, Vec<String>);

/// Light's model, the noise filter's first.
pub(crate) const LIGHT: &str = "dfn3";

/// The noise models, as the microphone app names them, and what they are
/// called here: Light and High quality.
const MODELS: [&str; 2] = [LIGHT, "dpdfnet"];

/// The Voice Isolator's model, Maximum, which only a microphone offers.
const VOICE_ISOLATOR: &str = "voice-isolator";

/// The same model on a graphics card.
const VOICE_ISOLATOR_VULKAN: &str = "voice-isolator-vulkan";

/// Whether `model` is the Voice Isolator, which has no voice gate.
pub(crate) fn is_voice_isolator(model: &str) -> bool {
    matches!(model, VOICE_ISOLATOR | VOICE_ISOLATOR_VULKAN)
}

/// Whether a graphics card here runs the Voice Isolator, asked once: it opens
/// the card's driver, so never on the main loop.
fn voice_isolator_gpu_runs() -> bool {
    static RUNS: OnceLock<bool> = OnceLock::new();
    *RUNS.get_or_init(|| {
        bigsound_core::microphone_chains::voice_isolator_gpu()
            .inspect_err(|e| eprintln!("bigsound-app: Voice Isolator on a graphics card: {e}"))
            .is_ok()
    })
}

/// Whether this computer runs Maximum: its plugin, from the optional
/// voice-isolator-native package, is installed and the processor has AVX2
/// and FMA, as the microphone app's `NoiseModel::plugin_available` asks.
fn voice_isolator_runs() -> bool {
    std::is_x86_feature_detected!("avx2")
        && std::is_x86_feature_detected!("fma")
        && std::path::Path::new("/usr/lib/ladspa/libvoice_isolator.so").is_file()
}

/// Why the voice cannot be highlighted while Voice is `readiness`, with
/// the action that fixes it; `None` while nothing keeps it from running.
pub(crate) fn voice_problem(readiness: &Readiness) -> Option<(String, Fix)> {
    match readiness {
        Readiness::NotLoaded => Some((
            tr(
                "The sound service has not loaded BigSound's configuration, so the voice cannot be highlighted.",
            ),
            Fix::RestartWirePlumber,
        )),
        Readiness::Fault(_) => Some((
            tr("The voice filter stopped working, so the voice cannot be highlighted."),
            Fix::TryAgain,
        )),
        Readiness::Failed => Some((
            tr("The voice filter did not start, so the voice cannot be highlighted."),
            Fix::RestartWirePlumber,
        )),
        Readiness::Running | Readiness::Starting | Readiness::Idle => None,
    }
}

fn send_audio(audio: &Weak<Audio>, command: AudioCommand) {
    if let Some(audio) = audio.upgrade() {
        audio.send(command);
    }
}

/// Whether `node` plays an alert or a notification of the desktop.
fn alert(node: &Node) -> bool {
    node.media_role.as_deref().is_some_and(|role| {
        role.eq_ignore_ascii_case("notification") || role.eq_ignore_ascii_case("event")
    })
}

/// The streams programs play, without the filters and loopbacks that play
/// what others played and BigSound's own nodes.
fn playback_streams(graph: &Graph) -> impl Iterator<Item = &Node> {
    graph.nodes().filter(|node| {
        node.kind == NodeKind::PlaybackStream
            && node.described
            && node.client_id.is_some()
            && node.link_group.is_none()
            && !node.is_ours(&crate::audio::BIGSOUND)
    })
}

/// The programs playing, without the alerts, which "Computer alerts"
/// stands for. Oldest first.
pub(crate) fn playing(graph: &Graph) -> Vec<&Node> {
    let mut found: Vec<&Node> = playback_streams(graph)
        .filter(|node| !alert(node))
        .collect();
    found.sort_by_key(|node| (node.serial.unwrap_or(u64::MAX), node.id));
    found
}

/// The programs recording, each with its recordings, oldest first, and the
/// recordings the graph shows taking a microphone.
fn recording(graph: &Graph) -> (Vec<Vec<&Node>>, HashSet<GlobalId>) {
    let recordings = graph.recordings(&crate::audio::BIGSOUND);
    let microphones = recordings
        .iter()
        .filter(|recording| recording.origin.is_a_microphone())
        .map(|recording| recording.id)
        .collect();
    let mut found: Vec<&Node> = recordings
        .iter()
        .filter_map(|recording| graph.node(recording.id))
        .collect();
    found.sort_by_key(|node| (node.serial.unwrap_or(u64::MAX), node.id));
    (recorder::by_process(&found), microphones)
}

/// Whether no recording of `streams` takes a microphone: sound that plays,
/// or nothing the graph shows yet.
fn records_sound(streams: &[&Node], microphones: &HashSet<GlobalId>) -> bool {
    !streams
        .iter()
        .any(|stream| microphones.contains(&stream.id))
}

/// The page's width, in logical pixels, under which a card's volume takes
/// a line of its own.
const NARROW: &str = "max-width: 710sp";

/// A card of one of the page's lists: the stream it shows and its widget.
trait Listed {
    fn node(&self) -> &Cell<GlobalId>;
    fn root(&self) -> &gtk::Box;
}

impl Listed for Program {
    fn node(&self) -> &Cell<GlobalId> {
        &self.node
    }

    fn root(&self) -> &gtk::Box {
        &self.card.root
    }
}

impl Listed for Recorder {
    fn node(&self) -> &Cell<GlobalId> {
        &self.node
    }

    fn root(&self) -> &gtk::Box {
        &self.root
    }
}

/// Cards at the top of `list` for `nodes`, in that order; `new` makes one.
/// Those still there stay in `list`, so what the person does on one, a drag,
/// a number half typed or an open menu, goes on while another comes or goes.
fn rebuild<T: Listed>(
    cards: &RefCell<Vec<Rc<T>>>,
    list: &gtk::Box,
    nodes: &[&Node],
    new: impl Fn() -> Rc<T>,
) {
    let ids: Vec<GlobalId> = nodes.iter().map(|node| node.id).collect();
    let shown: Vec<GlobalId> = cards.borrow().iter().map(|c| c.node().get()).collect();
    if shown == ids {
        return;
    }
    let mut old: Vec<Rc<T>> = cards.borrow_mut().drain(..).collect();
    for gone in old.extract_if(.., |card| !ids.contains(&card.node().get())) {
        list.remove(gone.root());
    }
    let mut last: Option<gtk::Box> = None;
    for id in ids {
        let card = match old.iter().position(|card| card.node().get() == id) {
            Some(index) => {
                let card = old.remove(index);
                if card.root().prev_sibling().as_ref()
                    != last.as_ref().map(|last| last.upcast_ref())
                {
                    list.reorder_child_after(card.root(), last.as_ref());
                }
                card
            }
            None => {
                let card = new();
                card.node().set(id);
                list.insert_child_after(card.root(), last.as_ref());
                card
            }
        };
        last = Some(card.root().clone());
        cards.borrow_mut().push(card);
    }
}

/// The name of a section over its cards.
fn section_head(name: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(name)
        .xalign(0.0)
        .visible(false)
        .css_classes(["heading", "program-section"])
        .build()
}

/// The cards of a section, one under the other.
fn card_list() -> gtk::Box {
    gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .build()
}

/// "Computer alerts": the card of the desktop's alerts and
/// notifications, whose volume WirePlumber gives each of them.
fn system_card(audio: &Rc<Audio>) -> Rc<Card> {
    let writes = Rc::downgrade(audio);
    let volume = VolumeLine::writing(true, move |change| {
        send_audio(
            &writes,
            match change {
                Change::Volume(percent) => AudioCommand::SetSystemSoundsVolume { percent },
                Change::Muted(muted) => AudioCommand::SetSystemSoundsMuted { muted },
            },
        );
    });
    let writes = Rc::downgrade(audio);
    let sides = Sides::new(move |channels, _| {
        send_audio(&writes, AudioCommand::SetSystemSoundsChannels { channels });
    });
    let card = Card::new(volume, sides);
    card.lead.append(
        &gtk::Image::builder()
            .gicon(&icon(&["preferences-system-notifications-symbolic"]))
            .pixel_size(20)
            .halign(gtk::Align::Center)
            .css_classes(["icon-tile", "small"])
            .accessible_role(gtk::AccessibleRole::Presentation)
            .build(),
    );
    let name = tr("Computer alerts");
    card.titles(&name, &tr("Alerts and notifications"), &name);
    card
}

/// Each noise model, the quality it reads as and what that quality does:
/// the Voice filter's two, then the microphones' Maximum, on the processor and
/// on a graphics card.
fn qualities() -> [(&'static str, String, String); 4] {
    [
        (MODELS[0], tr("Light"), tr("Uses less processing")),
        (MODELS[1], tr("High quality"), tr("Cleans the voice better")),
        (
            VOICE_ISOLATOR,
            tr("Maximum"),
            tr("Removes everything but the voice; needs a fast processor"),
        ),
        (
            VOICE_ISOLATOR_VULKAN,
            tr("Maximum (GPU)"),
            tr("Removes everything but the voice; needs a graphics card with Vulkan 1.3"),
        ),
    ]
}

/// The quality filter model `model` reads as, `None` for a model this
/// window does not know.
pub(crate) fn quality_name(model: &str) -> Option<String> {
    qualities()
        .into_iter()
        .find(|(word, ..)| *word == model)
        .map(|(_, name, _)| name)
}

/// Light or High quality, as the Voice filter offers them, and for a
/// `microphone` Maximum too where this computer runs it, the graphics card's
/// disabled once no card is found to run it, each toggle
/// named by its model, the group named `name` for a screen reader.
pub(crate) fn quality_group(name: &str, microphone: bool) -> adw::ToggleGroup {
    let quality = adw::ToggleGroup::builder()
        .css_classes(["small"])
        .valign(gtk::Align::Center)
        .build();
    let offered = if microphone && voice_isolator_runs() {
        4
    } else {
        2
    };
    for (model, label, tip) in qualities().into_iter().take(offered) {
        let toggle = adw::Toggle::builder()
            .name(model)
            .label(&label)
            .tooltip(tip)
            .build();
        if model == VOICE_ISOLATOR_VULKAN {
            // Usable until the answer: a disabled toggle cannot show that it
            // is the one chosen, and the microphone app refuses it anyway.
            let (toggle, quality) = (toggle.downgrade(), quality.downgrade());
            glib::spawn_future_local(async move {
                let runs = gio::spawn_blocking(voice_isolator_gpu_runs).await;
                let (Ok(false), Some(quality)) = (runs, quality.upgrade()) else {
                    return;
                };
                let only_in_use = move |quality: &adw::ToggleGroup| {
                    if let Some(toggle) = toggle.upgrade() {
                        toggle.set_enabled(quality.active_name().as_deref() == Some(model));
                    }
                };
                only_in_use(&quality);
                quality.connect_active_name_notify(only_in_use);
            });
        }
        quality.add(toggle);
    }
    quality
        .upcast_ref::<gtk::Widget>()
        .update_property(&[gtk::accessible::Property::Label(name)]);
    quality
}

/// Show `model` as the one chosen in `quality`, enabled even where no card
/// runs it.
pub(crate) fn show_quality(quality: &adw::ToggleGroup, model: &str) {
    if let Some(toggle) = quality.toggle_by_name(model) {
        toggle.set_enabled(true);
    }
    quality.set_active_name(Some(model));
}

/// `label` with a small "experimental" tag after it.
pub(crate) fn experimental(label: &gtk::Label) -> gtk::Box {
    let line = gtk::Box::builder().spacing(8).build();
    line.append(label);
    line.append(
        &gtk::Label::builder()
            .label(tr("experimental"))
            .valign(gtk::Align::Center)
            .css_classes(["experimental-tag", "caption"])
            .build(),
    );
    line
}

pub struct Programs {
    pub page: adw::BreakpointBin,
    /// Why the voice cannot be highlighted, when it cannot.
    pub banner: adw::Banner,
    /// "Nothing playing", its title and what it says under it.
    empty: gtk::Box,
    empty_title: gtk::Label,
    empty_about: gtk::Label,
    /// Playing: its name, the programs' cards and "Computer alerts".
    playing_head: gtk::Label,
    playing: gtk::Box,
    programs: RefCell<Vec<Rc<Program>>>,
    system: Rc<Card>,
    /// The alerts playing, whose level "Computer alerts" shows.
    alerts: RefCell<Vec<GlobalId>>,
    /// Recording: its name and the recording programs' cards.
    recording_head: gtk::Label,
    recording: gtk::Box,
    recorders: RefCell<Vec<Rc<Recorder>>>,
    voice_card: Rc<VoiceCard>,
    /// BigSound's state as last shown: what recorders of each output hear.
    state: RefCell<State>,
    /// The voice filter as shown last beside the cards.
    voice_shown: RefCell<Option<VoiceShown>>,
    players: Rc<Players>,
    covers: Rc<Covers>,
    audio: Weak<Audio>,
    /// BigSound's state, whose fault marks Try again resets.
    client: Weak<Client>,
    voice: Weak<VoiceLink>,
    /// Whether the page is too narrow for a card's volume beside its name.
    narrow: Cell<bool>,
}

impl Programs {
    pub fn new(audio: &Rc<Audio>, (client, link): (&Weak<Client>, &Weak<VoiceLink>)) -> Rc<Self> {
        let (empty, empty_title, empty_about) = crate::layout::empty_card("view-app-grid-symbolic");
        let system = system_card(audio);
        let playing_head = section_head(&tr("Playing"));
        let playing = card_list();
        playing.append(&system.root);
        let voice_card = VoiceCard::new(link);
        let recording_head = section_head(&recorder::recording_word(false));
        let recording = card_list();
        let scrolled = crate::layout::scrolled_column(
            crate::layout::PAGE_TOP,
            &[
                empty.upcast_ref(),
                playing_head.upcast_ref(),
                playing.upcast_ref(),
                voice_card.root.upcast_ref(),
                recording_head.upcast_ref(),
                recording.upcast_ref(),
            ],
        );
        let programs = Rc::new(Programs {
            page: adw::BreakpointBin::builder()
                .width_request(360)
                .height_request(200)
                .child(&scrolled)
                .build(),
            banner: adw::Banner::new(""),
            empty,
            empty_title,
            empty_about,
            playing_head,
            playing,
            programs: RefCell::default(),
            system,
            alerts: RefCell::default(),
            recording_head,
            recording,
            recorders: RefCell::default(),
            voice_card,
            state: RefCell::default(),
            voice_shown: RefCell::default(),
            players: Players::new(),
            covers: Covers::new(),
            audio: Rc::downgrade(audio),
            client: client.clone(),
            voice: link.clone(),
            narrow: Cell::new(false),
        });
        programs.connect();
        programs.show(audio.graph().as_ref());
        programs
    }

    fn connect(self: &Rc<Self>) {
        let breakpoint = adw::Breakpoint::new(
            adw::BreakpointCondition::parse(NARROW).expect("a literal condition parses"),
        );
        let narrow = |narrow: bool| {
            let weak = Rc::downgrade(self);
            move |_: &adw::Breakpoint| {
                if let Some(page) = weak.upgrade() {
                    page.set_narrow(narrow);
                }
            }
        };
        breakpoint.connect_apply(narrow(true));
        breakpoint.connect_unapply(narrow(false));
        big_gtk_kit::breakpoint::add(&self.page, breakpoint);
        self.connect_banner();
        let weak = Rc::downgrade(self);
        self.players.connect_changed(move || {
            if let Some(page) = weak.upgrade()
                && let Some(audio) = page.audio.upgrade()
            {
                page.show(audio.graph().as_ref());
            }
        });
    }

    /// The banner's button: reset the fault marks, or restart WirePlumber.
    fn connect_banner(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.banner.connect_button_clicked(move |banner| {
            let Some(page) = weak.upgrade() else {
                return;
            };
            let readiness = page
                .voice_shown
                .borrow()
                .as_ref()
                .map(|(r, _, _)| r.clone());
            match readiness {
                Some(Readiness::Fault(_)) => {
                    crate::client::send(&page.client, banner, Command::ResetFaults);
                }
                Some(Readiness::NotLoaded | Readiness::Failed) => {
                    let banner = banner.clone();
                    glib::spawn_future_local(async move {
                        if let Err(error) = crate::sound_service::restart_wireplumber().await {
                            crate::restart_failed(&banner, &error);
                        }
                    });
                }
                _ => {}
            }
        });
    }

    /// The cards' volumes beside their names, or under them in a `narrow`
    /// page.
    fn set_narrow(&self, narrow: bool) {
        self.narrow.set(narrow);
        for program in self.programs.borrow().iter() {
            program.card.set_narrow(narrow);
        }
        self.system.set_narrow(narrow);
        for recorder in self.recorders.borrow().iter() {
            recorder.set_narrow(narrow);
        }
    }

    /// Show a reading of the graph, or that there is none.
    pub fn show(self: &Rc<Self>, graph: Option<&Graph>) {
        let state = self.state.borrow().clone();
        let (playing, (recording, plays)) = match graph {
            Some(graph) => (playing(graph), recording(graph)),
            None => (Vec::new(), (Vec::new(), HashSet::new())),
        };
        rebuild(&self.programs, &self.playing, &playing, || {
            Program::new(self)
        });
        let oldest: Vec<&Node> = recording.iter().map(|streams| streams[0]).collect();
        rebuild(&self.recorders, &self.recording, &oldest, || {
            Recorder::new(self)
        });
        self.show_sections(graph.is_some(), playing.is_empty(), recording.is_empty());
        let Some(graph) = graph else {
            self.show_system(None);
            // The window's own banner says the sound service stopped.
            crate::processing::say_fault(&self.banner, None);
            self.voice_card.show(false, (false, &[]), None);
            self.voice_shown.replace(None);
            return;
        };
        let link = self.voice.upgrade();
        if let Some(link) = &link {
            link.follow(&self.page, graph);
        }
        let runtime = link.as_ref().and_then(|link| link.runtime(graph));
        let devices = graph.metadata(DEVICES);
        let mut cleaned: Vec<String> = Vec::new();
        for node in &playing {
            let name = program_name(node, self.player_of(node).as_ref());
            if voice::cleaned(node, runtime.as_ref(), devices) && !cleaned.contains(&name) {
                cleaned.push(name);
            }
        }
        let readiness = readiness(graph, !cleaned.is_empty());
        let usable = voice_usable(&readiness);
        let stream_voice = |node: &Node| {
            let program = voice::program(node).unwrap_or_default().to_owned();
            StreamVoice {
                usable,
                cleaned: voice::cleaned(node, runtime.as_ref(), devices),
                remembered: !program.is_empty()
                    && devices.is_some_and(|devices| {
                        devices
                            .get(&voice::program_key(&program))
                            .map(String::as_str)
                            == Some(voice::CHOSEN)
                    }),
                program,
            }
        };
        let settings = devices.and_then(VoiceFilter::told);
        self.show_filter((readiness, settings, cleaned));

        let players = attributed(
            &playing,
            playing.iter().map(|node| self.player_of(node)).collect(),
        );
        let named = numbered(
            playing
                .iter()
                .zip(&players)
                .map(|(node, player)| titles(node, player.as_ref()))
                .collect(),
        );
        let sections = route_sections(graph, &state, false);
        for (((program, node), player), titles) in self
            .programs
            .borrow()
            .iter()
            .zip(&playing)
            .zip(players)
            .zip(&named)
        {
            program.show(
                (graph, &state.multi_output.outputs),
                node,
                (&stream_voice(node), player),
                titles,
                &sections,
            );
        }
        // A microphone in use is the news: the head says it while any is.
        let output = recording
            .iter()
            .all(|streams| records_sound(streams, &plays));
        self.recording_head
            .set_text(&recorder::recording_word(output));
        self.show_recorders(graph, &state, (&recording, &plays), &playing);
        self.show_system(graph.system_sounds().as_ref());
    }

    /// The cards of the programs `recording`, each named after its program:
    /// a recording's own title is often the file it writes. A program that
    /// also plays is called what its card in `playing` calls it: Chrome
    /// records as "Google Chrome input" and plays as "Google Chrome".
    fn show_recorders(
        self: &Rc<Self>,
        graph: &Graph,
        state: &State,
        (recording, plays): (&[Vec<&Node>], &HashSet<GlobalId>),
        playing: &[&Node],
    ) {
        let named_by: Vec<&Node> = recording
            .iter()
            .map(|streams| {
                playing
                    .iter()
                    .copied()
                    .find(|node| recorder::same_process(node, streams[0]))
                    .unwrap_or(streams[0])
            })
            .collect();
        let players: Vec<_> = named_by.iter().map(|node| self.player_of(node)).collect();
        let named = numbered(
            named_by
                .iter()
                .zip(&players)
                .map(|(node, player)| (program_name(node, player.as_ref()), String::new()))
                .collect(),
        );
        let sections = route_sections(graph, state, true);
        for ((((recorder, streams), node), player), (name, _)) in self
            .recorders
            .borrow()
            .iter()
            .zip(recording)
            .zip(&named_by)
            .zip(&players)
            .zip(&named)
        {
            let icons = program_icons(node, player.as_ref());
            let output = records_sound(streams, plays);
            recorder.show(graph, (streams, output), (name, &icons), &sections);
        }
    }

    /// The sections' names while a program plays or records, else "Nothing
    /// playing", or that the sound service stopped while not `heard`.
    fn show_sections(&self, heard: bool, none_playing: bool, none_recording: bool) {
        let nothing = none_playing && none_recording;
        self.empty.set_visible(nothing);
        self.playing_head.set_visible(!nothing);
        self.recording_head.set_visible(!none_recording);
        self.recording.set_visible(!none_recording);
        let (title, about) = if heard {
            (
                tr("Nothing playing"),
                tr(
                    "Programs show here when they play or record sound, each with its volume and where it plays.",
                ),
            )
        } else {
            (tr("The sound service stopped"), String::new())
        };
        if self.empty_title.text() != title {
            self.empty_title.set_text(&title);
            self.empty_about.set_text(&about);
            self.empty_about.set_visible(!about.is_empty());
        }
    }

    /// The volume WirePlumber gives every alert; `None` while it keeps
    /// none.
    fn show_system(&self, volume: Option<&Volume>) {
        self.system.volume.show(None, volume);
        self.system.sides.show(volume, &tr("Computer alerts"));
        self.system
            .set_openable(volume.is_some_and(|volume| volume.channels.len() > 1));
    }

    /// BigSound's state: what recorders of each output hear.
    pub fn sync(self: &Rc<Self>, state: &State) {
        if *self.state.borrow() == *state {
            return;
        }
        self.state.replace(state.clone());
        if let Some(audio) = self.audio.upgrade() {
            self.show(audio.graph().as_ref());
        }
    }

    /// The voice filter beside the cards, when it differs from what is
    /// shown: why it cannot act, and its settings while a program playing
    /// has its voice highlighted.
    fn show_filter(&self, shown: VoiceShown) {
        let (readiness, settings, cleaned) = &shown;
        self.show_voice_banner(readiness);
        if self.voice_shown.borrow().as_ref() == Some(&shown) {
            return;
        }
        let shows = voice_usable(readiness) && !cleaned.is_empty() && settings.is_some();
        let focus = self.page.root().and_then(|root| root.focus());
        let focus_lost =
            !shows && focus.is_some_and(|focus| focus.is_ancestor(&self.voice_card.root));
        self.voice_card.show(
            shows,
            (*readiness == Readiness::Starting, cleaned),
            settings.as_ref(),
        );
        if focus_lost {
            self.page.child_focus(gtk::DirectionType::TabForward);
        }
        self.voice_shown.replace(Some(shown));
    }

    /// Why the voice cannot be highlighted, with the action that fixes it.
    fn show_voice_banner(&self, readiness: &Readiness) {
        // WirePlumber in a loop loads nothing: the banner over every page
        // says that.
        let looping = self.audio.upgrade().is_some_and(|audio| audio.looping());
        let problem = voice_problem(readiness)
            .filter(|_| !(looping && *readiness == Readiness::NotLoaded))
            .map(|(message, fix)| (message, fix.label()));
        crate::processing::say_fault(
            &self.banner,
            problem
                .as_ref()
                .map(|(message, action)| (message.as_str(), Some(action.as_str()))),
        );
    }

    /// The media player of the program playing `node`, if one matches.
    fn player_of(&self, node: &Node) -> Option<Player> {
        let pid = node.process_id?;
        self.players
            .of_process(pid, node.media_name.as_deref().unwrap_or_default())
    }

    /// What the program playing `node` is called, as its card names it.
    pub fn name_of(&self, node: &Node) -> String {
        program_name(node, self.player_of(node).as_ref())
    }

    /// Follow the media players while the page is in view, and forget
    /// their covers when it hides.
    pub fn follow_players(&self, on: bool) {
        self.players.follow(on);
        if !on {
            self.covers.clear();
        }
    }

    /// The nodes worth metering while this page shows: the programs and
    /// the alerts playing now, and the devices the recordings read.
    pub fn metered(&self, graph: &Graph) -> Vec<(GlobalId, bool)> {
        let running = |node: GlobalId| {
            graph
                .node(node)
                .is_some_and(|node| node.state == NodeState::Running)
        };
        let alerts: Vec<GlobalId> = playback_streams(graph)
            .filter(|node| alert(node) && node.state == NodeState::Running)
            .map(|node| node.id)
            .collect();
        let mut nodes: Vec<(GlobalId, bool)> = self
            .programs
            .borrow()
            .iter()
            .map(|program| program.node.get())
            .filter(|node| running(*node))
            .chain(alerts.iter().copied())
            .map(|node| (node, false))
            .collect();
        self.alerts.replace(alerts);
        for source in self
            .recorders
            .borrow()
            .iter()
            .flat_map(|recorder| recorder.sources())
        {
            let sink = graph
                .node(source)
                .is_some_and(|node| node.kind == NodeKind::Sink);
            if !nodes.contains(&(source, sink)) {
                nodes.push((source, sink));
            }
        }
        nodes
    }

    /// A reading of the sound arriving at `node`.
    pub fn level(&self, node: GlobalId, peak: f32) {
        for program in self.programs.borrow().iter() {
            if program.node.get() == node {
                show_level(&program.card.meter, &program.card.volume, Some(peak));
            }
        }
        if self.alerts.borrow().contains(&node) {
            show_level(&self.system.meter, &self.system.volume, Some(peak));
        }
        for recorder in self.recorders.borrow().iter() {
            recorder.level(node, peak);
        }
    }

    /// Rest the meters of the cards not in `metered`.
    pub fn silence_except(&self, metered: &[(GlobalId, bool)]) {
        let is_metered = |node: GlobalId| metered.iter().any(|(each, _)| *each == node);
        for program in self.programs.borrow().iter() {
            if !is_metered(program.node.get()) {
                show_level(&program.card.meter, &program.card.volume, None);
            }
        }
        if !self.alerts.borrow().iter().copied().any(is_metered) {
            show_level(&self.system.meter, &self.system.volume, None);
        }
        for recorder in self.recorders.borrow().iter() {
            recorder.rest_unmetered(is_metered);
        }
    }

    /// What the sidebar says: "2 playing · 1 on the microphone · 1
    /// recording sound", the last of sound that plays, or "Nothing playing".
    pub fn summary(graph: &Graph) -> String {
        let counted = |count: usize, one: &str, many: &str| {
            let forms = u32::try_from(count).unwrap_or(u32::MAX);
            gettextrs::ngettext(one, many, forms).replace("{count}", &count.to_string())
        };
        let mut parts = Vec::new();
        let playing = playing(graph)
            .into_iter()
            .filter(|node| node.state == NodeState::Running)
            .count();
        if playing > 0 {
            parts.push(counted(playing, "{count} playing", "{count} playing"));
        }
        let (recording, plays) = recording(graph);
        let (outputs, microphones): (Vec<_>, Vec<_>) = recording
            .into_iter()
            .partition(|streams| records_sound(streams, &plays));
        if !microphones.is_empty() {
            parts.push(counted(
                microphones.len(),
                "{count} on the microphone",
                "{count} on the microphone",
            ));
        }
        if !outputs.is_empty() {
            parts.push(counted(
                outputs.len(),
                "{count} recording sound",
                "{count} recording sound",
            ));
        }
        if parts.is_empty() {
            tr("Nothing playing")
        } else {
            parts.join(" · ")
        }
    }
}
