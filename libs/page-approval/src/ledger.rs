//! What an admin's computer remembers: the people whose key was compared, the builds that were approved, and the requests that are
//! answered. One small file that only this user reads. A file that is damaged is an error and never an empty one: an empty one would ask
//! again for a request that was refused, and take a known name from another key.

use std::path::Path;

use azlin_sdt::{
    asks::Group,
    text::{hex, unhex},
};
use azul_storage::Drive;
use serde::{Deserialize, Serialize};

use crate::{
    admin::{Card, Decision, Verdict},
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

/// A sender who is out, with what was live when it began: what goes live after it is told.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ended {
    /// The id of the publisher key, in digits.
    pub key: String,
    pub at: u64,
    /// The newest version of each site that was seen live.
    pub live: Vec<(String, u64)>,
    /// What went live on a server after it, before that server heard of it: server, site and version.
    pub after: Vec<(String, String, u64)>,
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
    /// The marks of the database statements that were read: the text of each one and where its values come from.
    pub statements: Vec<String>,
    /// It followed by the rule, without a person.
    pub by_rule: bool,
    /// Every server that serves the site has it. `false`: no server serves the site, or one was missed.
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
    /// When that card was written: it says whether this computer is still the one that takes the requests.
    card: u64,
    senders: Vec<Sender>,
    approved: Vec<Approved>,
    closed: Vec<Closed>,
    #[serde(default)]
    ended: Vec<Ended>,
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
    /// The person was removed or may not send pages any more, or the key was on a device that is lost (`lost`). The window says so, this
    /// file does not know it.
    Out { name: String, lost: bool },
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

    /// This computer takes the requests in `folder` from now on, under `card`. When another computer took them before, `moved`, what was
    /// said there since is not known here: no version follows by the rule, and no page of this file is put on the servers again.
    pub fn take(&mut self, card: &Card, folder: &str, moved: bool) {
        self.name.clone_from(&card.name);
        self.folder = folder.to_string();
        self.me.clone_from(&card.id);
        self.card = card.issued;
        if moved {
            for have in &mut self.approved {
                have.later = false;
                have.placed = true;
            }
        }
    }

    /// Whether the card on the drive is the one that this computer wrote. Only one computer of an admin answers requests: what another one
    /// refused or approved is not in this file.
    #[must_use]
    pub fn is_seated(&self, card: Option<&Card>) -> bool {
        card.is_some_and(|card| card.id == self.me && card.issued == self.card)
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
        self.ended.retain(|ended| ended.key != key);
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

    /// Notes whether every server took the approved `build`, on every site it is for.
    pub fn mark_placed(&mut self, build: &str, every: bool) {
        for have in self.approved.iter_mut().filter(|have| have.build == build) {
            have.placed = every;
        }
    }

    /// Later versions of the sender of `build` ask again. The servers hold the old word until they are told: the build counts as not placed.
    pub fn ask_again(&mut self, build: &str) {
        for have in self.approved.iter_mut().filter(|have| have.build == build) {
            have.later = false;
            have.placed = false;
        }
    }

    /// The sender with this key, in digits, is out: no later version follows, and the key is compared anew before a page of it is approved.
    pub fn end_sender(&mut self, key: &str, now: u64) {
        self.senders.retain(|sender| sender.key != key);
        match self.ended.iter_mut().find(|ended| ended.key == key) {
            Some(ended) => ended.at = now,
            None => {
                if self.ended.len() >= MAX_SENDERS {
                    self.ended.remove(0);
                }
                self.ended.push(Ended { key: key.to_string(), at: now, live: Vec::new(), after: Vec::new() });
            }
        }
        for have in self.approved.iter_mut().filter(|have| have.key == key) {
            have.later = false;
        }
    }

    /// Whether the sender with this key went out at `since` or after it: what was begun before that is not signed any more.
    #[must_use]
    pub fn ended_since(&self, key: &str, since: u64) -> bool {
        self.ended.iter().any(|ended| ended.key == key && ended.at >= since)
    }

    /// Takes in what is live on the sites of a sender who is out (`theirs`), and on every site that a server spoke of (`seen`): server, site,
    /// version. `first`: nobody was asked before, so this is what was live when it began. Returns what went live after that and is still there.
    pub fn note_live(&mut self, key: &str, first: bool, theirs: &[(String, String, u64)], seen: &[(String, String, u64)]) -> Vec<(String, String, u64)> {
        let Some(ended) = self.ended.iter_mut().find(|ended| ended.key == key) else { return Vec::new() };
        // a server that says nothing of it now keeps its entry
        ended.after.retain(|(proxy, host, version)| seen.iter().find(|row| row.0 == *proxy && row.1 == *host).is_none_or(|row| row.2 == *version));
        for (proxy, host, version) in theirs {
            let known = ended.live.iter().filter(|(site, _)| site == host).map(|(_, version)| *version).max();
            if first {
                match ended.live.iter_mut().find(|(site, _)| site == host) {
                    Some((_, newest)) => *newest = (*newest).max(*version),
                    None => ended.live.push((host.clone(), *version)),
                }
            } else if known.is_none_or(|known| *version > known) && !ended.after.iter().any(|(one, site, _)| one == proxy && site == host) {
                ended.after.push((proxy.clone(), host.clone(), *version));
            }
        }
        ended.after.clone()
    }

    /// The newest approval of each site, the newest first.
    #[must_use]
    pub fn newest(&self) -> Vec<&Approved> {
        let mut newest: Vec<&Approved> = Vec::new();
        for have in self.approved.iter().rev() {
            if !newest.iter().any(|one| one.host == have.host) {
                newest.push(have);
            }
        }
        newest
    }

    /// The sites that `build` is the newest approval of. A page for two sites may have been replaced on one of them since.
    #[must_use]
    pub fn hosts_of(&self, build: &str) -> Vec<String> {
        self.newest().into_iter().filter(|have| have.build == build).map(|have| have.host.clone()).collect()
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
    /// sender follow, the sender's key is known, the version is higher, and it asks for nothing new. `statements` are the marks of the
    /// statements that go with it.
    #[must_use]
    pub fn follows(&self, review: &Review, statements: &[String]) -> bool {
        let signed = &review.signed;
        let known = matches!(self.sender(&signed.publisher, &signed.request.name), Who::Known(_));
        let Some(base) = &review.base else { return false };
        known
            && review.nothing_new()
            && self.base(&signed.request.host, None).is_some_and(|have| {
                have.later
                    && have.key == hex(&signed.publisher)
                    && have.version == base.version
                    && signed.request.version > have.version
                    && statements.iter().all(|id| have.statements.contains(id))
                    && review.hosts().into_iter().all(|host| self.base(host, None).is_some_and(|there| there.build == have.build))
            })
    }

    /// Marks the addresses of the page where something else was approved than the version it is compared with: there it takes the place of
    /// that. `live` gives the version that an address serves now.
    pub fn mark_hosts(&self, review: &mut Review, live: impl Fn(&str) -> Option<u64>) {
        if review.base.is_none() {
            return;
        }
        let build = |host: &str| self.base(host, live(host)).map(|have| have.build.as_str());
        let compared = build(&review.signed.request.host);
        let taken: Vec<String> = review.hosts().into_iter().filter(|host| build(host) != compared).map(str::to_string).collect();
        for row in review.rows.iter_mut().filter(|row| row.ask.group == Group::Host) {
            row.new |= row.ask.words.first().is_some_and(|host| taken.contains(host));
        }
    }

    /// Remembers the requests of `inbox` that are answered or taken back. The files that say so lie on the drive, where whoever takes them
    /// away would open the request again.
    pub fn settle(&mut self, inbox: &Inbox, now: u64) {
        for item in inbox.items.iter().filter(|item| matches!(item.standing, Standing::Answered | Standing::Withdrawn)) {
            self.close(&item.signed.request, None, now);
        }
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
            let text = |part| place::read_text(drive, &place::key(&id, part)).ok().flatten();
            // an answer under this admin's key counts, also when another computer gave it
            let answered = || text(Part::Decision).is_some_and(|text| Decision::open(&text, admin, &id, &signed.request.build, now).is_ok());
            let standing = if text(Part::Withdrawn).is_some_and(|text| request::is_withdrawn(&text, &id, &signed.publisher)) {
                Standing::Withdrawn
            } else if self.is_closed(&id) || answered() {
                Standing::Answered
            } else if signed.request.until < now {
                Standing::Expired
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
