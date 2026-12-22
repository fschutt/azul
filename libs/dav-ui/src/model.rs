//! What the accounts page knows: the form of a new account and its steps, how each account is, and when it is
//! synced next. No azul types and no clock of its own.

use std::collections::BTreeMap;

use azlin_dav::{
    account::Account,
    client::DavError,
    discover::{wants_app_password, DiscoverError, Found, Question},
    http::NetError,
    round::{pause, Problem, Round},
    url::UrlError,
};
use azul_appkit::phrase::{Phrase, Text};

/// Seconds between two syncs that go by themselves.
pub const EVERY_SECS: u64 = 15 * 60;
/// Seconds after a change here until it is sent.
pub const AFTER_CHANGE_SECS: u64 = 3;

/// What the form shows below its fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trouble {
    NotAnAddress,
    BadServer,
    NotEncrypted,
    NotOffered(&'static str),
    /// May the password go to this host? The person says yes or no.
    OtherHost(String),
    /// May this host be reached with its older encryption?
    OldEncryption(String),
    Nothing,
    NoServer(String),
    Login,
    LoginKind(String),
    Certificate,
    Offline,
    Busy,
    Twice,
    Keyring,
    Disk(String),
    Strange(String),
}

impl From<&DiscoverError> for Trouble {
    fn from(e: &DiscoverError) -> Trouble {
        match e {
            DiscoverError::NotAnAddress => Trouble::NotAnAddress,
            DiscoverError::BadServer(UrlError::NotEncrypted) => Trouble::NotEncrypted,
            DiscoverError::BadServer(_) => Trouble::BadServer,
            DiscoverError::NotOffered(who) => Trouble::NotOffered(who),
            DiscoverError::OtherHost(host) => Trouble::OtherHost(host.clone()),
            DiscoverError::Nothing => Trouble::Nothing,
            DiscoverError::NoServer(domain) => Trouble::NoServer(domain.clone()),
            DiscoverError::Dav(DavError::Login) => Trouble::Login,
            DiscoverError::Dav(DavError::LoginKind(kind)) => Trouble::LoginKind(kind.clone()),
            DiscoverError::Dav(DavError::Net(NetError::OldEncryption(host))) => Trouble::OldEncryption(host.clone()),
            DiscoverError::Dav(DavError::Net(NetError::Certificate(_))) => Trouble::Certificate,
            DiscoverError::Dav(DavError::Net(NetError::Offline(_) | NetError::Timeout)) => Trouble::Offline,
            DiscoverError::Dav(DavError::Busy(_) | DavError::Server(_)) => Trouble::Busy,
            DiscoverError::Dav(e) => Trouble::Strange(e.to_string()),
        }
    }
}

impl Trouble {
    /// The words.
    #[must_use]
    pub fn words(&self) -> Text {
        let plain = |key: &str| Text::key(key);
        let with = |key: &str, name: &str, value: &str| Text::from(Phrase::new(key).arg(name, value));
        match self {
            Trouble::NotAnAddress => plain("azdav-trouble-address"),
            Trouble::BadServer => plain("azdav-trouble-server"),
            Trouble::NotEncrypted => plain("azdav-trouble-not-encrypted"),
            Trouble::NotOffered(who) => with("azdav-trouble-not-offered", "name", who),
            Trouble::OtherHost(host) => with("azdav-trouble-other-host", "host", host),
            Trouble::OldEncryption(host) => with("azdav-trouble-old-encryption", "host", host),
            Trouble::Nothing => plain("azdav-trouble-nothing"),
            Trouble::NoServer(domain) => with("azdav-trouble-no-server", "domain", domain),
            Trouble::Login => plain("azdav-trouble-login"),
            Trouble::LoginKind(kind) => with("azdav-trouble-login-kind", "kind", kind),
            Trouble::Certificate => plain("azdav-trouble-certificate"),
            Trouble::Offline => plain("azdav-trouble-offline"),
            Trouble::Busy => plain("azdav-trouble-busy"),
            Trouble::Twice => plain("azdav-trouble-twice"),
            Trouble::Keyring => plain("azdav-trouble-keyring"),
            Trouble::Disk(why) => with("azdav-state-disk", "why", why),
            Trouble::Strange(why) => with("azdav-trouble-strange", "why", why),
        }
    }
}

