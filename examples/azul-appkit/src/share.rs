//! What a document app does with a file that goes OUT (an export it has just written into its own exports folder) and with a file that comes
//! IN (a file the person picked, or the system handed over), in two functions the three apps (AzWriter, AzSheets, AzShow) call and nothing else
//! (feature `azul`).
//!
//! [`share_out`] is the one place that decides what happens to an exported file. Today the file stays where the export wrote it
//! (`<data>/.../exports/<name>`) and the person is told where. The system's share sheet - `CallbackInfo::share` with a
//! `ShareRequest::file(path)`, offered only where `can_share()` says the platform has one - takes the place of the sentence in THIS function,
//! behind the cargo feature `share`, once the share API is on master (the brief of 2026-12-02); a desktop has no share sheet and keeps
//! the sentence. [`open_refusal`] is its twin for what comes in: a file bigger than the cap is refused with a sentence that names both sizes
//! (the engine reads the whole file into a working copy, so an app caps what it opens), never read.

use std::path::Path;

use azul::callbacks::CallbackInfo;

use crate::{
    docs,
    l10n::{self, Arg},
};

/// What the person is told of the exported file at `path` (the file as they can find it); `title` is what a share sheet will call it. The
/// notice an app shows until the share sheet exists, and what it shows where the platform has none.
#[must_use]
pub fn share_out(_info: &mut CallbackInfo, path: &str, _title: &str) -> String {
    l10n::t_args(docs::EXPORTED_KEY, &[("path", Arg::from(path))])
}

/// The sentence that refuses a file of `len` bytes when it is more than `cap` bytes ([`docs::MAX_OPEN_BYTES`] is the default cap); `None`
/// when the file may be opened.
#[must_use]
pub fn open_refusal(len: u64, cap: u64) -> Option<String> {
    docs::too_big(len, cap).map(|(size, limit)| {
        l10n::t_args(
            docs::OPEN_TOO_BIG_KEY,
            &[("size", Arg::from(size)), ("cap", Arg::from(limit))],
        )
    })
}

/// [`open_refusal`] for the file at `path`; `None` also when the file's size cannot be read (the read itself says what is wrong with it).
#[must_use]
pub fn open_refusal_at(path: &Path, cap: u64) -> Option<String> {
    let len = std::fs::metadata(path).ok()?.len();
    open_refusal(len, cap)
}
