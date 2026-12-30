//! Who wrote a version of a file, over compactions and checkpoints, and what has to stay in the storage for that.

use core::convert::Infallible;
use std::collections::{BTreeMap, BTreeSet};

use azlin_cbor::{encode, Limits, Value};
use azlin_known::{Read, Why};
use azlin_seams::sim::Rng;
use azlin_space_log::testkit::{seal, told, Log, Person};
use azlin_space_log::versions::{MOST_ROWS, MOST_VERSIONS};
use azlin_space_log::walk::to_list;
use azlin_space_log::{
    goes_on, Author, Checked, Doubt, Entries, EntryName, EntryRef, FileVersion, GoesOn, Kind,
    ListFault, Lists, LogPoint, NewTable, NoAuthor, NoTable, NotReadOn, NotTaken, Origins,
    PathHash, Refusal, Remembered, Row, RowList, Sealed, Unknown, VersionId,
};

use crate::world::{number, World};

/// What stands in the entry until the table is there.
const NO_TABLE_YET: Sealed = Sealed {
    len: 0,
    sum: azlin_seams::Hash48::ZERO,
};

/// The rows of somebody who puts these files into the space.
fn list(versions: &[FileVersion]) -> RowList {
    RowList::new(versions.iter().map(|version| Row::New { now: version.id })).unwrap()
}

impl World {
    fn bob_brings(&mut self, versions: &[FileVersion]) -> EntryRef {
        self.log.bring(&self.bob, &list(versions)).unwrap()
    }

    fn anna_brings(&mut self, versions: &[FileVersion]) -> EntryRef {
        self.log.bring(&self.anna, &list(versions)).unwrap()
    }

    fn newest(&self) -> Checked {
        self.taken(self.log.newest().unwrap())
    }

    fn reads_on(&self, origins: &mut Origins) {
        let newest = self.newest();
        self.in_space(|space| origins.read_on(&newest, &space, &self.log))
            .unwrap();
    }

    /// What a device knows that sees the space for the first time.
    fn new_device(&self) -> Origins {
        let mut origins = Origins::new();
        self.reads_on(&mut origins);
        origins
    }

    fn asks(
        &self,
        origins: &Origins,
        version: &FileVersion,
        lists: &dyn Lists,
    ) -> Result<Author, NoAuthor> {
        let newest = self.newest();
        self.in_space(|space| origins.who_wrote(version, &newest, &space, lists))
            .map(|entry| entry.body().author)
    }

    fn who_wrote(&self, origins: &Origins, version: &FileVersion) -> Result<Author, NoAuthor> {
        self.asks(origins, version, &self.log)
    }

    fn table(&self, origins: &Origins) -> NewTable {
        let mut seal = |page: &[u8]| Ok::<_, Infallible>(seal(page));
        origins
            .write_table(&self.newest(), &self.log, &mut seal)
            .unwrap()
    }

    /// Anna puts the packs of the space together and writes down what this device knows.
    fn anna_compacts(&mut self, origins: &Origins) -> EntryRef {
        let table = self.table(origins);
        let mut body = self.log.change(&self.anna);
        body.kind = Kind::Compaction {
            origins: NO_TABLE_YET,
        };
        self.log.add_with_table(&self.anna, body, table).unwrap()
    }

    /// Anna writes a checkpoint for everything after `start`, and in it what this device knows.
    fn anna_sums_up(&mut self, start: &EntryRef, origins: &Origins) -> EntryRef {
        let start = self.taken(start).remember();
        self.anna_sums_up_from(&start, origins)
    }

    /// The same with a note about `start` from the time when it was the newest entry. After a new key that names a later one it is taken as
    /// the newest no more.
    fn anna_sums_up_from(&mut self, start: &Remembered, origins: &Origins) -> EntryRef {
        let table = self.table(origins);
        let from = *start.entry();
        let listed = self.walk(start, &self.newest(), |walk| {
            to_list(walk.way(), &from.point)
        });
        let mut body = self.log.change(&self.anna);
        body.kind = Kind::Checkpoint {
            start: from,
            listed,
            origins: NO_TABLE_YET,
        };
        self.log.add_with_table(&self.anna, body, table).unwrap()
    }

