//! The logs of a space: lines that are only added, in one order for everybody.
//!
//! `l/<log>/<number>.rec` is one line. It is sealed under the space key, signed by the device that
//! wrote it, and names the hash of the line before it. Nobody can change a line, take one out of the middle or write one
//! in another member's name. A number is taken with "only when nothing is there", so the order is
//! the drive's. What a server can do is keep the newest lines back from a device that has not seen them; one that has notices it.
//!
//! **Which lines count.** A line names the state it was written in: how many entries the chain of the space and the people log had, and the hash
//! of the newest one of each. Its member is judged as of the newest state that this line or one before it names. So nobody loses a line because
//! another one names more, and somebody whose role ended, or who was removed, signs nothing that counts once the log has a line from after it:
//! whoever ends a role or removes somebody writes a line right after ([`Log::is_settled`]). Every reader comes to the same answer, because it
//! depends on nothing but the lines before.
//!
//! Three things can lie at the place of a line without being one that counts:
//!
//! - Bytes that no device of the account signed as this line. Every reader passes over them, and the next line hangs on their hash.
//! - A line of somebody who may not write. It is passed over, too.
//! - A signed line that names a state or a key that is not there. It could come to be there: whoever signs the next entry of the people log knows
//!   its hash before the others do. If it were passed over it would count later, for some. So nobody reads over it, and a manager who writes the
//!   next line puts it in its place. The same with a signed line that does not follow the one before it, when it is the last one.
//!
//! Whatever is decided by the lines of a log is decided with the ids and the role of each ([`Line`]), never with the
//! name of the writer: a name can be given again, an id cannot.
//!
//! The audit of a space is a log nobody writes: it is read from the signed chain and the links.

use std::collections::BTreeSet;

use azlin_seams::{hash32, DeviceId, Domain, Hash32, MemberId};
use azul_crypto::kdf::{blake3_derive_key, blake3_keyed};
use azul_storage::{ops::list_all_fresh, Drive, DriveError, Limit, Precondition};
use serde::{Deserialize, Serialize};

use crate::{
    chain::{Chain, ChainOp},
    keys::id16,
    links::history_of,
    people::People,
    space::{Ready, Role, Space},
    util::{b64, conflict, corrupt, denied, hex, invalid, now, read, seal, unb64, unseal, Result},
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

/// The most lines that are read one after the other to get to a place in the middle.
const FOLLOW_MAX: u64 = 1_000;
/// The most entries that a line can say a log had: more than a chain or a people log takes.
const ENTRIES_MAX: u64 = 1 << 32;

/// The first lines of a log: how many, the hash of the last one, and the newest state that one of them names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Reached {
    pub(crate) lines: u64,
    pub(crate) hash: Hash32,
    chain: u64,
    people: u64,
}

impl Reached {
    pub(crate) const START: Reached = Reached { lines: 0, hash: Hash32::ZERO, chain: 0, people: 0 };

    /// With one more line.
    fn with(self, found: &Found) -> Reached {
        let lines = self.lines + 1;
        match found {
            Found::Bytes(hash) => Reached { lines, hash: *hash, ..self },
            Found::Line(line) => Reached { lines, hash: line.hash, chain: self.chain.max(line.body.chain), people: self.people.max(line.body.people) },
        }
    }
}

/// What lies at the place of a line.
enum Found {
    /// Bytes that no device of the account signed as this line, by their hash.
    Bytes(Hash32),
    /// A line that a device signed, and that names a state that was one.
    Line(Box<Signed>),
}

/// What a look at the bytes says.
enum Judged {
    /// No device of the account signed them as this line.
    Foreign,
    /// They name a state that this device has not seen.
    Later,
    /// A device signed them, and a program of another version wrote them.
    OtherVersion,
    Holds(MemberId),
}

struct Signed {
    hash: Hash32,
    body: Body,
    device: DeviceId,
    member: MemberId,
}

/// What a line of any version begins with.
#[derive(Deserialize)]
struct Head {
    v: u32,
    by: String,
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
            .map(|((_, at, (by, member), text), number)| Line { number, at, by, member, device: String::new(), role: None, text })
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

