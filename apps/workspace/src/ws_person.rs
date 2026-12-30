//! The question to the person at this computer before somebody signs in, and before a stored value is put on the screen: Touch ID,
//! Face ID, a fingerprint, or the password of the computer when there is no finger to give.
//!
//! The key of an account may lie in the keyring so that the system hands it to this program in silence ([`Guard::Nobody`]). Then the
//! program asks, each time, before it signs in with the key ([`Question::InDialog`]).
//!
//! Only the window can open the dialog of the system, and only a worker may wait for a person. So the button starts both
//! ([`crate::ws_actions::Effect::AskPerson`] and the work): the worker waits in [`Asked::confirm`], and the window puts the answer
//! in when the system gives it ([`on_answer`]).
//!
//! Where the system has no dialog that works, and this computer checks a password for a program ([`azworkspace_core::local_account`]), the
//! window asks for the password of the local account itself ([`Dialog::Typing`], drawn by [`crate::ws_person_ui`]). A computer that has
//! neither proves nobody: nobody signs in, and no value is shown.

use std::{
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use azul::{
    biometric::{BiometricPrompt, BiometricResult},
    prelude::*,
    str::String as AzString,
};
use azul_storage::keyring::KeyringError;
use azworkspace_core::{
    local_account::{Cause, Checked, Nobody, OfTheSystem, Passwords, Way as PasswordWay},
    secret_stores::{CheckError, Zeroizing},
    words::Words,
};

use crate::{
    ws_login::{Person, Refusal},
    ws_look,
    ws_person_ui::PasswordDraft,
    Manager,
};

/// How long the work waits for the person. The dialog of the system closes by itself before that.
pub(crate) const PATIENCE: Duration = Duration::from_secs(120);

/// How many wrong passwords one question takes.
const MOST_TRIES: u8 = 5;

/// The question to the person. Every question has a number: an answer is good for the work of its own question only.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Dialog {
    #[default]
    Closed,
    /// The dialog of the system is open for this question.
    Open(u64),
    /// It is open, and the work of its question is over. Until the person answers, no other question is asked.
    Left,
    /// The window asks for the password of the local account, for this question.
    Typing(u64, Typing),
    /// This question was answered, and its work has not taken the answer yet.
    Answered(u64, Result<(), CheckError>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Typing {
    /// When the field came, or the last wrong password.
    since: Instant,
    wrong: u8,
    /// The computer asked for more than the password: a wrong answer can be either.
    has_more: bool,
    field: PasswordField,
}

/// The field for the password of the local account.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PasswordField {
    /// It waits for the person.
    Waits,
    /// The password before was a wrong one, and it waits again.
    WasWrong,
    /// The password or the answer after it was a wrong one, and it waits for the password again.
    OneWasWrong,
    /// It waits for the answer to a further question of the computer ([`SystemCheck::further_question`]).
    WaitsForMore,
    /// What was typed is being checked.
    Checks,
}

impl PasswordField {
    /// Whether the person can type now.
    const fn takes(self) -> bool {
        match self {
            PasswordField::Waits | PasswordField::WasWrong | PasswordField::OneWasWrong | PasswordField::WaitsForMore => true,
            PasswordField::Checks => false,
        }
    }
}

/// What the computer asks for besides the password: the code of a phone, for example.
#[derive(Debug, Default)]
enum Further {
    #[default]
    None,
    /// Its question, in its own words.
    Asked(String),
    /// What the person typed. The check takes it.
    Typed(PasswordDraft),
}

#[derive(Debug, Default)]
struct Slot {
    dialog: Dialog,
    further: Further,
    /// The number of the last question.
    last: u64,
}

/// The question to the person at this computer: the dialog of the system, or the field for the password of the local account.
#[derive(Debug)]
pub(crate) struct SystemCheck {
    slot: Mutex<Slot>,
    said: Condvar,
    passwords: Arc<dyn Passwords>,
}

impl Default for SystemCheck {
    /// Without a password: the system asks, or nobody.
    fn default() -> SystemCheck {
        SystemCheck::with(Arc::new(Nobody))
    }
}

/// A password that somebody typed, on its way to the check. Blocking work: a worker does it ([`check_password`]).
#[derive(Clone)]
pub(crate) struct PasswordJob {
    system: Arc<SystemCheck>,
    number: u64,
    password: Zeroizing<String>,
}

/// Checks the password, and puts what the computer said to it into the question it was typed for. `shows` draws the page anew while the check goes on:
/// the computer has a further question.
pub(crate) fn check_password(job: &PasswordJob, shows: &mut dyn FnMut()) {
    let checked = job.system.passwords.check(&job.password, &mut |question| job.system.further(job.number, question, shows));
    job.system.checked(job.number, &checked);
}

/// One question to the person. The work that shows the value waits for its answer and for no other. It is over when this goes.
#[derive(Debug)]
pub(crate) struct Asked {
    system: Arc<SystemCheck>,
    number: u64,
}

impl Asked {
    /// Blocking: a worker waits for the person.
    pub(crate) fn answer(&self) -> Result<(), CheckError> {
        self.system.wait(self.number, PATIENCE)
    }
}

impl Drop for Asked {
    fn drop(&mut self) {
        self.system.nobody_waits(self.number);
    }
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
    No(Refusal),
}

impl Question {
    /// Waits for the person. Blocking: a worker calls it.
    pub(crate) fn wait(&self) -> Said {
        match self {
            Question::NotYet | Question::OnRead | Question::NotNeeded => Said::Yes,
            Question::InDialog(asked) => match asked.answer() {
                Ok(()) => Said::Yes,
                Err(CheckError::Unavailable) => Said::No(Refusal::NobodyAsks),
                Err(CheckError::Cancelled) => Said::No(Refusal::Closed),
                Err(CheckError::Denied) => Said::No(Refusal::WrongPassword),
                Err(CheckError::NotNow) => Said::No(Refusal::NotAsked),
                Err(CheckError::NoPassword) => Said::No(Refusal::NoPassword),
                Err(CheckError::NotChecked) => Said::No(Refusal::NotChecked),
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

    /// What a yes to this question says about the person.
    pub(crate) const fn person(&self) -> Person {
        match self {
            Question::InDialog(_) => Person::Showed,
            Question::NotYet | Question::OnRead | Question::NotNeeded => Person::NotSeen,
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

/// Whether the password of the local account is asked for after this answer of the system: it did not ask, or a finger did not help.
const fn leaves_password(result: BiometricResult) -> bool {
    match result {
        BiometricResult::Unavailable | BiometricResult::NotEnrolled | BiometricResult::Error | BiometricResult::Failed | BiometricResult::LockedOut => true,
        BiometricResult::Authenticated | BiometricResult::FellBackToPasscode | BiometricResult::Cancelled => false,
    }
}

impl SystemCheck {
    /// The question of a window: with the password of the local account where the system has no dialog.
    pub(crate) fn of_this_computer() -> SystemCheck {
        SystemCheck::with(Arc::new(OfTheSystem))
    }

    pub(crate) fn with(passwords: Arc<dyn Passwords>) -> SystemCheck {
        SystemCheck { slot: Mutex::default(), said: Condvar::default(), passwords }
    }

    /// The button was pressed. The system shows one dialog at a time: as long as an older one is unanswered, none is opened, or a yes
    /// to the old question would count for the new one.
    pub(crate) fn begin(system: &Arc<SystemCheck>) -> Begun {
        let mut slot = system.slot.lock().unwrap_or_else(PoisonError::into_inner);
        match slot.dialog {
            Dialog::Open(_) | Dialog::Left | Dialog::Typing(..) => Begun::StillOpen,
            Dialog::Closed | Dialog::Answered(..) => {
                slot.last += 1;
                slot.dialog = Dialog::Open(slot.last);
                Begun::Asked(Asked { system: system.clone(), number: slot.last })
            }
        }
    }

    /// The system answered. Without a question of this window the answer is nobody's.
    pub(crate) fn answered(&self, result: BiometricResult) {
        // looks for files: not while the others wait
        let has_password = leaves_password(result) && self.passwords.way() == PasswordWay::Pam;
        let mut slot = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
        let number = match slot.dialog {
            Dialog::Open(number) => number,
            Dialog::Left => {
                slot.dialog = Dialog::Closed;
                return;
            }
            Dialog::Closed | Dialog::Typing(..) | Dialog::Answered(..) => return,
        };
        if has_password {
            slot.dialog = Dialog::Typing(number, Typing { since: Instant::now(), wrong: 0, has_more: false, field: PasswordField::Waits });
            drop(slot);
            // the work has the whole time again
            self.said.notify_all();
            return;
        }
        self.has_answer(slot, number, meaning(result));
    }

    fn has_answer(&self, mut slot: MutexGuard<'_, Slot>, number: u64, answer: Result<(), CheckError>) {
        slot.dialog = Dialog::Answered(number, answer);
        drop(slot);
        self.said.notify_all();
    }

    /// The field for the password, when the window has to show it.
    pub(crate) fn password_field(&self) -> Option<PasswordField> {
        match self.slot.lock().unwrap_or_else(PoisonError::into_inner).dialog {
            Dialog::Typing(_, typing) => Some(typing.field),
            Dialog::Closed | Dialog::Open(_) | Dialog::Left | Dialog::Answered(..) => None,
        }
    }

    /// What the computer asks for besides the password, when the field waits for the answer.
    pub(crate) fn further_question(&self) -> Option<String> {
        let slot = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
        match (slot.dialog, &slot.further) {
            (Dialog::Typing(_, typing), Further::Asked(question)) if typing.field == PasswordField::WaitsForMore => Some(question.clone()),
            (_, Further::Asked(_) | Further::None | Further::Typed(_)) => None,
        }
    }

    /// Puts a further question of the computer into the field, for the password of question `number`, and waits for the answer. Blocking. `None`: the person
    /// closed the field, or nobody typed.
    fn further(&self, number: u64, question: &str, shows: &mut dyn FnMut()) -> Option<Zeroizing<String>> {
        let mut slot = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
        let Dialog::Typing(of, typing) = slot.dialog else { return None };
        if of != number || typing.field != PasswordField::Checks {
            return None;
        }
        let since = Instant::now();
        slot.dialog = Dialog::Typing(number, Typing { since, has_more: true, field: PasswordField::WaitsForMore, ..typing });
        slot.further = Further::Asked(question.to_string());
        drop(slot);
        // the work that waits for the yes has the whole time again
        self.said.notify_all();
        shows();
        let mut slot = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            let left = (since + PATIENCE).saturating_duration_since(Instant::now());
            match (slot.dialog, std::mem::take(&mut slot.further)) {
                (Dialog::Typing(of, _), Further::Typed(answer)) if of == number => return Some(answer.taken()),
                (Dialog::Typing(of, _), asked @ Further::Asked(_)) if of == number && !left.is_zero() => slot.further = asked,
                // the field is gone or belongs to another question by now: what is in it stays there
                (Dialog::Typing(of, _), other) if of != number => {
                    slot.further = other;
                    return None;
                }
                (Dialog::Typing(..) | Dialog::Closed | Dialog::Open(_) | Dialog::Left | Dialog::Answered(..), _) => return None,
            }
            slot = self.said.wait_timeout(slot, left).unwrap_or_else(PoisonError::into_inner).0;
        }
    }

    /// The person typed `password`: the work that checks it. `None`: nobody asks for one now, the one before is being checked, or it is the answer to a
    /// further question, which the check that asked it takes.
    pub(crate) fn typed(system: &Arc<SystemCheck>, password: Zeroizing<String>) -> Option<PasswordJob> {
        let mut slot = system.slot.lock().unwrap_or_else(PoisonError::into_inner);
        match slot.dialog {
            Dialog::Typing(number, typing) if typing.field.takes() && !password.is_empty() => {
                slot.dialog = Dialog::Typing(number, Typing { field: PasswordField::Checks, ..typing });
                if typing.field == PasswordField::WaitsForMore {
                    slot.further = Further::Typed(PasswordDraft::of(&password));
                    drop(slot);
                    system.said.notify_all();
                    return None;
                }
                Some(PasswordJob { system: system.clone(), number, password })
            }
            Dialog::Typing(..) | Dialog::Closed | Dialog::Open(_) | Dialog::Left | Dialog::Answered(..) => None,
        }
    }

    /// What the computer said to the password of question `number`. A question that was left in the meantime takes no yes.
    fn checked(&self, number: u64, checked: &Checked) {
        let mut slot = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
        let typing = match slot.dialog {
            Dialog::Typing(of, typing) if of == number && typing.field == PasswordField::Checks => typing,
            Dialog::Typing(..) | Dialog::Closed | Dialog::Open(_) | Dialog::Left | Dialog::Answered(..) => return,
        };
        let answer = match checked {
            Checked::Right => Ok(()),
            Checked::Wrong if typing.wrong + 1 < MOST_TRIES => {
                let field = if typing.has_more { PasswordField::OneWasWrong } else { PasswordField::WasWrong };
                slot.dialog = Dialog::Typing(number, Typing { since: Instant::now(), wrong: typing.wrong + 1, field, ..typing });
                drop(slot);
                self.said.notify_all();
                return;
            }
            Checked::Wrong | Checked::LockedOut => Err(CheckError::Denied),
            Checked::NotChecked(cause) => {
                eprintln!("[workspace] the password of the local account was not checked: {cause:?}");
                Err(match cause {
                    Cause::NoWay | Cause::NoName => CheckError::Unavailable,
                    Cause::NoPassword => CheckError::NoPassword,
                    Cause::NotAskedForIt | Cause::AskedForMore | Cause::OtherAccount | Cause::Failed(_) => CheckError::NotChecked,
                })
            }
        };
        self.has_answer(slot, number, answer);
    }

    /// The person closed the field, or is not at the window any more. A dialog of the system cannot be closed from here.
    pub(crate) fn close_field(&self) {
        let slot = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
        match slot.dialog {
            Dialog::Typing(number, _) => self.has_answer(slot, number, Err(CheckError::Cancelled)),
            Dialog::Closed | Dialog::Open(_) | Dialog::Left | Dialog::Answered(..) => {}
        }
    }

    /// The work of question `number` is over.
    fn nobody_waits(&self, number: u64) {
        let mut slot = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
        slot.dialog = match slot.dialog {
            Dialog::Open(of) if of == number => Dialog::Left,
            Dialog::Typing(of, _) | Dialog::Answered(of, _) if of == number => Dialog::Closed,
            other @ (Dialog::Open(_) | Dialog::Typing(..) | Dialog::Answered(..) | Dialog::Closed | Dialog::Left) => other,
        };
        drop(slot);
        // a check may wait for the answer to a further question
        self.said.notify_all();
    }

    /// Waits for the answer to question `number`; one answer is good for one value.
    fn wait(&self, number: u64, patience: Duration) -> Result<(), CheckError> {
        let end = Instant::now() + patience;
        let mut slot = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            let end = match slot.dialog {
                Dialog::Typing(of, typing) if of == number => typing.since + patience,
                Dialog::Typing(..) | Dialog::Open(_) | Dialog::Left | Dialog::Answered(..) | Dialog::Closed => end,
            };
            let left = end.saturating_duration_since(Instant::now());
            match slot.dialog {
                Dialog::Answered(of, answer) if of == number => {
                    slot.dialog = Dialog::Closed;
                    return answer;
                }
                Dialog::Open(of) | Dialog::Typing(of, _) if of == number && !left.is_zero() => {}
                Dialog::Typing(of, _) if of == number => {
                    slot.dialog = Dialog::Closed;
                    return Err(CheckError::Cancelled);
                }
                Dialog::Open(_) | Dialog::Left | Dialog::Typing(..) | Dialog::Answered(..) | Dialog::Closed => return Err(CheckError::Cancelled),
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
        matches!(self.slot.lock().unwrap_or_else(PoisonError::into_inner).dialog, Dialog::Open(_) | Dialog::Left)
    }
}

/// Opens the dialog of the system with `why`, in the language of the system.
pub(crate) fn ask(info: &mut CallbackInfo, why: &Words) {
    ask_in_words(info, &ws_look::say(why));
}

/// The same with a sentence that is made already. The name of a server or of a folder in it can hold signs that the dialog draws as a new line or as nothing: a
/// blank stands for them, so the end of the sentence stays in sight.
pub(crate) fn ask_in_words(info: &mut CallbackInfo, why: &str) {
    let why: String = azworkspace_core::local_account::signs::seen(why).collect();
    let _system = azul_appkit::l10n::for_system_dialog(info.get_system_style().language.id.as_str());
    info.request_biometric_auth(BiometricPrompt {
        reason: AzString::from(why.as_str()),
        cancel_label: AzString::from(""),
        allow_device_credential: true,
    });
}

/// The answer of the system, as an event of the window.
pub(crate) extern "C" fn on_answer(mut data: RefAny, info: CallbackInfo) -> Update {
    let Some(result) = info.get_biometric_result().into_option() else { return Update::DoNothing };
    let system: Option<Arc<SystemCheck>> = data.downcast_ref::<Manager>().and_then(|m| m.ws.services.secrets.system.clone());
    let Some(system) = system else { return Update::DoNothing };
    system.answered(result);
    match system.password_field() {
        Some(_) => Update::RefreshDom,
        // the worker brings the value, and with it the new page
        None => Update::DoNothing,
    }
}

#[cfg(test)]
#[path = "ws_person_test.rs"]
mod ws_person_test;