    /// What a prune leaves in the storage.
    fn in_use(&self, origins: &Origins) -> BTreeSet<String> {
        let newest = self.newest();
        self.in_space(|space| origins.in_use(&newest, &space, &self.log))
            .unwrap()
    }
}

#[test]
fn after_a_compaction_by_anna_bobs_version_still_says_bob() {
    let mut world = World::new();
    let contract = world.bob.wrote("contract.pdf, Monday");
    let offer = world.anna.wrote("offer.odt, Monday");
    let (bob, anna) = (world.bob.author(), world.anna.author());
    let mut start = world.bob_brings(&[contract]);
    world.anna_brings(&[offer]);
    let mut device = world.new_device();
    let mut always_there = device.clone();
    for round in 0..4 {
        if round % 2 == 0 {
            world.anna_compacts(&device);
        } else {
            start = world.anna_sums_up(&start, &device);
        }
        let opened = world.log.opened_so_far();
        // The next table is written by a device that has read nothing but this one.
        device = world.new_device();
        assert_eq!(world.log.opened_so_far() - opened, 1, "only the newest one");
        // A device that was there all the time knows it from the lists.
        world.reads_on(&mut always_there);
        for device in [&device, &always_there] {
            assert_eq!(world.who_wrote(device, &contract), Ok(bob));
            assert_eq!(world.who_wrote(device, &offer), Ok(anna));
        }
    }
}

/// Anna says about Bob's file that it came with an entry of hers, or with another one of Bob's, or that it came with none.
#[test]
fn a_compaction_that_names_somebody_else_is_refused() {
    let mut world = World::new();
    let contract = world.bob.wrote("contract.pdf, Monday");
    let offer = world.bob.wrote("offer.odt, Monday");
    let notes = world.anna.wrote("notes.txt, Monday");
    let of_anna = world.anna_brings(&[notes]);
    world.bob_brings(&[contract]);
    let another_of_bob = world.bob_brings(&[offer]);
    let mut from_the_lists = world.new_device();
    let made_by = world.anna.author().device;
    let somebody_else = Doubt::SomebodyElse {
        entry: number(1),
        made_by,
    };
    for (lines, doubt) in [
        (vec![(contract, of_anna)], somebody_else),
        (
            vec![(contract, another_of_bob)],
            Doubt::NotInItsList { entry: number(3) },
        ),
        (vec![], Doubt::Nowhere),
    ] {
        let newest = world.newest();
        world.anna_compacts(&told(&newest, &lines));
        let device = world.new_device();
        assert_eq!(
            world.who_wrote(&device, &contract),
            Err(NoAuthor::Nobody(doubt))
        );
        // A device that has read Bob's own list is not deceived.
        world.reads_on(&mut from_the_lists);
        assert_eq!(
            world.who_wrote(&from_the_lists, &contract),
            Ok(world.bob.author())
        );
    }
    assert_eq!(
        NoAuthor::Nobody(somebody_else).to_string(),
        format!(
            "it is not known who wrote this version: entry 1 is named for it, and device {made_by} made that entry, not the device \
             that the version names"
        )
    );
    // It takes the false line of a checkpoint too, which comes first, and still finds the right one. Its next table tells everybody.
    let newest = world.newest();
    world.anna_sums_up(&of_anna, &told(&newest, &[(contract, of_anna)]));
    world.reads_on(&mut from_the_lists);
    world.anna_compacts(&from_the_lists);
    for device in [&from_the_lists, &world.new_device()] {
        let mut device = device.clone();
        world.reads_on(&mut device);
        assert_eq!(world.who_wrote(&device, &contract), Ok(world.bob.author()));
    }
}

