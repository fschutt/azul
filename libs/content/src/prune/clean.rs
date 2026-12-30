//! The steps of a cleaning, in the only order that loses no file.
//!
//! [`Cleaning`] does no work itself. It says what to do next ([`Cleaning::step`]), the caller does it and
//! says what came of it ([`Cleaning::give`]). So it needs no network and no clock, and a test can stop it at
//! every step.
//!
//! ```text
//! delete what earlier entries took out
//! publish: without the packs that no file needs,
//!          and those that broken uploads left are out  -> delete them
//! read old packs, store a new one (again and again)
//! publish: with the new packs, without the old ones    -> delete the old ones
//! publish: which packs have left the storage
//! ```

use core::fmt;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

use azlin_keys::{Entropy, Epoch, Span, UnixTime};

use super::{
    live::LiveChunks,
    plan::{old_len, Job, NoCleaning, Plan, Rest, Rules, Why, MOST_PACKS},
};
use crate::{
    dedup::Trusted,
    ids::{ChunkId, PackClass, PackEntry, PackId, PackName, PackSummary},
    index::{
        ChunkIndex, EntryAt, NotAdded, NotRead, PackChange, PackInfo, PackIs, PackState, Safe,
    },
    pack::{
        pack_id, pack_name, rebuild_entries, repack_with, PackError, PackHeader, SealKey,
        SealedPack,
    },
};

/// How long a pack stays, 14 days, in two cases:
///
/// - No entry has ever used it. Perhaps its upload is not finished.
/// - An entry has taken it out, and the place does not judge an order to delete itself. A device that was away
///   for that time still finds what its files name.
pub const GRACE: Span = Span::days(14);

/// The most packs that one order to delete names.
const MOST_IN_ORDER: usize = 1_000;

/// After so many new packs an entry is published. When the cleaning is interrupted, no more than these have
/// to be written again.
const NEW_PER_ENTRY: usize = 16;

/// Who looks at an order to delete before it is done.
#[derive(Clone, Copy)]
pub enum Judge<'a> {
    /// An Azlin storage. It refuses to delete what a head, a link or a conversation needs, and can bring back
    /// what was deleted for at least 14 days. So the order goes out at once, and a full account gets room.
    Storage,
    /// A bucket at another provider, or a folder. What is deleted there is gone. So a pack stays for [`GRACE`]
    /// after the entry that took it out. This says when the entries were stored.
    Nobody(&'a dyn Stamps),
}

/// The place where the packs lie, as far as the device knows it.
pub struct Place<'a> {
    /// Who looks at an order to delete.
    pub judge: Judge<'a>,
    /// The time now, by the clock of the place.
    pub now: UnixTime,
    /// Packs that something else than the files needs: a link to a file, a conversation. They are not deleted.
    ///
    /// An Azlin storage knows this better, and refuses. Other places do not.
    pub held: BTreeSet<PackId>,
    /// The places of chunks that this device knows from its own experience.
    pub trusted: &'a Trusted,
    /// The packs that lie there. A part of them is enough, or none: they are only asked for what broken uploads
    /// have left.
    pub listed: Vec<Listed>,
}

/// A pack in the list of the storage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Listed {
    /// The hash of its bytes.
    pub name: PackName,
    /// Since when it is there, by the clock of the place.
    pub since: UnixTime,
}

/// When the entries of the log were stored, by the clock of the place where they lie. The clock of the device
/// that wrote an entry can be wrong by years.
pub trait Stamps {
    /// The time of one entry.
    ///
    /// # Errors
    ///
    /// It is not known. The packs that this entry took out then stay.
    fn stored(&self, entry: EntryAt) -> Result<UnixTime, NotRead>;
}

impl Place<'_> {
    fn is_long_ago(&self, time: UnixTime) -> bool {
        self.now.elapsed_since(time).is_some_and(|age| age >= GRACE)
    }
}

