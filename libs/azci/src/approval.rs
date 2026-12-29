//! What the owner has approved for one repository: which branch is the main one, and the lines of azci.json that open something. `azci_approve.rs`
//! asks for it, and `mesh/net/approved.rs` signs and keeps it.
//!
//! Two questions are answered from it, both outside of the jobs and once for a run. What counts ([`count`]): the approved lines, as far as every
//! azci.json that the main branch had since then kept them, as far as the one that it has now asks for them, and as far as the one of the run asks for
//! them. Which commits get a secret ([`crate::branches::Stands`]): those on the main branch, and on the branches that an approved line names.

use std::{
    collections::BTreeSet,
    fmt,
    path::{Path, PathBuf},
};

use azlin_secrets::Zeroizing;
use serde::{Deserialize, Serialize};

use crate::{
    azci_json::{self, Ask, File, Groups, JobRules, Met, Once, Rules, Who},
    branches::{Branches, Stands},
    refusal::Fault,
    standing::KeptFor,
};

/// The most bytes of the rules that a run hands to a job.
pub const MOST_HANDED: usize = 4 << 20;
const MOST_LINES: usize = 10_000;
/// How often the main branch may be rewritten between two approvals.
const MOST_PASTS: usize = 50;

/// What the owner approved for one repository.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Approval {
    /// `github.com/owner/name`, or the folder of a repository that was cloned from nowhere.
    pub repository: String,
    /// The branch whose azci.json counts, and whose commits get the secrets.
    pub main: String,
    /// The commit of the main branch that was looked at, and when, in seconds.
    pub commit: String,
    pub at: u64,
    /// The sha384 of the azci.json of that commit; without one there was none.
    pub file: Option<String>,
    pub asks: BTreeSet<Ask>,
    pub once: Once,
}

pub(crate) fn is_id(text: &str) -> bool {
    matches!(text.len(), 40 | 64) && text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

impl Approval {
    /// The approval of the azci.json that the main branch has at `commit`.
    pub fn of(repository: &str, main: &str, commit: &str, text: Option<&str>) -> Result<Approval, String> {
        let file = text.map(azci_json::read).transpose()?.unwrap_or_default();
        let mut once = Once::default();
        once.add(&file);
        let made = Approval { repository: repository.to_string(), main: main.to_string(), commit: commit.to_string(), at: crate::clock::now_s(), file: text.map(azci_json::digest_of), asks: file.asks, once };
        made.check().map(|()| made).map_err(|why| format!("the approval of {repository}: {why}"))
    }

    /// Whether its parts are what they say. The signature is another question.
    pub fn check(&self) -> Result<(), String> {
        let is_line = |text: &str| !text.is_empty() && text.len() <= 1000 && !text.contains(char::is_control);
        let is_digest = |text: &str| text.strip_prefix("sha384:").is_some_and(|hex| hex.len() == 96 && hex.bytes().all(|b| b.is_ascii_hexdigit()));
        if !is_line(&self.repository) {
            Err("it names no repository".to_string())
        } else if !crate::ci_watch::ref_name_is_fine(&format!("refs/heads/{}", self.main)) {
            Err("it names no main branch".to_string())
        } else if !is_id(&self.commit) || !self.file.as_deref().is_none_or(is_digest) {
            Err("it names no commit or no file".to_string())
        } else if self.asks.len() + self.once.secrets.len() + self.once.keys.len() > MOST_LINES {
            Err(format!("it has over {MOST_LINES} lines"))
        } else {
            Ok(())
        }
    }
}

/// Where an approval holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Holds {
    /// On this machine alone.
    Here,
    /// On every machine of the network.
    Network,
}

/// Why nothing of an azci.json counts, whatever it asks for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "why", rename_all = "kebab-case")]
#[must_use]
pub enum Shut {
    /// Nobody has added the repository.
    NoRecord,
    /// The record is there and is not good: the signature, the number, the disk.
    Record {
        #[serde(with = "fault_json")]
        fault: Fault,
    },
    /// The file of the job is another one than the one that the machine which sent it names.
    OtherFile { said: Option<String>, here: Option<String> },
    /// The commit of the approval is not in the main branch any more, so what that branch closed since then cannot be read.
    Rewritten { main: String, commit: String },
    /// git cannot say what the main branch closed since the approval.
    NotRead { said: String },
    /// This azci is built without keys, so it has no approvals.
    NoKeys,
}

