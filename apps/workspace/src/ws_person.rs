//! The question to the person at this computer before a stored value is put on the screen: Touch ID, Face ID, a fingerprint, or
//! the password of the computer when there is no finger to give.
//!
//! Only the window can open the dialog of the system, and only a worker may wait for a person. So the button starts both
//! ([`crate::ws_actions::Effect::AskPerson`] and the work): the worker waits in [`SystemCheck::confirm`], and the window puts the answer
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

/// The question the window has open, or had last.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Question {
    /// None, or its answer was used.
    #[default]
    None,
    /// The dialog is open, and work waits for it.
    Open,
    Answered(Result<(), CheckError>),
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
    question: Question,
    way: Way,
}

/// The dialog of the system.
#[derive(Debug, Default)]
pub(crate) struct SystemCheck {
    slot: Mutex<Slot>,
    said: Condvar,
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
    /// The button was pressed: an answer to an older question no longer counts.
    pub(crate) fn begin(&self) {
        self.slot.lock().unwrap_or_else(PoisonError::into_inner).question = Question::Open;
    }

    /// The system answered. Without a question of this window the answer is nobody's.
    pub(crate) fn answered(&self, result: BiometricResult) {
        let mut slot = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
        if slot.question != Question::Open {
            return;
        }
        let answer = meaning(result);
        slot.way = match answer {
            Ok(()) | Err(CheckError::Denied | CheckError::Cancelled) => Way::Yes,
            Err(CheckError::Unavailable) => Way::No,
        };
        slot.question = Question::Answered(answer);
        drop(slot);
        self.said.notify_all();
    }

    /// Waits for the answer to the question of [`SystemCheck::begin`]; one answer is good for one value.
    fn wait(&self, patience: Duration) -> Result<(), CheckError> {
        let end = Instant::now() + patience;
        let mut slot = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            let left = end.saturating_duration_since(Instant::now());
            match slot.question {
                Question::Answered(answer) => {
                    slot.question = Question::None;
                    return answer;
                }
                Question::Open if !left.is_zero() => {}
                Question::Open | Question::None => {
                    slot.question = Question::None;
                    return Err(CheckError::Cancelled);
                }
            }
            slot = self.said.wait_timeout(slot, left).unwrap_or_else(PoisonError::into_inner).0;
        }
    }
}

impl UserCheck for SystemCheck {
    fn confirm(&self, _why: &Words) -> Result<(), CheckError> {
        self.wait(PATIENCE)
    }

    fn can_ask(&self) -> bool {
        self.slot.lock().unwrap_or_else(PoisonError::into_inner).way != Way::No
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
