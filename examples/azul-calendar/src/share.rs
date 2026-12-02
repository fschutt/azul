//! Files that leave the app and files that come into it, each behind ONE function:
//!
//! - [`share_out`] hands a file the app wrote into its own folder (an Export's .ics, a Print's PDF:
//!   `<data>/exports/<name>`) to the system's share sheet once its write landed;
//! - [`open_file`] takes an .ics file into the calendar: the Open & Export page's Import and, once
//!   the engine's open-with handler is on master, a file another app sent here ("Open with
//!   AzCalendar", a calendar invitation in a mail) come through it.
//!
//! The engine's share and open-with API (WP-F: `CallbackInfo::can_share`, `share(ShareRequest::file(
//! path))`, `set_open_handler`, `get_open_request`) is not on master yet, so nothing here is simulated:
//! a file is kept where the app wrote it and the notice says where, and the one function each
//! gets its engine call in one small commit when the API is there. The document type to declare for
//! the open-with side is `.ics` (`text/calendar`, UTI `public.calendar-event`), as a viewer: a file
//! is read into the calendars, never written back to where it came from.
//!
//! What is taken in is capped (an open-with copy reads the whole file): [`MAX_IMPORT_BYTES`] of file and
//! [`MAX_IMPORT_EVENTS`] events; the notice says what was left out.

use std::path::{Path, PathBuf};

use azul::prelude::*;
use azul_appkit::l10n::{t_args, Arg};

use crate::CalState;

/// The largest .ics file an import reads, bytes. A year of a busy person's calendar is well under a
/// megabyte; a file past this is something else.
pub(crate) const MAX_IMPORT_BYTES: u64 = 8 * 1024 * 1024;

/// The most events one import keeps; the rest are named in the notice.
pub(crate) const MAX_IMPORT_EVENTS: usize = 5_000;

/// Whether a file of `len` bytes is past what an import reads.
#[must_use]
pub(crate) const fn too_large(len: u64) -> bool {
    len > MAX_IMPORT_BYTES
}

/// Of `count` events in a file: how many an import keeps, and how many it leaves out.
#[must_use]
pub(crate) const fn events_kept(count: usize) -> (usize, usize) {
    if count > MAX_IMPORT_EVENTS {
        (MAX_IMPORT_EVENTS, count - MAX_IMPORT_EVENTS)
    } else {
        (count, 0)
    }
}

/// The size limit in the unit the notice says it in: whole mebibytes.
#[must_use]
pub(crate) const fn max_import_mib() -> u64 {
    MAX_IMPORT_BYTES / (1024 * 1024)
}

/// Hands the file at `path` (already written, in the app's own folder) to the system's share sheet,
/// `title` being what the sheet calls it. Today the file is kept where it is: the notice of the export
/// or the printout says where.
pub(crate) fn share_out(_s: &mut CalState, _info: &mut CallbackInfo, path: &Path, title: &str) {
    eprintln!("[azcalendar] {title}: kept at {} (no system share sheet in this build)", path.display());
}

/// Takes the .ics file at `path` into the calendar: refused with a notice when it is larger than an
/// import reads, else read on a file thread, and `chrome::import` goes on once the text is here.
pub(crate) fn open_file(s: &mut CalState, info: &mut CallbackInfo, app: &RefAny, path: PathBuf) {
    // a file that is not there is said by the read, with its path
    if let Ok(meta) = std::fs::metadata(&path) {
        if too_large(meta.len()) {
            eprintln!("[azcalendar] {}: {} bytes are more than an import reads ({MAX_IMPORT_BYTES})", path.display(), meta.len());
            let file = path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
            crate::chrome::report(
                s,
                true,
                t_args(
                    "azcalendar-import-too-big",
                    &[("file", Arg::from(file)), ("max", Arg::from(max_import_mib().to_string()))],
                ),
            );
            return;
        }
    }
    crate::writes::read_import(s, info, app, path);
}

#[cfg(test)]
#[path = "share_test.rs"]
mod share_test;
