//! Holds a toggle group and stacks its choices while a line of them does not
//! fit, as with large text: a line too short cuts the words that tell one
//! choice from the next.
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib};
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

        fn class_init(class: &mut Self::Class) {
            // The list around a row takes Up and Down for its rows before
            // the window can move the focus with them.
            for (key, way) in [
                (gdk::Key::Up, gtk::DirectionType::Up),
                (gdk::Key::Down, gtk::DirectionType::Down),
            ] {
                class.add_binding(key, gdk::ModifierType::empty(), move |stacking| {
                    let choices = stacking.imp().choices();
                    let stacked = choices.orientation() == gtk::Orientation::Vertical;
                    if stacked && choices.child_focus(way) {
                        glib::Propagation::Stop
                    } else {
                        glib::Propagation::Proceed
                    }
                });
            }
        }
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

        fn system_setting_changed(&self, setting: &gtk::SystemSetting) {
            self.parent_system_setting_changed(setting);
            // Another text size: the next allocation lays the line out again
            // and reads its new width.
            self.line.set(0);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[gtk::test]
    #[ignore = "needs a display: run the test binary under a hidden Wayland session with --ignored"]
    fn choices_follow_the_text_size() {
        adw::init().expect("a display");
        let choices = adw::ToggleGroup::new();
        for label in ["Light", "High quality", "Maximum"] {
            choices.add(adw::Toggle::builder().label(label).build());
        }
        let line = gtk::Box::builder().width_request(400).build();
        line.append(&Stacking::new(&choices));
        let window = gtk::Window::builder()
            .default_width(400)
            .resizable(false)
            .child(&line)
            .build();
        window.present();
        let settings = gtk::Settings::default().expect("a display");
        let usual = settings.gtk_xft_dpi();
        for (scale, laid_out) in [
            (1, gtk::Orientation::Horizontal),
            (3, gtk::Orientation::Vertical),
            (1, gtk::Orientation::Horizontal),
        ] {
            settings.set_gtk_xft_dpi(usual * scale);
            let context = glib::MainContext::default();
            context.block_on(glib::timeout_future(std::time::Duration::from_millis(500)));
            assert_eq!(
                choices.orientation(),
                laid_out,
                "text {scale} times its size"
            );
        }
    }
}