#[test]
fn an_entry_is_kept_as_long_as_a_version_that_it_brought() {
    let mut world = World::new();
    let monday = world.bob.wrote("contract.pdf, Monday");
    let tuesday = world.bob.wrote("contract.pdf, Tuesday");
    let offer = world.anna.wrote("offer.odt, Monday");
    let first = world.anna_brings(&[]);
    let of_bob = world.bob_brings(&[monday, tuesday]);
    let of_anna = world.anna_brings(&[offer]);
    let away = world.taken(&first).remember();
    let mut device = world.new_device();
    let mut start = first;
    // The offer goes first, then one version of the contract after the other.
    for kept in [
        vec![monday, tuesday, offer],
        vec![monday, tuesday],
        vec![tuesday],
        vec![],
    ] {
        device.keep(&|version| kept.contains(version));
        world.anna_compacts(&device);
        world.reads_on(&mut device);
        start = world.anna_sums_up(&start, &device);
        world.reads_on(&mut device);
        let names = world.in_use(&device);
        world.log.delete_all_but(&names);
        let stored: BTreeSet<String> = world.log.stored().collect();
        assert_eq!(names, stored, "a name of something that is not there");
        for (entry, stays) in [
            (&of_bob, kept.contains(&tuesday)),
            (&of_anna, kept.contains(&offer)),
        ] {
            assert_eq!(stored.contains(&entry.object()), stays);
            assert_eq!(stored.contains(&entry.rows_object()), stays);
        }
        let new_device = world.new_device();
        for version in &kept {
            assert!(world.who_wrote(&new_device, version).is_ok());
        }
        // Somebody who was away all the time still finds the way back.
        let newest = world.newest();
        let answer = world.in_space(|space| goes_on(space, &away, &newest, &world.log));
        assert_eq!(answer, GoesOn::Yes);
    }
}

/// A computer is switched off after entry 2. The others write on, sum up, and delete what nobody needs, twice. The entry on which the
/// computer stands is gone then, and so is the one before each checkpoint.
#[test]
fn a_device_that_was_away_goes_on_after_a_prune() {
    let mut world = World::new();
    let mut start = world.anna_brings(&[]);
    let second = world.bob_brings(&[]);
    let away = world.taken(&second).remember();
    let mut device = world.new_device();
    for _ in 0..2 {
        world.anna_brings(&[]);
        let before = world.anna_brings(&[]);
        world.reads_on(&mut device);
        start = world.anna_sums_up(&start, &device);
        world.reads_on(&mut device);
        let names = world.in_use(&device);
        world.log.delete_all_but(&names);
        for gone in [&second, &before] {
            assert!(world.log.bytes(gone).is_none());
        }
        let newest = world.newest();
        let answer = world.in_space(|space| goes_on(space, &away, &newest, &world.log));
        assert_eq!(answer, GoesOn::Yes);
    }
}

/// The first checkpoint comes late, and its list begins at entry 3. Entries 1 and 2 stand in no list. A computer that was switched off after
/// entry 1 has to read them to find its own again.
#[test]
fn what_lies_before_a_late_first_checkpoint_stays_in_the_storage() {
    let mut world = World::new();
    let first = world.anna_brings(&[]);
    let away = world.taken(&first).remember();
    let second = world.bob_brings(&[]);
    let mut start = world.anna_brings(&[]);
    let mut device = world.new_device();
    for _ in 0..2 {
        let in_the_list = world.anna_brings(&[]);
        world.anna_brings(&[]);
        world.reads_on(&mut device);
        start = world.anna_sums_up(&start, &device);
        world.reads_on(&mut device);
        let names = world.in_use(&device);
        world.log.delete_all_but(&names);
        assert!(world.log.bytes(&second).is_some());
        assert!(world.log.bytes(&in_the_list).is_none());
        let newest = world.newest();
        let answer = world.in_space(|space| goes_on(space, &away, &newest, &world.log));
        assert_eq!(answer, GoesOn::Yes);
    }
}

/// Nothing is written, deleted or said about a version by a device that has not read the newest lists.
#[test]
fn a_device_that_has_not_read_everything_says_so() {
    let mut world = World::new();
    let contract = world.bob.wrote("contract.pdf, Monday");
    world.bob_brings(&[contract]);
    let device = world.new_device();
    let offer = world.anna.wrote("offer.odt, Monday");
    world.anna_brings(&[offer]);
    let (newest, number) = (world.newest(), number(2));
    for version in [contract, offer] {
        assert_eq!(
            world.who_wrote(&device, &version),
            Err(NoAuthor::NotNow(Doubt::NotReadSoFar { newest: number }))
        );
    }
    let mut seal = |page: &[u8]| Ok::<_, Infallible>(seal(page));
    assert_eq!(
        device.write_table(&newest, &world.log, &mut seal),
        Err(NoTable::NotReadSoFar { newest: number })
    );
    assert_eq!(
        world.in_space(|space| device.in_use(&newest, &space, &world.log)),
        Err(NotReadOn::NotSoFar { newest: number })
    );
}

