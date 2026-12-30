//! A space with real packs, a storage that does what it is told, and devices that sleep, wake up and are
//! interrupted. After every single step each file has to be readable.

use std::collections::{BTreeMap, BTreeSet};

use azlin_keys::{Span, UnixTime};

use super::*;
use crate::{
    codec::StoredOnly,
    dedup::{Checked, Have, OnTop, ReadPack, Trusted, Work},
    ids::{ChunkId, PackId, PackName, PackSummary, SealedChunk},
    index::{
        samples_test::{seal_key, space, Proof, Sealer, Stored, SMALL},
        ChunkIndex, ChunkLoc, EntryAt, FalsePlace, NotRead, PackIs, PackState,
    },
    pack::{pack_id, Padding, SealedPack},
    units::{PackLen, Percent},
};

/// What the storage takes beyond the plan for entries and for the objects of the index.
const BEYOND: u64 = 256 * 1024;

/// What stands in one entry.
#[derive(Clone)]
struct State {
    at: EntryAt,
    stored: UnixTime,
    index: ChunkIndex,
    files: BTreeMap<String, Vec<ChunkId>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// It judges an order to delete.
    Azlin,
    /// It deletes whatever it is told to.
    Bucket,
}

struct World {
    kind: Kind,
    now: UnixTime,
    log: Vec<State>,
    packs: BTreeMap<PackId, (PackName, Vec<u8>, UnixTime)>,
    /// The objects of the newest index.
    objects: Stored,
    /// How many bytes of packs the account may have.
    room: usize,
    /// How many of them another device has written.
    of_others: usize,
    sealer: Sealer,
    /// What the devices of the space know that save and clean up. Whoever stands for a stranger has his own.
    trusted: Trusted,
    /// The sealed bytes of every chunk that was ever stored.
    right: BTreeMap<ChunkId, SealedChunk>,
}

/// A person who saves a file. Between the steps the device can sleep.
struct Saves {
    name: String,
    content: Vec<Vec<u8>>,
    work: Work,
}

/// 3,000 bytes that differ for each number.
fn piece(number: u32) -> Vec<u8> {
    let text = format!("piece {number} ");
    text.bytes().cycle().take(3_000).collect()
}

impl Stamps for World {
    fn stored(&self, entry: EntryAt) -> Result<UnixTime, NotRead> {
        self.log
            .iter()
            .find(|state| state.at == entry)
            .map(|state| state.stored)
            .ok_or(NotRead::NotThere)
    }
}

impl World {
    fn new(kind: Kind) -> World {
        let now = UnixTime::from_secs(1_800_000_000);
        World {
            kind,
            now,
            log: vec![State {
                at: EntryAt::FIRST,
                stored: now,
                index: ChunkIndex::of_a_new_space(space(7)),
                files: BTreeMap::new(),
            }],
            packs: BTreeMap::new(),
            objects: Stored::default(),
            room: usize::MAX,
            of_others: 0,
            sealer: Sealer::new(space(7)),
            trusted: Trusted::new(space(7)),
            right: BTreeMap::new(),
        }
    }

    fn newest(&self) -> &State {
        self.log.last().unwrap()
    }

    fn days_pass(&mut self, days: u32) {
        self.now = self.now.checked_add(Span::days(days)).unwrap();
    }

    fn used(&self) -> usize {
        let packs = self.packs.values().map(|(_, bytes, _)| bytes.len());
        packs.sum::<usize>() + self.of_others
    }

    fn takes(&self) -> Takes {
        Takes::Plan {
            used: self.used() as u64,
            most: self.room as u64,
            beyond: BEYOND,
        }
    }

    /// An entry on top of `before`, if that is the newest one still. It writes only the objects of the index that have
    /// changed, and with them the storage has all of it.
    fn put_on_top(
        &mut self,
        before: EntryAt,
        index: ChunkIndex,
        files: BTreeMap<String, Vec<ChunkId>>,
    ) -> Published {
        if self.newest().at != before {
            return Published::No;
        }
        for (info, state) in index.packs() {
            // An Azlin storage refuses a head whose packs it does not have.
            if state == PackState::Live && self.kind == Kind::Azlin {
                assert!(self.packs.contains_key(&info.id()));
            }
        }
        let entry = index.for_entry().unwrap();
        self.objects.take(entry.objects());
        let index = entry.is_head();
        let read = ChunkIndex::open(space(7), &self.objects);
        assert_eq!(read.as_ref(), Ok(&index));
        self.log.push(State {
            at: before.next().unwrap(),
            stored: self.now,
            index,
            files,
        });
        Published::Yes
    }

    fn store(&mut self, pack: &SealedPack) -> Result<Proof, ()> {
        if self.used() + pack.bytes().len() > self.room {
            return Err(());
        }
        let row = (pack.name(), pack.bytes().to_vec(), self.now);
        self.packs.insert(pack.id(), row);
        Ok(Proof {
            space: space(7),
            pack: pack.id(),
        })
    }

