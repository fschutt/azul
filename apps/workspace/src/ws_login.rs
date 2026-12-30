//! The login screen: "Log in" and "Create new account", before the workspace opens.
//!
//! An account is one signing key pair (`azworkspace_core::account`): the private half in the key store
//! of the device, the public half in `account.json`. The start of the window reads that file and
//! nothing else, so it asks the system for no key: the keyring is reached only after a press, on a
//! worker ([`Out::Job`]), through the keyring the host hands the job.
//!
//! The screen holds its own state and answers with commands (`screen`). It knows how "Log in" reaches the
//! key on this platform ([`Route`]): the keyring of a computer, the keystore of a phone, a passkey of the
//! browser. The buttons say the same on every route. A run of the samples and every scene of the pictures
//! start signed in.
//!
//! Where the page stands is one [`Step`], and why nobody signed in is one [`Refusal`]: each end of a press has a variant of its own, and the
//! sentences are made from them where they are shown.
//!
//! "Log in" always asks the person: a finger, a face, the password of the computer. First the keyring is asked quietly
//! ([`Step::Working`]), and nobody signs in with that. It says who has to ask ([`Guard`]): the system, when the key is read, or, where the
//! system hands the key to this program in silence, the program with the dialog of the system. The screen says so in one line
//! ([`Step::Asking`]), and only after a yes the key signs. A refusal is one sentence and the buttons; nothing asks by itself a second
//! time. A key that is not there is never replaced by a new one. A computer that has no way to ask, no finger and no password, signs nobody in.
//!
//! "Create new account" and the recovery code ask the person too, as soon as this computer knows an account ([`needs_person`]): the keyring
//! holds more than the key of one account, and whoever finds the window locked must not come in beside him who left it. That somebody was here is
//! also noted in the keyring ([`SOMEBODY`]), so it helps nobody to delete `~/.azlin` first. Only the first account
//! of a computer is made without a question. Where the question does not work (a broken reader), the recovery code of the account whose key is
//! here is the way in ([`leaves_his_ways`]).
//!
//! No answer of the system holds the person up ([`Wait`]): "Cancel" goes back to the buttons at any time, and after
//! [`LATE`] a sentence says that nothing came ([`Step::NoAnswer`]). What the work finds after "Cancel" is thrown away.
//!
//! The computer may know more than one account (`accounts_here`), each with a workspace of its own: they are listed before anything is
//! asked, the one that was used last is chosen.
//!
//! A sign-in ends with the window, and before that when the person is away (`ws_lock`). Nothing of it is written: every start shows this
//! screen, and every sign-in asks.
//!
//! The screen is the one gate of the window: while it is shown, the layout of the window shows it and no
//! other screen (the workspace, the install wizard, the apps, the settings), whatever `--screen` chose.

use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

use azul_storage::keyring::{Asking, KeyringError, KeyringStore};
use azworkspace_core::{
    account::{self, Account, AccountFile, Fault, Route},
    account_remove,
    accounts_here::{AccountsHere, OldKeys, SOMEBODY},
    key_store::KeyStore,
    limits::Limits,
    words::Words,
};

use crate::{
    screen::{Cmd, Facts},
    ws_keystore::{Owner, Why},
    ws_lock,
    ws_login_log as log,
    ws_person::{Guard, How, Question, Said},
    ws_recovery::{FromCopy, NotBack},
};

/// How long the person waits before a sentence says that the system has not answered.
pub(crate) const LATE: Duration = Duration::from_secs(20);

/// The person does not wait for the work any more: it writes nothing from then on, and its answer counts for nothing.
#[derive(Clone, Debug, Default)]
pub(crate) struct Stop(Arc<AtomicBool>);

impl Stop {
    pub(crate) fn now(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    pub(crate) fn is_set(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// Work the person waits for: since when, and how it is told that nobody does any more.
#[derive(Clone, Debug, Default)]
pub(crate) struct Wait {
    /// `None`: nothing is waited for, or it was said already that nothing came.
    since: Option<Instant>,
    pub(crate) stop: Stop,
    /// Which question is on the screen, when the system asks.
    pub(crate) how: How,
}

impl Wait {
    /// New work begins now. What went on before is not waited for any more.
    pub(crate) fn begin(&mut self) -> Stop {
        self.end();
        self.since = Some(Instant::now());
        self.stop.clone()
    }

    /// The system asks the person now, for the same press: he has the whole time for his answer.
    pub(crate) fn asks(&mut self, how: How) -> Stop {
        self.how = how;
        self.since = Some(Instant::now());
        self.stop.clone()
    }

    /// Nobody waits any more: the work that still runs stops where it can.
    pub(crate) fn end(&mut self) {
        self.stop.now();
        *self = Wait::default();
    }

    /// The person types: the time that the system has for its answer begins at `now`.
    pub(crate) fn goes_on(&mut self, now: Instant) {
        self.since = self.since.map(|_| now);
    }

    /// The answer came.
    pub(crate) fn is_over(&mut self) {
        self.since = None;
    }

    /// A step of the timer at `now`: whether the sentence about the delay is due with this one. Once.
    #[must_use]
    pub(crate) fn turns_late(&mut self, now: Instant) -> bool {
        let is_due = self.since.is_some_and(|since| now.saturating_duration_since(since) >= LATE);
        if is_due {
            self.since = None;
        }
        is_due
    }
}

/// What a press asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Doing {
    Create,
    LogIn,
}

/// What has not answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Open {
    /// The system, which was asked quietly.
    Work,
    /// The question of the system, which is on the screen of the person.
    Question(How),
}

/// Where the screen stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// The buttons wait for a press.
    Idle,
    /// The person left the press before: the buttons wait as they did before it.
    Cancelled,
    /// The work of a press runs. The system shows nothing.
    Working(Doing),
    /// The system asks the person about the key now, and the screen says what it asks.
    Asking(Doing),
    /// Nothing came for [`LATE`]. The answer still counts when it comes, and the press can be done again.
    NoAnswer(Doing, Open),
    /// The press did not sign in: why. The buttons are there again.
    Refused(Refusal),
    /// The key was proven: the workspace opens.
    SignedIn(Account),
}