#[test]
fn who_lists_a_version_of_somebody_else_does_not_become_its_author() {
    let mut world = World::new();
    let contract = world.bob.wrote("contract.pdf, Monday");
    world.anna_brings(&[contract]);
    let made_by = world.anna.author().device;
    let entry = number(1);
    assert_eq!(
        world.who_wrote(&world.new_device(), &contract),
        Err(NoAuthor::Nobody(Doubt::SomebodyElse { entry, made_by }))
    );
    world.bob_brings(&[contract]);
    assert_eq!(
        world.who_wrote(&world.new_device(), &contract),
        Ok(world.bob.author())
    );
}

/// Bob has left, and somebody has his key. He signs an entry with the number 2, as if Bob had made it in time, and a member of the space
/// puts it into a table.
#[test]
fn an_entry_beside_the_log_with_the_key_of_somebody_who_left_proves_nothing() {
    let mut world = World::new();
    let honest = world.bob.wrote("contract.pdf, Monday");
    let planted = world.bob.wrote("contract.pdf, with another bank account");
    let first = world.anna_brings(&[]);
    let note = world.taken(&first).remember();
    let of_bob = world.bob_brings(&[honest]);
    let third = world.anna_brings(&[]);
    world.log.go_back_to(&first);
    let beside = world.bob_brings(&[planted]);
    world.log.go_back_to(&third);
    world.bob_is_out_and_the_new_key_names(&third);
    let newest = world.newest();
    let lines = [(honest, of_bob), (planted, beside)];
    world.anna_compacts(&told(&newest, &lines));
    for _ in 0..2 {
        let device = world.new_device();
        assert_eq!(world.who_wrote(&device, &honest), Ok(world.bob.author()));
        assert_eq!(
            world.who_wrote(&device, &planted),
            Err(NoAuthor::Nobody(Doubt::NotInTheLog { entry: number(2) }))
        );
        // The same when a checkpoint lies between.
        world.anna_sums_up_from(&note, &device);
    }
}

/// A key that nobody may use any more signs a new entry.
#[test]
fn a_version_with_a_stolen_key_is_nobodys() {
    let mut world = World::new();
    let first = world.anna_brings(&[]);
    let planted = world.bob.wrote("contract.pdf, with another bank account");
    let stolen = world.bob_brings(&[planted]);
    world.log.go_back_to(&first);
    let second = world.anna_brings(&[]);
    world.bob_is_out_and_the_new_key_names(&first);
    let newest = world.newest();
    assert_eq!(newest.entry(), &second);
    world.anna_compacts(&told(&newest, &[(planted, stolen)]));
    let answer = world.who_wrote(&world.new_device(), &planted);
    assert!(matches!(
        answer,
        Err(NoAuthor::Nobody(Doubt::Entry {
            why: NotTaken::Refused(Refusal::NoRightAtTheNewKey { .. }),
            ..
        }))
    ));
}

/// The names of two accounts are independent, so a guest can have a device with the id of Bob's.
#[test]
fn a_guest_with_the_same_device_id_is_shown_as_the_guest() {
    let mut world = World::new();
    let guest = Person::guest(2, 6, 12).unwrap();
    world.people.let_in(&guest, 0);
    let photo = guest.wrote("photo.jpg");
    assert_eq!(photo.author_device, world.bob.author().device);
    world.log.bring(&guest, &list(&[photo])).unwrap();
    let answer = world.who_wrote(&world.new_device(), &photo);
    assert_eq!(answer, Ok(guest.author()));
    assert_ne!(answer, Ok(world.bob.author()));
}

/// A storage without a connection, or one that keeps the lists to itself.
struct NoAnswer<'a> {
    log: &'a Log,
    entries_too: bool,
}

