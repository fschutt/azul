//! How the app and the SQL relay of a site stand, as two small text files in `state/` (`app.txt`, `relay.txt`): the loop of the site
//! writes them, `azproxy status` and `site list` read them. A file is written only when what it says changes, so `since` is the moment
//! the service came into the state it is in.

use std::path::Path;

use azdrive_cli::tools::{exit::Failure, perm};
use serde_json::{json, Value};

use crate::{
    app_database::Address,
    app_jobs::{self, JobState, Weight},
    firstrun::Outcome,
    store::Store,
    strict::Lines,
};

pub const HEADER: &str = "azproxy-service 1";
/// The most characters of a note.
const MOST_NOTE: usize = 500;

/// The state of one service of a site.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Word {
    /// It answers.
    Ready,
    /// It was started and does not answer yet.
    Starting,
    /// It waits for its setup: no visitor reaches it ([`crate::firstrun`]).
    Unset,
    /// It is closed, since its database does not say now whether it is set up.
    NotSaid,
    /// It is not started: the secrets that the note names are not set. It starts by itself when they are.
    NoSecret,
    /// It does not answer; the note says why, and the proxy tries again by itself.
    Failed,
}

impl Word {
    #[must_use]
    pub const fn text(self) -> &'static str {
        match self {
            Word::Ready => "ready",
            Word::Starting => "starting",
            Word::Unset => "unset",
            Word::NotSaid => "not-said",
            Word::NoSecret => "no-secret",
            Word::Failed => "failed",
        }
    }

    pub(crate) fn from_text(text: &str) -> Option<Word> {
        [Word::Ready, Word::Starting, Word::Unset, Word::NotSaid, Word::NoSecret, Word::Failed].into_iter().find(|word| word.text() == text)
    }
}

/// What is known about one service of a site.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServiceState {
    /// When it came into this state, seconds since 1970.
    pub since: u64,
    pub word: Word,
    /// The version of the site it belongs to; 0 for a service that has none.
    pub version: u64,
    /// One sentence without a secret; for [`Word::NoSecret`] the names of the secrets, with a comma between two.
    pub note: String,
}

impl ServiceState {
    #[must_use]
    pub fn new(since: u64, word: Word, version: u64, note: &str) -> ServiceState {
        let clean: String = note.chars().map(|c| if c.is_control() { ' ' } else { c }).take(MOST_NOTE).collect();
        ServiceState { since, word, version, note: clean.trim().to_string() }
    }

    /// The names of the secrets that are not set.
    #[must_use]
    pub fn unset_secrets(&self) -> Vec<String> {
        match self.word {
            Word::NoSecret => self.note.split(", ").map(str::to_string).collect(),
            Word::Ready | Word::Starting | Word::Unset | Word::NotSaid | Word::Failed => Vec::new(),
        }
    }

    /// The note as a sentence.
    #[must_use]
    pub fn said(&self) -> String {
        match self.unset_secrets().len() {
            0 => self.note.clone(),
            1 => format!("{} is not set", self.note),
            _ => format!("{} are not set", self.note),
        }
    }

    #[must_use]
    pub fn to_text(&self) -> String {
        format!("{HEADER}\nsince {}\nstate {}\nversion {}\nnote {}\n", self.since, self.word.text(), self.version, if self.note.is_empty() { "-" } else { &self.note })
    }

    /// # Errors
    ///
    /// A config failure (78) for a file that is not one of these.
    pub fn parse(text: &str) -> Result<ServiceState, Failure> {
        let mut lines = Lines::new("the state of a service", text, HEADER)?;
        let bad = || Failure::config("file-line", "the state of a service has a value that is not what its line holds");
        let since = lines.line("since")?.parse().map_err(|_| bad())?;
        let word = Word::from_text(lines.line("state")?).ok_or_else(bad)?;
        let version = lines.line("version")?.parse().map_err(|_| bad())?;
        let note = match lines.line("note")? {
            "-" => String::new(),
            note => note.to_string(),
        };
        lines.end()?;
        Ok(ServiceState { since, word, version, note })
    }

    /// The file `path`; `None` when there is none or it is damaged (the next look writes it again).
    #[must_use]
    pub fn load(path: &Path) -> Option<ServiceState> {
        ServiceState::parse(&Store::read_text(path).ok()?).ok()
    }

    /// Writes the file when it says something else; the old `since` stays while the state is the same.
    ///
    /// # Errors
    ///
    /// An IO failure (74).
    pub fn note_in(&self, path: &Path) -> Result<(), Failure> {
        let have = ServiceState::load(path);
        if have.as_ref().is_some_and(|have| have.word == self.word && have.version == self.version && have.note == self.note) {
            return Ok(());
        }
        let since = have.filter(|have| have.word == self.word && have.version == self.version).map_or(self.since, |have| have.since);
        perm::write_file(path, ServiceState { since, ..self.clone() }.to_text().as_bytes(), 0o600, true)
    }

    #[must_use]
    pub fn to_json(&self) -> Value {
        json!({ "state": self.word.text(), "since": self.since, "version": self.version, "note": self.note })
    }

    /// Reads what [`ServiceState::to_json`] wrote.
    #[must_use]
    pub fn from_json(value: &Value) -> Option<ServiceState> {
        Some(ServiceState::new(value.get("since")?.as_u64()?, Word::from_text(value.get("state")?.as_str()?)?, value.get("version").and_then(Value::as_u64).unwrap_or(0), value.get("note").and_then(Value::as_str).unwrap_or("")))
    }
}