    fn delete(&mut self, name: &PackName) -> Became {
        let id = pack_id(name);
        let Some((_, _, since)) = self.packs.get(&id) else {
            return Became::NotThere;
        };
        let mut names_it = self.log.iter().map(|state| state.index.pack(&id));
        let ever_used = names_it.any(|is| matches!(is, PackIs::Live(_)));
        let used_now = matches!(self.newest().index.pack(&id), PackIs::Live(_));
        let old = self.now.elapsed_since(*since).unwrap() >= GRACE;
        if self.kind == Kind::Azlin && (used_now || !(ever_used || old)) {
            return Became::Stays;
        }
        self.packs.remove(&id);
        Became::Gone
    }

    fn begins_to_save(&self, name: &str, numbers: &[u32]) -> Saves {
        Saves {
            name: name.to_owned(),
            content: numbers.iter().map(|number| piece(*number)).collect(),
            work: Work::new(&self.newest().index),
        }
    }

    /// Stores what the space does not have yet, by the index that the device knows.
    fn stores(&mut self, saves: &mut Saves, known: &ChunkIndex) {
        let mut new = Vec::new();
        for content in &saves.content.clone() {
            let id = self.sealer.id(content);
            match saves.work.look_up(known, &self.trusted, &id).unwrap() {
                Have::MineStored(_) | Have::OpenedOnce(_) => {}
                Have::OnlyNamedByOthers(place) => match self.checks(saves, known, content, place) {
                    Checked::Right => {}
                    Checked::False | Checked::CannotTell(_) => new.push(content.clone()),
                },
                Have::New => new.push(content.clone()),
            }
        }
        self.stores_these(saves, &new);
    }

    /// Reads a pack that others have stored, and looks what is there.
    fn checks(
        &mut self,
        saves: &mut Saves,
        known: &ChunkIndex,
        content: &[u8],
        place: ChunkLoc,
    ) -> Checked {
        let bytes = &self.packs[&place.pack].1;
        let (key, read) = (&self.sealer.key, ReadPack { place, bytes });
        let work = &mut saves.work;
        work.check(known, &mut self.trusted, key, content, read, &StoredOnly)
            .unwrap()
    }

    fn stores_these(&mut self, saves: &mut Saves, contents: &[Vec<u8>]) {
        for some in contents.chunks(4) {
            for content in some {
                let (id, sealed) = self.sealer.seal(content);
                self.right.insert(id, sealed);
            }
            let pack = self.sealer.pack(2, some);
            let proof = self.store(&pack).expect("room for the pack");
            let work = &mut saves.work;
            work.stored(&mut self.trusted, pack.summary(), &proof)
                .unwrap();
        }
    }

    /// Puts the file into an entry, and stores again what went away meanwhile. Returns the places that were false.
    fn publishes(&mut self, mut saves: Saves) -> Vec<FalsePlace> {
        loop {
            let State {
                at, index, files, ..
            } = self.newest().clone();
            let on_top = saves
                .work
                .on_top_of(&index, &self.trusted, at.next().unwrap());
            match on_top.unwrap() {
                OnTop::Ready { index, falsely, .. } => {
                    let mut files = files;
                    let chunks = saves.content.iter().map(|content| self.sealer.id(content));
                    files.insert(saves.name.clone(), chunks.collect());
                    assert_eq!(self.put_on_top(at, *index, files), Published::Yes);
                    self.every_file_is_readable();
                    return falsely;
                }
                // Looks each chunk up once more, reads what others have named, and stores what is gone.
                OnTop::NotYet { .. } => self.stores(&mut saves, &index),
            }
        }
    }

    fn save(&mut self, name: &str, numbers: &[u32]) -> Vec<FalsePlace> {
        let mut saves = self.begins_to_save(name, numbers);
        let known = self.newest().index.clone();
        self.stores(&mut saves, &known);
        self.publishes(saves)
    }

    fn remove(&mut self, name: &str) {
        let State {
            at,
            index,
            mut files,
            ..
        } = self.newest().clone();
        files.remove(name).expect("the file is there");
        assert_eq!(self.put_on_top(at, index, files), Published::Yes);
    }

    fn every_file_is_readable(&self) {
        let State { index, files, .. } = self.newest();
        for (name, chunks) in files {
            for id in chunks {
                let mut places: Vec<ChunkLoc> = index.places(id).collect();
                if places.is_empty() {
                    // Only after a merge.
                    places.extend(index.copies(id).map(|(place, _)| place));
                }
                assert!(!places.is_empty(), "{name}: {id} has no place");
                let is_right = |place: &ChunkLoc| {
                    let (_, bytes, _) = self
                        .packs
                        .get(&place.pack)
                        .unwrap_or_else(|| panic!("{name}: {} is gone", place.pack));
                    let from = place.offset.as_usize();
                    let sealed = &bytes[from..from + place.stored_len.as_usize()];
                    sealed == self.right[id].as_bytes()
                };
                assert!(places.iter().any(is_right), "{name}: other bytes");
            }
        }
    }