/// Why nobody is signed in: one variant for each reason.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// The person closed the question of the system, or said no.
    Closed,
    /// The password or the finger was not accepted.
    WrongPassword,
    /// Too many wrong answers: the system asks nobody for a while.
    LockedOut,
    /// The system gave no key, by a rule of its own.
    Denied,
    /// The system would have to ask the person, and showed him nothing.
    NotAsked,
    /// This computer has no way to ask: no finger, no password, no PIN.
    NobodyAsks,
    /// The account on this computer has no password that could be typed.
    NoPassword,
    /// The computer did not check the password: its rules ask for something else.
    NotChecked,
    /// The dialog of an earlier question is still on the screen: a yes to it must not count for this one.
    StillOpen,
    /// This computer has no keyring that answers.
    NoKeyring,
    /// The keyring failed: what it said.
    Broken(String),
    /// Nobody has an account here: no file, no key.
    NoAccount,
    /// The account is known, and its entry is not there any more.
    KeyGone,
    /// What lies in the entry is no key.
    KeyDamaged,
    /// The key in the entry is the one of another account.
    OtherKey,
    /// A new account was asked for, and a key is here.
    Exists,
    /// The keyring did not take the key of the new account.
    NotKept(KeyringError),
    /// The keyring took the key of the new account and does not give it back.
    NotGivenBack,
    /// The key does not sign: the code of what failed.
    Unusable(&'static str),
    /// The file of the account could not be written.
    NotWritten(Words),
    /// The recovery code brought nothing back: the sentence about it.
    Code(Words),
    /// "Get everything back" without a file.
    NoFileChosen,
    /// "Get everything back" without a code.
    NoCodeTyped,
}

impl Refusal {
    /// What an answer of the keyring that is no key means to somebody who wanted `doing`.
    pub(crate) fn of(error: KeyringError, doing: Doing) -> Refusal {
        match (doing, error) {
            (_, KeyringError::Closed) => Refusal::Closed,
            (_, KeyringError::WrongPassword) => Refusal::WrongPassword,
            (_, KeyringError::LockedOut) => Refusal::LockedOut,
            (Doing::Create, error) => Refusal::NotKept(error),
            (Doing::LogIn, KeyringError::Denied) => Refusal::Denied,
            (Doing::LogIn, KeyringError::NotAsked | KeyringError::Deferred) => Refusal::NotAsked,
            (Doing::LogIn, KeyringError::Unavailable) => Refusal::NoKeyring,
            (Doing::LogIn, KeyringError::Failed(said)) => Refusal::Broken(said),
        }
    }

    /// What a login of the core that failed means here. `error`: what the keyring said, when it was the keyring.
    fn of_fault(fault: Fault, error: Option<KeyringError>, job: &Job) -> Refusal {
        match fault {
            Fault::Store(words) => Refusal::of(error.unwrap_or(KeyringError::Failed(words.key)), job.doing),
            Fault::NoKey if job.file.is_some() => Refusal::KeyGone,
            Fault::NoKey => Refusal::NoAccount,
            Fault::OtherKey => Refusal::OtherKey,
            Fault::BadKey => Refusal::KeyDamaged,
            Fault::Exists => Refusal::Exists,
            Fault::NotKept => Refusal::NotGivenBack,
            Fault::Unusable(code) => Refusal::Unusable(code),
        }
    }

    /// The sentence the person reads.
    #[must_use]
    pub(crate) fn words(&self) -> Words {
        match self {
            Refusal::Closed => Words::new("azworkspace-login-closed"),
            Refusal::WrongPassword => Words::new("azworkspace-login-wrong-password"),
            Refusal::LockedOut => Words::new("azworkspace-login-locked-out"),
            Refusal::StillOpen => Words::new("azworkspace-kept-check-open"),
            Refusal::NotAsked => Words::new("azworkspace-login-not-asked"),
            Refusal::NobodyAsks => Words::new("azworkspace-kept-check-unavailable"),
            Refusal::NoPassword => Words::new("azworkspace-kept-check-no-password"),
            Refusal::NotChecked => Words::new("azworkspace-kept-check-not-checked"),
            Refusal::Denied | Refusal::NoKeyring | Refusal::Broken(_) => Words::new("azworkspace-login-not-read"),
            Refusal::NoAccount => Fault::NoKey.words(),
            Refusal::KeyGone => Words::new("azworkspace-login-key-gone"),
            Refusal::KeyDamaged => Fault::BadKey.words(),
            Refusal::OtherKey => Fault::OtherKey.words(),
            Refusal::Exists => Fault::Exists.words(),
            Refusal::NotKept(_) | Refusal::NotGivenBack => Words::new("azworkspace-login-not-kept"),
            Refusal::Unusable(code) => Fault::Unusable(code).words(),
            Refusal::NotWritten(words) | Refusal::Code(words) => words.clone(),
            Refusal::NoFileChosen => Words::new("azworkspace-copy-no-file"),
            Refusal::NoCodeTyped => Words::new("azworkspace-recovery-not-typed"),
        }
    }