    /// What lies at the number `number`; `None` for nothing.
    ///
    /// `Corrupt` for a signed line that names a state or a key that is not there: nobody can say yet whether it counts.
    fn find(&self, number: u64) -> Result<Option<Found>> {
        let key = self.key_of(number);
        let Some(bytes) = read(self.space.bucket.as_ref(), &key, LINE_LIMIT)? else { return Ok(None) };
        let hash = hash32(LINE_HASH, &[&bytes]);
        let foreign = Ok(Some(Found::Bytes(hash)));
        let Some((raw, sig)) = parts(&bytes) else { return foreign };
        let Ok(head) = serde_json::from_slice::<Head>(&raw) else { return foreign };
        let Ok(device) = id16(&key, &head.by).map(DeviceId::from_bytes) else { return foreign };
        let body = serde_json::from_slice::<Body>(&raw).ok().filter(|body| {
            let is_here = body.space == hex(self.space.id.as_bytes()) && body.log == self.folder && body.number == number;
            is_here && head.v == LINE_VERSION && body.epoch > 0 && (1..ENTRIES_MAX).contains(&body.chain) && (1..ENTRIES_MAX).contains(&body.people)
        });
        let judge = |chain: &Chain, people: &People| {
            let signer = people.devices.get(&device);
            if signer.is_some_and(|signer| signer.keys.verify(&key, LINE_DOMAIN, &raw, &sig).is_err()) {
                return Judged::Foreign;
            }
            match (signer, &body) {
                (Some(_), _) if head.v != LINE_VERSION => Judged::OtherVersion,
                // It may have joined since this device read the log of the people.
                (None, None) if head.v != LINE_VERSION => Judged::Later,
                (_, None) => Judged::Foreign,
                (_, Some(body)) if body.people > people.next || body.chain > chain.next => Judged::Later,
                (Some(signer), Some(body)) if people.has_joined(&device, body.people) => {
                    let is = |hash: Option<Hash32>, named: &str| hash.is_some_and(|hash| hex(hash.as_bytes()) == named);
                    let is_state = is(chain.head_as_of(body.chain), &body.chain_head) && is(people.head_as_of(body.people), &body.people_head);
                    if is_state && body.epoch <= chain.epoch_as_of(body.chain) {
                        Judged::Holds(signer.member)
                    } else {
                        Judged::Foreign
                    }
                }
                (_, Some(_)) => Judged::Foreign,
            }
        };
        let mut judged = self.space.with_chain(|chain, people| Ok(judge(chain, people)))?;
        if matches!(judged, Judged::Later) {
            self.space.moment()?;
            judged = self.space.with_chain(|chain, people| Ok(judge(chain, people)))?;
        }
        match (judged, body) {
            (Judged::Holds(member), Some(body)) => Ok(Some(Found::Line(Box::new(Signed { hash, body, device, member })))),
            (Judged::Later, Some(_)) => Err(corrupt(&key, "it names a state of the space or the account that is not there")),
            (Judged::OtherVersion, _) => Err(invalid(format!("the log {} has a line of version {}, and this program reads version {LINE_VERSION}", self.name, head.v))),
            _ => foreign,
        }
    }

    /// The line after `before`, and what the lines reach with it; `None` for nothing.
    fn follow(&self, before: &Reached) -> Result<Option<(Reached, Found)>> {
        let number = before.lines + 1;
        let Some(found) = self.find(number)? else { return Ok(None) };
        if let Found::Line(line) = &found {
            if line.body.prev != hex(before.hash.as_bytes()) {
                return Err(corrupt(&self.key_of(number), "it does not follow the line before it"));
            }
        }
        Ok(Some((before.with(&found), found)))
    }

