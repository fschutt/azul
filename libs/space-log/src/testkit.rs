//! People with keys and a log in memory, for tests: of this crate, and of the programs that use it.
//!
//! The keys and the signatures are real ones, so a test that changes a byte sees the same refusal as a person would. The random numbers
//! come from a seed. Nothing here is of use in a program: whoever knows the seed knows the keys.
//!
//! ```
//! use azlin_space_log::testkit::{Log, People, Person};
//! use azlin_space_log::{check, Place, ShownHead, Space, Taken};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let anna = Person::new(1)?;
//! let mut people = People::default();
//! people.let_in(&anna, 0);
//!
//! let mut log = Log::new(7);
//! let first = log.add(&anna, &log.change(&anna))?;
//!
//! let space = Space {
//!     id: log.space(),
//!     place: Place::OneAfterTheOther,
//!     members: &people,
//!     restores: &[],
//! };
//! let head = ShownHead::from_folder(&first.to_head_value())?;
//! let bytes = log.bytes(&first).map(<[u8]>::to_vec).unwrap_or_default();
//! let taken = check(azlin_known::Read::Known(&bytes), &space, &head)?;
//! assert!(matches!(taken, Taken::Newest(_)));
//! # Ok(())
//! # }
//! ```

use core::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};

use azlin_known::{Read, Why};
use azlin_regbase::{DocumentKey, KeyFault, Place, SignerPublic};
use azlin_seams::sim::Rng;
use azlin_seams::{
    hash48, AccountId, ChainSeq, DeviceId, Entropy, EntropyError, Epoch, MemberId, RestoreEpoch,
    SpaceId, UnixTime,
};

use crate::body::{Author, Before, Body, FilesRoot, Home, Pack, Position, Sealed};
use crate::check::Checked;
use crate::entry::{hash_of, MakeError};
use crate::kind::{Kind, Losses};
use crate::names::{EntryName, EntryNumber, EntryRef, LogPoint};
use crate::origins::{Line, NewTable, Origins};
use crate::space::{KeyChange, Members, Writer};
use crate::versions::{FileVersion, Lists, RowList, VersionId};
use crate::walk::Entries;

/// Random numbers from a seed.
pub struct Dice(Rng);

impl Dice {
    /// The numbers of this seed.
    #[must_use]
    pub const fn new(seed: u64) -> Dice {
        Dice(Rng::new(seed))
    }
}

impl Entropy for Dice {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), EntropyError> {
        self.0.fill_bytes(out);
        Ok(())
    }
}

/// Somebody with one device and its key.
pub struct Person {
    author: Author,
    key: DocumentKey,
}

impl Person {
    /// The person with this number, a member of the account that the space belongs to. The same number gives the same person.
    ///
    /// # Errors
    ///
    /// The key could not be made.
    pub fn new(number: u8) -> Result<Person, KeyFault> {
        Person::with_home(number, Home::Here)
    }

    /// The same as a guest from another account, whose device is looked up at `log` of the team log there.
    ///
    /// # Errors
    ///
    /// The key could not be made.
    pub fn guest(number: u8, account: u8, log: u64) -> Result<Person, KeyFault> {
        let home = Home::Elsewhere {
            account: AccountId::from_bytes([account; 16]),
            log: place(account, log),
        };
        Person::with_home(number, home)
    }

    fn with_home(number: u8, home: Home) -> Result<Person, KeyFault> {
        let key = DocumentKey::generate(&mut Dice::new(u64::from(number)))?;
        let author = Author {
            home,
            member: MemberId::from_bytes([number; 16]),
            device: DeviceId::from_bytes([number; 16]),
            signer: key.public().id(),
        };
        Ok(Person { author, key })
    }

    /// The author that this person is in an entry.
    #[must_use]
    pub const fn author(&self) -> Author {
        self.author
    }

    /// The key of the device.
    #[must_use]
    pub const fn key(&self) -> &DocumentKey {
        &self.key
    }

    /// A version of a file whose pointer has these bytes and names the device of this person.
    #[must_use]
    pub fn wrote(&self, pointer: &str) -> FileVersion {
        FileVersion {
            id: VersionId::of(pointer.as_bytes()),
            author_device: self.author.device,
        }
    }
}

