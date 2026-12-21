//! What an admin's computer remembers: the people whose key was compared, the builds that were approved, and the requests that are
//! answered. One small file that only this user reads. A file that is damaged is an error and never an empty one: an empty one would ask
//! again for a request that was refused, and take a known name from another key.

use std::path::Path;

use azlin_sdt::text::{hex, unhex};
use azul_storage::Drive;
use serde::{Deserialize, Serialize};

use crate::{
    admin::Verdict,
    place::{self, Part},
    request::{self, Id, Request, SignedRequest, MAX_SKEW_SECONDS},
    review::Review,
    Refused,
};

/// The most bytes of the file.
const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;
/// The most senders that are kept.
pub const MAX_SENDERS: usize = 500;
/// The approvals of one site that are kept, the newest ones.
pub const KEPT_APPROVALS: usize = 5;

/// A person whose key the admin compared.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sender {
    /// The id of the publisher key, in digits.
    pub key: String,
    pub name: String,
    /// When the code was compared.
    pub since: u64,
}

/// A build that was approved for a site.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Approved {
    pub host: String,
    pub key: String,
    pub version: u64,
    pub build: String,
    /// Later versions of this sender that ask for nothing new may follow.
    pub later: bool,
    pub at: u64,
    /// The ids of the database statements whose text was read.
    pub statements: Vec<String>,
    /// It followed by the rule, without a person.
    pub by_rule: bool,
    /// It is on the servers. `false`: approved while no server served the site.
    pub placed: bool,
}

/// A request that is answered or was taken back.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Closed {
    id: String,
    until: u64,
    /// The signed decision, until the drive took it.
    answer: Option<String>,
}

/// The file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ledger {
    v: u32,
    /// The name on the admin's card, while requests are taken.
    pub name: String,
    /// The folder of the shared drive on this computer. Empty: no requests are taken.
    pub folder: String,
    /// The fingerprint of the control key on that card: a look at the requests needs no key.
    pub me: String,
    senders: Vec<Sender>,
    approved: Vec<Approved>,
    closed: Vec<Closed>,
}

/// Who sent a request, by the key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Who {
    /// The key was compared before; the name is the one it was compared under.
    Known(String),
    /// A key this computer has not seen.
    New,
    /// The name belongs to another key that was compared.
    TakenName,
}

/// Where a request stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    /// It waits for the admin.
    Open,
    /// A newer request of the same person for the same site stands in its place.
    Replaced,
    Expired,
    Withdrawn,
    Answered,
}

/// One request of the drive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub signed: SignedRequest,
    pub standing: Standing,
}

/// The requests on the drive that are for one admin.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Inbox {
    /// Newest first.
    pub items: Vec<Item>,
    /// Folders whose request could not be read or whose signature does not hold.
    pub unreadable: usize,
    /// There are more requests than are read.
    pub more: bool,
}

impl Inbox {
    /// The requests that wait.
    pub fn open(&self) -> impl Iterator<Item = &SignedRequest> {
        self.items.iter().filter(|item| item.standing == Standing::Open).map(|item| &item.signed)
    }
}

impl Ledger {
    /// Reads the file at `path`; a missing one is empty.
    ///
    /// # Errors
    ///
    /// `ledger` for a file that is damaged, `disk` for one that cannot be read.
    pub fn load(path: &Path) -> Result<Ledger, Refused> {
        let Some(text) = place::read_private(path, MAX_FILE_BYTES)? else { return Ok(Ledger { v: 1, ..Ledger::default() }) };
        let ledger: Ledger = serde_json::from_str(&text).map_err(|error| Refused::new("ledger", format!("{} is damaged: {error}", path.display())))?;
        if ledger.v != 1 {
            return Err(Refused::new("ledger", format!("{} is of version {}", path.display(), ledger.v)));
        }
        Ok(ledger)
    }

    /// Writes the file.
    ///
    /// # Errors
    ///
    /// `disk` when it cannot be written.
    pub fn save(&self, path: &Path) -> Result<(), Refused> {
        let text = serde_json::to_string_pretty(self).map_err(|error| Refused::new("disk", error.to_string()))?;
        place::replace_private(path, &text)
    }

    /// Who signed a request that says it is from `name`.
    #[must_use]
    pub fn sender(&self, key: &[u8; 32], name: &str) -> Who {
        let key = hex(key);
        if let Some(sender) = self.senders.iter().find(|sender| sender.key == key) {
            return Who::Known(sender.name.clone());
        }
        let folded = |name: &str| name.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
        if self.senders.iter().any(|sender| folded(&sender.name) == folded(name)) {
            Who::TakenName
        } else {
            Who::New
        }
    }

    /// Keeps the key of a person whose code was compared, under `name`. A name that another key has goes to the new one.
    ///
    /// # Errors
    ///
    /// `many-senders` over [`MAX_SENDERS`].
    pub fn trust(&mut self, key: &[u8; 32], name: &str, now: u64) -> Result<(), Refused> {
        let key = hex(key);
        self.senders.retain(|sender| sender.key != key && !sender.name.eq_ignore_ascii_case(name));
        if self.senders.len() >= MAX_SENDERS {
            return Err(Refused::new("many-senders", format!("at most {MAX_SENDERS} senders are kept")));
        }
        self.senders.push(Sender { key, name: name.to_string(), since: now });
        Ok(())
    }

    /// The name of the person whose compared key is `key` (in digits).
    #[must_use]
    pub fn name_of(&self, key: &str) -> Option<&str> {
        self.senders.iter().find(|sender| sender.key == key).map(|sender| sender.name.as_str())
    }

    /// The people whose code was compared.
    #[must_use]
    pub fn senders(&self) -> &[Sender] {
        &self.senders
    }