    /// Whether something failed, so that whoever helps wants its details. The others tell the person what to do next, and that is all there is.
    #[must_use]
    pub(crate) const fn has_details(&self) -> bool {
        match self {
            Refusal::NoAccount | Refusal::Exists | Refusal::NobodyAsks | Refusal::NoPassword | Refusal::NoFileChosen | Refusal::NoCodeTyped => false,
            Refusal::Closed
            | Refusal::WrongPassword
            | Refusal::LockedOut
            | Refusal::Denied
            | Refusal::NotAsked
            | Refusal::NotChecked
            | Refusal::StillOpen
            | Refusal::NoKeyring
            | Refusal::Broken(_)
            | Refusal::KeyGone
            | Refusal::KeyDamaged
            | Refusal::OtherKey
            | Refusal::NotKept(_)
            | Refusal::NotGivenBack
            | Refusal::Unusable(_)
            | Refusal::NotWritten(_)
            | Refusal::Code(_) => true,
        }
    }

    /// The reason as the log and "Details" name it, for whoever helps: no path, no name, no code.
    #[must_use]
    pub(crate) fn code(&self) -> String {
        match self {
            Refusal::NotWritten(words) | Refusal::Code(words) => words.key.clone(),
            reason => format!("{reason:?}"),
        }
    }
}

/// What the screen holds.
#[derive(Clone, Debug)]
pub(crate) struct LoginUi {
    /// The screen comes before the workspace in this run (a real run; never a sample run or a scene of the pictures).
    pub(crate) required: bool,
    /// The public half of the account this device knows, read from `account.json` at the start.
    pub(crate) file: Option<AccountFile>,
    pub(crate) step: Step,
    /// How "Log in" reaches the key here.
    pub(crate) route: Route,
    /// The month the screen was opened in, by the local date: it picks the picture.
    pub(crate) month: u32,
    /// Why the sign-in before ended without a press of the person. `None`: there was none, or he signed out himself.
    pub(crate) locked: Option<ws_lock::Why>,
    /// The accounts this computer knows. The one of `file` is chosen.
    pub(crate) accounts: AccountsHere,
    /// The work of a press.
    pub(crate) wait: Wait,
    /// The press before was the one with the recovery code.
    pub(crate) is_by_code: bool,
    /// With the press before the person wanted a new account although a key is here.
    pub(crate) is_sure: bool,
}

impl Default for LoginUi {
    /// Signed in already: what a sample run and a test start with.
    fn default() -> LoginUi {
        LoginUi { required: false, file: None, step: Step::Idle, route: Route::Keyring, month: 1, locked: None, accounts: AccountsHere::default(), wait: Wait::default(), is_by_code: false, is_sure: false }
    }
}

impl LoginUi {
    /// The screen of a real start on the home folder `home`: the list of the accounts and the file of the one that was used last are read
    /// (files; no keyring is asked), and the screen comes first.
    pub(crate) fn at_start(home: &Path, phone: bool) -> LoginUi {
        let accounts = AccountsHere::load(home);
        let first = accounts.all().next().cloned();
        LoginUi {
            required: true,
            file: first.map(|known| known.account),
            step: Step::Idle,
            route: Route::of(phone, false),
            month: crate::ws_login_art::this_month(),
            locked: None,
            accounts,
            wait: Wait::default(),
            is_by_code: false,
            is_sure: false,
        }
    }

    /// The same screen with the account `file` chosen, and nothing going on.
    pub(crate) fn with_chosen(&self, file: AccountFile, accounts: AccountsHere) -> LoginUi {
        LoginUi { file: Some(file), accounts, step: Step::Idle, locked: None, wait: Wait::default(), is_by_code: false, is_sure: false, ..self.clone() }
    }

    /// The folder of the workspace of the account that is chosen; without one, the home folder.
    pub(crate) fn dir_in(&self, home: &Path) -> PathBuf {
        let known = self.file.as_ref().and_then(|file| self.accounts.get(file.key_id()));
        known.map_or_else(|| home.to_path_buf(), |known| known.dir_in(home))
    }

    /// The entry of the key of the account that is chosen.
    pub(crate) fn entry(&self) -> String {
        self.file.as_ref().map_or(account::ACCOUNT_KEY_NAME, |file| self.accounts.entry_of(file.key_id())).to_string()
    }