/// What a device knows that has read up to `newest` and was given exactly these lines, right or wrong. A table that is written from it says
/// the same.
#[must_use]
pub fn told(newest: &Checked, lines: &[(FileVersion, EntryRef)]) -> Origins {
    let mut origins = Origins::new();
    origins.read_to = Some(newest.entry().point);
    let line = |(version, entry): &(FileVersion, EntryRef)| Line {
        version: *version,
        entry: *entry,
    };
    origins.lines = lines.iter().map(line).collect();
    origins
}

/// What stands before the bytes in place of a seal.
const SEAL: &[u8] = b"sealed for the test: ";

/// Bytes with a seal that hides nothing. A storage that changes them is noticed all the same, by their sum.
#[must_use]
pub fn seal(opened: &[u8]) -> Vec<u8> {
    [SEAL, opened].concat()
}

/// From when until when somebody may write.
struct Right {
    author: Author,
    key: SignerPublic,
    from: u64,
    taken_out: Option<u64>,
    left_the_team: Option<u64>,
}

/// The two lists that say who may write, as a device knows them.
pub struct People {
    rights: Vec<Right>,
    changes: Vec<KeyChange>,
    read_to: Position,
}

/// Nobody may write, and the device has read both lists to their end.
impl Default for People {
    fn default() -> People {
        People {
            rights: Vec::new(),
            changes: Vec::new(),
            read_to: at(u64::MAX, u64::MAX),
        }
    }
}

/// The member list of the space, for [`place`].
const SPACE_CHAIN: u8 = 0;

/// The log of the team, for [`place`].
const TEAM_LOG: u8 = 255;

/// The place with this number in a list that no restore has touched. The hash comes from the number, so everybody names the same entry. The
/// guests of an account have a list of their own, with the number of the account.
#[must_use]
pub fn place(list: u8, number: u64) -> Place {
    let seq = number.to_be_bytes();
    Place {
        seq: ChainSeq::new(number),
        hash: hash48("azlin-space-log-testkit-place", &[&[list], &seq]),
        restores: RestoreEpoch::ZERO,
    }
}

/// A position from its two numbers.
#[must_use]
pub fn at(space_chain: u64, team_log: u64) -> Position {
    Position {
        space_chain: place(SPACE_CHAIN, space_chain),
        team_log: place(TEAM_LOG, team_log),
    }
}

impl People {
    /// The person may write from this place of the member list on.
    pub fn let_in(&mut self, person: &Person, from: u64) {
        self.rights.push(Right {
            author: person.author,
            key: person.key.public().clone(),
            from,
            taken_out: None,
            left_the_team: None,
        });
    }

    /// The person may not write any more from this place of the member list on.
    pub fn take_out(&mut self, person: &Person, at: u64) {
        for right in &mut self.rights {
            if right.author == person.author {
                right.taken_out = Some(at);
            }
        }
    }

    /// The person is no member of the team any more from this place of the team log on. The member list of the space does not say so.
    pub fn leaves_the_team(&mut self, person: &Person, at: u64) {
        for right in &mut self.rights {
            if right.author == person.author {
                right.left_the_team = Some(at);
            }
        }
    }

    /// The space gets a new key.
    pub fn new_key(&mut self, change: KeyChange) {
        self.changes.push(change);
    }

    /// The device has read the lists only as far as this.
    pub fn read_only_to(&mut self, position: Position) {
        self.read_to = position;
    }
}

impl Members for People {
    fn writer(&self, author: &Author, at: &Position) -> Read<Writer> {
        if !self.read_to.reaches(at) {
            return Read::NotKnown(Why::NoAnswer);
        }
        let Some(right) = self.rights.iter().find(|right| right.author == *author) else {
            return Read::NotThere;
        };
        let place = at.space_chain.seq.get();
        let may = right.from <= place
            && right.taken_out.is_none_or(|end| place < end)
            && right
                .left_the_team
                .is_none_or(|end| at.team_log.seq.get() < end);
        Read::Known(if may {
            Writer::May(right.key.clone())
        } else {
            Writer::MayNot
        })
    }

