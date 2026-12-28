//! What a test found, and the comparison of two tests: only what worked before the update and does not work after it counts against the update.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// The most findings that are kept, and the most characters of a reason.
pub const MOST_FINDINGS: usize = 1_000;
pub const MOST_WHY: usize = 300;

/// What one test found.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[must_use]
pub enum Finding {
    /// It does what it should.
    Works,
    /// A page answered.
    Page { status: u16, bytes: u64 },
    /// It does not work.
    Bad(String),
    /// Nobody looked: why.
    NotTested(String),
}

/// How a page may differ: a status of this group stays in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Group {
    /// A page or a redirect.
    Shown,
    /// An answer that is not for this visitor (401, 403, 404).
    Refused,
    /// An error of the server, or no HTTP status at all.
    Error,
}

fn group(status: u16) -> Group {
    match status {
        200..=399 => Group::Shown,
        400..=499 => Group::Refused,
        _ => Group::Error,
    }
}

/// `text` without control characters, at most [`MOST_WHY`] characters of it.
#[must_use]
pub fn short(text: &str) -> String {
    text.trim().chars().map(|c| if c.is_control() { ' ' } else { c }).take(MOST_WHY).collect()
}

impl Finding {
    /// `Ok` is [`Finding::Works`], an error is [`Finding::Bad`] with its words.
    pub fn of<E: std::fmt::Display>(result: Result<(), E>) -> Finding {
        match result {
            Ok(()) => Finding::Works,
            Err(why) => Finding::Bad(short(&why.to_string())),
        }
    }
}

/// What a round of tests found, by the name of the test.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Findings(BTreeMap<String, Finding>);

impl Findings {
    /// Notes a finding. Over [`MOST_FINDINGS`] names a new one is left out, and [`Findings::is_full`] says so.
    pub fn note(&mut self, name: &str, finding: Finding) {
        let name = short(name);
        if self.0.len() < MOST_FINDINGS || self.0.contains_key(&name) {
            self.0.insert(name, finding);
        }
    }

    #[must_use]
    pub fn is_full(&self) -> bool {
        self.0.len() >= MOST_FINDINGS
    }

    #[must_use]
    pub fn get(&self, name: &str) -> Option<&Finding> {
        self.0.get(name)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &Finding)> {
        self.0.iter().map(|(name, finding)| (name.as_str(), finding))
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// How a test is worse than before.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum How {
    /// It worked, and does not: why.
    Broke(String),
    /// The page had one status and has another one.
    Status { before: u16, after: u16 },
    /// The page lost more than a quarter of its length.
    Shorter { before: u64, after: u64 },
    /// The test did not come back with an answer at all.
    Gone,
}

/// A test that is worse than before.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Worse {
    pub name: String,
    pub how: How,
}

impl std::fmt::Display for Worse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let name = &self.name;
        match &self.how {
            How::Broke(why) => write!(f, "{name}: {why}"),
            How::Status { before, after } => write!(f, "{name}: status {after}, it was {before}"),
            How::Shorter { before, after } => write!(f, "{name}: {after} bytes, it was {before}"),
            How::Gone => write!(f, "{name}: no answer to the test"),
        }
    }
}

/// Two rounds of tests beside each other.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[must_use]
pub struct Comparison {
    /// It worked before and does not now: these count against the update.
    pub worse: Vec<Worse>,
    /// It did not work before either. The update is not to blame.
    pub bad_before: Vec<String>,
    /// Nobody looked before or after, with the reason: not known, never good.
    pub not_tested: Vec<(String, String)>,
    /// It works as before.
    pub good: usize,
}

/// Compares the tests after an update with the ones before it.
pub fn compare(before: &Findings, after: &Findings) -> Comparison {
    let mut out = Comparison::default();
    for (name, was) in before.iter() {
        let worse = |how: How| Worse { name: name.to_string(), how };
        match (was, after.get(name)) {
            (Finding::Bad(_), None | Some(Finding::Bad(_) | Finding::NotTested(_))) => out.bad_before.push(name.to_string()),
            // it did not work, and does now
            (Finding::Bad(_), Some(Finding::Works | Finding::Page { .. })) => out.good += 1,
            (Finding::NotTested(why), None) | (Finding::NotTested(_) | Finding::Works | Finding::Page { .. }, Some(Finding::NotTested(why))) => {
                out.not_tested.push((name.to_string(), why.clone()));
            }
            // nobody looked before, so nobody knows whose fault it is
            (Finding::NotTested(why), Some(Finding::Bad(_))) => out.not_tested.push((name.to_string(), why.clone())),
            (Finding::NotTested(_), Some(Finding::Works | Finding::Page { .. })) => out.good += 1,
            (Finding::Works | Finding::Page { .. }, None) => out.worse.push(worse(How::Gone)),
            (Finding::Works | Finding::Page { .. }, Some(Finding::Bad(why))) => out.worse.push(worse(How::Broke(why.clone()))),
            (Finding::Works, Some(Finding::Works | Finding::Page { .. })) | (Finding::Page { .. }, Some(Finding::Works)) => out.good += 1,
            (Finding::Page { status: before, bytes: had }, Some(Finding::Page { status: after, bytes: has })) => match (group(*before), group(*after)) {
                // an error page is bad already, whatever comes now
                (Group::Error, Group::Error) => out.bad_before.push(name.to_string()),
                (Group::Error, Group::Shown | Group::Refused) => out.good += 1,
                (Group::Shown, Group::Shown) if has.saturating_mul(4) < had.saturating_mul(3) => out.worse.push(worse(How::Shorter { before: *had, after: *has })),
                (Group::Shown, Group::Shown) | (Group::Refused, Group::Refused) => out.good += 1,
                (Group::Shown, Group::Refused | Group::Error) | (Group::Refused, Group::Shown | Group::Error) => out.worse.push(worse(How::Status { before: *before, after: *after })),
            },
        }
    }
    // a test that is there only now: nobody looked before
    for (name, now) in after.iter().filter(|(name, _)| before.get(name).is_none()) {
        match now {
            Finding::Works | Finding::Page { .. } => out.good += 1,
            Finding::Bad(why) | Finding::NotTested(why) => out.not_tested.push((name.to_string(), why.clone())),
        }
    }
    out
}

#[cfg(test)]
#[path = "check_test.rs"]
mod tests;
