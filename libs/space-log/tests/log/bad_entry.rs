//! One bad entry stops nobody else. Somebody who may write makes an entry that no device takes, and all the others go on.

use azlin_known::Read;
use azlin_regbase::Place as PlaceInAList;
use azlin_seams::{RestoreEpoch, UnixTime};
use azlin_space_log::testkit::{at, place, Person};
use azlin_space_log::{
    last_good, to_name, Author, Before, Body, Contradiction, EndOfList, EntryName, EntryRef,
    FilesBefore, FilesRoot, FirstHad, GoesOn, InBetween, Kind, LastGood, LeftOut, LookedBack,
    MayWrite, Next, NotTaken, Origins, Ours, Position, Refusal, Remembered, Replaced, Row, RowList,
    ShownHead, Taken, Unknown, UpTo, WhichList, WhoDecides,
};

use crate::world::{number, refused, restored_to, World, SPACE};

impl World {
    /// Rubbish as the next entry. The storage cannot see that it is none.
    fn rubbish(&mut self) -> EntryRef {
        let after = self.log.newest().map_or(0, |entry| entry.number().get());
        let rubbish = b"rubbish".to_vec();
        self.log.add_bytes(number(after + 1), rubbish).unwrap()
    }

    fn carl_writes(&mut self) -> EntryRef {
        let body = self.log.change(&self.carl);
        self.log.add(&self.carl, &body).unwrap()
    }

    fn last_good(&self, ours: Option<&Remembered>, head: &ShownHead) -> Option<LastGood> {
        self.in_space(|space| last_good(space, ours, head, &[], &self.log))
            .unwrap()
    }

    /// Anna's computer sets the files back to this entry, over whatever the head points to.
    fn anna_goes_over(&mut self, head: &ShownHead, to: &EntryRef) -> EntryRef {
        let next = self.in_space(|space| Next::over(head, &space)).unwrap();
        self.anna_goes_back_with(to, |body| {
            body.number = next.number;
            body.before = next.before;
            body.restore_epoch = next.restore_epoch;
        })
    }

    fn anna_goes_back_with(&mut self, to: &EntryRef, change: impl FnOnce(&mut Body)) -> EntryRef {
        let mut body = self.log.back_to(&self.anna, to).unwrap();
        change(&mut body);
        self.log.add(&self.anna, &body).unwrap()
    }

    fn goes_on_to(&self, from: &Remembered, to: &EntryRef) -> GoesOn {
        self.goes_on(from, &self.taken(to))
    }

    /// The entries that a device leaves out on its way from one entry to another.
    fn left_out(&self, from: &Remembered, to: &EntryRef) -> Vec<LeftOut> {
        self.walk(from, &self.taken(to), |walk| walk.left_out().to_vec())
    }
}