    fn live(&self) -> LiveChunks {
        let State { at, files, .. } = self.newest();
        if files.is_empty() {
            LiveChunks::of_no_files(space(7), *at)
        } else {
            LiveChunks::made_of(space(7), *at, files.values().flatten().copied())
        }
    }

    fn cleaning(&self) -> Result<Cleaning, NoCleaning> {
        self.cleaning_by(&self.trusted)
    }

    fn cleaning_by(&self, trusted: &Trusted) -> Result<Cleaning, NoCleaning> {
        let judge = match self.kind {
            Kind::Azlin => Judge::Storage,
            Kind::Bucket => Judge::Nobody(self),
        };
        let listed = self.packs.values().map(|(name, bytes, since)| Listed {
            name: *name,
            since: *since,
            len: PackLen::from_len(bytes.len()).unwrap(),
        });
        let place = Place {
            judge,
            now: self.now,
            held: BTreeSet::new(),
            trusted,
            listed: listed.collect(),
            takes: self.takes(),
        };
        let rules = Rules {
            geometry: SMALL,
            ..Rules::default()
        };
        let keys = SealKeys::new(seal_key(3), [seal_key(2)]);
        let index = self.newest().index.clone();
        Cleaning::start(index, self.live(), rules, keys, place)
    }

    /// Does what the cleaning says. Whether it goes on.
    fn does(&mut self, cleaning: &mut Cleaning) -> bool {
        let proof;
        let answer = match cleaning.step() {
            Step::Publish {
                at,
                index,
                objects,
                change,
            } => {
                assert_eq!(index.objects().as_ref(), Ok(objects));
                let State {
                    at: newest,
                    index: before,
                    files,
                    ..
                } = self.newest().clone();
                if newest.next() == Some(at) {
                    assert_eq!(index.change_from(&before).as_ref(), Ok(change));
                }
                let takes = self.takes().room(Write::CleaningEntry, objects.room());
                match EntryAt::new(at.get() - 1) {
                    Some(_) if takes == Room::Full => Answer::Publish(Published::NoRoom),
                    Some(before) => Answer::Publish(self.put_on_top(before, index.clone(), files)),
                    None => panic!("a cleaning wrote the first entry"),
                }
            }
            Step::Read(info) => Answer::Read(match self.packs.get(&info.id()) {
                Some((_, bytes, _)) => Ok(bytes.clone()),
                None => Err(NotRead::NotThere),
            }),
            Step::Store(pack) => Answer::Store(match self.store(pack) {
                Ok(safe) => {
                    proof = safe;
                    StoreAnswer::Safe(&proof)
                }
                Err(()) => StoreAnswer::NoRoom,
            }),
            Step::Delete(names) => {
                let names = names.to_vec();
                Answer::Delete(Deleted::Each(
                    names.iter().map(|name| self.delete(name)).collect(),
                ))
            }
            Step::Done(_) => return false,
        };
        cleaning.give(answer, &mut self.sealer.ent).unwrap();
        self.every_file_is_readable();
        true
    }

    fn does_all(&mut self, cleaning: &mut Cleaning) -> Report {
        while self.does(cleaning) {}
        match cleaning.step() {
            Step::Done(report) => report.clone(),
            other => panic!("not over: {other:?}"),
        }
    }

    fn cleans(&mut self) -> Report {
        let mut cleaning = self.cleaning().unwrap();
        self.does_all(&mut cleaning)
    }

    /// Cleans until all time limits are over and no cleaning finds work any more. Then the storage has the
    /// packs in use and no others.
    fn cleans_for_months(&mut self) {
        for _ in 0..4 {
            self.days_pass(15);
            assert_eq!(self.cleans().ended, Ended::Clean);
        }
        let index = &self.newest().index;
        let in_use: BTreeSet<PackId> = index.packs().map(|(info, _)| info.id()).collect();
        let stored: BTreeSet<PackId> = self.packs.keys().copied().collect();
        assert_eq!(stored, in_use);
        assert!(index.packs().all(|(_, state)| state == PackState::Live));
    }

    /// Four packs. No file needs that of the film. Of the letter and the diary one piece each is left, because
    /// `notes` has it too. The album is there as it was.
    fn with_something_to_clean(kind: Kind) -> World {
        let mut world = World::new(kind);
        world.save("film", &[1, 2, 3, 4]);
        world.save("letter", &[5, 6, 7, 8]);
        world.save("diary", &[9, 10, 11, 12]);
        world.save("album", &[13, 14, 15, 16]);
        world.save("notes", &[5, 9]);
        world.remove("film");
        world.remove("letter");
        world.remove("diary");
        world
    }
}

const KINDS: [Kind; 2] = [Kind::Azlin, Kind::Bucket];

