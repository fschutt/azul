//! The system's own dialogs for files and colours: what they are asked, and what they answer.
//!
//! The dialogs run inside this process: `NSOpenPanel` and `NSSavePanel` on a Mac, `IFileDialog` on Windows, the desktop portal
//! over D-Bus on Linux. That code is in the dll (`desktop/extra/file_picker`), which installs it here at the start of the app
//! ([`install`]). A title, a folder or a file name is handed over as a value. It is never part of a script or a command line, so an
//! attachment called `alias (do shell script "...")` is a strange file name and no more than that.
//!
//! A dialog does not hold the window up. [`NativeDialogs::pick`] returns at once with a [`PendingDialog`], the window goes on
//! painting, and the request queue looks once per frame whether the person has answered.

use std::{
    path::{Path, PathBuf},
    sync::{mpsc, OnceLock},
};

use super::{
    file_picker::{OpenPick, PendingPick, PickAnswer, PickRequest, Registration},
    message_box::Message,
};

/// How a dialog ended. The last two are not a cancel: the person did not decide anything, so the app has to say what happened.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub enum DialogAnswer<T> {
    /// The person chose this.
    Chosen(T),
    /// The person closed the dialog.
    Cancelled,
    /// This computer has no such dialog, and why. Example: a Linux desktop without a portal.
    NoDialog(String),
    /// The dialog was there and did not work, and why.
    Failed(String),
}

impl<T> DialogAnswer<T> {
    /// The answer with another value in [`Self::Chosen`].
    pub fn map<U>(self, change: impl FnOnce(T) -> U) -> DialogAnswer<U> {
        match self {
            Self::Chosen(value) => DialogAnswer::Chosen(change(value)),
            Self::Cancelled => DialogAnswer::Cancelled,
            Self::NoDialog(why) => DialogAnswer::NoDialog(why),
            Self::Failed(why) => DialogAnswer::Failed(why),
        }
    }

    /// What was chosen (`None` after a cancel), or the sentence for the person.
    ///
    /// # Errors
    /// There was no dialog, or it failed.
    pub fn into_result(self) -> Result<Option<T>, String> {
        match self {
            Self::Chosen(value) => Ok(Some(value)),
            Self::Cancelled => Ok(None),
            Self::NoDialog(why) | Self::Failed(why) => Err(why),
        }
    }
}

/// A dialog that is open. Asked once per frame.
#[derive(Debug)]
pub struct PendingDialog<T> {
    answer: mpsc::Receiver<DialogAnswer<T>>,
    /// Counted while it is open, so that the app knows that the person is at a dialog of its own and not away.
    _open: OpenPick,
}

/// The other end of a [`PendingDialog`]: the code of the system gives its answer here, from any thread.
#[derive(Debug)]
pub struct DialogReply<T>(mpsc::Sender<DialogAnswer<T>>);

/// A dialog that is about to open, and where its answer goes.
#[must_use]
pub fn pending<T>() -> (DialogReply<T>, PendingDialog<T>) {
    let (sender, answer) = mpsc::channel();
    (
        DialogReply(sender),
        PendingDialog {
            answer,
            _open: OpenPick::new(),
        },
    )
}

impl<T> DialogReply<T> {
    /// Gives the answer. The window may be gone by now; then nobody reads it.
    pub fn give(self, answer: DialogAnswer<T>) {
        drop(self.0.send(answer));
    }
}

impl<T> PendingDialog<T> {
    /// The answer, once it is there.
    pub fn poll(&self) -> Option<DialogAnswer<T>> {
        match self.answer.try_recv() {
            Ok(answer) => Some(answer),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => {
                Some(DialogAnswer::Failed("The dialog ended without an answer.".to_string()))
            }
        }
    }

    /// A dialog that has answered already.
    #[must_use]
    pub fn answered(answer: DialogAnswer<T>) -> Self {
        let (reply, pending) = pending();
        reply.give(answer);
        pending
    }
}

/// What a colour dialog is asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColorRequest {
    pub title: String,
    /// The colour it starts at: red, green, blue.
    pub start: [u8; 3],
}

/// The dialogs of the system. All but `message` return at once.
#[derive(Debug, Clone, Copy)]
pub struct NativeDialogs {
    /// Asks for files, a folder, or a place to save. The answer holds absolute paths.
    pub pick: fn(PickRequest) -> PendingDialog<Vec<String>>,
    /// Asks for a colour: red, green, blue.
    pub color: fn(ColorRequest) -> PendingDialog<[u8; 3]>,
    /// Shows a message and waits for the person. `Chosen` is OK or Yes, `Cancelled` is Cancel or No.
    pub message: fn(Message<'_>) -> DialogAnswer<()>,
    /// Starts the picker that a program registered, and hands it the request.
    pub registered: fn(&Registration, &PickRequest) -> PendingPick,
}

const NOT_INSTALLED: &str = "This program was built without the dialogs of the system.";

impl NativeDialogs {
    /// A program that has none: each answers so.
    pub const NONE: Self = Self {
        pick: |_| PendingDialog::answered(DialogAnswer::NoDialog(NOT_INSTALLED.to_string())),
        color: |_| PendingDialog::answered(DialogAnswer::NoDialog(NOT_INSTALLED.to_string())),
        message: |_| DialogAnswer::NoDialog(NOT_INSTALLED.to_string()),
        registered: |_, _| PendingPick::answered(PickAnswer::Unusable(NOT_INSTALLED.to_string())),
    };
}

static NATIVE_DIALOGS: OnceLock<NativeDialogs> = OnceLock::new();

/// Installs the dialogs of the system, once per process. The first call wins; `false` says that there was one before.
pub fn install(dialogs: NativeDialogs) -> bool {
    NATIVE_DIALOGS.set(dialogs).is_ok()
}

fn installed() -> &'static NativeDialogs {
    NATIVE_DIALOGS.get().unwrap_or(&NativeDialogs::NONE)
}