    fn key_changes(&self) -> Read<&[KeyChange]> {
        Read::Known(&self.changes)
    }
}

/// The log of a space in memory. It gives out what was put in, as a storage does, and counts how often somebody asks.
pub struct Log {
    space: SpaceId,
    objects: BTreeMap<EntryRef, Vec<u8>>,
    /// The sealed lists, tables and pages, by name.
    lists: BTreeMap<String, Vec<u8>>,
    newest: Option<EntryRef>,
    dice: Dice,
    opened: Cell<u32>,
}

impl Log {
    /// An empty log of the space with this number.
    #[must_use]
    pub fn new(space: u8) -> Log {
        Log {
            space: SpaceId::from_bytes([space; 16]),
            objects: BTreeMap::new(),
            lists: BTreeMap::new(),
            newest: None,
            dice: Dice::new(u64::from(space)),
            opened: Cell::new(0),
        }
    }

    /// The space.
    #[must_use]
    pub const fn space(&self) -> SpaceId {
        self.space
    }

    /// The entry that was added last.
    #[must_use]
    pub const fn newest(&self) -> Option<&EntryRef> {
        self.newest.as_ref()
    }

    /// A change by this person on top of the newest entry, not signed yet. A test changes in it what it is about.
    #[must_use]
    pub fn change(&self, person: &Person) -> Body {
        let (number, before) = match self.newest {
            None => (EntryNumber::FIRST, Before::First),
            Some(entry) => (
                entry.number().next().unwrap_or(entry.number()),
                Before::After(entry),
            ),
        };
        let seed = number.get().to_le_bytes();
        let sealed = |what: &[u8]| Sealed::of(&[what, seed.as_slice()].concat());
        let mut name = [0u8; 32];
        Rng::new(number.get()).fill_bytes(&mut name);
        Body {
            space: self.space,
            number,
            before,
            root: FilesRoot::from_bytes(name),
            added: vec![Pack {
                name,
                data: sealed(b"the objects of pack "),
                index: sealed(b"the index of pack "),
            }],
            replaced: Vec::new(),
            author: person.author,
            position: at(0, 0),
            key_epoch: Epoch::FIRST,
            restore_epoch: RestoreEpoch::ZERO,
            made_at: UnixTime::from_secs(1_800_000_000),
            kind: Kind::Change {
                rows: sealed(b"the rows of entry "),
                losses: Losses::none(0),
            },
        }
    }

    /// A change by this person with these rows, on top of the newest entry, stored with its list.
    ///
    /// # Errors
    ///
    /// The entry was not made ([`Body::sign`]).
    pub fn bring(&mut self, person: &Person, rows: &RowList) -> Result<EntryRef, MakeError> {
        let body = self.change(person);
        self.add_with_list(person, body, rows)
    }

    /// Signs this change with this list, and stores both.
    ///
    /// # Errors
    ///
    /// The entry was not made ([`Body::sign`]).
    pub fn add_with_list(
        &mut self,
        person: &Person,
        mut body: Body,
        rows: &RowList,
    ) -> Result<EntryRef, MakeError> {
        let sealed = seal(&rows.to_bytes());
        body.kind = Kind::Change {
            rows: Sealed::of(&sealed),
            losses: Losses {
                taken: rows.gone(),
                ..Losses::none(rows.gone())
            },
        };
        let entry = self.add(person, &body)?;
        self.lists.insert(entry.rows_object(), sealed);
        Ok(entry)
    }

    /// Signs this compaction or checkpoint with this table, and stores all of it.
    ///
    /// # Errors
    ///
    /// The entry was not made ([`Body::sign`]).
    pub fn add_with_table(
        &mut self,
        person: &Person,
        mut body: Body,
        table: NewTable,
    ) -> Result<EntryRef, MakeError> {
        let sealed = seal(&table.bytes);
        match &mut body.kind {
            Kind::Compaction { origins } | Kind::Checkpoint { origins, .. } => {
                *origins = Sealed::of(&sealed);
            }
            Kind::Change { .. } | Kind::SetBack { .. } | Kind::Yes { .. } => {}
        }
        let entry = self.add(person, &body)?;
        self.lists.extend(table.pages);
        self.lists.insert(entry.origins_object(), sealed);
        Ok(entry)
    }