/// How many steps a cleaning of this world has.
fn steps(world: impl Fn() -> World) -> usize {
    let mut world = world();
    let mut cleaning = world.cleaning().unwrap();
    let mut steps = 0;
    while world.does(&mut cleaning) {
        steps += 1;
    }
    steps
}

#[test]
fn a_cleaning_gives_the_room_back() {
    for kind in KINDS {
        let mut world = World::with_something_to_clean(kind);
        let before = world.used();
        let report = world.cleans();
        assert_eq!(report.ended, Ended::Clean, "{kind:?}");
        // The pack of the film, and those of the letter and the diary, which became one.
        assert_eq!((report.taken_out, report.written), (3, 1), "{kind:?}");
        assert!(report.not_used.is_empty());
        match kind {
            Kind::Azlin => assert_eq!(report.gone, 3),
            Kind::Bucket => assert_eq!(report.gone, 0),
        }
        world.cleans_for_months();
        assert!(world.used() < before / 2 + 4_096);
        assert_eq!(world.newest().index.packs().count(), 2);
    }
}

/// A laptop is about to clean up and sleeps, at any of its steps. While it sleeps Bob saves files that have
/// pieces of every old file in them. After three weeks the laptop goes on where it was.
#[test]
fn no_pack_goes_that_a_sleeping_device_still_needs() {
    for kind in KINDS {
        let all = steps(|| World::with_something_to_clean(kind));
        assert!(all >= 5, "{kind:?}: {all}");
        for awake in 0..=all {
            for weeks in [0, 3] {
                let mut world = World::with_something_to_clean(kind);
                let mut laptop = world.cleaning().unwrap();
                for _ in 0..awake {
                    world.does(&mut laptop);
                }
                world.save("bob", &[1, 6, 10, 14, 90]);
                world.days_pass(weeks * 7);
                let report = world.does_all(&mut laptop);
                if awake < all {
                    let over = [Ended::NotPublished, Ended::Clean];
                    assert!(over.contains(&report.ended), "{:?}", report.ended);
                }
                world.every_file_is_readable();
                world.cleans_for_months();
                world.every_file_is_readable();
            }
        }
    }
}

/// Bob's laptop finds pieces of the letter in the space, stores the rest of his file, and sleeps before it can
/// tell anybody. Meanwhile the letter is removed, and Anna's computer cleans up every day for three weeks: it
/// deletes the letter, and Bob's own pack too, because no entry has ever named it. Then Bob opens the laptop.
#[test]
fn a_device_that_comes_back_after_weeks_stores_again_what_is_gone() {
    for kind in KINDS {
        for days in [0, 1, 13, 14, 21, 60] {
            let mut world = World::new(kind);
            world.save("letter", &[5, 6, 7, 8]);
            world.save("album", &[13, 14]);
            let known = world.newest().index.clone();
            let mut bob = world.begins_to_save("bob", &[5, 6, 13, 90, 91]);
            world.stores(&mut bob, &known);
            let own = world.packs.len();
            assert_eq!(own, 3, "the pieces 90 and 91 only");
            world.remove("letter");
            for _ in 0..days {
                world.days_pass(1);
                world.cleans();
            }
            if days == 60 {
                assert_eq!(world.packs.len(), 1, "{kind:?}: only the album");
            }
            world.publishes(bob);
            let bob = &world.newest().files["bob"];
            assert_eq!(bob.len(), 5);
            world.cleans_for_months();
        }
    }
}

/// The same, and Bob's laptop had asked for the newest index already. It has only to send its entry, and that
/// is refused, because the cleaning has written one meanwhile.
#[test]
fn an_entry_that_was_ready_for_weeks_is_refused_after_a_cleaning() {
    for kind in KINDS {
        let mut world = World::new(kind);
        world.save("letter", &[5, 6, 7, 8]);
        world.save("album", &[13, 14]);
        world.remove("letter");
        let State {
            at,
            index: known,
            files,
            ..
        } = world.newest().clone();
        let mut bob = world.begins_to_save("bob", &[5, 90]);
        world.stores(&mut bob, &known);
        let on_top = bob
            .work
            .on_top_of(&known, &world.trusted, at.next().unwrap());
        let ready = match on_top.unwrap() {
            OnTop::Ready { index, .. } => *index,
            other @ OnTop::NotYet { .. } => panic!("{other:?}"),
        };
        world.days_pass(21);
        world.cleans();
        assert_eq!(world.put_on_top(at, ready, files), Published::No);
        world.publishes(bob);
        world.cleans_for_months();
    }
}