    /// The account that is chosen, whose keys the keyrings of the window hand out.
    pub(crate) fn owner(&self) -> Owner {
        Owner { entry: self.entry(), id: self.file.as_ref().map(|file| file.key_id().to_string()) }
    }

    /// What the press that is waited for wants. `None`: nothing is waited for.
    pub(crate) fn doing(&self) -> Option<Doing> {
        match self.step {
            Step::Working(doing) | Step::Asking(doing) | Step::NoAnswer(doing, _) => Some(doing),
            Step::Idle | Step::Cancelled | Step::Refused(_) | Step::SignedIn(_) => None,
        }
    }

    /// A press works: the buttons wait.
    pub(crate) fn is_busy(&self) -> bool {
        self.doing().is_some()
    }

    /// Nothing came for [`LATE`].
    pub(crate) fn no_answer(&mut self) {
        match self.step {
            Step::Working(doing) => self.step = Step::NoAnswer(doing, Open::Work),
            Step::Asking(doing) => self.step = Step::NoAnswer(doing, Open::Question(self.wait.how)),
            Step::Idle | Step::Cancelled | Step::NoAnswer(..) | Step::Refused(_) | Step::SignedIn(_) => {}
        }
    }

    /// Why the press before did not sign in.
    pub(crate) fn refusal(&self) -> Option<&Refusal> {
        match &self.step {
            Step::Refused(refusal) => Some(refusal),
            Step::Idle | Step::Cancelled | Step::Working(_) | Step::Asking(_) | Step::NoAnswer(..) | Step::SignedIn(_) => None,
        }
    }

    /// The person is not at the window any more: whoever comes signs in.
    pub(crate) fn lock(&mut self, why: ws_lock::Why) -> ws_lock::Locked {
        if !self.required || !self.signed_in() {
            return ws_lock::Locked::AsBefore;
        }
        self.step = Step::Idle;
        self.locked = Some(why);
        ws_lock::Locked::Now
    }

    /// Whether the screen is on show: it is asked for and nobody signed in yet.
    pub(crate) fn shown(&self) -> bool {
        self.required && !self.signed_in()
    }

    /// Whether somebody proved his key and is still here.
    pub(crate) fn signed_in(&self) -> bool {
        self.account().is_some()
    }

    /// The id of the key that signed in.
    pub(crate) fn signed_in_id(&self) -> Option<&str> {
        self.account().map(|account| account.key_id.as_str())
    }

    /// The label of the account that signed in, for the place that names the user (the foot of the sidebar):
    /// the short form of the id of its key. `None` while nobody is signed in.
    pub(crate) fn account_label(&self) -> Option<String> {
        self.signed_in_id().map(account::short_id)
    }

    /// The button that leads: "Log in" when this device knows an account or has a key, else "Create new account".
    pub(crate) fn leads(&self) -> Doing {
        if self.file.is_some() || self.refusal() == Some(&Refusal::Exists) {
            Doing::LogIn
        } else {
            Doing::Create
        }
    }

    /// The account that signed in, if one did.
    pub(crate) fn account(&self) -> Option<&Account> {
        match &self.step {
            Step::SignedIn(account) => Some(account),
            _ => None,
        }
    }
}

/// A button of the screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LoginAct {
    Create,
    LogIn,
    /// Back to the buttons, whatever is going on: also when the system never answers.
    Cancel,
    /// The same press once more, when no answer came.
    Again,
    /// "Sign out" (on the settings page): the screen comes back.
    SignOut,
    /// Shows the field for the recovery code.
    AskCode,
    /// Shows the field for a copy of a workspace, and the one for the code.
    AskCopy,
    /// Brings the keys back with the code that was typed, then signs in.
    Recover,
    /// Another account of this computer (its id).
    Choose(String),
    /// Shows the field for the name of the account, or takes it away again (on the settings page).
    Naming,
    /// The name that was typed is the one of the account.
    SaveName,
    /// What went wrong, in a line for whoever helps; and its copy.
    Details,
    CopyDetails,
    /// "Remove this account from this computer": the account shows first that it is the person's (its id).
    Forget(String),
    /// With the recovery code, for whoever cannot use the key.
    ForgetWithCode,
    /// The question before it was answered with yes.
    ForgetNow,
    /// First a recovery code: the account signs in, and the sheet with a new code opens.
    ForgetCodeFirst,
}

/// What only this screen asks of its host: the work of a press. The host gives the job the key store of the device and the folder of the
/// workspace. The keyring's gate opens for the job alone, and for the window when somebody signed in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Out {
    /// `is_sure`: the person wants a new account although there is a key.
    Job { doing: Doing, file: Option<AccountFile>, is_sure: bool },
    /// The window forgets what it holds of the person.
    SignOut,
}

/// The commands of this screen. It has no sheet.
pub(crate) type LoginCmd = Cmd<(), Out>;

