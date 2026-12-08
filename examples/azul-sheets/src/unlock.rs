//! A protected workbook asks for its password.
//!
//! `azoffice::open::open` refuses a protected file with [`Refusal::Encrypted`] (no password given) or [`Refusal::WrongPassword`]. The job
//! of the file ends with [`crate::JobDone::Asks`] and the file's bytes; the window shows the dialog of `azul_appkit::office_password_ui`;
//! OK starts the job again from the same bytes with what was typed ([`crate::Job::ImportProtected`]); a wrong password asks again.

use std::{path::PathBuf, sync::Arc};

use azoffice::package::Refusal;
use azul::callbacks::{CallbackInfo, RefAny, Update};
use azul_appkit::{
    l10n::{t, t_args, Arg},
    office_password::{Answer, PasswordAsk},
    office_password_ui::PasswordHost,
};

use crate::{spawn_job, AppState, Job};

/// The file the question is about: where it is, and whether the person opened it in place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unlock {
    pub path: PathBuf,
    pub in_place: bool,
}

/// Whether the refusal is a question for the person: a protected file asks for its password, a wrong password asks again.
#[must_use]
pub const fn asks_for_a_password(refusal: &Refusal) -> bool {
    matches!(refusal, Refusal::Encrypted | Refusal::WrongPassword)
}

/// Puts the question for the password of the file at `path` on the screen. One question is open at a time: when another file asks while
/// the dialog is open, the file is not opened and the status line says to answer the first question and open it again.
pub fn ask_for_password(s: &mut AppState, refusal: &Refusal, path: PathBuf, in_place: bool, bytes: Arc<Vec<u8>>) {
    let name = path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
    if s.password_ask.is_some() {
        s.message = t_args("kit-office-password-busy", &[("name", Arg::from(name))]);
        return;
    }
    s.password_ask = PasswordAsk::from_refusal(refusal, name, bytes);
    s.unlock = s.password_ask.is_some().then_some(Unlock { path, in_place });
}

impl PasswordHost for AppState {
    fn password_ask(&mut self) -> &mut Option<PasswordAsk> {
        &mut self.password_ask
    }

    /// OK: the file is read as it was and checked again with the password, as a job of the board.
    fn open_with(&mut self, info: &mut CallbackInfo, app: &RefAny, answer: Answer) -> Update {
        let Some(Unlock { path, in_place }) = self.unlock.take() else {
            return Update::DoNothing;
        };
        self.message = t_args("azsheets-opening-path", &[("path", Arg::from(path.display().to_string()))]);
        self.opening = true;
        spawn_job(info, app, &self.board, Job::ImportProtected { path, in_place, bytes: answer.bytes, password: answer.password });
        Update::RefreshDom
    }

    fn cancelled(&mut self, _name: &str) -> Update {
        self.unlock = None;
        self.message = t(azul_appkit::job::Stop::Cancelled.key());
        Update::RefreshDom
    }
}

#[cfg(test)]
#[path = "unlock_test.rs"]
mod unlock_test;