/// Bob's third entry is a bad one, in four ways. Anna's computer finds the last good one and goes back to it, and then everybody goes on.
#[test]
fn one_bad_entry_stops_nobody_else() {
    let unreadable = |world: &mut World| world.rubbish();
    let without_a_right = |world: &mut World| world.carl_writes();
    let in_annas_name = |world: &mut World| {
        let as_anna = world.log.change(&world.anna);
        world.log.add_as_it_is(&world.bob, &as_anna).unwrap()
    };
    let with_an_invented_place = |world: &mut World| {
        world.bob_writes_with(|body| {
            // The hash is the one of a place in another list.
            body.position.team_log = place(9, 3);
        })
    };
    let ways: [fn(&mut World) -> EntryRef; 4] = [
        unreadable,
        without_a_right,
        in_annas_name,
        with_an_invented_place,
    ];
    for bad in ways {
        let mut world = World::new();
        let first = world.anna_writes(1);
        let second = world.anna_writes(1);
        let (away, ours) = (world.noted(&first), world.noted(&second));
        let third = bad(&mut world);
        let head = world.head_of(&third);
        let why = world.look(&third).unwrap_err();

        let last = world.last_good(Some(&ours), &head).unwrap();
        assert_eq!(last.entry.entry(), &second);
        assert_eq!(last.over, [LeftOut { entry: third, why }]);
        assert_eq!(last.in_between, InBetween::Nothing);
        assert_eq!(last.who(), WhoDecides::Program, "{why}");

        let fourth = world.anna_goes_over(&head, &second);
        let fifth = world.bob_writes_with(|_| {});
        let left_out = [LeftOut { entry: third, why }];
        for from in [&away, &ours] {
            assert_eq!(world.goes_on_to(from, &fifth), GoesOn::Yes, "{why}");
            assert_eq!(world.left_out(from, &fifth), left_out);
        }
        // The next time a device goes on from its new note, and a new device can read back past the bad one.
        let (fourth, newest) = (world.taken(&fourth), world.taken(&fifth));
        let note = world.walk(&ours, &fourth, |walk| walk.remember()).unwrap();
        assert_eq!(world.goes_on_to(&note, &fifth), GoesOn::Yes);
        let new = world.noted(&fifth);
        let sixth = world.anna_writes(1);
        assert_eq!(world.goes_on_to(&new, &sixth), GoesOn::Yes);
        let part = world.part(&ours, &newest).unwrap();
        assert_eq!(part.common.unwrap().entry(), &second);
        assert_eq!(part.ours, Ours::Count);
    }
}

/// Anna writes on top of Carl's bad entry. Everything that stands on a bad one is passed over with it.
#[test]
fn what_stands_on_a_bad_entry_is_passed_over_too() {
    let mut world = World::new();
    let second = world.anna_writes(2);
    let ours = world.noted(&second);
    let third = world.carl_writes();
    let fourth = world.anna_writes(1);
    let fifth = world.anna_writes(1);
    let last = world
        .last_good(Some(&ours), &world.head_of(&fifth))
        .unwrap();
    assert_eq!(last.entry.entry(), &second);
    let over: Vec<EntryRef> = last.over.iter().map(|it| it.entry).collect();
    assert_eq!(over, [fifth, fourth, third]);
    assert_eq!(last.who(), WhoDecides::Program);
}

/// A guest's old laptop names an earlier place than the entries before it. These are good, and only the last one is passed over.
#[test]
fn good_entries_below_a_bad_one_are_not_passed_over() {
    let mut world = World::new();
    let new_laptop = Person::guest(4, 6, 12).unwrap();
    let old_laptop = Person::guest(5, 6, 11).unwrap();
    let first = world.anna_writes(1);
    let ours = world.noted(&first);
    let write = |world: &mut World, person: &Person| {
        world.people.let_in(person, 0);
        let body = world.log.change(person);
        world.log.add(person, &body).unwrap()
    };
    write(&mut world, &new_laptop);
    let good = world.anna_writes(1);
    let bad = write(&mut world, &old_laptop);
    let last = world.last_good(Some(&ours), &world.head_of(&bad)).unwrap();
    assert_eq!(last.entry.entry(), &good);
    assert_eq!(last.over.len(), 1);
    // The head of the bad one says that the good one was directly before it.
    assert_eq!(last.in_between, InBetween::Nothing);
    assert_eq!(last.who(), WhoDecides::Program);
}

