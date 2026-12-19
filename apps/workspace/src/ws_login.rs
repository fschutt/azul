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
//! A sign-in is remembered (`account::remember`, a file with the key's id and nothing secret): the next
//! start reads that file and opens signed in, still asking the keyring nothing ([`Step::Remembered`]).
//! The keyring is read again only by an action that needs the key's signature. "Sign out" forgets it.
//!
//! The screen is the one gate of the window: while it is shown, the layout of the window shows it and no
//! other screen (the workspace, the install wizard, the apps, the settings), whatever `--screen` chose.

use std::{path::PathBuf, sync::Arc};

use azworkspace_core::{
    account::{self, Account, AccountFile, Route},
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
    /// The work of a press runs: the system may show its own question about the key.
    Working(Doing),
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
    /// The month and the day the screen was opened on, by the local date: they pick the figure of the art.
    pub(crate) day: (u32, u32),
}

impl Default for LoginUi {
    /// Signed in already: what a sample run and a test start with.
    fn default() -> LoginUi {
        LoginUi { required: false, file: None, step: Step::Idle, route: Route::Keyring, day: (1, 1) }
    }
}

impl LoginUi {
    /// The screen of a real start on the workspace folder `dir`: the account file is read (a file; no
    /// keyring is asked), and the screen comes first.
    pub(crate) fn at_start(dir: &std::path::Path, phone: bool) -> LoginUi {
        let (file, step) = match account::load_file(dir) {
            Ok(file) if account::remembered(dir, file.as_ref()) => (file, Step::Remembered),
            Ok(file) => (file, Step::Idle),
            Err(words) => (None, Step::Refused(words)),
        };
        LoginUi { required: true, file, step, route: Route::of(phone, false), day: crate::ws_login_art::today() }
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
        st.step = Step::Idle;
        return vec![Cmd::Notice(Some(Words::new("azworkspace-login-signed-out"))), Cmd::Out(Out::SignOut)];
    }
    if matches!(st.step, Step::Working(_)) || st.signed_in() {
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
    /// The folder of the workspace, where `account.json` is written.
    pub(crate) dir: PathBuf,
    pub(crate) now: u64,
}

/// What the work found.
#[derive(Clone, Debug)]
pub(crate) struct Answer {
    pub(crate) doing: Doing,
    pub(crate) result: Result<Account, Words>,
}

/// Runs `job`. Blocking: a worker calls it (the system may ask the person for the key on the way).
pub(crate) fn run(job: Job, limits: &Limits) -> Answer {
    let store = job.store.as_ref();
    let result = match job.doing {
        Doing::Create => account::create_now(store, job.now),
        Doing::LogIn => account::log_in_now(store, job.file.as_ref(), job.now),
    };
    // the public half is written when it is new, or when the file of the device was lost
    let result = result.and_then(|signed| {
        if signed.made || job.file.as_ref() != Some(&signed.file) {
            account::save_file(&job.dir, &signed.file, limits)?;
        }
        // the next start opens signed in; a marker that cannot be written only means the login is shown again
        let _ = account::remember(&job.dir, &signed.key_id, job.now, limits);
        Ok(signed)
    });
    Answer { doing: job.doing, result }
}

/// Puts an answer into the screen.
pub(crate) fn apply(st: &mut LoginUi, answer: Answer) -> Vec<LoginCmd> {
    match answer.result {
        Ok(signed) => {
            // no sentence says so: the workspace opens, and the place that names the user shows `account_label`
            st.file = Some(signed.file.clone());
            st.step = Step::SignedIn(signed);
            Vec::new()
        }
        Err(words) => {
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