/// The entries that took packs out long enough ago.
enum Ripe {
    All,
    These(BTreeSet<EntryAt>),
}

impl Ripe {
    fn new(index: &ChunkIndex, place: &Place<'_>) -> Ripe {
        let stamps = match place.judge {
            Judge::Storage => return Ripe::All,
            Judge::Nobody(stamps) => stamps,
        };
        let taken_out = index.packs().filter_map(|(_, state)| match state {
            PackState::Live => None,
            PackState::Retired { at } => Some(at),
        });
        let left = place
            .listed
            .iter()
            .filter_map(|pack| match index.pack(&pack_id(&pack.name)) {
                PackIs::Gone { at } => Some(at),
                PackIs::Live(_) | PackIs::Retired { .. } | PackIs::NotListed => None,
            });
        let ats: BTreeSet<EntryAt> = taken_out.chain(left).collect();
        let long_ago = |at: &EntryAt| match stamps.stored(*at) {
            Ok(stored) => place.is_long_ago(stored),
            Err(NotRead::NotThere | NotRead::NotKnown) => false,
        };
        Ripe::These(ats.into_iter().filter(long_ago).collect())
    }

    fn has(&self, at: EntryAt) -> bool {
        match self {
            Ripe::All => true,
            Ripe::These(ats) => ats.contains(&at),
        }
    }
}

/// The keys with which the lists in the packs of the space are sealed.
#[derive(Debug)]
pub struct SealKeys {
    newest: SealKey,
    older: BTreeMap<Epoch, SealKey>,
}

impl SealKeys {
    /// `newest` seals the new packs. `older` open the packs from before the key of the space was changed.
    #[must_use]
    pub fn new(newest: SealKey, older: impl IntoIterator<Item = SealKey>) -> SealKeys {
        SealKeys {
            newest,
            older: older.into_iter().map(|key| (key.epoch, key)).collect(),
        }
    }

    fn of(&self, epoch: Epoch) -> Option<&SealKey> {
        if self.newest.epoch == epoch {
            Some(&self.newest)
        } else {
            self.older.get(&epoch)
        }
    }
}

/// What the caller has to do next.
#[derive(Debug)]
pub enum Step<'a> {
    /// Write the objects of `index` ([`ChunkIndex::save`]) and put the entry `at` on top of the head. The
    /// files stay as they are. `change` goes into the open part of the head.
    ///
    /// The storage must take it only if the head still has the number before `at`.
    Publish {
        /// The number of the entry.
        at: EntryAt,
        /// The index that belongs to it.
        index: &'a ChunkIndex,
        /// Which packs the files need from now on, and which no more.
        change: &'a PackChange,
    },
    /// Read a whole pack.
    ///
    /// Only so its hash can be checked. If a few pieces were read alone and one was damaged on the way, it
    /// would be copied, and the good one deleted.
    Read(&'a PackInfo),
    /// Store a new pack, and wait until enough servers have it.
    Store(&'a SealedPack),
    /// Delete these packs, at most 1,000. The answers come in the same order.
    Delete(&'a [PackName]),
    /// The cleaning is over.
    Done(&'a Report),
}

/// What came of a step.
pub enum Answer<'a> {
    /// Of [`Step::Publish`].
    Publish(Published),
    /// Of [`Step::Read`].
    Read(Result<Vec<u8>, NotRead>),
    /// Of [`Step::Store`].
    Store(StoreAnswer<'a>),
    /// Of [`Step::Delete`].
    Delete(Deleted),
}

/// Whether the entry is the head now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Published {
    /// The storage has said so.
    Yes,
    /// Somebody else was faster, or no answer came. In the second case it can have arrived all the same. The
    /// next cleaning finds out by itself, because it begins at the newest head.
    No,
}

/// What came of a new pack.
#[derive(Clone, Copy)]
pub enum StoreAnswer<'a> {
    /// It is safe, and this says so.
    Safe(&'a dyn Safe),
    /// The account is full.
    NoRoom,
    /// Too few servers have it, or no answer came.
    NotStored,
}

/// What came of an order to delete.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Deleted {
    /// One answer for each pack, in the order of the names.
    Each(Vec<Became>),
    /// No answer came. The next cleaning asks again.
    NotKnown,
}

/// What became of one pack that was to be deleted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Became {
    /// The storage has deleted it.
    Gone,
    /// The storage did not have it any more. An earlier order has arrived, and its answer was lost.
    NotThere,
    /// The storage keeps it: something else needs it, or the storage could not find out.
    Stays,
}

