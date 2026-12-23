//! The login screen: "Create Account" and "Sign in", before the workspace opens.
//!
//! An account is one signing key pair (`azworkspace_core::account`): the private half in the key store
//! of the device, the public half in `account.json`. The start of the window reads that file and
//! nothing else, so it asks the system for no key: the keyring is reached only after a press, on a
//! worker ([`Out::Job`]), through the keyring the host hands the job.
//!
//! The screen holds its own state and answers with commands (`screen`). It knows how "Sign in" reaches the
//! key on this platform ([`Route`]): the keyring of a computer, the keystore of a phone, a passkey of the
//! browser. The buttons say the same on every route. A run of the samples and every scene of the pictures
//! start signed in.
//!
//! "Sign in" first asks the keyring quietly. Only when the system would have to ask the person, the screen says so in one line
//! ([`Step::Asking`]) and asks again, once, for the key of the one account that is chosen. A refusal is one sentence and the
//! buttons; nothing asks by itself a second time. A key that is not there is never replaced by a new one.
//!
//! The computer may know more than one account (`accounts_here`): they are listed before anything is asked, each by the name the
//! person gave it or by its first letters.
//!
//! A sign-in is remembered (`account::save_session`, a signed, expiring file with the key's id and
//! nothing secret): the next start verifies its signature against `account.json` and opens signed
//! in while unexpired, still asking the keyring nothing ([`Step::Remembered`]). The keyring is read
//! again only by an action that needs the key's signature, and by the first one that needs a right
//! (`ws_rights::asks_key`): the files of a remembered sign-in can be copied, the key cannot. When the session expires (checked on
//! start, every timer tick, and every action), the marker is deleted, the keyring gate is closed,
//! and the login screen returns. "Sign out" does the same immediately.
//!
//! The screen is the one gate of the window: while it is shown, the layout of the window shows it and no
//! other screen (the workspace, the install wizard, the apps, the settings), whatever `--screen` chose.

use std::{path::PathBuf, sync::Arc, time::Duration};

use azul_storage::keyring::KeyringStore;
use azworkspace_core::{
    account::{self, Account, AccountFile, Route},
    accounts_here::AccountsHere,
    key_store::KeyStore,
    limits::Limits,
    words::Words,
};

use crate::screen::{Cmd, Facts};

/// What a press asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Doing {
    Create,
    LogIn,
}

/// Where the screen stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// The buttons wait for a press.
    Idle,
    /// The work of a press runs. The system shows nothing.
    Working(Doing),
    /// The system asks the person about the key now, and the screen says what it asks.
    Asking(Doing),
    /// The press did not sign in: the words say why. The buttons are there again.
    Refused(Words),
    /// The key was proven: the workspace opens.
    SignedIn(Account),
    /// An earlier start signed in and the device remembers it: the workspace opens, no key was asked.
    Remembered,
}

/// What the screen holds.
#[derive(Clone, Debug)]
pub(crate) struct LoginUi {
    /// The screen comes before the workspace in this run (a real run; never a sample run or a scene of the pictures).
    pub(crate) required: bool,
    /// The public half of the account this device knows, read from `account.json` at the start.
    pub(crate) file: Option<AccountFile>,
    pub(crate) step: Step,
    /// How "Sign in" reaches the key here.
    pub(crate) route: Route,
    /// The month the screen was opened in, by the local date: it picks the picture.
    pub(crate) month: u32,
    /// Unix timestamp when the current session expires (only tracked for real runs with a login).
    pub(crate) session_expires_at: Option<u64>,
    /// The end of that session on the clock of the program, which no change of the time of day moves: the session (by its end) and how
    /// long the program will have run then.
    pub(crate) ends_running: Option<(u64, Duration)>,
    /// The account file is of a newer version: it is not written over, so nobody signs in with this program.
    pub(crate) newer: Option<Words>,
    /// The accounts this computer knows. The one of `file` is chosen.
    pub(crate) accounts: AccountsHere,
}

impl Default for LoginUi {
    /// Signed in already: what a sample run and a test start with.
    fn default() -> LoginUi {
        LoginUi { required: false, file: None, step: Step::Idle, route: Route::Keyring, month: 1, session_expires_at: None, ends_running: None, newer: None, accounts: AccountsHere::default() }
    }
}

