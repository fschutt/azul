//! What leaves the app as a file: the ONE place that waits for WP-F's share call.
//!
//! Export writes the iCalendar file into AzTasks' own folder of the data tree (`aztasks/exports/`,
//! through the write queue) and the notice says where it is. On a phone the file is then handed to the
//! system's share sheet: `CallbackInfo::share(ShareRequest::file(path))` and `can_share()` (WP-F,
//! `briefs/wp_f_api_for_apps_2026-12-02.md`) are not on master yet, so [`can_share`] and [`share_out`] are
//! the two functions that change when they land - one small commit, here; the callers are done (the
//! `Share` row of File's `...`, the ribbon's Share button, the share of a landed export in `jobs.rs`).
//! Nothing is simulated in the meantime: no platform has a share sheet to offer yet, so the notice's
//! "Exported 12 to-dos to <path>" is all that happens, and the Share row says why it cannot.

use std::path::Path;

use azul::callbacks::CallbackInfo;

/// Whether the platform has a share sheet to offer (asked of the engine whenever the window has a
/// `CallbackInfo` at hand). WP-F's `CallbackInfo::can_share` answers here once it lands; today no
/// platform does.
#[must_use]
pub fn can_share(_info: &CallbackInfo) -> bool {
    false
}

/// Hands the file at `path` to the platform's share sheet, `title` its name there; `false` where it
/// cannot (the caller keeps the notice that says where the file is). WP-F's
/// `CallbackInfo::share(ShareRequest::file(path).with_title(title))` goes here.
#[must_use]
pub fn share_out(_info: &mut CallbackInfo, _path: &Path, _title: &str) -> bool {
    false
}