/// An answer that does not belong to the step. The cleaning stands where it stood.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WrongAnswer;

impl fmt::Display for WrongAnswer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the answer does not belong to this step of the cleaning")
    }
}

impl std::error::Error for WrongAnswer {}

/// What a cleaning has done.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    /// How many entries it has written.
    pub entries: usize,
    /// How many new packs came into use.
    pub written: usize,
    /// The bytes of these packs.
    pub written_bytes: u64,
    /// How many packs it has taken out.
    pub taken_out: usize,
    /// How many packs the storage does not have any more, those from earlier cleanings included.
    pub gone: usize,
    /// The bytes of these packs, without those that broken uploads had left.
    pub gone_bytes: u64,
    /// The packs that the storage has kept.
    pub stay: BTreeSet<PackId>,
    /// The packs that should have been put together with others and could not be used. They stay as they are.
    pub not_used: Vec<(PackId, WhyNotUsed)>,
    /// Why it is over.
    pub ended: Ended,
}

/// Why a pack was not copied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WhyNotUsed {
    /// It was not read.
    NotRead(NotRead),
    /// The storage has sent other bytes than the ones that were stored.
    OtherBytes,
    /// The device does not have the key of this epoch.
    NoKey(Epoch),
    /// Its bytes are the right ones, and its list of chunks cannot be opened.
    Damaged(PackError),
    /// Its own list says something else than the index. The index has to be made again
    /// ([`rebuild`](crate::index::rebuild)).
    OtherLines,
}

/// Why a cleaning is over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    /// All is done.
    Clean,
    /// Another cleaning can write this many new packs.
    More {
        /// How many.
        later: usize,
    },
    /// The entry was not published. The next cleaning begins at the newest head.
    NotPublished,
    /// The account is full. What was done until then counts.
    NoRoom,
    /// A new pack could not be stored. What was done until then counts.
    NotStored,
    /// A new pack could not be made.
    NotSealed(PackError),
    /// The index did not take a new pack.
    NotAdded(NotAdded),
    /// The next entry would have left a file without this chunk, so it was not written. This is a fault in
    /// this program.
    WouldLose(ChunkId),
}

/// A cleaning that is under way.
pub struct Cleaning {
    /// As it is after the entry `head`. During [`Now::Publish`] it is the one of the next entry already, and
    /// if that is refused, the cleaning is over.
    index: ChunkIndex,
    head: EntryAt,
    live: LiveChunks,
    rules: Rules,
    keys: SealKeys,
    ripe: Ripe,
    held: BTreeSet<PackId>,
    /// Packs that no file needs and that no entry has taken out yet.
    emptied: BTreeSet<PackId>,
    /// Packs in the storage that no entry has ever used.
    left: VecDeque<PackName>,
    /// Those of them that the next entry takes out.
    left_out: Vec<PackName>,
    jobs: VecDeque<Job>,
    /// New packs that are safe, for the next entry.
    add: Vec<PackSummary>,
    /// The old packs that they replace.
    retire: BTreeSet<PackId>,
    /// Packs that the published index has taken out, to be deleted.
    to_delete: VecDeque<PackName>,
    /// Packs that were deleted, for the next entry.
    gone: BTreeSet<PackId>,
    /// Packs that were in an order of this cleaning.
    asked: BTreeSet<PackId>,
    report: Report,
    now: Now,
}