/// Opens the system's file dialog.
#[must_use]
pub fn pick(request: PickRequest) -> PendingDialog<Vec<String>> {
    (installed().pick)(request)
}

/// Opens the system's colour dialog.
#[must_use]
pub fn color(request: ColorRequest) -> PendingDialog<[u8; 3]> {
    (installed().color)(request)
}

/// Shows a message and waits for the person.
pub fn message(message: Message<'_>) -> DialogAnswer<()> {
    (installed().message)(message)
}

/// Asks the picker of another program.
#[must_use]
pub fn ask_registered(registration: &Registration, request: &PickRequest) -> PendingPick {
    (installed().registered)(registration, request)
}

/// Where a dialog starts: the folder it shows, and the name in its text field.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Start {
    pub folder: Option<PathBuf>,
    pub name: Option<String>,
}

/// Reads the `default_location` of a request. A folder that is there is the folder. Otherwise the last part is the name and the
/// part before it is the folder, if that is there: `/home/me/a.pdf` gives `/home/me` and `a.pdf`, and `a.pdf` gives the name alone.
#[must_use]
pub fn start_of(location: Option<&str>) -> Start {
    let Some(location) = location.filter(|l| !l.is_empty()) else {
        return Start::default();
    };
    let path = Path::new(location);
    if path.is_absolute() && path.is_dir() {
        return Start {
            folder: Some(path.to_path_buf()),
            name: None,
        };
    }
    Start {
        folder: path.parent().filter(|p| p.is_absolute() && p.is_dir()).map(Path::to_path_buf),
        name: path.file_name().map(|n| n.to_string_lossy().into_owned()),
    }
}

/// One line of a type filter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeFilter {
    /// Files with this ending, without the dot: `png`.
    Ending(String),
    /// Files of this MIME type: `image/png`. Only the portal of Linux can use it.
    Mime(String),
}

/// Reads the patterns of a request: `png`, `.png` and `*.png` are the same ending. Empty means every file, which is also what `*`
/// and `*.*` mean, whatever else is in the list.
#[must_use]
pub fn type_filters(patterns: &[String]) -> Vec<TypeFilter> {
    let mut filters = Vec::new();
    for pattern in patterns.iter().map(|p| p.trim()).filter(|p| !p.is_empty()) {
        if pattern.contains('/') {
            filters.push(TypeFilter::Mime(pattern.to_string()));
            continue;
        }
        let ending = pattern.trim_start_matches('*').trim_start_matches('.');
        if ending.is_empty() || ending == "*" {
            return Vec::new();
        }
        filters.push(TypeFilter::Ending(ending.to_string()));
    }
    filters
}

/// The endings of a filter for a system that knows no MIME types. Empty means every file: one MIME type in the list is enough for
/// that, because the dialog would otherwise hide files that the app can read.
#[must_use]
pub fn endings(patterns: &[String]) -> Vec<String> {
    type_filters(patterns)
        .into_iter()
        .map(|filter| match filter {
            TypeFilter::Ending(ending) => Some(ending),
            TypeFilter::Mime(_) => None,
        })
        .collect::<Option<Vec<String>>>()
        .unwrap_or_default()
}

/// The path in a `file://` address, as the portal of Linux gives it: `file:///home/me/a%20b.txt` is `/home/me/a b.txt`.
///
/// # Errors
/// It is no address of a file on this computer, or the name is not UTF-8. The sentence is for the person.
pub fn path_of_file_uri(uri: &str) -> Result<String, String> {
    let not_here = || format!("The dialog gave a place that is no file on this computer: {uri}");
    let rest = uri.strip_prefix("file://").ok_or_else(not_here)?;
    let path = rest.strip_prefix("localhost").unwrap_or(rest);
    if !path.starts_with('/') {
        return Err(not_here());
    }
    let mut bytes = Vec::with_capacity(path.len());
    let mut left = path.as_bytes();
    while let Some((&first, after)) = left.split_first() {
        let escaped = (first == b'%')
            .then(|| after.get(..2))
            .flatten()
            .filter(|two| two.iter().all(u8::is_ascii_hexdigit))
            .and_then(|two| std::str::from_utf8(two).ok())
            .and_then(|two| u8::from_str_radix(two, 16).ok());
        if let Some(byte) = escaped {
            bytes.push(byte);
            left = after.get(2..).unwrap_or_default();
        } else {
            bytes.push(first);
            left = after;
        }
    }
    String::from_utf8(bytes)
        .map_err(|_| "The name of this file has letters that are not UTF-8. Rename the file and try again.".to_string())
}

#[cfg(test)]
#[path = "native_dialog_test.rs"]
mod native_dialog_test;
