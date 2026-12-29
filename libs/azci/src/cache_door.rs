//! The one door into the cache of this machine.
//!
//! The folder of the cache takes an entry as an [`Admitted`], and only the two functions of this file make one:
//!
//! - [`made_here`]: this machine compiled the crate a moment ago, or compared a download with the hash in a lock file.
//! - [`ask`]: the entry is the answer of a store. A build that looks for a crate, `azci cache pull`, `azci cache sync` and an entry that another
//!   machine sends (`__cache put-entry`) all go through it. The [`Place`] of the store decides which [`Rule`] its entries are checked by.
//!
//! Example: somebody took over the machine `box` and put a changed `libserde.rlib` there, under the key of `serde`. `azci cache sync box` asks for
//! that key. The entry has no signature, or one by a key that is missing in the pool list, so it is refused with that reason and `serde` is compiled.

use std::{borrow::Cow, time::Instant};

use super::{blob_matches, valid_id, CacheStore, Entry, Found, LocalStore, Timing, LEFT_OUT};
use crate::cache_trust::{Judgement, Trust};

/// Where a store is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// The folder of this machine. What lies in it came through this door.
    Here,
    /// Another machine of the owner, reached over ssh.
    Machine,
    /// The shared cache on the internet.
    Internet,
}

/// What an entry has to pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rule {
    /// It is for the key that was asked, and each file has the digest that the entry names.
    Files,
    /// The same, and enough hosts of the pool list signed it.
    Pool,
}

impl Trust {
    /// The rule for the entries of a place. Another machine gets the rule [`Rule::Files`] when its owner wrote `[cache] peer_trust = "owner"` into
    /// ci.toml and no pool list is set up.
    pub fn rule_for(&self, place: Place) -> Rule {
        match place {
            Place::Here => Rule::Files,
            Place::Machine if self.peers_trusted() && !self.pool_is_set() => Rule::Files,
            Place::Machine | Place::Internet => Rule::Pool,
        }
    }
}

/// An entry that passed the check, with its files. The fields are private to this file: whoever holds one got it from [`made_here`] or [`ask`].
#[derive(Debug)]
pub struct Admitted<'a> {
    entry: Entry,
    /// The files in the order of the outputs. Empty for an entry that is marked bad.
    blobs: Cow<'a, [Vec<u8>]>,
    from: String,
    place: Place,
}

impl Admitted<'_> {
    pub fn entry(&self) -> &Entry {
        &self.entry
    }

    pub fn blobs(&self) -> &[Vec<u8>] {
        &self.blobs
    }

    pub fn into_found(self) -> Found {
        let class = match self.place {
            Place::Here => "local",
            Place::Machine => "peer",
            Place::Internet => "pool",
        };
        Found { entry: self.entry, blobs: self.blobs.into_owned(), from: self.from, class }
    }
}

/// An entry that this machine made itself, under its key and with its signature. `blobs` are its files, in the order of the outputs.
pub(super) fn made_here(entry: Entry, blobs: &[Vec<u8>]) -> Result<Admitted<'_>, String> {
    if !valid_id(&entry.key) {
        return Err(format!("{:?} is not a key", entry.key));
    }
    if entry.outputs.len() != blobs.len() {
        return Err(format!("the entry of {} names {} files and {} are given", entry.crate_name, entry.outputs.len(), blobs.len()));
    }
    if let Some((output, _)) = entry.outputs.iter().zip(blobs).find(|(output, data)| !blob_matches(&output.blob, data)) {
        return Err(format!("the data of {} is not the blob {}", output.name, output.blob));
    }
    Ok(Admitted { entry, blobs: Cow::Borrowed(blobs), from: "local".to_string(), place: Place::Here })
}

/// What is asked of a store.
#[derive(Clone, Copy)]
pub(super) struct Question<'a> {
    pub key: &'a str,
    pub scope: &'a str,
    /// Names a reason to leave an entry alone once its document is read, before its files are asked for.
    pub leave: Option<&'a dyn Fn(&Entry) -> Option<String>>,
    pub timing: Option<&'a Timing<'a>>,
}