enum Now {
    Publish { at: EntryAt, change: PackChange },
    Read(Reading),
    Store(Storing),
    Delete(Vec<PackName>),
    Done,
}

/// Old packs are read one after the other. Of each only the chunks stay in memory that are needed.
struct Reading {
    class: PackClass,
    why: Why,
    now: Rest,
    then: VecDeque<Rest>,
    read: Vec<Rest>,
    chunks: Vec<(PackEntry, Vec<u8>)>,
}

/// What came of them is stored.
struct Storing {
    why: Why,
    old: Vec<Rest>,
    now: SealedPack,
    then: VecDeque<SealedPack>,
    safe: Vec<PackSummary>,
}

impl Cleaning {
    /// Begins a cleaning. `live` is what the files need after the newest entry, and `index` belongs to the
    /// same entry.
    ///
    /// # Errors
    ///
    /// [`NoCleaning`]. Then no pack goes.
    pub fn start(
        index: ChunkIndex,
        live: LiveChunks,
        rules: Rules,
        keys: SealKeys,
        place: Place<'_>,
    ) -> Result<Cleaning, NoCleaning> {
        let Plan {
            emptied,
            jobs,
            later,
        } = Plan::new(&index, &live, &place.held, place.trusted, &rules)?;
        let ripe = Ripe::new(&index, &place);
        // Sets, because a list can name a pack twice.
        let (mut left, mut to_delete) = (BTreeSet::new(), BTreeSet::new());
        for pack in &place.listed {
            let id = pack_id(&pack.name);
            match index.pack(&id) {
                PackIs::Live(_) | PackIs::Retired { .. } => {}
                PackIs::Gone { at } => {
                    if ripe.has(at) && !place.held.contains(&id) {
                        to_delete.insert(pack.name);
                    }
                }
                PackIs::NotListed => {
                    if place.is_long_ago(pack.since) && !place.held.contains(&id) {
                        left.insert(pack.name);
                    }
                }
            }
        }
        let ended = match later {
            0 => Ended::Clean,
            later => Ended::More { later },
        };
        let mut cleaning = Cleaning {
            ripe,
            held: place.held,
            left: left.into_iter().collect(),
            left_out: Vec::new(),
            head: live.head(),
            index,
            live,
            rules,
            keys,
            emptied,
            jobs: jobs.into(),
            add: Vec::new(),
            retire: BTreeSet::new(),
            to_delete: to_delete.into_iter().collect(),
            gone: BTreeSet::new(),
            asked: BTreeSet::new(),
            report: Report {
                entries: 0,
                written: 0,
                written_bytes: 0,
                taken_out: 0,
                gone: 0,
                gone_bytes: 0,
                stay: BTreeSet::new(),
                not_used: Vec::new(),
                ended,
            },
            now: Now::Done,
        };
        cleaning.look_what_may_be_deleted();
        cleaning.now = cleaning.next();
        Ok(cleaning)
    }

