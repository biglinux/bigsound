//! The window: a sidebar of pages, each with its state as the subtitle,
//! beside the page chosen, and a status page in place of both until
//! BigSound's state is read. It opens at once; that state and PipeWire's
//! graph reach the pages as they come.
use crate::audio::Audio;
use crate::cards::Cards;
use crate::client::{Client, Ui};
use crate::controls::Controls;
use crate::devices::Devices;
use crate::equalizer::listen::ListenEqualizer;
use crate::hearing_page::HearingPage;
use crate::hearing_test::HearingTest;
use crate::hero::Hero;
use crate::home::Home;
use crate::presets::{self, Presets};
use crate::processing::Processing;
use crate::programs::Programs;
use crate::running::Fault;
use crate::silence::{self, ProgramName};
use crate::speak::Speak;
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
const PAGES: [(&str, &str, &str); 5] = [
    ("home", n("Home"), HOME_ICON),
    ("listen", n("Listen"), LISTEN_ICON),
    ("speak", n("Speak"), SPEAK_ICON),
    ("programs", n("Programs"), "view-app-grid-symbolic"),
    ("cards", n("Devices"), "audio-card-symbolic"),
];
const HOME_PAGE: u32 = 0;
const LISTEN_PAGE: u32 = 1;
const SPEAK_PAGE: u32 = 2;
const PROGRAMS_PAGE: u32 = 3;
const CARDS_PAGE: u32 = 4;
const HOME_ICON: &str = "go-home-symbolic";
const LISTEN_ICON: &str = "audio-speakers-symbolic";
const SPEAK_ICON: &str = "audio-input-microphone-symbolic";
/// Listen's subpages, by their navigation tags, from the page itself.
const LISTEN: &[&str] = &["listen"];
const TASTE: &[&str] = &["listen", "taste"];
const PROFILES: &[&str] = &["listen", "taste", "profiles"];
const EQUALIZER: &[&str] = &["listen", "equalizer"];
const HEARING: &[&str] = &["listen", "hearing"];
const OUTPUTS: &[&str] = &["listen", "taste", "outputs"];
const OUTPUT_SETTINGS: &[&str] = &["listen", "outputs"];
/// Speak's subpages, by their navigation tags, from the page itself.
const SPEAK: &[&str] = &["speak"];
const MICROPHONES: &[&str] = &["speak", "speak-more", "microphones"];
const VOICE_EQUALIZER: &[&str] = &["speak", "voice-equalizer"];
/// The icon of a sidebar item whose page shows a fault.
const FAULT_ICON: &str = "dialog-error-symbolic";
/// The subtitle of a page with nothing to say while PipeWire is away.
const NO_SERVICE: &str = "—";

