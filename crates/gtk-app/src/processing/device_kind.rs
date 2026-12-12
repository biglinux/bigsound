//! "Type of device", first on the page of the output in use and under
//! Listen's first card: Automatic,
//! named after what it picked, each type BigSound tunes for with what it
//! does in the list, and the saved profile that plays, while one does.
use crate::choices::{Choice, choices_factory, replace_strings};
use crate::client::{Client, Command, send};
use crate::targets;
use crate::tr;
use bigsound_core::state::State;
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

pub struct DeviceKind {
    pub group: adw::PreferencesGroup,
    pub(crate) row: adw::ComboRow,
    names: gtk::StringList,
    /// What the list says under each name.
    choices: Rc<RefCell<Vec<Choice>>>,
    /// The profile of each choice; `None` for Automatic.
    profiles: RefCell<Vec<Option<String>>>,
    updating: Rc<Cell<bool>>,
    client: Weak<Client>,
}

impl DeviceKind {
    pub fn new(client: &Weak<Client>, updating: &Rc<Cell<bool>>) -> Rc<Self> {
        let names = gtk::StringList::new(&[]);
        // Every type can be chosen; the factory names each item for a
        // screen reader, as every choice row's does (clippy.toml).
        let choices: Rc<RefCell<Vec<Choice>>> = Rc::default();
        let row = adw::ComboRow::builder()
            .title(tr("Type of device"))
            .subtitle(tr("Chosen by itself; change it if it is wrong"))
            .model(&names)
            .factory(&choices_factory(&choices))
            .list_factory(&choices_factory(&choices))
            .build();
        let group = adw::PreferencesGroup::new();
        group.add(&row);
        let kind = Rc::new(DeviceKind {
            group,
            row,
            names,
            choices,
            profiles: RefCell::default(),
            updating: updating.clone(),
            client: client.clone(),
        });
        let weak = Rc::downgrade(&kind);
        kind.row.connect_selected_notify(move |row| {
            let Some(kind) = weak.upgrade().filter(|kind| !kind.updating.get()) else {
                return;
            };
            let chosen = kind.profiles.borrow().get(row.selected() as usize).cloned();
            let command = match chosen {
                Some(Some(profile)) => Command::Profile(profile),
                Some(None) => Command::Automatic,
                None => return,
            };
            send(&kind.client, row, command);
        });
        kind
    }

    /// Show `state`; called with the shared `updating` flag set.
    pub fn sync(&self, state: &State) {
        let automatic = targets::of_profile(&state.auto_profile)
            .map_or_else(|| tr("Automatic"), targets::Target::automatic);
        let mut choices = vec![(automatic, String::new(), None)];
        choices.extend(targets::TARGETS.iter().map(|target| {
            (
                target.title(),
                target.subtitle(state.device_bluetooth),
                Some(target.profile.to_owned()),
            )
        }));
        if state.chosen && targets::of_profile(&state.profile).is_none() {
            choices.push((
                state.profile.clone(),
                tr("Profile saved by you"),
                Some(state.profile.clone()),
            ));
        }
        let selected = choices
            .iter()
            .position(|(_, _, profile)| state.chosen && profile.as_deref() == Some(&state.profile))
            .unwrap_or(0);
        let details: Vec<Choice> = choices
            .iter()
            .map(|(_, detail, _)| Choice {
                available: true,
                detail: detail.clone(),
            })
            .collect();
        let names: Vec<String> = choices.iter().map(|(name, _, _)| name.clone()).collect();
        // New words under the same names bind the list again too.
        if *self.choices.borrow() != details {
            self.choices.replace(details);
            self.names.splice(0, self.names.n_items(), &[]);
        }
        replace_strings(&self.names, &names);
        self.profiles
            .replace(choices.into_iter().map(|(_, _, profile)| profile).collect());
        let selected = u32::try_from(selected).unwrap_or(0);
        if self.row.selected() != selected {
            self.row.set_selected(selected);
        }
        self.row
            .set_sensitive(state.enabled && !state.device.is_empty());
        // Original sound turns off what Listen offers besides: it says so here,
        // where it is chosen.
        let subtitle = if state.profile == targets::ORIGINAL {
            tr("No enhancements: night mode, equalizer and adjustments are off")
        } else {
            tr("Chosen by itself; change it if it is wrong")
        };
        if self.row.subtitle().as_deref() != Some(subtitle.as_str()) {
            self.row.set_subtitle(&subtitle);
        }
    }
}
