//! The logs of a space: lines that are only added, in one order for everybody.
//!
//! `l/<log>/<number>.rec` is one line. Its text is sealed under the space key, and the device that wrote it signed it. A number is taken with "only
//! when nothing is there", so the order is the drive's.
//!
//! **The running hash.** Each place of a log has a hash over the hash of the place before it and its own bytes, whatever they are. A line names the
//! hash of the place before it. So a line holds everything before it, also bytes that nobody signed: whoever changes, takes out or puts in
//! something in the middle breaks what every later line says.
//!
//! **Which lines count.** A line names the state it was written in: how many entries the chain of the space and the people log had, and the hash
//! of the newest one of each. Its member is judged as of the newest state that this line or one before it names. So nobody loses a line because
//! another one names more, and somebody whose role ended, or who was removed, signs nothing that counts once the log has a line from after it.
//! Whoever ends a role or removes somebody writes such a line into every log of the space, one that says nothing ([`Space::close_logs`]); when that
//! one does not manage the space, a manager does it by opening it. Every reader comes to the same answer, because it depends on nothing but the
//! bytes before and the chain.
//!
//! **A log begins in the chain.** The first who writes in a log signs an entry with its folder (`logs`), and its lines are judged as of that entry at
//! least. So nobody who is out begins a log, or finds one that nobody has used yet.
//!
//! **What does not count** is passed over: bytes that no device of the account signed for this place, a line of somebody who may not write, one that
//! names another history. Two things are more than that:
//!
//! - A line that names a state which is not there. It could come to be there: whoever signs the next entry of the people log knows its hash before
//!   the others do. The log ends before such a line, for everybody, until the next one who writes has settled it: an entry `never` of the people log
//!   or the chain takes the place where that state would have been.
//! - A line that does not follow what lies before it, of somebody who writes here. Then a place before it was exchanged, or he wants it to look so. A
//!   later line that counts settles it, and so does the removal of the one who signed it. Until then a device refuses the log, but for one that had
//!   read everything before that line.
//!
//! **A log that is damaged or cut.** A device keeps a copy of the lines that it has read, and puts back what is gone or damaged (`places`). When no
//! device has what was lost, an owner lets the log go on with what is there ([`Log::accept`]). A device that has read nothing yet can be shown a log
//! without its newest lines; nothing on the drive can tell it.
//!
//! **Lines of version 1** did not name a state. They count in a space that was made in version 1 of the account, where they lie before the first line
//! that names one. The first manager who opens such a space with this version notes the logs that are there. From then on it has no other old ones.
//!
//! Whatever is decided by the lines of a log is decided with the ids, the role and the rank of each ([`Line`]), never with the
//! name of the writer or the rank it has today: a name can be given again, an id cannot.
//!
//! The audit of a space is a log nobody writes: it is read from the signed chain and the links.

use std::collections::{BTreeMap, BTreeSet};

use azlin_seams::{hash32, DeviceId, Domain, Hash32, MemberId};
use azul_crypto::kdf::{blake3_derive_key, blake3_keyed};
use azul_storage::Limit;
use serde::{Deserialize, Serialize};

use crate::{
    chain::{Accepted, Chain, ChainOp, LOOKS, LOOK_AGAIN},
    keys::id16,
    links::history_of,
    people::{People, PeopleOp, Rank},
    places::{self, damaged, file_hash, numbers, place, BLOCK, LOOKED_AT_MAX},
    space::{Moment, Ready, Role, Space},
    util::{b64, conflict, corrupt, create, denied, hex, invalid, now, seal, unb64, unhex, unseal, Result},
};

/// The longest line, in bytes.
pub const LINE_MAX: usize = 64 * 1024;
/// The most lines one read answers.
pub const PAGE_MAX: usize = 10_000;
/// The longest name of a log.
pub const LOG_NAME_MAX: usize = 255;
/// The name of the log that is the audit of the space.
pub const AUDIT: &str = "audit";

const LINE_LIMIT: Limit = Limit::new("a line of a log", 256 * 1024);
const LINE_DOMAIN: Domain = Domain::new("azlin-space-kit-log-v1");
const LINE_HASH: &str = "azlin-space-kit log line v1";
const LINE_KEY: &str = "azlin-space-kit space key: logs v1";
const PLACE_HASH: &str = "azlin-space-kit place of a log v2";
const GONE: &str = "azlin-space-kit place of a log that is gone v2";
/// The version of the form of a line.
const LINE_VERSION: u32 = 2;

/// A line of a log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    /// Its number, from 1. Some numbers are nobody's: what lies there does not count, or says nothing.
    pub number: u64,
    /// When it was written, in seconds since 1970, by the clock of the device that wrote it.
    pub at: u64,
    /// The name of the member who wrote it.
    pub by: String,
    /// The id of that member, in hexadecimal digits.
    pub member: String,
    /// The id of the device it was written on. Empty in the audit.
    pub device: String,
    /// What the member could do in the space when it wrote the line. `None` in the audit, and in a line of version 1, which did not say.
    pub role: Option<Role>,
    /// And in the account. `None` where `role` is.
    pub rank: Option<Rank>,
    /// The text.
    pub text: String,
}

