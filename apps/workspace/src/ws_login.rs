//! The login screen: "Create new account" and "Log in", before the workspace opens.
//!
//! An account is one signing key pair (`azworkspace_core::account`): the private half in the key store
//! of the device, the public half in `account.json`. The start of the window reads that file and
//! nothing else, so it asks the system for no key: the keyring is reached only after a press, on a
//! worker ([`Out::Job`]), through the keyring the host hands the job.
//!
//! The screen holds its own state and answers with commands (`screen`). It knows how "Log in" reaches the
//! key on this platform ([`Route`]): the keyring of a computer, the keystore of a phone, a passkey of the
//! browser. A run of the samples and every scene of the pictures start signed in.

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
}

impl Default for LoginUi {
    /// Signed in already: what a sample run and a test start with.
    fn default() -> LoginUi {
        LoginUi { required: false, file: None, step: Step::Idle, route: Route::Keyring }
    }
}

impl LoginUi {
    /// The screen of a real start on the workspace folder `dir`: the account file is read (a file; no
    /// keyring is asked), and the screen comes first.
    pub(crate) fn at_start(dir: &std::path::Path, phone: bool) -> LoginUi {
        let (file, step) = match account::load_file(dir) {
            Ok(file) => (file, Step::Idle),
            Err(words) => (None, Step::Refused(words)),
        };
        LoginUi { required: true, file, step, route: Route::of(phone, false) }
    }

    /// Whether the screen is on show: it is asked for and nobody signed in yet.
    pub(crate) fn shown(&self) -> bool {
        self.required && !matches!(self.step, Step::SignedIn(_))
    }

    /// The button that leads: "Log in" when this device knows an account, else "Create new account".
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
}

/// What only this screen asks of its host: the work of a press. The host opens the keyring's gate (the press is the
/// person's action), then gives the job the key store of the device and the folder of the workspace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Out {
    Job { doing: Doing, file: Option<AccountFile> },
}

/// The commands of this screen. It has no sheet.
pub(crate) type LoginCmd = Cmd<(), Out>;

/// What a button does.
pub(crate) fn update(st: &mut LoginUi, _f: &Facts<'_>, act: LoginAct) -> Vec<LoginCmd> {
    if matches!(st.step, Step::Working(_) | Step::SignedIn(_)) {
        // one press at a time; a second one would race the system's question
        return Vec::new();
    }
    let doing = match act {
        LoginAct::Create => Doing::Create,
        LoginAct::LogIn => Doing::LogIn,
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
        Ok(signed)
    });
    Answer { doing: job.doing, result }
}

/// Puts an answer into the screen.
pub(crate) fn apply(st: &mut LoginUi, answer: Answer) -> Vec<LoginCmd> {
    match answer.result {
        Ok(signed) => {
            st.file = Some(signed.file.clone());
            let id = account::short_id(&signed.key_id);
            st.step = Step::SignedIn(signed);
            vec![Cmd::Notice(Some(Words::new("azworkspace-login-signed-in").arg("id", id)))]
        }
        Err(words) => {
            st.step = Step::Refused(words);
            Vec::new()
        }
    }
}

/// The words of the button that does `doing` on this route.
pub(crate) const fn label(doing: Doing, route: Route) -> &'static str {
    match (doing, route) {
        (Doing::Create, _) => "azworkspace-login-create",
        (Doing::LogIn, Route::Passkey) => "azworkspace-login-passkey",
        (Doing::LogIn, _) => "azworkspace-login-log-in",
    }
}

/// The line under the buttons: where the key stays on this route.
pub(crate) const fn where_words(route: Route) -> &'static str {
    match route {
        Route::Keyring => "azworkspace-login-where-keyring",
        Route::Keystore => "azworkspace-login-where-keystore",
        Route::Passkey => "azworkspace-login-where-passkey",
    }
}

/// The line while a press works.
pub(crate) const fn working_words(doing: Doing) -> &'static str {
    match doing {
        Doing::Create => "azworkspace-login-working-create",
        Doing::LogIn => "azworkspace-login-working-log-in",
    }
}

#[cfg(test)]
#[path = "ws_login_test.rs"]
mod ws_login_test;