    /// What the first `lines` lines reach. From what this device read before, else from the last of them back to the first that names the newest state:
    /// a reader that begins in the middle takes the lines before on trust, but not what they say.
    fn reached(&self, lines: u64) -> Result<Reached> {
        if lines == 0 {
            return Ok(Reached::START);
        }
        if let Some(mut reached) = self.space.log_known(&self.folder, lines).filter(|known| lines - known.lines <= FOLLOW_MAX) {
            while reached.lines < lines {
                reached = self.follow(&reached)?.ok_or_else(|| self.gap(reached.lines + 1))?.0;
            }
            self.space.log_reached(&self.folder, reached);
            return Ok(reached);
        }
        let mut reached = Reached::START;
        for number in (1..=lines).rev() {
            let found = self.find(number)?.ok_or_else(|| self.gap(number))?;
            let one = Reached::START.with(&found);
            reached = Reached { lines, hash: if number == lines { one.hash } else { reached.hash }, chain: reached.chain.max(one.chain), people: reached.people.max(one.people) };
            let now = self.space.known_moment()?;
            if reached.chain >= now.chain && reached.people >= now.people {
                break;
            }
        }
        self.space.log_reached(&self.folder, reached);
        Ok(reached)
    }

    fn gap(&self, number: u64) -> DriveError {
        corrupt(&self.key_of(number), "the line is missing, and there are lines after it")
    }

    /// The number of the last line. Something that lies behind a gap is no line, unless a device signed it: then the line before it is missing.
    fn last(&self) -> Result<u64> {
        let folder = format!("l/{}/", self.folder);
        let number = |key: &str| key.strip_prefix(&folder)?.strip_suffix(".rec")?.parse::<u64>().ok();
        let there: BTreeSet<u64> = list_all_fresh(self.space.bucket.as_ref(), &folder)?.iter().filter_map(|object| number(&object.key)).collect();
        let last = (1u64..).take_while(|number| there.contains(number)).last().unwrap_or(0);
        if let Some(behind) = there.range(last + 1..).next() {
            if matches!(self.find(*behind), Ok(Some(Found::Line(_)))) {
                return Err(self.gap(last + 1));
            }
        }
        Ok(last)
    }

    /// The number of the last line, 0 in an empty log. The last lines need not count ([`Log::read`] passes over some).
    ///
    /// # Errors
    ///
    /// What the drive says, and `Corrupt` when a line in the middle is gone.
    pub fn end(&self) -> Result<u64> {
        if self.name == AUDIT {
            return Err(invalid("the audit has no lines of its own"));
        }
        self.last()
    }

    /// The mark of the line `number`: its hash, which holds every line before it. A reader that keeps it sees when the log was put back or
    /// is another one. `None` for a number that has no line.
    ///
    /// # Errors
    ///
    /// What the drive says.
    pub fn mark(&self, number: u64) -> Result<Option<String>> {
        let bytes = read(self.space.bucket.as_ref(), &self.key_of(number), LINE_LIMIT)?;
        Ok(bytes.map(|bytes| hex(hash32(LINE_HASH, &[&bytes]).as_bytes())))
    }

