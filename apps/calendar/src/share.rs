//! Files that leave the app and files that come into it, each behind ONE function:
//!
//! - [`share_out`] hands a file the app wrote into its own folder (an Export's .ics, a Print's PDF:
//!   `<data>/exports/<name>`) to the system's share sheet once its write landed: a phone's chooser or
//!   activity view. Where the platform has none (a desktop) the file stays where it was written and
//!   the notice of the export or the printout says where;
//! - [`open_file`] takes an .ics file into the calendar. The Open & Export page's Import and
//!   [`on_open`], the app's open handler, come through it: a file another app sent here ("Open with
//!   AzCalendar", a calendar invitation in a mail, a download) is a working copy the engine made in
//!   the app's own folder, read like any other path.
//!
//! The document type the manifest declares for the open side is `.ics` (`text/calendar`, UTI
//! `public.calendar-event`) as a viewer: a file is read INTO the calendars, never written back to
//! where it came from.
//!
//! What is taken in is capped (an open-with copy reads the whole file): [`MAX_IMPORT_BYTES`] of file,
//! [`MAX_IMPORT_EVENTS`] events and [`MAX_OPEN_FILES`] files of one request; the notice says what was
//! left out.

use std::path::{Path, PathBuf};

use azul::{
    dialog::{OpenedKind, ShareItem, ShareRequest, ShareStatus},
    prelude::*,
};
use azul_appkit::l10n::{t_args, Arg};

use crate::CalState;

/// The largest .ics file an import reads, bytes. A year of a busy person's calendar is well under a
/// megabyte; a file past this is something else.
pub(crate) const MAX_IMPORT_BYTES: u64 = 8 * 1024 * 1024;

/// The most events one import keeps; the rest are named in the notice.
pub(crate) const MAX_IMPORT_EVENTS: usize = 5_000;

/// The most files one request of the system is taken up for (an invitation holds one; a selection of
/// exports a few): the rest are named in a notice and left out.
pub(crate) const MAX_OPEN_FILES: usize = 8;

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

/// The type the receiver of the file at `path` is told: what the app wrote (a calendar file, a PDF);
/// `None` for another extension, which the engine types by itself.
#[must_use]
pub(crate) fn mime_of(path: &Path) -> Option<&'static str> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    match extension.as_str() {
        "ics" | "ical" => Some("text/calendar"),
        "pdf" => Some("application/pdf"),
        _ => None,
    }
}

/// The request that hands the file at `path` to the share sheet, `title` being what the sheet calls it.
#[must_use]
pub(crate) fn request_for(path: &Path, title: &str) -> ShareRequest {
    let mut item = ShareItem::file(&*path.to_string_lossy());
    if let Some(mime) = mime_of(path) {
        item = item.with_mime(mime);
    }
    ShareRequest::create().with_item(item).with_title(title)
}

/// Hands the file at `path` (already written, in the app's own folder) to the system's share sheet,
/// `title` being what the sheet calls it. Where there is no sheet (a desktop) nothing is shown and the
/// file stays where it is; where the sheet could not be shown, or the request was refused, the window
/// says so with the path. `true` when the window's notice changed.
pub(crate) fn share_out(s: &mut CalState, info: &mut CallbackInfo, path: &Path, title: &str) -> bool {
    if !info.can_share() {
        eprintln!("[azcalendar] {title}: kept at {} (this platform has no share sheet)", path.display());
        return false;
    }
    match info.share(request_for(path, title)) {
        ShareStatus::Shown => {
            eprintln!("[azcalendar] {title}: the share sheet is up for {}", path.display());
            false
        }
        ShareStatus::Unsupported(why) | ShareStatus::Failed(why) | ShareStatus::Refused(why) => {
            eprintln!("[azcalendar] {title}: not shared ({}): kept at {}", why.as_str(), path.display());
            s.notice = crate::l10n::say(
                "azcalendar-share-failed",
                &[
                    ("title", Arg::from(title)),
                    ("path", Arg::from(path.display().to_string())),
                    ("why", Arg::from(why.as_str().to_string())),
                ],
            );
            true
        }
    }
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

/// The app's open handler (installed once the window is up): the files the system asks the app to
/// open are queued, at most [`MAX_OPEN_FILES`] of a request, and taken in one after the other
/// ([`next_open`]). A link or a text is not this app's (the manifest declares calendar files only):
/// it is left out and logged.
pub(crate) extern "C" fn on_open(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(request) = info.get_open_request().into_option() else {
        return Update::DoNothing;
    };
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<CalState>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    let (mut files, mut kept) = (0usize, 0usize);
    for item in request.items.as_ref() {
        match item.kind {
            OpenedKind::File => {
                files += 1;
                match item.path.clone().into_option() {
                    Some(path) if kept < MAX_OPEN_FILES => {
                        kept += 1;
                        s.open_queue.push_back(PathBuf::from(path.as_str()));
                    }
                    Some(_) => {}
                    // the engine could not make the working copy (too large, the provider failed): it says why
                    None => {
                        let why = item.error.clone().into_option().map_or_else(String::new, |e| e.as_str().to_string());
                        eprintln!("[azcalendar] {:?} could not be opened: {why}", item.name.as_str());
                        s.notice = crate::l10n::say(
                            "azcalendar-open-failed",
                            &[("name", Arg::from(item.name.as_str().to_string())), ("why", Arg::from(why))],
                        );
                    }
                }
            }
            OpenedKind::Url | OpenedKind::Text => {
                eprintln!("[azcalendar] not opened: this app opens calendar files, not links or text");
            }
        }
    }
    if files > MAX_OPEN_FILES {
        eprintln!("[azcalendar] a request holds {files} files: the first {MAX_OPEN_FILES} are opened");
        s.notice = crate::l10n::say("azcalendar-open-capped", &[("count", Arg::from(files)), ("max", Arg::from(MAX_OPEN_FILES))]);
    }
    next_open(s, &mut info, &app);
    Update::RefreshDom
}

/// Starts the read of the next queued file, when none is being read: the answer
/// (`writes::on_writes_done`) calls this again. A file too large for an import is refused with a
/// notice and the one after it goes on.
pub(crate) fn next_open(s: &mut CalState, info: &mut CallbackInfo, app: &RefAny) {
    while s.import_pending.is_none() {
        let Some(path) = s.open_queue.pop_front() else {
            return;
        };
        s.import_notify = true;
        open_file(s, info, app, path);
        if s.import_pending.is_none() {
            // refused without a read: its reason is in the window now
            s.import_notify = false;
            s.notice = azul_appkit::l10n::Text::plain(s.io_message.clone());
        }
    }
}

#[cfg(test)]
#[path = "share_test.rs"]
mod share_test;