/// This computer stands on entry 1. Anna has written entry 2, and after it there is one that nobody can read. The storage still has its older
/// heads, or it has them no more.
#[test]
fn a_computer_that_does_not_see_all_waits_for_the_others() {
    let mut world = World::new();
    let first = world.anna_writes(1);
    let (behind, second) = (world.noted(&first), world.anna_writes(1));
    let ours = world.noted(&second);
    let third = world.rubbish();
    let head = world.head_of(&third);
    let last = world.last_good(Some(&behind), &head).unwrap();
    assert_eq!(last.entry.entry(), &second);
    assert_eq!(last.who(), WhoDecides::Program);
    world.log.forget_the_older_heads();
    let last = world.last_good(Some(&behind), &head).unwrap();
    assert_eq!(last.entry.entry(), &first);
    assert_eq!(last.who(), WhoDecides::ProgramLater);
    // Nobody came in the time, so it goes back to entry 1. Then Anna's laptop is online again, finds that its entry was passed over, and
    // brings it back.
    let fourth = world.anna_goes_over(&head, &first);
    let from_behind = world
        .walk(&behind, &world.taken(&fourth), |walk| walk.remember())
        .unwrap();
    let over_ours = Refusal::OverOurs {
        number: number(4),
        to: number(1),
        ours: number(2),
    };
    assert_eq!(world.goes_on_to(&ours, &fourth), GoesOn::Refused(over_ours));
    let head = world.head_of(&fourth);
    let last = world.last_good(Some(&ours), &head).unwrap();
    assert_eq!(last.entry.entry(), &second);
    assert_eq!(last.who(), WhoDecides::Program);
    let fifth = world.anna_goes_over(&head, &second);
    for from in [&behind, &from_behind, &ours] {
        assert_eq!(world.goes_on_to(from, &fifth), GoesOn::Yes);
    }
}

/// The server says that it does not have the newest entry. It can say that about good work of Anna's, so no program goes back by itself.
#[test]
fn a_person_decides_about_an_entry_that_is_only_said_to_be_gone() {
    let mut world = World::new();
    let first = world.anna_writes(1);
    let ours = world.noted(&first);
    let second = world.anna_writes(1);
    world.log.lose(&second);
    let last = world.last_good(Some(&ours), &world.head_of(&second));
    assert_eq!(last.unwrap().who(), WhoDecides::Person);
}

#[test]
fn before_the_first_entry_there_is_nothing_to_go_back_to() {
    let mut world = World::new();
    let first = world.rubbish();
    assert_eq!(world.last_good(None, &world.head_of(&first)), None);
}

/// The head points to entry 1 again, under the number 3. Whoever put it there may write, and the storage cannot see it.
#[test]
fn a_head_that_points_to_an_old_entry_is_gone_over() {
    let mut world = World::new();
    let first = world.anna_writes(1);
    let second = world.anna_writes(1);
    let ours = world.noted(&second);
    let head = world.head(3, 0, &first);
    let last = world.last_good(Some(&ours), &head).unwrap();
    assert_eq!(last.entry.entry(), &second);
    // The value of the head says that there was none before it.
    assert_eq!(last.who(), WhoDecides::ProgramLater);
    let fourth = world.anna_goes_over(&head, &second);
    assert_eq!(fourth.number(), number(4));
    assert_eq!(world.goes_on_to(&ours, &fourth), GoesOn::Yes);
    let two_numbers = Refusal::Contradiction(Contradiction::Number {
        head: number(3),
        entry: number(1),
    });
    assert_eq!(last.over[0].why, two_numbers.into());
    // Under the name of an entry 3 the storage has nothing.
    let left_out = world.left_out(&ours, &fourth);
    assert_eq!(left_out[0].why, Unknown::Missing.into());
}

/// Bob names place 9,000 of a team log that has 40 entries. This computer reads on, and the next head of that log says that there is no such
/// place.
#[test]
fn an_invented_place_stops_nobody_after_the_next_head() {
    let mut world = World::new();
    let first = world.anna_writes(1);
    let ours = world.noted(&first);
    world.people.read_only_to(at(4, 40));
    let second = world.bob_writes_with(|body| body.position = at(4, 9_000));
    let not_read_yet = Unknown::NotReadYet {
        entry: second.point,
        list: WhichList::Team,
        place: at(4, 9_000).team_log,
    };
    let time = UnixTime::from_secs;
    let end = |last: u64, signed_at: u64| EndOfList {
        last: at(0, last).team_log,
        signed_at: time(signed_at),
    };
    // As long as the computer has no time by a signature it waits.
    world.waits.heard(&not_read_yet, FirstHad::NotKnown);
    world.people.ends(WhichList::Team, end(40, 2_000));
    assert_eq!(world.look(&second), Err(not_read_yet.into()));
    world.waits.heard(&not_read_yet, FirstHad::At(time(2_000)));
    // A head from before says nothing: Bob could have read a later one.
    for (last, signed_at) in [(40, 1_999), (9_000, 2_600)] {
        world.people.ends(WhichList::Team, end(last, signed_at));
        assert_eq!(world.look(&second), Err(not_read_yet.into()), "{last}");
    }
    // Hearing of it again does not start the time anew.
    world.waits.heard(&not_read_yet, FirstHad::At(time(9_999)));
    world.people.ends(WhichList::Team, end(41, 2_600));
    let invented = refused(world.look(&second));
    assert!(matches!(
        invented,
        Refusal::NoSuchPlace { list: WhichList::Team, member, .. }
            if member == world.bob.author().member
    ));
    let last = world.last_good(Some(&ours), &world.head_of(&second));
    assert_eq!(last.unwrap().who(), WhoDecides::Program);
}