/// The words of a problem of a sync.
#[must_use]
pub fn problem_words(problem: &Problem) -> Text {
    let plain = |key: &str| Text::key(key);
    match problem {
        Problem::Offline => plain("azdav-state-offline"),
        Problem::Login => plain("azdav-state-login"),
        Problem::LoginKind(kind) => Trouble::LoginKind(kind.clone()).words(),
        Problem::Keyring => plain("azdav-state-keyring"),
        Problem::Certificate(_) => plain("azdav-trouble-certificate"),
        Problem::OldEncryption(host) => Trouble::OldEncryption(host.clone()).words(),
        Problem::OtherHost(host) => Text::from(Phrase::new("azdav-state-other-host").arg("host", host.as_str())),
        Problem::Gone => plain("azdav-state-gone"),
        Problem::Busy => plain("azdav-state-busy"),
        Problem::Strange(why) => Trouble::Strange(why.clone()).words(),
        Problem::Disk(why) => Text::from(Phrase::new("azdav-state-disk").arg("why", why.as_str())),
        Problem::Running => plain("azdav-state-running"),
    }
}

/// The form of a new account.
#[derive(Clone, Default)]
pub struct Form {
    pub address: String,
    pub password: String,
    pub server: String,
    /// The search, or the saving, runs.
    pub busy: bool,
    pub trouble: Option<Trouble>,
    /// What the person said yes to.
    pub approved: Vec<String>,
    pub older_encryption: Vec<String>,
    /// The account that was found, and what of it is ticked.
    pub found: Option<(Found, Vec<bool>)>,
    /// The search that runs for what is in the fields; the answer to any other one is no answer.
    pub(crate) search: Option<u64>,
    /// When the last search ended.
    pub(crate) asked: Option<std::time::Instant>,
}

impl std::fmt::Debug for Form {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Form").field("address", &self.address).field("trouble", &self.trouble).finish_non_exhaustive()
    }
}

impl Form {
    /// The search with what is in the form.
    #[must_use]
    pub fn question(&self) -> Question {
        Question {
            address: self.address.clone(),
            password: self.password.clone(),
            server: Some(self.server.trim().to_string()).filter(|s| !s.is_empty()),
            approved: self.approved.clone(),
        }
    }

    /// Whether the form asks a question since a moment only: a click now was meant for the button that was in its place.
    pub(crate) fn asks_since_a_moment(&self) -> bool {
        let asks = matches!(self.trouble, Some(Trouble::OtherHost(_) | Trouble::OldEncryption(_)));
        asks && self.asked.is_some_and(|at| at.elapsed() < std::time::Duration::from_millis(700))
    }

    /// The person said yes to the question the form asks; `false` when it asks none.
    pub fn say_yes(&mut self) -> bool {
        match self.trouble.take() {
            Some(Trouble::OtherHost(host)) => self.approved.push(host),
            Some(Trouble::OldEncryption(host)) => self.older_encryption.push(host),
            other => {
                self.trouble = other;
                return false;
            }
        }
        true
    }

    /// A field was changed: what was said about the old words does not count any more.
    pub fn typed(&mut self) {
        self.search = None;
        self.busy = false;
        self.trouble = None;
        self.approved.clear();
        self.older_encryption.clear();
    }

    /// The provider that wants a password made for this app.
    #[must_use]
    pub fn app_password(&self) -> Option<&'static str> {
        wants_app_password(self.address.trim())
    }

    /// The search `search` begins.
    pub fn begins(&mut self, search: u64) {
        self.search = Some(search);
        self.busy = true;
        self.trouble = None;
    }

    /// The search `search` ended.
    pub fn searched(&mut self, search: u64, result: Result<Found, DiscoverError>) {
        if self.search != Some(search) {
            return; // the person corrected the address or the password meanwhile, or began anew
        }
        self.search = None;
        self.busy = false;
        match result {
            Ok(found) => {
                let ticked = found.collections.iter().map(|(_, about)| !about.shared).collect();
                self.found = Some((found, ticked));
                self.trouble = None;
            }
            Err(e) => self.trouble = Some((&e).into()),
        }
    }
}