/// The cleaning is interrupted at every step: before the storage has heard of it, and after it has done it and
/// its answer was lost. Another device goes on, at once or weeks later.
#[test]
fn an_interruption_at_every_step_loses_no_file() {
    for kind in KINDS {
        let all = steps(|| World::with_something_to_clean(kind));
        for until in 0..=all {
            for days in [0, 21] {
                let mut world = World::with_something_to_clean(kind);
                let mut cleaning = world.cleaning().unwrap();
                for _ in 0..until {
                    world.does(&mut cleaning);
                }
                drop(cleaning);
                world.days_pass(days);
                assert_eq!(world.cleans().ended, Ended::Clean);
                world.cleans_for_months();
                assert_eq!(world.newest().index.packs().count(), 2);
            }
        }
    }
}

/// The connection breaks at one step, and the device goes on by itself.
#[test]
fn no_answer_to_a_step_loses_no_file() {
    for kind in KINDS {
        let all = steps(|| World::with_something_to_clean(kind));
        for broken in 0..all {
            let mut world = World::with_something_to_clean(kind);
            let mut cleaning = world.cleaning().unwrap();
            for _ in 0..broken {
                world.does(&mut cleaning);
            }
            let answer = match cleaning.step() {
                Step::Publish { .. } => Answer::Publish(Published::No),
                Step::Read(_) => Answer::Read(Err(NotRead::NotKnown)),
                Step::Store(_) => Answer::Store(StoreAnswer::NotStored),
                Step::Delete(_) => Answer::Delete(Deleted::NotKnown),
                Step::Done(_) => panic!("{broken} of {all}"),
            };
            cleaning.give(answer, &mut world.sealer.ent).unwrap();
            world.does_all(&mut cleaning);
            world.cleans_for_months();
            // When one of two packs was not read, the other one was copied alone.
            assert!(world.newest().index.packs().count() <= 3);
        }
    }
}

/// Two devices begin at the same entry.
#[test]
fn of_two_cleanings_one_begins_again() {
    for kind in KINDS {
        let mut world = World::with_something_to_clean(kind);
        let mut first = world.cleaning().unwrap();
        let mut second = world.cleaning().unwrap();
        let mut ended = Vec::new();
        loop {
            let goes_on = world.does(&mut first);
            if !world.does(&mut second) && !goes_on {
                break;
            }
        }
        for cleaning in [&first, &second] {
            if let Step::Done(report) = cleaning.step() {
                ended.push(report.ended);
            }
        }
        assert_eq!(ended, [Ended::Clean, Ended::NotPublished]);
        world.cleans_for_months();
        assert_eq!(world.newest().index.packs().count(), 2);
    }
}

/// The account has no byte left. The film that nobody needs goes first, and that makes the room to put the
/// others together.
#[test]
fn a_full_account_gets_room_again() {
    let mut world = World::with_something_to_clean(Kind::Azlin);
    world.room = world.used();
    let report = world.cleans();
    assert_eq!((report.ended, report.gone), (Ended::Clean, 3));
    assert!(world.used() < world.room);
}

/// No pack is empty, so there is no room for a new one. The cleaning ends, and all stays as it is.
#[test]
fn a_full_account_without_an_empty_pack_stays_as_it_is() {
    let mut world = World::new(Kind::Azlin);
    world.save("letter", &[5, 6, 7, 8]);
    world.save("diary", &[9, 10, 11, 12]);
    world.save("notes", &[5, 9]);
    world.remove("letter");
    world.remove("diary");
    world.room = world.used();
    let (packs, at) = (world.packs.clone(), world.newest().at);
    let report = world.cleans();
    assert_eq!((report.ended, report.entries), (Ended::NoRoom, 0));
    assert!(world.packs == packs);
    assert_eq!(world.newest().at, at);

    // The account gets a little more room.
    world.room += 64 * 1024;
    assert_eq!(world.cleans().ended, Ended::Clean);
    world.cleans_for_months();
    assert_eq!(world.newest().index.packs().count(), 1);
}

/// Two devices want the last room at the same moment, and the storage takes what the other one sends. The cleaning
/// hears that there is none and leaves everything as it was. Later there is room again.
#[test]
fn whoever_comes_second_to_the_last_room_leaves_everything_as_it_was() {
    let mut entries = 0;
    let mut packs = 0;
    for until in 0..steps(|| World::with_something_to_clean(Kind::Azlin)) {
        let mut world = World::with_something_to_clean(Kind::Azlin);
        world.room = world.used() + 64 * 1024;
        let mut cleaning = world.cleaning().unwrap();
        for _ in 0..until {
            world.does(&mut cleaning);
        }
        match cleaning.step() {
            Step::Publish { .. } => entries += 1,
            Step::Store(_) => packs += 1,
            Step::Read(_) | Step::Delete(_) | Step::Done(_) => continue,
        }
        world.of_others = world.room + BEYOND as usize;
        let (stored, at) = (world.packs.clone(), world.newest().at);
        let report = world.does_all(&mut cleaning);
        assert_eq!(report.ended, Ended::NoRoom);
        assert!(world.packs == stored, "step {until}");
        assert_eq!(world.newest().at, at);
        world.every_file_is_readable();

        world.of_others = 0;
        world.room = usize::MAX;
        world.cleans_for_months();
        assert_eq!(world.newest().index.packs().count(), 2);
    }
    assert!(entries >= 2 && packs == 1, "{entries} and {packs}");
}

