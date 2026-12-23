//! What a document app does with a file that goes OUT (an export it has just written into its own exports folder) and with a file that comes
//! IN (a file the person picked, or the system handed over), in the few functions the three apps (AzWriter, AzSheets, AzShow) call and nothing else
//! (feature `azul`).
//!
//! [`share_out`] is the one place that decides what happens to an exported file: the file stays where the export wrote it
//! (`<data>/.../exports/<name>`), and where the platform has a share sheet (`CallbackInfo::can_share`: Android's chooser, iOS's activity view) it is
//! offered to it (`CallbackInfo::share` with a `ShareRequest::file(path)`); a desktop has no sheet and keeps the sentence that says where the file is.
//! [`arrived_files`] reads what the system handed to the app (`CallbackInfo::get_open_request`: the working copy of every file, or the reason one
//! did not arrive). [`open_refusal`] is the twin of both for the size: a file bigger than the cap is refused with a sentence that names both sizes
//! (the engine reads the whole file into a working copy, so an app caps what it opens), never read.

use std::path::{Path, PathBuf};

use azul::{
    callbacks::{CallbackInfo, RefAny, ResumeCallbackType, Update},
    dialog::{ExportResult, FileDialog, OpenRequest, OpenedKind, ShareRequest, ShareStatus},
    str::String as AzString,
    vec::U8Vec,
};

use crate::{
    docs,
    l10n::{self, Arg},
};

/// What the person is told of the exported file at `path` once it was offered to the share sheet (`shared`: the sheet's answer, `None` where the
/// platform has no sheet): where the file is, and why it could not be shared when the platform said it could not.
#[must_use]
pub fn share_notice(path: &str, shared: Option<&ShareStatus>) -> String {
    match shared {
        Some(ShareStatus::Failed(why) | ShareStatus::Refused(why)) => {
            l10n::t_args(SHARE_FAILED_KEY, &[("path", Arg::from(path)), ("why", Arg::from(why.as_str()))])
        }
        // shown, a platform without a sheet, or none asked: the file is where the export wrote it
        Some(ShareStatus::Shown | ShareStatus::Unsupported(_)) | None => l10n::t_args(docs::EXPORTED_KEY, &[("path", Arg::from(path))]),
    }
}

/// The export at `path` is offered to the platform's share sheet where it has one (`title` is what the sheet calls the file), and the person is
/// told where the file is (or why it could not be shared).
#[must_use]
pub fn share_out(info: &mut CallbackInfo, path: &str, title: &str) -> String {
    let shared = info.can_share().then(|| info.share(ShareRequest::file(path).with_title(title)));
    share_notice(path, shared.as_ref())
}

/// What the person's "Save a copy" came to.
#[must_use]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CopyAnswer {
    /// The copy was written where the person chose, under this name.
    Saved(String),
    /// The person closed the dialog: no copy, and nothing went wrong.
    Cancelled,
    /// The person did not cancel, and the copy was not written: why.
    Failed(String),
}

impl CopyAnswer {
    /// The sentence for the window; a cancel says nothing.
    #[must_use]
    pub fn sentence(&self) -> Option<String> {
        match self {
            Self::Saved(name) => Some(l10n::t_args(COPY_SAVED_KEY, &[("name", Arg::from(name.as_str()))])),
            Self::Cancelled => None,
            Self::Failed(why) => Some(l10n::t_args(COPY_FAILED_KEY, &[("why", Arg::from(why.as_str()))])),
        }
    }
}

/// Opens the system's "Save as" for a copy of `bytes` named `name` (`mime` is its type): the desktop's dialog, the phone's document picker.
/// The person chooses the place; `on_result` is resumed with `data` and the answer, which [`copy_answer`] reads.
pub fn save_copy(name: &str, mime: &str, bytes: Vec<u8>, data: RefAny, on_result: ResumeCallbackType) {
    let _request = FileDialog::export_bytes(AzString::from(name), AzString::from(mime), U8Vec::from(bytes), data, on_result);
}