/// The servers burn down. The lists come back as they were at noon, with 6 places in the team log. The log of the files comes back with
/// three entries, and two of them name place 10.
#[test]
fn an_entry_from_before_the_fire_still_counts() {
    let mut world = World::new();
    let first = world.anna_writes_with(|body| body.position = at(4, 6));
    let ours = world.noted(&first);
    world.bob_writes_with(|body| body.position = at(4, 10));
    let third = world.bob_writes_with(|body| body.position = at(4, 10));
    world.people.set_back_to(at(4, 6));
    // Without the signed record of the restore nothing says that the entry was there.
    assert!(matches!(
        refused(world.look(&third)),
        Refusal::LostPlace { .. }
    ));
    world.restores.push(restored_to(SPACE, 1, &third));
    let head = world.head(5, 1, &third);
    let taken = world.look_at(&head).unwrap();
    assert!(matches!(taken, Taken::Restored { .. }));
    let from = taken.entry().clone();
    assert_eq!(world.goes_on(&ours, &from), GoesOn::Yes);
    // From now on a new entry names a place that is there. One with the place that is gone was made afterwards, or never was in the log.
    let after = |world: &mut World, position: Position| {
        world.log.go_back_to(&third);
        let entry = world.bob_writes_with(|body| {
            body.number = number(6);
            body.restore_epoch = RestoreEpoch::new(1);
            body.position = position;
        });
        world.look_at(&world.head(6, 1, &entry))
    };
    let lost = refused(after(&mut world, at(4, 10)));
    assert!(matches!(lost, Refusal::LostPlace { .. }));
    let good = after(&mut world, at(4, 6)).unwrap().entry().clone();
    let from = from.remember();
    for from in [&ours, &from] {
        assert_eq!(world.goes_on(from, &good), GoesOn::Yes);
    }
}

/// The account of a guest was set back to place 10 of its log. The space had an entry that names place 12, and his computer names place 9.
#[test]
fn a_guest_whose_own_account_was_set_back_can_write() {
    let mut world = World::new();
    let before = Person::guest(4, 6, 12).unwrap();
    let after = Person::guest(5, 6, 9).unwrap();
    let first = world.anna_writes(1);
    let first = world.noted(&first);
    let write = |world: &mut World, person: &Person| {
        world.people.let_in(person, 0);
        let body = world.log.change(person);
        world.log.add(person, &body).unwrap()
    };
    let second = write(&mut world, &before);
    let ours = world
        .walk(&first, &world.taken(&second), |walk| walk.remember())
        .unwrap();
    let third = write(&mut world, &after);
    let fell = Refusal::GuestFell {
        number: number(3),
        named: place(6, 9),
        before: place(6, 12),
    };
    assert_eq!(world.goes_on_to(&ours, &third), GoesOn::Refused(fell));
    world.people.a_guests_log_is_set_back_to(6, 10);
    assert_eq!(world.goes_on_to(&ours, &third), GoesOn::Yes);
}

