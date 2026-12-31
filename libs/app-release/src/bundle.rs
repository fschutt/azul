//! The one file a source carries for a channel: the signed texts and their signatures, wrapped in JSON. The wrapping is not signed and
//! says nothing; every word that counts is in a text whose signature verified.
//!
//! ```text
//! {"kind": "azlin-app-updates", "schema": 1,
//!  "roots": [{"text": "azlin-root-key 1...", "before": "<signature of the old root>", "root": "<signature of the new one>"}],
//!  "key": {"text": "azlin-release-key 1...", "signature": "..."},
//!  "list": {"text": "azlin-app-list 1...", "signature": "..."}}
//! ```
//!
//! `roots` holds every step since the first root, so a build of any age finds its way to the root of today.

use serde::{Deserialize, Serialize};

use crate::{
    keys::{check_issued, check_signature, KeyStatement, RootStatement},
    list::{AppRelease, List},
    marks::Marks,
    pins::{RootPin, Trust},
    refusal::{refuse, Refusal, Why},
    version,
};

const KIND: &str = "azlin-app-updates";
const SCHEMA: u64 = 1;

/// The largest file that is read.
pub const FILE_MAX: u64 = 1 << 20;

/// More steps from root to root than this are none of ours.
const ROOTS_MAX: usize = 32;

/// A text and the signature of one key.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Signed {
    pub text: String,
    /// The signature set as hex.
    pub signature: String,
}

/// The step to a new root, with the signatures of both.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedRoot {
    pub text: String,
    pub before: String,
    pub root: String,
}

/// The file of a channel. It is kept beside an installed version as well: before a file is installed or a version is taken back, the
/// whole chain is checked again.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bundle {
    kind: String,
    schema: u64,
    #[serde(default)]
    pub roots: Vec<SignedRoot>,
    pub key: Signed,
    pub list: Signed,
}

/// What verified, and what a client remembers of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Opened {
    pub list: List,
    /// The root and the release key that vouched for it.
    pub root: RootPin,
    pub key_number: u64,
}

impl Opened {
    /// The marks after this list: the root, the key and the date. Seeing a list moves no version; installing does ([`Self::marks_with`]).
    #[must_use]
    pub fn marks(&self) -> Marks {
        Marks {
            root: Some(self.root.clone()),
            key: self.key_number,
            issued: self.list.issued,
            // (Every app knows the level 1: no list has a line for it, and the marks hold none.)
            document_level: if self.list.document_level > 1 { self.list.document_level } else { 0 },
            ..Marks::default()
        }
    }

    /// The marks after `release` was taken.
    #[must_use]
    pub fn marks_with(&self, release: &AppRelease) -> Marks {
        Marks {
            version: release.version.clone(),
            ..self.marks()
        }
    }
}

impl Bundle {
    /// The parts put together.
    #[must_use]
    pub fn new(roots: Vec<SignedRoot>, key: Signed, list: Signed) -> Bundle {
        Bundle {
            kind: KIND.to_string(),
            schema: SCHEMA,
            roots,
            key,
            list,
        }
    }