/// What a button does.
pub(crate) fn update(st: &mut LoginUi, _f: &Facts<'_>, act: LoginAct) -> Vec<LoginCmd> {
    if act == LoginAct::SignOut {
        // a sample run has no login to come back to
        if !st.required || !st.signed_in() {
            return Vec::new();
        }
        st.step = Step::Idle;
        st.locked = None;
        return vec![Cmd::Notice(Some(Words::new("azworkspace-login-signed-out"))), Cmd::Out(Out::SignOut)];
    }
    if st.is_busy() || st.signed_in() {
        // one press at a time; a second one would race the system's question
        return Vec::new();
    }
    let doing = match act {
        LoginAct::Create => Doing::Create,
        _ => Doing::LogIn,
    };
    let is_sure = st.refusal() == Some(&Refusal::Exists);
    st.step = Step::Working(doing);
    (st.is_by_code, st.is_sure) = (false, is_sure);
    vec![Cmd::Notice(None), Cmd::Out(Out::Job { doing, file: st.file.clone(), is_sure })]
}

/// A place where a recovery code may bring an account back: the folder with the file of the code, and the keyrings of its account.
#[derive(Clone)]
pub(crate) struct Way {
    pub(crate) dir: PathBuf,
    pub(crate) entry: String,
    pub(crate) keyrings: crate::ws_recovery::Keyrings,
    /// The same, asking the person nothing.
    pub(crate) quiet: crate::ws_recovery::Keyrings,
}

/// An account that was removed, and whose key may still be there: the removal was cut off.
#[derive(Clone)]
pub(crate) struct Going {
    pub(crate) id: String,
    pub(crate) entry: String,
    /// Its keyring, asking the person nothing: no page says yet that a question comes.
    pub(crate) quiet: Arc<dyn KeyringStore>,
}

/// The work of a press, with what the host gave it.
#[derive(Clone)]
pub(crate) struct Job {
    pub(crate) doing: Doing,
    pub(crate) file: Option<AccountFile>,
    /// The keyring of the account: "the key of the account" is the entry `entry` in it.
    pub(crate) keyring: Arc<dyn KeyringStore>,
    /// The same, asking the person nothing.
    pub(crate) quiet: Arc<dyn KeyringStore>,
    /// The keyring with the keys that sign pages and control servers, asking the person nothing. All accounts of this computer use the same ones.
    pub(crate) pages: Arc<dyn KeyringStore>,
    /// How the person is asked before the key is used.
    pub(crate) question: Question,
    /// The entry of the account's key.
    pub(crate) entry: String,
    /// How long the line about the question is on the screen before the system asks.
    pub(crate) pause: Duration,
    /// The folder of the list of the accounts, and the one of the workspace of this account, where `account.json` is written.
    pub(crate) home: PathBuf,
    pub(crate) dir: PathBuf,
    pub(crate) now: u64,
    /// The workspace does not name the account of `file`: another one may sign in.
    pub(crate) any_account: bool,
    /// A new account gets the home folder and the first entry, when no key is there. Else it is one beside the others.
    pub(crate) is_first: bool,
    /// "Use the recovery code": the keys come back into the keyrings first.
    pub(crate) recover: Option<(azworkspace_core::secret_stores::Zeroizing<String>, Vec<Way>)>,
    /// The file of a copy: its files go into the home folder before the keys come back.
    pub(crate) copy: Option<PathBuf>,
    pub(crate) going: Vec<Going>,
    /// The keyring of the system as it is, for the keys that an earlier version kept without an account. `None` in a sample run.
    pub(crate) unnamed: Option<crate::ws_old_keys::Unnamed>,
    pub(crate) stop: Stop,
}

/// Who signed in, and what goes with it.
#[derive(Clone, Debug)]
pub(crate) struct SignedIn {
    pub(crate) account: Account,
    /// The accounts of this computer after it.
    pub(crate) accounts: AccountsHere,
    /// For the copies of the keys. `None`: no key is copied in this run, and [`Answer::said`] says why.
    pub(crate) proof: Option<crate::ws_recovery::Proof>,
    pub(crate) person: Person,
    /// The keys of an earlier version that have no account yet.
    pub(crate) old_keys: crate::ws_old_keys::Found,
}

/// Whether the person showed himself at this sign-in. Only that opens what is secret for a while ([`crate::ws_proof`]).
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Person {
    /// He said yes to the question of this computer.
    Showed,
    /// The recovery code, the key of the first account, or the question of the keyring, which this program does not see.
    NotSeen,
}

/// What the work of a press came to.
#[must_use]
#[derive(Clone, Debug)]
pub(crate) enum Came {
    /// The key was proven.
    SignedIn(Box<SignedIn>),
    /// The person has to be asked first, and this is by whom: the screen says what comes, and the work is done again with the question.
    HasToAsk(Guard),
    /// Nobody signed in: why.
    Refused(Refusal),
    /// The person did not want it any more, and nothing was made.
    Stopped,
}

/// The files in the folder of the workspace after the work.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Folder {
    /// As they were.
    Same,
    /// Those of a copy lie there now: the window reads them again. Also when the keys did not come back.
    OfCopy(azworkspace_core::recovery_copy::Back),
}

/// The answer of the worker.
#[derive(Clone, Debug)]
pub(crate) struct Answer {
    pub(crate) doing: Doing,
    pub(crate) came: Came,
    /// What the person has to know of a way back with the recovery code.
    pub(crate) said: Option<Words>,
    pub(crate) folder: Folder,
    /// The folder of the workspace of the account.
    pub(crate) dir: PathBuf,
    pub(crate) stop: Stop,
}