/// How an account is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Status {
    pub running: bool,
    pub problem: Option<Problem>,
    /// Rounds that failed one after the other.
    pub failures: u32,
    /// When it is synced next by itself (Unix time); `None`: not before the person asks.
    pub next: Option<u64>,
    /// Changes that wait to be sent, and those the server did not take.
    pub waiting: usize,
    pub refused: usize,
    /// Entries that cannot be read.
    pub unusable: usize,
    /// Entries of which both versions were kept, since the page was looked at.
    pub kept_both: usize,
    /// Since the start of the app nobody did anything that may ask the system for the password: no sync goes by itself yet.
    pub paused: bool,
    /// The person changed something: the next sync is theirs, and may ask the system for the password.
    pub changed: bool,
}

impl Status {
    /// The person changed what is synced, or how: it is done now.
    pub fn chosen_here(&mut self, now: u64) {
        self.changed = true;
        self.next = Some(now);
    }

    /// A sync begins: whether it is one of the person's, for a change they made.
    pub fn begins(&mut self) -> bool {
        self.running = true;
        self.paused = false;
        std::mem::take(&mut self.changed)
    }

    /// A round ended at `now`.
    pub fn ended(&mut self, round: &Round, now: u64) {
        self.running = false;
        self.problem = round.first_problem().cloned();
        self.kept_both += round.done.iter().map(|(_, r, _)| r.kept_both.len()).sum::<usize>();
        self.unusable = round.done.iter().map(|(_, r, _)| r.unusable).sum();
        let (failures, next) = match &self.problem {
            None => (0, Some(now + EVERY_SECS)),
            // another program is at it: soon again
            Some(Problem::Running) => (self.failures, Some(now + 60)),
            Some(Problem::Gone) => (0, Some(now + EVERY_SECS)),
            Some(p) if p.passes() => {
                let failures = self.failures.saturating_add(1);
                (failures, Some(now + pause(failures, round.wait).as_secs()))
            }
            // the person has to do something first
            Some(_) => (self.failures.saturating_add(1), None),
        };
        self.failures = failures;
        self.next = next;
    }

    /// Something was changed here at `now`: it is sent soon, unless the last try failed (then with the next).
    pub fn changed_here(&mut self, now: u64) {
        self.changed = true;
        if self.problem.is_none() {
            let soon = now + AFTER_CHANGE_SECS;
            self.next = Some(self.next.map_or(soon, |next| next.min(soon)));
        }
    }

    /// Whether it is time.
    #[must_use]
    pub fn due(&self, now: u64) -> bool {
        !self.running && self.next.is_some_and(|next| next <= now)
    }
}

/// A new password for an account that is here, while it is typed.
#[derive(Clone, Default)]
pub struct NewPassword {
    pub account: String,
    pub text: String,
}

impl std::fmt::Debug for NewPassword {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewPassword").field("account", &self.account).finish_non_exhaustive()
    }
}

/// The accounts and how they are.
#[derive(Debug, Default)]
pub struct Model {
    pub accounts: Vec<Account>,
    pub status: BTreeMap<String, Status>,
    pub form: Option<Form>,
    /// Counts the searches.
    pub(crate) searches: u64,
    /// The account whose removal is asked about.
    pub removing: Option<String>,
    /// The collection that is to go from this device though so many changes wait in it: account, collection, changes.
    pub unticking: Option<(String, String, usize)>,
    /// The person changed the password at the server: it is entered here, and what waits stays.
    pub password: Option<NewPassword>,
}

impl Model {
    /// The status of the account `id`, to change it.
    pub fn status(&mut self, id: &str) -> &mut Status {
        self.status.entry(id.to_string()).or_default()
    }

    /// The accounts were read again.
    pub fn read(&mut self, accounts: Vec<Account>) {
        self.status.retain(|id, _| accounts.iter().any(|a| a.id == *id));
        self.accounts = accounts;
    }

    /// The app has started, and the keyring is not open: every account waits for the person.
    pub fn pause(&mut self) {
        for account in &self.accounts {
            self.status.entry(account.id.clone()).or_default().paused = true;
        }
    }

    /// The accounts that are to be synced at `now`.
    #[must_use]
    pub fn due(&self, now: u64) -> Vec<String> {
        self.status.iter().filter(|(_, s)| s.due(now)).map(|(id, _)| id.clone()).collect()
    }
}

#[cfg(test)]
#[path = "model_test.rs"]
mod model_test;
