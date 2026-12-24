//! The volume of one device or program on a card: mute, the scale and its
//! number, which can be typed and says "Mute" while muted. They write to the
//! node they show, or through their owner for a volume that is no node's.
//! A volume the person changes takes the mute off, and an output's plays
//! its click. Home's cards, Listen and Programs hold them.
use crate::audio::Audio;
use crate::mixer;
use crate::processing::set_class;
use bigsound_audio::{AudioCommand, GlobalId, Volume};
use gtk::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

/// What the person changed on the line.
pub enum Change {
    Volume(f64),
    Muted(bool),
}

pub struct VolumeLine {
    pub root: gtk::Box,
    pub mute: gtk::ToggleButton,
    pub scale: gtk::Scale,
    pub percent: gtk::EditableLabel,
    /// The node shown; `None` without one.
    node: Rc<Cell<Option<GlobalId>>>,
    output: bool,
    muted: Cell<bool>,
    /// The device shown tells no volume.
    unknown: Cell<bool>,
    /// Set while the line shows a value, which it then does not write.
    updating: Cell<bool>,
    /// Where a device's volume plays its click, for an output's line.
    clicks: RefCell<Option<Weak<Audio>>>,
    write: Box<dyn Fn(Change)>,
}

impl VolumeLine {
    /// The volume of an output or a program when `output`, else of an
    /// input; its writes go to the node shown, through `audio`.
    pub fn new(output: bool, audio: &Weak<Audio>) -> Rc<Self> {
        let node = Rc::new(Cell::new(None));
        let (audio, shown) = (audio.clone(), node.clone());
        Self::build(output, node, move |change| {
            if let (Some(audio), Some(node)) = (audio.upgrade(), shown.get()) {
                audio.send(match change {
                    Change::Volume(percent) => AudioCommand::SetVolume { node, percent },
                    Change::Muted(muted) => AudioCommand::SetMuted { node, muted },
                });
            }
        })
    }

    /// A volume that is no node's, which `write` writes.
    pub fn writing(output: bool, write: impl Fn(Change) + 'static) -> Rc<Self> {
        Self::build(output, Rc::default(), write)
    }

    fn build(
        output: bool,
        node: Rc<Cell<Option<GlobalId>>>,
        write: impl Fn(Change) + 'static,
    ) -> Rc<Self> {
        let mute = gtk::ToggleButton::builder()
            .valign(gtk::Align::Center)
            .css_classes(["flat", "circular"])
            .build();
        let scale =
            big_gtk_kit::slider::with_range(gtk::Orientation::Horizontal, 0.0, mixer::MAX, 1.0);
        scale.set_hexpand(true);
        scale.set_draw_value(false);
        scale.add_css_class("volume");
        // Where the volume stops amplifying, as each strip's fader marks it.
        scale.add_mark(100.0, gtk::PositionType::Top, None);
        let hint = gtk::Revealer::builder().halign(gtk::Align::End).build();
        let percent = mixer::volume_number(&hint, &scale.adjustment(), &scale);
        let line = gtk::Box::builder().spacing(10).build();
        line.append(&mute);
        line.append(&scale);
        line.append(&percent);
        let root = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .hexpand(true)
            .build();
        root.append(&line);
        root.append(&hint);
        let line = Rc::new(VolumeLine {
            root,
            mute,
            scale,
            percent,
            node,
            output,
            muted: Cell::new(false),
            unknown: Cell::new(false),
            updating: Cell::new(false),
            clicks: RefCell::default(),
            write: Box::new(write),
        });
        line.connect();
        line.mute_icon();
        line.show_number();
        // Named from the start: a line no device reached yet still says
        // what it is.
        line.name(None);
        line
    }

    fn connect(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.scale.connect_value_changed(move |scale| {
            let Some(line) = weak.upgrade() else {
                return;
            };
            line.show_number();
            if line.updating.get() {
                return;
            }
            (line.write)(Change::Volume(scale.value()));
            // Turning a muted volume means to hear it.
            if line.mute.is_active() {
                line.mute.set_active(false);
            }
            line.click(scale.value());
        });
        let weak = Rc::downgrade(self);
        self.mute.connect_toggled(move |mute| {
            let Some(line) = weak.upgrade() else {
                return;
            };
            line.mute_icon();
            line.show_number();
            if !line.updating.get() {
                (line.write)(Change::Muted(mute.is_active()));
            }
        });
        // Enter on a number means to hear it, the one already set too, but
        // not on one refused. Once Enter is told, the text is the volume's
        // again, so what was typed is judged as it changes.
        if let Some(entry) = self.percent.delegate().and_downcast::<gtk::Text>() {
            let taken = Rc::new(Cell::new(false));
            let (percent, typed) = (self.percent.downgrade(), Rc::clone(&taken));
            entry.connect_changed(move |entry| {
                if percent
                    .upgrade()
                    .is_some_and(|percent| percent.is_editing())
                {
                    typed.set(mixer::volume_typed(&entry.text()).is_some());
                }
            });
            let mute = self.mute.downgrade();
            entry.connect_activate(move |_| {
                if let Some(mute) = mute
                    .upgrade()
                    .filter(|mute| taken.get() && mute.is_active())
                {
                    mute.set_active(false);
                }
            });
        }
        // Runs after the typed number has set the scale and written its text.
        let weak = Rc::downgrade(self);
        self.percent.connect_editing_notify(move |percent| {
            if let Some(line) = weak.upgrade().filter(|_| !percent.is_editing()) {
                line.show_number();
            }
        });
    }

