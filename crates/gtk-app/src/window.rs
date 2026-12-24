//! The window: a sidebar of pages, each with its state as the subtitle,
//! beside the page chosen, and a status page in place of both until
//! BigSound's state is read. It opens at once; that state and PipeWire's
//! graph reach the pages as they come.
use crate::audio::Audio;
use crate::cards::Cards;
use crate::client::{Client, Command, Ui};
use crate::controls::Controls;
use crate::devices::Devices;
use crate::equalizer::listen::ListenEqualizer;
use crate::hearing_page::HearingPage;
use crate::hearing_test::HearingTest;
use crate::hero::Hero;
use crate::presets::{self, Presets};
use crate::processing::Processing;
use crate::programs::Programs;
use crate::running::Fault;
use crate::silence::{self, ProgramName};
use crate::speak::Speak;
use crate::status::Status;
use crate::taste::Taste;
use crate::voice::VoiceLink;
mod meters;
use crate::{APP_ID, about_dialog, n, naming, tr};
use bigsound_audio::{Graph, NodeKind};
use bigsound_core::state::State;
use gtk::prelude::*;
use gtk::{gio, glib};
use libadwaita as adw;
use libadwaita::prelude::*;
use meters::{InView, Meters};
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

/// The sidebar's pages, in order: the content stack's name, the title and the
/// icon.
const PAGES: [(&str, &str, &str); 4] = [
    ("listen", n("Listen"), LISTEN_ICON),
    ("speak", n("Speak"), SPEAK_ICON),
    ("programs", n("Programs"), "view-app-grid-symbolic"),
    ("cards", n("Devices"), "audio-card-symbolic"),
];
pub const LISTEN_PAGE: u32 = 0;
pub const SPEAK_PAGE: u32 = 1;
pub const PROGRAMS_PAGE: u32 = 2;
pub const CARDS_PAGE: u32 = 3;
const LISTEN_ICON: &str = "audio-speakers-symbolic";
const SPEAK_ICON: &str = "audio-input-microphone-symbolic";
/// Listen's subpages, by their navigation tags, from the page itself.
const LISTEN: &[&str] = &["listen"];
const TASTE: &[&str] = &["listen", "taste"];
const PROFILES: &[&str] = &["listen", "taste", "profiles"];
const EQUALIZER: &[&str] = &["listen", "equalizer"];
const HEARING: &[&str] = &["listen", "hearing"];
const OUTPUTS: &[&str] = &["listen", "outputs"];
/// Speak's subpages, by their navigation tags, from the page itself.
const SPEAK: &[&str] = &["speak"];
const MICROPHONES: &[&str] = &["speak", "microphones"];
const VOICE_EQUALIZER: &[&str] = &["speak", "voice-equalizer"];
/// The icon of a sidebar item whose page shows a fault.
const FAULT_ICON: &str = "dialog-error-symbolic";
/// The subtitle of a page with nothing to say while PipeWire is away.
const NO_SERVICE: &str = "—";

/// A page of the content side: its header bar with the page's title and
/// the primary menu, and `banners` under the header.
fn content_view(content: &impl IsA<gtk::Widget>, banners: &[&adw::Banner]) -> adw::ToolbarView {
    let menu = gtk::MenuButton::builder()
        .icon_name("open-menu-symbolic")
        .menu_model(&presets::main_menu())
        .primary(true)
        .tooltip_text(tr("Main menu"))
        .build();
    // Else the button is named after the items of its popover.
    menu.update_property(&[gtk::accessible::Property::Label(&tr("Main menu"))]);
    let header = big_gtk_kit::window_handle::header_bar(adw::HeaderBar::builder());
    header.pack_end(&menu);
    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    for banner in banners {
        view.add_top_bar(*banner);
    }
    view.set_content(Some(content));
    view
}

/// The back button a header bar shows in `widget`.
fn back_button(widget: &gtk::Widget) -> Option<gtk::Widget> {
    big_gtk_kit::widget_tree::subtree(widget).find(|each| {
        each.downcast_ref::<gtk::Button>()
            .and_then(|button| button.action_name())
            .is_some_and(|action| action == "navigation.pop")
    })
}

/// A navigation of a sidebar item's page and its subpages, each by its tag
/// and title; entering a subpage puts the focus on the way back.
fn navigation(pages: Vec<(&str, String, adw::ToolbarView)>) -> adw::NavigationView {
    let navigation = adw::NavigationView::new();
    for (index, (tag, title, view)) in pages.into_iter().enumerate() {
        // The first page is the item's own: nothing to go back to.
        let header = big_gtk_kit::widget_tree::subtree(&view)
            .find_map(|each| each.downcast::<adw::HeaderBar>().ok());
        if let Some(header) = header.filter(|_| index > 0) {
            crate::layout::back_with_word(&header);
        }
        navigation.add(&adw::NavigationPage::with_tag(&view, &title, tag));
    }
    navigation.connect_pushed(|navigation| {
        if let Some(back) = navigation
            .visible_page()
            .and_then(|page| back_button(page.upcast_ref()))
        {
            back.grab_focus();
        }
    });
    navigation
}

/// The navigations of Listen and Speak.
#[derive(Clone)]
struct Navigations {
    listen: adw::NavigationView,
    speak: adw::NavigationView,
}

impl Navigations {
    /// The navigation of the sidebar's `page`, for the two that have one.
    fn of(&self, page: u32) -> Option<&adw::NavigationView> {
        match page {
            LISTEN_PAGE => Some(&self.listen),
            SPEAK_PAGE => Some(&self.speak),
            _ => None,
        }
    }
}

/// Every page of the window, and what they share.
struct Pages {
    presets: Rc<Presets>,
    controls: Rc<Controls>,
    processing: Rc<Processing>,
    taste: Rc<Taste>,
    equalizer: Rc<ListenEqualizer>,
    hearing: Rc<HearingPage>,
    audio: Rc<Audio>,
    /// Listen's first card.
    hero: Rc<Hero>,
    outputs: Rc<Devices>,
    /// Microphones, under Speak.
    inputs: Rc<Devices>,
    speak: Rc<Speak>,
    programs: Rc<Programs>,
    /// The banner over every page while the sound service fails.
    status: Rc<Status>,
    /// A program in a sentence of the other pages reads as its strip.
    program_name: ProgramName,
}