impl LoginUi {
    /// The screen of a real start on the workspace folder `dir`: the account file is read (a file; no
    /// keyring is asked), and the screen comes first.
    pub(crate) fn at_start(dir: &std::path::Path, phone: bool) -> LoginUi {
        Self::at_start_at(dir, phone, azul_appkit::update::unix_now())
    }

    /// [`at_start`] at timestamp `now`: verifies any remembered signed v2 session marker against
    /// `account.json` without touching the keyring.
    pub(crate) fn at_start_at(dir: &std::path::Path, phone: bool, now: u64) -> LoginUi {
        let mut newer = None;
        let (file, step, session_expires_at) = match account::load_file(dir) {
            Ok(file) => match account::remembered_now(dir, file.as_ref(), now) {
                Some(expires_at) => (file, Step::Remembered, Some(expires_at)),
                None => (file, Step::Idle, None),
            },
            Err(words) => {
                newer = Some(words.clone());
                (None, Step::Refused(words), None)
            }
        };
        let accounts = AccountsHere::load(dir);
        // the account file is lost or was removed with its account: another account of this computer is there to be chosen
        let file = file.or_else(|| accounts.all().first().map(|known| known.account.clone())).filter(|_| newer.is_none());
        LoginUi { required: true, file, step, route: Route::of(phone, false), month: crate::ws_login_art::this_month(), session_expires_at, ends_running: None, newer, accounts }
    }

    /// The entry of the key of the account that is chosen.
    pub(crate) fn entry(&self) -> String {
        self.file.as_ref().map_or(account::ACCOUNT_KEY_NAME, |file| self.accounts.entry_of(file.key_id())).to_string()
    }

    /// A press works: the buttons wait.
    pub(crate) fn is_busy(&self) -> bool {
        matches!(self.step, Step::Working(_) | Step::Asking(_))
    }

    /// Expires a live or remembered session at its end, by the time of day (`now`) or by the time the program has run (`running`),
    /// whichever comes first: a clock that was wrong at the sign-in and is set back later does not make the session longer. Removes
    /// `signed-in.json` and shows the login screen with an expiry message. Returns `true` when the session expired now.
    pub(crate) fn expire_if_due(&mut self, dir: &std::path::Path, now: u64, running: Duration) -> bool {
        if !self.required || !self.signed_in() {
            return false;
        }
        let Some(expires_at) = self.session_expires_at else {
            return false;
        };
        let ends = match self.ends_running {
            Some((session, ends)) if session == expires_at => ends,
            _ => {
                let ends = running.saturating_add(Duration::from_secs(expires_at.saturating_sub(now)));
                self.ends_running = Some((expires_at, ends));
                ends
            }
        };
        if now < expires_at && running < ends {
            return false;
        }
        let forgotten = account::forget(dir);
        self.session_expires_at = None;
        self.ends_running = None;
        // a marker that stays would sign the next start in: the person hears of it
        self.step = Step::Refused(forgotten.err().unwrap_or_else(|| Words::new("azworkspace-login-session-expired")));
        true
    }

    /// The app was away (the computer slept): whoever was signed in signs in again. Answers whether somebody was.
    pub(crate) fn suspend(&mut self, dir: &std::path::Path) -> bool {
        if !self.required || !self.signed_in() {
            return false;
        }
        let forgotten = account::forget(dir);
        self.session_expires_at = None;
        self.step = forgotten.map_or_else(Step::Refused, |()| Step::Idle);
        true
    }

    /// Whether the screen is on show: it is asked for and nobody signed in yet.
    pub(crate) fn shown(&self) -> bool {
        self.required && !self.signed_in()
    }

    /// Whether someone signed in: in this run, or remembered from an earlier one.
    pub(crate) fn signed_in(&self) -> bool {
        matches!(self.step, Step::SignedIn(_) | Step::Remembered)
    }

    /// The id of the key that signed in, in this run or remembered.
    pub(crate) fn signed_in_id(&self) -> Option<&str> {
        match &self.step {
            Step::SignedIn(account) => Some(&account.key_id),
            Step::Remembered => self.file.as_ref().map(AccountFile::key_id),
            _ => None,
        }
    }