#[derive(Serialize, Deserialize)]
struct Body {
    v: u32,
    space: String,
    log: String,
    number: u64,
    prev: String,
    at: u64,
    by: String,
    /// How many entries the chain of the space had, and the hash of the newest one.
    chain: u64,
    chain_head: String,
    /// The same of the people log.
    people: u64,
    people_head: String,
    /// The key of the text, and the text. None for a line that only says that the log has come this far.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    epoch: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    text: Option<String>,
}

/// A line of version 1. `prev` is the hash of the signed bytes of the line before it.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct OldBody {
    v: u32,
    space: String,
    log: String,
    number: u64,
    prev: String,
    at: u64,
    by: String,
    epoch: u32,
    text: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    body: String,
    sig: String,
}

/// A log of a space.
pub struct Log<'a> {
    space: &'a Space,
    name: String,
    /// The folder: a keyed hash of the name under the first key of the space, so the drive learns
    /// no name and the folder stays the same when the key changes.
    folder: String,
}

/// What the places up to one say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Reached {
    /// How many places.
    pub(crate) lines: u64,
    /// The running hash before the last of them, and after it.
    before: Hash32,
    hash: Hash32,
    /// The newest state that a line names, or that in which the log began.
    chain: u64,
    people: u64,
    /// While there are lines of version 1 only: the hash of the signed bytes of the last one, and the newest key of one.
    old: Option<(Hash32, u32)>,
}

impl Reached {
    const START: Reached = Reached { lines: 0, before: Hash32::ZERO, hash: Hash32::ZERO, chain: 0, people: 0, old: None };

    fn after(&self, bytes: Option<&[u8]>) -> Reached {
        let hash = match bytes {
            Some(bytes) => hash32(PLACE_HASH, &[self.hash.as_bytes(), bytes]),
            None => hash32(GONE, &[self.hash.as_bytes()]),
        };
        Reached { lines: self.lines + 1, before: self.hash, hash, ..*self }
    }
}

/// The last line that counts, as far as this device has read the log, as its state file has it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Seen {
    pub(crate) number: u64,
    before: String,
    hash: String,
    chain: u64,
    people: u64,
    old: Option<(String, u32)>,
}

impl Seen {
    fn of(at: &Reached) -> Seen {
        let text = |hash: &Hash32| hex(hash.as_bytes());
        Seen { number: at.lines, before: text(&at.before), hash: text(&at.hash), chain: at.chain, people: at.people, old: at.old.map(|(hash, epoch)| (text(&hash), epoch)) }
    }

    fn reached(&self) -> Result<Reached> {
        let hash = |text: &str| unhex::<32>("what this device has read of a log", text).map(Hash32::from_bytes);
        let old = self.old.as_ref().map(|(text, epoch)| hash(text).map(|hash| (hash, *epoch))).transpose()?;
        Ok(Reached {
            lines: self.number,
            before: hash(&self.before)?,
            hash: hash(&self.hash)?,
            chain: self.chain,
            people: self.people,
            old,
        })
    }
}

/// What a look at the bytes of a place says.
enum Judged {
    /// Nothing that ever counts.
    Foreign,
    /// Signed for this place by a device of somebody who writes here now, and it does not follow what lies before it.
    Loose,
    /// It names a state that this device does not see.
    Ahead,
    Line(Box<Signed>),
}

/// A line that a device of the account signed for its place, in a state that was.
struct Signed {
    device: DeviceId,
    member: MemberId,
    at: u64,
    kind: Kind,
}

enum Kind {
    Old { raw: Hash32, epoch: u32, text: String },
    New { chain: u64, people: u64, text: Option<(u32, String)> },
}

/// Who wrote a line that counts.
struct Writer {
    name: String,
    role: Option<Role>,
    rank: Option<Rank>,
}

/// What this device knows of the log before it reads on.
struct Known {
    /// Where the log begins: no place, and the state in which it was begun. `None` when nobody has begun it: then nothing counts.
    start: Option<Reached>,
    accepted: Option<Accepted>,
    /// What the state file and the copies of this log are kept under.
    id: String,
    seen: Reached,
}

/// What a walk over the places has found.
struct Walk {
    at: Reached,
    /// Up to the last line that counts.
    sure: Reached,
    /// Nothing lies behind.
    is_end: bool,
    loose: Option<u64>,
    ahead: Option<u64>,
}

fn line_key(ready: &Ready, epoch: u32) -> Option<zeroize::Zeroizing<[u8; 32]>> {
    let key = match ready.epoch.checked_sub(epoch)? {
        0 => &ready.key,
        back => ready.older.get(back as usize - 1)?,
    };
    Some(blake3_derive_key(LINE_KEY, key.as_bytes()))
}