impl Pages {
    /// The pages, over `audio` and the state's `client`, Voice over `voice`;
    /// `shown` is the state shown last, which the dialogs read.
    fn new(
        (audio, client, voice): (Rc<Audio>, &Weak<Client>, &Weak<VoiceLink>),
        updating: &Rc<Cell<bool>>,
        shown: &Rc<RefCell<State>>,
    ) -> Self {
        let presets = Presets::new(shown, client);
        let controls = Controls::new(client.clone(), updating.clone());
        let programs = Programs::new(&audio, (client, voice));
        let program_name: ProgramName = {
            let programs = Rc::downgrade(&programs);
            Rc::new(move |node| {
                programs
                    .upgrade()
                    .map(|programs| programs.name_of(node))
                    .unwrap_or_default()
            })
        };
        let processing = Processing::new(&controls, &presets, shown, client, updating);
        let outputs = Devices::new(NodeKind::Sink, (&audio, &program_name), client);
        outputs.set_in_use_group(&processing.device_kind.group);
        Pages {
            processing,
            hero: Hero::new(&audio, client, &program_name),
            taste: Taste::new(&controls, &presets, client, updating),
            equalizer: ListenEqualizer::new(&audio, client),
            hearing: HearingPage::new(client, &HearingTest::new(client, &Rc::downgrade(&audio))),
            outputs,
            inputs: Devices::new(NodeKind::Source, (&audio, &program_name), client),
            speak: Speak::new(&audio, client),
            status: Status::new(&audio, client),
            programs,
            presets,
            controls,
            audio,
            program_name,
        }
    }

    /// Listen: its first card, the type of the device in use or the
    /// question about it, that the enhancements are off, Night mode, and
    /// the ways to Adjust to my taste and to each output's settings.
    fn listen_page(&self) -> gtk::ScrolledWindow {
        crate::layout::scrolled_column(
            crate::layout::PAGE_TOP,
            &[
                self.hero.root.upcast_ref(),
                self.processing.kind_card.root.upcast_ref(),
                self.processing.off_notice.upcast_ref(),
                self.processing.no_device.upcast_ref(),
                self.processing.night_group.upcast_ref(),
                self.processing.taste_row.upcast_ref(),
            ],
        )
    }

    /// A page of the content side: the sound service's banner over every
    /// page, then the page's own `top`.
    fn view(&self, content: &impl IsA<gtk::Widget>, top: Option<&adw::Banner>) -> adw::ToolbarView {
        let status = self.status.banner();
        let mut banners = vec![&status];
        banners.extend(top);
        content_view(content, &banners)
    }

    /// Listen and its subpages, and Speak and its.
    fn navigations(&self) -> Navigations {
        let banner = Some(&self.processing.banner);
        let listen = navigation(vec![
            (
                "listen",
                tr("Audio output"),
                self.view(&self.listen_page(), banner),
            ),
            (
                "taste",
                tr("Adjust to my taste"),
                self.view(&self.taste.page, None),
            ),
            (
                "profiles",
                tr("Saved profiles"),
                self.view(&self.processing.profiles_page, None),
            ),
            (
                "equalizer",
                tr("Equalizer"),
                self.view(&self.equalizer.page, None),
            ),
            (
                "outputs",
                tr("Sound outputs"),
                self.view(&self.outputs.page, None),
            ),
            (
                "hearing",
                tr("Adjust to my hearing"),
                self.view(&self.hearing.page, None),
            ),
        ]);
        let speak = navigation(vec![
            (
                "speak",
                tr("Audio input"),
                self.view(&self.speak.page, None),
            ),
            (
                "voice-equalizer",
                tr("Equalizer"),
                self.view(&self.speak.voice_equalizer.page, None),
            ),
            (
                "microphones",
                tr("Microphones"),
                self.view(&self.inputs.page, None),
            ),
        ]);
        Navigations { listen, speak }
    }

    /// Devices, whose link to a screen's formats opens the page of the
    /// card's output.
    fn cards(&self, sidebar: &adw::Sidebar, navigation: &adw::NavigationView) -> Rc<Cards> {
        let (sidebar, navigation, outputs, audio) = (
            sidebar.downgrade(),
            navigation.downgrade(),
            Rc::downgrade(&self.outputs),
            Rc::downgrade(&self.audio),
        );
        Cards::new(&self.audio, move |card| {
            let (Some(sidebar), Some(navigation), Some(outputs), Some(audio)) = (
                sidebar.upgrade(),
                navigation.upgrade(),
                outputs.upgrade(),
                audio.upgrade(),
            ) else {
                return;
            };
            sidebar.set_selected(LISTEN_PAGE);
            navigation.replace_with_tags(OUTPUTS);
            let graph = audio.graph();
            if let Some(graph) = graph.as_ref() {
                outputs.open(card, graph);
            }
            if let (Some(page), Some(name)) =
                (navigation.find_page("outputs"), outputs.single_name())
            {
                page.set_title(&name);
            }
        })
    }

    /// The content side: a page per sidebar item, by name.
    fn content(&self, navigations: &Navigations, cards: &Cards) -> gtk::Stack {
        // As wide as the page in view: the widest of the others would push the
        // window's buttons off the screen while the text is large.
        let content = gtk::Stack::builder().hhomogeneous(false).build();
        let stack_name = |page: u32| Some(PAGES[page as usize].0);
        content.add_named(&navigations.listen, stack_name(LISTEN_PAGE));
        content.add_named(
            &self.view(&self.programs.page, Some(&self.programs.banner)),
            stack_name(PROGRAMS_PAGE),
        );
        content.add_named(&navigations.speak, stack_name(SPEAK_PAGE));
        content.add_named(&self.view(&cards.page, None), stack_name(CARDS_PAGE));
        content
    }

    /// The levels of what the page in view shows playing or recorded, and
    /// of nothing while the window is out of sight: a meter taps the device
    /// it reads.
    fn meters(
        &self,
        window: &adw::ApplicationWindow,
        (sidebar, navigations): (&adw::Sidebar, &Navigations),
    ) -> Rc<dyn Fn()> {
        let (window, sidebar, listen, speak_navigation, audio) = (
            window.downgrade(),
            sidebar.downgrade(),
            navigations.listen.downgrade(),
            navigations.speak.downgrade(),
            Rc::downgrade(&self.audio),
        );
        let meters = Meters {
            hero: self.hero.clone(),
            outputs: self.outputs.clone(),
            inputs: self.inputs.clone(),
            programs: self.programs.clone(),
            speak: self.speak.clone(),
            equalizer: self.equalizer.clone(),
        };
        Rc::new(move || {
            let (Some(window), Some(sidebar), Some(listen), Some(speak_navigation), Some(audio)) = (
                window.upgrade(),
                sidebar.upgrade(),
                listen.upgrade(),
                speak_navigation.upgrade(),
                audio.upgrade(),
            ) else {
                return;
            };
            let seen = window.is_visible() && !minimized(&window);
            let view = InView {
                page: seen.then(|| sidebar.selected()),
                listen: listen.visible_page_tag(),
                speak: speak_navigation.visible_page_tag(),
            };
            meters.follow(&view, &audio);
        })
    }