impl Entries for NoAnswer<'_> {
    fn opened(&self, entry: &EntryRef) -> Read<Vec<u8>> {
        if self.entries_too {
            Read::NotKnown(Why::NoAnswer)
        } else {
            self.log.opened(entry)
        }
    }
}

impl Lists for NoAnswer<'_> {
    fn sealed(&self, _: &str, _: u64) -> Read<Vec<u8>> {
        Read::NotKnown(Why::NoAnswer)
    }

    fn open(&self, object: &str, sealed: &[u8]) -> Read<Vec<u8>> {
        self.log.open(object, sealed)
    }
}

/// Without a connection there is no red banner. A server that says "I do not have it" cannot make use of that.
#[test]
fn no_connection_is_no_alarm_and_a_missing_list_is_one() {
    let mut world = World::new();
    let contract = world.bob.wrote("contract.pdf, Monday");
    let of_bob = world.bob_brings(&[contract]);
    world.anna_brings(&[]);
    let device = world.new_device();
    let entry = number(1);
    for (entries_too, doubt) in [
        (
            true,
            Doubt::Entry {
                entry,
                why: NotTaken::NotKnown(Unknown::NotRead(Why::NoAnswer)),
            },
        ),
        (
            false,
            Doubt::List {
                entry,
                why: ListFault::NotRead(Why::NoAnswer),
            },
        ),
    ] {
        let log = &world.log;
        assert_eq!(
            world.asks(&device, &contract, &NoAnswer { log, entries_too }),
            Err(NoAuthor::NotNow(doubt))
        );
    }
    let nobody = |why| Err(NoAuthor::Nobody(Doubt::List { entry, why }));
    // A list of the same length with another version in it.
    let other = list(&[world.bob.wrote("another file")]);
    world
        .log
        .exchange(of_bob.rows_object(), seal(&other.to_bytes()));
    assert_eq!(
        world.who_wrote(&device, &contract),
        nobody(ListFault::OtherBytes)
    );
    let mut names: BTreeSet<String> = world.log.stored().collect();
    names.remove(&of_bob.rows_object());
    world.log.delete_all_but(&names);
    assert_eq!(
        world.who_wrote(&device, &contract),
        nobody(ListFault::Missing)
    );
    names.remove(&of_bob.object());
    world.log.delete_all_but(&names);
    let why = NotTaken::NotKnown(Unknown::Missing);
    assert_eq!(
        world.who_wrote(&device, &contract),
        Err(NoAuthor::Nobody(Doubt::Entry { entry, why }))
    );
}

/// A list that cannot be read now leaves what the device knew as it was.
#[test]
fn what_was_not_read_is_asked_for_again() {
    let mut world = World::new();
    let contract = world.bob.wrote("contract.pdf, Monday");
    world.bob_brings(&[contract]);
    let mut device = world.new_device();
    let before = device.clone();
    let offer = world.anna.wrote("offer.odt, Monday");
    world.anna_brings(&[offer]);
    world.anna_brings(&[]);
    let newest = world.newest();
    let lists = NoAnswer {
        log: &world.log,
        entries_too: false,
    };
    let answer = world.in_space(|space| device.read_on(&newest, &space, &lists));
    let why = ListFault::NotRead(Why::NoAnswer);
    let entry = number(3);
    assert_eq!(answer, Err(NotReadOn::List { entry, why }));
    assert_eq!(device, before);
    world.reads_on(&mut device);
    assert_eq!(world.who_wrote(&device, &offer), Ok(world.anna.author()));
}

