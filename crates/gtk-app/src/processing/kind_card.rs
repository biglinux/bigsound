//! Listen's card of the type of the output in use, right under its first
//! card: what BigSound optimizes the output for, who chose it and what it
//! does, with Change and, while the person chose it, Back to automatic.
//! For an output Automatic does not know, the card asks "Speaker or
//! headphones?" instead, with both answers and Other…; until the person
//! answers, the output plays Original sound.
use crate::client::{Client, Command, HEADPHONE, SPEAKER, send};
use crate::layout::{icon_button, set_usable, text};
use crate::{naming, targets, tr};
use bigsound_core::state::State;
use gtk::prelude::*;
use gtk::{gio, glib};
use libadwaita as adw;
use std::cell::RefCell;
use std::rc::{Rc, Weak};

/// The action of the menu of types, whose state is the profile the person
/// chose, or "" while Automatic picks.
const CHOOSE: &str = "choose";

/// Tell BigSound that the output whose key is `key`, named `device`, is
/// `kind` ([`SPEAKER`] or [`HEADPHONE`]); a screen reader hears it on
/// `focus`, or `widget` shows why it could not.
pub(crate) fn answer_kind(
    client: &Weak<Client>,
    key: String,
    kind: &'static str,
    device: &str,
    focus: &gtk::Widget,
    widget: &gtk::Widget,
) {
    let Some(client) = client.upgrade() else {
        return;
    };
    let (done, failed) = if kind == SPEAKER {
        (
            tr("{device}: optimized for speakers"),
            tr("Could not optimize for speakers"),
        )
    } else {
        (
            tr("{device}: optimized for headphones"),
            tr("Could not optimize for headphones"),
        )
    };
    let done = done.replace("{device}", device);
    let (focus, widget) = (focus.clone(), widget.clone());
    glib::spawn_future_local(async move {
        match client.call(vec![Command::DeviceKind(key, kind)]).await {
            Ok(()) => crate::announce(&focus, &done),
            Err(error) => crate::show_error(&widget, &failed, &crate::cause(&error)),
        }
    });
}

/// A button of `label` that opens the menu of types, `menu`.
fn menu_button(label: &str, menu: &gio::Menu) -> gtk::MenuButton {
    let button = gtk::MenuButton::builder()
        .label(label)
        .menu_model(menu)
        .always_show_arrow(true)
        .valign(gtk::Align::Center)
        .build();
    // Named by its own words: without a label of its own, an open menu's
    // contents would name it.
    button.update_property(&[gtk::accessible::Property::Label(label)]);
    button
}

pub(crate) struct KindCard {
    pub(crate) root: gtk::Box,
    icon: gtk::Image,
    caption: gtk::Label,
    title: gtk::Label,
    detail: gtk::Label,
    back: gtk::Button,
    change: gtk::MenuButton,
    answers: gtk::Box,
    speaker: gtk::Button,
    headphone: gtk::Button,
    /// The menu's sections: Automatic, every type, then the profiles the
    /// person saved.
    sections: [gio::Menu; 3],
    /// The menu's items as last built: each label and its profile.
    items: RefCell<Vec<(String, String)>>,
    choose: gio::SimpleAction,
    /// The output in use as every page names it.
    device: RefCell<String>,
}