    /// The sound arriving at a node, and the spectrum of Listen's output or
    /// of Speak's microphone, reach the page in view.
    fn follow_levels(&self, sidebar: &adw::Sidebar) {
        let (hero, outputs, inputs, programs, speak, sidebar) = (
            self.hero.clone(),
            self.outputs.clone(),
            self.inputs.clone(),
            self.programs.clone(),
            self.speak.clone(),
            sidebar.downgrade(),
        );
        self.audio.connect_level(
            move |node, peak| match sidebar.upgrade().map(|s| s.selected()) {
                Some(LISTEN_PAGE) => {
                    hero.level(node, peak);
                    outputs.level(node, peak);
                }
                Some(SPEAK_PAGE) => {
                    speak.level(node, peak);
                    inputs.level(node, peak);
                }
                Some(PROGRAMS_PAGE) => programs.level(node, peak),
                _ => {}
            },
        );
        let (speak, inputs) = (self.speak.clone(), self.inputs.clone());
        self.audio.connect_spectrum(move |node, bands| {
            speak.spectrum(node, bands);
            inputs.spectrum(node, bands);
        });
    }

    /// Each reading of the graph reaches the mixer pages and the sidebar's
    /// subtitles, then the meters.
    fn follow_graph(
        &self,
        (cards, client): (&Rc<Cards>, &Weak<Client>),
        items: &[adw::SidebarItem; 4],
        shown: &Rc<RefCell<State>>,
        meters: &Rc<dyn Fn()>,
    ) {
        let (client, hero, equalizer) = (client.clone(), self.hero.clone(), self.equalizer.clone());
        let (outputs, inputs, programs, cards, processing, taste, shown, meters) = (
            self.outputs.clone(),
            self.inputs.clone(),
            self.programs.clone(),
            cards.clone(),
            self.processing.clone(),
            self.taste.clone(),
            shown.clone(),
            meters.clone(),
        );
        let (status, speak) = (self.status.clone(), self.speak.clone());
        let audio = Rc::downgrade(&self.audio);
        let [listen_item, input_item, programs_item, cards_item] = items.clone();
        self.audio.connect_graph(move |graph| {
            // Whether WirePlumber loops and BigSound's state first: the pages
            // below read them.
            status.show(graph);
            if let Some(client) = client.upgrade() {
                client.follow(graph);
            }
            outputs.show(graph);
            hero.show(graph);
            equalizer.show_output(graph);
            inputs.show(graph);
            speak.show(graph);
            programs.show(graph);
            cards.show(graph);
            match graph {
                Some(graph) => {
                    programs_item.set_subtitle(Some(&Programs::summary(graph)));
                    show_item(&input_item, &inputs.summary(graph));
                    cards_item.set_subtitle(Some(&Cards::summary(graph)));
                    processing.set_device_line(naming::described(graph, &shown.borrow().device));
                }
                None => {
                    for item in [&programs_item, &input_item, &cards_item] {
                        show_item(item, &(NO_SERVICE.to_owned(), String::new()));
                    }
                    processing.set_device_line(None);
                }
            }
            // WirePlumber in a loop: the devices come and go.
            let looping = audio.upgrade().is_some_and(|audio| audio.looping());
            show_listen_item(
                &listen_item,
                (&hero, &outputs),
                (graph, looping),
                &shown.borrow(),
            );
            taste.show_device(&processing.device_name(&shown.borrow()));
            processing.show_output(graph.and_then(Graph::default_sink));
            show_speak_item(&input_item, &speak);
            if let Some(graph) = graph.filter(|_| looping)
                && let Some(source) = graph.default_source()
            {
                let name = naming::naming(graph, source).name;
                show_item(&input_item, &(name, tr("Unstable")));
            }
            meters();
        });
    }

    /// Below 840 px the tools of the strips keep their icons and lose their
    /// words, the names take the room, the cards of Listen stack, and those
    /// of Devices take one column.
    fn narrow_breakpoint(&self, window: &adw::ApplicationWindow, cards: &Rc<Cards>) {
        let breakpoint = adw::Breakpoint::new(
            adw::BreakpointCondition::parse("max-width: 839px")
                .expect("a literal condition parses"),
        );
        let narrow = |narrow: bool| {
            let pages = [Rc::downgrade(&self.outputs), Rc::downgrade(&self.inputs)];
            let cards = Rc::downgrade(cards);
            move |_: &adw::Breakpoint| {
                for page in pages.iter().filter_map(Weak::upgrade) {
                    page.set_words(!narrow);
                }
                if let Some(cards) = cards.upgrade() {
                    cards.set_narrow(narrow);
                }
            }
        };
        breakpoint.connect_apply(narrow(true));
        breakpoint.connect_unapply(narrow(false));
        big_gtk_kit::breakpoint::add(window, breakpoint);
    }
}

/// Wayland tells a window it is minimized or out of sight as suspended;
/// MINIMIZED is what other backends say.
fn minimized(window: &adw::ApplicationWindow) -> bool {
    window
        .surface()
        .and_downcast::<gtk::gdk::Toplevel>()
        .is_some_and(|toplevel| {
            toplevel
                .state()
                .intersects(gtk::gdk::ToplevelState::MINIMIZED | gtk::gdk::ToplevelState::SUSPENDED)
        })
}

/// The window itself; a close waits for the writes accepted, then the
/// application stays until Voice's choices per stream are removed.
fn new_window(
    app: &adw::Application,
    client: &Weak<Client>,
    voice: &Weak<VoiceLink>,
    (equalizer, audio): (&Weak<ListenEqualizer>, &Weak<Audio>),
) -> adw::ApplicationWindow {
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("BigSound")
        .icon_name(APP_ID)
        .default_width(1000)
        // A 1280x720 screen, the smallest supported, keeps room for a panel.
        .default_height(640)
        .width_request(770)
        .height_request(400)
        .build();
    let (client, voice, app) = (client.clone(), voice.clone(), app.downgrade());
    let (equalizer, audio) = (equalizer.clone(), audio.clone());
    window.connect_close_request(move |window| match client.upgrade() {
        Some(client) if client.writes_pending() => {
            client.close_when_written();
            glib::Propagation::Stop
        }
        _ => {
            if let Some(app) = app.upgrade() {
                if let (Some(equalizer), Some(audio)) = (equalizer.upgrade(), audio.upgrade()) {
                    take_back_tap(&app, &equalizer, &audio);
                }
                if let Some(voice) = voice.upgrade() {
                    voice.leave(app.upcast_ref(), window);
                }
            }
            glib::Propagation::Proceed
        }
    });
    window
}

