//! Asking for a file on a desktop: the picker that a program registered ([`super::file_picker`]), or else the system's dialog
//! ([`super::native_dialog`]). Neither holds the window up; the request queue looks for the answer once per frame.

use azul_core::{refany::RefAny, task::RequestId};
use azul_css::{corety::OptionString, AzString, U8Vec};

use super::{
    dialogs::{ExportResult, FileOpenMultiResult, FileOpenResult, FolderPickResult, SaveTarget, SaveTargetKind, SaveTargetResult},
    file_picker::{self, PendingPick, PickAnswer, PickOp, PickRequest},
    native_dialog::{self, DialogAnswer, PendingDialog},
};
use crate::{
    callbacks::ResumeCallback,
    file::{FilePath, FilePathVec, OptionFilePath},
    request,
};

/// The paths that a person chose.
pub(super) type Paths = DialogAnswer<Vec<String>>;

/// Who is asked right now.
enum At {
    Provider(PendingPick),
    System(PendingDialog<Vec<String>>),
}

/// A request for files that waits for the person.
pub(super) struct Asking {
    request: PickRequest,
    at: At,
    /// Opens the system's dialog for a request.
    system: fn(PickRequest) -> PendingDialog<Vec<String>>,
}

impl Asking {
    pub(super) fn new(
        request: PickRequest,
        provider: Option<PendingPick>,
        system: fn(PickRequest) -> PendingDialog<Vec<String>>,
    ) -> Self {
        let at = provider.map_or_else(|| At::System(system(request.clone())), At::Provider);
        Self { request, at, system }
    }

    /// The answer, once it is there. A registered picker without a usable answer hands the same request on to the system's dialog,
    /// and the waiting goes on. A cancel is final.
    pub(super) fn poll(&mut self) -> Option<Paths> {
        if let At::Provider(provider) = &self.at {
            match provider.poll()? {
                PickAnswer::Selected(paths) => return Some(DialogAnswer::Chosen(paths)),
                PickAnswer::Cancelled => return Some(DialogAnswer::Cancelled),
                PickAnswer::Error(why) | PickAnswer::Unusable(why) => {
                    eprintln!("[azul][file-picker] {why}: the system's dialog answers");
                    self.at = At::System((self.system)(self.request.clone()));
                }
            }
        }
        match &self.at {
            At::System(dialog) => dialog.poll(),
            At::Provider(_) => None,
        }
    }
}

/// The system's dialog. In an e2e run the mock store answers for it, because no person is there to close a real one.
pub(super) fn system(ask: PickRequest) -> PendingDialog<Vec<String>> {
    use request::mock::{self, Answer};
    let one = |answer: Answer<Option<AzString>>| match answer {
        Answer::NotArmed => None,
        Answer::Mocked(Some(path)) => Some(DialogAnswer::Chosen(vec![path.as_str().to_string()])),
        Answer::Mocked(None) | Answer::Unmocked => Some(DialogAnswer::Cancelled),
    };
    let mocked = match ask.op {
        PickOp::Open => one(mock::take_file_open("FileDialog::open_file")),
        PickOp::OpenDirectory => one(mock::take_file_open("FileDialog::open_directory")),
        PickOp::Save => one(mock::take_save_file()),
        PickOp::OpenMultiple => match mock::take_file_open_multi() {
            Answer::NotArmed => None,
            Answer::Mocked(paths) if paths.is_empty() => Some(DialogAnswer::Cancelled),
            Answer::Mocked(paths) => {
                Some(DialogAnswer::Chosen(paths.into_iter().map(|p| p.as_str().to_string()).collect()))
            }
            Answer::Unmocked => Some(DialogAnswer::Cancelled),
        },
    };
    mocked.map_or_else(|| native_dialog::pick(ask), PendingDialog::answered)
}

/// Asks for files and resumes `on_result` with what `result` makes of the answer.
pub(super) fn files<T: 'static>(
    ask: PickRequest,
    data: RefAny,
    on_result: ResumeCallback,
    result: fn(Paths) -> T,
) -> RequestId {
    let provider = file_picker::ask_preferred(&ask);
    let mut asking = Asking::new(ask, provider, system);
    if let Some(answer) = asking.poll() {
        return request::complete(data, on_result, result(answer));
    }
    request::defer(data, on_result, Box::new(move || asking.poll().map(result).map(RefAny::new)))
}