impl Space {
    /// Opens the log `name`. A log begins with its first line. `audit` is the audit of the space.
    ///
    /// # Errors
    ///
    /// `InvalidConfig` for a name that is none, `Denied` for a member that does not read.
    pub fn log(&self, name: &str) -> Result<Log<'_>> {
        if name.is_empty() || name.len() > LOG_NAME_MAX || name.chars().any(char::is_control) {
            return Err(invalid(format!("a log has a name of 1 to {LOG_NAME_MAX} bytes")));
        }
        let ready = self.ready()?;
        let key = line_key(&ready, 1).ok_or_else(|| corrupt("a log", "the first key of the space is gone"))?;
        let folder = blake3_keyed(&*key, name.as_bytes());
        Ok(Log { space: self, name: name.to_string(), folder: hex(folder.get(..16).unwrap_or(&folder)) })
    }

    /// The log in the folder `folder`, whatever its name is.
    pub(crate) fn log_in(&self, folder: &str) -> Log<'_> {
        Log { space: self, name: String::new(), folder: folder.to_string() }
    }

    /// Who did what with the members, the keys and the links of the space, oldest first. The members and the
    /// keys, and who made a link, are signed. When a link was opened or ended is the word of the service.
    ///
    /// # Errors
    ///
    /// `Denied` for a member that does not manage the space.
    pub fn audit(&self) -> Result<Vec<Line>> {
        if self.role()? != Role::Manager {
            return Err(denied("only a manager reads the audit"));
        }
        // The time of an entry is what its signer says. The order is that of the chain: an entry that claims to
        // be of last year stands where it was written.
        let (now, mut last) = (now(), 0);
        // Whoever ends a link signs it once, and once more for the files that landed in that moment.
        let mut ends = BTreeSet::new();
        let mut out: Vec<(u64, u64, (String, String), String)> = self.with_chain(|chain, people| {
            let name = |text: &str| -> Result<String> {
                self.svc.name_of(people, &azlin_seams::MemberId::from_bytes(id16("the audit", text)?))
            };
            chain
                .done
                .iter()
                // The entries that only finish a key change or a removal are no news.
                .filter(|done| {
                    use ChainOp::{Arrived, LinkEnd, Logs, Never, Seen, Sealed, Taken};
                    match &done.what {
                        LinkEnd { link, .. } => ends.insert((link.clone(), done.by)),
                        what => !matches!(what, Sealed { .. } | Seen | Arrived { .. } | Taken { .. } | Logs { .. } | Never { .. }),
                    }
                })
                .map(|done| {
                    let text = match &done.what {
                        ChainOp::Create { .. } => String::from("made the space"),
                        ChainOp::Grant { member, role } => format!("gave {} the role {role}", name(member)?),
                        ChainOp::Revoke { member } => format!("removed {}", name(member)?),
                        ChainOp::Rekey { epoch, .. } => format!("changed the key (key {epoch})"),
                        ChainOp::LinkEnd { link, .. } => format!("ended the link {link}"),
                        ChainOp::Accept { number, .. } => format!("let a log go on that has lost lines, up to the line {number}"),
                        ChainOp::Sealed { .. }
                        | ChainOp::Seen
                        | ChainOp::Arrived { .. }
                        | ChainOp::Taken { .. }
                        | ChainOp::Logs { .. }
                        | ChainOp::Never { .. } => String::new(),
                    };
                    last = done.at.min(now).max(last);
                    Ok((last, done.at, (self.svc.name_of(people, &done.by)?, hex(done.by.as_bytes())), text))
                })
                .collect::<Result<_>>()
        })?;
        // A visitor of a link is no member, and the word of the service names no id.
        let named = |name: String| (name, String::new());
        for link in history_of(self)? {
            out.push((link.created, link.created, named(link.by), format!("made the link {}", link.id)));
            out.extend(link.opens.into_iter().map(|(at, who)| (at, at, named(who), format!("opened the link {}", link.id))));
            out.extend(link.ended.map(|at| (at, at, named(String::new()), format!("the link {} ended", link.id))));
        }
        out.sort_by_key(|(place, ..)| *place);
        Ok(out
            .into_iter()
            .zip(1u64..)
            .map(|((_, at, (by, member), text), number)| Line { number, at, by, member, device: String::new(), role: None, rank: None, text })
            .collect())
    }
}

