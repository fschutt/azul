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
//! "Log in" first asks the keyring quietly. Only when the system would have to ask the person, the screen says so in one line
//! ([`Step::Asking`]) and asks again, once, for the key of the one account that is chosen. A refusal is one sentence and the
//! buttons; nothing asks by itself a second time. A key that is not there is never replaced by a new one.
//!
//! No answer of the system holds the person up ([`Wait`]): "Cancel" goes back to the buttons at any time, and after
//! [`LATE`] a sentence says that nothing came. What the work finds after that is thrown away.
//!
//! The computer may know more than one account (`accounts_here`), each with a workspace of its own: they are listed before anything is
//! asked, the one that was used last is chosen.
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

use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

use azul_storage::keyring::KeyringStore;
use azworkspace_core::{
    account::{self, Account, AccountFile, Route},
    accounts_here::AccountsHere,
    key_store::KeyStore,
    limits::Limits,
    words::Words,
};

use crate::{
    screen::{Cmd, Facts},
    ws_keystore::Why,
    ws_login_log as log,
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
    since: Option<Instant>,
    /// It takes longer than [`LATE`]: the screen says so.
    pub(crate) is_late: bool,
    pub(crate) stop: Stop,
}

impl Wait {
    /// New work begins now. What went on before is not waited for any more.
    pub(crate) fn begin(&mut self) -> Stop {
        self.end();
        self.since = Some(Instant::now());
        self.stop.clone()
    }

    /// Nobody waits any more: the work that still runs stops where it can.
    pub(crate) fn end(&mut self) {
        self.stop.now();
        *self = Wait::default();
    }

    /// The answer came.
    pub(crate) fn is_over(&mut self) {
        self.since = None;
        self.is_late = false;
    }

    /// A step of the timer at `now`: whether the sentence about the delay is due with this one.
    pub(crate) fn turns_late(&mut self, now: Instant) -> bool {
        let is_due = !self.is_late && self.since.is_some_and(|since| now.saturating_duration_since(since) >= LATE);
        self.is_late |= is_due;
        is_due
    }
}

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
    /// How "Log in" reaches the key here.
    pub(crate) route: Route,
    /// The month the screen was opened in, by the local date: it picks the picture.
    pub(crate) month: u32,
    /// Unix timestamp when the current session expires (only tracked for real runs with a login).
    pub(crate) session_expires_at: Option<u64>,
    /// The accounts this computer knows. The one of `file` is chosen.
    pub(crate) accounts: AccountsHere,
    /// The work of a press, or the proof of the key behind the screen.
    pub(crate) wait: Wait,
    /// What went wrong, for "Details": which step, and what the system said.
    pub(crate) detail: Option<String>,
    /// The press before was the one with the recovery code.
    pub(crate) is_by_code: bool,
}

impl Default for LoginUi {
    /// Signed in already: what a sample run and a test start with.
    fn default() -> LoginUi {
        LoginUi { required: false, file: None, step: Step::Idle, route: Route::Keyring, month: 1, session_expires_at: None, accounts: AccountsHere::default(), wait: Wait::default(), detail: None, is_by_code: false }
    }
}

impl LoginUi {
    /// The screen of a real start on the home folder `home`: the list of the accounts and the file of the one that was used last are read
    /// (files; no keyring is asked), and the screen comes first.
    pub(crate) fn at_start(home: &Path, phone: bool) -> LoginUi {
        Self::at_start_at(home, phone, azul_appkit::update::unix_now())
    }

    /// [`at_start`] at timestamp `now`: verifies any remembered signed v2 session marker against
    /// `account.json` without touching the keyring.
    pub(crate) fn at_start_at(home: &Path, phone: bool, now: u64) -> LoginUi {
        let accounts = AccountsHere::load(home);
        let first = accounts.all().next().cloned();
        let expires_at = first.as_ref().and_then(|known| account::remembered_now(&known.dir_in(home), Some(&known.account), now));
        LoginUi {
            required: true,
            file: first.map(|known| known.account),
            step: if expires_at.is_some() { Step::Remembered } else { Step::Idle },
            route: Route::of(phone, false),
            month: crate::ws_login_art::this_month(),
            session_expires_at: expires_at,
            accounts,
            wait: Wait::default(),
            detail: None,
            is_by_code: false,
        }
    }