#[test]
fn a_new_table_writes_only_what_is_new() {
    let mut world = World::new();
    let photos: Vec<FileVersion> = (0..400)
        .map(|at| world.anna.wrote(&format!("photo {at}")))
        .collect();
    world.anna_brings(&photos);
    let mut device = world.new_device();
    let first = world.table(&device);
    let [(big_page, sealed)] = first.pages.as_slice() else {
        panic!("400 versions of one entry stand on one page");
    };
    let (big_page, length) = (big_page.clone(), sealed.len());
    world.anna_compacts(&device);
    let mut written = 0;
    for day in 0..20 {
        let note = world.bob.wrote(&format!("diary, day {day}"));
        world.bob_brings(&[note]);
        world.reads_on(&mut device);
        for (name, sealed) in world.table(&device).pages {
            assert_ne!(name, big_page);
            written += sealed.len();
        }
        world.anna_compacts(&device);
        world.reads_on(&mut device);
    }
    assert!(
        written < length,
        "twenty new versions cost {written} bytes, all the photos {length}"
    );
    assert!(world.in_use(&device).contains(&big_page));
    let new_device = world.new_device();
    for version in [photos[399], world.bob.wrote("diary, day 0")] {
        assert!(world.who_wrote(&new_device, &version).is_ok());
    }
}

fn throw(dice: &mut Rng, sides: u64) -> u64 {
    dice.below(sides).unwrap()
}

/// People write, versions run out, somebody compacts and somebody deletes. Whatever the order, a new device knows the author of each
/// version that is kept, and of no other.
#[test]
fn the_table_says_the_same_as_the_lists() {
    for seed in 0..4 {
        let mut dice = Rng::new(seed);
        let mut world = World::new();
        let mut kept: BTreeMap<FileVersion, Author> = BTreeMap::new();
        let mut gone: Vec<FileVersion> = Vec::new();
        let mut start = world.anna_brings(&[]);
        let mut device = world.new_device();
        for step in 0..30 {
            let person = if throw(&mut dice, 2) == 0 {
                &world.anna
            } else {
                &world.bob
            };
            let versions: Vec<FileVersion> = (0..throw(&mut dice, 4))
                .map(|at| person.wrote(&format!("step {step}, file {at}")))
                .collect();
            kept.extend(versions.iter().map(|version| (*version, person.author())));
            world.log.bring(person, &list(&versions)).unwrap();
            world.reads_on(&mut device);
            match throw(&mut dice, 6) {
                0 => {
                    let runs_out: BTreeSet<FileVersion> = kept
                        .keys()
                        .copied()
                        .filter(|_| throw(&mut dice, 3) == 0)
                        .collect();
                    kept.retain(|version, _| !runs_out.contains(version));
                    gone.extend(runs_out);
                    device.keep(&|version| kept.contains_key(version));
                    world.anna_compacts(&device);
                }
                1 => start = world.anna_sums_up(&start, &device),
                _ => continue,
            }
            world.reads_on(&mut device);
            world.log.delete_all_but(&world.in_use(&device));
            // Now and then the next one who works is a device that has only read the table.
            let new_device = world.new_device();
            for (version, author) in kept.iter().step_by(5) {
                assert_eq!(world.who_wrote(&new_device, version), Ok(*author));
            }
            for version in gone.iter().rev().take(3) {
                assert!(matches!(
                    world.who_wrote(&new_device, version),
                    Err(NoAuthor::Nobody(_))
                ));
            }
            if throw(&mut dice, 2) == 0 {
                device = new_device;
            }
        }
    }
}

/// An entry that is only a name. Nobody opens it.
fn an_entry(at: u64) -> EntryRef {
    let mut name = [0; EntryName::LEN];
    name[..8].copy_from_slice(&at.to_be_bytes());
    EntryRef {
        point: LogPoint {
            number: number(at),
            hash: *VersionId::of(&name).hash(),
        },
        name: EntryName::from_bytes(name),
    }
}

/// A table of more versions than fit on one page, once with one version for each entry and once with many.
#[test]
fn a_page_holds_as_much_as_its_limit_says() {
    let mut world = World::new();
    let newest = world.anna_brings(&[]);
    let newest = world.taken(&newest);
    for for_each_entry in [1, 5_000] {
        let line = |at: usize| {
            let version = world.bob.wrote(&at.to_string());
            (version, an_entry((at / for_each_entry) as u64 + 1))
        };
        let lines: Vec<(FileVersion, EntryRef)> = (0..MOST_VERSIONS + 1).map(line).collect();
        world.log.go_back_to(newest.entry());
        let table = world.table(&told(&newest, &lines));
        assert_eq!(table.pages.len(), 2);
        world.anna_compacts(&told(&newest, &lines));
        let device = world.new_device();
        // The same lines make the same table.
        let again = world.table(&device);
        assert_eq!(again.pages, Vec::new());
        assert_eq!(again.bytes, table.bytes);
    }
}