/// Four half-empty packs could go into one new pack, and there is room only for a smaller one. So the emptiest is copied
/// alone, and what its old pack leaves is room for the others.
#[test]
fn a_job_without_room_is_done_in_parts() {
    let mut world = World::new(Kind::Azlin);
    let mut kept = Vec::new();
    for file in 0..4u32 {
        let pieces: Vec<u32> = (0..4).map(|piece| file * 10 + piece).collect();
        world.save(&format!("file {file}"), &pieces);
        kept.push(file * 10);
    }
    world.save("notes", &kept);
    for file in 0..4 {
        world.remove(&format!("file {file}"));
    }
    world.room = world.used() + 4 * 1024;
    let mut cleaning = world.cleaning().unwrap();
    let mut entries = 0;
    let mut last = world.used();
    loop {
        match cleaning.step() {
            Step::Publish { change, .. } if !change.freed.is_empty() => entries += 1,
            Step::Delete(_) => {
                world.does(&mut cleaning);
                assert!(world.used() < last, "each entry gives more than it takes");
                last = world.used();
                continue;
            }
            Step::Store(pack) => assert!(world.used() + pack.bytes().len() <= world.room),
            Step::Publish { .. } | Step::Read(_) => {}
            Step::Done(_) => break,
        }
        world.does(&mut cleaning);
    }
    assert!(entries >= 2, "{entries}");
    world.room = usize::MAX;
    world.cleans_for_months();
}

/// A cleaning after a cleaning finds no work, and writes no entry.
#[test]
fn a_clean_space_stays_as_it_is() {
    for kind in KINDS {
        let mut world = World::with_something_to_clean(kind);
        world.cleans_for_months();
        let at = world.newest().at;
        // One small file alone: its pack is mostly padding, and a new pack would be as long.
        let cleaning = world.cleaning().unwrap();
        assert!(matches!(cleaning.step(), Step::Done(report) if report.entries == 0));
        assert_eq!(world.newest().at, at);
    }
}

/// One byte of an old pack is wrong when it is read. It is not copied, and it is not deleted either: another
/// server may have the right bytes.
#[test]
fn a_damaged_pack_is_not_copied() {
    let mut world = World::with_something_to_clean(Kind::Azlin);
    let mut cleaning = world.cleaning().unwrap();
    let mut damaged = Vec::new();
    loop {
        let read = match cleaning.step() {
            Step::Read(info) => Some(*info),
            Step::Done(_) => break,
            Step::Publish { .. } | Step::Store(_) | Step::Delete(_) => None,
        };
        let Some(info) = read else {
            world.does(&mut cleaning);
            continue;
        };
        let mut bytes = world.packs[&info.id()].1.clone();
        bytes[100] ^= 1;
        damaged.push((info.id(), WhyNotUsed::OtherBytes));
        let answer = Answer::Read(Ok(bytes));
        cleaning.give(answer, &mut world.sealer.ent).unwrap();
    }
    let report = world.does_all(&mut cleaning);
    assert_eq!(report.not_used, damaged);
    assert_eq!(damaged.len(), 2);
    assert_eq!((report.written, report.taken_out), (0, 1));
    for (pack, _) in damaged {
        assert!(world.packs.contains_key(&pack));
    }
    world.every_file_is_readable();
}

/// The index says that a piece lies somewhere else in the pack than the pack itself says.
#[test]
fn an_index_that_contradicts_a_pack_moves_no_piece() {
    let mut world = World::with_something_to_clean(Kind::Azlin);
    let index = with_two_pieces_exchanged(&world.newest().index);
    world.log.last_mut().unwrap().index = index;
    let mut cleaning = world.cleaning().unwrap();
    loop {
        let answer = match cleaning.step() {
            Step::Read(info) => Answer::Read(Ok(world.packs[&info.id()].1.clone())),
            Step::Publish { .. } => Answer::Publish(Published::Yes),
            Step::Delete(names) => Answer::Delete(Deleted::Each(vec![Became::Gone; names.len()])),
            Step::Store(_) => Answer::Store(StoreAnswer::NotStored),
            Step::Done(_) => break,
        };
        cleaning.give(answer, &mut world.sealer.ent).unwrap();
    }
    let report = match cleaning.step() {
        Step::Done(report) => report.clone(),
        other => panic!("{other:?}"),
    };
    assert!(!report.not_used.is_empty());
    for (_, why) in &report.not_used {
        assert_eq!(*why, WhyNotUsed::OtherLines);
    }
}

