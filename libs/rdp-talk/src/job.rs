//! Who signs in, and what the server has to do.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use zeroize::Zeroizing;

/// The longest line of PowerShell, in bytes.
const MOST_LINE: usize = 4096;
/// The longest password that Windows takes, in signs.
const MOST_PASSWORD: usize = 127;

/// A password. It is wiped from the memory after use, and is never printed.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Password(Zeroizing<String>);

impl Password {
    #[must_use]
    pub fn new(text: &str) -> Password {
        Password(Zeroizing::new(text.to_string()))
    }

    /// The text itself, for the one place that needs it.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Password {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Password(..)")
    }
}

impl Serialize for Password {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for Password {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Password, D::Error> {
        String::deserialize(deserializer).map(|text| Password(Zeroizing::new(text)))
    }
}

/// Who signs in.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Account {
    pub user: String,
    /// The domain of the account, when it is none of the server itself.
    pub domain: Option<String>,
    pub password: Password,
}

/// What the server has to do.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Wanted", into = "Wanted")]
pub struct Job {
    line: String,
    new_password: Option<Password>,
    seconds: u32,
}

/// A job in a line, before anybody looked at it.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Wanted {
    line: String,
    new_password: Option<Password>,
    seconds: u32,
}

/// Why a [`Job`] is none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoJob {
    /// The line is empty, longer than 4096 bytes, or has a line break in it.
    Line,
    /// The new password is empty, longer than 127 signs, or has a control sign in it.
    Password,
}

impl std::fmt::Display for NoJob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            NoJob::Line => "the line is empty, too long, or more than one",
            NoJob::Password => "the new password is empty, too long, or has a control sign in it",
        })
    }
}

impl Job {
    /// `line` is one line of PowerShell and runs with the rights of the administrator. `new_password` is another password for the account that signs in, set
    /// before the line runs. After `seconds` the line is ended.
    ///
    /// # Errors
    ///
    /// [`NoJob`]: what the server could not take.
    pub fn new(line: &str, new_password: Option<Password>, seconds: u32) -> Result<Job, NoJob> {
        if line.trim().is_empty() || line.len() > MOST_LINE || line.chars().any(char::is_control) {
            return Err(NoJob::Line);
        }
        let good = |new: &Password| !new.expose().is_empty() && new.expose().chars().count() <= MOST_PASSWORD && !new.expose().chars().any(char::is_control);
        if !new_password.as_ref().is_none_or(good) {
            return Err(NoJob::Password);
        }
        Ok(Job { line: line.to_string(), new_password, seconds })
    }

    #[must_use]
    pub fn line(&self) -> &str {
        &self.line
    }

    #[must_use]
    pub fn new_password(&self) -> Option<&Password> {
        self.new_password.as_ref()
    }

    /// How long the line may run.
    #[must_use]
    pub fn seconds(&self) -> u32 {
        self.seconds
    }
}

impl TryFrom<Wanted> for Job {
    type Error = NoJob;

    fn try_from(wanted: Wanted) -> Result<Job, NoJob> {
        Job::new(&wanted.line, wanted.new_password, wanted.seconds)
    }
}

impl From<Job> for Wanted {
    fn from(job: Job) -> Wanted {
        Wanted { line: job.line, new_password: job.new_password, seconds: job.seconds }
    }
}

#[cfg(test)]
#[path = "job_test.rs"]
mod tests;
