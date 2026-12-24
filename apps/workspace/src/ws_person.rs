//! The question to the person at this computer before somebody signs in, and before a stored value is put on the screen: Touch ID,
//! Face ID, a fingerprint, or the password of the computer when there is no finger to give.
//!
//! The key of an account may lie in the keyring so that the system hands it to this program in silence ([`Guard::Nobody`]). Then the
//! program asks, each time, before it signs in with the key ([`Question::InDialog`]).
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
use azul_storage::keyring::KeyringError;
use azworkspace_core::{
    secret_stores::{CheckError, UserCheck},
    words::Words,
};

use crate::{ws_login::Refusal, ws_look, Manager};

/// How long the work waits for the person. The dialog of the system closes by itself before that.
pub(crate) const PATIENCE: Duration = Duration::from_secs(120);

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

/// Who asks the person before the key of an account is handed out, as a read that asks nobody finds it.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Guard {
    /// The system asks when the key is read.
    System,
    /// Nobody: the system hands the key to this program in silence.
    Nobody,
    /// The keyring said something else, and nobody knows whether a second read would ask.
    NotKnown(KeyringError),
}

impl Guard {
    /// What the refusal of a read that asks nobody says.
    pub(crate) fn of(error: KeyringError) -> Guard {
        match error {
            KeyringError::NotAsked => Guard::System,
            error @ (KeyringError::Denied | KeyringError::Deferred | KeyringError::Closed | KeyringError::WrongPassword | KeyringError::LockedOut | KeyringError::Unavailable | KeyringError::Failed(_)) => {
                Guard::NotKnown(error)
            }
        }
    }

    /// The line of the log.
    pub(crate) fn code(&self) -> String {
        match self {
            Guard::System => String::from("the system has to ask before it hands out the key"),
            Guard::Nobody => String::from("the system hands out the key without a question: AzWorkspace asks"),
            Guard::NotKnown(error) => format!("the key was not read in silence, AzWorkspace asks: {error}"),
        }
    }
}

/// Which question is on the screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum How {
    /// The one of the keyring, when the key is read.
    #[default]
    OnRead,
    /// The one this program opens ([`ask`]).
    InDialog,
}

/// How the person is asked before the key of an account is used.
#[derive(Clone, Debug)]
pub(crate) enum Question {
    /// Not yet: this work finds out who has to ask, and nobody signs in with it.
    NotYet,
    /// The system asks when the key is read, and the page says so.
    OnRead,
    /// The dialog is open, and the work waits for its answer.
    InDialog(Arc<Asked>),
    /// A sample run has nobody to ask.
    NotNeeded,
}

/// What the person said to a question about the key.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Said {
    /// It is he, or the read of the key asks him.
    Yes,
    /// This computer has no way to ask: no password, no finger, no program that asks.
    CannotAsk,
    No(Refusal),
}

impl Question {
    /// Waits for the person. Blocking: a worker calls it.
    pub(crate) fn wait(&self) -> Said {
        match self {
            Question::NotYet | Question::OnRead | Question::NotNeeded => Said::Yes,
            Question::InDialog(asked) => match asked.system.wait(asked.number, PATIENCE) {
                Ok(()) => Said::Yes,
                Err(CheckError::Unavailable) => Said::CannotAsk,
                Err(CheckError::Cancelled) => Said::No(Refusal::Closed),
                Err(CheckError::Denied) => Said::No(Refusal::WrongPassword),
                Err(CheckError::NotNow) => Said::No(Refusal::NotAsked),
            },
        }
    }

    /// Which question the page announces.
    pub(crate) const fn how(&self) -> How {
        match self {
            Question::InDialog(_) => How::InDialog,
            Question::NotYet | Question::OnRead | Question::NotNeeded => How::OnRead,
        }
    }

    /// Whether the page has said that the system asks.
    pub(crate) const fn is_said(&self) -> bool {
        match self {
            Question::OnRead | Question::InDialog(_) => true,
            Question::NotYet | Question::NotNeeded => false,
        }
    }
}

/// What the answer of the system means for the value.
fn meaning(result: BiometricResult) -> Result<(), CheckError> {
    match result {
        BiometricResult::Authenticated | BiometricResult::FellBackToPasscode => Ok(()),
        BiometricResult::Unavailable | BiometricResult::NotEnrolled => Err(CheckError::Unavailable),
        BiometricResult::Cancelled => Err(CheckError::Cancelled),
        BiometricResult::Failed | BiometricResult::LockedOut => Err(CheckError::Denied),
        BiometricResult::Error => Err(CheckError::NotNow),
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
            Ok(()) | Err(CheckError::Denied | CheckError::Cancelled | CheckError::NotNow) => Way::Yes,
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

    /// The question for a key that `guard` keeps, or why there is none now. `system`: the dialogs of this window. [`Question::InDialog`] wants
    /// [`ask`] at once.
    pub(crate) fn question(system: Option<&Arc<SystemCheck>>, guard: &Guard) -> Result<Question, Refusal> {
        match (guard, system) {
            (Guard::System, _) => Ok(Question::OnRead),
            (Guard::Nobody | Guard::NotKnown(_), Some(system)) => match SystemCheck::begin(system) {
                Begun::Asked(asked) => Ok(Question::InDialog(Arc::new(asked))),
                Begun::StillOpen => Err(Refusal::StillOpen),
            },
            // a window without dialogs asks nobody, and lets nobody in
            (Guard::Nobody | Guard::NotKnown(_), None) => Err(Refusal::NotAsked),
        }
    }

    /// Whether a question is on the screen: whoever plays the person in a test answers then.
    #[cfg(test)]
    pub(crate) fn is_open(&self) -> bool {
        matches!(self.slot.lock().unwrap_or_else(PoisonError::into_inner).dialog, Dialog::Open(_))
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