/// Anna does not like what Bob has done, and goes back to the entry before. Nothing is wrong with his entry, so whoever stands on it goes on.
#[test]
fn a_good_entry_that_was_set_back_belongs_to_the_log() {
    let mut world = World::new();
    let first = world.anna_writes(1);
    let away = world.noted(&first);
    let second = world.anna_writes(1);
    let third = world.bob_writes_with(|_| {});
    let ours = world.noted(&third);
    let fourth = world.anna_goes_back_with(&second, |_| {});
    for from in [&away, &ours] {
        assert_eq!(world.goes_on_to(from, &fourth), GoesOn::Yes);
        assert!(world.left_out(from, &fourth).is_empty());
    }
    // Bob's change does not count any more, so nobody compares it with the files. The others are compared, each with the files before it.
    let newest = world.taken(&fourth);
    let compared = |from: &Remembered| {
        world.walk(from, &newest, |walk| {
            let all = walk.to_compare().into_iter();
            all.map(|it| (*it.entry.entry(), it.before))
                .collect::<Vec<_>>()
        })
    };
    let root = |entry: &EntryRef| -> FilesRoot { *world.taken(entry).root() };
    assert_eq!(
        compared(&away),
        [
            (second, FilesBefore::Ours),
            (fourth, FilesBefore::At(root(&third)))
        ]
    );
    assert_eq!(compared(&ours), [(fourth, FilesBefore::Ours)]);
}

/// Bob sets the files back to an entry of his own that lost a race, or says that he goes back to entry 1 and has other files.
#[test]
fn a_set_back_that_does_not_do_what_it_says_is_refused() {
    let mut world = World::new();
    let first = world.anna_writes(1);
    let away = world.noted(&first);
    let beside = world.bob_writes_with(|_| {});
    world.log.go_back_to(&first);
    let third = world.anna_writes(2);
    let ours = world.noted(&third);
    let stranger = world.anna_goes_back_with(&beside, |_| {});
    let not_in_the_log = Refusal::NotInItsHistory {
        number: number(4),
        to: number(2),
    };
    for from in [&away, &ours] {
        let answer = world.goes_on_to(from, &stranger);
        assert_eq!(answer, GoesOn::Refused(not_in_the_log));
    }
    world.log.go_back_to(&third);
    let other_files = world.anna_goes_back_with(&first, |body| {
        body.root = FilesRoot::from_bytes([9; 32]);
    });
    let other_files_than_it_says = Refusal::OtherFiles {
        number: number(4),
        like: number(1),
    };
    for from in [&away, &ours] {
        let answer = world.goes_on_to(from, &other_files);
        assert_eq!(answer, GoesOn::Refused(other_files_than_it_says));
    }
    let last = world.last_good(Some(&ours), &world.head_of(&other_files));
    assert_eq!(last.unwrap().entry.entry(), &third);
}

/// The storage puts Bob's entry 3 behind Anna's entry 2, and Bob names another one before it. No device takes his entry, whether it has read
/// Anna's or not, and the list goes on from hers. The same with a fourth entry on top of his.
#[test]
fn a_head_and_its_entry_name_the_same_one_before() {
    for on_top in [0, 1] {
        let mut world = World::new();
        let first = world.anna_writes(1);
        let away = world.noted(&first);
        let beside = world.bob_writes_with(|_| {});
        world.log.go_back_to(&first);
        let second = world.anna_writes(1);
        let ours = world.noted(&second);
        let mut body = world.log.change(&world.bob);
        body.before = Before::After(beside);
        let third = world.log.add_behind_the_head(&world.bob, &body).unwrap();
        let two = Refusal::Contradiction(Contradiction::Replaced {
            head: Replaced::Head(second.value_hash()),
            entry: Replaced::Head(beside.value_hash()),
        });
        assert_eq!(world.look(&third), Err(two.into()));
        for _ in 0..on_top {
            world.bob_writes_with(|_| {});
        }
        let newest = *world.log.newest().unwrap();
        let head = world.head_of(&newest);
        for from in [&away, &ours] {
            if on_top > 0 {
                assert_eq!(world.goes_on_to(from, &newest), GoesOn::Refused(two));
            }
            let last = world.last_good(Some(from), &head).unwrap();
            assert_eq!(last.entry.entry(), &second, "{on_top}");
            assert!(last.over.iter().all(|it| it.why == two.into()));
            assert_eq!(last.over.len(), 1 + on_top);
            assert_eq!(last.who(), WhoDecides::Program);
        }
        world.anna_goes_over(&head, &second);
        let last = world.bob_writes_with(|_| {});
        for from in [&away, &ours] {
            assert_eq!(world.goes_on_to(from, &last), GoesOn::Yes, "{on_top}");
            let left_out: Vec<EntryRef> = world
                .left_out(from, &last)
                .into_iter()
                .map(|it| it.entry)
                .collect();
            assert_eq!(left_out, [third]);
        }
    }
}