/// What [`save_as`] does with the answer: it gets the app's state as the callbacks do.
type Then = Box<dyn FnOnce(&mut RefAny, &mut CallbackInfo, CopyAnswer) -> Update>;

/// A "Save as" that waits for its answer.
struct SaveAs {
    app: RefAny,
    /// Taken by the answer: there is one.
    then: Option<Then>,
}

/// [`save_copy`] for an app without a callback of its own: `then` gets the state `app` and the answer, once, after this callback ended (the
/// state may be borrowed here).
pub fn save_as(
    app: &RefAny,
    name: &str,
    mime: &str,
    bytes: Vec<u8>,
    then: impl FnOnce(&mut RefAny, &mut CallbackInfo, CopyAnswer) -> Update + 'static,
) {
    save_copy(name, mime, bytes, RefAny::new(SaveAs { app: app.clone(), then: Some(Box::new(then)) }), on_save_as);
}

extern "C" fn on_save_as(mut data: RefAny, mut info: CallbackInfo, result: RefAny) -> Update {
    let waiting = data.downcast_mut::<SaveAs>().and_then(|mut save| Some((save.app.clone(), save.then.take()?)));
    let Some((mut app, then)) = waiting else {
        return Update::DoNothing;
    };
    then(&mut app, &mut info, copy_answer(result))
}

/// The answer of a "Save a copy" dialog.
pub fn copy_answer(result: RefAny) -> CopyAnswer {
    ExportResult::downcast(result).into_option().map_or_else(
        || CopyAnswer::Failed(l10n::t(COPY_NO_ANSWER_KEY)),
        |answer| match (answer.saved_as.into_option(), answer.error.into_option()) {
            (Some(name), _) => CopyAnswer::Saved(name.as_str().to_string()),
            (None, Some(why)) => CopyAnswer::Failed(why.as_str().to_string()),
            (None, None) => CopyAnswer::Cancelled,
        },
    )
}

/// The kit's key of the sentence for a copy that was saved.
pub const COPY_SAVED_KEY: &str = "kit-copy-saved";

/// The kit's key of the sentence for a copy that was not saved.
pub const COPY_FAILED_KEY: &str = "kit-copy-failed";

/// The kit's key of the reason when the system's dialog gave no answer that can be read.
pub const COPY_NO_ANSWER_KEY: &str = "kit-copy-no-answer";

/// The kit's key of the sentence for a file that was written but could not be shared.
pub const SHARE_FAILED_KEY: &str = "kit-share-failed";

/// The kit's key of the sentence for a file that did not arrive.
pub const OPEN_FAILED_KEY: &str = "kit-open-failed";

/// One file the system handed to the app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Arrived {
    /// The working copy of the file (`std::fs` opens it) and the name the sender gave it.
    File { name: String, path: PathBuf },
    /// A file that could not be copied (too large, the provider failed): the sentence the person reads.
    Failed { sentence: String },
}

/// The files of an open request, in the order the system gave them (a link or a text is not a file: the app that wants those reads them itself).
#[must_use]
pub fn arrived_files(request: &OpenRequest) -> Vec<Arrived> {
    request
        .items
        .as_ref()
        .iter()
        .filter(|item| matches!(item.kind, OpenedKind::File))
        .map(|item| match item.path.clone().into_option() {
            Some(path) => Arrived::File { name: item.name.as_str().to_string(), path: PathBuf::from(path.as_str()) },
            None => {
                let why = item.error.clone().into_option().map(|why| why.as_str().to_string()).unwrap_or_default();
                Arrived::Failed {
                    sentence: l10n::t_args(OPEN_FAILED_KEY, &[("name", Arg::from(item.name.as_str())), ("why", Arg::from(why.as_str()))]),
                }
            }
        })
        .collect()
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

#[cfg(test)]
#[path = "share_test.rs"]
mod tests;
