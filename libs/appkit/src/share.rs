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
    task::{Thread, ThreadId, ThreadReceiveMsg, ThreadReceiver, ThreadSender, ThreadWriteBackMsg},
    vec::U8Vec,
};
use azul_storage::{
    file_name::FileName,
    quarantine::{self, MarkOnReceived},
};

use crate::{
    docs,
    l10n::{self, Arg},
    picked::{self, Picked},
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

impl From<ExportResult> for CopyAnswer {
    fn from(answer: ExportResult) -> Self {
        match (answer.saved_as.into_option(), answer.error.into_option()) {
            (Some(name), _) => Self::Saved(name.as_str().to_string()),
            (None, Some(why)) => Self::Failed(why.as_str().to_string()),
            (None, None) => Self::Cancelled,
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

/// What came of saving a file that somebody sent.
#[must_use]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReceivedAnswer {
    /// The end of the dialog and of the write.
    Copy(CopyAnswer),
    /// The file is saved under this name, and the disk did not take the system's mark for a file from elsewhere: a USB stick with FAT
    /// on Windows. The system will run it without a question.
    SavedWithoutMark(String),
}

impl ReceivedAnswer {
    /// The sentence for the window; a cancel says nothing.
    #[must_use]
    pub fn sentence(&self) -> Option<String> {
        match self {
            Self::Copy(answer) => answer.sentence(),
            Self::SavedWithoutMark(name) => Some(l10n::t_args(RECEIVED_NO_MARK_KEY, &[("name", Arg::from(name.as_str()))])),
        }
    }
}

/// What [`save_received`] does with the answer.
type ThenReceived = Box<dyn FnOnce(&mut RefAny, &mut CallbackInfo, ReceivedAnswer) -> Update>;

/// A file that somebody sent, on its way to the place that the person chooses.
struct Received {
    app: RefAny,
    /// Taken by the answer: there is one.
    then: Option<ThenReceived>,
    /// The program that the mark names.
    program: &'static str,
    /// Taken by the write.
    bytes: Vec<u8>,
}

/// [`save_as`] for what somebody sent, such as the attachment of a mail. The file gets the system's mark for a file from elsewhere
/// ([`quarantine::save_received`]): macOS and Windows ask the person before `invoice.pdf.exe` runs. `program` is the name in the
/// question, for example `AzMail`.
pub fn save_received(
    app: &RefAny,
    program: &'static str,
    name: &FileName,
    mime: &str,
    bytes: Vec<u8>,
    then: impl FnOnce(&mut RefAny, &mut CallbackInfo, ReceivedAnswer) -> Update + 'static,
) {
    if cfg!(any(target_os = "android", target_os = "ios")) {
        // the file goes to another app there, and the system has no such mark
        return save_as(app, name.as_str(), mime, bytes, |app, info, answer| then(app, info, ReceivedAnswer::Copy(answer)));
    }
    let received = RefAny::new(Received { app: app.clone(), then: Some(Box::new(then)), program, bytes });
    let _request = FileDialog::save_file(l10n::label("kit-close-save"), AzString::from(name.as_str()), received, on_place);
}

/// The write of a received file, for its thread.
struct Writing {
    place: PathBuf,
    program: &'static str,
    bytes: Vec<u8>,
}

/// The person chose a place, or none.
extern "C" fn on_place(mut data: RefAny, mut info: CallbackInfo, result: RefAny) -> Update {
    let place = match picked::place(result) {
        Picked::Chosen(place) => place,
        Picked::Cancelled => return answer_received(&mut data, &mut info, ReceivedAnswer::Copy(CopyAnswer::Cancelled)),
        Picked::Failed(why) => return answer_received(&mut data, &mut info, ReceivedAnswer::Copy(CopyAnswer::Failed(why))),
    };
    let writing = data
        .downcast_mut::<Received>()
        .map(|mut received| Writing { place, program: received.program, bytes: std::mem::take(&mut received.bytes) });
    if let Some(writing) = writing {
        // a slow network folder does not stop the window
        info.add_thread(ThreadId::unique(), Thread::create(RefAny::new(Some(writing)), data, write_received));
    }
    Update::DoNothing
}

extern "C" fn write_received(mut init: RefAny, mut sender: ThreadSender, _receiver: ThreadReceiver) {
    let Some(writing) = init.downcast_mut::<Option<Writing>>().and_then(|mut writing| writing.take()) else {
        return;
    };
    let answer = write_marked(&writing);
    let _sent = sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg::create(on_received_written, RefAny::new(answer))));
}

fn write_marked(writing: &Writing) -> ReceivedAnswer {
    let name = || writing.place.file_name().unwrap_or_default().to_string_lossy().into_owned();
    match quarantine::save_received(&writing.place, &writing.bytes, writing.program) {
        Ok(MarkOnReceived::Set | MarkOnReceived::SystemHasNone) => ReceivedAnswer::Copy(CopyAnswer::Saved(name())),
        Ok(MarkOnReceived::NotSet(_)) => ReceivedAnswer::SavedWithoutMark(name()),
        Err(why) => ReceivedAnswer::Copy(CopyAnswer::Failed(why.to_string())),
    }
}

extern "C" fn on_received_written(mut data: RefAny, mut answer: RefAny, mut info: CallbackInfo) -> Update {
    let Some(answer) = answer.downcast_ref::<ReceivedAnswer>().map(|answer| answer.clone()) else {
        return Update::DoNothing;
    };
    answer_received(&mut data, &mut info, answer)
}

/// Tells the app what came of a received file.
fn answer_received(data: &mut RefAny, info: &mut CallbackInfo, answer: ReceivedAnswer) -> Update {
    let waiting = data.downcast_mut::<Received>().and_then(|mut received| Some((received.app.clone(), received.then.take()?)));
    let Some((mut app, then)) = waiting else {
        return Update::DoNothing;
    };
    then(&mut app, info, answer)
}

/// The answer of a "Save a copy" dialog, as the library handed it to the callback. With a linked libazul only the library can put one
/// into a `RefAny`: an `ExportResult` that an app wraps itself has another type there. A test uses `CopyAnswer::from`.
pub fn copy_answer(result: RefAny) -> CopyAnswer {
    ExportResult::downcast(result)
        .into_option()
        .map_or_else(|| CopyAnswer::Failed(l10n::t(COPY_NO_ANSWER_KEY)), CopyAnswer::from)
}

/// The kit's key of the sentence for a copy that was saved.
pub const COPY_SAVED_KEY: &str = "kit-copy-saved";

/// The kit's key of the sentence for a copy that was not saved.
pub const COPY_FAILED_KEY: &str = "kit-copy-failed";

/// The kit's key of the sentence for a received file on a disk that keeps no marks.
pub const RECEIVED_NO_MARK_KEY: &str = "kit-received-no-mark";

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