/// The equalizer takes back its tap, and the program stays until the server
/// has it, a second at most: else the output writes for nobody until the
/// next window.
fn take_back_tap(app: &adw::Application, equalizer: &Rc<ListenEqualizer>, audio: &Audio) {
    const WAIT: std::time::Duration = std::time::Duration::from_secs(1);
    equalizer.analyzed(None);
    let hold = Rc::new(RefCell::new(Some(app.hold())));
    let answered = hold.clone();
    audio.after_roundtrip(move || drop(answered.take()));
    glib::timeout_add_local_once(WAIT, move || drop(hold.take()));
}

/// The sidebar's items, in the order of [`PAGES`]. A sidebar item takes an
/// icon by name only. A fault shows in place of the icon: a suffix would
/// take the room of the title.
fn sidebar_items(sidebar: &adw::Sidebar) -> [adw::SidebarItem; 4] {
    let section = adw::SidebarSection::new();
    let items = PAGES.map(|(_, title, icon)| {
        // The volume of the device in use, at the end of the row.
        let volume = gtk::Label::builder()
            .valign(gtk::Align::Center)
            .css_classes(["dim-label", "numeric"])
            .build();
        let item = adw::SidebarItem::builder()
            .title(tr(title))
            .icon_name(icon)
            .suffix(&volume)
            .build();
        section.append(item.clone());
        item
    });
    sidebar.append(section);
    name_sidebar_rows(sidebar, &items);
    items
}

/// Listen's sidebar item: the output in use and its volume, or how many
/// places the sound plays on, or that it is unstable while WirePlumber is
/// `looping`, and an error icon while something keeps processing from
/// running, which its banner explains.
fn show_listen_item(
    item: &adw::SidebarItem,
    (hero, outputs): (&Hero, &Devices),
    (graph, looping): (Option<&Graph>, bool),
    state: &State,
) {
    let unstable = graph
        .filter(|_| looping)
        .and_then(|graph| Some((graph, graph.default_sink()?)));
    let shown = match graph {
        None => (NO_SERVICE.to_owned(), String::new()),
        _ if let Some((graph, sink)) = unstable => {
            (naming::naming(graph, sink).name, tr("Unstable"))
        }
        Some(_) if hero.places() >= 2 => (naming::places_count(hero.places()), String::new()),
        Some(graph) => outputs.summary(graph),
    };
    show_item(item, &shown);
    // Without PipeWire there is no runtime to read, which the banner says.
    let fault = graph.is_some() && Fault::of_output(state, false).is_some();
    item.set_icon_name(Some(if fault { FAULT_ICON } else { LISTEN_ICON }));
}

/// A sidebar item's `subtitle`, and the `volume` at its end.
fn show_item(item: &adw::SidebarItem, (subtitle, volume): &(String, String)) {
    if let Some(label) = item.suffix().and_downcast::<gtk::Label>() {
        label.set_text(volume);
    }
    item.set_subtitle(Some(subtitle));
}

/// Speak's sidebar item: an error icon while its banner shows.
fn show_speak_item(item: &adw::SidebarItem, speak: &Speak) {
    item.set_icon_name(Some(if speak.faulted() {
        FAULT_ICON
    } else {
        SPEAK_ICON
    }));
}

/// The rows of `widget` and its descendants, in the order they are drawn.
fn list_rows(widget: &gtk::Widget, rows: &mut Vec<gtk::ListBoxRow>) {
    for each in big_gtk_kit::widget_tree::children(widget) {
        match each.downcast_ref::<gtk::ListBoxRow>() {
            Some(row) => rows.push(row.clone()),
            None => list_rows(&each, rows),
        }
    }
}

/// AdwSidebar (libadwaita 1.10) leaves its rows without an accessible name,
/// so Tab into the sidebar reaches a list item a screen reader reads as
/// nothing. Each row takes its item's title as its name and its subtitle,
/// the page's state, as its description, and follows the subtitle.
fn name_sidebar_rows(sidebar: &adw::Sidebar, items: &[adw::SidebarItem; 4]) {
    let mut rows = Vec::new();
    list_rows(sidebar.upcast_ref(), &mut rows);
    for (row, item) in rows.iter().zip(items) {
        row.update_property(&[gtk::accessible::Property::Label(
            &item.title().unwrap_or_default(),
        )]);
        // Weak: the row holds its item.
        let (row, described) = (row.downgrade(), item.downgrade());
        let describe = Rc::new(move || {
            let (Some(row), Some(item)) = (row.upgrade(), described.upgrade()) else {
                return;
            };
            let subtitle = item.subtitle().unwrap_or_default();
            let mut said = if subtitle == NO_SERVICE {
                tr("No sound service")
            } else {
                subtitle.to_string()
            };
            let volume = item
                .suffix()
                .and_downcast::<gtk::Label>()
                .map(|label| label.text())
                .unwrap_or_default();
            if !volume.is_empty() {
                said = format!("{said}, {volume}");
            }
            row.update_property(&[gtk::accessible::Property::Description(&said)]);
        });
        let subtitle = describe.clone();
        item.connect_subtitle_notify(move |_| subtitle());
        if let Some(label) = item.suffix().and_downcast::<gtk::Label>() {
            label.connect_label_notify(move |_| describe());
        }
    }
}

/// Choosing a sidebar item shows its page, and the meters follow the page
/// in view, the subpage of Listen or Speak, and the window coming into
/// sight or going out of it.
fn follow_view(
    window: &adw::ApplicationWindow,
    (sidebar, navigations): (&adw::Sidebar, &Navigations),
    (content, content_page): (&gtk::Stack, &adw::NavigationPage),
    meters: &Rc<dyn Fn()>,
) {
    for navigation in [&navigations.listen, &navigations.speak] {
        let subpage = meters.clone();
        navigation.connect_visible_page_notify(move |_| subpage());
    }
    let (content, page, selected) = (
        content.downgrade(),
        content_page.downgrade(),
        meters.clone(),
    );
    sidebar.connect_selected_notify(move |sidebar| {
        let (Some(content), Some(page)) = (content.upgrade(), page.upgrade()) else {
            return;
        };
        let (name, title, _) = PAGES[(sidebar.selected() as usize).min(PAGES.len() - 1)];
        content.set_visible_child_name(name);
        page.set_title(&tr(title));
        selected();
    });
    let visible = meters.clone();
    window.connect_visible_notify(move |_| visible());
    let meters = meters.clone();
    window.connect_realize(move |window| {
        if let Some(surface) = window.surface() {
            let meters = meters.clone();
            surface.connect_notify_local(Some("state"), move |_, _| meters());
        }
    });
}

