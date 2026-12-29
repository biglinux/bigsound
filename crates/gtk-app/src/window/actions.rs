//! The actions of the window: its views, the primary menu, and the places the
//! pages send the person to.

use super::{
    CARDS_PAGE, LISTEN_PAGE, Navigations, PAGES, PROGRAMS_PAGE, Pages, SPEAK_PAGE, list_rows,
};
use crate::cards::Cards;
use crate::client::{Client, Command};
use crate::devices::Devices;
use crate::hero::Hero;
use crate::processing::Processing;
use crate::taste::Taste;
use crate::{about_dialog, silence, tr};
use bigsound_audio::NodeKind;
use bigsound_core::state::State;
use gtk::{gio, glib};
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::{OnceCell, RefCell};
use std::rc::{Rc, Weak};

/// Listen's subpages, by their navigation tags, from the page itself.
const LISTEN: &[&str] = &["listen"];
const TASTE: &[&str] = &["listen", "taste"];
const PROFILES: &[&str] = &["listen", "taste", "profiles"];
const EQUALIZER: &[&str] = &["listen", "equalizer"];
const HEARING: &[&str] = &["listen", "hearing"];
pub(super) const OUTPUTS: &[&str] = &["listen", "outputs"];
/// Speak's subpages, by their navigation tags, from the page itself.
const SPEAK: &[&str] = &["speak"];
const MICROPHONES: &[&str] = &["speak", "microphones"];
const VOICE_EQUALIZER: &[&str] = &["speak", "voice-equalizer"];

/// The actions of the window: the views, the primary menu and the preset
/// just imported. Those it returns act on the controls only: the client
/// turns them off while the state is unread.
pub(super) fn actions(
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

/// The views the shortcuts and another start of the program open, at once or
/// when the controls show.
fn add_views(app: &adw::Application, sidebar: &adw::Sidebar, navigations: &Navigations) {
    for (name, page, tags, accelerator) in [
        ("listen-view", LISTEN_PAGE, LISTEN, Some("<Primary>1")),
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
pub(super) fn mono_action(
    window: &adw::ApplicationWindow,
    sidebar: &adw::Sidebar,
    cards: &Rc<Cards>,
) {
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
pub(super) fn missing_device_actions(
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
    let played = pages.played.clone();
    help.connect_activate(move |_, _| {
        if let Some(window) = window_ref.upgrade() {
            crate::report::open_trouble(&window, &client, (&audio, &program_name), &played);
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
    let body = tr(
        "Every device goes back to Automatic, without the changes you made or what you said it is, \
         and the microphones' settings go back to their defaults. Headphone corrections, hearing \
         adjustments, saved profiles and microphone calibrations stay.",
    );
    let client = client.clone();
    let restore = move || {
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
    };
    crate::ask_before(
        opener,
        &tr("Restore the defaults?"),
        &body,
        (&tr("Cancel"), &tr("Restore")),
        restore,
    );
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
