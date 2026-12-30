//! What the servers must still know after they were set back to an older copy (planning/architecture.md section 5.17 step 5, storage protocol
//! 8.10): which accounts were erased, and who was taken out of an account.
//!
//! # Erased accounts
//!
//! One line stays for each erased account: its number, the version of its last paper about the payment, and the day. The line has no name,
//! no address and no key.
//!
//! The lines are rows of the registry, so every snapshot has them. They also lie beside the snapshots off-site, because a snapshot from before
//! the deletion does not have the line. Whoever sets the servers back puts all journals together that he finds ([`Journal::add`]) and writes
//! their lines into the restored registry **before** it answers anybody. That is the whole replay: an account that has a line and rows is
//! [`Standing::SetAside`].
//!
//! Example: Anna's account was erased on Tuesday. On Friday all servers burn, and the only copy is from Monday. In this copy the account is
//! there, with its order that had waited 13 days. The journal has the line from Tuesday, so nobody can open the account in the meantime. The
//! order counts within a day, and the account is erased a second time.
//!
//! A line alone erases no account. It closes it. So a journal that somebody has changed can lock people out, and an operator sees that and
//! takes a good one; but it can destroy no files. For that it takes the order in the team log, or, when the copy is older than the order, the
//! signed word of the operator: this account, and the day in its line ([`crate::begin_again`]). Until then it stays closed.
//!
//! # Who was taken out
//!
//! The same file says who was taken out of an account: each device and each person ([`Out`]). Example: at noon somebody makes a copy, and at one
//! o'clock Anna throws her stolen phone out. At three all servers burn. In the copy the phone is one of her devices, and only her laptop knows
//! better, which sleeps until Monday. The line from one o'clock keeps the phone out until then. It changes nothing in the team log: only the
//! people of the account can sign there.
//!
//! Two more lines are of the same kind. One is about a key that signed for the account without a person ([`Who::Delegate`]), for example the one
//! of a program that brings new employees in. The other one is about the ways back of a person ([`Ways`]): Anna has lost her printed code and
//! makes a new one at one o'clock. In the copy of noon the lost code still opens her account. The line says that only the set of one o'clock and
//! later ones do.
//!
//! An account that is erased needs no such lines any more, so they go with its own line.
//!
//! # The file
//!
//! ```text
//! "azlin-journal-2\n"          16 bytes
//! number of lines              8 bytes, the big end first
//! for each line, in order      49 bytes: kind 1, account 16, who 16, number 8, day 8 (its first second since 1970)
//!   kind 1, erased account       who: zeros. number: the version of its last paper
//!   kind 2, device taken out     who: the device. number: its entry in the team log, or 0 without one
//!   kind 3, person taken out     who: the person. number: the same
//!   kind 4, ways back            who: the person. number: which set of ways counts ([`SetOfWays`])
//!   kind 5, key taken out        who: the first half of the name of the key. number: as for a device
//! hash over all of this        48 bytes
//! ```

use std::collections::btree_map::Entry;
use std::collections::BTreeMap;

use azlin_regbase::{AccountId, DayStart, DeviceId, LeaderTime, MemberId, SignerId};
use azlin_seams::{hash48, Epoch, RestoreEpoch};
use azlin_teamlog::EntitlementVersion;

use crate::steps::Erasing;

const HEAD: &[u8; 16] = b"azlin-journal-2\n";
const HASH_DOMAIN: &str = "azlin-journal-v2";
/// Kind, account, who: the lines of a file rise by these bytes, and no two have the same.
const KEY_LEN: usize = 33;
const LINE_LEN: usize = KEY_LEN + 16;
const HASH_LEN: usize = 48;

const ERASED: u8 = 1;
const DEVICE: u8 = 2;
const MEMBER: u8 = 3;
const WAYS: u8 = 4;
const DELEGATE: u8 = 5;

/// The line of one erased account.
///
/// No paper about a payment makes a row for an account that has a line, whatever its version is. Example: Anna is charged once more on the day
/// on which her account goes, and the paper comes an hour later. With a row the account would be [`Standing::SetAside`] from then on. The
/// payments service gives her the money back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Erased {
    /// The account.
    pub account: AccountId,
    /// The highest version of a paper about its payment.
    pub paper: EntitlementVersion,
    /// The day on which its deletion began.
    pub day: DayStart,
}

impl Erased {
    /// Two lines of the same account as one: the higher version and the first day.
    fn with(self, other: Erased) -> Erased {
        Erased {
            account: self.account,
            paper: self.paper.max(other.paper),
            day: self.day.min(other.day),
        }
    }
}