    /// The same screen with the account `file` chosen, and nothing going on.
    pub(crate) fn with_chosen(&self, file: AccountFile, accounts: AccountsHere) -> LoginUi {
        LoginUi { file: Some(file), accounts, step: Step::Idle, session_expires_at: None, wait: Wait::default(), detail: None, is_by_code: false, ..self.clone() }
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

    /// A press works: the buttons wait.
    pub(crate) fn is_busy(&self) -> bool {
        matches!(self.step, Step::Working(_) | Step::Asking(_))
    }

    /// Expires a live or remembered session when `now >= session_expires_at`: removes
    /// `signed-in.json`, clears `session_expires_at`, and shows the login screen with an expiry
    /// message. Returns `true` when the session expired now.
    pub(crate) fn expire_if_due(&mut self, dir: &std::path::Path, now: u64) -> bool {
        if !self.required || !self.signed_in() {
            return false;
        }
        let Some(expires_at) = self.session_expires_at else {
            return false;
        };
        if now < expires_at {
            return false;
        }
        let forgotten = account::forget(dir);
        self.session_expires_at = None;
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

    /// How "Log in" reaches the key in a window of this form: the page of a browser keeps its passkey, else
    /// the form of the window decides (a phone's keystore, a computer's keyring).
    pub(crate) fn route_on(&self, phone: bool) -> Route {
        if self.route == Route::Passkey {
            Route::Passkey
        } else {
            Route::of(phone, false)
        }
    }

    /// Whether the press before came to `key`.
    pub(crate) fn is_refused(&self, key: &str) -> bool {
        matches!(&self.step, Step::Refused(words) if words.key == key)
    }

    /// The button that leads: "Log in" when this device knows an account or has a key, else "Create new account".
    pub(crate) fn leads(&self) -> Doing {
        if self.file.is_some() || self.is_refused("azworkspace-login-exists") {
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
    /// "Sign out" (on the settings page): the device forgets the sign-in and the screen comes back.
    SignOut,
    /// Shows the field for the recovery code.
    AskCode,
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

/// What only this screen asks of its host: the work of a press. The host opens the keyring's gate (the press is the
/// person's action), then gives the job the key store of the device and the folder of the workspace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Out {
    /// `is_sure`: the person wants a new account although there is a key.
    Job { doing: Doing, file: Option<AccountFile>, is_sure: bool },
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
    if st.is_busy() || st.signed_in() {
        // one press at a time; a second one would race the system's question
        return Vec::new();
    }
    let doing = match act {
        LoginAct::Create => Doing::Create,
        _ => Doing::LogIn,
    };
    let is_sure = st.is_refused("azworkspace-login-exists");
    st.step = Step::Working(doing);
    st.detail = None;
    st.is_by_code = false;
    vec![Cmd::Notice(None), Cmd::Out(Out::Job { doing, file: st.file.clone(), is_sure })]
}

/// A place where a recovery code may bring an account back: the folder with the file of the code, and the keyrings of its account.
#[derive(Clone)]
pub(crate) struct Way {
    pub(crate) dir: PathBuf,
    pub(crate) entry: String,
    pub(crate) keyrings: crate::ws_recovery::Keyrings,
    pub(crate) quiet: Option<Arc<dyn KeyringStore>>,
}

/// An account that was removed, and whose key may still be there: the removal was cut off.
#[derive(Clone)]
pub(crate) struct Going {
    pub(crate) id: String,
    pub(crate) keyring: Arc<dyn KeyringStore>,
}

/// The work of a press, with what the host gave it.
#[derive(Clone)]
pub(crate) struct Job {
    pub(crate) doing: Doing,
    pub(crate) file: Option<AccountFile>,
    /// The keyring of the account: "the key of the account" is the entry `entry` in it.
    pub(crate) keyring: Arc<dyn KeyringStore>,
    /// The same, asking the person nothing. `None`: the system may ask at once (it was said on the screen).
    pub(crate) quiet: Option<Arc<dyn KeyringStore>>,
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
    pub(crate) going: Vec<Going>,
    pub(crate) stop: Stop,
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
    /// The folder of the workspace of the account.
    pub(crate) dir: PathBuf,
    /// For "Details".
    pub(crate) detail: Option<String>,
    pub(crate) stop: Stop,
}

impl Answer {
    fn refused(job: &Job, words: Words, detail: Option<String>) -> Answer {
        Answer { doing: job.doing, result: Err(words), proof: None, said: None, asks: false, accounts: None, dir: job.dir.clone(), detail, stop: job.stop.clone() }
    }
}

/// The keyring could not be read: nobody knows whether the key is there.
fn is_unread(words: &Words) -> bool {
    words.key == "azworkspace-key-store-failed"
}

/// The key of an account whose removal was cut off goes now: a press opened the keyring.
fn finish_removals(job: &Job, limits: &Limits) {
    for going in &job.going {
        let is_gone = crate::ws_accounts::remove_key(going.keyring.as_ref(), None).is_ok();
        if is_gone && azworkspace_core::account_remove::is_gone(&job.home, &going.id, limits).is_ok() {
            log::note(&job.home, "remove", &going.id, "went on after it was cut off: done");
        }
    }
}

/// The key pair of a new account, in the entry and the folder that are free for it. `None`: the person does not want it any more.
fn create(job: &mut Job, store: &dyn KeyStore, quiet: &dyn KeyStore) -> Option<Result<(Account, account::SignedInFile), Words>> {
    if job.is_first {
        // a key without a file: the person says whether it is his
        match quiet.get(account::ACCOUNT_KEY_NAME) {
            Ok(None) => {}
            Ok(Some(_)) | Err(_) => return Some(Err(Words::new("azworkspace-login-exists"))),
        }
    }
    if job.stop.is_set() {
        return None;
    }
    if job.is_first {
        return Some(account::create_with_session_now(store, job.now, account::SESSION_MAX_SECONDS));
    }
    let made = account::create_beside_now(store, job.now, account::SESSION_MAX_SECONDS);
    if let Ok((signed, _)) = &made {
        job.entry = account::own_entry(&signed.key_id);
        job.dir = azworkspace_core::accounts_here::folder_of(&job.home, &signed.key_id);
    }
    Some(made)
}

/// Runs `job`. Blocking: a worker calls it (the system may ask the person for the key on the way).
pub(crate) fn run(mut job: Job, limits: &Limits) -> Answer {
    let why = Why::default();
    let keys = |keyring: &Arc<dyn KeyringStore>| crate::ws_keystore::KeyringKeys::noting(keyring.clone(), why.clone());
    let (what, id) = (if job.doing == Doing::Create { "create" } else { "log in" }, job.file.as_ref().map(|file| file.key_id().to_string()).unwrap_or_default());
    finish_removals(&job, limits);
    if job.doing == Doing::LogIn && job.recover.is_none() {
        if let Some(quiet) = &job.quiet {
            if keys(quiet).get(account::ACCOUNT_KEY_NAME).as_ref().is_err_and(is_unread) {
                log::note(&job.home, what, &id, &format!("the quiet read of the key: {}; the system has to ask", why.take().unwrap_or_default()));
                return Answer { asks: true, ..Answer::refused(&job, Words::new("azworkspace-login-not-read"), None) };
            }
        }
    }
    std::thread::sleep(job.pause);
    if job.stop.is_set() {
        return Answer::refused(&job, Words::new("azworkspace-login-not-read"), None);
    }
    let mut said = None;
    if let Some((code, ways)) = job.recover.take() {
        let mut refusal = Words::new("azworkspace-recovery-none-here");
        let mut found = None;
        for way in ways {
            match crate::ws_recovery::restore(&job.home, &way.dir, &code, &way.keyrings) {
                Ok(words) => {
                    found = Some((words, way));
                    break;
                }
                Err(words) => refusal = words,
            }
        }
        let Some((words, way)) = found else {
            log::note(&job.home, "recovery code", &id, &refusal.key);
            let detail = Some(format!("recovery code: {}", refusal.key));
            // the entry of the account's key was refused: that is said as at every other login
            let is_account = is_unread(&refusal) && matches!(refusal.get("name"), Some(account::ACCOUNT_KEY_NAME | crate::ws_recovery::NEWEST));
            return Answer::refused(&job, if is_account { Words::new("azworkspace-login-not-read") } else { refusal }, detail);
        };
        said = words;
        (job.dir, job.entry, job.keyring, job.quiet) = (way.dir, way.entry, way.keyrings.shared, way.quiet);
        // The file that is here may be of the account that was made because the key was gone.
        job.file = None;
    }
    let store = keys(&job.keyring);
    let quiet = keys(job.quiet.as_ref().unwrap_or(&job.keyring));
    let result = match job.doing {
        Doing::Create => match create(&mut job, &store, &quiet) {
            Some(result) => result,
            None => return Answer::refused(&job, Words::new("azworkspace-login-not-read"), None),
        },
        Doing::LogIn => match account::log_in_with_session_now(&store, job.file.as_ref(), job.now, account::SESSION_MAX_SECONDS) {
            // The account file of another workspace, or of an account that this one does not know: the key that is here counts.
            Err(words) if job.any_account && words.key == "azworkspace-login-other-key" => {
                job.file = None;
                account::log_in_with_session_now(&store, None, job.now, account::SESSION_MAX_SECONDS)
            }
            result => result,
        },
    };
    let refused = result.as_ref().err().map(|words| format!("{}{}", words.key, why.take().map(|why| format!(", {why}")).unwrap_or_default()));
    // of the person's own words for it: the key could not be read, or it is gone
    let result = result.map_err(|words| match words.key.as_ref() {
        "azworkspace-key-store-failed" if job.doing == Doing::Create => Words::new("azworkspace-login-not-kept"),
        "azworkspace-key-store-failed" => Words::new("azworkspace-login-not-read"),
        "azworkspace-login-no-key" if job.file.is_some() => Words::new("azworkspace-login-key-gone"),
        "azworkspace-login-failed" if words.get("why") == Some("key-bad") => Words::new("azworkspace-login-key-bad"),
        _ => words,
    });
    // the public half is written when it is new, or when the file of the device was lost
    let result = result.and_then(|(signed, session)| {
        // an account that was made is noted also when nobody waits any more: its key is in the keyring
        if signed.made || (!job.stop.is_set() && account::load_file(&job.dir).as_ref() != Some(&signed.file)) {
            let _it_is_said_below = std::fs::create_dir_all(&job.dir);
            account::save_file(&job.dir, &signed.file, limits)?;
        }
        let expires_at = session.expires_at;
        if !job.stop.is_set() {
            // the next start opens signed in until expiry; a marker that cannot be written only means the login is shown again
            let _ = account::save_session(&job.dir, &session, limits);
        }
        Ok((signed, expires_at))
    });
    let detail = refused.or_else(|| result.as_ref().err().map(|words| words.key.to_string())).map(|why| format!("{what}: {why}"));
    log::note(&job.home, what, result.as_ref().map_or(id.as_str(), |(signed, _)| signed.key_id.as_str()), detail.as_deref().unwrap_or("done"));
    let accounts = result.as_ref().ok().map(|(signed, _)| crate::ws_accounts::signed_in(&job, signed, limits));
    let proof = match result.as_ref().map(|_| crate::ws_recovery::Proof::of(&store_of(&job), &quiet)) {
        Ok(Ok(proof)) => Some(proof),
        // He is signed in, and no key is copied for the recovery code in this run: he hears why.
        Ok(Err(words)) => {
            said = said.or(Some(words));
            None
        }
        Err(_) => None,
    };
    Answer { doing: job.doing, result, proof, said, asks: false, accounts, dir: job.dir.clone(), detail, stop: job.stop.clone() }
}

/// The keys of the account that signed in: a new one beside the others has an entry that the keyring of the job does not know.
fn store_of(job: &Job) -> crate::ws_keystore::KeyringKeys {
    let keyring = if job.doing == Doing::Create && !job.is_first { crate::ws_keystore::OfAccount::new(job.keyring.clone(), &job.entry) } else { job.keyring.clone() };
    crate::ws_keystore::KeyringKeys::new(keyring)
}

/// Puts an answer into the screen.
pub(crate) fn apply(st: &mut LoginUi, answer: Answer) -> Vec<LoginCmd> {
    if let Some(accounts) = answer.accounts {
        st.accounts = accounts;
    }
    st.wait.is_over();
    st.detail = answer.detail;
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