/// Bob brings back Anna's version of last week, and the version stays Anna's. What he only gave another name, or took away, he has not brought.
#[test]
fn an_entry_brings_what_is_new_and_nothing_else() {
    let mut world = World::new();
    let (old, new) = (world.anna.wrote("plan, 1"), world.anna.wrote("plan, 2"));
    let bobs = world.bob.wrote("bobs plan");
    let anna = world.anna.author();
    world.anna_brings(&[old]);
    world.anna_brings(&[new]);
    let from = PathHash::of(&["plans", "old.txt"]);
    let [old_id, new_id, bobs_id] = [old, new, bobs].map(|version| version.id);
    let rows = RowList::new([
        Row::Gone { was: bobs_id },
        Row::Moved {
            from,
            version: new_id,
        },
        Row::Changed {
            was: new_id,
            now: old_id,
        },
    ])
    .unwrap();
    assert_eq!(rows.gone(), 1);
    assert_eq!(rows.brought().collect::<Vec<_>>(), [&old_id]);
    world.log.bring(&world.bob, &rows).unwrap();
    let device = world.new_device();
    assert_eq!(world.who_wrote(&device, &old), Ok(anna));
    assert_eq!(world.who_wrote(&device, &new), Ok(anna));
    // The entry only says that this one is gone.
    assert_eq!(
        world.who_wrote(&device, &bobs),
        Err(NoAuthor::Nobody(Doubt::Nowhere))
    );
}

#[test]
fn a_list_has_one_form() {
    let row = |at: usize| Row::New {
        now: VersionId::of(&at.to_be_bytes()),
    };
    // The longest rows: a list full of them still fits.
    let changed = |at: usize| Row::Changed {
        was: VersionId::of(&at.to_be_bytes()),
        now: VersionId::of(&[]),
    };
    let full = RowList::new((0..MOST_ROWS).map(changed)).unwrap();
    let bytes = full.to_bytes();
    assert_eq!(RowList::from_bytes(&bytes).as_ref(), Ok(&full));
    let too_many = RowList::new((0..=MOST_ROWS).map(row)).unwrap_err();
    assert_eq!(too_many.count, MOST_ROWS + 1);

    let hash = |of: &VersionId| Value::Bytes(of.hash().as_bytes().to_vec());
    let written = |row: &Row| match row {
        Row::New { now } => Value::Array(vec![Value::Uint(1), hash(now)]),
        other => panic!("{other:?}"),
    };
    let with = |form: u64, rows: Vec<Value>| {
        let value = Value::Array(vec![Value::Uint(form), Value::Array(rows)]);
        RowList::from_bytes(&encode(&value, &Limits::OBJECT).unwrap())
    };
    let two = RowList::new([row(0), row(1)]).unwrap();
    let [low, high] = [&two.rows()[0], &two.rows()[1]].map(written);
    let in_order = vec![low.clone(), high.clone()];
    assert_eq!(with(2, in_order.clone()), Ok(two));
    // Two empty files can come at once.
    let twice = with(2, vec![low.clone(), low.clone()]).unwrap();
    assert_eq!(twice.rows().len(), 2);
    let longer = Value::Array(vec![
        Value::Uint(1),
        hash(&VersionId::of(b"a")),
        Value::Null,
    ]);
    let unknown = Value::Array(vec![Value::Uint(5), hash(&VersionId::of(b"a"))]);
    for rows in [vec![high, low], vec![longer], vec![unknown]] {
        assert_eq!(with(2, rows), Err(ListFault::Unreadable));
    }
    assert_eq!(with(1, in_order.clone()), Err(ListFault::Unreadable));
    assert_eq!(with(3, in_order), Err(ListFault::Newer { form: 3 }));
    for end in 0..150 {
        let part = &bytes[..end];
        assert_eq!(RowList::from_bytes(part), Err(ListFault::Unreadable));
    }
}
