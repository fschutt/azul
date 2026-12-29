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
//! bytes before and the chain. A state that is none of the history of the space or the account says nothing.
//!
//! **A log begins in the chain.** The first who writes in a log signs an entry with its folder (`logs`), and its lines are judged as of that entry at
//! least. So nobody who is out begins a log, or finds one that nobody has used yet.
//!
//! **What does not count** is passed over, and changes nothing for the lines behind it: bytes that no device of the account signed for this place, a
//! line of somebody who may not write. Two things are more than that:
//!
//! - A line that names a state which is not there. It could come to be there: whoever signs the next entry of the people log knows its hash before
//!   the others do. The log ends before such a line, for everybody. When the device that is said to have signed it is not known, the next one who
//!   writes settles it: an entry `never` of the people log takes the place where that state would have been. When it is known, not out, and did sign
//!   it, a list was cut, or that device pretends it: nobody reads or writes over it until the list is put right, or that device is removed.
//! - A line that does not follow what lies before it, of somebody who writes here. Then a place before it was exchanged, or he wants it to look so. A
//!   later line that counts settles it, and so does the removal of the one who signed it. Until then a device refuses the log, but for one that had
//!   read everything before that line.
//!
//! **A log that is damaged or cut.** A device keeps a copy of the lines that it has read, and puts back what is gone or damaged, or takes what the
//! drive has, by the rule of `places`. When no device has what was lost, an owner lets the log go on with what is there ([`Log::accept`]). A device that has read nothing yet can be shown a log
//! without its newest lines; nothing on the drive can tell it.
//!
//! **Lines of version 1** did not name a state. They count in a space that was made in version 1 of the account, where they lie before the first line
//! that names one. The first manager who opens such a space with this version notes the logs that are there. From then on it has no other old ones.
//!
//! **The key of a line** is the one that the space had in the state which the line names. When that state is of a history that gave way to another one, the key
//! is looked for among the keys of such histories ([`Space::strays`]), and whoever finds it puts it where all find it. A line whose key is nowhere is not
//! passed over: the log ends before it while the device that signed it writes here.
//!
//! Whatever is decided by the lines of a log is decided with the ids, the role and the rank of each ([`Line`]), never with the
//! name of the writer or the rank it has today: a name can be given again, an id cannot.
//!
//! The audit of a space is a log nobody writes: it is read from the signed chain and the links.

use std::collections::{BTreeMap, BTreeSet};

use azlin_seams::{hash32, DeviceId, Domain, Hash32, MemberId};
use azul_crypto::kdf::blake3_derive_key;
use azul_storage::{crypto::DriveKey, DriveError, Limit};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{
    chain::{Accepted, Chain, ChainOp, HOLES_MAX, LOOKS, LOOK_AGAIN},
    keys::id16,
    links::history_of,
    names::Named,
    older::{not_arrived, KeyOf},
    people::{People, PeopleOp, Rank},
    places::{self, behind_a_gap, choose, damaged, file_hash, numbers, place, Choice, Heavy, Settles, Side, There, Unmended, Weighed, LOOKED_AT_MAX},
    service::Work,
    space::{MayWrite, Moment, Ready, Role, Space},
    util::{b64, conflict, corrupt, create, denied, hex, invalid, now, of_the_drive, seal, unb64, unhex, unseal, Result},
};

/// How the writing of a line ended.
#[must_use = "a line that was not written has to be told"]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Written {
    /// It is in the log, with this number.
    Done(u64),
    /// It is in the log, with this number, and this device could not note that it has seen it: until it can, it would not see when somebody takes the
    /// line away.
    Unnoted {
        /// The number of the line.
        number: u64,
        /// What failed.
        why: DriveError,
    },
    /// It was sent, and the drive did not say what became of it: it may be in the log, with this number, now or in a moment.
    Unsure {
        /// The number that it has when it is there.
        number: u64,
        /// What failed.
        why: DriveError,
    },
    /// Nothing was written: somebody else was first.
    Theirs,
    /// Nothing was written: the drive was not reached, or a file that the line needs is still on its way to it. The same line can be written later.
    NotReached(DriveError),
    /// Nothing was written, and the same line is refused again as long as nothing else changes.
    Refused(DriveError),
}

impl Written {
    /// The end of a write that has sent nothing.
    fn unsent(why: DriveError) -> Written {
        match why {
            DriveError::NotArrived { .. } => Written::NotReached(why),
            _ if of_the_drive(&why) => Written::NotReached(why),
            _ => Written::Refused(why),
        }
    }

    /// The number of the line, or why it is not certain that there is one.
    ///
    /// # Errors
    ///
    /// `Conflict` when somebody else was first, else what the drive or the log says.
    pub fn number(self) -> Result<u64> {
        match self {
            Written::Done(number) | Written::Unnoted { number, .. } => Ok(number),
            Written::Theirs => Err(conflict("a log (somebody else wrote a line at the same moment)")),
            Written::Unsure { why, .. } | Written::NotReached(why) | Written::Refused(why) => Err(why),
        }
    }
}

/// What a line says to somebody who has the keys of the space.
enum Text {
    Is(String),
    /// Whoever signed it wrote something that nobody can read: that is nothing.
    Nothing,
    /// The key that it was written with is in the file `file`, which is still on its way.
    NotArrived { file: String },
    /// It was written in a history of the space that gave way to another one, and this device has not found the key of then. Whoever signed it has that key,
    /// or made it up.
    KeyIsElsewhere,
}

/// Which history of the space a line was written in, by the state that it names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum History {
    /// The one that holds: the key of the line is the one that the list has under this number.
    Holds,
    /// Another one, or none that ever was. Example: Anna and Ben each put somebody out without a network, and each computer made a key with the number 2.
    /// When the lists meet, the key 2 of Anna holds. The lines that Ben wrote are under the other key 2 ([`Space::strays`]).
    GaveWay,
}

/// What reading comes to.
enum Reading {
    Lines(Vec<Line>),
    /// The text of the line `number` is under a key that this device has not found, and `by`, who signed it, still writes here: that device can open it, so
    /// the key can come. The log ends before it until then, or until that device is out.
    Held { number: u64, by: DeviceId },
}

/// The most places that the audit names one by one.
const NAMED_MAX: usize = 20;

/// The places of a log that an owner gave up, as the audit says them: each from and to.
fn given_up(gone: &[(u64, u64)]) -> String {
    let place = |(from, to): &(u64, u64)| if from == to { from.to_string() } else { format!("{from} to {to}") };
    let named: Vec<String> = gone.iter().take(NAMED_MAX).map(place).collect();
    match gone.len() {
        0 => String::from("with the lines as they are there"),
        all if all > NAMED_MAX => {
            let lines: u64 = gone.iter().map(|(from, to)| to - from + 1).sum();
            format!("without these lines: {} and others, {lines} in all", named.join(", "))
        }
        _ => format!("without these lines: {}", named.join(", ")),
    }
}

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
    /// The mark of its place, as [`Log::mark`] answers it: a reader that keeps the one of its last line sees when what it read is not the log any more.
    /// Empty in the audit.
    pub mark: String,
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
    /// The folder: a keyed hash of the name, so the drive learns no name. It stays the same when the key of the space changes ([`crate::names`]).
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

    fn after(&self, bytes: &[u8]) -> Reached {
        Reached { lines: self.lines + 1, before: self.hash, hash: hash32(PLACE_HASH, &[self.hash.as_bytes(), bytes]), ..*self }
    }

    /// After the places up to `to`, which are gone.
    fn after_hole(&self, to: u64) -> Reached {
        let hole = [(self.lines + 1).to_le_bytes(), to.to_le_bytes()].concat();
        Reached { lines: to, before: self.hash, hash: hash32(GONE, &[self.hash.as_bytes(), &hole]), ..*self }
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
    /// The hashes of these two states: they can be of a history that was not the right one (`places`).
    heads: String,
    old: Option<(String, u32)>,
}

