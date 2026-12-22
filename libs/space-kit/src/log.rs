//! The logs of a space: lines that are only added, in one order for everybody.
//!
//! `l/<log>/<number>.rec` is one line. It is sealed under the space key and signed by the device that
//! wrote it. A number is taken with "only when nothing is there", and nothing is ever written over, so the order is
//! the drive's.
//!
//! **The running hash.** Each place of a log has a hash over the hash of the place before it and its own bytes, whatever they are. A line names the
//! hash of the place before it. So a line holds everything before it, also bytes that nobody signed: whoever changes, takes out or puts in
//! something in the middle breaks what every later line says. A device keeps the hash of the last place it has seen. What a server can do is keep the
//! newest lines back from a device that has not seen them.
//!
//! **Which lines count.** A line names the state it was written in: how many entries the chain of the space and the people log had, and the hash
//! of the newest one of each. Its member is judged as of the newest state that this line or one before it names. So nobody loses a line because
//! another one names more, and somebody whose role ended, or who was removed, signs nothing that counts once the log has a line from after it:
//! whoever ends a role or removes somebody writes a line right after ([`Log::is_settled`]). Every reader comes to the same answer, because it
//! depends on nothing but the bytes before and the chain.
//!
//! Every reader passes over bytes that no device of the account signed for this place, and over a line of somebody who may not write. A signed line
//! that nobody can judge stops the readers: it names a state that is not there (and could come to be there: whoever signs the next entry of the
//! people log knows its hash before the others do), another history of the account, another line before it, or it is of a newer version. Who writes
//! goes on behind it. An owner looks at it and takes the place out ([`Log::skip`]). That is an entry of the chain, so it holds for everybody, also
//! for whoever has read the line in between.
//!
//! Whatever is decided by the lines of a log is decided with the ids, the role and the rank of each ([`Line`]), never with the
//! name of the writer or the rank it has today: a name can be given again, an id cannot.
//!
//! The audit of a space is a log nobody writes: it is read from the signed chain and the links.

use std::collections::BTreeSet;

use azlin_seams::{hash32, DeviceId, Domain, Hash32, MemberId};
use azul_crypto::kdf::{blake3_derive_key, blake3_keyed};
use azul_storage::{ops::list_all_fresh, Limit};
use serde::{Deserialize, Serialize};

use crate::{
    chain::{Chain, ChainOp},
    keys::id16,
    links::history_of,
    people::{People, Rank},
    space::{Ready, Role, Space},
    util::{b64, conflict, corrupt, create, denied, hex, invalid, now, of_the_drive, read, seal, unb64, unhex, unseal, Result},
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

/// A line of a log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    /// Its number, from 1.
    pub number: u64,
    /// When it was written, in seconds since 1970, by the clock of the device that wrote it.
    pub at: u64,
    /// The name of the member who wrote it.
    pub by: String,
    /// The id of that member, in hexadecimal digits.
    pub member: String,
    /// The id of the device it was written on. Empty in the audit.
    pub device: String,
    /// What the member could do in the space when it wrote the line. `None` in the audit.
    pub role: Option<Role>,
    /// And in the account. `None` in the audit.
    pub rank: Option<Rank>,
    /// The text.
    pub text: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Body {
    v: u32,
    space: String,
    log: String,
    number: u64,
    prev: String,
    at: u64,
    by: String,
    epoch: u32,
    /// How many entries the chain of the space had, and the hash of the newest one.
    chain: u64,
    chain_head: String,
    /// The same of the people log.
    people: u64,
    people_head: String,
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

/// The version of the form of a line: 1 did not name the state it was written in.
const LINE_VERSION: u32 = 2;

/// The most entries that a line can say a log had: more than a chain or a people log takes.
const ENTRIES_MAX: u64 = 1 << 32;
/// The hash of a place whose bytes are too many to be read.
const TOO_BIG: &str = "azlin-space-kit log: too big v1";
/// How often a state that is not there is looked for, and how long between: a file server can answer from a moment ago.
const LOOKS: usize = 3;
const LOOK_AGAIN: std::time::Duration = std::time::Duration::from_millis(250);

/// The last place of a log that this device has seen, with the running hash before it: that it is still there can be asked with one request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Seen {
    pub(crate) number: u64,
    before: String,
    hash: String,
}

/// What the places up to one say: the running hash, and the newest state that a line names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Reached {
    pub(crate) lines: u64,
    pub(crate) hash: Hash32,
    chain: u64,
    people: u64,
    /// How many of these places an owner had taken out.
    skipped: usize,
}