/// In each pack the first two pieces have the place of the other one.
fn with_two_pieces_exchanged(index: &ChunkIndex) -> ChunkIndex {
    let mut wrong = ChunkIndex::of_a_new_space(index.space());
    let mut packs = Vec::new();
    for (info, _) in index.packs() {
        let mut lines = index.lines_of(&info.id());
        lines.sort_unstable_by_key(|line| line.offset);
        if let [first, second, ..] = lines.as_mut_slice() {
            core::mem::swap(&mut first.id, &mut second.id);
        }
        packs.push(PackSummary {
            id: info.id(),
            name: info.name,
            len: info.len,
            class: info.class,
            entries: lines,
        });
    }
    let none = BTreeSet::new();
    wrong
        .write_entry(index.at().unwrap(), &packs, &none, &none)
        .unwrap();
    wrong
}

/// A link that was given away needs the pack of the film. The file itself was removed.
#[test]
fn a_pack_that_a_link_needs_is_not_deleted() {
    for kind in KINDS {
        let mut world = World::with_something_to_clean(kind);
        let film = world.log[1].index.packs().next().unwrap().0.id();
        for _ in 0..3 {
            world.days_pass(15);
            let place = Place {
                judge: match kind {
                    Kind::Azlin => Judge::Storage,
                    Kind::Bucket => Judge::Nobody(&world),
                },
                now: world.now,
                held: BTreeSet::from([film]),
                trusted: &Trusted::new(space(7)),
                listed: Vec::new(),
                takes: Takes::Everything,
            };
            let rules = Rules {
                geometry: SMALL,
                ..Rules::default()
            };
            let keys = SealKeys::new(seal_key(2), []);
            let index = world.newest().index.clone();
            let mut cleaning = Cleaning::start(index, world.live(), rules, keys, place).unwrap();
            world.does_all(&mut cleaning);
            assert!(world.packs.contains_key(&film));
        }
        // The link is over.
        world.cleans_for_months();
        assert!(!world.packs.contains_key(&film));
    }
}

/// Two states of a folder come together: in one of them a file uses a pack that the other one has taken out.
#[test]
fn after_a_merge_the_old_pack_is_copied_before_it_goes() {
    for kind in KINDS {
        let mut world = World::new(kind);
        world.save("letter", &[5, 6, 7, 8]);
        world.save("album", &[13, 14, 15, 16]);
        let common = world.newest().clone();
        // The desktop removes the letter and cleans up.
        world.remove("letter");
        let letter = common.files["letter"].clone();
        let mut cleaning = world.cleaning().unwrap();
        while !matches!(cleaning.step(), Step::Delete(_) | Step::Done(_)) {
            world.does(&mut cleaning);
        }
        drop(cleaning);
        let desktop = world.newest().clone();
        // The laptop has a note with two pieces of the letter, by the index of before.
        let mut files = desktop.files.clone();
        files.insert("note".to_owned(), letter[..2].to_vec());
        let (both, _) = desktop
            .index
            .merged(&common.index, Some(common.at))
            .unwrap();
        assert_eq!(world.put_on_top(desktop.at, both, files), Published::Yes);
        assert_eq!(world.newest().index.without_place(&world.live()).len(), 2);
        world.every_file_is_readable();

        world.days_pass(30);
        let report = world.cleans();
        assert_eq!(report.written, 1, "{kind:?}");
        assert!(world.newest().index.without_place(&world.live()).is_empty());
        world.cleans_for_months();
    }
}

#[test]
fn an_answer_to_another_step_is_refused() {
    let mut world = World::with_something_to_clean(Kind::Azlin);
    let mut cleaning = world.cleaning().unwrap();
    assert!(matches!(cleaning.step(), Step::Publish { .. }));
    let ent = &mut world.sealer.ent;
    for answer in [
        Answer::Read(Ok(Vec::new())),
        Answer::Store(StoreAnswer::NoRoom),
        Answer::Delete(Deleted::NotKnown),
    ] {
        assert_eq!(cleaning.give(answer, ent), Err(WrongAnswer));
    }
    assert!(matches!(cleaning.step(), Step::Publish { .. }));
    while !matches!(cleaning.step(), Step::Delete(_)) {
        world.does(&mut cleaning);
    }
    // One pack was named, and no answer is for it.
    let answer = Answer::Delete(Deleted::Each(Vec::new()));
    let ent = &mut world.sealer.ent;
    assert_eq!(cleaning.give(answer, ent), Err(WrongAnswer));
    while !matches!(cleaning.step(), Step::Store(_)) {
        world.does(&mut cleaning);
    }
    // The storage confirms a pack, but another one.
    let proof = Proof {
        space: space(7),
        pack: PackId::from_bytes([1; 16]),
    };
    let ent = &mut world.sealer.ent;
    let answer = Answer::Store(StoreAnswer::Safe(&proof));
    assert_eq!(cleaning.give(answer, ent), Err(WrongAnswer));
    assert!(matches!(cleaning.step(), Step::Store(_)));
}

