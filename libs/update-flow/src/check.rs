//! What a test found, and the comparison of two rounds of tests. A page that answered 200 before the update and 500 after it counts against the update. A
//! page that answered 500 both times is reported and lets the update go on.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// The most findings that are kept, and the most characters of a reason.
pub const MOST_FINDINGS: usize = 1_000;
pub const MOST_WHY: usize = 300;
/// The most facts that a round of tests keeps, and the most characters of one: a public key of 4096 bits is about 750.
pub const MOST_FACTS: usize = 100;
pub const MOST_FACT: usize = 4_096;

/// What one test found.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[must_use]
pub enum Finding {
    /// It does what it should.
    Works,
    /// A page answered.
    Page { status: u16, bytes: u64 },
    /// It failed: why.
    Bad(String),
    /// The test was skipped: why.
    NotTested(String),
}

/// How a page may differ: a status of this group stays in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Group {
    /// A page or a redirect.
    Shown,
    /// A refusal: 401, 403 or 404.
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

/// From where a test looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// On the machine itself: it can be asked while the part is closed to the outside.
    Inside,
    /// The way that everybody comes: only an open part answers.
    Outside,
}

/// Which findings are compared.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sides {
    /// The part is closed for the update, so only the tests on the machine itself are compared.
    Inside,
    Both,
}

/// What a round of tests found, by the name of the test, and what it noted for the next rounds.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Findings {
    inside: BTreeMap<String, Finding>,
    outside: BTreeMap<String, Finding>,
    facts: BTreeMap<String, String>,
}

impl Findings {
    fn of(&self, side: Side) -> &BTreeMap<String, Finding> {
        match side {
            Side::Inside => &self.inside,
            Side::Outside => &self.outside,
        }
    }

    /// Notes a finding of a test on the machine itself. Over [`MOST_FINDINGS`] names a new one is left out, and [`Findings::is_full`] says so.
    pub fn note(&mut self, name: &str, finding: Finding) {
        self.note_at(Side::Inside, name, finding);
    }

    /// The same for a test from where `side` says.
    pub fn note_at(&mut self, side: Side, name: &str, finding: Finding) {
        let name = short(name);
        let has_room = self.inside.len() + self.outside.len() < MOST_FINDINGS;
        let findings = match side {
            Side::Inside => &mut self.inside,
            Side::Outside => &mut self.outside,
        };
        if has_room || findings.contains_key(&name) {
            findings.insert(name, finding);
        }
    }

    /// Keeps something that a later round needs, like a public key that a server of names gave before. It is written to a file that is not secret, so
    /// passwords and private keys stay out of it. False when it is too long or too many facts are there; it is then left out as a whole.
    #[must_use]
    pub fn keep_fact(&mut self, name: &str, value: &str) -> bool {
        let fits = value.chars().count() <= MOST_FACT && (self.facts.len() < MOST_FACTS || self.facts.contains_key(name));
        if fits {
            self.facts.insert(name.to_string(), value.to_string());
        }
        fits
    }

    #[must_use]
    pub fn fact(&self, name: &str) -> Option<&str> {
        self.facts.get(name).map(String::as_str)
    }

    #[must_use]
    pub fn is_full(&self) -> bool {
        self.inside.len() + self.outside.len() >= MOST_FINDINGS
    }

    /// A finding of the machine itself.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&Finding> {
        self.inside.get(name)
    }

    /// All findings, the ones of the machine itself first.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &Finding)> {
        self.inside.iter().chain(&self.outside).map(|(name, finding)| (name.as_str(), finding))
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.inside.is_empty() && self.outside.is_empty()
    }
}

/// How a test is worse than before.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum How {
    /// It worked before and fails now: why.
    Broke(String),
    /// The page had one status and has another one.
    Status { before: u16, after: u16 },
    /// The page lost more than a quarter of its length.
    Shorter { before: u64, after: u64 },
    /// The test of before is missing in the second round.
    Gone,
    /// It worked before and was skipped now: why. That counts as worse, because the new version may have caused it.
    NotTested(String),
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
            How::NotTested(why) => write!(f, "{name}: worked before and could not be tested, {why}"),
        }
    }
}

/// Two rounds of tests beside each other.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[must_use]
pub struct Comparison {
    /// It worked before and fails now: these count against the update.
    pub worse: Vec<Worse>,
    /// It failed before the update as well.
    pub bad_before: Vec<String>,
    /// The first round skipped it or did not have it, so there is no comparison: with the reason.
    pub not_tested: Vec<(String, String)>,
    /// It works as before.
    pub good: usize,
}

/// Compares the tests after an update with the ones before it.
pub fn compare(before: &Findings, after: &Findings, sides: Sides) -> Comparison {
    let mut out = Comparison::default();
    compare_side(before.of(Side::Inside), after.of(Side::Inside), &mut out);
    match sides {
        Sides::Inside => {}
        Sides::Both => compare_side(before.of(Side::Outside), after.of(Side::Outside), &mut out),
    }
    out
}

fn compare_side(before: &BTreeMap<String, Finding>, after: &BTreeMap<String, Finding>, out: &mut Comparison) {
    for (name, was) in before {
        let worse = |how: How| Worse { name: name.to_string(), how };
        match (was, after.get(name)) {
            (Finding::Bad(_), None | Some(Finding::Bad(_) | Finding::NotTested(_))) => out.bad_before.push(name.to_string()),
            // it failed before and works now
            (Finding::Bad(_), Some(Finding::Works | Finding::Page { .. })) => out.good += 1,
            (Finding::NotTested(why), None) | (Finding::NotTested(_), Some(Finding::NotTested(why))) => out.not_tested.push((name.to_string(), why.clone())),
            (Finding::Works | Finding::Page { .. }, Some(Finding::NotTested(why))) => out.worse.push(worse(How::NotTested(why.clone()))),
            // skipped before the update, so the fault may be older than the update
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
    // tests that only the second round has
    for (name, now) in after.iter().filter(|(name, _)| !before.contains_key(*name)) {
        match now {
            Finding::Works | Finding::Page { .. } => out.good += 1,
            Finding::Bad(why) | Finding::NotTested(why) => out.not_tested.push((name.to_string(), why.clone())),
        }
    }
}

#[cfg(test)]
#[path = "check_test.rs"]
mod tests;
