//! "Adjust to my hearing", in the settings of the output in use, on Listen
//! and in Sound outputs' ⌄: the row that opens its page, saying whether an
//! adjustment plays.
use crate::tr;
use bigsound_core::state::State;
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

pub(super) struct HearingTest {
    pub(super) row: adw::ActionRow,
}

impl HearingTest {
    pub(super) fn new() -> Self {
        let row = crate::layout::leading_row(&tr("Adjust to my hearing"), "");
        row.set_action_name(Some("app.hearing-view"));
        HearingTest { row }
    }

    /// Show the row while the output it belongs to is in use and can hold
    /// headphones, with what `state` says of its adjustment.
    pub(super) fn show(&self, shown: bool, state: &State) {
        self.row.set_visible(shown);
        self.row.set_subtitle(&match &state.hearing {
            _ if !state.takes_corrections() => {
                tr("Original sound plays no correction; choose another optimization to use one")
            }
            _ if !state.enabled => tr("Turn on the enhancements on Listen to hear these settings."),
            None => tr("A 4-minute test · changes only the sound of these headphones"),
            Some(hearing) if hearing.off => tr("Off · your test is kept"),
            Some(_) => tr("On · only on these headphones"),
        });
    }
}