    /// The label of the account that signed in, for the place that names the user (the foot of the sidebar):
    /// the short form of the id of its key. `None` while nobody is signed in.
    pub(crate) fn account_label(&self) -> Option<String> {
        self.signed_in_id().map(account::short_id)
    }

    /// How "Sign in" reaches the key in a window of this form: the page of a browser keeps its passkey, else
    /// the form of the window decides (a phone's keystore, a computer's keyring).
    pub(crate) fn route_on(&self, phone: bool) -> Route {
        if self.route == Route::Passkey {
            Route::Passkey
        } else {
            Route::of(phone, false)
        }
    }

    /// The button that leads: "Sign in" when this device knows an account, else "Create Account".
    pub(crate) fn leads(&self) -> Doing {
        if self.file.is_some() {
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
    /// "Sign out" (on the settings page): the device forgets the sign-in and the screen comes back.
    SignOut,
    /// Shows the field for the recovery code.
    AskCode,
    /// Brings the keys back with the code that was typed, then signs in.
    Recover,
    /// Another account of this computer (its id).
    Choose(String),
    /// Shows the field for the name of the account, or takes it away again.
    Naming,
    /// The name that was typed is the one of the account.
    SaveName,
    /// Shows the letters of the key, or takes them away again.
    Details,
    /// The question before this computer forgets the account, and the answer yes.
    AskForget,
    Forget,
}

/// What only this screen asks of its host: the work of a press. The host opens the keyring's gate (the press is the
/// person's action), then gives the job the key store of the device and the folder of the workspace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Out {
    Job { doing: Doing, file: Option<AccountFile> },
    /// The file that remembers the sign-in is deleted.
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
        st.session_expires_at = None;
        st.step = Step::Idle;
        return vec![Cmd::Notice(Some(Words::new("azworkspace-login-signed-out"))), Cmd::Out(Out::SignOut)];
    }
    if let Some(words) = &st.newer {
        st.step = Step::Refused(words.clone());
        return Vec::new();
    }
    if st.is_busy() || st.signed_in() {
        // one press at a time; a second one would race the system's question
        return Vec::new();
    }
    let doing = match act {
        LoginAct::Create => Doing::Create,
        _ => Doing::LogIn,
    };
    st.step = Step::Working(doing);
    vec![Cmd::Notice(None), Cmd::Out(Out::Job { doing, file: st.file.clone() })]
}

/// The work of a press, with what the host gave it.
#[derive(Clone)]
pub(crate) struct Job {
    pub(crate) doing: Doing,
    pub(crate) file: Option<AccountFile>,
    /// The key store of the device (behind the keyring's gate), or the one in memory of a sample run.
    pub(crate) store: Arc<dyn KeyStore>,
    /// The same, asking the person nothing. `None`: the system may ask at once (it was said on the screen).
    pub(crate) quiet: Option<Arc<dyn KeyStore>>,
    /// The keyring of `store`, for the name of the entry. `None` in a run that names nothing.
    pub(crate) keyring: Option<Arc<dyn KeyringStore>>,
    /// The entry of the account's key.
    pub(crate) entry: String,
    /// How long the line about the question is on the screen before the system asks.
    pub(crate) pause: std::time::Duration,
    /// The folder of the workspace, where `account.json` is written.
    pub(crate) dir: PathBuf,
    pub(crate) now: u64,
    /// The workspace does not name the account of `file`: another one may sign in.
    pub(crate) any_account: bool,
    /// "Enter your recovery code": the keys come back into the keyrings first.
    pub(crate) recover: Option<(azworkspace_core::secret_stores::Zeroizing<String>, crate::ws_recovery::Keyrings)>,
}

/// What the work found.
#[derive(Clone, Debug)]
pub(crate) struct Answer {
    pub(crate) doing: Doing,
    pub(crate) result: Result<(Account, u64), Words>,
    /// For the copies of the keys, when the key was proven.
    pub(crate) proof: Option<crate::ws_recovery::Proof>,
    /// What the person has to know of a way back with the recovery code.
    pub(crate) said: Option<Words>,
    /// The key could not be read without a question of the system: the screen says so, and the work is done again with the question.
    pub(crate) asks: bool,
    /// The accounts of this computer after a sign-in.
    pub(crate) accounts: Option<AccountsHere>,
}