    /// Play the click of a device's volume through `audio` each time the
    /// person changes it: the line of an output device, not a program's.
    pub fn click_through(&self, audio: &Weak<Audio>) {
        self.clicks.replace(Some(audio.clone()));
    }

    /// The click of the volume just set to `percent`, through the device
    /// shown; none at 0, where nothing would be heard.
    fn click(&self, percent: f64) {
        let audio = self.clicks.borrow().as_ref().and_then(Weak::upgrade);
        if let (Some(audio), Some(device)) = (audio, self.node.get())
            && percent >= 1.0
            && crate::volume_click::click_now()
        {
            audio.send(AudioCommand::VolumeClick { device });
        }
    }

    /// The number: the scale's percentage, or "Mute" in the warning color
    /// while muted; left alone while the person types it.
    fn show_number(&self) {
        let shown = mixer::percent_text(self.scale.value());
        self.scale
            .update_property(&[gtk::accessible::Property::ValueText(&shown)]);
        if self.percent.is_editing() {
            return;
        }
        let muted = self.mute.is_active();
        set_class(&self.percent, "warning", muted);
        self.percent.set_text(&if self.unknown.get() {
            String::new()
        } else if muted {
            mixer::muted_text()
        } else {
            shown
        });
    }

    fn mute_icon(&self) {
        self.mute
            .set_icon_name(mute_icon_name(self.output, self.mute.is_active()));
    }

    /// The device shown, `None` for none.
    pub fn node(&self) -> Option<GlobalId> {
        self.node.get()
    }

    /// Whether the device shown is muted.
    pub fn muted(&self) -> bool {
        self.muted.get()
    }

    /// Whether what the device shown plays can be heard.
    pub fn heard(&self) -> bool {
        !self.muted() && self.scale.value() >= 0.5
    }

    /// Name the mute and the scale after what they change, `name`, or
    /// plainly while there is nothing to change.
    pub fn name(&self, name: Option<&str>) {
        let labels = match name {
            Some(name) => [
                crate::tr("Mute {name}"),
                crate::tr("Volume of {name}"),
                crate::tr("Volume of {name}, in percent"),
            ]
            .map(|label| label.replace("{name}", name)),
            None => [
                crate::tr("Mute"),
                crate::tr("Volume"),
                crate::tr("Volume, in percent"),
            ],
        };
        let widgets: [&gtk::Widget; 3] = [
            self.mute.upcast_ref(),
            self.scale.upcast_ref(),
            self.percent.upcast_ref(),
        ];
        for (widget, label) in widgets.into_iter().zip(labels) {
            widget.update_property(&[gtk::accessible::Property::Label(&label)]);
        }
    }

    /// Show `volume`, of `node` when it is a node's, unless the person holds
    /// the scale. The line rests at 0, unmuted, with no node, and with one
    /// that tells no volume, which has no number either.
    pub fn show(&self, node: Option<GlobalId>, volume: Option<&Volume>) {
        self.updating.set(true);
        // A number typed for another device is not this one's.
        if self.node.replace(node) != node && self.percent.is_editing() {
            self.percent.stop_editing(false);
        }
        self.updating.set(false);
        self.mute.set_sensitive(volume.is_some());
        self.scale.set_sensitive(volume.is_some());
        self.muted.set(volume.is_some_and(|volume| volume.muted));
        self.unknown.set(node.is_some() && volume.is_none());
        self.updating.set(true);
        if let Some(volume) = volume {
            let percent = volume.percent();
            if !mixer::held(&self.scale) && (self.scale.value() - percent).abs() >= 0.5 {
                self.scale.set_value(percent.round());
            }
            self.mute.set_active(volume.muted);
        } else if !mixer::held(&self.scale) {
            self.scale.set_value(0.0);
            self.mute.set_active(false);
        }
        self.mute_icon();
        self.show_number();
        self.updating.set(false);
    }
}

/// The icon of a mute button: a speaker for an output, a microphone for an
/// input, struck out while `muted`.
pub(crate) fn mute_icon_name(output: bool, muted: bool) -> &'static str {
    match (output, muted) {
        (true, false) => "audio-volume-high-symbolic",
        (true, true) => "audio-volume-muted-symbolic",
        (false, false) => "audio-input-microphone-symbolic",
        (false, true) => "microphone-disabled-symbolic",
    }
}