mod fault_json {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    use super::Fault;

    pub fn serialize<S: Serializer>(fault: &Fault, to: S) -> Result<S::Ok, S::Error> {
        fault.to_json().serialize(to)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Fault, D::Error> {
        serde_json::Value::deserialize(from).map(|value| Fault::from_json(&value))
    }
}

impl fmt::Display for Shut {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Shut::NoRecord => write!(f, "nobody has approved it (azci config approve)"),
            Shut::Record { fault } => write!(f, "the approvals of this machine do not count: {fault} (azci config forget)"),
            Shut::OtherFile { said, here } => {
                let name = |file: &Option<String>| file.as_ref().map_or_else(|| "none".to_string(), |digest| crate::textfmt::cut(digest, 19));
                write!(f, "the job came with another azci.json ({}) than it says ({})", name(here), name(said))
            }
            Shut::Rewritten { main, commit } => write!(f, "the approved commit {} is not in {main} any more (azci config approve)", crate::textfmt::id8(commit)),
            Shut::NotRead { said } => write!(f, "the history of azci.json cannot be read: {said}"),
            Shut::NoKeys => write!(f, "this azci is built without approvals"),
        }
    }
}

/// A secret that a job reads and does not get.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Withheld {
    pub secret: String,
    pub stands: Stands,
}

impl fmt::Display for Withheld {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "no secret {}: {}", self.secret, self.stands)
    }
}

/// Whether the files of a run have an azci.json.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HasFile {
    Yes,
    #[default]
    No,
}

/// Whether the hosts of a run without an azci.json were read from its workflows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Hosts {
    Read,
    #[default]
    NotRead,
}

/// What counts for a run (`Loaded`), and what counts for one job of it (`Loaded<JobRules>`). It is worked out once, before the first job starts. The process
/// of each job gets its own part over its standard input: it knows no host of another job, and no job can change what the next one gets.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Loaded<R = Rules> {
    pub file: HasFile,
    pub rules: R,
    pub repository: String,
    /// The approval was for an azci.json, or the main branch has one. Without the file nothing is open then, also not the hosts that the workflows name.
    pub known: HasFile,
    pub shut: Option<Shut>,
    pub hosts: Hosts,
    /// The secrets that the run was asked for and does not give.
    pub withheld: Vec<Withheld>,
    /// What a report says about the file, one line each.
    pub notes: Vec<String>,
    /// Which kept things the run may write.
    pub kept_for: KeptFor,
    #[serde(skip)]
    pub commit_status: crate::azci_approve::CommitStatus,
    /// The groups of the file, for the lines that a person reads.
    #[serde(skip)]
    pub groups: Groups,
}

impl Loaded {
    /// The part of one job.
    pub fn of_job(&self, who: &Who) -> Loaded<JobRules> {
        Loaded {
            file: self.file,
            rules: self.rules.of_job(who),
            repository: self.repository.clone(),
            known: self.known,
            shut: self.shut.clone(),
            hosts: self.hosts,
            withheld: self.withheld.clone(),
            notes: self.notes.clone(),
            kept_for: self.kept_for.clone(),
            commit_status: self.commit_status,
            groups: Groups::new(),
        }
    }
}

impl<R> Loaded<R> {
    /// Whether the hosts that the workflows name are open: there is no azci.json, none was approved, and the main branch has none.
    pub fn takes_derived(&self) -> bool {
        let is_unknown = match &self.shut {
            None | Some(Shut::NoRecord | Shut::NoKeys) => false,
            Some(Shut::Record { .. } | Shut::OtherFile { .. } | Shut::Rewritten { .. } | Shut::NotRead { .. }) => true,
        };
        self.file == HasFile::No && self.known == HasFile::No && !is_unknown
    }
}

impl Loaded<JobRules> {
    /// The rules and the packed secrets of a job, for its standard input.
    pub fn with_secrets(&self, secrets: &[u8]) -> Result<Zeroizing<Vec<u8>>, String> {
        let mut out = Zeroizing::new(serde_json::to_vec(self).map_err(|e| format!("the rules of the job: {e}"))?);
        if out.len() > MOST_HANDED {
            return Err(format!("the rules of the job are over {} MB", MOST_HANDED >> 20));
        }
        // the text of JSON holds no end of a line
        out.push(b'\n');
        out.extend_from_slice(secrets);
        Ok(out)
    }

