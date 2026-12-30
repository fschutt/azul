//! What AzDrive says about a copy, said when the clipboard has answered it ([`azul_appkit::copying`]). A person who reads that the
//! recovery code is copied closes the sheet, and nobody can read the code again.

use azul::{dom::CopyAnswer, prelude::*};
use azul_appkit::{copying::trouble, l10n::Text};

use crate::{ui_command_bar, DriveState};

/// What was copied last, until the clipboard has answered.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Copied {
    /// Something is said only when it went wrong.
    Quietly,
    /// Files of this computer, for a paste here and in other apps, and what is said when they are copied.
    Files(Text),
    /// What is said when it is copied, as news.
    Info(Text),
    /// What is said when it is copied, as something that was done.
    Success(Text),
    /// What the command bar says when it is copied.
    CommandBar(Text),
    /// The link that the dialog of this number has just made: the dialog says it.
    #[cfg(feature = "encryption")]
    NewLink(u64),
    /// A link, from its Copy button in the dialog of this number.
    #[cfg(feature = "encryption")]
    Link(Option<u64>),
    /// The password of the bridge.
    BridgePassword,
    /// What somebody who helps with a lost code gets: a sealed share or an address.
    #[cfg(feature = "encryption")]
    ForContact(String),
    /// The recovery code of this drive, from its sheet.
    #[cfg(feature = "encryption")]
    RecoveryCode {
        /// The drive of the sheet.
        drive_id: String,
    },
}

/// The clipboard has answered `what`.
pub(crate) fn answered(s: &mut DriveState, what: Copied, answer: CopyAnswer) {
    match what {
        Copied::Quietly => tell(s, answer, |_| {}),
        Copied::Files(said) => {
            if let (CopyAnswer::Refused(_), Some(false)) = (answer, s.clipboard.as_ref().map(|items| items.cut)) {
                // A paste takes other files of the system's clipboard before these. The files that are still there are not the ones
                // the person has just copied.
                s.clipboard = None;
            }
            tell(s, answer, |s| s.info(said));
        }
        Copied::Info(said) => tell(s, answer, |s| s.info(said)),
        Copied::Success(said) => tell(s, answer, |s| s.success(said)),
        Copied::CommandBar(said) => ui_command_bar::say(s, trouble(answer).map_or(said, Text::key)),
        #[cfg(feature = "encryption")]
        Copied::NewLink(dialog) => crate::links::copy_answered(s, Some(dialog), answer),
        #[cfg(feature = "encryption")]
        Copied::Link(dialog) => {
            crate::links::copy_answered(s, dialog, answer);
            tell(s, answer, |s| s.success(Text::key("azdrive-weblink-copied")));
        }
        Copied::BridgePassword => {
            if is_there(answer) {
                crate::ui_bridge::password_is_out(s);
            }
            tell(s, answer, |s| s.success(Text::key("azdrive-bridge-password-copied")));
        }
        #[cfg(feature = "encryption")]
        Copied::ForContact(text) => {
            if is_there(answer) {
                crate::recovery_contacts::handed_on(s, &text);
            }
            tell(s, answer, |s| s.success(Text::key("azdrive-contacts-copied")));
        }
        #[cfg(feature = "encryption")]
        Copied::RecoveryCode { drive_id } => crate::encryption::code_answered(s, &drive_id, answer),
    }
}

/// Whether the clipboard has it.
pub(crate) const fn is_there(answer: CopyAnswer) -> bool {
    match answer {
        CopyAnswer::Accepted | CopyAnswer::AcceptedUnmarked => true,
        CopyAnswer::Refused(_) | CopyAnswer::NotKnown => false,
    }
}

/// Says `copied`, or what became of the copy instead. A copy that is not on the clipboard is an error, which stays until the person
/// closes it.
fn tell(s: &mut DriveState, answer: CopyAnswer, copied: impl FnOnce(&mut DriveState)) {
    let Some(key) = trouble(answer) else { return copied(s) };
    match answer {
        CopyAnswer::Refused(_) => s.error(Text::key(key)),
        CopyAnswer::Accepted | CopyAnswer::AcceptedUnmarked | CopyAnswer::NotKnown => s.warn(Text::key(key)),
    }
}

/// The callback of the window for the answer of the clipboard.
pub(crate) extern "C" fn on_answer(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(mut guard) = data.downcast_mut::<DriveState>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    let Some(heard) = s.copying.heard(&mut info) else {
        return Update::DoNothing;
    };
    answered(s, heard.kept, heard.answer);
    Update::RefreshDom
}

#[cfg(test)]
#[path = "copying_test.rs"]
mod copying_test;