    /// What to do next. It stays the same until [`Cleaning::give`].
    #[must_use]
    pub fn step(&self) -> Step<'_> {
        match &self.now {
            Now::Publish { at, change } => Step::Publish {
                at: *at,
                index: &self.index,
                change,
            },
            Now::Read(reading) => Step::Read(&reading.now.pack),
            Now::Store(storing) => Step::Store(&storing.now),
            Now::Delete(names) => Step::Delete(names),
            Now::Done => Step::Done(&self.report),
        }
    }

    /// Says what came of the step. `ent` is for the new packs.
    ///
    /// # Errors
    ///
    /// The answer belongs to another step, or to another pack.
    pub fn give(&mut self, answer: Answer<'_>, ent: &mut dyn Entropy) -> Result<(), WrongAnswer> {
        let now = core::mem::replace(&mut self.now, Now::Done);
        let next = match (now, answer) {
            (Now::Publish { at, change }, Answer::Publish(Published::Yes)) => {
                self.published(at, &change);
                self.next()
            }
            (Now::Publish { .. }, Answer::Publish(Published::No)) => self.end(Ended::NotPublished),
            (Now::Read(reading), Answer::Read(read)) => self.read(reading, read, ent),
            (Now::Store(storing), Answer::Store(stored)) => match stored {
                StoreAnswer::Safe(proof)
                    if proof.space() != self.index.space() || proof.pack() != storing.now.id() =>
                {
                    self.now = Now::Store(storing);
                    return Err(WrongAnswer);
                }
                StoreAnswer::Safe(_) => self.is_safe(storing),
                StoreAnswer::NoRoom => self.write_no_more(Ended::NoRoom),
                StoreAnswer::NotStored => self.write_no_more(Ended::NotStored),
            },
            (Now::Delete(names), Answer::Delete(deleted)) => {
                if let Deleted::Each(became) = &deleted {
                    if became.len() != names.len() {
                        self.now = Now::Delete(names);
                        return Err(WrongAnswer);
                    }
                }
                self.deleted(&names, deleted);
                self.next()
            }
            (
                now @ (Now::Publish { .. }
                | Now::Read(_)
                | Now::Store(_)
                | Now::Delete(_)
                | Now::Done),
                Answer::Publish(_) | Answer::Read(_) | Answer::Store(_) | Answer::Delete(_),
            ) => {
                self.now = now;
                return Err(WrongAnswer);
            }
        };
        self.now = next;
        Ok(())
    }

    /// The next step. The order stands here and in no other place.
    fn next(&mut self) -> Now {
        if !self.to_delete.is_empty() {
            let most = self.to_delete.len().min(MOST_IN_ORDER);
            let names: Vec<PackName> = self.to_delete.drain(..most).collect();
            self.asked.extend(names.iter().map(pack_id));
            return Now::Delete(names);
        }
        if !self.emptied.is_empty() || !self.left.is_empty() {
            let left = self.left.len().min(MOST_PACKS);
            self.left_out = self.left.drain(..left).collect();
            self.gone.extend(self.left_out.iter().map(pack_id));
            let these: BTreeSet<PackId> = self.emptied.iter().take(MOST_PACKS).copied().collect();
            self.emptied.retain(|pack| !these.contains(pack));
            return self.publish(&[], &these);
        }
        let has_room = |job: &Job| {
            self.add.len() < NEW_PER_ENTRY
                && self.retire.len().saturating_add(job.from.len()) <= MOST_PACKS
        };
        if self.add.is_empty() || self.jobs.front().is_some_and(has_room) {
            while let Some(job) = self.jobs.pop_front() {
                let mut from: VecDeque<Rest> = job.from.into();
                if let Some(first) = from.pop_front() {
                    return Now::Read(Reading {
                        class: job.class,
                        why: job.why,
                        now: first,
                        then: from,
                        read: Vec::new(),
                        chunks: Vec::new(),
                    });
                }
            }
        }
        if !self.add.is_empty() {
            let add = core::mem::take(&mut self.add);
            let retire = core::mem::take(&mut self.retire);
            return self.publish(&add, &retire);
        }
        if !self.gone.is_empty() {
            return self.publish(&[], &BTreeSet::new());
        }
        Now::Done
    }

    fn end(&mut self, why: Ended) -> Now {
        self.report.ended = why;
        Now::Done
    }

    /// Writes no new packs any more. What is safe already is published, and the old packs of it go.
    fn write_no_more(&mut self, why: Ended) -> Now {
        self.jobs.clear();
        self.report.ended = why;
        self.next()
    }

    fn publish(&mut self, add: &[PackSummary], retire: &BTreeSet<PackId>) -> Now {
        let Some(at) = self.head.next() else {
            return self.end(Ended::NotPublished);
        };
        let before = self.index.without_place(&self.live);
        let gone = core::mem::take(&mut self.gone);
        let change = match self.index.write_entry(at, add, retire, &gone) {
            Ok(change) => change,
            Err(why) => return self.end(Ended::NotAdded(why)),
        };
        // The plan never takes out the last place of a chunk. This is the last moment to see a mistake in it.
        let after = self.index.without_place(&self.live);
        if let Some(chunk) = after.difference(&before).next() {
            return self.end(Ended::WouldLose(*chunk));
        }
        Now::Publish { at, change }
    }

    fn published(&mut self, at: EntryAt, change: &PackChange) {
        self.head = at;
        self.report.entries = self.report.entries.saturating_add(1);
        self.report.written = self.report.written.saturating_add(change.needs.len());
        self.report.taken_out = self.report.taken_out.saturating_add(change.freed.len());
        if self.ripe.has(at) {
            self.to_delete.extend(self.left_out.iter());
        }
        self.left_out.clear();
        self.look_what_may_be_deleted();
    }

    /// The packs that the published index has taken out may go, with three exceptions:
    ///
    /// - a file still needs a chunk that no pack in use has. First it is copied;
    /// - something else holds the pack;
    /// - the place does not judge itself, and the pack was taken out less than [`GRACE`] ago.
    fn look_what_may_be_deleted(&mut self) {
        let needed: BTreeSet<PackId> = self
            .index
            .without_place(&self.live)
            .iter()
            .flat_map(|chunk| self.index.copies(chunk))
            .map(|(place, _)| place.pack)
            .collect();
        let may_go = self
            .index
            .packs()
            .filter(|(info, state)| {
                let id = info.id();
                let taken_out = match state {
                    PackState::Live => false,
                    PackState::Retired { at } => self.ripe.has(*at),
                };
                taken_out
                    && !needed.contains(&id)
                    && !self.held.contains(&id)
                    && !self.asked.contains(&id)
            })
            .map(|(info, _)| info.name);
        self.to_delete.extend(may_go);
    }

    fn deleted(&mut self, names: &[PackName], deleted: Deleted) {
        let became = match deleted {
            Deleted::Each(became) => became,
            Deleted::NotKnown => vec![Became::Stays; names.len()],
        };
        for (name, became) in names.iter().zip(became) {
            let id = pack_id(name);
            match became {
                Became::Gone | Became::NotThere => {
                    self.report.gone = self.report.gone.saturating_add(1);
                    match self.index.pack(&id) {
                        PackIs::Live(info) | PackIs::Retired { info, .. } => {
                            let len = u64::from(info.len.get());
                            self.report.gone_bytes = self.report.gone_bytes.saturating_add(len);
                            self.gone.insert(id);
                        }
                        // The index knows already that it is out.
                        PackIs::Gone { .. } | PackIs::NotListed => {}
                    }
                }
                Became::Stays => {
                    self.report.stay.insert(id);
                }
            }
        }
    }

    fn read(
        &mut self,
        mut reading: Reading,
        read: Result<Vec<u8>, NotRead>,
        ent: &mut dyn Entropy,
    ) -> Now {
        let chunks = read
            .map_err(WhyNotUsed::NotRead)
            .and_then(|bytes| self.chunks_of(&reading.now, &bytes));
        let following = reading.then.pop_front();
        let this = match following {
            Some(following) => core::mem::replace(&mut reading.now, following),
            None => return self.seal(reading, chunks, ent),
        };
        self.keep_read(&mut reading.read, &mut reading.chunks, this, chunks);
        Now::Read(reading)
    }

    /// Takes the chunks of a pack that was read, or notes why it cannot be used.
    fn keep_read(
        &mut self,
        read: &mut Vec<Rest>,
        chunks: &mut Vec<(PackEntry, Vec<u8>)>,
        this: Rest,
        found: Result<Vec<(PackEntry, Vec<u8>)>, WhyNotUsed>,
    ) {
        match found {
            Ok(found) => {
                chunks.extend(found);
                read.push(this);
            }
            Err(why) => self.report.not_used.push((this.pack.id(), why)),
        }
    }

    /// The chunks that are needed, from the bytes of their pack. The pack has to be the one that was stored,
    /// and its own list has to say the same as the index.
    fn chunks_of(
        &self,
        rest: &Rest,
        bytes: &[u8],
    ) -> Result<Vec<(PackEntry, Vec<u8>)>, WhyNotUsed> {
        if bytes.len() != rest.pack.len.as_usize() || pack_name(bytes) != rest.pack.name {
            return Err(WhyNotUsed::OtherBytes);
        }
        let header = PackHeader::parse(bytes, rest.pack.len).map_err(WhyNotUsed::Damaged)?;
        let key = self
            .keys
            .of(header.key_epoch)
            .ok_or(WhyNotUsed::NoKey(header.key_epoch))?;
        let own: BTreeMap<ChunkId, PackEntry> = rebuild_entries(bytes, &self.index.space(), key)
            .map_err(WhyNotUsed::Damaged)?
            .into_iter()
            .map(|line| (line.id, line))
            .collect();
        rest.lines
            .iter()
            .map(|line| {
                let from = line.offset.as_usize();
                let to = from.saturating_add(line.length.as_usize());
                match (own.get(&line.id), bytes.get(from..to)) {
                    (Some(same), Some(chunk)) if same == line => Ok((*line, chunk.to_vec())),
                    (Some(_) | None, Some(_) | None) => Err(WhyNotUsed::OtherLines),
                }
            })
            .collect()
    }

    /// All old packs of the job were read. Their chunks go into a new pack.
    fn seal(
        &mut self,
        reading: Reading,
        last: Result<Vec<(PackEntry, Vec<u8>)>, WhyNotUsed>,
        ent: &mut dyn Entropy,
    ) -> Now {
        let Reading {
            class,
            why,
            now,
            then: _,
            mut read,
            mut chunks,
        } = reading;
        self.keep_read(&mut read, &mut chunks, now, last);
        let chunks: Vec<(PackEntry, &[u8])> = chunks
            .iter()
            .map(|(line, bytes)| (*line, bytes.as_slice()))
            .collect();
        let sealed = repack_with(
            &chunks,
            self.index.space(),
            class,
            self.keys.newest.duplicate(),
            self.rules.geometry,
            self.rules.padding,
            ent,
        );
        let mut new: VecDeque<SealedPack> = match sealed {
            Ok(new) => new.into(),
            Err(why) => return self.write_no_more(Ended::NotSealed(why)),
        };
        let new_len: u64 = new.iter().map(|pack| u64::from(pack.len().get())).sum();
        // Some of the old packs may have dropped out, and then the rest may not be worth it.
        let worth_it = match why {
            Why::Needed => true,
            Why::Room => new_len < old_len(&read),
        };
        match new.pop_front() {
            Some(first) if worth_it => Now::Store(Storing {
                why,
                old: read,
                now: first,
                then: new,
                safe: Vec::new(),
            }),
            Some(_) | None => self.next(),
        }
    }

    fn is_safe(&mut self, mut storing: Storing) -> Now {
        storing.safe.push(storing.now.summary());
        if let Some(following) = storing.then.pop_front() {
            storing.now = following;
            return Now::Store(storing);
        }
        for pack in &storing.safe {
            let len = u64::from(pack.len.get());
            self.report.written_bytes = self.report.written_bytes.saturating_add(len);
        }
        self.add.append(&mut storing.safe);
        match storing.why {
            Why::Room => {
                let old = storing.old.iter().map(|rest| rest.pack.id());
                self.retire.extend(old);
            }
            // They were taken out before.
            Why::Needed => {}
        }
        self.next()
    }
}