    /// Adds a line and answers its number. When the last line is one that nobody can read over, a manager's line takes its place.
    ///
    /// # Errors
    ///
    /// `Denied` for a member that does not write here and for the audit, `InvalidConfig` for a line
    /// that is too long, `Corrupt` for a log that does not hold.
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
            let last = self.last()?;
            // The tag before the look: what is put in the place of another line is put there only while it is that one.
            let (before, place) = match self.reached(last) {
                Ok(before) => (before, Precondition::Absent),
                Err(e @ DriveError::Corrupt { .. }) if last > 0 && self.space.role()? == Role::Manager => {
                    let tag = self.space.bucket.head(&self.key_of(last))?.etag;
                    let before = self.reached(last - 1)?;
                    match (self.follow(&before), tag) {
                        (Err(DriveError::Corrupt { .. }), Some(tag)) => (before, Precondition::Matches(tag)),
                        // The state that it names has come.
                        (Ok(_), _) => continue,
                        (Err(_), _) => return Err(e),
                    }
                }
                Err(e) => return Err(e),
            };
            // Read from the drive now, after the lines: nobody who wrote one of them knew more. The key first: the state has to know it.
            let ready = self.space.ready_to_write("a viewer writes no log")?;
            let moment = self.space.moment()?;
            let number = before.lines + 1;
            let sealed = seal("a line of a log", &*line_key(&ready, ready.epoch)?, &self.context(number), text.as_bytes())?;
            let body = Body {
                v: LINE_VERSION,
                space: hex(self.space.id.as_bytes()),
                log: self.folder.clone(),
                number,
                prev: hex(before.hash.as_bytes()),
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
            match self.space.bucket.put_if(&self.key_of(number), &bytes, &place) {
                Ok(_) => return Ok(number),
                Err(DriveError::Conflict { .. }) => {}
                Err(e) => return Err(e),
            }
        }
        Err(conflict(format!("the log {} (too many devices write it)", self.name)))
    }

    /// The lines from the number `from` on (the first is 1), at most `count` of them.
    ///
    /// # Errors
    ///
    /// `Corrupt` for a line that was changed, for one that nobody can read over yet, and for a log that ends before a line that this device has
    /// seen; `Denied` for a member that does not read.
    pub fn read(&self, from: u64, count: usize) -> Result<Vec<Line>> {
        let from = from.max(1);
        let count = count.min(PAGE_MAX);
        if self.name == AUDIT {
            return Ok(self.space.audit()?.into_iter().filter(|l| l.number >= from).take(count).collect());
        }
        let mut ready = self.space.ready()?;
        self.check_seen()?;
        if from > 1 && self.mark(from - 1)?.is_none() {
            return Ok(Vec::new());
        }
        let mut reached = self.reached(from - 1)?;
        let mut out = Vec::new();
        while out.len() < count {
            let Some((with, found)) = self.follow(&reached)? else {
                // Nothing lies here. Is this the end, or is the line gone?
                if self.mark(reached.lines + 2)?.is_some() {
                    self.last()?;
                }
                break;
            };
            reached = with;
            let Found::Line(line) = found else { continue };
            let Some((by, role)) = self.writer(&line, &reached)? else { continue };
            if line.body.epoch > ready.epoch {
                ready = self.space.ready()?;
            }
            let Some(text) = self.text_of(&line.body, &ready)? else { continue };
            out.push(Line { number: line.body.number, at: line.body.at, by, member: hex(line.member.as_bytes()), device: line.body.by.clone(), role: Some(role), text });
        }
        self.space.log_reached(&self.folder, reached);
        self.space.remember_log(&self.folder, &reached)?;
        Ok(out)
    }

    /// The name of the one who signed `line`, and with which role: what it was in the newest state that the lines up to this one name. `None` when it
    /// wrote nothing then, or its device was not active.
    fn writer(&self, line: &Signed, reached: &Reached) -> Result<Option<(String, Role)>> {
        self.space.with_chain(|chain, people| {
            let role = chain.role_as_of(&line.member, reached.chain).map(Role::from);
            let writes = role.filter(|role| matches!(role, Role::Manager | Role::Editor) && people.is_active(&line.device, reached.people));
            writes.map(|role| Ok((self.space.svc.name_of(people, &line.member)?, role))).transpose()
        })
    }

    /// The text; `None` when the bytes are none. Whoever signed them wrote what nobody reads, and that is no reason to stop at it.
    fn text_of(&self, body: &Body, ready: &Ready) -> Result<Option<String>> {
        let key = self.key_of(body.number);
        let secret = line_key(ready, body.epoch)?;
        let Ok(sealed) = unb64(&key, &body.text) else { return Ok(None) };
        Ok(unseal(&key, &secret, &self.context(body.number), &sealed).ok().and_then(|text| String::from_utf8(text.to_vec()).ok()))
    }

    /// The newest line that this device has seen is still in its place.
    fn check_seen(&self) -> Result<()> {
        let Some((number, mark)) = self.space.seen_log(&self.folder)? else { return Ok(()) };
        if self.mark(number)?.as_deref() == Some(mark.as_str()) {
            Ok(())
        } else {
            Err(corrupt(&self.key_of(number), "this device has seen another line there: the log was put back or replaced"))
        }
    }

    /// Whether the log has a line from after the last time somebody lost something: a role in the space, a device, the account. Until then whoever
    /// lost it can still sign a line as of before. A manager who finds `false` writes a line, whatever it says.
    ///
    /// # Errors
    ///
    /// As [`Log::read`].
    pub fn is_settled(&self) -> Result<bool> {
        self.check_seen()?;
        let moment = self.space.moment()?;
        if moment.chain_loss == 0 && moment.people_loss == 0 {
            return Ok(true);
        }
        let reached = self.reached(self.last()?)?;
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