/// The accounts whose removal was cut off go now: a press gave this work the keyring. The list on the disk says which ones: another window may have
/// brought one back since this one was drawn, or be at it this moment.
fn finish_removals(job: &Job, limits: &Limits) {
    if job.going.is_empty() {
        return;
    }
    let _turn = match account_remove::turn(&job.home, Duration::ZERO) {
        Ok(turn) => turn,
        // another window is at it, and it may end with an account that stays
        Err(error) if error.is_busy() => return,
        Err(error) => {
            log::note(&job.home, "remove", "", &format!("no turn: {:?}", error.kind()));
            return;
        }
    };
    for going in &job.going {
        let accounts = AccountsHere::load(&job.home);
        let Some(known) = accounts.going().find(|known| known.id() == going.id && known.entry == going.entry) else { continue };
        let left = crate::ws_accounts::goes_on(&job.home, known, going.quiet.as_ref(), limits);
        log::note(&job.home, "remove", &going.id, &format!("went on after it was cut off: {}", left.code()));
    }
}

/// What the work with the key came to.
enum Proven {
    /// The key is the account's, and signs.
    Account(Box<Account>),
    Refused(Refusal),
    /// The person has to show himself first, and no key was made.
    HasToAsk,
    /// The person did not want it any more, and no key was made.
    Stopped,
}

impl Proven {
    /// `error`: what the keyring said when it refused.
    fn of(result: Result<Account, Fault>, error: Option<KeyringError>, job: &Job) -> Proven {
        match result {
            Ok(account) => Proven::Account(Box::new(account)),
            Err(fault) => Proven::Refused(Refusal::of_fault(fault, error, job)),
        }
    }
}

/// Whether there is something here that a new account must not get without a question: an account in the list, a key without its file, the note of an
/// earlier sign-in ([`SOMEBODY`]), or a key that every account of this computer uses. Example: Anna signs out and leaves her computer unlocked. Ben
/// deletes `~/.azlin` and presses "Create new account". The computer asks Ben for Anna's fingerprint or password before it opens the keyring.
///
/// The note is no lock: the system lets anybody at the computer delete an entry, without the question that it asks before it shows one. So the keys
/// themselves count too. Those that control the servers belong to the whole computer: when Ben deletes them he does not have them, and when he leaves
/// them there he is asked. The SSH keys of Anna's servers say that they are hers, and no other account finds them ([`crate::ws_keystore::OfAccount`]).
fn knows_somebody(job: &Job) -> bool {
    if job.file.is_some() || AccountsHere::load(&job.home).all().next().is_some() {
        return true;
    }
    let traces = [SOMEBODY, account::ACCOUNT_KEY_NAME].map(|entry| (&job.quiet, entry));
    let of_the_computer = [azproxy::keychain::OWNER_ITEM, azproxy::keychain::CONTROL_ITEM].map(|entry| (&job.pages, entry));
    traces.into_iter().chain(of_the_computer).any(|(keyring, entry)| match keyring.get(entry).map(|held| held.map(azworkspace_core::secret_stores::Zeroizing::new)) {
        // without a keyring there is no key of anybody in it
        Ok(None) | Err(KeyringError::Unavailable) => false,
        Ok(Some(_))
        | Err(KeyringError::NotAsked | KeyringError::Denied | KeyringError::Deferred | KeyringError::Closed | KeyringError::WrongPassword | KeyringError::LockedOut | KeyringError::Failed(_)) => true,
    })
}

/// Whether the person has to show who he is before this press opens anything.
fn needs_person(job: &Job) -> bool {
    match (job.doing, &job.recover) {
        (Doing::LogIn, None) => true,
        // the code says whose workspace comes back, and not who sits at this computer
        (Doing::LogIn, Some(_)) | (Doing::Create, _) => knows_somebody(job),
    }
}

/// This computer could not ask the person: whether the code that was typed is the one of an account whose key lies here. The other places, where
/// somebody may have put a file of his own, and a copy are no way in then.
fn leaves_his_ways(job: &mut Job) -> bool {
    let Some((code, ways)) = &mut job.recover else { return false };
    ways.retain(|way| crate::ws_recovery::is_of_the_key_here(&way.dir, code.as_str(), &way.quiet));
    !ways.is_empty() && job.copy.is_none()
}