fn first(paths: Vec<String>) -> Option<FilePath> {
    paths.into_iter().next().map(|p| FilePath::new(AzString::from(p)))
}

/// The answer for one file, or for a folder as a path.
pub(super) fn opened(answer: Paths) -> FileOpenResult {
    match answer.into_result() {
        Ok(paths) => FileOpenResult::new(paths.and_then(first).into()),
        Err(why) => FileOpenResult::failed(AzString::from(why)),
    }
}

/// The answer for several files.
pub(super) fn opened_many(answer: Paths) -> FileOpenMultiResult {
    match answer.into_result() {
        Ok(paths) => {
            let paths = paths.unwrap_or_default().into_iter().map(|p| FilePath::new(AzString::from(p))).collect();
            FileOpenMultiResult::new(FilePathVec::from_vec(paths))
        }
        Err(why) => FileOpenMultiResult::failed(AzString::from(why)),
    }
}

/// The answer for a folder as a locator. On a desktop the locator is the path.
pub(super) fn folder(answer: Paths) -> FolderPickResult {
    match answer.into_result() {
        Ok(paths) => FolderPickResult::new(paths.and_then(|p| p.into_iter().next()).map(AzString::from).into()),
        Err(why) => FolderPickResult::failed(AzString::from(why)),
    }
}

/// The answer for a place to save.
pub(super) fn target(answer: Paths) -> SaveTargetResult {
    match answer.into_result() {
        Ok(paths) => SaveTargetResult::new(
            paths
                .and_then(first)
                .map(|path| SaveTarget { kind: SaveTargetKind::Path, path: OptionFilePath::Some(path), handle_id: 0 })
                .into(),
        ),
        Err(why) => SaveTargetResult::failed(AzString::from(why)),
    }
}

/// Asks where to save `bytes`, writes them there and resumes with the result. The name may come from a stranger (an attachment): only
/// its last part is suggested, so `../../.profile` suggests `.profile` in the folder that the dialog shows.
///
/// The bytes are written on a thread of their own: a slow network folder does not stop the window.
pub(super) fn export(suggested_name: &str, bytes: U8Vec, data: RefAny, on_result: ResumeCallback) -> RequestId {
    let mut asking = Asking::new(export_request(suggested_name), None, system_only);
    let mut bytes = Some(bytes);
    let mut writing: Option<std::sync::mpsc::Receiver<ExportResult>> = None;
    request::defer(
        data,
        on_result,
        Box::new(move || {
            if let Some(written) = &writing {
                return match written.try_recv() {
                    Ok(result) => Some(RefAny::new(result)),
                    Err(std::sync::mpsc::TryRecvError::Empty) => None,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        Some(RefAny::new(ExportResult::failed(AzString::from("The file could not be written."))))
                    }
                };
            }
            match asking.poll()?.into_result() {
                Ok(Some(paths)) => {
                    let (Some(path), Some(bytes)) = (paths.into_iter().next(), bytes.take()) else {
                        return Some(RefAny::new(ExportResult::new(OptionString::None)));
                    };
                    let (done, written) = std::sync::mpsc::channel();
                    let started = std::thread::Builder::new().name("azul-export".to_string()).spawn(move || {
                        drop(done.send(super::dialogs::written_export(&path, bytes.as_ref())));
                    });
                    if let Err(why) = started {
                        return Some(RefAny::new(ExportResult::failed(AzString::from(why.to_string()))));
                    }
                    writing = Some(written);
                    None
                }
                Ok(None) => Some(RefAny::new(ExportResult::new(OptionString::None))),
                Err(why) => Some(RefAny::new(ExportResult::failed(AzString::from(why)))),
            }
        }),
    )
}

fn system_only(ask: PickRequest) -> PendingDialog<Vec<String>> {
    native_dialog::pick(ask)
}

/// What the dialog of an export is asked.
pub(super) fn export_request(suggested_name: &str) -> PickRequest {
    let name = suggested_name.rsplit(['/', '\\']).next().unwrap_or_default();
    PickRequest {
        op: PickOp::Save,
        title: "Save".to_string(),
        default_location: (!name.is_empty()).then(|| name.to_string()),
        filters: Vec::new(),
    }
}

#[cfg(test)]
#[path = "ask_test.rs"]
mod ask_test;
