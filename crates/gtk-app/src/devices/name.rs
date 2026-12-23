//! The name the person gives a device, in ⌄. It is kept in a rule of
//! WirePlumber's, so every program shows it, and takes effect when WirePlumber
//! restarts: each change asks first.

use crate::client::Client;
use crate::report::rules::write_and_restart;
use crate::tr;
use bigsound_audio::Node;
use bigsound_core::device_rules::{self, GIVEN_NAME_LIMIT};
use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use std::cell::RefCell;
use std::rc::{Rc, Weak};

pub(super) struct GivenName {
    pub(super) row: adw::EntryRow,
    /// Gives the device its own name back; there while it has a given one.
    restore: gtk::Button,
    client: Weak<Client>,
    node: RefCell<String>,
    /// The device's name as shown last, which a reading compares, so none
    /// takes back what is being typed.
    shown: RefCell<String>,
}

impl GivenName {
    pub(super) fn new(client: &Weak<Client>) -> Rc<Self> {
        let row = adw::EntryRow::builder()
            .title(tr("Name"))
            .show_apply_button(true)
            .max_length(i32::from(GIVEN_NAME_LIMIT))
            .build();
        let restore = gtk::Button::builder()
            .label(tr("Original name"))
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .visible(false)
            .build();
        row.add_suffix(&restore);
        let given = Rc::new(GivenName {
            row,
            restore,
            client: client.clone(),
            node: RefCell::default(),
            shown: RefCell::default(),
        });
        let weak = Rc::downgrade(&given);
        given.row.connect_apply(move |row| {
            if let Some(given) = weak.upgrade() {
                let typed = row.text().trim().to_owned();
                given.change((!typed.is_empty()).then_some(typed));
            }
        });
        let weak = Rc::downgrade(&given);
        given.restore.connect_clicked(move |_| {
            if let Some(given) = weak.upgrade() {
                given.change(None);
            }
        });
        given
    }

    /// Show `node`, which the pages call `name`.
    pub(super) fn show(&self, node: &Node, name: &str) {
        self.row.set_visible(device_rules::offered(&node.name));
        self.restore.set_visible(node.given_name.is_some());
        node.name.clone_into(&mut self.node.borrow_mut());
        if *self.shown.borrow() != name {
            name.clone_into(&mut self.shown.borrow_mut());
            self.write_shown();
        }
    }

    /// The name shown last, back in the row and with nothing to apply.
    fn write_shown(&self) {
        let shown = self.shown.borrow().clone();
        self.row.set_show_apply_button(false);
        self.row.set_text(&shown);
        self.row.set_show_apply_button(true);
    }

    /// Call the device `name`, or by its own name again.
    fn change(self: &Rc<Self>, name: Option<String>) {
        let given = Rc::clone(self);
        glib::spawn_future_local(async move {
            let node = given.node.borrow().clone();
            let body = tr(
                "Every program shows the new name once the sound service restarts. The sound stops for a moment: finish calls and recordings first.",
            );
            let widget = given.row.clone().upcast::<gtk::Widget>();
            let words = (body.as_str(), tr("Change and restart"));
            let changed =
                write_and_restart(&widget, &given.client, (words.0, &words.1), move || {
                    device_rules::give_name(&node, name.as_deref())
                })
                .await;
            if changed.is_none() {
                given.write_shown();
            }
        });
    }
}