/// What a store has for a key, after the check.
#[derive(Debug)]
pub enum Answer {
    Admitted(Admitted<'static>),
    /// The store has no entry for the key in this scope, or a file of it is gone.
    Missing,
    /// The entry did not pass. The line names the check and the signer.
    Refused(String),
    /// The caller left the entry alone, for the reason in the line.
    LeftOut(String),
}

/// Asks `store` for an entry and checks what it answers. An error means that the store could not be asked.
pub(super) fn ask(store: &dyn CacheStore, trust: &Trust, question: &Question<'_>) -> Result<Answer, String> {
    let Question { key, scope, leave, timing } = *question;
    let lap = |name: fn(&Timing) -> &'static str, since: Instant| {
        if let Some(t) = timing {
            t.laps.add(name(t), since);
        }
    };
    let admitted = |entry: Entry, blobs: Vec<Vec<u8>>| Answer::Admitted(Admitted { entry, blobs: Cow::Owned(blobs), from: store.label(), place: store.place() });
    let asked = Instant::now();
    let got = store.entries(key);
    lap(|t| t.entries, asked);
    let mut candidates = got?;
    if candidates.is_empty() {
        return Ok(Answer::Missing);
    }
    let entry = match trust.rule_for(store.place()) {
        Rule::Files => candidates.swap_remove(0),
        Rule::Pool => {
            let judged = Instant::now();
            let verdict = trust.judge(key, candidates);
            lap(|t| t.judge, judged);
            match verdict {
                Judgement::Use(entry) => entry,
                Judgement::Disagree(entry, line) => {
                    eprintln!("AzCI: cache peer {}: {line} (the key is marked bad here)", store.label());
                    return Ok(admitted(entry, Vec::new()));
                }
                Judgement::Refused(line) => return Ok(Answer::Refused(line)),
            }
        }
    };
    let signer = entry.signer.as_ref().map_or("none", |s| s.key_id.as_str()).to_string();
    if entry.key != key {
        return Ok(Answer::Refused(Trust::refusal("key", &signer, &format!("the entry is for the key {} and was asked for as {key}", entry.key))));
    }
    if entry.scope != scope {
        return Ok(Answer::Missing);
    }
    if let Some(why) = leave.and_then(|leave| leave(&entry)) {
        return Ok(Answer::LeftOut(format!("{LEFT_OUT}: {why}")));
    }
    if entry.bad {
        return Ok(admitted(entry, Vec::new()));
    }
    let mut blobs = Vec::new();
    for output in &entry.outputs {
        let asked = Instant::now();
        let got = store.blob(&output.blob);
        lap(|t| t.blobs, asked);
        let Some(data) = got? else { return Ok(Answer::Missing) };
        let checked = Instant::now();
        let matches = blob_matches(&output.blob, &data);
        lap(|t| t.digest, checked);
        if !matches {
            return Ok(Answer::Refused(Trust::refusal("blob digest", &signer, &format!("{} is not the file its entry names", output.name))));
        }
        blobs.push(data);
    }
    Ok(admitted(entry, blobs))
}

/// The entry that another machine sends to this one (`__cache put-entry`), as a store that has this one entry. Its files came before it and lie in the
/// folder under their digests, where they count for a build only when an entry names them.
pub(super) struct Sent<'a> {
    pub entry: Entry,
    pub files: &'a LocalStore,
}

impl CacheStore for Sent<'_> {
    fn label(&self) -> String {
        "the machine that sends".to_string()
    }

    fn place(&self) -> Place {
        Place::Machine
    }

    fn entry(&self, _key: &str) -> Result<Option<Entry>, String> {
        Ok(Some(self.entry.clone()))
    }

    fn blob(&self, id: &str) -> Result<Option<Vec<u8>>, String> {
        self.files.blob(id)
    }
}

#[cfg(test)]
#[path = "cache_door_test.rs"]
mod tests;