    /// [`Loaded::with_secrets`] read again. A text that is none of it is an error: a job never starts with rules that it guesses.
    pub fn read(bytes: &[u8]) -> Result<(Loaded<JobRules>, Zeroizing<Vec<u8>>), String> {
        let end = bytes.iter().position(|b| *b == b'\n').ok_or("the job came without its rules")?;
        let loaded = serde_json::from_slice(&bytes[..end]).map_err(|e| format!("the rules of the job: {e}"))?;
        Ok((loaded, Zeroizing::new(bytes[end + 1..].to_vec())))
    }
}

/// What came of the azci.json of a run, held against the approval and the main branch.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Counted {
    pub met: Met,
    pub once: Once,
    /// The lines of the azci.json that the main branch has now and that wait for a yes.
    pub new_on_main: BTreeSet<Ask>,
    /// Whether the main branch has an azci.json, or had one since the approval.
    pub on_main: HasFile,
    pub shut: Option<Shut>,
}

/// What counts of `file`, the azci.json of a run. `branches`: the repository as azci has fetched it; without it, and without a main branch in it, the
/// approved lines are all that is known.
pub fn count(approval: Result<Option<&Approval>, Shut>, branches: Option<&Branches>, file: Option<&File>) -> Counted {
    let nothing = File::default();
    let asked = &file.unwrap_or(&nothing).asks;
    let counted = match approval {
        Ok(Some(approval)) => since(approval, branches, asked).unwrap_or_else(|said| Err(Shut::NotRead { said })),
        Ok(None) => Err(Shut::NoRecord),
        Err(shut) => Err(shut),
    };
    counted.unwrap_or_else(|shut| Counted { met: Met { counts: BTreeSet::new(), waiting: asked.clone() }, shut: Some(shut), ..Counted::default() })
}

/// What the main branch left of the approval.
fn since(approval: &Approval, branches: Option<&Branches>, asked: &BTreeSet<Ask>) -> Result<Result<Counted, Shut>, String> {
    let (mut lines, mut once, mut new_on_main, mut on_main) = (approval.asks.clone(), approval.once.clone(), BTreeSet::new(), HasFile::No);
    if let Some((branches, tip)) = branches.map(|branches| branches.tip(&approval.main).map(|tip| (branches, tip))).transpose()?.and_then(|(branches, tip)| Some((branches, tip?))) {
        if !branches.is_before(&approval.commit, &tip)? {
            return Ok(Err(Shut::Rewritten { main: approval.main.clone(), commit: approval.commit.clone() }));
        }
        // the branch as it is, and as it was where somebody rewrote it after the approval
        let mut pasts = vec![tip.clone()];
        for old in branches.left(&approval.main, approval.at)? {
            if branches.is_before(&approval.commit, &old)? {
                pasts.push(old);
            }
        }
        if pasts.len() > MOST_PASTS {
            return Err(format!("{} was rewritten over {MOST_PASTS} times since the approval (azci config approve)", approval.main));
        }
        for past in &pasts {
            for (before, after) in branches.changes(&approval.commit, past)? {
                [&before, &after].into_iter().flatten().for_each(|file| once.add(file));
                lines = azci_json::after_change(lines, before.as_ref(), after.as_ref());
            }
        }
        if branches.had_file(&approval.commit, &tip)? {
            on_main = HasFile::Yes;
        }
        // a file on the main branch that cannot be read opens nothing new and closes nothing
        if let Some(now) = branches.file_at(&tip)? {
            let met = azci_json::meet(&lines, &now.asks);
            (lines, new_on_main) = (met.counts, met.waiting);
        }
    }
    Ok(Ok(Counted { met: azci_json::meet(&lines, asked), once, new_on_main, on_main, shut: None }))
}

/// The folder of a repository that azci has fetched itself, on a machine without a clone of it.
pub fn own_folder(store: &Path, repository: &str) -> PathBuf {
    store.join("branches").join(azul_crypto::vectors::encode_hex(&azul_crypto::hash::sha256_parts(&[repository.as_bytes()])[..16]))
}

#[cfg(all(test, unix))]
#[path = "approval_test.rs"]
mod tests;