/// A server puts something else into the head beside an entry of Anna. No program sets the files back over her entry by itself.
#[test]
fn a_head_that_names_another_one_before_is_for_a_person() {
    let mut world = World::new();
    let first = world.anna_writes(1);
    let away = world.noted(&first);
    let second = world.anna_writes(1);
    let ours = world.noted(&second);
    let shown = EntryRef {
        replaced: Replaced::Head(first.hash()),
        ..world.anna_writes(1)
    };
    let head = world.head_of(&shown);
    let two = Refusal::Contradiction(Contradiction::Replaced {
        head: Replaced::Head(first.hash()),
        entry: Replaced::Head(second.value_hash()),
    });
    assert_eq!(world.look(&shown), Err(two.into()));
    for from in [&away, &ours] {
        let last = world.last_good(Some(from), &head).unwrap();
        assert_eq!(last.in_between, InBetween::Perhaps);
        assert_eq!(last.who(), WhoDecides::Person);
    }
}

/// Bob sets the files back to entry 2 and gives it another name, another number or another one before it. Each device says that his entry is
/// wrong, and none says it of entry 2.
#[test]
fn a_false_name_for_the_entry_to_go_back_to_is_the_fault_of_the_one_who_goes_back() {
    let other_name = |entry: EntryRef| EntryRef {
        name: EntryName::from_bytes([9; EntryName::LEN]),
        ..entry
    };
    let other_number = |mut entry: EntryRef| {
        entry.point.number = number(1);
        entry
    };
    let other_before = |entry: EntryRef| EntryRef {
        replaced: Replaced::Nothing,
        ..entry
    };
    let ways: [fn(EntryRef) -> EntryRef; 3] = [other_name, other_number, other_before];
    // Entry 3 is a good one, or one that nobody can read, so that only Bob names entry 2.
    for (is_good, change) in [true, false]
        .into_iter()
        .flat_map(|it| ways.map(|way| (it, way)))
    {
        let mut world = World::new();
        let first = world.anna_writes(1);
        let away = world.noted(&first);
        let second = world.anna_writes(1);
        let ours = world.noted(&second);
        if is_good {
            world.anna_writes(1);
        } else {
            world.rubbish();
        }
        let to = change(second);
        let mut body = world.log.back_to(&world.bob, &second).unwrap();
        if let Kind::SetBack { to: named, .. } = &mut body.kind {
            *named = to;
        }
        let fourth = world.log.add(&world.bob, &body).unwrap();
        for from in [&away, &ours] {
            match world.goes_on_to(from, &fourth) {
                GoesOn::Refused(
                    Refusal::NotInItsHistory {
                        number: at,
                        to: named,
                    }
                    | Refusal::OverOurs {
                        number: at,
                        to: named,
                        ..
                    },
                ) => assert_eq!((at, named), (number(4), to.number())),
                // Only Bob says where entry 2 lies, and there is nothing.
                GoesOn::NotKnown(Unknown::Missing) => {
                    assert!(!is_good && to.name != second.name && from == &away);
                }
                other => panic!("{is_good}, {to:?}: {other:?}"),
            }
        }
    }
}