    /// The file's bytes.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut text = serde_json::to_string_pretty(self).unwrap_or_default();
        text.push('\n');
        text.into_bytes()
    }

    /// Reads the file. Nothing in it is believed yet.
    ///
    /// # Errors
    ///
    /// [`Why::Unreadable`], [`Why::Newer`].
    pub fn from_bytes(bytes: &[u8]) -> Result<Bundle, Refusal> {
        if bytes.len() as u64 > FILE_MAX {
            return refuse(
                Why::Unreadable,
                format!(
                    "the list of updates has {} bytes, over {FILE_MAX}",
                    bytes.len()
                ),
            );
        }
        // The number of the form first: a newer file need not have the fields of this one.
        #[derive(Deserialize)]
        struct Head {
            kind: String,
            schema: u64,
        }
        let head: Head = serde_json::from_slice(bytes).map_err(|e| {
            Refusal::new(
                Why::Unreadable,
                format!("what the source sent is no list of updates: {e}"),
            )
        })?;
        if head.kind != KIND {
            return refuse(
                Why::Unreadable,
                "what the source sent is no list of updates of Azlin",
            );
        }
        if head.schema > SCHEMA {
            return refuse(
                Why::Newer,
                format!("the list of updates is of form {}", head.schema),
            );
        }
        let bundle: Bundle = serde_json::from_slice(bytes)
            .map_err(|e| Refusal::new(Why::Unreadable, format!("the list of updates: {e}")))?;
        if bundle.roots.len() > ROOTS_MAX {
            return refuse(Why::Unreadable, "the list of updates has too many roots");
        }
        Ok(bundle)
    }

    /// Checks the chain from a root key that the build believes to the list, against what this computer has seen, at the time `now`.
    ///
    /// The clock is not believed when it runs behind: the newest date that a verified list has shown is a floor for it, so a clock
    /// that was set back does not revive a key that has run out. A clock that runs ahead leaves no trace: only dates that Azlin signed
    /// are kept.
    ///
    /// # Errors
    ///
    /// The reason, one of [`Why`]. Nothing of the list may be used then.
    pub fn open(
        &self,
        trust: &Trust,
        marks: &Marks,
        channel: &str,
        now: u64,
    ) -> Result<Opened, Refusal> {
        let now = now.max(marks.issued);
        let statement = KeyStatement::parse(&self.key.text)?;
        let root = self.root_of(&statement, trust, marks, now)?;
        check_signature(
            &statement.root,
            "statement about the release key",
            &self.key.text,
            &self.key.signature,
        )?;
        check_issued("statement about the release key", statement.issued, now)?;
        let floor = trust.key_floor().max(marks.key);
        if statement.number < floor {
            return refuse(
                Why::RetiredKey,
                format!(
                    "release key {} was replaced, {floor} is the lowest that counts",
                    statement.number
                ),
            );
        }
        if now >= statement.until {
            return refuse(
                Why::RanOut,
                format!(
                    "the statement about release key {} ended at {}, it is {now}",
                    statement.number, statement.until
                ),
            );
        }
        check_signature(
            &statement.key,
            "list",
            &self.list.text,
            &self.list.signature,
        )?;
        let list = List::parse(&self.list.text)?;
        list.counts(channel, now)?;
        Ok(Opened {
            list,
            root,
            key_number: statement.number,
        })
    }

    /// The root that `statement` names, when a root key of the build leads to it.
    fn root_of(
        &self,
        statement: &KeyStatement,
        trust: &Trust,
        marks: &Marks,
        now: u64,
    ) -> Result<RootPin, Refusal> {
        let mut steps = Vec::with_capacity(self.roots.len());
        for signed in &self.roots {
            steps.push((RootStatement::parse(&signed.text)?, signed));
        }
        let mut last = Refusal::new(
            Why::Unsigned,
            "the root that signs is none that this build believes",
        );
        for pin in trust.pins() {
            match walk(pin, &steps, now) {
                Ok(end) if end.is(&statement.root) => {
                    let seen = marks.root.as_ref();
                    if let Some(seen) = seen.filter(|seen| seen.number > end.number) {
                        return refuse(
                            Why::RetiredKey,
                            format!("root key {} was replaced by {}", end.number, seen.number),
                        );
                    }
                    if seen.is_some_and(|seen| seen.number == end.number && *seen != end) {
                        return refuse(Why::Unsigned, format!("root key {} is not the one that this computer has seen under that number", end.number));
                    }
                    return Ok(end);
                }
                Ok(_) => {}
                Err(refusal) => last = refusal,
            }
        }
        Err(last)
    }

    /// The release `version` of `app` for a file that is about to be installed. The chain is checked again and nothing older than what
    /// this computer has had comes back.
    ///
    /// One case is no way back in time: the version that this computer has had was taken back, and the list says so itself. Then an older version of the
    /// same list may be installed, as long as no newer list was seen here. The mark stays at the version that was taken back.
    ///
    /// # Errors
    ///
    /// As [`Bundle::open`], and [`Why::Older`]; [`Why::Unreadable`] when the list does not have the version.
    pub fn release(
        &self,
        trust: &Trust,
        marks: &Marks,
        ask: &Ask<'_>,
        now: u64,
    ) -> Result<(AppRelease, Marks), Refusal> {
        let opened = self.open(trust, marks, ask.channel, now)?;
        let release = opened
            .list
            .of(ask.app)
            .find(|r| r.version == ask.version)
            .cloned();
        let release = release.ok_or_else(|| {
            Refusal::new(
                Why::Unreadable,
                format!("the list has no {} {}", ask.app, ask.version),
            )
        })?;
        let taken_back = opened.list.issued >= marks.issued
            && opened.list.is_halted(ask.app, &marks.version)
            && !release.rollout.is_halted();
        if version::newer(&marks.version, &release.version) && !taken_back {
            return refuse(
                Why::Older,
                format!(
                    "{} {} is older than {}, which this computer has had",
                    ask.app, release.version, marks.version
                ),
            );
        }
        let marks = opened.marks_with(&release);
        Ok((release, marks))
    }
}

/// Which release [`Bundle::release`] is asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ask<'a> {
    pub app: &'a str,
    pub version: &'a str,
    pub channel: &'a str,
}

/// From `pin` over the steps that follow it to the newest root. A step below the pin is of no use and is passed over.
fn walk(
    pin: &RootPin,
    steps: &[(RootStatement, &SignedRoot)],
    now: u64,
) -> Result<RootPin, Refusal> {
    let mut at = pin.clone();
    for (step, signed) in steps {
        if step.number <= at.number {
            continue;
        }
        if step.number != at.number + 1 || !at.is(&step.before) {
            return refuse(
                Why::Unsigned,
                format!(
                    "the step to root key {} does not follow root key {}",
                    step.number, at.number
                ),
            );
        }
        let what = format!("statement about root key {}", step.number);
        check_signature(&step.before, &what, &signed.text, &signed.before)?;
        check_signature(&step.root, &what, &signed.text, &signed.root)?;
        check_issued(&what, step.issued, now)?;
        at = RootPin::of(step.number, &step.root);
    }
    Ok(at)
}

/// Whether a list that verified is older than one this computer has seen: made earlier, or without the version that was installed from
/// this channel. Such a list is refused, whoever serves it.
///
/// # Errors
///
/// [`Why::Older`].
pub fn check_age(opened: &Opened, marks: &Marks, app: &str) -> Result<(), Refusal> {
    if opened.list.issued < marks.issued {
        return refuse(
            Why::Older,
            format!(
                "the list is of {}, this computer has seen one of {}",
                opened.list.issued, marks.issued
            ),
        );
    }
    match opened.list.newest(app) {
        Some(newest) if version::newer(&marks.version, &newest.version) => refuse(
            Why::Older,
            format!(
                "the list ends at {app} {}, this computer has had {}",
                newest.version, marks.version
            ),
        ),
        _ => Ok(()),
    }
}

#[cfg(test)]
#[path = "bundle_test.rs"]
mod tests;