/// The key pair of a new account, in the entry and the folder that are free for it. `is_shown`: whoever has to show himself did.
fn create(job: &mut Job, store: &dyn KeyStore, why: &Why, is_shown: bool) -> Proven {
    // The look and the new key are one step: another window may make the first account of this computer in the same moment.
    let held = if job.is_first { job.keyring.hold(account::ACCOUNT_KEY_NAME).ok() } else { None };
    job.is_first = held.is_some();
    if job.is_first {
        let quiet = crate::ws_keystore::KeyringKeys::noting(job.quiet.clone(), why.clone());
        match quiet.get(account::ACCOUNT_KEY_NAME).map_err(|_| why.take()) {
            // the home folder may have an account all the same, by now or without its key
            Ok(None) => job.is_first = !AccountsHere::load(&job.home).has_home(),
            // a key without a file, or something the system does not hand out without a question: the person says whether it is his
            Ok(Some(_))
            | Err(Some(KeyringError::NotAsked | KeyringError::Denied | KeyringError::Closed | KeyringError::WrongPassword | KeyringError::LockedOut)) => {
                return Proven::Refused(Refusal::Exists);
            }
            // nobody knows whether something is there: an entry of its own stands in the way of none
            Err(None | Some(KeyringError::Deferred | KeyringError::Unavailable | KeyringError::Failed(_))) => job.is_first = false,
        }
    }
    if job.stop.is_set() {
        return Proven::Stopped;
    }
    if !is_shown {
        return Proven::HasToAsk;
    }
    let made = if job.is_first {
        account::create_now(store, job.now)
    } else {
        account::create_beside_now(store, job.now)
    };
    if let (false, Ok(signed)) = (job.is_first, &made) {
        job.entry = account::own_entry(&signed.key_id);
        job.dir = azworkspace_core::accounts_here::folder_of(&job.home, &signed.key_id);
    }
    Proven::of(made, why.take(), job)
}

/// "Log in" with the key that is here.
fn log_in(job: &mut Job, store: &dyn KeyStore, why: &Why) -> Proven {
    let read = |file: Option<&AccountFile>| account::log_in_now(store, file, job.now);
    let mut result = read(job.file.as_ref());
    if job.any_account && matches!(result, Err(Fault::OtherKey)) {
        // The account file of another workspace, or of an account that this one does not know: the key that is here counts.
        result = read(None);
        job.file = None;
    }
    Proven::of(result, why.take(), job)
}

/// "Use the recovery code": the keys come back into the first place where the code opens the file, and the account of that place signs in.
/// The files of a copy go into that place before. `Err`: what the press came to instead.
fn bring_back(job: &mut Job, code: &str, ways: Vec<Way>, folder: &mut Folder) -> Result<Option<Words>, Came> {
    // the person was asked already where this computer knows somebody: here only the system may have to
    let has_to_ask = |_error: KeyringError| Err(Came::HasToAsk(Guard::System));
    let asking = if job.question.is_said() || matches!(job.question, Question::NotNeeded) { Asking::User } else { Asking::Never };
    if let Some((path, way)) = job.copy.take().zip(ways.first()) {
        match crate::ws_recovery::unpack(&way.dir, &path, code, job.now, &way.keyrings, &job.stop) {
            Ok(FromCopy::There(back)) => *folder = Folder::OfCopy(back),
            Ok(FromCopy::NotWanted) => return Err(Came::Stopped),
            Err(NotBack::HasToAsk(error)) => return has_to_ask(error),
            Err(NotBack::Key(error)) => return Err(Came::Refused(Refusal::of(error, Doing::LogIn))),
            Err(NotBack::Said(words)) => return Err(Came::Refused(Refusal::Code(words))),
        }
    }
    let mut refusal = Refusal::Code(Words::new("azworkspace-recovery-none-here"));
    for way in ways {
        match crate::ws_recovery::restore(&job.home, &way.dir, code, &way.keyrings, &way.quiet, asking) {
            Ok(said) => {
                (job.dir, job.entry, job.keyring, job.quiet) = (way.dir, way.entry, way.keyrings.shared, way.quiet.shared);
                // The file that is here may be of the account that was made because the key was gone.
                job.file = None;
                return Ok(said);
            }
            // the code opened the file of this place: no other one is its
            Err(NotBack::HasToAsk(error)) => return has_to_ask(error),
            Err(NotBack::Key(error)) => refusal = Refusal::of(error, Doing::LogIn),
            Err(NotBack::Said(words)) => refusal = Refusal::Code(words),
        }
    }
    Err(Came::Refused(refusal))
}

/// Runs `job`. Blocking: a worker calls it (the system may ask the person for the key on the way).
pub(crate) fn run(mut job: Job, limits: &Limits) -> Answer {
    let (mut said, mut folder) = (None, Folder::Same);
    let came = work(&mut job, &mut said, &mut folder, limits);
    let what = match job.doing {
        Doing::Create => "create",
        Doing::LogIn => "log in",
    };
    let id = match &came {
        Came::SignedIn(signed) => signed.account.key_id.clone(),
        Came::HasToAsk(_) | Came::Refused(_) | Came::Stopped => job.file.as_ref().map(|file| file.key_id().to_string()).unwrap_or_default(),
    };
    let line = match &came {
        Came::SignedIn(_) => String::from("done"),
        Came::HasToAsk(guard) => guard.code(),
        Came::Refused(refusal) => refusal.code(),
        Came::Stopped => String::from("given up"),
    };
    log::note(&job.home, what, &id, &line);
    Answer { doing: job.doing, came, said, folder, dir: job.dir, stop: job.stop }
}