/// The time of the entry that took a pack out is not known. On a bucket the pack stays then.
#[test]
fn without_a_time_a_bucket_keeps_the_pack() {
    struct NoTimes;
    impl Stamps for NoTimes {
        fn stored(&self, _: EntryAt) -> Result<UnixTime, NotRead> {
            Err(NotRead::NotKnown)
        }
    }
    let mut world = World::with_something_to_clean(Kind::Bucket);
    world.cleans();
    world.days_pass(400);
    let place = Place {
        judge: Judge::Nobody(&NoTimes),
        now: world.now,
        held: BTreeSet::new(),
        trusted: &Trusted::new(space(7)),
        listed: Vec::new(),
        takes: Takes::Everything,
    };
    let keys = SealKeys::new(seal_key(2), []);
    let index = world.newest().index.clone();
    let rules = Rules {
        floor: Percent::new(0).unwrap(),
        geometry: SMALL,
        padding: Padding::None,
        most_new: 1,
    };
    let cleaning = Cleaning::start(index, world.live(), rules, keys, place).unwrap();
    assert!(matches!(cleaning.step(), Step::Done(_)));
}

/// Mallory's list says that his pack has a piece of the contract. There are other bytes. Anna's laptop does not take
/// his word for it. It finds out, stores its own copy, and after that the person deletes the contract from the disk
/// of the laptop. A device that knows of none of this cleans up for months.
#[test]
fn a_chunk_that_a_member_named_falsely_does_not_cost_the_good_copy() {
    for kind in KINDS {
        let mut world = World::new(kind);
        let contract = world.sealer.id(&piece(1));
        let mallorys = mallory_names(&mut world, contract);
        let falsely = FalsePlace {
            chunk: contract,
            pack: mallorys,
        };
        let named = world.save("contract", &[1, 2]);
        assert_eq!(named, [falsely], "{kind:?}: the entry names the place");

        // The good copy is the only place now, and it stays. Mallory's own file stays too, in whatever pack.
        let stranger = Trusted::new(space(7));
        for _ in 0..4 {
            world.days_pass(15);
            let mut cleaning = world.cleaning_by(&stranger).unwrap();
            world.does_all(&mut cleaning);
            let places: Vec<ChunkLoc> = world.newest().index.places(&contract).collect();
            assert_eq!(places.len(), 1);
            assert_ne!(places[0].pack, mallorys);
        }
        // Bob's laptop finds the good one.
        assert!(world.save("copy of the contract", &[1, 2]).is_empty());
    }
}

/// Mallory stores a pack with his own file, and says that a piece of somebody else is in it too.
fn mallory_names(world: &mut World, chunk: ChunkId) -> PackId {
    let (_, other_bytes) = world.sealer.seal(&piece(666));
    let (own, sealed) = world.sealer.seal(&piece(50));
    world.right.insert(own, sealed.clone());
    let chunks = vec![(chunk, other_bytes), (own, sealed)];
    let pack = world.sealer.pack_that_says(2, chunks);
    let proof = world.store(&pack).unwrap();
    let mut his = Trusted::new(space(7));
    let State {
        at,
        index,
        mut files,
        ..
    } = world.newest().clone();
    let mut work = Work::new(&index);
    work.stored(&mut his, pack.summary(), &proof).unwrap();
    match work.on_top_of(&index, &his, at.next().unwrap()).unwrap() {
        OnTop::Ready { index, .. } => {
            files.insert("mallory".to_owned(), vec![own]);
            assert_eq!(world.put_on_top(at, *index, files), Published::Yes);
        }
        other @ OnTop::NotYet { .. } => panic!("{other:?}"),
    }
    pack.id()
}

/// This time Anna was first, and Mallory names the piece later. Nobody drops Anna's pack for the sake of his. Only
/// Anna's laptop, which knows its own copy, drops the other place.
#[test]
fn a_good_copy_is_not_dropped_for_a_later_one_that_nobody_has_opened() {
    for kind in KINDS {
        let mut world = World::new(kind);
        assert!(world.save("contract", &[1, 2]).is_empty());
        let contract = world.sealer.id(&piece(1));
        let annas = world.newest().index.place(&contract).unwrap().pack;
        let mallorys = mallory_names(&mut world, contract);
        let stranger = Trusted::new(space(7));
        for _ in 0..4 {
            world.days_pass(15);
            let mut cleaning = world.cleaning_by(&stranger).unwrap();
            world.does_all(&mut cleaning);
            world.every_file_is_readable();
            let index = &world.newest().index;
            let packs: BTreeSet<PackId> = index.places(&contract).map(|place| place.pack).collect();
            assert!(packs.contains(&annas), "{kind:?}");
        }
        // Mallory removes his file. Now his pack is only there for the piece that it does not have.
        world.remove("mallory");
        world.cleans_for_months();
        assert!(world.packs.contains_key(&annas));
        assert!(!world.packs.contains_key(&mallorys));
    }
}
