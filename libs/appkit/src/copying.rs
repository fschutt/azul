//! "Copied" is said when the copy is on the clipboard (feature `look`, in `azul`).
//!
//! `CallbackInfo::set_clipboard_content` only asks. The copy is made after the callback, and the clipboard can refuse it: a
//! recovery code whose window closes with "Copied" is then nowhere. The answer comes to the window as an event. So an app keeps
//! what it wants to say and says it there:
//!
//! ```rust,ignore
//! // where the person copies (`s.copying: Copying<String>`):
//! info.set_clipboard_content(content_of(&link, false));
//! s.copying.asked(t("azchat-link-copied"));
//! // on the body of every window that copies:
//! body.with_callback(EventFilter::Window(WindowEventFilter::CopyAnswered), app.clone(), on_copy_answer)
//! // in on_copy_answer:
//! if let Some(words) = s.copying.words(&mut info) {
//!     s.notice = words;
//! }
//! ```
//!
//! Only the last copy counts, here and in the engine: a newer one takes the place of one that is not answered yet. A clipboard
//! that is emptied ([`crate::secret_clipboard`]) gets no answer.

use azul::{
    dom::{CopyAnswer, CopyRefusal},
    prelude::*,
};

/// What the app wants to say about its last copy, or to do, until the answer is there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Copying<T> {
    waits: Option<T>,
}

impl<T> Default for Copying<T> {
    fn default() -> Self {
        Self { waits: None }
    }
}

/// The answer to the last copy, and what the app kept for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heard<T> {
    /// What the app kept ([`Copying::asked`]).
    pub kept: T,
    /// What became of the copy.
    pub answer: CopyAnswer,
}

impl<T> Copying<T> {
    /// The app has just asked for a copy. `kept` is for the moment its answer is there: the words to say, or what was copied.
    pub fn asked(&mut self, kept: T) {
        self.waits = Some(kept);
    }

    /// The app copies the same thing again, more of it (a table whose rows below the screen come later): what it kept for the
    /// first copy, to ask with it again.
    pub fn taken_back(&mut self) -> Option<T> {
        self.waits.take()
    }

    /// In the callback of `WindowEventFilter::CopyAnswered`. `None`: the app has nothing to say about this copy (a list that
    /// copied its own rows).
    ///
    /// A secret that this system does not hide from clipboard histories is taken off again sooner.
    pub fn heard(&mut self, info: &mut CallbackInfo) -> Option<Heard<T>> {
        let answer = info.get_copy_answer().into_option()?;
        match answer {
            CopyAnswer::AcceptedUnmarked => crate::secret_clipboard::clear_sooner(info),
            CopyAnswer::Accepted | CopyAnswer::Refused(_) | CopyAnswer::NotKnown => {}
        }
        self.answered(answer)
    }

    /// [`Self::heard`] for an answer that is read already.
    pub fn answered(&mut self, answer: CopyAnswer) -> Option<Heard<T>> {
        self.waits.take().map(|kept| Heard { kept, answer })
    }
}

impl Copying<String> {
    /// The line to show in the callback of `WindowEventFilter::CopyAnswered`: what the app kept when the copy is on the clipboard,
    /// and else what became of it ([`trouble`]).
    pub fn words(&mut self, info: &mut CallbackInfo) -> Option<String> {
        self.heard(info).map(Heard::words)
    }
}

impl Heard<String> {
    /// The line to show.
    #[must_use]
    pub fn words(self) -> String {
        trouble(self.answer).map_or(self.kept, crate::l10n::t)
    }
}

/// The kit's key for an answer that is not a plain "Copied". `None`: the copy is on the clipboard, and what the app says about it
/// is true.
#[must_use]
pub const fn trouble(answer: CopyAnswer) -> Option<&'static str> {
    match answer {
        CopyAnswer::Accepted => None,
        CopyAnswer::AcceptedUnmarked => Some("kit-clip-unmarked"),
        CopyAnswer::Refused(CopyRefusal::System) => Some("kit-clip-refused"),
        CopyAnswer::Refused(CopyRefusal::Content) => Some("kit-clip-cannot"),
        CopyAnswer::NotKnown => Some("kit-clip-not-known"),
    }
}

#[cfg(all(test, feature = "azul"))]
#[path = "copying_test.rs"]
mod copying_test;