/// Who was taken out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Who {
    /// A device. Its number is never used again: a phone that comes back is a new device.
    Device(DeviceId),
    /// A person or an app, with all devices.
    Member(MemberId),
    /// A key that signed for the account without a person. It stays out, also when somebody had let it in once more before the servers burnt:
    /// whoever needs it makes a new key.
    Delegate(KeyHalf),
}

/// The first half of the name of a key ([`SignerId`]). A line has no place for more, and nobody finds a second key with the same half.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct KeyHalf([u8; 16]);

impl KeyHalf {
    /// The half that these bytes are.
    #[must_use]
    pub const fn from_bytes(bytes: [u8; 16]) -> KeyHalf {
        KeyHalf(bytes)
    }

    /// Its bytes.
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; 16] {
        &self.0
    }
}

impl From<&SignerId> for KeyHalf {
    fn from(key: &SignerId) -> KeyHalf {
        let mut half = [0; 16];
        for (place, byte) in half.iter_mut().zip(key.as_bytes()) {
            *place = *byte;
        }
        KeyHalf(half)
    }
}

/// The line of a device or a person that was taken out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Out {
    /// The account.
    pub account: AccountId,
    /// Who.
    pub who: Who,
    /// The number of the entry in the team log that did it. `None`: there is no such entry, for example after "lock everything but this
    /// laptop".
    pub entry: Option<u64>,
    /// The day.
    pub day: DayStart,
}

impl Out {
    /// Two lines about the same one as one: the entry when one of them knows it, and the first day.
    fn with(self, other: Out) -> Out {
        Out {
            account: self.account,
            who: self.who,
            entry: self.entry.max(other.entry),
            day: self.day.min(other.day),
        }
    }
}

/// Which set of ways back. A later one is greater.
///
/// The team log numbers the sets of a person 1, 2, 3. After a restore it goes on from the copy, so it can give the number 3 a second time. The
/// restore stands in front of the number for that reason: a set of today is greater than each one from before the fire.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SetOfWays(u64);

impl SetOfWays {
    /// The set with this number, out of an entry that names this restore. A restore is a second since 1970, so it fits into the upper half
    /// until the year 2106.
    #[must_use]
    pub fn new(restore: RestoreEpoch, number: Epoch) -> SetOfWays {
        let restore = restore.get().min(u64::from(u32::MAX));
        SetOfWays((restore << 32) | u64::from(number.get()))
    }

    /// As one number: the restore in the upper half, the number of the set in the lower one.
    #[must_use]
    pub const fn number(self) -> u64 {
        self.0
    }

    /// The set that such a number names. The first set of a person has the number 1, so there is none when the lower half is zero.
    #[must_use]
    pub const fn from_number(number: u64) -> Option<SetOfWays> {
        if number & 0xffff_ffff == 0 {
            None
        } else {
            Some(SetOfWays(number))
        }
    }
}

/// The line of the ways back of a person: a printed code or two contacts sign for her only when they stand in this set or in a later one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Ways {
    /// The account.
    pub account: AccountId,
    /// The person.
    pub member: MemberId,
    /// The newest set that counted.
    pub set: SetOfWays,
    /// The day on which it began to count.
    pub day: DayStart,
}

/// All lines, for the file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Journal {
    erased: BTreeMap<AccountId, Erased>,
    /// None of them is of an erased account.
    out: BTreeMap<(AccountId, Who), Out>,
    /// The same.
    ways: BTreeMap<(AccountId, MemberId), Ways>,
}

/// Why a file is no journal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum JournalFault {
    /// It begins with other words, or it was written by a later release.
    #[error("not a journal of this release")]
    OtherHead,
    /// It is shorter or longer than its number of lines says.
    #[error("the journal has another length than it says")]
    Length,
    /// Its hash is another one.
    #[error("the journal was changed or damaged")]
    Hash,
    /// A line does not come behind the one before it.
    #[error("line {0} of the journal is not in order")]
    Order(u64),
    /// A line says something that no line says.
    #[error("line {0} of the journal is of no known kind")]
    Kind(u64),
    /// A day does not begin at midnight.
    #[error("line {0} of the journal has a time that is no day")]
    Day(u64),
}

/// One line as it is read.
enum Line {
    Erased(Erased),
    Out(Out),
    Ways(Ways),
}

impl Journal {
    /// Puts a line in. A second one for the same account makes one line of both.
    pub fn add_line(&mut self, line: Erased) {
        match self.erased.entry(line.account) {
            Entry::Vacant(place) => {
                place.insert(line);
                self.out.retain(|(account, _), _| *account != line.account);
                self.ways.retain(|(account, _), _| *account != line.account);
            }
            Entry::Occupied(mut place) => {
                let both = place.get().with(line);
                place.insert(both);
            }
        }
    }