/// The views the shortcuts and another start of the program open, at once or
/// when the controls show.
fn add_views(app: &adw::Application, sidebar: &adw::Sidebar, navigations: &Navigations) {
    // "processing-view" and "output-view" lead to where Listen keeps what
    // their pages held: Listen itself, and Sound outputs; "input-view" to
    // Speak, which holds what the input page held.
    for (name, page, tags, accelerator) in [
        ("listen-view", LISTEN_PAGE, LISTEN, Some("<Primary>1")),
        ("processing-view", LISTEN_PAGE, LISTEN, None),
        ("taste-view", LISTEN_PAGE, TASTE, None),
        ("equalizer-view", LISTEN_PAGE, EQUALIZER, None),
        ("hearing-view", LISTEN_PAGE, HEARING, None),
        ("output-view", LISTEN_PAGE, OUTPUTS, None),
        ("input-view", SPEAK_PAGE, SPEAK, Some("<Primary>2")),
        ("microphones-view", SPEAK_PAGE, MICROPHONES, None),
        ("voice-equalizer-view", SPEAK_PAGE, VOICE_EQUALIZER, None),
        ("programs-view", PROGRAMS_PAGE, &[][..], Some("<Primary>3")),
        ("cards-view", CARDS_PAGE, &[][..], Some("<Primary>4")),
    ] {
        let action = gio::SimpleAction::new(name, None);
        let (sidebar, navigations) = (sidebar.downgrade(), navigations.clone());
        action.connect_activate(move |_, _| {
            let Some(sidebar) = sidebar.upgrade() else {
                return;
            };
            sidebar.set_selected(page);
            follow_focus(&sidebar, page);
            if let Some(navigation) = navigations.of(page) {
                navigation.replace_with_tags(tags);
            }
        });
        app.add_action(&action);
        if let Some(accelerator) = accelerator {
            app.set_accels_for_action(&format!("app.{name}"), &[accelerator]);
        }
    }
    app.set_accels_for_action("win.shortcuts", &["<Primary>question"]);
}

/// Give the focus to the item of `page` when another item of `sidebar` has
/// it, so the arrows and a screen reader go on from the page shown.
fn follow_focus(sidebar: &adw::Sidebar, page: u32) {
    let focus = sidebar.root().and_then(|root| root.focus());
    if focus.is_none_or(|focus| !focus.is_ancestor(sidebar)) {
        return;
    }
    let mut rows = Vec::new();
    list_rows(sidebar.upcast_ref(), &mut rows);
    if let Some(row) = rows.get(page as usize) {
        row.grab_focus();
    }
}

/// The keyboard shortcuts: a page each, and this list.
fn shortcuts_dialog() -> adw::ShortcutsDialog {
    let section = adw::ShortcutsSection::new(None);
    for (page, action) in [
        (LISTEN_PAGE, "app.listen-view"),
        (SPEAK_PAGE, "app.input-view"),
        (PROGRAMS_PAGE, "app.programs-view"),
        (CARDS_PAGE, "app.cards-view"),
    ] {
        let (_, title, _) = PAGES[page as usize];
        section.add(adw::ShortcutsItem::from_action(&tr(title), action));
    }
    section.add(adw::ShortcutsItem::from_action(
        &tr("Keyboard Shortcuts"),
        "win.shortcuts",
    ));
    let dialog = adw::ShortcutsDialog::new();
    dialog.add(section);
    dialog
}

/// "Clipping protection" under a volume past 100 %: Adjust to my taste,
/// scrolled to the protection, with the focus on its switch.
fn protection_action(
    app: &adw::Application,
    sidebar: &adw::Sidebar,
    navigation: &adw::NavigationView,
    taste: &Taste,
) -> gio::SimpleAction {
    let action = gio::SimpleAction::new("protection-view", None);
    let (sidebar, navigation) = (sidebar.downgrade(), navigation.downgrade());
    let limiter = taste.limiter.downgrade();
    action.connect_activate(move |_, _| {
        let (Some(sidebar), Some(navigation), Some(limiter)) =
            (sidebar.upgrade(), navigation.upgrade(), limiter.upgrade())
        else {
            return;
        };
        sidebar.set_selected(LISTEN_PAGE);
        navigation.replace_with_tags(TASTE);
        // Once the page is laid out, so the focus scrolls it into view.
        let limiter = limiter.downgrade();
        glib::idle_add_local_once(move || {
            let Some(limiter) = limiter.upgrade() else {
                return;
            };
            // An output that keeps the protection on rests the switch, and
            // the row says so.
            if !limiter.grab_focus()
                && let Some(row) = limiter.ancestor(gtk::ListBoxRow::static_type())
            {
                row.set_focusable(true);
                row.grab_focus();
            }
        });
    });
    app.add_action(&action);
    action
}

/// Devices with the focus on "All outputs in mono", where "I hear
/// from one side only" leads.
fn mono_action(window: &adw::ApplicationWindow, sidebar: &adw::Sidebar, cards: &Rc<Cards>) {
    let action = gio::SimpleAction::new("mono-view", None);
    let (sidebar, cards) = (sidebar.downgrade(), Rc::downgrade(cards));
    action.connect_activate(move |_, _| {
        let Some(sidebar) = sidebar.upgrade() else {
            return;
        };
        sidebar.set_selected(CARDS_PAGE);
        // Once the page is laid out, so the focus scrolls it into view.
        let cards = cards.clone();
        glib::idle_add_local_once(move || {
            if let Some(cards) = cards.upgrade() {
                cards.focus_mono();
            }
        });
    });
    window.add_action(&action);
}

/// Devices saying what to look for, for a person who did not find an output
/// (`missing-output`) or a microphone (`missing-input`) in a device menu.
fn missing_device_actions(
    window: &adw::ApplicationWindow,
    sidebar: &adw::Sidebar,
    cards: &Rc<Cards>,
) {
    for (name, kind) in [
        ("missing-output", NodeKind::Sink),
        ("missing-input", NodeKind::Source),
    ] {
        let action = gio::SimpleAction::new(name, None);
        let (sidebar, cards) = (sidebar.downgrade(), Rc::downgrade(cards));
        action.connect_activate(move |_, _| {
            let Some(sidebar) = sidebar.upgrade() else {
                return;
            };
            sidebar.set_selected(CARDS_PAGE);
            // Once the page is laid out, so the focus scrolls it into view.
            let cards = cards.clone();
            glib::idle_add_local_once(move || {
                if let Some(cards) = cards.upgrade() {
                    cards.arrive(kind);
                }
            });
        });
        window.add_action(&action);
    }
}

