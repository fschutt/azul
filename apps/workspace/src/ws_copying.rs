//! What the window says about a copy, said when the clipboard has answered it ([`azul_appkit::copying`]). "Ticket copied" over an
//! old clipboard would send the wrong text to the provider.

use azul::{
    dom::CopyAnswer,
    prelude::*,
};
use azul_appkit::{copying::trouble, l10n::t};
use azworkspace_core::words::Words;

use crate::{ws_actions::Effect, Manager};

/// What a copy was, until the clipboard has answered it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Copied {
    /// The window says something only when the copy went wrong.
    Quietly,
    /// These words are the notice when it is copied.
    Says(Words),
    /// The command of the package manager, on its page of the installer.
    Command,
    /// The command that updates one app, on the page of the apps: the line under the table when it is copied.
    UpdateCommand(String),
}

/// The copy that `effect` makes; `None`: it copies nothing.
pub(crate) fn copy_of(effect: &Effect) -> Option<Copied> {
    match effect {
        // What is handed on is copied where the system has no sheet for it.
        Effect::Copy(_) | Effect::CopySecret(_) | Effect::HandOn(_) => Some(Copied::Quietly),
        Effect::CopySays(_, words) => Some(Copied::Says(words.clone())),
        Effect::Job(_)
        | Effect::Save
        | Effect::ForgetCopied
        | Effect::OpenUrl(_)
        | Effect::PickFolder
        | Effect::PickSdt
        | Effect::PickRepository
        | Effect::PickWorkflow
        | Effect::Browse(_)
        | Effect::SaveAs { .. }
        | Effect::AskPerson(_)
        | Effect::Say(_) => None,
    }
}

impl Manager {
    /// A copy is being made.
    pub(crate) fn copies(&mut self, what: Copied) {
        self.copying.asked(what);
        self.ws.copy_answer = None;
    }

    /// The clipboard has answered the last copy.
    pub(crate) fn copy_answered(&mut self, what: Copied, answer: CopyAnswer) {
        self.ws.copy_answer = Some(answer);
        self.ws.newsite_ui.copy_answered(answer);
        match (what, trouble(answer)) {
            (Copied::Command, _) => self.wizard.copied = Some(answer),
            (Copied::UpdateCommand(says), None) => self.notice = says,
            (Copied::UpdateCommand(_), Some(key)) => self.notice = t(key),
            (Copied::Says(words), None) => self.ws.notice = Some(words),
            (Copied::Quietly, None) => {}
            (Copied::Says(_) | Copied::Quietly, Some(key)) => self.ws.notice = Some(Words::new(key)),
        }
    }
}

/// The callback of the window for the answer of the clipboard.
pub(crate) extern "C" fn on_answer(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(mut guard) = data.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    let m = &mut *guard;
    let Some(heard) = m.copying.heard(&mut info) else {
        return Update::DoNothing;
    };
    m.copy_answered(heard.kept, heard.answer);
    Update::RefreshDom
}

#[cfg(test)]
#[path = "ws_copying_test.rs"]
mod ws_copying_test;