impl KindCard {
    /// The card, whose choices and answers change the device in use of
    /// `state` through `client`.
    pub(super) fn new(client: &Weak<Client>, state: &Rc<RefCell<State>>) -> Rc<Self> {
        let menu = gio::Menu::new();
        let sections = [
            "listen-kind-automatic",
            "listen-kind-types",
            "listen-kind-presets",
        ]
        .map(|key| {
            big_gtk_kit::menu::append_shared_section(&menu, None, key, gio::Menu::new);
            let index = menu.n_items() - 1;
            menu.item_link(index, gio::MENU_LINK_SECTION)
                .and_downcast::<gio::Menu>()
                .expect("a section just appended")
        });
        let icon = gtk::Image::builder()
            .pixel_size(22)
            .valign(gtk::Align::Center)
            .css_classes(["icon-tile", "accent-tile"])
            .accessible_role(gtk::AccessibleRole::Presentation)
            .build();
        let caption = text(&["caption", "dim-label"]);
        caption.set_text(&tr("Optimized for"));
        let title = text(&["title-3"]);
        let detail = text(&["dim-label"]);
        let words = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(2)
            .hexpand(true)
            .valign(gtk::Align::Center)
            .build();
        words.append(&caption);
        words.append(&title);
        words.append(&detail);
        let (back, _) = icon_button("edit-undo-symbolic", &tr("Back to automatic"));
        let change = menu_button(&tr("Change"), &menu);
        let named = gtk::Box::builder().spacing(12).hexpand(true).build();
        named.append(&icon);
        named.append(&words);
        let ways = gtk::Box::builder().spacing(12).build();
        ways.append(&back);
        ways.append(&change);
        // The buttons go under the words that keep less than their width.
        detail.set_width_chars(20);
        let head = adw::WrapBox::builder()
            .child_spacing(12)
            .line_spacing(12)
            .wrap_policy(adw::WrapPolicy::Minimum)
            .build();
        head.append(&named);
        head.append(&ways);
        let (speaker, _) = icon_button("audio-speakers-symbolic", &tr("Speaker"));
        let (headphone, _) = icon_button("audio-headphones-symbolic", &tr("Headphones"));
        let other = menu_button(&tr("Other…"), &menu);
        let answers = gtk::Box::builder().spacing(8).build();
        answers.append(&speaker);
        answers.append(&headphone);
        answers.append(&other);
        let root = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(12)
            .css_classes(["card", "kind-card"])
            .accessible_role(gtk::AccessibleRole::Group)
            .build();
        root.update_property(&[gtk::accessible::Property::Label(&tr("Type of device"))]);
        root.append(&head);
        root.append(&answers);
        let choose = gio::SimpleAction::new_stateful(
            CHOOSE,
            Some(glib::VariantTy::STRING),
            &"".to_variant(),
        );
        let actions = gio::SimpleActionGroup::new();
        actions.add_action(&choose);
        root.insert_action_group("kind", Some(&actions));
        let card = Rc::new(KindCard {
            root,
            icon,
            caption,
            title,
            detail,
            back,
            change,
            answers,
            speaker,
            headphone,
            sections,
            items: RefCell::default(),
            choose,
            device: RefCell::default(),
        });
        card.connect(client, state);
        card
    }

    fn connect(self: &Rc<Self>, client: &Weak<Client>, state: &Rc<RefCell<State>>) {
        let (weak_client, root) = (client.clone(), self.root.downgrade());
        self.choose.connect_activate(move |_, target| {
            let (Some(profile), Some(root)) = (target.and_then(|t| t.str()), root.upgrade()) else {
                return;
            };
            let command = if profile.is_empty() {
                Command::Automatic
            } else {
                Command::Profile(profile.to_owned())
            };
            send(&weak_client, &root, command);
        });
        let weak_client = client.clone();
        self.back.connect_clicked(move |button| {
            send(&weak_client, button, Command::Automatic);
        });
        for (button, kind) in [(&self.speaker, SPEAKER), (&self.headphone, HEADPHONE)] {
            // The card stays shown while Speaker and Headphones hide, so a
            // screen reader hears the outcome from it.
            let (client, state, card) = (client.clone(), Rc::downgrade(state), Rc::downgrade(self));
            button.connect_clicked(move |button| {
                let (Some(state), Some(card)) = (state.upgrade(), card.upgrade()) else {
                    return;
                };
                let key = state.borrow().device_key.clone();
                let device = card.device.borrow().clone();
                answer_kind(
                    &client,
                    key,
                    kind,
                    &device,
                    card.root.upcast_ref(),
                    button.upcast_ref(),
                );
            });
        }
    }

    /// Give the focus to the card's first control: Speaker while the card
    /// asks, Change otherwise.
    pub(super) fn grab_focus(&self) {
        if self.answers.get_visible() {
            self.speaker.grab_focus();
        } else {
            self.change.grab_focus();
        }
    }

