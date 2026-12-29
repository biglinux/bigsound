//! Holds a toggle group and stacks its choices while a line of them does not
//! fit, as with large text: a line too short cuts the words that tell one
//! choice from the next.
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use libadwaita as adw;
use std::cell::{Cell, OnceCell};

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Stacking {
        pub(super) choices: OnceCell<adw::ToggleGroup>,
        /// The width the choices take in one line, last read while in one.
        line: Cell<i32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Stacking {
        const NAME: &'static str = "BigSoundStacking";
        type Type = super::Stacking;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Stacking {
        fn dispose(&self) {
            if let Some(choices) = self.choices.get() {
                choices.unparent();
            }
        }
    }

    impl Stacking {
        fn choices(&self) -> &adw::ToggleGroup {
            self.choices.get().expect("set by new")
        }
    }

    impl WidgetImpl for Stacking {
        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            self.choices().measure(orientation, for_size)
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            let choices = self.choices();
            choices.allocate(width, height, baseline, None);
            if choices.orientation() == gtk::Orientation::Horizontal {
                self.line
                    .set(choices.measure(gtk::Orientation::Horizontal, -1).1);
            }
            let wanted = if width < self.line.get() {
                gtk::Orientation::Vertical
            } else {
                gtk::Orientation::Horizontal
            };
            if choices.orientation() != wanted {
                // GTK drops a new size asked for while it hands sizes out.
                let choices = choices.downgrade();
                glib::idle_add_local_once(move || {
                    if let Some(choices) = choices.upgrade() {
                        choices.set_orientation(wanted);
                    }
                });
            }
        }
    }
}

glib::wrapper! {
    pub struct Stacking(ObjectSubclass<imp::Stacking>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Stacking {
    /// `choices` at the start of the room the line leaves them.
    pub fn new(choices: &adw::ToggleGroup) -> Self {
        let stacking: Self = glib::Object::builder().property("hexpand", true).build();
        choices.set_halign(gtk::Align::Start);
        choices.set_parent(&stacking);
        stacking
            .imp()
            .choices
            .set(choices.clone())
            .expect("a new widget holds none");
        stacking
    }
}
