//! What a file dialog came back with, for the callback of an app.
//!
//! A closed dialog and a dialog that never came up both have no path. The first is the person's answer and changes nothing; the second gets
//! a sentence, for example on a Linux desktop without a file dialog. [`Picked::or_say`] keeps the two apart in one line:
//!
//! ```ignore
//! let path = match picked::path(result).or_say(|why| tell::<App>(&mut data, |s| s.notice = why)) {
//!     Ok(path) => path,
//!     Err(update) => return update,
//! };
//! ```

use std::path::PathBuf;

use azul::{
    callbacks::{RefAny, Update},
    dialog::{FileOpenMultiResult, FileOpenResult, SaveTargetResult},
    option::OptionString,
};

use crate::l10n::{self, Arg};

/// The answer of a dialog.
#[must_use]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Picked<T> {
    /// The person chose this.
    Chosen(T),
    /// The person closed the dialog.
    Cancelled,
    /// There was no dialog, or it broke off: the sentence for the window.
    Failed(String),
}

impl<T> Picked<T> {
    /// What was chosen, or what the callback returns without it. `say` shows the sentence of a dialog that failed.
    ///
    /// # Errors
    /// The update of the window: that of `say`, and `DoNothing` after a closed dialog.
    pub fn or_say(self, say: impl FnOnce(String) -> Update) -> Result<T, Update> {
        match self {
            Self::Chosen(what) => Ok(what),
            Self::Cancelled => Err(Update::DoNothing),
            Self::Failed(why) => Err(say(why)),
        }
    }

    /// The answer of a dialog that gave `chosen`, or `error`, or neither when it was closed.
    fn read(chosen: Option<T>, error: OptionString) -> Self {
        match (chosen, error.into_option()) {
            (Some(what), _) => Self::Chosen(what),
            (None, Some(why)) => Self::Failed(l10n::t_args("kit-dialog-failed", &[("why", Arg::from(why.as_str()))])),
            (None, None) => Self::Cancelled,
        }
    }

    /// The window of the dialog closed with an answer of another kind.
    fn unread() -> Self {
        Self::Failed(l10n::t(crate::share::COPY_NO_ANSWER_KEY))
    }
}

/// The answer of `FileDialog::open_file` and `open_directory`.
pub fn path(result: RefAny) -> Picked<PathBuf> {
    FileOpenResult::downcast(result).into_option().map_or_else(Picked::unread, |answer| {
        Picked::read(answer.path.into_option().map(|path| PathBuf::from(path.inner.as_str())), answer.error)
    })
}

/// The answer of `FileDialog::open_multiple_files`: at least one path.
pub fn paths(result: RefAny) -> Picked<Vec<PathBuf>> {
    FileOpenMultiResult::downcast(result).into_option().map_or_else(Picked::unread, |answer| {
        let paths: Vec<PathBuf> = answer.paths.as_ref().iter().map(|path| PathBuf::from(path.inner.as_str())).collect();
        Picked::read((!paths.is_empty()).then_some(paths), answer.error)
    })
}

/// The answer of `FileDialog::save_file`, for an app that writes to a path.
pub fn place(result: RefAny) -> Picked<PathBuf> {
    SaveTargetResult::downcast(result).into_option().map_or_else(Picked::unread, |answer| match answer.target.into_option() {
        Some(target) => match target.as_path().into_option() {
            Some(path) => Picked::Chosen(PathBuf::from(path.inner.as_str())),
            // a phone's document picker names a document of another app
            None => Picked::Failed(l10n::t("kit-place-without-path")),
        },
        None => Picked::read(None, answer.error),
    })
}

/// Changes the state `S` of `app` and draws the window again.
pub fn tell<S: 'static>(app: &mut RefAny, change: impl FnOnce(&mut S)) -> Update {
    match app.downcast_mut::<S>() {
        Some(mut state) => {
            change(&mut state);
            Update::RefreshDom
        }
        None => Update::DoNothing,
    }
}