/// This computer had taken Bob's entry 3. Then he was taken out, the new key names entry 2, and Anna's computer has gone back over his entry.
#[test]
fn a_computer_that_stands_on_an_entry_that_was_gone_over_finds_the_common_one() {
    let mut world = World::new();
    let first = world.anna_writes(1);
    let first = world.noted(&first);
    let second = world.anna_writes(1);
    let third = world.bob_writes_with(|body| body.position = at(5, 0));
    let ours = world
        .walk(&first, &world.taken(&third), |walk| walk.remember())
        .unwrap();
    world.bob_is_out_and_the_new_key_names(&second);
    let head = world.head_of(&third);
    let fourth = world.anna_goes_over(&head, &second);
    assert!(matches!(
        world.goes_on_to(&ours, &fourth),
        GoesOn::OursFell(Refusal::NoRightAtTheNewKey { .. })
    ));
    let theirs = world.taken(&fourth);
    let part = world.part(&ours, &theirs).unwrap();
    assert_eq!(part.common.unwrap().entry(), &second);
    assert!(matches!(
        part.ours,
        Ours::Fell(Refusal::NoRightAtTheNewKey { .. })
    ));
    assert_eq!(part.passed_over, None);
}

/// Bob was taken out, and between his last change and now lies an entry that nobody can read. The managers get to see his change, and the space
/// gets its new key.
#[test]
fn a_new_key_can_be_made_with_a_bad_entry_on_the_way() {
    let mut world = World::new();
    let first = world.anna_writes(1);
    let taken = world.noted(&first);
    let by_bob = world.bob_writes_with(|_| {});
    let bad = world.rubbish();
    world.anna_goes_over(&world.head_of(&bad), &by_bob);
    let newest = world.anna_writes(1);
    world.people.take_out(&world.bob, 7);
    let bob = world.bob.author();
    let since = UnixTime::from_secs(1_800_000_100);
    let still = |author: &Author, _: &Position| {
        Read::Known(if *author == bob {
            MayWrite::NoMore { since }
        } else {
            MayWrite::Still
        })
    };
    let newest = world.taken(&newest);
    for taken in [None, Some(&taken)] {
        let found = world
            .in_space(|space| to_name(space, taken, &newest, still, &world.log))
            .unwrap();
        assert_eq!(found.after, UpTo::Entry(newest.entry().point));
        assert_eq!(found.looked_back, LookedBack::ToTheEnd);
        let late: Vec<EntryRef> = found
            .seen_late
            .iter()
            .map(|late| *late.entry.entry())
            .collect();
        assert_eq!(late, [by_bob]);
    }
}

/// Who wrote a version is known past a bad entry too, and a prune keeps what the devices still have to read.
#[test]
fn the_authors_of_versions_are_found_past_a_bad_entry() {
    let mut world = World::new();
    let contract = world.bob.wrote("contract.pdf, Monday");
    let rows = RowList::new([Row::New { now: contract.id }]).unwrap();
    let first = world.log.bring(&world.bob, &rows).unwrap();
    let bad = world.rubbish();
    let third = world.anna_goes_over(&world.head_of(&bad), &first);
    let newest = world.taken(&third);
    let mut origins = Origins::new();
    world.in_space(|space| {
        origins.read_on(&newest, &space, &world.log).unwrap();
        let entry = origins.who_wrote(&contract, &newest, &space, &world.log);
        assert_eq!(entry.unwrap().body().author, world.bob.author());
        let in_use = origins.in_use(&newest, &space, &world.log).unwrap();
        for entry in [first, bad, third] {
            assert!(in_use.contains(&entry.object()), "{}", entry.number());
        }
    });
}

/// A place is more than its number. Bob names one that has the right number and the hash of nothing.
#[test]
fn a_place_with_another_hash_is_invented_at_once() {
    let mut world = World::new();
    world.anna_writes(1);
    let entry = world.bob_writes_with(|body| {
        body.position.space_chain = PlaceInAList {
            hash: place(9, 9).hash,
            ..body.position.space_chain
        };
    });
    assert!(matches!(
        world.look(&entry),
        Err(NotTaken::Refused(Refusal::NoSuchPlace {
            list: WhichList::Members,
            ..
        }))
    ));
}
