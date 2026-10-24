//! The Setup page's calls of the azctl library: each a typed function of `azctl::api` that
//! answers azctl's own struct or action document, no JSON in between. A call travels as words
//! (`setup <what> ...`) only inside AzCtl: the runner reads them back ([`SetupCall::of_args`]) to
//! pick the call, the plan's words become the run's (`--dry-run` to `--yes`), and the E2E's fake
//! gets them as a command line. A secret never is one of the words: it comes as the run's
//! variable [`azctl::api::SECRET_VAR`].

use azctl::api::{self, Failure};
use serde_json::Value;

use crate::runner::Answer;

/// A call of the Setup page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SetupCall {
    /// What the environment has set up (`api::setup_status`): it changes nothing.
    Status,
}

/// What a setup call that is no change answered (a change answers an action document).
#[derive(Debug, Clone, PartialEq)]
pub enum SetupBody {
    Status(api::SetupDoc),
}

/// The words after `setup` as a map of `--name value` and lone switches; none when a word is
/// neither (the call stays unknown then).
struct Flags<'a> {
    values: Vec<(&'a str, &'a str)>,
    switches: Vec<&'a str>,
}

impl<'a> Flags<'a> {
    fn of(words: &[&'a str], values: &[&str], switches: &[&str]) -> Option<Flags<'a>> {
        let mut f = Flags { values: Vec::new(), switches: Vec::new() };
        let mut rest = words.iter().copied();
        while let Some(w) = rest.next() {
            if values.contains(&w) {
                f.values.push((w, rest.next()?));
            } else if switches.contains(&w) {
                f.switches.push(w);
            } else {
                return None;
            }
        }
        Some(f)
    }

    fn value(&self, name: &str) -> Option<&'a str> {
        self.values.iter().find(|(n, _)| *n == name).map(|(_, v)| *v)
    }

    fn has(&self, name: &str) -> bool {
        self.switches.contains(&name)
    }

    /// A plan (`--dry-run`) or the run after the confirm (`--yes`); none with both or neither:
    /// a change never runs without one of them.
    fn dry_run(&self) -> Option<bool> {
        match (self.has("--dry-run"), self.has("--yes")) {
            (true, false) => Some(true),
            (false, true) => Some(false),
            _ => None,
        }
    }
}

/// `items` as owned words.
fn owned(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

impl SetupCall {
    /// The call the words after `setup` name, if any.
    #[must_use]
    pub fn of_args(words: &[&str]) -> Option<SetupCall> {
        match words {
            ["status"] => Some(SetupCall::Status),
            _ => None,
        }
    }

    /// Its words, `setup` first (what the E2E's fake runs, what the markers name).
    #[must_use]
    pub fn args(&self) -> Vec<String> {
        match self {
            SetupCall::Status => owned(&["setup", "status"]),
        }
    }

    /// The command path its document's envelope names.
    #[must_use]
    pub fn command(&self) -> &'static str {
        match self {
            SetupCall::Status => "setup status",
        }
    }

    /// The call on the library, as one run with `io` on `env`.
    ///
    /// # Errors
    /// The library's failure (its kind and words).
    pub fn run(&self, io: azctl::Io, env: Option<&str>) -> Result<Answer, Failure> {
        match self {
            SetupCall::Status => {
                api::setup_status(io, env).map(|d| Answer::Setup(Box::new(SetupBody::Status(d))))
            }
        }
    }
}

/// Whether `command` is a setup call's document that is no action.
#[must_use]
pub fn handles(command: &str) -> bool {
    matches!(command, "setup status")
}

/// The document of `command` (the E2E's fake prints them) as the typed call answers it.
///
/// # Errors
/// A document that does not read as the call's struct.
pub fn read_body(command: &str, v: Value) -> Result<SetupBody, String> {
    match command {
        "setup status" => serde_json::from_value(v).map(SetupBody::Status).map_err(|e| e.to_string()),
        other => Err(format!("{other} is no setup document")),
    }
}
