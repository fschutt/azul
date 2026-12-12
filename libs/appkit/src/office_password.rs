//! The question "What is the password of this file?" that the three document apps ask when `azoffice` says a file is protected.
//!
//! `azoffice::open::open` answers a protected file with [`Refusal::Encrypted`] (no password was given) or [`Refusal::WrongPassword`]
//! (one was given and it does not open the file). The app keeps the file's bytes, shows the dialog of [`crate::office_password_ui`],
//! and opens the file again with what was typed. This module is that question as plain state, tested without a window.
//!
//! A password is kept as little as possible: the state holds what is typed until OK, [`PasswordAsk::answer`] hands it over once and
//! the state is gone, and `Debug` never prints it.

use std::{fmt, sync::Arc};

use azoffice::package::Refusal;

use crate::l10n::{self, Arg};

/// The most characters a password has. Word, Excel and PowerPoint take 255 as well, so a longer one cannot be the file's.
pub const MAX_CHARS: usize = 255;

/// The question for the password of one file, as long as the dialog is open.
#[derive(Clone)]
pub struct PasswordAsk {
    name: String,
    bytes: Arc<Vec<u8>>,
    typed: String,
    wrong: bool,
    cut: bool,
}

impl fmt::Debug for PasswordAsk {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PasswordAsk")
            .field("name", &self.name)
            .field("bytes", &self.bytes.len())
            .field("typed_chars", &self.typed.chars().count())
            .field("wrong", &self.wrong)
            .finish()
    }
}

/// What OK hands to the app: the file to open again, and the password to open it with.
pub struct Answer {
    /// The file's name, as the status line says it.
    pub name: String,
    /// The file, as it was read.
    pub bytes: Arc<Vec<u8>>,
    /// What was typed.
    pub password: String,
}

impl fmt::Debug for Answer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Answer").field("name", &self.name).field("bytes", &self.bytes.len()).finish_non_exhaustive()
    }
}

impl PasswordAsk {
    /// The question for a file that has no password given yet.
    #[must_use]
    pub fn new(name: impl Into<String>, bytes: Arc<Vec<u8>>) -> Self {
        Self { name: name.into(), bytes, typed: String::new(), wrong: false, cut: false }
    }

    /// The question that a refusal asks, or `None` when the refusal is no question (the app says its sentence instead). A file that
    /// is protected asks; a file whose password was wrong asks again and says so.
    #[must_use]
    pub fn from_refusal(refusal: &Refusal, name: impl Into<String>, bytes: Arc<Vec<u8>>) -> Option<Self> {
        match refusal {
            Refusal::Encrypted => Some(Self::new(name, bytes)),
            Refusal::WrongPassword => Some(Self { wrong: true, ..Self::new(name, bytes) }),
            _ => None,
        }
    }

    /// The file's name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// What is typed so far (the field is filled with it again when the window is built again).
    #[must_use]
    pub fn typed(&self) -> &str {
        &self.typed
    }

    /// The last password did not open the file.
    #[must_use]
    pub const fn is_wrong(&self) -> bool {
        self.wrong
    }

    /// The field reports new text: it is kept, up to [`MAX_CHARS`] characters.
    pub fn type_text(&mut self, text: &str) {
        self.cut = text.chars().count() > MAX_CHARS;
        self.typed = text.chars().take(MAX_CHARS).collect();
        // what is typed after a wrong password is a new try
        if !self.typed.is_empty() {
            self.wrong = false;
        }
    }

    /// Whether OK has anything to open the file with.
    #[must_use]
    pub fn can_open(&self) -> bool {
        !self.typed.is_empty()
    }

    /// OK: the answer, or the question back when nothing is typed (an empty password was tried before the question was asked).
    ///
    /// # Errors
    ///
    /// The question itself, when no password is typed.
    pub fn answer(self) -> Result<Answer, Self> {
        if self.typed.is_empty() {
            return Err(self);
        }
        Ok(Answer { name: self.name, bytes: self.bytes, password: self.typed })
    }

    /// The sentence that asks, with the file's name.
    #[must_use]
    pub fn prompt(&self) -> String {
        l10n::t_args("kit-office-password-ask", &[("name", Arg::from(self.name.as_str()))])
    }

    /// The note under the field: the last password was wrong, or the typed one was cut. `None` when there is nothing to say.
    #[must_use]
    pub fn note(&self) -> Option<String> {
        if self.cut {
            return Some(l10n::t_args("kit-office-password-too-long", &[("max", Arg::from(MAX_CHARS))]));
        }
        self.wrong.then(|| l10n::t("kit-office-refuse-password"))
    }
}

/// OK on the question in `slot`: the answer, with the question gone. When nothing is typed the question stays and there is no answer.
pub fn take_answer(slot: &mut Option<PasswordAsk>) -> Option<Answer> {
    match slot.take()?.answer() {
        Ok(answer) => Some(answer),
        Err(ask) => {
            *slot = Some(ask);
            None
        }
    }
}

#[cfg(test)]
#[path = "office_password_test.rs"]
mod office_password_test;