impl Reached {
    pub(crate) const START: Reached = Reached { lines: 0, hash: Hash32::ZERO, chain: 0, people: 0, skipped: 0 };
}

/// The bytes of a place.
enum Bytes {
    Some(Vec<u8>),
    TooBig,
}

impl Bytes {
    /// The running hash with this place.
    fn after(&self, before: &Hash32) -> Hash32 {
        match self {
            Bytes::Some(bytes) => hash32(LINE_HASH, &[before.as_bytes(), bytes]),
            Bytes::TooBig => hash32(TOO_BIG, &[before.as_bytes()]),
        }
    }
}

/// What a look at the bytes of a place says.
enum Judged {
    /// No device of the account signed them for this place, or they are no line. For good.
    Foreign,
    /// They name a state that this device has not seen.
    Later,
    /// Signed, and nobody can say what it is: why.
    Stop(&'static str),
    Line(Box<Signed>),
}

struct Signed {
    body: Body,
    member: MemberId,
}

/// The step to the next place.
enum Step {
    End,
    /// Nobody reads over the place with this number: why.
    Stop(u64, &'static str),
    Next(Reached, Option<Box<Signed>>),
}

/// What a line of any version begins with.
#[derive(Deserialize)]
struct Head {
    v: u32,
    space: String,
    log: String,
    number: u64,
    prev: String,
    by: String,
    chain: u64,
    chain_head: String,
    people: u64,
    people_head: String,
}

fn line_key(ready: &Ready, epoch: u32) -> Result<zeroize::Zeroizing<[u8; 32]>> {
    let key = match ready.epoch.checked_sub(epoch) {
        Some(0) => Some(&ready.key),
        Some(back) => ready.older.get(back as usize - 1),
        None => None,
    };
    key.map(|key| blake3_derive_key(LINE_KEY, key.as_bytes())).ok_or_else(|| corrupt("a log", "the key of its epoch is gone"))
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
        let folder = blake3_keyed(&*line_key(&ready, 1)?, name.as_bytes());
        Ok(Log { space: self, name: name.to_string(), folder: hex(folder.get(..16).unwrap_or(&folder)) })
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
                    use ChainOp::{Arrived, LinkEnd, Seen, Sealed, Taken};
                    match &done.what {
                        LinkEnd { link, .. } => ends.insert((link.clone(), done.by)),
                        what => !matches!(what, Sealed { .. } | Seen | Arrived { .. } | Taken { .. }),
                    }
                })
                .map(|done| {
                    let text = match &done.what {
                        ChainOp::Create { .. } => String::from("made the space"),
                        ChainOp::Grant { member, role } => format!("gave {} the role {role}", name(member)?),
                        ChainOp::Revoke { member } => format!("removed {}", name(member)?),
                        ChainOp::Rekey { epoch, .. } => format!("changed the key (key {epoch})"),
                        ChainOp::LinkEnd { link, .. } => format!("ended the link {link}"),
                        ChainOp::Skip { number, .. } => format!("took the line {number} out of a log"),
                        ChainOp::Sealed { .. } | ChainOp::Seen | ChainOp::Arrived { .. } | ChainOp::Taken { .. } => String::new(),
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

    fn context(&self, number: u64) -> Vec<u8> {
        format!("space/{}/log/{}/{number}", hex(self.space.id.as_bytes()), self.folder).into_bytes()
    }

    /// The bytes at the number `number`; `None` for nothing.
    fn bytes(&self, number: u64) -> Result<Option<Bytes>> {
        let key = self.key_of(number);
        let drive = self.space.bucket.as_ref();
        match read(drive, &key, LINE_LIMIT) {
            Ok(bytes) => Ok(bytes.map(Bytes::Some)),
            Err(e) if of_the_drive(&e) => Err(e),
            Err(e) => match drive.head(&key) {
                Ok(there) if there.size > LINE_LIMIT.max => Ok(Some(Bytes::TooBig)),
                _ => Err(e),
            },
        }
    }

    /// What the bytes are, for the place `number` after the running hash `before`.
    fn judge(&self, number: u64, before: &Hash32, bytes: &Bytes) -> Result<Judged> {
        let Bytes::Some(bytes) = bytes else { return Ok(Judged::Foreign) };
        let key = self.key_of(number);
        let Some((raw, sig)) = parts(bytes) else { return Ok(Judged::Foreign) };
        let Ok(head) = serde_json::from_slice::<Head>(&raw) else { return Ok(Judged::Foreign) };
        let Ok(device) = id16(&key, &head.by).map(DeviceId::from_bytes) else { return Ok(Judged::Foreign) };
        let is_here = head.space == hex(self.space.id.as_bytes()) && head.log == self.folder && head.number == number;
        if !is_here || !(1..ENTRIES_MAX).contains(&head.chain) || !(1..ENTRIES_MAX).contains(&head.people) {
            return Ok(Judged::Foreign);
        }
        let look = |chain: &Chain, people: &People| {
            let signer = people.devices.get(&device);
            if signer.is_some_and(|signer| signer.keys.verify(&key, LINE_DOMAIN, &raw, &sig).is_err()) {
                return Judged::Foreign;
            }
            if head.people > people.next || head.chain > chain.next {
                return Judged::Later;
            }
            // Whoever joined after the state that it names did not sign it as of then.
            let Some(signer) = signer.filter(|_| people.has_joined(&device, head.people)) else { return Judged::Foreign };
            let is = |hash: Option<Hash32>, named: &str| hash.is_some_and(|hash| hex(hash.as_bytes()) == named);
            if !is(chain.head_as_of(head.chain), &head.chain_head) || !is(people.head_as_of(head.people), &head.people_head) {
                return Judged::Stop("it names another history of the space or the account than this device has read");
            }
            if head.prev != hex(before.as_bytes()) {
                return Judged::Stop("it does not follow what lies before it");
            }
            if head.v > LINE_VERSION {
                return Judged::Stop("it is of a newer version of this program");
            }
            let body = serde_json::from_slice::<Body>(&raw).ok().filter(|body| body.v == LINE_VERSION && body.epoch > 0 && body.epoch <= chain.epoch_as_of(head.chain));
            body.map_or(Judged::Foreign, |body| Judged::Line(Box::new(Signed { body, member: signer.member })))
        };
        let mut judged = self.space.with_chain(|chain, people| Ok(look(chain, people)))?;
        for again in 0..LOOKS {
            if !matches!(judged, Judged::Later) {
                return Ok(judged);
            }
            if again > 0 {
                std::thread::sleep(LOOK_AGAIN);
            }
            self.space.moment()?;
            judged = self.space.with_chain(|chain, people| Ok(look(chain, people)))?;
        }
        Ok(if matches!(judged, Judged::Later) { Judged::Stop("it names a state of the space or the account that is not there") } else { judged })
    }

    /// The step from `before` to the next place. `skipped`: the places that an owner took out.
    fn step(&self, before: &Reached, skipped: &BTreeSet<u64>) -> Result<Step> {
        let number = before.lines + 1;
        let Some(bytes) = self.bytes(number)? else { return Ok(Step::End) };
        let after = Reached { lines: number, hash: bytes.after(&before.hash), ..*before };
        if skipped.contains(&number) {
            return Ok(Step::Next(Reached { skipped: before.skipped + 1, ..after }, None));
        }
        Ok(match self.judge(number, &before.hash, &bytes)? {
            Judged::Foreign => Step::Next(after, None),
            Judged::Line(line) => Step::Next(Reached { chain: before.chain.max(line.body.chain), people: before.people.max(line.body.people), ..after }, Some(line)),
            Judged::Stop(why) => Step::Stop(number, why),
            Judged::Later => Step::Stop(number, "it names a state that is not there"),
        })
    }

    fn skipped(&self) -> Result<BTreeSet<u64>> {
        self.space.with_chain(|chain, _| Ok(chain.skipped(&self.folder)))
    }

    /// The newest point at or before `lines` that this device read, as far as the same places were taken out then.
    fn known(&self, lines: u64, skipped: &BTreeSet<u64>) -> Reached {
        let is_right = |point: &Reached| skipped.range(..=point.lines).count() == point.skipped;
        self.space.log_points(&self.folder, lines).into_iter().find(is_right).unwrap_or(Reached::START)
    }

    /// What the places up to `lines` say; `None` when the log ends before.
    fn reached(&self, lines: u64) -> Result<Option<Reached>> {
        let skipped = self.skipped()?;
        let mut at = self.known(lines, &skipped);
        while at.lines < lines {
            match self.step(&at, &skipped)? {
                Step::End => return Ok(None),
                Step::Stop(number, why) => return Err(corrupt(&self.key_of(number), why)),
                Step::Next(next, _) => at = next,
            }
        }
        self.space.log_reached(&self.folder, at);
        Ok(Some(at))
    }

    /// The numbers of the places behind `last` where something lies. A name that is not exactly one of this log is nobody's.
    fn behind(&self, last: u64) -> Result<Vec<u64>> {
        let folder = format!("l/{}/", self.folder);
        let number = |key: &str| key.strip_prefix(&folder)?.strip_suffix(".rec")?.parse::<u64>().ok().filter(|number| self.key_of(*number) == key);
        Ok(list_all_fresh(self.space.bucket.as_ref(), &folder)?.iter().filter_map(|object| number(&object.key)).filter(|number| *number > last).collect())
    }

    /// Nothing lies after the place `last`: is that the end? Not when this device has seen more, and not when a device of the account signed something
    /// behind it: then a line is missing.
    fn check_end(&self, last: u64) -> Result<()> {
        if self.space.seen_log(&self.folder)?.is_some_and(|seen| seen.number > last) {
            return Err(corrupt(&self.key_of(last + 1), "this device has seen more lines: the log was put back, or some were taken away"));
        }
        let skipped = self.skipped()?;
        for number in self.behind(last)?.into_iter().filter(|number| !skipped.contains(number)) {
            let is_signed = match self.bytes(number)? {
                Some(bytes) => !matches!(self.judge(number, &Hash32::ZERO, &bytes)?, Judged::Foreign),
                None => false,
            };
            if is_signed {
                return Err(corrupt(&self.key_of(last + 1), format!("the line is missing, and there is one with the number {number}")));
            }
        }
        Ok(())
    }

    /// The last place that this device has seen is still what it was.
    fn check_seen(&self) -> Result<()> {
        let Some(seen) = self.space.seen_log(&self.folder)? else { return Ok(()) };
        let before = Hash32::from_bytes(unhex::<32>("a log", &seen.before)?);
        let is_there = self.bytes(seen.number)?.is_some_and(|bytes| hex(bytes.after(&before).as_bytes()) == seen.hash);
        if is_there {
            Ok(())
        } else {
            Err(corrupt(&self.key_of(seen.number), "this device has seen another line there: the log was put back or replaced"))
        }
    }

    /// The last place and the running hash, whatever the places hold. Nothing is judged: a writer goes on behind a line that stops the readers.
    fn tail(&self) -> Result<(u64, Hash32)> {
        let (mut last, mut hash) = (0, Hash32::ZERO);
        if let Some(seen) = self.space.seen_log(&self.folder)? {
            (last, hash) = (seen.number, Hash32::from_bytes(unhex::<32>("a log", &seen.hash)?));
        }
        while let Some(bytes) = self.bytes(last + 1)? {
            let before = hash;
            (last, hash) = (last + 1, bytes.after(&before));
            self.remember(last, &before, &hash)?;
        }
        self.check_end(last)?;
        Ok((last, hash))
    }

    fn remember(&self, number: u64, before: &Hash32, hash: &Hash32) -> Result<()> {
        self.space.remember_log(&self.folder, Seen { number, before: hex(before.as_bytes()), hash: hex(hash.as_bytes()) })
    }

    /// The number of the last place, 0 in an empty log. The last ones need not be lines that count.
    ///
    /// # Errors
    ///
    /// What the drive says, and `Corrupt` when a line is gone.
    pub fn end(&self) -> Result<u64> {
        if self.name == AUDIT {
            return Err(invalid("the audit has no lines of its own"));
        }
        self.check_seen()?;
        self.tail().map(|(last, _)| last)
    }

    /// The mark of the place `number`: its running hash, which holds every place before it. A reader that keeps it sees when the log was put back or
    /// is another one. `None` when the log ends before.
    ///
    /// # Errors
    ///
    /// As [`Log::read`].
    pub fn mark(&self, number: u64) -> Result<Option<String>> {
        Ok(self.reached(number)?.map(|reached| hex(reached.hash.as_bytes())))
    }

    /// The places that an owner took out ([`Log::skip`]). A reader that decides something by the lines starts over when they are other ones than before:
    /// a line that it has read can be among them.
    ///
    /// # Errors
    ///
    /// What the drive says.
    pub fn skips(&self) -> Result<Vec<u64>> {
        Ok(self.skipped()?.into_iter().collect())
    }

    /// The place that stops the readers, and why; `None` when there is none.
    ///
    /// # Errors
    ///
    /// What the drive says.
    pub fn stopped_at(&self) -> Result<Option<(u64, String)>> {
        let skipped = self.skipped()?;
        let mut at = self.known(u64::MAX, &skipped);
        loop {
            match self.step(&at, &skipped)? {
                Step::End => return Ok(None),
                Step::Stop(number, why) => return Ok(Some((number, why.to_string()))),
                Step::Next(next, _) => at = next,
            }
        }
    }

    /// Takes the place `number` out, for everybody and for good: what lies there does not count. For a line that stops the readers
    /// ([`Log::stopped_at`]).
    ///
    /// # Errors
    ///
    /// `Denied` for a device whose member is no owner of the account.
    pub fn skip(&self, number: u64) -> Result<()> {
        if self.name == AUDIT || !self.space.svc.is_owner()? {
            return Err(denied("only an owner of the account takes a line out"));
        }
        self.space.sign(&ChainOp::Skip { log: self.folder.clone(), number }).map(|_| ())
    }

    /// Adds a line and answers its number. It goes behind whatever lies there.
    ///
    /// # Errors
    ///
    /// `Denied` for a member that does not write here and for the audit, `InvalidConfig` for a line
    /// that is too long, `Corrupt` for a log that was put back.
    pub fn append(&self, text: &str) -> Result<u64> {
        if self.name == AUDIT {
            return Err(denied("nobody writes the audit: it is read from what was done"));
        }
        if text.len() > LINE_MAX {
            return Err(invalid(format!("a line has at most {LINE_MAX} bytes, this one has {}", text.len())));
        }
        self.check_seen()?;
        let keys = &self.space.svc.me.keys;
        for _ in 0..64 {
            let (last, before) = self.tail()?;
            // The state after the lines: nobody who wrote one of them knew more. And the key and the right that were asked before still hold in it.
            let ready = self.space.ready_to_write("a viewer writes no log")?;
            let moment = self.space.moment()?;
            if !self.space.writes_in(&moment, ready.epoch)? {
                continue;
            }
            let number = last + 1;
            let sealed = seal("a line of a log", &*line_key(&ready, ready.epoch)?, &self.context(number), text.as_bytes())?;
            let body = Body {
                v: LINE_VERSION,
                space: hex(self.space.id.as_bytes()),
                log: self.folder.clone(),
                number,
                prev: hex(before.as_bytes()),
                at: now(),
                by: hex(keys.id.as_bytes()),
                epoch: ready.epoch,
                chain: moment.chain,
                chain_head: hex(moment.chain_head.as_bytes()),
                people: moment.people,
                people_head: hex(moment.people_head.as_bytes()),
                text: b64(&sealed),
            };
            let raw = serde_json::to_vec(&body).map_err(|e| corrupt("a line of a log", e.to_string()))?;
            let entry = Entry { body: b64(&raw), sig: b64(&keys.sign(LINE_DOMAIN, &raw)?) };
            let bytes = serde_json::to_vec(&entry).map_err(|e| corrupt("a line of a log", e.to_string()))?;
            // A drive that sends a write again can refuse the second one because the first is there.
            let is_there = create(self.space.bucket.as_ref(), &self.key_of(number), &bytes)? || matches!(self.bytes(number)?, Some(Bytes::Some(there)) if there == bytes);
            if is_there {
                self.remember(number, &before, &Bytes::Some(bytes).after(&before))?;
                return Ok(number);
            }
        }
        Err(conflict(format!("the log {} (too many devices write it)", self.name)))
    }

    /// The lines from the number `from` on (the first is 1), at most `count` of them. A device that has not read the log yet follows it from its first
    /// line, wherever it begins.
    ///
    /// # Errors
    ///
    /// `Corrupt` for a signed line that nobody can judge ([`Log::stopped_at`]), for a line that is missing, and for a log that is another one than this
    /// device has seen; `Denied` for a member that does not read.
    pub fn read(&self, from: u64, count: usize) -> Result<Vec<Line>> {
        let from = from.max(1);
        let count = count.min(PAGE_MAX);
        if self.name == AUDIT {
            return Ok(self.space.audit()?.into_iter().filter(|l| l.number >= from).take(count).collect());
        }
        let mut ready = self.space.ready()?;
        self.check_seen()?;
        let skipped = self.skipped()?;
        let mut at = self.known(from - 1, &skipped);
        let mut out = Vec::new();
        while out.len() < count {
            match self.step(&at, &skipped)? {
                Step::End => {
                    self.check_end(at.lines)?;
                    break;
                }
                Step::Stop(number, why) => return Err(corrupt(&self.key_of(number), why)),
                Step::Next(next, line) => {
                    self.remember(next.lines, &at.hash, &next.hash)?;
                    at = next;
                    let Some(line) = line.filter(|_| at.lines >= from) else { continue };
                    let Some((by, role, rank)) = self.writer(&line, &at)? else { continue };
                    if line.body.epoch > ready.epoch {
                        ready = self.space.ready()?;
                    }
                    let Some(text) = self.text_of(&line.body, &ready)? else { continue };
                    out.push(Line { number: at.lines, at: line.body.at, by, member: hex(line.member.as_bytes()), device: line.body.by.clone(), role: Some(role), rank: Some(rank), text });
                }
            }
        }
        self.space.log_reached(&self.folder, at);
        Ok(out)
    }

    /// The name of the one who signed `line`, with its role and its rank: what they were in the newest state that the lines up to this one name. `None`
    /// when it wrote nothing then, or its device was not active.
    fn writer(&self, line: &Signed, reached: &Reached) -> Result<Option<(String, Role, Rank)>> {
        let device = DeviceId::from_bytes(id16("a line of a log", &line.body.by)?);
        self.space.with_chain(|chain, people| {
            let role = chain.role_as_of(&line.member, reached.chain).map(Role::from);
            let Some(role) = role.filter(|role| matches!(role, Role::Manager | Role::Editor) && people.is_active(&device, reached.people)) else { return Ok(None) };
            let rank = people.members.get(&line.member).map_or(Rank::Member, |member| member.rank_as_of(reached.people));
            Ok(Some((self.space.svc.name_of(people, &line.member)?, role, rank)))
        })
    }

    /// The text; `None` when the bytes are none. Whoever signed them wrote what nobody reads, and that is no reason to stop at it.
    fn text_of(&self, body: &Body, ready: &Ready) -> Result<Option<String>> {
        let key = self.key_of(body.number);
        let secret = line_key(ready, body.epoch)?;
        let Ok(sealed) = unb64(&key, &body.text) else { return Ok(None) };
        Ok(unseal(&key, &secret, &self.context(body.number), &sealed).ok().and_then(|text| String::from_utf8(text.to_vec()).ok()))
    }

    /// Whether this log has a line from after the last time somebody lost something: a role in the space, a device, the account. Until then whoever
    /// lost it can still sign a line as of before. A manager who finds `false` writes a line, whatever it says. Each log is asked for itself.
    ///
    /// # Errors
    ///
    /// As [`Log::read`].
    pub fn is_settled(&self) -> Result<bool> {
        let moment = self.space.moment()?;
        if moment.chain_loss == 0 && moment.people_loss == 0 {
            return Ok(true);
        }
        let last = self.end()?;
        let reached = self.reached(last)?.unwrap_or(Reached::START);
        Ok(reached.chain >= moment.chain_loss && reached.people >= moment.people_loss)
    }
}

/// The body and the signature of the bytes of a line.
fn parts(bytes: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    let entry: Entry = serde_json::from_slice(bytes).ok()?;
    Some((unb64("a line", &entry.body).ok()?, unb64("a line", &entry.sig).ok()?))
}

#[cfg(test)]
#[path = "log_test.rs"]
pub(crate) mod log_test;
