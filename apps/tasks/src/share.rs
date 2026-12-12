//! What leaves the app as a file: the ONE place that asks the system's share sheet (`azul_appkit::handover`).
//!
//! Export writes the iCalendar file into AzTasks' own folder of the data tree (`aztasks/exports/`,
//! through the write queue) and the notice says where it is. Where the platform has a share sheet - a phone -
//! the file is then handed to it once it landed (`jobs.rs`: [`share_out`]), so that the person can save it to
//! Files, mail it or send it on; a desktop has none and keeps the notice. The callers do not ask what the
//! platform has: [`can_share`] is asked where an export starts, and the answer of the sheet - shown, not on
//! this platform, or why it could not be shown - is the [`Handed`] [`share_out`] returns.

use std::path::Path;

use azul::callbacks::CallbackInfo;
use azul_appkit::handover::{self, Handed};

/// Whether the platform has a share sheet to offer (asked of the engine whenever the window has a
/// `CallbackInfo` at hand).
#[must_use]
pub fn can_share(info: &CallbackInfo) -> bool {
    handover::can_share(info)
}

/// Hands the file at `path` to the platform's share sheet, `title` its title there; what became of it.
#[must_use]
pub fn share_out(info: &mut CallbackInfo, path: &Path, title: &str) -> Handed {
    handover::hand_file(info, path, title)
}