    /// Puts the line of somebody in who was taken out. An erased account has none.
    pub fn add_out(&mut self, line: Out) {
        if self.erased.contains_key(&line.account) {
            return;
        }
        match self.out.entry((line.account, line.who)) {
            Entry::Vacant(place) => {
                place.insert(line);
            }
            Entry::Occupied(mut place) => {
                let both = place.get().with(line);
                place.insert(both);
            }
        }
    }

    /// Puts the line of the ways back of a person in. Of two sets the later one counts. An erased account has none.
    pub fn add_ways(&mut self, line: Ways) {
        if self.erased.contains_key(&line.account) {
            return;
        }
        let held = self.ways.entry((line.account, line.member)).or_insert(line);
        // The same set twice: the first day.
        if line.set > held.set || (line.set == held.set && line.day < held.day) {
            *held = line;
        }
    }

    /// Puts all lines of another journal in. The order in which journals are put together makes no difference.
    pub fn add(&mut self, other: &Journal) {
        for line in other.lines() {
            self.add_line(*line);
        }
        for line in other.outs() {
            self.add_out(*line);
        }
        for line in other.ways() {
            self.add_ways(*line);
        }
    }

    /// The line of an account.
    #[must_use]
    pub fn line(&self, account: &AccountId) -> Option<&Erased> {
        self.erased.get(account)
    }

    /// The lines of the erased accounts, in the order of their accounts.
    pub fn lines(&self) -> impl Iterator<Item = &Erased> {
        self.erased.values()
    }

    /// The lines of those who were taken out, account by account.
    pub fn outs(&self) -> impl Iterator<Item = &Out> {
        self.out.values()
    }

    /// The lines of the ways back, account by account.
    pub fn ways(&self) -> impl Iterator<Item = &Ways> {
        self.ways.values()
    }

    /// The bytes of the file. Equal journals have equal bytes.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let count = self.erased.len() + self.out.len() + self.ways.len();
        let mut lines: Vec<[u8; LINE_LEN]> = Vec::with_capacity(count);
        lines.extend(self.erased.values().map(erased_line));
        lines.extend(self.out.values().map(out_line));
        lines.extend(self.ways.values().map(ways_line));
        lines.sort_unstable();
        let mut out = Vec::with_capacity(HEAD.len() + 8 + lines.len() * LINE_LEN + HASH_LEN);
        out.extend_from_slice(HEAD);
        out.extend_from_slice(&(lines.len() as u64).to_be_bytes());
        for line in &lines {
            out.extend_from_slice(line);
        }
        let hash = hash48(HASH_DOMAIN, &[&out]);
        out.extend_from_slice(hash.as_bytes());
        out
    }

    /// Reads a file.
    ///
    /// # Errors
    ///
    /// [`JournalFault`]. A journal with a fault is not used at all: with half of the lines, accounts and stolen devices would come back.
    pub fn from_bytes(bytes: &[u8]) -> Result<Journal, JournalFault> {
        let (text, hash) = bytes
            .split_last_chunk::<HASH_LEN>()
            .ok_or(JournalFault::Length)?;
        let (head, rest) = text.split_first_chunk::<16>().ok_or(JournalFault::Length)?;
        if head != HEAD {
            return Err(JournalFault::OtherHead);
        }
        let (count, lines) = rest.split_first_chunk::<8>().ok_or(JournalFault::Length)?;
        let count = usize::try_from(u64::from_be_bytes(*count)).ok();
        if count.and_then(|count| count.checked_mul(LINE_LEN)) != Some(lines.len()) {
            return Err(JournalFault::Length);
        }
        if hash48(HASH_DOMAIN, &[text]).as_bytes() != hash {
            return Err(JournalFault::Hash);
        }
        let mut all = Journal::default();
        let mut before: Option<&[u8; KEY_LEN]> = None;
        for (number, line) in (1u64..).zip(lines.chunks_exact(LINE_LEN)) {
            let (key, _) = line
                .split_first_chunk::<KEY_LEN>()
                .ok_or(JournalFault::Length)?;
            if before.is_some_and(|before| before >= key) {
                return Err(JournalFault::Order(number));
            }
            before = Some(key);
            match read_line(line, number)? {
                Line::Erased(line) => all.add_line(line),
                Line::Out(line) => all.add_out(line),
                Line::Ways(line) => all.add_ways(line),
            }
        }
        Ok(all)
    }
}

