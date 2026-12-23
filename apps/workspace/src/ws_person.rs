//! The question to the person at this computer before a stored value is put on the screen: Touch ID, Face ID, a fingerprint, or
//! the password of the computer when there is no finger to give.
//!
//! Only the window can open the dialog of the system, and only a worker may wait for a person. So the button starts both
//! ([`crate::ws_actions::Effect::AskPerson`] and the work): the worker waits in [`Asked::confirm`], and the window puts the answer
//! in when the system gives it ([`on_answer`]). A computer that cannot ask says so with its first answer; from then on the page
//! offers "Edit" without the old value, and no value is shown.

use std::{
    sync::{Arc, Condvar, Mutex, PoisonError},
    time::{Duration, Instant},
};

use azul::{
    biometric::{BiometricPrompt, BiometricResult},
    prelude::*,
    str::String as AzString,
};
use azworkspace_core::{
    secret_stores::{CheckError, UserCheck},
    words::Words,
};

use crate::{ws_look, Manager};

/// How long the work waits for the person. The dialog of the system closes by itself before that.
const PATIENCE: Duration = Duration::from_secs(120);

/// The dialog of the system. Every question has a number: an answer is good for the work of its own question only.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Dialog {
    #[default]
    Closed,
    /// Open for this question. Its work may have stopped waiting; until the person answers, no other question is asked.
    Open(u64),
    /// This question was answered, and its work has not taken the answer yet.
    Answered(u64, Result<(), CheckError>),
}

/// Whether the system has a way to ask.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Way {
    /// It was not asked yet.
    #[default]
    NotKnown,
    Yes,
    No,
}

#[derive(Debug, Default)]
struct Slot {
    dialog: Dialog,
    way: Way,
    /// The number of the last question.
    last: u64,
}

/// The dialog of the system.
#[derive(Debug, Default)]
pub(crate) struct SystemCheck {
    slot: Mutex<Slot>,
    said: Condvar,
}

/// One question to the person. The work that shows the value waits for its answer and for no other.
#[derive(Debug)]
pub(crate) struct Asked {
    system: Arc<SystemCheck>,
    number: u64,
}

/// What became of a press on "Show" or "Edit".
#[must_use]
#[derive(Debug)]
pub(crate) enum Begun {
    /// The dialog is to be opened, and the work waits for this question.
    Asked(Asked),
    /// The dialog of an older question is still on the screen.
    StillOpen,
}

/// What the answer of the system means for the value.
fn meaning(result: BiometricResult) -> Result<(), CheckError> {
    match result {
        BiometricResult::Authenticated | BiometricResult::FellBackToPasscode => Ok(()),
        BiometricResult::Unavailable | BiometricResult::NotEnrolled => Err(CheckError::Unavailable),
        BiometricResult::Cancelled => Err(CheckError::Cancelled),
        BiometricResult::Failed | BiometricResult::LockedOut | BiometricResult::Error => Err(CheckError::Denied),
    }
}

impl SystemCheck {
    /// The button was pressed. The system shows one dialog at a time: as long as an older one is unanswered, none is opened, or a yes
    /// to the old question would count for the new one.
    pub(crate) fn begin(system: &Arc<SystemCheck>) -> Begun {
        let mut slot = system.slot.lock().unwrap_or_else(PoisonError::into_inner);
        match slot.dialog {
            Dialog::Open(_) => Begun::StillOpen,
            Dialog::Closed | Dialog::Answered(..) => {
                slot.last += 1;
                slot.dialog = Dialog::Open(slot.last);
                Begun::Asked(Asked { system: system.clone(), number: slot.last })
            }
        }
    }

    /// The system answered. Without a question of this window the answer is nobody's.
    pub(crate) fn answered(&self, result: BiometricResult) {
        let mut slot = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
        let number = match slot.dialog {
            Dialog::Open(number) => number,
            Dialog::Closed | Dialog::Answered(..) => return,
        };
        let answer = meaning(result);
        slot.way = match answer {
            Ok(()) | Err(CheckError::Denied | CheckError::Cancelled) => Way::Yes,
            Err(CheckError::Unavailable) => Way::No,
        };
        slot.dialog = Dialog::Answered(number, answer);
        drop(slot);
        self.said.notify_all();
    }

    /// Waits for the answer to question `number`; one answer is good for one value.
    fn wait(&self, number: u64, patience: Duration) -> Result<(), CheckError> {
        let end = Instant::now() + patience;
        let mut slot = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            let left = end.saturating_duration_since(Instant::now());
            match slot.dialog {
                Dialog::Answered(of, answer) if of == number => {
                    slot.dialog = Dialog::Closed;
                    return answer;
                }
                Dialog::Open(of) if of == number && !left.is_zero() => {}
                Dialog::Open(_) | Dialog::Answered(..) | Dialog::Closed => return Err(CheckError::Cancelled),
            }
            slot = self.said.wait_timeout(slot, left).unwrap_or_else(PoisonError::into_inner).0;
        }
    }

    fn has_a_way(&self) -> bool {
        self.slot.lock().unwrap_or_else(PoisonError::into_inner).way != Way::No
    }
}

/// Whether this computer can ask. A yes comes only through a question of its own ([`Asked`]).
impl UserCheck for SystemCheck {
    fn confirm(&self, _why: &Words) -> Result<(), CheckError> {
        Err(CheckError::Cancelled)
    }

    fn can_ask(&self) -> bool {
        self.has_a_way()
    }
}

impl UserCheck for Asked {
    fn confirm(&self, _why: &Words) -> Result<(), CheckError> {
        self.system.wait(self.number, PATIENCE)
    }

    fn can_ask(&self) -> bool {
        self.system.has_a_way()
    }
}

/// Opens the dialog of the system with `why`.
pub(crate) fn ask(info: &mut CallbackInfo, why: &Words) {
    info.request_biometric_auth(BiometricPrompt {
        reason: AzString::from(ws_look::say(why)),
        cancel_label: AzString::from(""),
        allow_device_credential: true,
    });
}

/// The answer of the system, as an event of the window.
pub(crate) extern "C" fn on_answer(mut data: RefAny, info: CallbackInfo) -> Update {
    let Some(result) = info.get_biometric_result().into_option() else { return Update::DoNothing };
    let system: Option<Arc<SystemCheck>> = data.downcast_ref::<Manager>().and_then(|m| m.ws.services.secrets.system.clone());
    if let Some(system) = system {
        system.answered(result);
    }
    // the worker brings the value, and with it the new page
    Update::DoNothing
}

#[cfg(test)]
#[path = "ws_person_test.rs"]
mod ws_person_test;