impl Log<'_> {
    fn key_of(&self, number: u64) -> String {
        format!("l/{}/{number:012}.rec", self.folder)
    }

    /// Where the copy of a place is kept.
    fn copy_of(&self, known: &Known, number: u64) -> String {
        format!("s/{}/l/{}/{number:012}.rec", hex(self.space.id.as_bytes()), known.id)
    }

    fn context(&self, number: u64) -> Vec<u8> {
        format!("space/{}/log/{}/{number}", hex(self.space.id.as_bytes()), self.folder).into_bytes()
    }

    /// The numbers from `from` on where something lies, each with its size. `near`: only as far as one listing goes.
    fn numbers(&self, from: u64, near: bool) -> Result<Vec<(u64, u64)>> {
        let folder = format!("l/{}/", self.folder);
        let prefix = if near { format!("{folder}{:09}", from / BLOCK) } else { folder.clone() };
        numbers(self.space.bucket.as_ref(), &folder, &prefix, from, |number| self.key_of(number))
    }

    /// The bytes at a number, `None` for nothing: from the copies of this device, as far as they go.
    fn bytes(&self, known: &Known, number: u64) -> Result<Option<Vec<u8>>> {
        if number <= known.seen.lines {
            if let Some(copy) = self.space.kept().get(&self.copy_of(known, number)) {
                return Ok(Some(copy));
            }
        }
        place(self.space.bucket.as_ref(), &self.key_of(number), LINE_LIMIT)
    }

    /// What this device knows of the log. Asks first whether the last line that it has read is still there, and puts back what is gone.
    fn known(&self) -> Result<Known> {
        let (start, accepted) = self.space.facts(|chain, people| {
            let old = chain.is_old(people).then_some((Hash32::ZERO, 0));
            let start = match chain.log_begun(&self.folder) {
                Some(begun) => Some(Reached { chain: begun.chain, people: begun.people, old, ..Reached::START }),
                None => old.filter(|_| !chain.has_noted_logs()).map(|old| Reached { old: Some(old), ..Reached::START }),
            };
            Ok((start, chain.accepted(&self.folder)))
        })?;
        let id = accepted.map_or_else(|| self.folder.clone(), |accepted| format!("{}-{}", self.folder, accepted.seq));
        let begun = start.unwrap_or(Reached::START);
        // It may have been begun since: then what this device has read of it is from version 1.
        let seen = self.space.seen_log(&id)?.map_or(Ok(begun), |seen| seen.reached())?;
        let seen = Reached { chain: seen.chain.max(begun.chain), people: seen.people.max(begun.people), ..seen };
        let known = Known { start, accepted, id, seen };
        if seen.lines == 0 {
            return Ok(known);
        }
        let before = Reached { lines: seen.lines - 1, hash: seen.before, ..seen };
        let there = place(self.space.bucket.as_ref(), &self.key_of(seen.lines), LINE_LIMIT)?;
        let is_same = there.as_ref().is_some_and(|bytes| before.after(Some(bytes)).hash == seen.hash);
        if is_same && !self.space.is_first_look(&known.id) {
            return Ok(known);
        }
        // Whoever is out, and puts a line of his in the place of one that this device has read, stops nobody.
        let writes_now = |line: &Signed| self.space.facts_known(|chain, people| writes_now(chain, people, &line.device, &line.member));
        let is_other = match there.filter(|_| !is_same) {
            Some(bytes) => match self.judge(&known, &before, &bytes, false)? {
                Judged::Loose => true,
                Judged::Line(line) => writes_now(&line),
                Judged::Foreign | Judged::Ahead => false,
            },
            None => false,
        };
        if is_other || (!is_same && self.space.kept().get(&self.copy_of(&known, seen.lines)).is_none()) {
            return Err(corrupt(&self.key_of(seen.lines), "this device has read another line there: somebody put the log back, or replaced the line"));
        }
        self.mend(&known)?;
        Ok(known)
    }

    /// Puts back the lines that this device has read, where they are gone or have another length.
    fn mend(&self, known: &Known) -> Result<()> {
        let (kept, drive) = (self.space.kept(), self.space.bucket.as_ref());
        let there: BTreeMap<u64, u64> = self.numbers(1, false)?.into_iter().collect();
        for number in 1..=known.seen.lines {
            let (key, copy) = (self.key_of(number), self.copy_of(known, number));
            let is_there = there.get(&number).copied();
            if is_there.is_some() && is_there == kept.size(&copy) {
                continue;
            }
            let Some(bytes) = kept.get(&copy) else { continue };
            if is_there.is_none() || place(drive, &key, LINE_LIMIT)?.as_ref() != Some(&bytes) {
                places::put_back(drive, &key, &bytes);
            }
        }
        Ok(())
    }

    /// What the bytes of the place after `before` are. `is_known`: this device has checked them before.
    fn judge(&self, known: &Known, before: &Reached, bytes: &[u8], is_known: bool) -> Result<Judged> {
        let first = self.space.facts_known(|chain, people| self.look(known, before, bytes, is_known, chain, people));
        if !matches!(first, Judged::Ahead) {
            return Ok(first);
        }
        self.space.moment()?;
        Ok(self.space.facts_known(|chain, people| self.look(known, before, bytes, is_known, chain, people)))
    }

    fn look(&self, known: &Known, before: &Reached, bytes: &[u8], is_known: bool, chain: &Chain, people: &People) -> Judged {
        let number = before.lines + 1;
        let (key, space) = (self.key_of(number), hex(self.space.id.as_bytes()));
        // Up to there an owner took what lies there as it is.
        let may_be_loose = known.accepted.is_some_and(|accepted| number <= accepted.number);
        let Some((raw, sig)) = parts(bytes) else { return Judged::Foreign };
        let signer = |by: &str| {
            let id = DeviceId::from_bytes(id16(&key, by).ok()?);
            let device = people.devices.get(&id)?;
            (is_known || device.keys.verify(&key, LINE_DOMAIN, &raw, &sig).is_ok()).then_some((id, device.member))
        };
        let loose = |(id, member): (DeviceId, MemberId)| if writes_now(chain, people, &id, &member) { Judged::Loose } else { Judged::Foreign };
        if let Ok(body) = serde_json::from_slice::<OldBody>(&raw) {
            let is_here = body.v == 1 && body.space == space && body.log == self.folder && body.number == number;
            let Some((device, member)) = signer(&body.by).filter(|_| is_here) else { return Judged::Foreign };
            let Some((last, _)) = before.old else { return Judged::Foreign };
            if body.prev != hex(last.as_bytes()) && !may_be_loose {
                return loose((device, member));
            }
            let kind = Kind::Old { raw: hash32(LINE_HASH, &[&raw]), epoch: body.epoch, text: body.text };
            return Judged::Line(Box::new(Signed { device, member, at: body.at, kind }));
        }
        let Ok(body) = serde_json::from_slice::<Body>(&raw) else { return Judged::Foreign };
        if body.v != LINE_VERSION || body.space != space || body.log != self.folder || body.number != number || body.chain == 0 || body.people == 0 {
            return Judged::Foreign;
        }
        let Ok(id) = id16(&key, &body.by).map(DeviceId::from_bytes) else { return Judged::Foreign };
        let device = people.devices.get(&id);
        if device.is_some() && signer(&body.by).is_none() {
            return Judged::Foreign;
        }
        if people.never_was(bytes, body.people) || chain.never_was(bytes, body.chain) {
            return Judged::Foreign;
        }
        if body.people > people.next || body.chain > chain.next {
            let is_out = people.is_removed(&id) && body.people > people.next;
            return if is_out { Judged::Foreign } else { Judged::Ahead };
        }
        // Whoever joined after the state that it names did not sign it in that state.
        let Some(device) = device.filter(|_| people.has_joined(&id, body.people)) else { return Judged::Foreign };
        let is = |hash: Option<Hash32>, named: &str| hash.is_some_and(|hash| hex(hash.as_bytes()) == named);
        if !is(chain.head_as_of(body.chain), &body.chain_head) || !is(people.head_as_of(body.people), &body.people_head) {
            return Judged::Foreign;
        }
        if body.prev != hex(before.hash.as_bytes()) && !may_be_loose {
            return loose((id, device.member));
        }
        let kind = Kind::New { chain: body.chain, people: body.people, text: body.epoch.zip(body.text) };
        Judged::Line(Box::new(Signed { device: id, member: device.member, at: body.at, kind }))
    }

    /// Who wrote the line, when it counts: `at` is the state after it.
    fn writer(&self, line: &Signed, at: &Reached) -> Result<Option<Writer>> {
        self.space.facts_known(|chain, people| {
            let name = || self.space.svc.name_of(people, &line.member);
            let text = match &line.kind {
                Kind::New { text, .. } => text,
                Kind::Old { epoch, .. } => {
                    // Under an older key than a line before it: of somebody who had left the space.
                    let counts = *epoch > 0 && at.old.is_some_and(|(_, newest)| *epoch == newest) && *epoch <= chain.epoch();
                    return counts.then(|| Ok(Writer { name: name()?, role: None, rank: None })).transpose();
                }
            };
            let role = chain.role_as_of(&line.member, at.chain).map(Role::from);
            let rank = people.members.get(&line.member).map_or(Rank::Member, |member| member.rank_as_of(at.people));
            let writes = matches!(role, Some(Role::Manager | Role::Editor)) || (text.is_none() && rank == Rank::Owner);
            if !writes || !people.is_active(&line.device, at.people) {
                return Ok(None);
            }
            Ok(Some(Writer { name: name()?, role, rank: Some(rank) }))
        })
    }

    /// Goes over the places after `from`, up to the place `to` at most. `each` gets every line that counts, and answers whether to go on.
    fn walk(&self, known: &Known, from: Reached, to: u64, each: &mut dyn FnMut(&Signed, Writer, &Reached) -> Result<bool>) -> Result<Walk> {
        let mut walk = Walk { at: from, sure: from, is_end: false, loose: None, ahead: None };
        if known.start.is_none() {
            return Ok(Walk { is_end: true, ..walk });
        }
        let mut read: Vec<(u64, Vec<u8>)> = Vec::new();
        while walk.at.lines < to {
            let before = walk.at;
            let number = before.lines + 1;
            let is_known = number <= known.seen.lines;
            let bytes = self.bytes(known, number)?;
            let mut after = before.after(bytes.as_deref());
            let mut goes_on = true;
            match &bytes {
                None if known.accepted.is_some_and(|accepted| number < accepted.number) => {}
                None => {
                    walk.is_end = true;
                    break;
                }
                Some(bytes) => match self.judge(known, &before, bytes, is_known)? {
                    Judged::Foreign => {}
                    // Everything before the first place after a line that counts is certain.
                    Judged::Loose if walk.sure.lines == before.lines => {}
                    Judged::Loose => walk.loose = walk.loose.or(Some(number)),
                    Judged::Ahead => {
                        (walk.is_end, walk.ahead) = (true, Some(number));
                        break;
                    }
                    Judged::Line(line) => {
                        match &line.kind {
                            Kind::Old { raw, epoch, .. } => after.old = after.old.map(|(_, newest)| (*raw, newest.max(*epoch))),
                            Kind::New { chain, people, .. } => {
                                (after.chain, after.people, after.old) = (after.chain.max(*chain), after.people.max(*people), None);
                            }
                        }
                        if let Some(writer) = self.writer(&line, &after)? {
                            (walk.sure, walk.loose) = (after, None);
                            goes_on = each(&line, writer, &after)?;
                        }
                    }
                },
            }
            walk.at = after;
            if number == known.seen.lines && after.hash != known.seen.hash {
                return Err(corrupt(&self.key_of(number), "the lines before it are other ones than this device has read"));
            }
            if known.accepted.is_some_and(|accepted| number == accepted.number && after.hash != accepted.hash) {
                return Err(corrupt(&self.key_of(number), "the lines up to it are other ones than an owner let the log go on with"));
            }
            if !is_known {
                read.extend(bytes.map(|bytes| (number, bytes)));
            }
            if walk.sure.lines == number {
                read.drain(..).for_each(|(number, bytes)| self.space.kept().put(&self.copy_of(known, number), &bytes));
            }
            if !goes_on {
                break;
            }
        }
        if walk.sure.lines > known.seen.lines {
            self.space.remember_log(&known.id, Seen::of(&walk.sure))?;
        }
        if walk.sure.lines > 0 {
            self.space.log_reached(&known.id, walk.sure);
        }
        Ok(walk)
    }

    /// The newest point at or before the place `lines` that this device knows.
    fn point(&self, known: &Known, lines: u64) -> Reached {
        let start = known.start.unwrap_or(Reached::START);
        let near = self.space.log_point(&known.id, lines).unwrap_or(start);
        let near = Reached { chain: near.chain.max(start.chain), people: near.people.max(start.people), ..near };
        if known.seen.lines <= lines && known.seen.lines > near.lines { known.seen } else { near }
    }

    /// Whether the log ends where the walk ended. Not when this device has read more, not when somebody who writes here signed a line behind it, and not
    /// when the last ones do not follow.
    fn check_end(&self, known: &Known, walk: &Walk) -> Result<()> {
        let last = walk.at.lines;
        if known.start.is_none() {
            return Ok(());
        }
        if last < known.seen.lines {
            return Err(damaged(&self.key_of(last + 1), "the line is gone"));
        }
        if let Some(number) = walk.loose {
            let why = "it does not follow what lies before it: something was exchanged, or whoever signed it pretends it and has to be removed";
            return Err(damaged(&self.key_of(number), why));
        }
        let near = self.space.end_of_log(&known.id);
        if walk.ahead.is_some() || near == Some(last) {
            return Ok(());
        }
        let behind = self.numbers(last + 1, near.is_some())?;
        if behind.first().is_some_and(|(number, _)| *number == last + 1) {
            // It came just now.
            return Ok(());
        }
        for (number, _) in behind.into_iter().take(LOOKED_AT_MAX) {
            let Some(bytes) = place(self.space.bucket.as_ref(), &self.key_of(number), LINE_LIMIT)? else { continue };
            // Nothing is known of what lies before it. So it does not follow, when somebody who writes here signed it.
            let before = Reached { lines: number - 1, old: Some((Hash32::ZERO, 0)), ..Reached::START };
            if matches!(self.judge(known, &before, &bytes, false)?, Judged::Loose) {
                return Err(damaged(&self.key_of(last + 1), format!("the line is missing, and there is one with the number {number}")));
            }
        }
        self.space.log_ends(&known.id, last);
        Ok(())
    }

    /// The end of the log, for one who writes: what names a state that is not there is settled first.
    fn tail(&self) -> Result<Reached> {
        for looks in 0..64 {
            let known = self.known()?;
            let walk = self.walk(&known, known.seen, u64::MAX, &mut |_, _, _| Ok(true))?;
            self.check_end(&known, &walk)?;
            match walk.ahead {
                None => return Ok(walk.at),
                // A file server can answer from a moment ago.
                Some(_) if looks < LOOKS => std::thread::sleep(LOOK_AGAIN),
                Some(number) => self.settle_ahead(number)?,
            }
        }
        Err(conflict("a log (lines that name what is not there come faster than they are settled)"))
    }

    /// Takes the place where the state would have been that the line `number` names: so it never was, and the line does not count.
    fn settle_ahead(&self, number: u64) -> Result<()> {
        let mut files = Vec::new();
        let mut is_people = false;
        while files.len() < LOOKED_AT_MAX {
            let Some(bytes) = place(self.space.bucket.as_ref(), &self.key_of(number + files.len() as u64), LINE_LIMIT)? else { break };
            if files.is_empty() {
                let named = parts(&bytes).and_then(|(raw, _)| serde_json::from_slice::<Body>(&raw).ok()).map_or(0, |body| body.people);
                is_people = named > self.space.facts(|_, people| Ok(people.next))?;
            }
            files.push(file_hash(&bytes));
        }
        if files.is_empty() {
            return Ok(());
        }
        if is_people {
            return self.space.svc.append(&PeopleOp::Never { files }, None).map(|_| ());
        }
        self.space.sign_by_right(&ChainOp::Never { files })
    }

    /// The number of the last place, 0 in an empty log. The last ones need not be lines that count.
    ///
    /// # Errors
    ///
    /// As [`Log::read`].
    pub fn end(&self) -> Result<u64> {
        if self.name == AUDIT {
            return Err(invalid("the audit has no lines of its own"));
        }
        let known = self.known()?;
        let walk = self.walk(&known, known.seen, u64::MAX, &mut |_, _, _| Ok(true))?;
        self.check_end(&known, &walk)?;
        Ok(walk.at.lines)
    }

    /// The mark of the place `number`: its running hash, which holds every place before it. A reader that keeps it sees when the log is another one:
    /// an owner let it go on without some lines ([`Log::accept`]). `None` when the log ends before.
    ///
    /// # Errors
    ///
    /// As [`Log::read`].
    pub fn mark(&self, number: u64) -> Result<Option<String>> {
        let known = self.known()?;
        let walk = self.walk(&known, self.point(&known, number), number, &mut |_, _, _| Ok(true))?;
        Ok((walk.at.lines == number).then(|| hex(walk.at.hash.as_bytes())))
    }

    /// Lets the log go on with the lines that are there, for everybody, when some are gone or were exchanged and no device has them any more. What is
    /// lost stays lost, and what lies there now counts as it is: look at it first. Answers the number of the last line.
    ///
    /// # Errors
    ///
    /// `Denied` for a device whose member is no owner of the account, `NotFound` for a log without a line.
    pub fn accept(&self) -> Result<u64> {
        if self.name == AUDIT || !self.space.svc.is_owner()? {
            return Err(denied("only an owner of the account lets a log go on that has lost lines"));
        }
        let last = self.numbers(1, false)?.last().map(|(number, _)| *number).ok_or_else(|| crate::util::missing("the log"))?;
        let mut at = Reached::START;
        while at.lines < last {
            at = at.after(place(self.space.bucket.as_ref(), &self.key_of(at.lines + 1), LINE_LIMIT)?.as_deref());
        }
        self.space.sign_by_right(&ChainOp::Accept { log: self.folder.clone(), number: last, hash: hex(at.hash.as_bytes()) })?;
        Ok(last)
    }

    /// Adds a line and answers its number. It goes behind whatever lies there.
    ///
    /// # Errors
    ///
    /// `Denied` for a member that does not write here and for the audit, `InvalidConfig` for a line
    /// that is too long, `Corrupt` as [`Log::read`].
    pub fn append(&self, text: &str) -> Result<u64> {
        if self.name == AUDIT {
            return Err(denied("nobody writes the audit: it is read from what was done"));
        }
        if text.len() > LINE_MAX {
            return Err(invalid(format!("a line has at most {LINE_MAX} bytes, this one has {}", text.len())));
        }
        self.write(Some(text))
    }

    /// Adds a line, or for `None` one that says nothing.
    fn write(&self, text: Option<&str>) -> Result<u64> {
        let keys = &self.space.svc.me.keys;
        if self.space.facts(|_, people| Ok(people.format < 2))? {
            return Err(denied("this account was made by an older version: an owner opens it with this version of the program first"));
        }
        for _ in 0..64 {
            let ready = text.map(|_| self.space.ready_to_write("a viewer writes no log")).transpose()?;
            if self.space.facts(|chain, _| Ok(chain.log_begun(&self.folder).is_none()))? {
                self.space.sign_by_right(&ChainOp::Logs { folders: vec![self.folder.clone()] })?;
            }
            let at = self.tail()?;
            // The state after the lines: nobody who wrote one of them knew more. And the key and the right that were asked before still hold in it.
            let moment = self.space.moment()?;
            if !self.space.writes_in(&moment, ready.as_ref().map(|ready| ready.epoch))? {
                continue;
            }
            let number = at.lines + 1;
            let sealed = match text.zip(ready.as_ref()) {
                Some((text, ready)) => {
                    let key = line_key(ready, ready.epoch).ok_or_else(|| corrupt("a log", "the key of the space is gone"))?;
                    Some((ready.epoch, b64(&seal("a line of a log", &*key, &self.context(number), text.as_bytes())?)))
                }
                None => None,
            };
            let (epoch, text) = sealed.unzip();
            let body = Body {
                v: LINE_VERSION,
                space: hex(self.space.id.as_bytes()),
                log: self.folder.clone(),
                number,
                prev: hex(at.hash.as_bytes()),
                at: now(),
                by: hex(keys.id.as_bytes()),
                chain: moment.chain,
                chain_head: hex(moment.chain_head.as_bytes()),
                people: moment.people,
                people_head: hex(moment.people_head.as_bytes()),
                epoch,
                text,
            };
            let raw = serde_json::to_vec(&body).map_err(|e| corrupt("a line of a log", e.to_string()))?;
            let entry = Entry { body: b64(&raw), sig: b64(&keys.sign(LINE_DOMAIN, &raw)?) };
            let bytes = serde_json::to_vec(&entry).map_err(|e| corrupt("a line of a log", e.to_string()))?;
            let (drive, key) = (self.space.bucket.as_ref(), self.key_of(number));
            // A drive that sends a write again can refuse the second one because the first is there.
            if create(drive, &key, &bytes)? || place(drive, &key, LINE_LIMIT)?.as_ref() == Some(&bytes) {
                // This device remembers its own line like any other.
                let known = self.known()?;
                self.walk(&known, known.seen, number, &mut |_, _, _| Ok(true))?;
                return Ok(number);
            }
        }
        Err(conflict("a log (too many devices write it)"))
    }

    /// The lines from the number `from` on (the first is 1), at most `count` of them. A device that has not read the log yet follows it from its first
    /// line, wherever it begins.
    ///
    /// # Errors
    ///
    /// `Corrupt` for a line that is missing or was exchanged, and for a log that is another one than this device has read; `Denied` for a member that
    /// does not read.
    pub fn read(&self, from: u64, count: usize) -> Result<Vec<Line>> {
        let from = from.max(1);
        let count = count.min(PAGE_MAX);
        if self.name == AUDIT {
            return Ok(self.space.audit()?.into_iter().filter(|l| l.number >= from).take(count).collect());
        }
        let mut ready = self.space.ready()?;
        let mut out = Vec::new();
        if count == 0 {
            return Ok(out);
        }
        let known = self.known()?;
        let walk = self.walk(&known, self.point(&known, from - 1), u64::MAX, &mut |line, writer, at| {
            let (Kind::New { text: Some((epoch, text)), .. } | Kind::Old { epoch, text, .. }) = &line.kind else { return Ok(true) };
            if at.lines < from {
                return Ok(true);
            }
            if *epoch > ready.epoch {
                ready = self.space.ready()?;
            }
            // Whoever signed what nobody can read wrote nothing.
            if let Some(text) = self.text_of(at.lines, *epoch, text, &ready) {
                let Writer { name: by, role, rank } = writer;
                let (member, device) = (hex(line.member.as_bytes()), hex(line.device.as_bytes()));
                out.push(Line { number: at.lines, at: line.at, by, member, device, role, rank, text });
            }
            Ok(out.len() < count)
        })?;
        if walk.is_end {
            self.check_end(&known, &walk)?;
        }
        Ok(out)
    }

    fn text_of(&self, number: u64, epoch: u32, text: &str, ready: &Ready) -> Option<String> {
        let key = self.key_of(number);
        let sealed = unb64(&key, text).ok()?;
        let text = unseal(&key, &*line_key(ready, epoch).filter(|_| epoch > 0)?, &self.context(number), &sealed).ok()?;
        String::from_utf8(text.to_vec()).ok()
    }

    /// Whether this log has a line from after the last time that somebody lost something: a role in the space or a part of it, a rank, a device, the
    /// account. Until then whoever lost it can still sign a line as of before. The library writes such lines itself when a manager looks at the space.
    ///
    /// # Errors
    ///
    /// As [`Log::read`].
    pub fn is_settled(&self) -> Result<bool> {
        let moment = self.space.moment()?;
        let known = self.known()?;
        let walk = self.walk(&known, known.seen, u64::MAX, &mut |_, _, _| Ok(true))?;
        self.check_end(&known, &walk)?;
        // One that nobody has begun begins with whoever is still here.
        Ok(known.start.is_none() || is_after(&walk.at, &moment))
    }

    /// Writes a line that says nothing, when the log has none from after the last loss.
    pub(crate) fn close(&self, moment: &Moment) -> Result<()> {
        if is_after(&self.tail()?, moment) {
            return Ok(());
        }
        self.write(None).map(|_| ())
    }
}

fn writes_now(chain: &Chain, people: &People, device: &DeviceId, member: &MemberId) -> bool {
    matches!(chain.role(member).map(Role::from), Some(Role::Manager | Role::Editor)) && people.is_active(device, people.next)
}

fn is_after(at: &Reached, moment: &Moment) -> bool {
    // A line of version 1 does not say when it was signed: they end with the first line of this version.
    at.old.is_none() && at.chain >= moment.chain_loss && at.people >= moment.people_loss
}

/// The body and the signature of the bytes of a line.
fn parts(bytes: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    let entry: Entry = serde_json::from_slice(bytes).ok().filter(|_| bytes.len() as u64 <= LINE_LIMIT.max)?;
    Some((unb64("a line", &entry.body).ok()?, unb64("a line", &entry.sig).ok()?))
}

#[cfg(test)]
#[path = "log_test.rs"]
pub(crate) mod log_test;