/// The services of a site; `None` for one that the site does not have.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Services {
    /// The app of a site of the kind wasix.
    pub app: Option<ServiceState>,
    /// The SQL relay.
    pub relay: Option<ServiceState>,
    /// The sign-in: the note is the mode, the version the serial of the settings. A site without settings has none.
    pub access: Option<ServiceState>,
    /// The server functions.
    pub functions: Option<ServiceState>,
    /// The jobs of the app; none for an app without jobs.
    pub jobs: Vec<JobState>,
    /// What else is wrong at the site, each in the sentence of the server that has it.
    pub site: Vec<String>,
    /// The last one-off order: the setup of the site, or a new password.
    pub setup: Option<Outcome>,
    /// What the site does with its database, as its own file says it. The list of the sites fills it in: it is no state of a service.
    pub database: crate::app_database::Need,
    /// Which kinds of database the site can use, from the same place.
    pub databases: crate::app_database::Kinds,
}

/// The most of these sentences that are read from another server.
const MOST_SENTENCES: usize = 20;

impl Services {
    #[must_use]
    pub fn load(store: &Store, now: u64) -> Services {
        // A database address counts from the moment it is set, also while no proxy runs that would write how its relay stands.
        let set = || match crate::app_database::address_of(store, &store.site_name()?) {
            Address::Known => Some(ServiceState::new(now, Word::Starting, 0, "the database address is set")),
            Address::Unreadable => Some(ServiceState::new(now, Word::Failed, 0, "the file with the database address cannot be read")),
            Address::Missing => None,
        };
        let (jobs, site) = match app_jobs::load(&store.jobs_state_file()) {
            Ok(jobs) => (jobs, Vec::new()),
            Err(failure) => (Vec::new(), vec![format!("how the jobs of the app stand cannot be read: {}", failure.message)]),
        };
        Services { app: ServiceState::load(&store.app_state_file()), relay: ServiceState::load(&store.relay_state_file()).or_else(set), access: ServiceState::load(&store.access_state_file()), functions: ServiceState::load(&store.functions_state_file()), setup: Outcome::load(store), jobs, site, database: crate::app_database::Need::default(), databases: crate::app_database::Kinds::default() }
    }

    /// The jobs whose last run asks for somebody to look.
    pub fn troubled_jobs(&self) -> impl Iterator<Item = &JobState> {
        self.jobs.iter().filter(|job| job.end.weight() == Weight::Trouble)
    }

    /// Each service and each job that failed, as a sentence for the problem of the site `host`.
    #[must_use]
    pub fn problems(&self, host: &str) -> Vec<String> {
        let say = |name: &str, state: &Option<ServiceState>| state.as_ref().filter(|state| state.word == Word::Failed).map(|state| format!("{name}: {}", state.note));
        let closed = self.app.as_ref().and_then(|state| match state.word {
            Word::Unset => Some(format!("not set up, and closed until it is: {}", state.note)),
            Word::NotSaid => Some(format!("closed, since its database does not say whether it is set up: {}", state.note)),
            Word::NoSecret => {
                let set: Vec<String> = state.unset_secrets().iter().map(|name| format!("azproxy set --site {host} --secret {name}")).collect();
                Some(format!("the app is not started: {} ({})", state.said(), set.join("; ")))
            }
            Word::Ready | Word::Starting | Word::Failed => None,
        });
        closed.into_iter().chain(say("the app does not answer", &self.app)).chain(say("the database", &self.relay)).chain(say("the site is closed", &self.access)).chain(say("the server functions", &self.functions)).chain(self.troubled_jobs().map(|job| format!("the job {}: {}", job.name, job.sentence()))).collect()
    }

    #[must_use]
    pub fn to_json(&self) -> Value {
        json!({ "app": self.app.as_ref().map(ServiceState::to_json), "relay": self.relay.as_ref().map(ServiceState::to_json), "access": self.access.as_ref().map(ServiceState::to_json), "functions": self.functions.as_ref().map(ServiceState::to_json), "setup": self.setup.as_ref().map(Outcome::to_json), "jobs": self.jobs.iter().map(JobState::to_json).collect::<Vec<_>>(), "site": self.site, "database": self.database.word(), "databases": self.databases.to_json() })
    }

    /// Reads what [`Services::to_json`] wrote; nothing from a proxy of an earlier version.
    #[must_use]
    pub fn from_json(value: Option<&Value>) -> Services {
        let one = |name: &str| value.and_then(|value| value.get(name)).and_then(ServiceState::from_json);
        Services { app: one("app"), relay: one("relay"), access: one("access"), functions: one("functions"), setup: value.and_then(|value| value.get("setup")).and_then(Outcome::from_json), jobs: app_jobs::rows_of(value.and_then(|value| value.get("jobs"))), site: sentences(value.and_then(|value| value.get("site"))), database: crate::app_database::Need::of_word(value.and_then(|value| value.get("database")).and_then(Value::as_str)), databases: crate::app_database::Kinds::from_json(value.and_then(|value| value.get("databases"))) }
    }
}

fn sentences(list: Option<&Value>) -> Vec<String> {
    let short = |text: &str| text.chars().filter(|c| !c.is_control()).take(MOST_NOTE).collect::<String>();
    list.and_then(Value::as_array).map(|list| list.iter().take(MOST_SENTENCES).filter_map(Value::as_str).map(short).collect()).unwrap_or_default()
}

#[cfg(test)]
#[path = "service_state_test.rs"]
mod tests;