impl Answer {
    fn refused(doing: Doing, words: Words) -> Answer {
        Answer { doing, result: Err(words), proof: None, said: None, asks: false, accounts: None }
    }
}

/// The keyring could not be read: nobody knows whether the key is there.
fn is_unread(words: &Words) -> bool {
    words.key == "azworkspace-key-store-failed"
}

/// Runs `job`. Blocking: a worker calls it (the system may ask the person for the key on the way).
pub(crate) fn run(job: Job, limits: &Limits) -> Answer {
    let mut job = job.clone();
    if job.doing == Doing::LogIn && job.recover.is_none() {
        if let Some(quiet) = &job.quiet {
            if quiet.get(account::ACCOUNT_KEY_NAME).as_ref().is_err_and(is_unread) {
                return Answer { asks: true, ..Answer::refused(job.doing, Words::new("azworkspace-login-not-read")) };
            }
        }
    }
    std::thread::sleep(job.pause);
    let keys = job.store.clone();
    let store = keys.as_ref();
    let mut said = None;
    if let Some((code, keyrings)) = job.recover.take() {
        match crate::ws_recovery::restore(&job.dir, &code, &keyrings) {
            Ok(words) => said = words,
            Err(words) => return Answer::refused(job.doing, words),
        }
        // The file that is here may be of the account that was made because the key was gone.
        job.file = None;
    }
    let result = match job.doing {
        Doing::Create => account::create_with_session_now(store, job.now, account::SESSION_MAX_SECONDS),
        Doing::LogIn => match account::log_in_with_session_now(store, job.file.as_ref(), job.now, account::SESSION_MAX_SECONDS) {
            // The account file of another workspace, or of an account that this one does not know: the key that is here counts.
            Err(words) if job.any_account && words.key == "azworkspace-login-other-key" => {
                job.file = None;
                account::log_in_with_session_now(store, None, job.now, account::SESSION_MAX_SECONDS)
            }
            result => result,
        },
    };
    // of the person's own words for it: the key could not be read, or it is gone
    let result = result.map_err(|words| match words.key.as_ref() {
        "azworkspace-key-store-failed" => Words::new("azworkspace-login-not-read"),
        "azworkspace-login-no-key" if job.file.is_some() => Words::new("azworkspace-login-key-gone"),
        _ => words,
    });
    // the public half is written when it is new, or when the file of the device was lost
    let result = result.and_then(|(signed, session)| {
        if signed.made || account::load_file(&job.dir)?.as_ref() != Some(&signed.file) {
            account::save_file(&job.dir, &signed.file, limits)?;
        }
        let expires_at = session.expires_at;
        // the next start opens signed in until expiry; a marker that cannot be written only means the login is shown again
        let _ = account::save_session(&job.dir, &session, limits);
        Ok((signed, expires_at))
    });
    let accounts = result.as_ref().ok().map(|(signed, _)| crate::ws_accounts::signed_in(&job, signed, limits));
    let quiet = job.quiet.as_deref().unwrap_or(store);
    let proof = match result.as_ref().map(|_| crate::ws_recovery::Proof::of(store, quiet)) {
        Ok(Ok(proof)) => Some(proof),
        // He is signed in, and no key is copied for the recovery code in this run: he hears why.
        Ok(Err(words)) => {
            said = said.or(Some(words));
            None
        }
        Err(_) => None,
    };
    Answer { doing: job.doing, result, proof, said, asks: false, accounts }
}

/// Puts an answer into the screen.
pub(crate) fn apply(st: &mut LoginUi, answer: Answer) -> Vec<LoginCmd> {
    if let Some(accounts) = answer.accounts {
        st.accounts = accounts;
    }
    match answer.result {
        Ok((signed, expires_at)) => {
            // no sentence says so: the workspace opens, and the place that names the user shows `account_label`
            st.file = Some(signed.file.clone());
            st.session_expires_at = Some(expires_at);
            st.step = Step::SignedIn(signed);
            Vec::new()
        }
        Err(words) => {
            st.session_expires_at = None;
            st.step = Step::Refused(words);
            Vec::new()
        }
    }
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