    /// Show the type of the device in use of `state`, or the question while
    /// BigSound asks it.
    pub(super) fn sync(&self, state: &State) {
        self.sync_menu(state);
        let asking = state.asks_kind && !state.device_key.is_empty();
        let returns = !asking && state.chosen;
        // An answer, Back to automatic or an output of more channels hides
        // the button that holds the focus: Change takes it, or what follows
        // the card where Change is hidden too.
        let focus = self.root.root().and_then(|root| root.focus());
        let focus_lost = !asking
            && focus.is_some_and(|focus| {
                focus.is_ancestor(&self.answers)
                    || !returns && focus == self.back
                    || state.device_multichannel && focus.is_ancestor(&self.change)
            });
        self.answers.set_visible(asking);
        self.change
            .set_visible(!asking && !state.device_multichannel);
        self.back.set_visible(returns);
        let target = targets::of_profile(&state.profile);
        let original = state.profile == targets::ORIGINAL;
        self.caption
            .set_visible(state.enabled && !asking && !original && target.is_some());
        let (icons, title, detail) = if asking {
            (
                &["dialog-question-symbolic"][..],
                tr("Speaker or headphones?"),
                tr("Not recognized: it plays the original sound until you say"),
            )
        } else if let Some(target) = target {
            // Original sound says what it turns off below; Back to
            // automatic shows whether the person chose it.
            let detail = if original {
                targets::original_detail(state)
            } else if !state.enabled {
                tr("Applies when the enhancements are on")
            } else if state.chosen {
                tr("Chosen by you · {what}")
            } else {
                tr("Chosen by BigSound · {what}")
            };
            let what = target.subtitle(state.device_bluetooth);
            (
                target.icons,
                target.title(),
                detail.replace("{what}", &what),
            )
        } else {
            (
                &[targets::PRESET_ICON][..],
                state.profile.clone(),
                tr("Profile saved by you"),
            )
        };
        naming::show_icon(&self.icon, icons);
        self.title.set_text(&title);
        self.detail.set_text(&detail);
        // Without a device there is no type to show or change.
        self.root.set_visible(!state.device.is_empty());
        set_usable(&self.root, state.enabled);
        if focus_lost {
            let (change, root) = (self.change.downgrade(), self.root.downgrade());
            glib::idle_add_local_once(move || {
                let (Some(change), Some(root)) = (change.upgrade(), root.upgrade()) else {
                    return;
                };
                if change.get_visible() {
                    change.grab_focus();
                    return;
                }
                let mut next = root.next_sibling();
                while let Some(widget) = next {
                    if widget.child_focus(gtk::DirectionType::TabForward) {
                        return;
                    }
                    next = widget.next_sibling();
                }
            });
        }
    }

    /// Name the output in use `device` where its answers and what a screen
    /// reader hears of them name it.
    pub(super) fn name_device(&self, device: &str) {
        if *self.device.borrow() == device {
            return;
        }
        self.device.replace(device.to_owned());
        for (button, name) in [
            (&self.speaker, tr("{device} is a speaker")),
            (&self.headphone, tr("{device} is headphones")),
        ] {
            button.update_property(&[gtk::accessible::Property::Label(
                &name.replace("{device}", device),
            )]);
        }
    }

    /// The menu of types: Automatic, named after what it picks, each type,
    /// and every profile the person saved; the one chosen marked.
    fn sync_menu(&self, state: &State) {
        let automatic = targets::of_profile(&state.auto_profile)
            .map_or_else(|| tr("Automatic"), targets::Target::automatic);
        let automatic = [(automatic, String::new())];
        let types: Vec<(String, String)> = targets::TARGETS
            .iter()
            .map(|target| (target.title(), target.profile.to_owned()))
            .collect();
        let saved: Vec<(String, String)> = state
            .user_profiles
            .iter()
            .map(|name| (name.clone(), name.clone()))
            .collect();
        let items: Vec<(String, String)> = [&automatic[..], &types, &saved].concat();
        if *self.items.borrow() != items {
            for (section, entries) in self.sections.iter().zip([&automatic[..], &types, &saved]) {
                section.remove_all();
                for (label, profile) in entries {
                    section.append_item(&gio::MenuItem::new(
                        Some(label),
                        Some(&gio::Action::print_detailed_name(
                            &format!("kind.{CHOOSE}"),
                            Some(&profile.to_variant()),
                        )),
                    ));
                }
            }
            self.items.replace(items);
        }
        let chosen = if state.chosen {
            state.profile.as_str()
        } else {
            ""
        };
        self.choose.set_state(&chosen.to_variant());
    }
}