impl Seen {
    fn of(at: &Reached, heads: String) -> Seen {
        let text = |hash: &Hash32| hex(hash.as_bytes());
        Seen { heads, number: at.lines, before: text(&at.before), hash: text(&at.hash), chain: at.chain, people: at.people, old: at.old.map(|(hash, epoch)| (text(&hash), epoch)) }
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
    /// Signed for this place by this device of somebody who writes here now, and it does not follow what lies before it, but this hash.
    Loose(DeviceId, Hash32),
    /// It names a state that this device does not see, and nobody is known who signed it.
    Ahead,
    /// It names a state that this device does not see, and this device signed it, which is known and not out.
    Cut(DeviceId),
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
#[derive(Clone)]
struct Known {
    /// Where the log begins: no place, and the state in which it was begun. `None` when nobody has begun it: then nothing counts.
    start: Option<Reached>,
    accepted: Option<Accepted>,
    /// What the state file and the copies of this log are kept under.
    id: String,
    seen: Reached,
    /// Whether this device had read some of it before, also when that turned out to be wrong just now.
    was_known: bool,
    /// The place from which on the drive has another history, and nobody has decided yet which one is right. This device goes on with what it has read,
    /// and adds nothing.
    open: Option<u64>,
    /// What the drive did not take back of the lines that this device has read. It goes on with them, and adds nothing.
    unmended: Option<Unmended>,
}

/// What a comparison with the drive says.
enum Compared {
    Mine,
    /// This device is right, and the drive did not take back all that it has.
    Refused(Unmended),
    Theirs,
    /// Nobody can tell, from this place on. These are the lines that this device has read and the drive does not have.
    Open(u64, Vec<(u64, Vec<u8>)>),
}

/// A line that counts, for the choice between two histories.
#[derive(Clone, Copy, Debug)]
struct Word {
    number: u64,
    heavy: Heavy,
    /// 2: whoever wrote it can write it again.
    grade: u8,
    device: DeviceId,
    member: MemberId,
    /// Not one that only closes the log.
    says: bool,
    /// The state after it.
    at: Reached,
}

/// What a walk over the places has found.
struct Walk {
    at: Reached,
    /// Up to the last line that counts.
    sure: Reached,
    /// Nothing lies behind.
    is_end: bool,
    loose: Option<(u64, DeviceId)>,
    /// The last place with a line of somebody who writes here that does not follow, whatever is certain before it.
    doubt: Option<u64>,
    /// The lines among these that this device signed.
    left: Vec<(u64, Vec<u8>)>,
    ahead: Option<u64>,
    cut: Option<(u64, DeviceId)>,
    /// For a walk that only compares: the number of each line that counts, whether whoever wrote it decides between two histories, and 2 when he still
    /// writes here, 1 when he is still in the account.
    words: Vec<Word>,
}

/// What a walk leaves behind.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Leaves {
    /// What was read is remembered.
    Copies,
    /// Nothing: it only compares.
    Nothing,
}

/// The key for the lines that are written under this key of the space.
fn line_key(key: &DriveKey) -> Zeroizing<[u8; 32]> {
    blake3_derive_key(LINE_KEY, key.as_bytes())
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
        Ok(Log { space: self, name: name.to_string(), folder: hex(&ready.names.folder(Named::Log, name)?) })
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
        // A link to a document that is signed once more goes on with another device of whoever made it.
        let mut made = BTreeSet::new();
        let mut out: Vec<(u64, u64, (String, String), String)> = self.with_chain(|chain, people| {
            let name = |text: &str| -> Result<String> {
                self.svc.name_of(people, &azlin_seams::MemberId::from_bytes(id16("the audit", text)?))
            };
            chain
                .done
                .iter()
                // The entries that only finish a key change or a removal are no news.
                .filter(|done| {
                    use ChainOp::{Arrived, LinkEnd, Logs, Never, Seen, Sealed, Taken, TakenIn};
                    match &done.what {
                        LinkEnd { link, .. } => ends.insert((link.clone(), done.by)),
                        what => !matches!(what, Sealed { .. } | Seen | Arrived { .. } | Taken { .. } | TakenIn { .. } | Logs { .. } | Never { .. }),
                    }
                })
                .map(|done| {
                    let text = match &done.what {
                        ChainOp::Create { .. } => String::from("made the space"),
                        ChainOp::Grant { member, role } => format!("gave {} the role {role}", name(member)?),
                        ChainOp::Revoke { member } => format!("removed {}", name(member)?),
                        ChainOp::Rekey { epoch, .. } => format!("changed the key (key {epoch})"),
                        ChainOp::LinkEnd { link, .. } => format!("ended the link {link}"),
                        ChainOp::Accept { number, gone, .. } => format!("let a log go on up to the line {number}, {}", given_up(gone)),
                        ChainOp::Link { link, right, .. } if made.insert(link.clone()) => format!("made a link to a document ({right})"),
                        ChainOp::Link { right, .. } => format!("took over a link to a document ({right}) from another device"),
                        ChainOp::Sealed { .. }
                        | ChainOp::Seen
                        | ChainOp::Arrived { .. }
                        | ChainOp::Taken { .. }
                        | ChainOp::TakenIn { .. }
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
            .map(|((_, at, (by, member), text), number)| Line { number, at, by, member, device: String::new(), role: None, rank: None, text, mark: String::new() })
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

    /// The files from the place `from` on.
    fn numbers(&self, from: u64) -> Result<Vec<There>> {
        let folder = format!("l/{}/", self.folder);
        numbers(self.space.bucket.as_ref(), &folder, &folder, from, |number| self.key_of(number))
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
        let id = accepted.as_ref().map_or_else(|| self.folder.clone(), |accepted| self.id_since(accepted.seq));
        let begun = start.unwrap_or(Reached::START);
        // It may have been begun since: then what this device has read of it is from version 1.
        let (seen, heads) = match self.space.seen_log(&id)? {
            Some(seen) => (seen.reached()?, seen.heads),
            None => {
                if let Some(accepted) = &accepted {
                    self.lose_given_up(accepted)?;
                }
                (begun, String::new())
            }
        };
        let is_of_this_history = seen.lines == 0 || heads == self.heads(&seen);
        let seen = Reached { chain: seen.chain.max(begun.chain), people: seen.people.max(begun.people), ..seen };
        let known = Known { start, accepted, id, seen, was_known: seen.lines > 0, open: None, unmended: None };
        if seen.lines == 0 {
            return Ok(known);
        }
        if !is_of_this_history {
            // The people log or the chain turned out to be another one. The lines are what they were, and are judged once more.
            let again = self.walk(&known, begun, seen.lines, Leaves::Nothing, &mut |_, _, _| Ok(true))?.sure;
            // Those that name a state which is lost, and longer than what there is now, cannot be judged. This device writes its own ones once more.
            let kept = self.space.kept();
            for number in again.lines + 1..=seen.lines {
                let at = self.copy_of(&known, number);
                if let Some(bytes) = kept.get(&at).filter(|bytes| self.is_own(number, bytes)) {
                    kept.lose(&self.lost_as(), number, &bytes)?;
                }
                kept.forget(&at)?;
            }
            self.space.forget_log(&known.id)?;
            if again.lines > 0 {
                self.space.remember_log(&known.id, Seen::of(&again, self.heads(&again)))?;
            }
            return Ok(Known { was_known: true, ..self.known()? });
        }
        let before = Reached { lines: seen.lines - 1, hash: seen.before, ..seen };
        let there = place(self.space.bucket.as_ref(), &self.key_of(seen.lines), LINE_LIMIT)?;
        let is_same = there.is_some_and(|bytes| before.after(&bytes).hash == seen.hash);
        // Each run looks over the whole log once, and again when something does not follow.
        if is_same && !self.space.is_first_look(&known.id) {
            return Ok(known);
        }
        match self.compare(&known)? {
            Compared::Mine => return Ok(known),
            Compared::Refused(left) => {
                // The next look compares again.
                self.space.look_over_again(&known.id);
                return Ok(Known { unmended: Some(left), ..known });
            }
            Compared::Open(first, mine) => {
                // The next look compares again.
                self.space.look_over_again(&known.id);
                if !self.space.svc.is_owner()? {
                    return Ok(Known { open: Some(first), ..known });
                }
                // An owner decides: this history is the right one, and says so with a line that says nothing else.
                if let Some(left) = self.put_back(&mine) {
                    return Ok(Known { open: Some(first), unmended: Some(left), ..known });
                }
                self.space.settles_log(&self.folder, true);
                return Ok(known);
            }
            Compared::Theirs => {}
        }
        self.space.forget_log(&known.id)?;
        (1..=seen.lines).try_for_each(|number| self.space.kept().forget(&self.copy_of(&known, number)))?;
        Ok(Known { was_known: true, ..self.known()? })
    }

    /// Puts these lines back. Answers the first one that the drive did not take.
    fn put_back(&self, lines: &[(u64, Vec<u8>)]) -> Option<Unmended> {
        let mut left = None;
        for (number, copy) in lines {
            let key = self.key_of(*number);
            if let Err(why) = places::put_back(self.space.bucket.as_ref(), &key, copy) {
                left.get_or_insert_with(|| Unmended::now(&key, why));
            }
        }
        left
    }

    /// Writes nothing over a line of this device that is left from a history that was not the right one. Not over one that is among the copies: another
    /// window of this device has just added it.
    fn take_back(&self, known: &Known, number: u64, bytes: &[u8]) -> Result<bool> {
        if self.space.kept().get(&self.copy_of(known, number)).as_deref() == Some(bytes) {
            return Ok(false);
        }
        places::clear(self.space.bucket.as_ref(), &self.key_of(number), bytes)
    }

    /// Whether this device wrote a line for the place `number`, by what it says.
    fn is_own(&self, number: u64, bytes: &[u8]) -> bool {
        let body = parts(bytes).and_then(|(raw, _)| serde_json::from_slice::<Body>(&raw).ok());
        body.is_some_and(|body| body.number == number && body.log == self.folder && body.by == hex(self.space.svc.device_id().as_bytes()))
    }

    /// Whether this device signed a line for the place `number`.
    fn is_signed_here(&self, number: u64, bytes: &[u8]) -> bool {
        let is_mine = |(raw, sig): (Vec<u8>, Vec<u8>)| {
            self.space.facts_known(|_, people| people.devices.get(&self.space.svc.device_id())?.keys.verify("", LINE_DOMAIN, &raw, &sig).ok()).is_some()
        };
        self.is_own(number, bytes) && parts(bytes).is_some_and(is_mine)
    }

    /// The hashes of the state that the lines up to a place have reached.
    fn heads(&self, at: &Reached) -> String {
        let text = |hash: Option<Hash32>| hash.map(|hash| hex(hash.as_bytes())).unwrap_or_default();
        self.space.facts_known(|chain, people| format!("{} {}", text(chain.head_as_of(at.chain)), text(people.head_as_of(at.people))))
    }

    /// Compares the lines that this device has read with the drive, and puts back what is damaged or gone. When the drive is right, this device reads it
    /// anew ([`choose`]). In a log an owner decides, by a line of his.
    fn compare(&self, known: &Known) -> Result<Compared> {
        let (kept, drive) = (self.space.kept(), self.space.bucket.as_ref());
        let there: BTreeMap<u64, Option<String>> = self.numbers(1)?.into_iter().map(|there| (there.number, there.tag)).collect();
        let mut other = Vec::new();
        for number in 1..=known.seen.lines {
            let at = self.copy_of(known, number);
            let tag = there.get(&number).cloned().flatten();
            if tag.is_some() && tag == kept.tag(&at) {
                continue;
            }
            let Some(copy) = kept.get(&at) else { continue };
            if there.contains_key(&number) && place(drive, &self.key_of(number), LINE_LIMIT)?.as_ref() == Some(&copy) {
                tag.iter().for_each(|tag| kept.put_tag(&at, tag));
            } else {
                other.push((number, copy));
            }
        }
        let Some(first) = other.first().map(|(number, _)| *number) else { return Ok(Compared::Mine) };
        // The two histories from there on: what this device has read, and what lies on the drive.
        let start = known.start.unwrap_or(Reached::START);
        let before = self.walk(known, start, first - 1, Leaves::Nothing, &mut |_, _, _| Ok(true))?.at;
        let mut own = Vec::new();
        let mine = self
            .walk(known, before, known.seen.lines, Leaves::Nothing, &mut |line, _, at| {
                own.extend((line.device == self.space.svc.device_id()).then_some(at.lines));
                Ok(true)
            })?
            .words;
        let without = Known { seen: before, ..known.clone() };
        let theirs = self.walk(&without, before, u64::MAX, Leaves::Nothing, &mut |_, _, _| Ok(true))?.words;
        let side = |of: &[Word], bytes: Option<Vec<u8>>| Side {
            is_there: !of.is_empty(),
            said: Weighed {
                heavy: of.iter().fold(Heavy::None, |most, one| match (most, one.heavy) {
                    (Heavy::In, _) | (_, Heavy::In) => Heavy::In,
                    (Heavy::None, Heavy::None) => Heavy::None,
                    _ => Heavy::Out,
                }),
                ..Weighed::default()
            },
            disputed: Settles::Heaviest,
            key: 0,
            has_first: of.first().is_some_and(|word| word.number == first),
            grade: of.first().map_or(0, |word| word.grade),
            hash: hash32(PLACE_HASH, &[&bytes.unwrap_or_default()]),
        };
        let (my_side, their_side) = (side(&mine, self.bytes(known, first)?), side(&theirs, self.bytes(&without, first)?));
        let (my_late, my_left) = self.unsaid(&mine, &theirs, &before);
        let (their_late, their_left) = self.unsaid(&theirs, &mine, &before);
        let is_in = |side: &Side| side.said.heavy == Heavy::In;
        let choice = match choose(&my_side, &their_side) {
            // One has a line of an owner and the other one has none, or there is only one.
            choice if is_in(&my_side) != is_in(&their_side) || mine.is_empty() || theirs.is_empty() => choice,
            _ if my_late != their_late => if their_late { Choice::Mine } else { Choice::Theirs },
            // No line of an owner decides. The one stays that has what nobody says again, then the one whose first line knew more.
            Choice::Open(_) if !my_left || !their_left => {
                let rest = |is_left: bool, of: &[Word], side: &Side| (is_left, of.first().map(|word| (word.at.chain, word.at.people)), std::cmp::Reverse(*side.hash.as_bytes()));
                if rest(my_left, &mine, &my_side) >= rest(their_left, &theirs, &their_side) { Choice::Mine } else { Choice::Theirs }
            }
            choice => choice,
        };
        match choice {
            Choice::Mine => Ok(self.put_back(&other).map_or(Compared::Mine, Compared::Refused)),
            Choice::Theirs => {
                // Its own lines are lost with that history. It writes them once more.
                for number in own {
                    if let Some(bytes) = kept.get(&self.copy_of(known, number)) {
                        kept.lose(&self.lost_as(), number, &bytes)?;
                    }
                }
                Ok(Compared::Theirs)
            }
            Choice::Open(_) => Ok(Compared::Open(first, other)),
        }
    }

    /// What lines a history has whose writer cannot write them again, beside the lines of the other one. First: whether there is one that looks as if it
    /// was signed after its writer had lost the right to it. The other history says there, or before, that he had, and nobody else who still writes here
    /// has a line behind it from before that. Second: whether there is any that does not look so.
    fn unsaid(&self, own: &[Word], other: &[Word], before: &Reached) -> (bool, bool) {
        self.space.facts_known(|chain, people| {
            let writes = |word: &Word, at: &Reached| {
                // Lines of version 1 say nothing of it.
                at.chain == 0
                    || matches!(chain.role_as_of(&word.member, at.chain).map(Role::from), Some(Role::Manager | Role::Editor)) && people.is_active(&word.device, at.people)
            };
            let (mut is_late, mut is_left) = (false, false);
            for (word, behind) in own.iter().enumerate().filter(|(_, word)| word.says && word.grade < 2).map(|(at, word)| (word, &own[at + 1..])) {
                let there = other.iter().rev().find(|one| one.number <= word.number).map_or(before, |one| &one.at);
                let is_seen = behind.iter().any(|one| one.member != word.member && one.grade == 2 && writes(word, &one.at));
                if is_seen || writes(word, there) { is_left = true } else { is_late = true }
            }
            (is_late, is_left)
        })
    }

    /// What this device calls the log since the entry `seq` let it go on.
    fn id_since(&self, seq: u64) -> String {
        format!("{}-{seq}", self.folder)
    }

    /// An owner let the log go on ([`Log::accept`]), and this device had read it before. The lines of its own that do not count since then are lost lines like
    /// others, and it writes them once more ([`Log::say_again`]). Example: Anna's line 2 is gone from the drive, and the owner gives it up. Her computer still
    /// has the line, and writes it behind the last one.
    fn lose_given_up(&self, accepted: &Accepted) -> Result<()> {
        let (kept, space) = (self.space.kept(), hex(self.space.id.as_bytes()));
        let before = self.space.facts_known(|chain, _| chain.accepted_before(&self.folder, accepted.seq));
        for id in std::iter::once(self.folder.clone()).chain(before.into_iter().map(|seq| self.id_since(seq))) {
            let Some(seen) = self.space.seen_log(&id)? else { continue };
            for number in 1..=seen.number {
                let copy = kept.get(&format!("s/{space}/l/{id}/{number:012}.rec")).filter(|bytes| self.is_signed_here(number, bytes));
                let Some(copy) = copy else { continue };
                let is_given_up = accepted.gone.iter().any(|(from, to)| (*from..=*to).contains(&number));
                if is_given_up || place(self.space.bucket.as_ref(), &self.key_of(number), LINE_LIMIT)?.as_ref() != Some(&copy) {
                    kept.lose(&self.lost_as(), number, &copy)?;
                }
            }
            self.space.forget_log(&id)?;
        }
        Ok(())
    }

    /// What the lines are called among the copies that this device wrote and that were lost.
    fn lost_as(&self) -> String {
        format!("{}-{}", hex(self.space.id.as_bytes()), self.folder)
    }

    /// Writes lines of this device once more that were lost because the drive had another history than it had read. Answers whether there were any.
    fn say_again(&self) -> Result<bool> {
        let lost = self.space.kept().lost(&self.lost_as());
        let work = self.work(|space, log| Work::SayAgainLog { space, log });
        if lost.is_empty() {
            self.space.svc.note(work, &Ok(()));
            return Ok(false);
        }
        if !self.space.begins_to_say_again(&self.folder) {
            return Ok(false);
        }
        let (mut any, mut waits) = (false, Ok(()));
        for (key, bytes) in lost {
            let body = parts(&bytes).and_then(|(raw, _)| serde_json::from_slice::<Body>(&raw).ok());
            let said = match body.and_then(|body| Some((body.number, body.epoch?, body.text?))) {
                Some((number, epoch, text)) => self.space.ready().and_then(|ready| match self.text_of(number, (epoch, &text), History::GaveWay, &ready, &mut None)? {
                    Text::Is(text) => self.write(Some(&text), None).number().map(|_| any = true),
                    // It never was a text.
                    Text::Nothing => Ok(()),
                    Text::NotArrived { file } => Err(not_arrived(&file)),
                    // What a person wrote is not forgotten because a key is missing now.
                    Text::KeyIsElsewhere => Err(self.key_is_elsewhere(number)),
                }),
                None => Ok(()),
            };
            waits = waits.and(match said {
                Ok(()) => self.space.kept().forget(&key),
                // Whether the line may be forgotten is up to the role of its writer. The refusal alone does not say it. Example: Anna writes in the space,
                // and it waits for a new key because Ben was taken out. Her line is refused now, and it is written when the space has its key.
                Err(why) => match self.space.may_write() {
                    Ok(MayWrite::No) => self.space.kept().forget(&key),
                    Ok(MayWrite::Yes) | Err(_) => Err(why),
                },
            });
        }
        self.space.ends_saying_again(&self.folder);
        self.space.svc.note(work, &waits);
        Ok(any)
    }

    /// Open work of this log.
    fn work(&self, what: impl FnOnce(String, String) -> Work) -> Work {
        what(hex(self.space.id.as_bytes()), self.folder.clone())
    }

    /// Runs `walk` with what this device knows of the log, and again when it finds out that the drive was right and it was not.
    fn go_over(&self, mut walk: impl FnMut(&Known) -> Result<Walk>) -> Result<(Known, Walk)> {
        loop {
            let known = self.known()?;
            self.space.svc.note(self.work(|space, log| Work::MendLog { space, log }), &places::is_mended(known.unmended.as_ref()));
            self.space.svc.note(self.work(|space, log| Work::SettleLog { space, log }), &self.is_decided(&known));
            if self.space.settles_log(&self.folder, false) {
                if let Err(why) = self.write(None, None).number() {
                    // Without that line the next one who compares does not know that an owner has decided.
                    self.space.settles_log(&self.folder, true);
                    return Err(why);
                }
                continue;
            }
            let walked = walk(&known)?;
            if known.open.is_some() {
                return Ok((known, walked));
            }
            // Something does not follow. Perhaps this device has passed over damage that another one has mended since.
            if walked.doubt.is_some_and(|place| self.space.is_first_doubt(&known.id, place)) && known.seen.lines > 0 {
                self.space.look_over_again(&known.id);
                continue;
            }
            // Lines of this device that are left behind the end from a history that was not the right one: it takes them away.
            if walked.is_end && known.was_known {
                let mut any = false;
                for (number, bytes) in &walked.left {
                    any |= self.take_back(&known, *number, bytes).unwrap_or(false);
                }
                if any {
                    continue;
                }
            }
            if self.say_again()? {
                continue;
            }
            if walked.is_end {
                // Everything there is was read and noted, its own lines too.
                self.space.svc.note(self.work(|space, log| Work::NoteLine { space, log }), &Ok(()));
            }
            return Ok((known, walked));
        }
    }

    /// What the bytes of the place after `before` are. `is_known`: this device has checked them before.
    fn judge(&self, known: &Known, before: &Reached, bytes: &[u8], is_known: bool) -> Result<Judged> {
        let first = self.space.facts_known(|chain, people| self.look(known, before, bytes, is_known, chain, people));
        if !matches!(first, Judged::Ahead | Judged::Cut(_)) {
            return Ok(first);
        }
        self.space.moment()?;
        Ok(self.space.facts_known(|chain, people| self.look(known, before, bytes, is_known, chain, people)))
    }

    fn look(&self, known: &Known, before: &Reached, bytes: &[u8], is_known: bool, chain: &Chain, people: &People) -> Judged {
        let number = before.lines + 1;
        let (key, space) = (self.key_of(number), hex(self.space.id.as_bytes()));
        // Up to there an owner took what lies there as it is.
        let may_be_loose = known.accepted.as_ref().is_some_and(|accepted| number <= accepted.number);
        let Some((raw, sig)) = parts(bytes) else { return Judged::Foreign };
        let signer = |by: &str| {
            let id = DeviceId::from_bytes(id16(&key, by).ok()?);
            let device = people.devices.get(&id)?;
            (is_known || device.keys.verify(&key, LINE_DOMAIN, &raw, &sig).is_ok()).then_some((id, device.member))
        };
        let loose = |(id, member): (DeviceId, MemberId), prev: &str| match unhex::<32>(&key, prev) {
            Ok(prev) if writes_now(chain, people, &id, &member) => Judged::Loose(id, Hash32::from_bytes(prev)),
            _ => Judged::Foreign,
        };
        if let Ok(body) = serde_json::from_slice::<OldBody>(&raw) {
            let is_here = body.v == 1 && body.space == space && body.log == self.folder && body.number == number;
            let Some((device, member)) = signer(&body.by).filter(|_| is_here) else { return Judged::Foreign };
            let Some((last, _)) = before.old else { return Judged::Foreign };
            if body.prev != hex(last.as_bytes()) && !may_be_loose {
                return loose((device, member), &body.prev);
            }
            let kind = Kind::Old { raw: hash32(LINE_HASH, &[&raw]), epoch: body.epoch, text: body.text };
            return Judged::Line(Box::new(Signed { device, member, at: body.at, kind }));
        }
        let Ok(body) = serde_json::from_slice::<Body>(&raw) else { return Judged::Foreign };
        if body.v != LINE_VERSION || body.space != space || body.log != self.folder || body.number != number || !(1..places::NUMBER_MAX).contains(&body.chain) || !(1..places::NUMBER_MAX).contains(&body.people) {
            return Judged::Foreign;
        }
        let Ok(id) = id16(&key, &body.by).map(DeviceId::from_bytes) else { return Judged::Foreign };
        let device = people.devices.get(&id);
        if device.is_some() && signer(&body.by).is_none() {
            return Judged::Foreign;
        }
        if people.never_was(bytes, body.people) {
            return Judged::Foreign;
        }
        let is_out = people.is_removed(&id);
        if (body.people > people.next || body.chain > chain.next) && !is_out {
            if body.prev != hex(before.hash.as_bytes()) {
                return Judged::Foreign;
            }
            match device {
                Some(_) => return Judged::Cut(id),
                None if body.people > people.next => return Judged::Ahead,
                // It would have to be known by now.
                None => {}
            }
        }
        let Some(device) = device else { return Judged::Foreign };
        // A state that is none of these histories says nothing: the line is judged by what the lines before it have reached. So it counts no more than one
        // that names an older state, and no less: the histories can have been put right since it was written (`places`).
        let is = |hash: Option<Hash32>, named: &str| hash.is_some_and(|hash| hex(hash.as_bytes()) == named);
        let names_chain = if is(chain.head_as_of(body.chain), &body.chain_head) { body.chain } else { 0 };
        let names_people = if is(people.head_as_of(body.people), &body.people_head) { body.people } else { 0 };
        if body.prev != hex(before.hash.as_bytes()) && !may_be_loose {
            return loose((id, device.member), &body.prev);
        }
        let kind = Kind::New { chain: names_chain, people: names_people, text: body.epoch.zip(body.text) };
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
    fn walk(&self, known: &Known, from: Reached, to: u64, leaves: Leaves, each: &mut dyn FnMut(&Signed, Writer, &Reached) -> Result<bool>) -> Result<Walk> {
        let mut walk = Walk { at: from, sure: from, is_end: false, loose: None, doubt: None, left: Vec::new(), ahead: None, cut: None, words: Vec::new() };
        if known.start.is_none() {
            return Ok(Walk { is_end: true, ..walk });
        }
        // While nobody has decided between two histories, this one ends with what this device has read.
        let to = if known.open.is_some() { to.min(known.seen.lines) } else { to };
        walk.is_end = known.open.is_some();
        let mut read: Vec<(u64, Vec<u8>)> = Vec::new();
        // The running hash as whoever wrote the last line saw it that did not follow.
        let mut left: Option<Hash32> = None;
        while walk.at.lines < to {
            let before = walk.at;
            let number = before.lines + 1;
            let hole = known.accepted.as_ref().and_then(|accepted| accepted.gone.iter().find(|(from, _)| *from == number));
            if let Some((_, last)) = hole {
                walk.at = before.after_hole(*last);
                continue;
            }
            let is_known = number <= known.seen.lines;
            let Some(bytes) = self.bytes(known, number)? else {
                walk.is_end = true;
                break;
            };
            let mut after = before.after(&bytes);
            let mut goes_on = true;
            match self.judge(known, &before, &bytes, is_known)? {
                // One of its own that names a state which was given up, too: it would look like a sign of damage once there is one as new again.
                Judged::Foreign => walk.left.extend(self.is_signed_here(number, &bytes).then(|| (number, bytes.clone()))),
                Judged::Loose(device, prev) => {
                    walk.doubt = Some(number);
                    if device == self.space.svc.device_id() {
                        walk.left.push((number, bytes.clone()));
                    }
                    // Everything before the first place after a line that counts is certain. And one that follows another one like it is left, with
                    // that one, from a history that was not the right one.
                    let is_sign = walk.sure.lines != before.lines && left != Some(prev);
                    walk.loose = walk.loose.or(is_sign.then_some((number, device)));
                    left = Some(prev);
                }
                Judged::Ahead => {
                    (walk.is_end, walk.ahead) = (true, Some(number));
                    break;
                }
                Judged::Cut(device) => {
                    (walk.is_end, walk.cut) = (true, Some((number, device)));
                    walk.left.extend((device == self.space.svc.device_id()).then_some((number, bytes)));
                    break;
                }
                Judged::Line(line) => {
                    // Only a line that counts moves the state: else somebody who is out could make the lines of others count no more.
                    let mut moved = after;
                    match &line.kind {
                        Kind::Old { raw, epoch, .. } => {
                            moved.old = moved.old.map(|(_, newest)| (*raw, newest.max(*epoch)));
                            // The next line of version 1 names the hash of this one, whether it counts or not.
                            after.old = moved.old;
                        }
                        Kind::New { chain, people, .. } => {
                            (moved.chain, moved.people, moved.old) = (moved.chain.max(*chain), moved.people.max(*people), None);
                        }
                    }
                    if let Some(writer) = self.writer(&line, &moved)? {
                        after = moved;
                        (walk.sure, walk.loose) = (after, None);
                        walk.left.clear();
                        let (heavy, grade) = self.word(&line, &writer);
                        let says = !matches!(line.kind, Kind::New { text: None, .. });
                        walk.words.push(Word { number, heavy, grade, says, device: line.device, member: line.member, at: after });
                        goes_on = each(&line, writer, &after)?;
                    }
                }
            }
            left = left.map(|left| hash32(PLACE_HASH, &[left.as_bytes(), &bytes]));
            if walk.sure.lines == number {
                left = None;
            }
            walk.at = after;
            if number == known.seen.lines && after.hash != known.seen.hash {
                return Err(corrupt(&self.key_of(number), "the lines before it are other ones than this device has read"));
            }
            if known.accepted.as_ref().is_some_and(|accepted| number == accepted.number && after.hash != accepted.hash) {
                return Err(damaged(&self.key_of(number), "the lines up to it are other ones than an owner let the log go on with"));
            }
            if !is_known && leaves == Leaves::Copies {
                read.push((number, bytes));
            }
            if walk.sure.lines == number {
                for (number, bytes) in read.drain(..) {
                    self.space.kept().put(&self.copy_of(known, number), &bytes)?;
                }
            }
            if !goes_on {
                break;
            }
        }
        if leaves == Leaves::Nothing {
            return Ok(walk);
        }
        if walk.sure.lines > known.seen.lines {
            self.space.remember_log(&known.id, Seen::of(&walk.sure, self.heads(&walk.sure)))?;
        }
        if walk.sure.lines > 0 {
            self.space.log_reached(&known.id, walk.sure);
        }
        Ok(walk)
    }

    /// Whether whoever wrote a line decides between two histories: an owner of the account, then and now. And 2 when he still writes here, 1 when he is
    /// still in the account.
    fn word(&self, line: &Signed, writer: &Writer) -> (Heavy, u8) {
        self.space.facts_known(|chain, people| {
            let is_in = people.is_active(&line.device, people.next);
            let is_owner = is_in && people.members.get(&line.member).is_some_and(crate::people::Member::is_owner);
            let writes = is_owner || writes_now(chain, people, &line.device, &line.member);
            let heavy = match (writer.rank == Some(Rank::Owner), is_owner) {
                (false, _) => Heavy::None,
                (true, false) => Heavy::Out,
                (true, true) => Heavy::In,
            };
            (heavy, u8::from(is_in) + u8::from(writes))
        })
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
        if known.start.is_none() || known.open.is_some() {
            return Ok(());
        }
        if last < known.seen.lines {
            return Err(damaged(&self.key_of(last + 1), "the line is gone"));
        }
        if let Some((number, _)) = walk.loose {
            let why = "it does not follow what lies before it: something was exchanged, or whoever signed it pretends it and has to be removed";
            return Err(damaged(&self.key_of(number), why));
        }
        if let Some((number, device)) = &walk.cut {
            return Err(places::cut_short(&self.key_of(*number), device));
        }
        let near = self.space.end_of_log(&known.id);
        if walk.ahead.is_some() || near == Some(last) {
            return Ok(());
        }
        let folder = format!("l/{}/", self.folder);
        for number in behind_a_gap(self.space.bucket.as_ref(), &folder, last + 1, near.is_some(), |number| self.key_of(number))? {
            let Some(bytes) = place(self.space.bucket.as_ref(), &self.key_of(number), LINE_LIMIT)? else { continue };
            // Nothing is known of what lies before it. So it does not follow, when somebody who writes here signed it.
            let before = Reached { lines: number - 1, old: Some((Hash32::ZERO, 0)), ..Reached::START };
            // One of its own, left from a history that was not the right one: it takes it away.
            if known.was_known && self.is_own(number, &bytes) && self.take_back(known, number, &bytes)? {
                continue;
            }
            if matches!(self.judge(known, &before, &bytes, false)?, Judged::Loose(..)) {
                return Err(damaged(&self.key_of(last + 1), format!("the line is missing, and there is one with the number {number}")));
            }
        }
        self.space.log_ends(&known.id, last);
        Ok(())
    }

    /// The end of the log, for one who writes: what names a state that is not there is settled first.
    fn tail(&self) -> Result<Reached> {
        for looks in 0..64 {
            let (known, walk) = self.to_the_end()?;
            // Behind a hole nobody else would read the line.
            places::is_mended(known.unmended.as_ref())?;
            self.is_decided(&known)?;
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

    /// `Ok` when there is one history of this log, or it is certain which of two is right.
    fn is_decided(&self, known: &Known) -> Result<()> {
        let Some(first) = known.open else { return Ok(()) };
        let why = "somebody put another line there than this device has read. This device goes on with what it has read, and adds nothing until an owner has \
                   added a line to the log";
        Err(corrupt(&self.key_of(first), why))
    }

    fn to_the_end(&self) -> Result<(Known, Walk)> {
        self.go_over(|known| self.walk(known, known.seen, u64::MAX, Leaves::Copies, &mut |_, _, _| Ok(true)))
    }

    /// Takes the place where the state would have been that the line `number` names, and those behind it that nobody signed who is known: so it never
    /// was, and they do not count.
    fn settle_ahead(&self, number: u64) -> Result<()> {
        let mut files = Vec::new();
        while files.len() < LOOKED_AT_MAX {
            let Some(bytes) = place(self.space.bucket.as_ref(), &self.key_of(number + files.len() as u64), LINE_LIMIT)? else { break };
            let by = parts(&bytes).and_then(|(raw, _)| serde_json::from_slice::<Body>(&raw).ok()).and_then(|body| id16("", &body.by).ok());
            let is_known = by.is_some_and(|by| self.space.facts_known(|_, people| people.devices.contains_key(&DeviceId::from_bytes(by))));
            if is_known {
                break;
            }
            files.push(file_hash(&bytes));
        }
        if files.is_empty() {
            return Ok(());
        }
        self.space.svc.append(&PeopleOp::Never { files }, None).map(|_| ())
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
        let (known, walk) = self.to_the_end()?;
        self.check_end(&known, &walk)?;
        Ok(walk.at.lines)
    }

    /// Who signed the line that keeps everybody from reading the log to its end: the id of the member. `None` when there is none, or when nobody can tell.
    /// Either something was exchanged on the drive before that line, and a device that has read more puts it right, or this member pretends it, and the
    /// log can be read again when the member is out.
    ///
    /// # Errors
    ///
    /// What the drive says.
    pub fn held_up_by(&self) -> Result<Option<String>> {
        if self.name == AUDIT {
            return Ok(None);
        }
        let (_, walk) = self.to_the_end()?;
        let device = match walk.loose.or(walk.cut) {
            Some((_, device)) => device,
            None => match self.first_held()? {
                Some(device) => device,
                None => return Ok(None),
            },
        };
        self.space.facts(|_, people| Ok(people.devices.get(&device).map(|device| hex(device.member.as_bytes()))))
    }

    /// Who signed the first line whose key is not found.
    fn first_held(&self) -> Result<Option<DeviceId>> {
        let mut from = 1;
        loop {
            match self.read_or_held(from, PAGE_MAX)? {
                Reading::Held { by, .. } => return Ok(Some(by)),
                Reading::Lines(lines) if lines.len() < PAGE_MAX => return Ok(None),
                Reading::Lines(lines) => from = lines.last().map_or(from, |last| last.number) + 1,
            }
        }
    }

    fn key_is_elsewhere(&self, number: u64) -> DriveError {
        DriveError::NotArrived { key: self.key_of(number), what: "the key of this line" }
    }

    /// The mark of the place `number`: its running hash, which holds every place before it. A reader that keeps it sees when the log is another one:
    /// an owner let it go on without some lines ([`Log::accept`]). `None` when the log ends before.
    ///
    /// # Errors
    ///
    /// As [`Log::read`].
    pub fn mark(&self, number: u64) -> Result<Option<String>> {
        let (_, walk) = self.go_over(|known| self.walk(known, self.point(known, number), number, Leaves::Copies, &mut |_, _, _| Ok(true)))?;
        Ok((walk.at.lines == number).then(|| hex(walk.at.hash.as_bytes())))
    }

    /// Lets the log go on with the lines that are there, for everybody, when some are gone or were exchanged and no device puts them back. What lies there now
    /// counts as it is: look at it first. A device that still has a line of its own which is given up here writes it once more, behind the others. The audit
    /// says which lines were given up. Answers the number of the last line.
    ///
    /// # Errors
    ///
    /// `Denied` for a device whose member is no owner of the account, `NotFound` for a log without a line.
    pub fn accept(&self) -> Result<u64> {
        if self.name == AUDIT || !self.space.svc.is_owner()? {
            return Err(denied("only an owner of the account lets a log go on that has lost lines"));
        }
        let (space, drive) = (hex(self.space.id.as_bytes()), self.space.bucket.as_ref());
        // The last place that a device of the account signed. What anybody left far behind it is not of the log.
        let is_line = |number: u64, bytes: &[u8]| {
            let (raw, sig) = parts(bytes)?;
            let head: serde_json::Value = serde_json::from_slice(&raw).ok()?;
            let is = |name: &str, value: &str| head.get(name).and_then(serde_json::Value::as_str) == Some(value);
            let is_here = is("space", &space) && is("log", &self.folder) && head.get("number").and_then(serde_json::Value::as_u64) == Some(number);
            let by = DeviceId::from_bytes(id16("", head.get("by")?.as_str()?).ok()?);
            self.space.facts_known(|_, people| people.devices.get(&by).filter(|_| is_here)?.keys.verify("", LINE_DOMAIN, &raw, &sig).ok())
        };
        let mut there: Vec<u64> = self.numbers(1)?.into_iter().map(|there| there.number).collect();
        while let Some(last) = there.last() {
            if place(drive, &self.key_of(*last), LINE_LIMIT)?.is_some_and(|bytes| is_line(*last, &bytes).is_some()) {
                break;
            }
            there.pop();
        }
        let (mut at, mut gone) = (Reached::START, Vec::new());
        for number in &there {
            if *number > at.lines + 1 {
                gone.push((at.lines + 1, number - 1));
                at = at.after_hole(number - 1);
            }
            at = at.after(&place(drive, &self.key_of(*number), LINE_LIMIT)?.ok_or_else(|| conflict("the log"))?);
        }
        if at.lines == 0 {
            return Err(crate::util::missing("the log"));
        }
        if gone.len() > HOLES_MAX {
            return Err(denied(format!("the log has more than {HOLES_MAX} holes")));
        }
        self.space.sign_by_right(&ChainOp::Accept { log: self.folder.clone(), number: at.lines, hash: hex(at.hash.as_bytes()), gone })?;
        Ok(at.lines)
    }

    /// Adds a line and answers its number. It goes behind whatever lies there. [`Log::add`] says more of how it ended.
    ///
    /// # Errors
    ///
    /// `Denied` for a member that does not write here and for the audit, `InvalidConfig` for a line
    /// that is too long, `Corrupt` as [`Log::read`]. After an error of the drive the line may be there all the same.
    pub fn append(&self, text: &str) -> Result<u64> {
        self.add(text, None).number()
    }

    /// Adds a line. `after`: only when the place with this number is still the last one of the log ([`Log::end`]), for a line that is right only as
    /// long as nobody else has written one: else the answer is [`Written::Theirs`].
    pub fn add(&self, text: &str, after: Option<u64>) -> Written {
        if self.name == AUDIT {
            return Written::Refused(denied("nobody writes the audit: it is read from what was done"));
        }
        if text.len() > LINE_MAX {
            return Written::Refused(invalid(format!("a line has at most {LINE_MAX} bytes, this one has {}", text.len())));
        }
        self.write(Some(text), after)
    }

    /// Adds a line, or for `None` one that says nothing, `after` as in [`Log::add`].
    fn write(&self, text: Option<&str>, after: Option<u64>) -> Written {
        self.try_write(text, after).unwrap_or_else(Written::unsent)
    }

    /// An error is one from before anything was sent.
    fn try_write(&self, text: Option<&str>, after: Option<u64>) -> Result<Written> {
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
            if after.is_some_and(|last| at.lines != last) {
                return Ok(Written::Theirs);
            }
            // The state after the lines: nobody who wrote one of them knew more. And the key and the right that were asked before still hold in it.
            let moment = self.space.moment()?;
            if !self.space.writes_in(&moment, ready.as_ref().map(|ready| ready.epoch))? {
                continue;
            }
            let number = at.lines + 1;
            let sealed = match text.zip(ready.as_ref()) {
                Some((text, ready)) => {
                    let key = line_key(&ready.key);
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
            let sent = create(drive, &key, &bytes);
            if let Err(why) = &sent {
                if !of_the_drive(why) {
                    return Ok(Written::Refused(why.clone()));
                }
            }
            if sent != Ok(true) {
                // A drive that sends a write again can refuse the second one because the first is there. And an answer can be lost. The place says it.
                match (sent, place(drive, &key, LINE_LIMIT)) {
                    (_, Ok(Some(there))) if there == bytes => {}
                    (_, Ok(Some(_))) if after.is_some() => return Ok(Written::Theirs),
                    // Somebody else's line, or one that is gone again: behind it, then.
                    (_, Ok(Some(_))) | (Ok(_), Ok(None)) => continue,
                    (Err(why), Ok(None)) | (_, Err(why)) => return Ok(Written::Unsure { number, why }),
                }
            }
            // This device remembers its own line like any other.
            let noted = self.known().and_then(|known| self.walk(&known, known.seen, number, Leaves::Copies, &mut |_, _, _| Ok(true)));
            self.space.svc.note(self.work(|space, log| Work::NoteLine { space, log }), &noted);
            return Ok(match noted {
                Ok(_) => Written::Done(number),
                Err(why) => Written::Unnoted { number, why },
            });
        }
        Ok(Written::Theirs)
    }

    /// The lines from the number `from` on (the first is 1), at most `count` of them. A device that has not read the log yet follows it from its first
    /// line, wherever it begins.
    ///
    /// # Errors
    ///
    /// `Corrupt` for a line that is missing or was exchanged, and for a log that is another one than this device has read; `NotArrived` for a line whose
    /// key is still on its way: the file with the older keys of the space is not there yet, or the line was written in a history of the space that gave way
    /// to another one, and the device that wrote it has not brought the key ([`Log::held_up_by`] says whose it is); `Denied` for a member that does not read.
    pub fn read(&self, from: u64, count: usize) -> Result<Vec<Line>> {
        match self.read_or_held(from, count)? {
            Reading::Lines(lines) => Ok(lines),
            Reading::Held { number, .. } => Err(self.key_is_elsewhere(number)),
        }
    }

    fn read_or_held(&self, from: u64, count: usize) -> Result<Reading> {
        let from = from.max(1);
        let count = count.min(PAGE_MAX);
        if self.name == AUDIT {
            return Ok(Reading::Lines(self.space.audit()?.into_iter().filter(|l| l.number >= from).take(count).collect()));
        }
        let mut ready = self.space.ready()?;
        let mut out = Vec::new();
        if count == 0 {
            return Ok(Reading::Lines(out));
        }
        let (mut strays, mut held) = (None, None);
        let (known, walk) = self.go_over(|known| {
            out.clear();
            held = None;
            self.walk(known, self.point(known, from - 1), u64::MAX, Leaves::Copies, &mut |line, writer, at| {
            let (Kind::New { text: Some((epoch, text)), .. } | Kind::Old { epoch, text, .. }) = &line.kind else { return Ok(true) };
            if at.lines < from {
                return Ok(true);
            }
            if *epoch > ready.epoch {
                ready = self.space.ready()?;
            }
            let history = if matches!(line.kind, Kind::New { chain: 0, .. }) { History::GaveWay } else { History::Holds };
            match self.text_of(at.lines, (*epoch, text), history, &ready, &mut strays)? {
                Text::Is(text) => {
                    let Writer { name: by, role, rank } = writer;
                    let (member, device) = (hex(line.member.as_bytes()), hex(line.device.as_bytes()));
                    out.push(Line { number: at.lines, at: line.at, by, member, device, role, rank, text, mark: hex(at.hash.as_bytes()) });
                }
                Text::Nothing => {}
                // A log without its older lines looks like a shorter one, and whoever goes by it decides something else than the others.
                Text::NotArrived { file } => return Err(not_arrived(&file)),
                // The same. But whoever does not write here any more brings no key, and stops nobody.
                Text::KeyIsElsewhere => {
                    if self.space.facts_known(|chain, people| writes_now(chain, people, &line.device, &line.member)) {
                        held = Some((at.lines, line.device));
                        return Ok(false);
                    }
                }
            }
            Ok(out.len() < count)
            })
        })?;
        if let Some((number, by)) = held {
            return Ok(Reading::Held { number, by });
        }
        if walk.is_end {
            self.check_end(&known, &walk)?;
        }
        Ok(Reading::Lines(out))
    }

    /// What the sealed text of a line says, under the key of the epoch beside it. `strays`: the keys of histories that gave way, once they were looked for.
    fn text_of(&self, number: u64, (epoch, text): (u32, &str), history: History, ready: &Ready, strays: &mut Option<Vec<DriveKey>>) -> Result<Text> {
        let at = self.key_of(number);
        let open = |key: &DriveKey| {
            let text = unb64(&at, text).and_then(|sealed| unseal(&at, &*line_key(key), &self.context(number), &sealed)).ok()?;
            Some(String::from_utf8(text.to_vec()).map_or(Text::Nothing, Text::Is))
        };
        let under_the_listed = match ready.key_of(epoch) {
            KeyOf::Is(key) => open(key),
            KeyOf::NotArrived { file } => return Ok(Text::NotArrived { file: file.to_string() }),
            KeyOf::Unknown => None,
        };
        match (under_the_listed, history) {
            (Some(text), History::Holds | History::GaveWay) => return Ok(text),
            (None, History::Holds) => return Ok(Text::Nothing),
            (None, History::GaveWay) => {}
        }
        if strays.is_none() {
            *strays = Some(self.space.strays()?);
        }
        for key in strays.iter().flatten() {
            if let Some(text) = open(key) {
                // drop: a drive can take no file from a viewer, and then the device of somebody who writes does it
                let _ = self.space.share_stray(key);
                return Ok(text);
            }
        }
        Ok(Text::KeyIsElsewhere)
    }

    /// Whether this log has a line from after the last time that somebody lost something: a role in the space or a part of it, a rank, a device, the
    /// account. Until then whoever lost it can still sign a line as of before. The library writes such lines itself when a manager looks at the space.
    ///
    /// # Errors
    ///
    /// As [`Log::read`].
    pub fn is_settled(&self) -> Result<bool> {
        let moment = self.space.moment()?;
        let (known, walk) = self.to_the_end()?;
        self.check_end(&known, &walk)?;
        // One that nobody has begun begins with whoever is still here.
        Ok(known.start.is_none() || is_after(&walk.at, &moment))
    }

    /// Writes a line that says nothing, when the log has none from after the last loss.
    pub(crate) fn close(&self, moment: &Moment) -> Result<()> {
        if is_after(&self.tail()?, moment) {
            return Ok(());
        }
        match self.write(None, None) {
            Written::Done(_) => Ok(()),
            Written::Theirs => Err(conflict("a log (too many devices write it)")),
            // One that this device does not know could be taken away again, and it would go on believing that the log is closed.
            Written::Unnoted { why, .. } | Written::Unsure { why, .. } | Written::NotReached(why) | Written::Refused(why) => Err(why),
        }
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