fn work(job: &mut Job, said: &mut Option<Words>, folder: &mut Folder, limits: &Limits) -> Came {
    let why = Why::default();
    let keys = |keyring: &Arc<dyn KeyringStore>| crate::ws_keystore::KeyringKeys::noting(keyring.clone(), why.clone());
    finish_removals(job, limits);
    let needs_person = needs_person(job);
    let is_asked = match &job.question {
        Question::NotYet => false,
        Question::OnRead | Question::InDialog(_) | Question::NotNeeded => true,
    };
    if needs_person && !is_asked && job.recover.is_some() {
        // before the code puts anything into the keyring
        return Came::HasToAsk(Guard::Nobody);
    }
    if needs_person && !is_asked && job.doing == Doing::LogIn {
        match job.quiet.get(account::ACCOUNT_KEY_NAME).map(|key| key.map(azworkspace_core::secret_stores::Zeroizing::new)) {
            // Only that it came in silence counts: the key is dropped here.
            Ok(Some(_)) => return Came::HasToAsk(Guard::Nobody),
            Err(error) => return Came::HasToAsk(Guard::of(error)),
            // nobody is asked about a key that is not there
            Ok(None) => {}
        }
    }
    std::thread::sleep(job.pause);
    if job.stop.is_set() {
        return Came::Stopped;
    }
    let mut person = Person::NotSeen;
    match job.question.wait() {
        Said::Yes => person = job.question.person(),
        // he did not say no: the code of his own account lets him in
        Said::No(refusal @ (Refusal::NotAsked | Refusal::NobodyAsks | Refusal::NotChecked)) => {
            if !leaves_his_ways(job) {
                return Came::Refused(refusal);
            }
        }
        Said::No(refusal) => return Came::Refused(refusal),
    }
    if job.stop.is_set() {
        return Came::Stopped;
    }
    let is_by_code = job.recover.is_some();
    if let Some((code, ways)) = job.recover.take() {
        match bring_back(job, &code, ways, folder) {
            Ok(words) => *said = words,
            Err(came) => return came,
        }
    }
    let store = keys(&job.keyring);
    let proven = match job.doing {
        Doing::Create => create(job, &store, &why, !needs_person || is_asked),
        Doing::LogIn => log_in(job, &store, &why),
    };
    let account = match proven {
        // the quiet read did not see it, and nobody was asked
        Proven::Account(_) if needs_person && !is_asked => return Came::HasToAsk(Guard::Nobody),
        Proven::Account(account) => *account,
        Proven::Refused(refusal) => return Came::Refused(refusal),
        Proven::HasToAsk => return Came::HasToAsk(Guard::Nobody),
        Proven::Stopped => return Came::Stopped,
    };
    // The public half is written when it is new, or when the file of the device was lost. An account that was made is noted also when nobody
    // waits any more: its key is in the keyring.
    if account.made || (!job.stop.is_set() && account::load_file(&job.dir).as_ref() != Some(&account.file)) {
        let _it_is_said_below = std::fs::create_dir_all(&job.dir);
        if let Err(words) = account::save_file(&job.dir, &account.file, limits) {
            return Came::Refused(Refusal::NotWritten(words));
        }
    }
    // what an earlier version kept here is not the property of an account that came to this computer a moment ago
    let whose = if account.made || is_by_code { OldKeys::NeedAnAnswer } else { OldKeys::OfTheOnlyAccount };
    let accounts = crate::ws_accounts::signed_in(job, &account, whose, limits);
    // the note of the newest code is worth no second question
    let quiet = keys(&job.quiet);
    let proof = match crate::ws_recovery::Proof::of(&store_of(job), &quiet) {
        Ok(proof) => Some(proof),
        // He is signed in, and no key is copied for the recovery code in this run: he hears why.
        Err(words) => {
            said.get_or_insert(words);
            None
        }
    };
    let old_keys = crate::ws_old_keys::after_sign_in(job, &account.key_id, &accounts, limits);
    Came::SignedIn(Box::new(SignedIn { account, accounts, proof, person, old_keys }))
}

/// The keyring of the account that signed in: a new one beside the others has an entry that the keyring of the job does not know.
pub(crate) fn keyring_of(job: &Job) -> Arc<dyn KeyringStore> {
    if job.doing == Doing::Create && !job.is_first {
        crate::ws_keystore::OfAccount::new(job.keyring.clone(), job.quiet.clone(), &Owner { entry: job.entry.clone(), id: None })
    } else {
        job.keyring.clone()
    }
}

fn store_of(job: &Job) -> crate::ws_keystore::KeyringKeys {
    crate::ws_keystore::KeyringKeys::new(keyring_of(job))
}

/// Puts what the work came to into the screen: somebody is signed in, or the sentence and the buttons.
pub(crate) fn apply(st: &mut LoginUi, came: Result<SignedIn, Refusal>) -> Vec<LoginCmd> {
    st.wait.is_over();
    match came {
        Ok(signed) => {
            // no sentence says so: the workspace opens, and the place that names the user shows `account_label`
            st.accounts = signed.accounts;
            st.file = Some(signed.account.file.clone());
            st.step = Step::SignedIn(signed.account);
        }
        Err(refusal) => {
            st.step = Step::Refused(refusal);
        }
    }
    Vec::new()
}

/// The words of the button that does `doing`: the same on every route (a keyring, a keystore, a passkey).
pub(crate) const fn label(doing: Doing) -> &'static str {
    match doing {
        Doing::Create => "azworkspace-login-create",
        Doing::LogIn => "azworkspace-login-log-in",
    }
}

#[cfg(test)]
#[path = "ws_login_test.rs"]
mod ws_login_test;