fn line_of(
    kind: u8,
    account: &AccountId,
    who: &[u8; 16],
    number: u64,
    day: DayStart,
) -> [u8; LINE_LEN] {
    let mut line = [0; LINE_LEN];
    let parts: [&[u8]; 5] = [
        &[kind],
        account.as_bytes(),
        who,
        &number.to_be_bytes(),
        &day.start().as_secs().to_be_bytes(),
    ];
    for (place, byte) in line.iter_mut().zip(parts.into_iter().flatten()) {
        *place = *byte;
    }
    line
}

fn erased_line(line: &Erased) -> [u8; LINE_LEN] {
    line_of(ERASED, &line.account, &[0; 16], line.paper.0, line.day)
}

fn out_line(line: &Out) -> [u8; LINE_LEN] {
    let (kind, who) = match &line.who {
        Who::Device(device) => (DEVICE, device.as_bytes()),
        Who::Member(member) => (MEMBER, member.as_bytes()),
        Who::Delegate(key) => (DELEGATE, key.as_bytes()),
    };
    line_of(kind, &line.account, who, line.entry.unwrap_or(0), line.day)
}

fn ways_line(line: &Ways) -> [u8; LINE_LEN] {
    let who = line.member.as_bytes();
    line_of(WAYS, &line.account, who, line.set.number(), line.day)
}

fn read_line(line: &[u8], number: u64) -> Result<Line, JournalFault> {
    let (kind, rest) = line.split_first().ok_or(JournalFault::Length)?;
    let (account, rest) = rest.split_first_chunk::<16>().ok_or(JournalFault::Length)?;
    let (who, rest) = rest.split_first_chunk::<16>().ok_or(JournalFault::Length)?;
    let (count, rest) = rest.split_first_chunk::<8>().ok_or(JournalFault::Length)?;
    let day = rest.first_chunk::<8>().ok_or(JournalFault::Length)?;
    let account = AccountId::from_bytes(*account);
    let count = u64::from_be_bytes(*count);
    let day = LeaderTime::from_secs(u64::from_be_bytes(*day));
    let day = DayStart::from_start(day).ok_or(JournalFault::Day(number))?;
    let who = match *kind {
        ERASED if *who == [0; 16] => {
            return Ok(Line::Erased(Erased {
                account,
                paper: EntitlementVersion(count),
                day,
            }))
        }
        DEVICE => Who::Device(DeviceId::from_bytes(*who)),
        MEMBER => Who::Member(MemberId::from_bytes(*who)),
        DELEGATE => Who::Delegate(KeyHalf::from_bytes(*who)),
        WAYS => {
            return Ok(Line::Ways(Ways {
                account,
                member: MemberId::from_bytes(*who),
                set: SetOfWays::from_number(count).ok_or(JournalFault::Kind(number))?,
                day,
            }))
        }
        _ => return Err(JournalFault::Kind(number)),
    };
    Ok(Line::Out(Out {
        account,
        who,
        entry: (count > 0).then_some(count),
        day,
    }))
}

/// Whether the registry has a row of the account.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum There {
    /// It has.
    Yes,
    /// It has none.
    No,
}

/// What the journal says about an account. The registry asks before it asks anything else about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    /// The journal does not know it. Whether there is such an account, its row says.
    NotErased,
    /// Its deletion is under way. Only a space with a [`crate::Kept`] row can be read, by those who could read it before. Every write is
    /// refused, except the end of a hold.
    Erasing,
    /// A restored copy from before the deletion has it. It is closed for everybody. It takes one thing: the operator's signed word that it
    /// goes once more ([`crate::begin_again`]). A line alone erases no account: whoever can write into a journal could name anybody there.
    SetAside,
    /// It is gone.
    Gone,
}

/// A deletion is under way for an account that has no line in the journal. The rows are damaged.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("a deletion is under way, and the journal has no line for it")]
pub struct NoLine;

/// What an account is, by its three rows: its line in the journal, how far its deletion is, and its own row.
///
/// # Errors
///
/// [`NoLine`].
pub fn standing(
    line: Option<&Erased>,
    erasing: Option<&Erasing>,
    row: There,
) -> Result<Standing, NoLine> {
    match (line, erasing, row) {
        (Some(_), Some(_), There::Yes | There::No) => Ok(Standing::Erasing),
        (Some(_), None, There::Yes) => Ok(Standing::SetAside),
        (Some(_), None, There::No) => Ok(Standing::Gone),
        (None, None, There::Yes | There::No) => Ok(Standing::NotErased),
        (None, Some(_), There::Yes | There::No) => Err(NoLine),
    }
}

#[cfg(test)]
#[path = "journal_test.rs"]
mod tests;