/// Listen with the focus where an action that opens it leads: the parameter
/// is one of the `silence::FOCUS_*` places. The volume of the output in use
/// and the device menu are on Listen itself, the cards to check and the
/// settings of the output in use in Sound outputs.
fn output_focus_action(
    app: &adw::Application,
    (sidebar, navigation): (&adw::Sidebar, &adw::NavigationView),
    (hero, outputs): (&Rc<Hero>, &Rc<Devices>),
) -> gio::SimpleAction {
    let action = gio::SimpleAction::new("output-focus", Some(glib::VariantTy::STRING));
    // An output's page lists every output again once it goes out of view,
    // and whenever the pages are replaced: an opener that shows one output
    // alone does so after replacing them.
    if let Some(page) = navigation.find_page("outputs") {
        let list = {
            let (outputs, page) = (Rc::downgrade(outputs), page.downgrade());
            Rc::new(move || {
                if let (Some(outputs), Some(page)) = (outputs.upgrade(), page.upgrade()) {
                    outputs.show_one(None);
                    page.set_title(&tr("Sound outputs"));
                }
            })
        };
        let hidden = list.clone();
        page.connect_hidden(move |_| hidden());
        navigation.connect_replaced(move |_| list());
    }
    let (sidebar, navigation) = (sidebar.downgrade(), navigation.downgrade());
    let (hero, outputs) = (Rc::downgrade(hero), Rc::downgrade(outputs));
    action.connect_activate(move |_, focus| {
        let (Some(sidebar), Some(navigation), Some(focus)) = (
            sidebar.upgrade(),
            navigation.upgrade(),
            focus.and_then(glib::Variant::str).map(str::to_owned),
        ) else {
            return;
        };
        sidebar.set_selected(LISTEN_PAGE);
        navigation.replace_with_tags(match focus.as_str() {
            silence::FOCUS_CARDS => OUTPUTS,
            silence::FOCUS_SETTINGS => OUTPUTS,
            _ => LISTEN,
        });
        // The page of the output in use, named after it.
        if focus == silence::FOCUS_SETTINGS
            && let (Some(outputs), Some(page)) =
                (outputs.upgrade(), navigation.find_page("outputs"))
        {
            outputs.open_in_use();
            if let Some(name) = outputs.single_name() {
                page.set_title(&name);
            }
        }
        // Once the page is laid out, so the focus scrolls it into view.
        let (hero, outputs) = (hero.clone(), outputs.clone());
        glib::idle_add_local_once(move || {
            let (Some(hero), Some(outputs)) = (hero.upgrade(), outputs.upgrade()) else {
                return;
            };
            match focus.as_str() {
                silence::FOCUS_CARDS => outputs.focus(&focus),
                silence::FOCUS_SETTINGS => outputs.focus(silence::FOCUS_VOLUME),
                silence::FOCUS_DEVICES => hero.open_picker(),
                _ => hero.focus_volume(),
            }
        });
    });
    app.add_action(&action);
    action
}

/// The primary menu's actions; a dialog gives the focus back to where it
/// was when the menu closed. The About dialog is built once per window; the
/// report fixes what it finds through `client`, with the state `shown`.
fn menu_actions(
    window: &adw::ApplicationWindow,
    pages: &Pages,
    (client, shown): (&Weak<Client>, &Rc<RefCell<State>>),
) -> Vec<gio::SimpleAction> {
    let presets = &pages.presets;
    let opener = |window: &adw::ApplicationWindow| {
        GtkWindowExt::focus(window).unwrap_or_else(|| window.clone().upcast())
    };
    let mut actions = Vec::new();
    for name in ["save-preset", "import-preset", "export-preset"] {
        let action = gio::SimpleAction::new(name, None);
        let (window_ref, presets) = (window.downgrade(), Rc::downgrade(presets));
        action.connect_activate(move |_, _| {
            let (Some(window), Some(presets)) = (window_ref.upgrade(), presets.upgrade()) else {
                return;
            };
            let opener = opener(&window);
            match name {
                "save-preset" => presets.save(&opener),
                "import-preset" => presets.import(&opener),
                _ => presets.export_menu(&opener),
            }
        });
        window.add_action(&action);
        actions.push(action);
    }
    let restore = gio::SimpleAction::new("restore-defaults", None);
    let (window_ref, client_ref) = (window.downgrade(), client.clone());
    restore.connect_activate(move |_, _| {
        if let Some(window) = window_ref.upgrade() {
            confirm_restore(&opener(&window), &client_ref);
        }
    });
    window.add_action(&restore);
    let about = gio::SimpleAction::new("about", None);
    let (window_ref, dialog) = (window.downgrade(), OnceCell::new());
    about.connect_activate(move |_, _| {
        if let Some(window) = window_ref.upgrade() {
            dialog.get_or_init(about_dialog).present(Some(&window));
        }
    });
    window.add_action(&about);
    let shortcuts = gio::SimpleAction::new("shortcuts", None);
    let window_ref = window.downgrade();
    shortcuts.connect_activate(move |_, _| {
        if let Some(window) = window_ref.upgrade() {
            shortcuts_dialog().present(Some(&window));
        }
    });
    window.add_action(&shortcuts);
    // Open while the state cannot be read too, when a diagnosis matters
    // most.
    let report = gio::SimpleAction::new("diagnostic-report", None);
    let (window_ref, client_ref, shown) = (window.downgrade(), client.clone(), shown.clone());
    let audio = Rc::downgrade(&pages.audio);
    report.connect_activate(move |_, _| {
        if let Some(window) = window_ref.upgrade() {
            crate::report::open_report(&window, (&client_ref, &shown), &audio);
        }
    });
    window.add_action(&report);
    // "Something wrong with the sound?"
    let help = gio::SimpleAction::new("troubleshoot", None);
    let (window_ref, client) = (window.downgrade(), client.clone());
    let (audio, program_name) = (Rc::downgrade(&pages.audio), pages.program_name.clone());
    help.connect_activate(move |_, _| {
        if let Some(window) = window_ref.upgrade() {
            crate::report::open_trouble(&window, &client, (&audio, &program_name));
        }
    });
    window.add_action(&help);
    let assistant = gio::SimpleAction::new("ask-assistant", None);
    let (window_ref, audio) = (window.downgrade(), Rc::downgrade(&pages.audio));
    assistant.connect_activate(move |_, _| {
        if let Some(window) = window_ref.upgrade() {
            crate::assistant::open(&window, &audio, None);
        }
    });
    window.add_action(&assistant);
    actions
}