    /// The names of everything that lies in the storage.
    pub fn stored(&self) -> impl Iterator<Item = String> + '_ {
        let entries = self.objects.keys().map(EntryRef::object);
        entries.chain(self.lists.keys().cloned())
    }

    /// Deletes everything whose name is not in this set.
    pub fn delete_all_but(&mut self, names: &BTreeSet<String>) {
        self.objects
            .retain(|entry, _| names.contains(&entry.object()));
        self.lists.retain(|name, _| names.contains(name));
    }

    /// The storage gives these sealed bytes under this name from now on.
    pub fn exchange(&mut self, object: String, sealed: Vec<u8>) {
        self.lists.insert(object, sealed);
    }

    /// Signs an entry with the key of this person and stores it. It is the newest one now.
    ///
    /// # Errors
    ///
    /// The entry was not made ([`Body::sign`]).
    pub fn add(&mut self, person: &Person, body: &Body) -> Result<EntryRef, MakeError> {
        let written = body.sign(&person.key, &mut self.dice)?;
        self.store(written.point(), written.bytes().to_vec())
    }

    /// The same without a look at what stands in it, for an entry that no honest device would make.
    ///
    /// # Errors
    ///
    /// The key gave no signature, or the entry is too long.
    pub fn add_as_it_is(&mut self, person: &Person, body: &Body) -> Result<EntryRef, MakeError> {
        let written = body.sign_as_it_is(&person.key, &mut self.dice)?;
        self.store(written.point(), written.bytes().to_vec())
    }

    /// Stores these bytes as an entry with this number, and names them by their own hash. So a head can point to them, and only the check
    /// of the entry can find what is wrong.
    ///
    /// # Errors
    ///
    /// Never; it has the same form as [`Log::add`].
    pub fn add_bytes(
        &mut self,
        number: EntryNumber,
        bytes: Vec<u8>,
    ) -> Result<EntryRef, MakeError> {
        let hash = hash_of(&bytes);
        self.store(LogPoint { number, hash }, bytes)
    }

    fn store(&mut self, point: LogPoint, bytes: Vec<u8>) -> Result<EntryRef, MakeError> {
        let name = EntryName::draw(&mut self.dice).map_err(KeyFault::Entropy)?;
        let entry = EntryRef { point, name };
        self.objects.insert(entry, bytes);
        self.newest = Some(entry);
        Ok(entry)
    }

    /// The bytes of an entry.
    #[must_use]
    pub fn bytes(&self, entry: &EntryRef) -> Option<&[u8]> {
        self.objects.get(entry).map(Vec::as_slice)
    }

    /// The storage loses this entry.
    pub fn lose(&mut self, entry: &EntryRef) {
        self.objects.remove(entry);
    }

    /// From now on this entry is the newest one, as when somebody writes on top of it at the same moment as somebody else.
    pub fn go_back_to(&mut self, entry: &EntryRef) {
        self.newest = Some(*entry);
    }

    /// How many entries were asked for.
    #[must_use]
    pub fn opened_so_far(&self) -> u32 {
        self.opened.get()
    }
}

impl Entries for Log {
    fn opened(&self, entry: &EntryRef) -> Read<Vec<u8>> {
        self.opened.set(self.opened.get().saturating_add(1));
        match self.objects.get(entry) {
            Some(bytes) => Read::Known(bytes.clone()),
            None => Read::NotThere,
        }
    }
}

impl Lists for Log {
    fn sealed(&self, object: &str, _len: u64) -> Read<Vec<u8>> {
        match self.lists.get(object) {
            Some(sealed) => Read::Known(sealed.clone()),
            None => Read::NotThere,
        }
    }

    fn open(&self, _object: &str, sealed: &[u8]) -> Read<Vec<u8>> {
        match sealed.strip_prefix(SEAL) {
            Some(opened) => Read::Known(opened.to_vec()),
            None => Read::NotKnown(Why::Unreadable),
        }
    }
}