/// A page of the content side: its header bar with the primary menu, and
/// `top` under the header; the page's title in the header when `titled`.
fn content_view(
    content: &impl IsA<gtk::Widget>,
    top: Option<&adw::Banner>,
    titled: bool,
) -> adw::ToolbarView {
    let menu = gtk::MenuButton::builder()
        .icon_name("open-menu-symbolic")
        .popover(&presets::main_menu())
        .primary(true)
        .tooltip_text(tr("Main menu"))
        .build();
    // Else the button is named after the items of its popover.
    menu.update_property(&[gtk::accessible::Property::Label(&tr("Main menu"))]);
    let header =
        big_gtk_kit::window_handle::header_bar(adw::HeaderBar::builder().show_title(titled));
    header.pack_end(&menu);
    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    if let Some(top) = top {
        view.add_top_bar(top);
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
    for (tag, title, view) in pages {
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
    /// The settings of the output in use, on Listen.
    in_use_settings: Rc<Devices>,
    /// Microphones, under Speak.
    inputs: Rc<Devices>,
    speak: Rc<Speak>,
    programs: Rc<Programs>,
    home: Rc<Home>,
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
        let kind = adw::PreferencesGroup::new();
        kind.add(&processing.device_kind.row);
        outputs.set_in_use_group(&kind);
        let in_use_settings = Devices::in_use_settings((&audio, &program_name), client);
        in_use_settings.group().add(&processing.listen_kind.row);
        Pages {
            processing,
            hero: Hero::new(&audio, client, &program_name),
            taste: Taste::new(&controls, &presets, client, updating),
            equalizer: ListenEqualizer::new(&audio, client),
            hearing: HearingPage::new(client, &HearingTest::new(client, &Rc::downgrade(&audio))),
            outputs,
            in_use_settings,
            inputs: Devices::new(NodeKind::Source, (&audio, &program_name), client),
            speak: Speak::new(&audio, client),
            home: Home::new(&audio, (client, shown), &program_name),
            programs,
            presets,
            controls,
            audio,
            program_name,
        }
    }

    /// Listen: its first card, the questions about the device in use,
    /// Improve the sound and Night mode, clearer voices and even volume,
    /// and the way to Adjust to my taste.
    fn listen_page(&self) -> gtk::ScrolledWindow {
        crate::home::scrolled_column(
            crate::home::PAGE_TOP,
            &[
                self.hero.root.upcast_ref(),
                self.in_use_settings.group().upcast_ref(),
                self.processing.prompts.upcast_ref(),
                self.processing.cards.upcast_ref(),
                self.processing.sound.upcast_ref(),
                self.processing.taste_row.upcast_ref(),
            ],
        )
    }

    /// Listen and its subpages, and Speak and its.
    fn navigations(&self) -> Navigations {
        let banner = Some(&self.processing.banner);
        let listen = navigation(vec![
            (
                "listen",
                tr("Listen"),
                content_view(&self.listen_page(), banner, true),
            ),
            (
                "taste",
                tr("Adjust to my taste"),
                content_view(&self.taste.page, None, true),
            ),
            (
                "profiles",
                tr("Saved profiles"),
                content_view(&self.processing.profiles_page, None, true),
            ),
            (
                "equalizer",
                tr("Equalizer"),
                content_view(&self.equalizer.page, None, true),
            ),
            (
                "outputs",
                tr("Sound outputs"),
                content_view(&self.outputs.page, None, true),
            ),
            (
                "hearing",
                tr("Adjust to my hearing"),
                content_view(&self.hearing.page, None, true),
            ),
        ]);
        let speak = navigation(vec![
            (
                "speak",
                tr("Speak"),
                content_view(&self.speak.page, None, true),
            ),
            (
                "voice-equalizer",
                tr("Equalizer"),
                content_view(&self.speak.voice_equalizer.page, None, true),
            ),
            (
                "speak-more",
                tr("Adjust to my taste"),
                content_view(&self.speak.more_page, None, true),
            ),
            (
                "microphones",
                tr("Microphones"),
                content_view(&self.inputs.page, None, true),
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
            navigation.replace_with_tags(OUTPUT_SETTINGS);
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
        let content = gtk::Stack::new();
        let stack_name = |page: u32| Some(PAGES[page as usize].0);
        // Its own state sentence heads Home, in place of a title.
        content.add_named(
            &content_view(&self.home.page, None, false),
            stack_name(HOME_PAGE),
        );
        content.add_named(&navigations.listen, stack_name(LISTEN_PAGE));
        content.add_named(
            &content_view(&self.programs.page, Some(&self.programs.banner), true),
            stack_name(PROGRAMS_PAGE),
        );
        content.add_named(&navigations.speak, stack_name(SPEAK_PAGE));
        content.add_named(
            &content_view(&cards.page, None, true),
            stack_name(CARDS_PAGE),
        );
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
            home: self.home.clone(),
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
        let (hero, outputs, inputs, programs, home, speak, sidebar) = (
            self.hero.clone(),
            self.outputs.clone(),
            self.inputs.clone(),
            self.programs.clone(),
            self.home.clone(),
            self.speak.clone(),
            sidebar.downgrade(),
        );
        self.audio.connect_level(
            move |node, peak| match sidebar.upgrade().map(|s| s.selected()) {
                Some(HOME_PAGE) => home.level(node, peak),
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
        let speak = self.speak.clone();
        self.audio
            .connect_spectrum(move |node, bands| speak.spectrum(node, bands));
    }

    /// Each reading of the graph reaches the mixer pages and the sidebar's
    /// subtitles, then the meters.
    fn follow_graph(
        &self,
        (cards, client): (&Rc<Cards>, &Weak<Client>),
        items: &[adw::SidebarItem; 5],
        shown: &Rc<RefCell<State>>,
        meters: &Rc<dyn Fn()>,
    ) {
        let (client, hero, settings) = (
            client.clone(),
            self.hero.clone(),
            self.in_use_settings.clone(),
        );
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
        let (home, speak) = (self.home.clone(), self.speak.clone());
        let [
            home_item,
            listen_item,
            input_item,
            programs_item,
            cards_item,
        ] = items.clone();
        self.audio.connect_graph(move |graph| {
            // BigSound's state first: the pages below read it.
            if let Some(client) = client.upgrade() {
                client.follow(graph);
            }
            outputs.show(graph);
            settings.show(graph);
            hero.show(graph);
            inputs.show(graph);
            speak.show(graph);
            programs.show(graph);
            cards.show(graph);
            match graph {
                Some(graph) => {
                    programs_item.set_subtitle(Some(&Programs::summary(graph)));
                    input_item.set_subtitle(Some(&inputs.summary(graph)));
                    cards_item.set_subtitle(Some(&Cards::summary(graph)));
                    processing.set_device_line(naming::described(graph, &shown.borrow().device));
                }
                None => {
                    for item in [&programs_item, &input_item, &cards_item] {
                        item.set_subtitle(Some(NO_SERVICE));
                    }
                    processing.set_device_line(None);
                }
            }
            show_listen_item(&listen_item, (&hero, &outputs), graph, &shown.borrow());
            taste.show_device(&processing.device_name(&shown.borrow()));
            home.show_graph(graph);
            show_home_item(&home_item, &home);
            show_speak_item(&input_item, &speak);
            let microphone = graph
                .filter(|_| home.unstable())
                .and_then(|graph| Some(naming::naming(graph, graph.default_source()?).short));
            if let Some(microphone) = microphone {
                input_item.set_subtitle(Some(
                    &tr("{device} · unstable").replace("{device}", &microphone),
                ));
            }
            meters();
        });
    }

    /// Below 840 px the tools of the strips keep their icons and lose their
    /// words, the names take the room, the cards of Home and Listen stack,
    /// and those of Devices take one column.
    fn narrow_breakpoint(&self, window: &adw::ApplicationWindow, cards: &Rc<Cards>) {
        let breakpoint = adw::Breakpoint::new(
            adw::BreakpointCondition::parse("max-width: 839px")
                .expect("a literal condition parses"),
        );
        breakpoint.add_setter(
            &self.home.cards,
            "orientation",
            Some(&gtk::Orientation::Vertical.to_value()),
        );
        breakpoint.add_setter(
            &self.processing.cards,
            "orientation",
            Some(&gtk::Orientation::Vertical.to_value()),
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
/// take the room of the title. Home has a section of its own above the
/// pages of the sound, and Devices one under them.
fn sidebar_items(sidebar: &adw::Sidebar) -> [adw::SidebarItem; 5] {
    let sections = [(); 3].map(|()| adw::SidebarSection::new());
    let items = PAGES.map(|(name, title, icon)| {
        let item = adw::SidebarItem::builder()
            .title(tr(title))
            .icon_name(icon)
            .build();
        let section = match name {
            "home" => &sections[0],
            "cards" => &sections[2],
            _ => &sections[1],
        };
        section.append(item.clone());
        item
    });
    for section in sections {
        sidebar.append(section);
    }
    name_sidebar_rows(sidebar, &items);
    items
}

/// Listen's sidebar item: the output in use and its volume, or how many
/// places the sound plays on, and an error icon while something keeps
/// processing from running, which its banner explains.
fn show_listen_item(
    item: &adw::SidebarItem,
    (hero, outputs): (&Hero, &Devices),
    graph: Option<&Graph>,
    state: &State,
) {
    let subtitle = match graph {
        None => NO_SERVICE.to_owned(),
        Some(_) if hero.places() >= 2 => {
            let count = u32::try_from(hero.places()).unwrap_or(u32::MAX);
            gettextrs::ngettext("{count} place", "{count} places", count)
                .replace("{count}", &hero.places().to_string())
        }
        Some(graph) => outputs.summary(graph),
    };
    item.set_subtitle(Some(&subtitle));
    // Without PipeWire there is no runtime to read, which is Home's to say.
    let fault = graph.is_some() && Fault::of_output(state, false).is_some();
    item.set_icon_name(Some(if fault { FAULT_ICON } else { LISTEN_ICON }));
}

/// Home's sidebar item: how the sound is, and an error icon while
/// something fails.
fn show_home_item(item: &adw::SidebarItem, home: &Home) {
    let (summary, fault) = home.summary();
    item.set_subtitle(Some(&summary));
    item.set_icon_name(Some(if fault { FAULT_ICON } else { HOME_ICON }));
}

/// Speak's sidebar item: an error icon while its banner says a
/// microphone's filters failed.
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
fn name_sidebar_rows(sidebar: &adw::Sidebar, items: &[adw::SidebarItem; 5]) {
    let mut rows = Vec::new();
    list_rows(sidebar.upcast_ref(), &mut rows);
    for (row, item) in rows.iter().zip(items) {
        row.update_property(&[gtk::accessible::Property::Label(
            &item.title().unwrap_or_default(),
        )]);
        // Weak: the row holds its item.
        let row = row.downgrade();
        item.connect_subtitle_notify(move |item| {
            let Some(row) = row.upgrade() else {
                return;
            };
            let subtitle = item.subtitle().unwrap_or_default();
            let said = if subtitle == NO_SERVICE {
                tr("No sound service")
            } else {
                subtitle.to_string()
            };
            row.update_property(&[gtk::accessible::Property::Description(&said)]);
        });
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

/// The views the shortcuts and the tests open.
fn view_actions(
    app: &adw::Application,
    sidebar: &adw::Sidebar,
    navigations: &Navigations,
) -> Vec<gio::SimpleAction> {
    let mut actions = Vec::new();
    // "processing-view" and "output-view" lead to where Listen keeps what
    // their pages held: Listen itself, and Sound outputs; "input-view" to
    // Speak, which holds what the input page held.
    for (name, page, tags, accelerator) in [
        ("home-view", HOME_PAGE, &[][..], Some("<Alt>Home")),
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
            if let Some(navigation) = navigations.of(page) {
                navigation.replace_with_tags(tags);
            }
        });
        app.add_action(&action);
        if let Some(accelerator) = accelerator {
            app.set_accels_for_action(&format!("app.{name}"), &[accelerator]);
        }
        actions.push(action);
    }
    app.set_accels_for_action("win.shortcuts", &["<Primary>question"]);
    actions
}

/// The keyboard shortcuts: a page each, and this list.
fn shortcuts_dialog() -> adw::ShortcutsDialog {
    let section = adw::ShortcutsSection::new(None);
    for (page, action) in [
        (HOME_PAGE, "app.home-view"),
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
            if let Some(limiter) = limiter.upgrade() {
                limiter.grab_focus();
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
            silence::FOCUS_SETTINGS => OUTPUT_SETTINGS,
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
    // "Something wrong with the sound?", and with a symptom of Home's open.
    for (name, symptom) in [
        ("troubleshoot", None),
        ("troubleshoot-symptom", Some(glib::VariantTy::STRING)),
    ] {
        let help = gio::SimpleAction::new(name, symptom);
        let (window_ref, client) = (window.downgrade(), client.clone());
        let (audio, program_name) = (Rc::downgrade(&pages.audio), pages.program_name.clone());
        help.connect_activate(move |_, symptom| {
            if let Some(window) = window_ref.upgrade() {
                let symptom = symptom.and_then(glib::Variant::str);
                crate::report::open_trouble(&window, &client, (&audio, &program_name), symptom);
            }
        });
        window.add_action(&help);
    }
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
    gtk::Button,
) {
    let status = adw::StatusPage::new();
    status.set_vexpand(true);
    let column = gtk::Box::new(gtk::Orientation::Vertical, 18);
    column.set_halign(gtk::Align::Center);
    let spinner = gtk::Spinner::new();
    spinner.set_size_request(32, 32);
    column.append(&spinner);
    // Selectable, so the error can be copied into a report.
    let detail = crate::home::centered("", &[]);
    detail.set_selectable(true);
    column.append(&detail);
    let start = gtk::Button::builder()
        .label(tr("Try again"))
        .halign(gtk::Align::Center)
        .css_classes(["pill", "suggested-action"])
        .build();
    column.append(&start);
    status.set_child(Some(&column));
    let view = adw::ToolbarView::new();
    view.add_top_bar(&big_gtk_kit::window_handle::header_bar(
        adw::HeaderBar::builder(),
    ));
    view.set_content(Some(&status));
    (view, status, spinner, detail, start)
}

/// The sidebar beside the content.
fn split_view(
    sidebar: &adw::Sidebar,
    content_page: &adw::NavigationPage,
) -> adw::NavigationSplitView {
    let sidebar_view = adw::ToolbarView::new();
    sidebar_view.add_top_bar(&big_gtk_kit::window_handle::header_bar(
        adw::HeaderBar::builder(),
    ));
    sidebar_view.set_content(Some(sidebar));
    let sidebar_page = adw::NavigationPage::new(&sidebar_view, "BigSound");
    adw::NavigationSplitView::builder()
        .sidebar(&sidebar_page)
        .content(content_page)
        .min_sidebar_width(264.0)
        .max_sidebar_width(264.0)
        .build()
}

/// What a state read reaches: the pages, the sidebar's items of Home and
/// Listen, and the values of the profile in use, which the sliders mark and
/// Back to default returns to.
struct Followers {
    updating: Rc<Cell<bool>>,
    audio: Weak<Audio>,
    controls: Rc<Controls>,
    processing: Rc<Processing>,
    hero: Rc<Hero>,
    outputs: Rc<Devices>,
    in_use_settings: Rc<Devices>,
    inputs: Rc<Devices>,
    speak: Rc<Speak>,
    taste: Rc<Taste>,
    equalizer: Rc<ListenEqualizer>,
    hearing: Rc<HearingPage>,
    programs: Rc<Programs>,
    home: Rc<Home>,
    home_item: adw::SidebarItem,
    listen_item: adw::SidebarItem,
    speak_item: adw::SidebarItem,
    shown: Rc<RefCell<State>>,
}

impl Followers {
    /// What the state reaches: the `pages`, the sidebar's items of Home,
    /// Listen and Speak, and `shown`, the state the dialogs read.
    fn new(
        pages: Pages,
        [home_item, listen_item, speak_item]: [adw::SidebarItem; 3],
        (shown, updating): (Rc<RefCell<State>>, Rc<Cell<bool>>),
    ) -> Self {
        Followers {
            updating,
            audio: Rc::downgrade(&pages.audio),
            controls: pages.controls,
            processing: pages.processing,
            hero: pages.hero,
            outputs: pages.outputs,
            in_use_settings: pages.in_use_settings,
            inputs: pages.inputs,
            speak: pages.speak,
            taste: pages.taste,
            equalizer: pages.equalizer,
            hearing: pages.hearing,
            programs: pages.programs,
            home: pages.home,
            home_item,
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
        self.in_use_settings.sync(state);
        self.inputs.sync(state);
        self.speak.sync(state);
        show_speak_item(&self.speak_item, &self.speak);
        self.taste.sync(state);
        self.equalizer.sync(state);
        self.hearing.sync(state);
        self.programs.sync(state);
        self.hero.sync(state);
        show_listen_item(&self.listen_item, (&self.hero, &self.outputs), graph, state);
        *self.shown.borrow_mut() = state.clone();
        self.home.sync();
        show_home_item(&self.home_item, &self.home);
        self.updating.set(false);
    }
}

/// The actions of the window: the views, the primary menu and the preset
/// just imported. The views and the menu's preset actions act on the
/// controls only, which the client turns off while the state is unread.
fn actions(
    (app, window): (&adw::Application, &adw::ApplicationWindow),
    sidebar: &adw::Sidebar,
    navigations: &Navigations,
    pages: &Pages,
    state: (&Weak<Client>, &Rc<RefCell<State>>),
) -> Vec<gio::SimpleAction> {
    let mut actions = view_actions(app, sidebar, navigations);
    let navigation = &navigations.listen;
    actions.push(protection_action(app, sidebar, navigation, &pages.taste));
    actions.push(output_focus_action(
        app,
        (sidebar, navigation),
        (&pages.hero, &pages.outputs),
    ));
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
) -> (Navigations, [adw::SidebarItem; 5], adw::NavigationPage) {
    let navigations = pages.navigations();
    let cards = pages.cards(sidebar, &navigations.listen);
    let content = pages.content(&navigations, &cards);
    let content_page = adw::NavigationPage::new(&content, &tr(PAGES[HOME_PAGE as usize].1));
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
    (navigations, items, content_page)
}

/// The window, on Speak when `on_input`, else on Home.
pub fn build_window(app: &adw::Application, on_input: bool) {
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
    let view_actions = actions((app, &window), &sidebar, &navigations, &pages, state);
    let (status_view, status, spinner, detail, again) = status_page();
    let stack = gtk::Stack::new();
    stack.add_named(&split_view(&sidebar, &content_page), Some("controls"));
    stack.add_named(&status_view, Some("status"));
    window.set_content(Some(&stack));
    if on_input {
        sidebar.set_selected(SPEAK_PAGE);
    }
    let [home_item, listen_item, speak_item, ..] = items;
    let followers = Followers::new(
        pages,
        [home_item, listen_item, speak_item],
        (shown, updating),
    );
    client.attach(Ui {
        window: window.clone(),
        pages: stack,
        status,
        spinner,
        detail,
        again,
        view_actions,
        sync: Box::new(move |state, reference| followers.sync(state, reference)),
        closing: Cell::new(false),
    });
    window.present();
}
