//! "Type of device", first on the page of the output in use: Automatic,
//! named after what it picked, each type BigSound tunes for, and the saved
//! profile that plays, while one does.
use crate::choices::{choices_factory, replace_strings};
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
    row: adw::ComboRow,
    names: gtk::StringList,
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
        let choices = Rc::default();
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
        let mut choices = vec![(automatic, None)];
        choices.extend(
            targets::TARGETS
                .iter()
                .map(|target| (target.title(), Some(target.profile.to_owned()))),
        );
        if state.chosen && targets::of_profile(&state.profile).is_none() {
            choices.push((state.profile.clone(), Some(state.profile.clone())));
        }
        let selected = choices
            .iter()
            .position(|(_, profile)| state.chosen && profile.as_deref() == Some(&state.profile))
            .unwrap_or(0);
        let names: Vec<String> = choices.iter().map(|(name, _)| name.clone()).collect();
        replace_strings(&self.names, &names);
        self.profiles
            .replace(choices.into_iter().map(|(_, profile)| profile).collect());
        let selected = u32::try_from(selected).unwrap_or(0);
        if self.row.selected() != selected {
            self.row.set_selected(selected);
        }
        self.row
            .set_sensitive(state.enabled && !state.device.is_empty());
    }
}
