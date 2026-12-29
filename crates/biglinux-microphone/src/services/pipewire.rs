//! PipeWire graph queries and controls used by the app and CLI.

mod cards;
mod live;
mod module;
mod source_watch;
mod sources;
pub(crate) use source_watch::{Reading, SourceWatch};
pub(crate) use sources::{canceler_recorded, node_links, node_properties};

use big_os_kit::subprocess::BigSubprocessStatus;
use bigsound_core::tool::ToolError;

pub use cards::recover_capture;
pub(crate) use live::{graph_snapshot, live_control};
pub use module::{AGC_UNIT, start_level_daemon};
pub(crate) use sources::set_source_volume;
pub use sources::{Source, snapshot as snapshot_sources};

/// How a program that failed ended, for its error line.
fn ended(status: BigSubprocessStatus) -> ToolError {
    ToolError::Exit {
        status: status.code(),
        said: String::new(),
    }
}

/// The raw `pw-cli ls Node` text, or an empty string when the daemon does not
/// answer. For `diagnostics`, which greps it for node names and treats an
/// unreachable daemon as "the node is not there".
#[must_use]
pub fn graph_nodes_dump() -> String {
    sources::pw_cli_ls_node().unwrap_or_default()
}