/// Ask over `opener` before bringing the settings back to a first start's,
/// which cannot be undone, then do it through `client`.
fn confirm_restore(opener: &gtk::Widget, client: &Weak<Client>) {
    let Some(window) = opener.root() else {
        return;
    };
    let alert = big_gtk_kit::alert::Alert::new(
        Some(opener),
        Some(&tr("Restore the defaults?")),
        Some(&tr(
            "Every device goes back to Automatic, without the changes you made or what you said it is, \
             and the microphones' settings go back to their defaults. Headphone corrections, hearing \
             adjustments, saved profiles and microphone calibrations stay.",
        )),
    );
    alert.add_response("cancel", &tr("Cancel"));
    alert.add_response("restore", &tr("Restore"));
    alert.set_response_appearance("restore", adw::ResponseAppearance::Destructive);
    alert.set_default_response(Some("cancel"));
    alert.set_close_response("cancel");
    let (client, opener) = (client.clone(), opener.downgrade());
    alert.choose(move |response| {
        if response != "restore" {
            if let Some(opener) = opener.upgrade() {
                opener.grab_focus();
            }
            return;
        }
        let Some(client) = client.upgrade() else {
            return;
        };
        glib::spawn_future_local(async move {
            // Each part says its own failure: the sound settings may be back
            // while the microphone's are not.
            let failed = match client.call(vec![Command::RestoreDefaults]).await {
                Err(error) => Some((tr("Could not restore the defaults"), error)),
                Ok(()) => client
                    .call(vec![Command::RestoreMicrophoneDefaults])
                    .await
                    .err()
                    .map(|error| (tr("Could not restore the microphone settings"), error)),
            };
            if let Some((title, error)) = failed {
                crate::show_error(&window, &title, &crate::cause(&error));
            }
        });
    });
}

/// A preset just imported: Choose, with its tile focused.
fn show_preset_action(
    window: &adw::ApplicationWindow,
    sidebar: &adw::Sidebar,
    navigation: &adw::NavigationView,
    processing: &Rc<Processing>,
) {
    let action = gio::SimpleAction::new("show-preset", Some(glib::VariantTy::STRING));
    let (sidebar, navigation) = (sidebar.downgrade(), navigation.downgrade());
    let processing = Rc::downgrade(processing);
    action.connect_activate(move |_, name| {
        let (Some(sidebar), Some(navigation), Some(processing), Some(name)) = (
            sidebar.upgrade(),
            navigation.upgrade(),
            processing.upgrade(),
            name.and_then(glib::Variant::str),
        ) else {
            return;
        };
        sidebar.set_selected(LISTEN_PAGE);
        navigation.replace_with_tags(PROFILES);
        processing.reveal_preset(name);
    });
    window.add_action(&action);
}

/// The status page shown until BigSound's state is read: its view, the
/// page, the spinner, the reason to copy and Try again.
fn status_page() -> (
    adw::ToolbarView,
    adw::StatusPage,
    gtk::Spinner,
    gtk::Label,
    [gtk::Button; 2],
) {
    let status = adw::StatusPage::new();
    status.set_vexpand(true);
    let column = gtk::Box::new(gtk::Orientation::Vertical, 18);
    column.set_halign(gtk::Align::Center);
    let spinner = gtk::Spinner::new();
    spinner.set_size_request(32, 32);
    column.append(&spinner);
    // Selectable, so the error can be copied into a report.
    let detail = crate::layout::centered("", &[]);
    detail.set_selectable(true);
    column.append(&detail);
    let start = gtk::Button::builder()
        .label(tr("Try again"))
        .halign(gtk::Align::Center)
        .css_classes(["pill", "suggested-action"])
        .build();
    column.append(&start);
    let report = gtk::Button::builder()
        .label(tr("Support report…"))
        .action_name("win.diagnostic-report")
        .halign(gtk::Align::Center)
        .css_classes(["pill"])
        .build();
    column.append(&report);
    status.set_child(Some(&column));
    let view = adw::ToolbarView::new();
    view.add_top_bar(&big_gtk_kit::window_handle::header_bar(
        adw::HeaderBar::builder(),
    ));
    view.set_content(Some(&status));
    (view, status, spinner, detail, [start, report])
}

/// `side` as the BigLinux desktop's settings draw theirs, where this window
/// answers the card "Sound": the card's picture, name and color over `sidebar`.
fn painted(side: &adw::ToolbarView, sidebar: &adw::Sidebar) -> gtk::Box {
    /// The card's hue and picture.
    const HUE: u16 = 285;
    const PICTURE: &str = "som";
    big_gtk_kit::painted_side::paint(side, HUE);
    sidebar.set_vexpand(true);
    let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
    column.append(&big_gtk_kit::window_handle::build(
        gtk::WindowHandle::builder().child(&big_gtk_kit::painted_side::head(
            &big_gtk_kit::painted_side::picture(PICTURE),
            &tr("Sound"),
            &tr("Low volume, sound in the wrong place or no sound at all"),
        )),
    ));
    column.append(sidebar);
    column
}

/// The sidebar beside the content.
fn split_view(
    sidebar: &adw::Sidebar,
    content_page: &adw::NavigationPage,
) -> adw::NavigationSplitView {
    // No title: a thin strip to drag the window by, as tall as the window's
    // buttons once the sidebar shows them alone, and the pages under it,
    // where a header over them would take their presses.
    let sidebar_view = adw::ToolbarView::new();
    sidebar_view.add_top_bar(&big_gtk_kit::window_handle::header_bar(
        adw::HeaderBar::builder()
            .show_title(false)
            .css_classes(["sidebar-header"]),
    ));
    if big_os_kit::compositor_session::painted_side() {
        sidebar_view.set_content(Some(&painted(&sidebar_view, sidebar)));
    } else {
        sidebar_view.set_content(Some(sidebar));
    }
    let sidebar_page = adw::NavigationPage::new(&sidebar_view, "BigSound");
    adw::NavigationSplitView::builder()
        .sidebar(&sidebar_page)
        .content(content_page)
        .min_sidebar_width(264.0)
        .max_sidebar_width(264.0)
        .build()
}

/// What a state read reaches: the pages, the sidebar's items of Listen and
/// Speak, and the values of the profile in use, which the sliders mark and
/// Back to default returns to.
struct Followers {
    updating: Rc<Cell<bool>>,
    audio: Weak<Audio>,
    controls: Rc<Controls>,
    processing: Rc<Processing>,
    hero: Rc<Hero>,
    outputs: Rc<Devices>,
    inputs: Rc<Devices>,
    speak: Rc<Speak>,
    taste: Rc<Taste>,
    equalizer: Rc<ListenEqualizer>,
    hearing: Rc<HearingPage>,
    programs: Rc<Programs>,
    status: Rc<Status>,
    listen_item: adw::SidebarItem,
    speak_item: adw::SidebarItem,
    shown: Rc<RefCell<State>>,
}