    /// Notes that a request is answered, until its end has passed (a request past its end is refused anyway).
    /// `answer` is the signed decision: it is kept until the drive took it ([`Ledger::deliver`]).
    pub fn close(&mut self, request: &Request, answer: Option<String>, now: u64) {
        self.closed.retain(|closed| closed.until.saturating_add(MAX_SKEW_SECONDS) >= now);
        let id = hex(&request.id);
        if !self.closed.iter().any(|closed| closed.id == id) {
            self.closed.push(Closed { id, until: request.until, answer });
        }
    }

    /// Puts the decisions that wait on the drive. Returns how many it did not take.
    pub fn deliver(&mut self, drive: &dyn Drive) -> usize {
        let mut waiting = 0;
        for closed in &mut self.closed {
            let (Some(text), Some(id)) = (&closed.answer, unhex::<16>(&closed.id)) else { continue };
            if place::put_text(drive, &id, Part::Decision, text).is_ok() {
                closed.answer = None;
            } else {
                waiting += 1;
            }
        }
        waiting
    }

    fn is_closed(&self, id: &Id) -> bool {
        let id = hex(id);
        self.closed.iter().any(|closed| closed.id == id)
    }

    /// Keeps an approval. Returns the builds of the site that are not kept any more: their private copies can go.
    pub fn approve(&mut self, approved: Approved) -> Vec<String> {
        let host = approved.host.clone();
        self.approved.retain(|have| have.host != host || have.build != approved.build);
        self.approved.push(approved);
        let mine: Vec<String> = self.approved.iter().filter(|have| have.host == host).map(|have| have.build.clone()).collect();
        let surplus = mine.len().saturating_sub(KEPT_APPROVALS);
        let gone: Vec<String> = mine.into_iter().take(surplus).collect();
        self.approved.retain(|have| have.host != host || !gone.contains(&have.build));
        gone.into_iter().filter(|build| !self.approved.iter().any(|have| have.build == *build)).collect()
    }

    /// Notes that the servers took the approved `build`, on every site it is for.
    pub fn mark_placed(&mut self, build: &str) {
        for have in self.approved.iter_mut().filter(|have| have.build == build) {
            have.placed = true;
        }
    }

    /// The approvals, the oldest first.
    #[must_use]
    pub fn approvals(&self) -> &[Approved] {
        &self.approved
    }

    /// The approval a new version of `host` is compared with: the one of the version that is live, else the newest.
    #[must_use]
    pub fn base(&self, host: &str, live: Option<u64>) -> Option<&Approved> {
        let of_host = || self.approved.iter().filter(|have| have.host == host).rev();
        of_host().find(|have| Some(have.version) == live).or_else(|| of_host().next())
    }

    /// Whether a request goes live by the rule, without a person: the newest approval of each host of the page lets later versions of this
    /// sender follow, the sender's key is known, the version is higher, and it asks for nothing new. `statements` are the ids of the texts
    /// that go with it.
    #[must_use]
    pub fn follows(&self, review: &Review, statements: &[String]) -> bool {
        let signed = &review.signed;
        let known = matches!(self.sender(&signed.publisher, &signed.request.name), Who::Known(_));
        let Some(base) = &review.base else { return false };
        known
            && review.nothing_new()
            && self.base(&signed.request.host, None).is_some_and(|have| {
                have.later && have.key == hex(&signed.publisher) && have.version == base.version && signed.request.version > have.version && statements.iter().all(|id| have.statements.contains(id))
            })
    }

    /// The requests on `drive` for the admin with the fingerprint `admin`.
    ///
    /// # Errors
    ///
    /// `drive` when the drive does not answer.
    pub fn inbox(&self, drive: &dyn Drive, admin: &str, now: u64) -> Result<Inbox, Refused> {
        let (ids, more) = place::numbers(drive)?;
        let mut inbox = Inbox { more, ..Inbox::default() };
        for id in ids {
            let signed = match place::read_text(drive, &place::key(&id, Part::Request)) {
                Ok(None) => continue,
                Ok(Some(text)) => Request::open(&text),
                Err(refused) if refused.code == "drive" => return Err(refused),
                Err(refused) => Err(refused),
            };
            let signed = match signed {
                // a request that lies in the folder of another one is a copy
                Ok(signed) if signed.request.id == id && signed.request.issued <= now.saturating_add(MAX_SKEW_SECONDS) => signed,
                _ => {
                    inbox.unreadable += 1;
                    continue;
                }
            };
            if signed.request.to != admin {
                continue;
            }
            let withdrawn = || place::read_text(drive, &place::key(&id, Part::Withdrawn)).ok().flatten().is_some_and(|text| request::is_withdrawn(&text, &id, &signed.publisher));
            let standing = if self.is_closed(&id) {
                Standing::Answered
            } else if signed.request.until < now {
                Standing::Expired
            } else if withdrawn() {
                Standing::Withdrawn
            } else {
                Standing::Open
            };
            inbox.items.push(Item { signed, standing });
        }
        inbox.items.sort_by(|a, b| (b.signed.request.issued, b.signed.request.version, b.signed.request.id).cmp(&(a.signed.request.issued, a.signed.request.version, a.signed.request.id)));
        let mut seen: Vec<([u8; 32], String)> = Vec::new();
        for item in &mut inbox.items {
            let whose = (item.signed.publisher, item.signed.request.host.clone());
            if item.standing == Standing::Open && seen.contains(&whose) {
                item.standing = Standing::Replaced;
            }
            seen.push(whose);
        }
        Ok(inbox)
    }
}

/// Whether a verdict lets the page on the servers.
#[must_use]
pub const fn approves(verdict: &Verdict) -> bool {
    matches!(verdict, Verdict::Approved { .. })
}

#[cfg(test)]
#[path = "ledger_test.rs"]
mod tests;