impl Followers {
    /// What the state reaches: the `pages`, the sidebar's items of Listen
    /// and Speak, and `shown`, the state the dialogs read.
    fn new(
        pages: Pages,
        [listen_item, speak_item]: [adw::SidebarItem; 2],
        (shown, updating): (Rc<RefCell<State>>, Rc<Cell<bool>>),
    ) -> Self {
        Followers {
            updating,
            audio: Rc::downgrade(&pages.audio),
            controls: pages.controls,
            processing: pages.processing,
            hero: pages.hero,
            outputs: pages.outputs,
            inputs: pages.inputs,
            speak: pages.speak,
            taste: pages.taste,
            equalizer: pages.equalizer,
            hearing: pages.hearing,
            programs: pages.programs,
            status: pages.status,
            listen_item,
            speak_item,
            shown,
        }
    }

    /// Show `state` everywhere, the values of its profile `reference`
    /// marked, with the shared `updating` flag set.
    fn sync(&self, state: &State, reference: Option<&HashMap<String, f64>>) {
        self.updating.set(true);
        self.controls.sync(state);
        self.controls.mark(reference);
        let audio = self.audio.upgrade();
        let graph = audio.as_ref().map(|audio| audio.graph());
        let graph = graph.as_ref().and_then(|graph| graph.as_ref());
        let device_line = graph.and_then(|graph| naming::described(graph, &state.device));
        self.processing.sync(state, device_line);
        self.taste.show_device(&self.processing.device_name(state));
        self.hearing
            .show_device(&self.processing.device_name(state));
        self.outputs.sync(state);
        self.inputs.sync(state);
        self.speak.sync(state);
        show_speak_item(&self.speak_item, &self.speak);
        self.taste.sync(state);
        self.equalizer.sync(state);
        self.hearing.sync(state);
        self.programs.sync(state);
        self.hero.sync(state);
        show_listen_item(
            &self.listen_item,
            (&self.hero, &self.outputs),
            (graph, audio.as_ref().is_some_and(|audio| audio.looping())),
            state,
        );
        *self.shown.borrow_mut() = state.clone();
        self.status.show(graph);
        self.updating.set(false);
    }
}

/// The actions of the window: the views, the primary menu and the preset
/// just imported. Those it returns act on the controls only: the client
/// turns them off while the state is unread.
fn actions(
    (app, window): (&adw::Application, &adw::ApplicationWindow),
    sidebar: &adw::Sidebar,
    navigations: &Navigations,
    pages: &Pages,
    state: (&Weak<Client>, &Rc<RefCell<State>>),
) -> Vec<gio::SimpleAction> {
    add_views(app, sidebar, navigations);
    let navigation = &navigations.listen;
    let mut actions = vec![
        protection_action(app, sidebar, navigation, &pages.taste),
        output_focus_action(app, (sidebar, navigation), (&pages.hero, &pages.outputs)),
    ];
    actions.extend(menu_actions(window, pages, state));
    show_preset_action(window, sidebar, navigation, &pages.processing);
    actions
}

/// The content beside the sidebar, its pages following the sidebar, the
/// levels and the graph: the navigations of Listen and Speak, the sidebar's
/// items and the content's page.
fn follow_pages(
    window: &adw::ApplicationWindow,
    sidebar: &adw::Sidebar,
    pages: &Pages,
    (client, shown): (&Weak<Client>, &Rc<RefCell<State>>),
) -> (Navigations, [adw::SidebarItem; 4], adw::NavigationPage) {
    let navigations = pages.navigations();
    let cards = pages.cards(sidebar, &navigations.listen);
    let content = pages.content(&navigations, &cards);
    let content_page = adw::NavigationPage::new(&content, &tr(PAGES[LISTEN_PAGE as usize].1));
    let items = sidebar_items(sidebar);
    let meters = pages.meters(window, (sidebar, &navigations));
    follow_view(
        window,
        (sidebar, &navigations),
        (&content, &content_page),
        &meters,
    );
    pages.follow_levels(sidebar);
    pages.follow_graph((&cards, client), &items, shown, &meters);
    pages.narrow_breakpoint(window, &cards);
    mono_action(window, sidebar, &cards);
    missing_device_actions(window, sidebar, &cards);
    (navigations, items, content_page)
}

/// The window, on the sidebar's `page`.
pub fn build_window(app: &adw::Application, page: u32) {
    let updating = Rc::new(Cell::new(false));
    let audio = Audio::new();
    let client = Client::new(&audio);
    let voice = VoiceLink::new();
    let dispatch = Rc::downgrade(&client);
    let shown = Rc::new(RefCell::new(State::default()));
    let pages = Pages::new(
        (audio, &dispatch, &Rc::downgrade(&voice)),
        &updating,
        &shown,
    );
    let window = new_window(
        app,
        &dispatch,
        &Rc::downgrade(&voice),
        (
            &Rc::downgrade(&pages.equalizer),
            &Rc::downgrade(&pages.audio),
        ),
    );
    let sidebar = adw::Sidebar::new();
    let (navigations, items, content_page) =
        follow_pages(&window, &sidebar, &pages, (&dispatch, &shown));
    crate::other_effects::warn(&window, &pages.audio);
    // The window owns the PipeWire connection, BigSound's state and Voice.
    let owned = (pages.audio.clone(), client.clone(), voice);
    window.connect_destroy(move |_| {
        let _ = &owned;
    });
    let state = (&dispatch, &shown);
    let control_actions = actions((app, &window), &sidebar, &navigations, &pages, state);
    let (status_view, status, spinner, detail, [again, report]) = status_page();
    let stack = gtk::Stack::new();
    stack.add_named(&split_view(&sidebar, &content_page), Some("controls"));
    stack.add_named(&status_view, Some("status"));
    window.set_content(Some(&stack));
    sidebar.set_selected(page);
    let [listen_item, speak_item, ..] = items;
    let followers = Followers::new(pages, [listen_item, speak_item], (shown, updating));
    client.attach(Ui {
        window: window.clone(),
        pages: stack,
        status,
        spinner,
        detail,
        again,
        report,
        control_actions,
        sync: Box::new(move |state, reference| followers.sync(state, reference)),
        closing: Cell::new(false),
    });
    window.present();
}
