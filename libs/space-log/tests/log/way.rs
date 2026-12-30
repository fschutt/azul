//! From the last entry of a device to the newest one, and the place where two histories part.

use azlin_cbor::{decode, encode, Limits, Value};
use azlin_known::Why;
use azlin_seams::{Epoch, Hash48, RestoreEpoch, UnixTime};
use azlin_space_log::testkit::{at, Person};
use azlin_space_log::walk::to_list;
use azlin_space_log::{
    goes_on, part, Body, Checked, Deletions, Entries, EntryRef, GoesOn, KeyChange, Kind, LookBack,
    Next, NotTaken, Ours, Part, Parting, Place, Refusal, Remembered, Sealed, Step, Unknown, UpTo,
    Walk,
};

use crate::world::{number, restored_to, second_key, World, SPACE};

/// The storage lost what this device had after the common entry, and that one is the last entry of the copy.
fn lost(restore: u64) -> Ours {
    Ours::Lost {
        epoch: RestoreEpoch::new(restore),
        deletions: Deletions::Offered,
    }
}

/// The same with an older common entry, so what is gone here comes back.
fn lost_from_further_back(restore: u64) -> Ours {
    Ours::Lost {
        epoch: RestoreEpoch::new(restore),
        deletions: Deletions::NotOffered,
    }
}

impl World {
    fn goes_on(&self, from: &Remembered, to: &Checked) -> GoesOn {
        self.in_space(|space| goes_on(space, from, to, &self.log))
    }

    fn part(&self, ours: &Remembered, theirs: &Checked) -> Result<Part, NotTaken> {
        self.in_space(|space| part(space, ours, theirs, &self.log))
    }

    /// A walk to its end, for what it has read.
    pub fn walk<T>(&self, from: &Remembered, to: &Checked, with: impl FnOnce(&Walk<'_>) -> T) -> T {
        self.in_space(|space| {
            let mut walk = Walk::new(space, from, to);
            while let Step::Open(entry) = walk.step() {
                let opened = self.log.opened(&entry);
                walk.give(opened.as_ref().map(Vec::as_slice));
            }
            with(&walk)
        })
    }

    /// The note of a device that has read the log from this entry back to its beginning, or to the newest checkpoint.
    pub fn noted(&self, newest: &EntryRef) -> Remembered {
        let newest = self.taken(newest);
        self.in_space(|space| {
            let mut look = LookBack::new(space, &newest);
            while let Step::Open(entry) = look.step() {
                let opened = self.log.opened(&entry);
                look.give(opened.as_ref().map(Vec::as_slice));
            }
            look.remember()
        })
    }

    /// What the device writes down when it goes on from where the two part.
    fn note_after_parting(&self, ours: &Remembered, theirs: &Checked) -> Option<Remembered> {
        self.in_space(|space| {
            let mut parting = Parting::new(space, ours, theirs);
            while let Step::Open(entry) = parting.step() {
                let opened = self.log.opened(&entry);
                parting.give(opened.as_ref().map(Vec::as_slice));
            }
            parting.remember()
        })
    }

    /// A guest writes on top of the newest entry, after a hand was put to the change.
    fn guest_writes(&mut self, guest: &Person, change: impl FnOnce(&mut Body)) -> EntryRef {
        self.people.let_in(guest, 0);
        let mut body = self.log.change(guest);
        change(&mut body);
        self.log.add(guest, &body).unwrap()
    }

    /// The newest entry, as a head shows it after so many restores.
    fn newest_after(&self, restores: u64) -> Checked {
        let entry = self.log.newest().unwrap();
        let head = self.head(entry.number().get(), restores, entry);
        self.look_at(&head).unwrap().entry().clone()
    }

    /// Anna writes a checkpoint that lists everything after `start`.
    pub fn anna_writes_a_checkpoint(&mut self, start: &EntryRef) -> EntryRef {
        let newest = self.taken(self.log.newest().unwrap());
        let from = self.taken(start).remember();
        let listed = self.walk(&from, &newest, |walk| to_list(walk.way(), &start.point));
        self.anna_writes_with(|body| body.kind = checkpoint(start, listed))
    }
}

pub fn checkpoint(start: &EntryRef, listed: Vec<Hash48>) -> Kind {
    Kind::Checkpoint {
        start: *start,
        listed,
        origins: Sealed::of(b"which entry brought which version"),
    }
}

#[test]
fn an_entry_goes_on_from_those_in_its_history_and_from_no_other() {
    let mut world = World::new();
    let first = world.anna_writes(1);
    let third = world.anna_writes(2);
    let fifth = world.bob_writes_with(|_| {});
    let last = world.anna_writes(1);
    let to = world.taken(&last);
    for from in [&first, &third, &fifth, &last] {
        let from = world.taken(from).remember();
        assert_eq!(world.goes_on(&from, &to), GoesOn::Yes);
    }
    // Backwards it does not, and neither does one that stands beside it.
    let newest = to.remember();
    assert_eq!(world.goes_on(&newest, &world.taken(&third)), GoesOn::No);
    world.log.go_back_to(&first);
    let beside = world.anna_writes(1);
    let beside = world.taken(&beside).remember();
    assert_eq!(world.goes_on(&beside, &to), GoesOn::No);
}

/// Anna builds on an entry that she should not have taken. Every other device finds it on the way.
#[test]
fn a_wrong_entry_on_the_way_is_refused() {
    let mut world = World::new();
    let first = world.anna_writes(1);
    let body = world.log.change(&world.carl);
    world.log.add(&world.carl, &body).unwrap();
    let last = world.anna_writes(1);
    let from = world.taken(&first).remember();
    let answer = world.goes_on(&from, &world.taken(&last));
    assert!(matches!(answer, GoesOn::Refused(Refusal::NoRight { .. })));
}

#[test]
fn an_entry_on_the_way_that_cannot_be_read_leaves_it_open() {
    let mut world = World::new();
    let first = world.anna_writes(1);
    let lost = world.anna_writes(1);
    let last = world.anna_writes(1);
    let from = world.taken(&first).remember();
    let to = world.taken(&last);
    world.log.lose(&lost);
    assert_eq!(
        world.goes_on(&from, &to),
        GoesOn::NotKnown(Unknown::Missing)
    );
    // A device that has read the member list only up to an earlier place cannot judge what came later.
    let mut world = World::new();
    let first = world.anna_writes(1);
    world.anna_writes_with(|body| body.position = at(6, 0));
    let last = world.anna_writes_with(|body| body.position = at(6, 0));
    let (from, to) = (world.taken(&first).remember(), world.taken(&last));
    world.people.read_only_to(at(5, 0));
    assert_eq!(
        world.goes_on(&from, &to),
        GoesOn::NotKnown(Unknown::Members(Why::NoAnswer))
    );
}

#[test]
fn a_position_never_falls_along_the_log() {
    let mut world = World::new();
    let first = world.anna_writes_with(|body| body.position = at(4, 6));
    let from = world.taken(&first).remember();
    for (place, falls) in [
        (at(4, 6), false),
        (at(5, 6), false),
        (at(3, 7), true),
        (at(5, 5), true),
    ] {
        world.log.go_back_to(&first);
        let second = world.anna_writes_with(|body| body.position = place);
        let answer = world.goes_on(&from, &world.taken(&second));
        if falls {
            assert_eq!(
                answer,
                GoesOn::Refused(Refusal::PositionFell {
                    number: number(2),
                    named: place,
                    before: at(4, 6),
                })
            );
        } else {
            assert_eq!(answer, GoesOn::Yes);
        }
    }
}

/// A checkpoint can be wrong like any other entry. A device that took the entry directly before it finds that out.
#[test]
fn a_checkpoint_is_compared_with_the_entry_that_this_device_took() {
    let mut world = World::new();
    let first = world.anna_writes(1);
    let second = world.anna_writes_with(|body| body.position = at(5, 6));
    let lower = world.anna_writes_with(|body| {
        body.kind = checkpoint(&first, vec![second.hash()]);
        body.position = at(4, 6);
    });
    let from = world.taken(&second).remember();
    assert_eq!(
        world.goes_on(&from, &world.taken(&lower)),
        GoesOn::Refused(Refusal::PositionFell {
            number: number(3),
            named: at(4, 6),
            before: at(5, 6),
        })
    );
}

/// The numbers leave a gap where the restore epoch rises, and nowhere else.
#[test]
fn a_gap_is_allowed_only_where_the_restore_epoch_rises() {
    let mut world = World::new();
    let write = |world: &mut World, at: u64, epoch: u64| {
        let entry = world.anna_writes_with(|body| {
            body.number = number(at);
            body.restore_epoch = RestoreEpoch::new(epoch);
        });
        let head = world.head(at, epoch, &entry);
        (
            entry,
            world.look_at(&head).map(|taken| taken.entry().clone()),
        )
    };
    let first = world.anna_writes(1);
    let from = world.taken(&first).remember();
    world.restores.push(restored_to(SPACE, 1, &first));
    let (fifth, after) = write(&mut world, 5, 1);
    let after = after.unwrap();
    assert_eq!(world.goes_on(&from, &after), GoesOn::Yes);

    // No gap, and the epoch rises.
    world.restores.push(restored_to(SPACE, 2, &fifth));
    let (_, risen) = write(&mut world, 6, 2);
    assert_eq!(
        world.goes_on(&after.remember(), &risen.unwrap()),
        GoesOn::Refused(Refusal::Numbers {
            before: 5,
            number: number(6),
        })
    );

    // A second gap in the same epoch. This device has the notice of the next restore only, so entry 9 alone looks like the first one after
    // restore 1.
    world.log.go_back_to(&fifth);
    let (ninth, _) = write(&mut world, 9, 1);
    world.restores = vec![restored_to(SPACE, 2, &ninth)];
    let (_, newest) = write(&mut world, 12, 2);
    assert_eq!(
        world.goes_on(&after.remember(), &newest.unwrap()),
        GoesOn::Refused(Refusal::Numbers {
            before: 5,
            number: number(9),
        })
    );
}

/// A guest writes with a device that his own account has taken out, and names an old place of that account's log.
#[test]
fn a_guest_cannot_go_back_in_the_log_of_his_own_account() {
    let mut world = World::new();
    let new_laptop = Person::guest(4, 6, 12).unwrap();
    let old_laptop = Person::guest(5, 6, 11).unwrap();
    let of_another_account = Person::guest(6, 7, 3).unwrap();
    let first = world.anna_writes(1);
    let from = world.taken(&first).remember();
    let write = |world: &mut World, person: &Person| {
        world.people.let_in(person, 0);
        let body = world.log.change(person);
        world.log.add(person, &body).unwrap()
    };
    let by_the_new = write(&mut world, &new_laptop);
    write(&mut world, &of_another_account);
    let by_the_old = write(&mut world, &old_laptop);
    let fell = GoesOn::Refused(Refusal::GuestFell {
        number: number(4),
        named: azlin_seams::ChainSeq::new(11),
        before: azlin_seams::ChainSeq::new(12),
    });
    // On the way of one walk.
    assert_eq!(world.goes_on(&from, &world.taken(&by_the_old)), fell);
    // And after the device has written down that it saw place 12, also when Anna wrote in between.
    let note = world
        .walk(&from, &world.taken(&by_the_new), |walk| walk.remember())
        .unwrap();
    world.log.go_back_to(&by_the_new);
    let by_anna = world.anna_writes(1);
    let note = world
        .walk(&note, &world.taken(&by_anna), |walk| walk.remember())
        .unwrap();
    let by_the_old = write(&mut world, &old_laptop);
    assert_eq!(world.goes_on(&note, &world.taken(&by_the_old)), fell);
}

/// 120 entries with a checkpoint after every 20. A device that was away since entry 7 opens the six checkpoints and the few entries after
/// the last one.
#[test]
fn a_device_that_was_away_reads_checkpoints_and_not_every_entry() {
    let mut world = World::new();
    let mut start = world.anna_writes(1);
    let mut seventh = None;
    let mut inside = None;
    for round in 0..6 {
        world.anna_writes(6);
        if round == 0 {
            seventh = world.log.newest().copied();
        }
        inside = world.log.newest().copied();
        world.anna_writes(13);
        start = world.anna_writes_a_checkpoint(&start);
    }
    let last = world.anna_writes(3);
    let from = world.taken(&seventh.unwrap()).remember();
    let to = world.taken(&last);
    let before = world.log.opened_so_far();
    assert_eq!(world.goes_on(&from, &to), GoesOn::Yes);
    // `to` is there already. The two entries before it and six checkpoints are read, out of 124.
    assert_eq!(world.log.opened_so_far() - before, 2 + 6);
    // One that is in no list is not found, and that takes no more.
    let before_seventh = world.taken(&seventh.unwrap());
    let (number, before) = (before_seventh.body().number, before_seventh.body().before);
    let beside = world.anna_writes_with(|body| {
        body.number = number;
        body.before = before;
    });
    let beside = world.taken(&beside).remember();
    let before = world.log.opened_so_far();
    assert_eq!(world.goes_on(&beside, &to), GoesOn::No);
    assert_eq!(world.log.opened_so_far() - before, 2 + 6);
    // A device finds its own entry behind a checkpoint too, when the answer to it got lost.
    let inside = inside.unwrap().point;
    assert!(world.walk(&from, &to, |walk| walk.has(&inside)));
    assert!(!world.walk(&from, &to, |walk| walk.has(&beside.entry().point)));
}

/// A computer has not heard that Bob was taken out, and a server gives it an entry of his that takes a file away. Then the new key comes.
#[test]
fn a_device_that_took_a_false_entry_goes_on_from_the_last_true_one() {
    let mut world = World::new();
    let named = world.anna_writes(3);
    let with_the_file = *world.taken(&named).root();
    let false_one = world.bob_writes_with(|body| body.position = at(5, 0));
    let ours = world.taken(&false_one).remember();
    // The person goes on working on top of it: Anna's computer signs, and she may write.
    let on_top = world.anna_writes_with(|body| body.position = at(5, 0));
    let ours_on_top = world.taken(&on_top).remember();
    // The true history.
    world.log.go_back_to(&named);
    let true_one = world.anna_writes(2);
    world.bob_is_out_and_the_new_key_names(&named);
    let theirs = world.taken(&true_one);
    assert!(matches!(
        world.goes_on(&ours, &theirs),
        GoesOn::OursFell(Refusal::NoRightAtTheNewKey { .. })
    ));
    // Her own entry has a true author. What lies under it is found by the second question.
    assert_eq!(world.goes_on(&ours_on_top, &theirs), GoesOn::No);
    for ours in [ours, ours_on_top] {
        let part = world.part(&ours, &theirs).unwrap();
        let common = part.common.unwrap();
        assert_eq!(common.entry(), &named);
        assert_eq!(*common.root(), with_the_file);
        assert!(matches!(
            part.ours,
            Ours::Fell(Refusal::NoRightAtTheNewKey { .. })
        ));
    }
}

/// The false entry stands below the one that the new key names. Its author may be anybody: the manager has signed which history is the true
/// one.
#[test]
fn an_entry_beside_the_history_that_a_manager_named_falls() {
    let mut world = World::new();
    let first = world.anna_writes(1);
    let beside = world.anna_writes(1);
    let ours = world.taken(&beside).remember();
    world.log.go_back_to(&first);
    let named = world.anna_writes(3);
    let theirs = world.taken(&named);
    // Without a word of a manager two histories are two histories.
    assert_eq!(world.goes_on(&ours, &theirs), GoesOn::No);
    assert_eq!(world.part(&ours, &theirs).unwrap().ours, Ours::Count);
    world.people.new_key(second_key(UpTo::Entry(named.point)));
    let fell = Refusal::OtherHistory { number: number(2) };
    assert_eq!(world.goes_on(&ours, &theirs), GoesOn::OursFell(fell));
    let part = world.part(&ours, &theirs).unwrap();
    assert_eq!(part.common.unwrap().entry(), &first);
    assert_eq!(part.ours, Ours::Fell(fell));
    // In a shared folder two entries can follow the same one, and the one beside the named one is as good.
    world.place = Place::AtTheSameTime;
    assert_eq!(world.goes_on(&ours, &theirs), GoesOn::No);
    assert_eq!(world.part(&ours, &theirs).unwrap().ours, Ours::Count);
}

/// The entries of this device count up to this one, and what came later is Bob's or was built on that.
fn counts_up_to(part: &Part, newest: &EntryRef) -> bool {
    match part.ours {
        Ours::CountUpTo { last, why } => {
            last == newest.point && matches!(why, Refusal::NoRightAtTheNewKey { .. })
        }
        _ => false,
    }
}

/// This computer has Anna's entries 2 and 3. Bob is taken out, and a server gives it an entry 4 of his. Then the server shows everybody
/// entry 1 again, or another history after it. The 4 falls with the new key, and Anna's two are missed all the same.
#[test]
fn a_false_entry_does_not_hide_that_good_ones_are_gone() {
    let mut world = World::new();
    let first = world.anna_writes(1);
    let good = world.anna_writes(2);
    let false_one = world.bob_writes_with(|body| body.position = at(5, 0));
    let on_top = world.anna_writes_with(|body| body.position = at(5, 0));
    let notes = [world.noted(&false_one), world.noted(&on_top)];
    world.log.go_back_to(&first);
    let others = world.anna_writes(4);
    world.bob_is_out_and_the_new_key_names(&first);
    for ours in &notes {
        for theirs in [&first, &others] {
            let part = world.part(ours, &world.taken(theirs)).unwrap();
            assert!(counts_up_to(&part, &good), "{:?}", part.ours);
            assert_eq!(part.common.unwrap().entry(), &first);
        }
    }
    // A manager has looked at both, and his next key names the one that the storage has.
    world.people.new_key(KeyChange {
        epoch: Epoch::new(3).unwrap(),
        at: at(9, 0),
        after: UpTo::Entry(others.point),
    });
    for ours in &notes {
        let part = world.part(ours, &world.taken(&others)).unwrap();
        let fell = Refusal::OtherHistory { number: number(2) };
        assert_eq!(part.ours, Ours::Fell(fell));
    }
}

/// Anna's entry 2 is in the list of Bob's checkpoint, so this computer takes it. The entry before the checkpoint is another 2, which is
/// Bob's too. So nobody who goes back from the checkpoint comes past Anna's.
#[test]
fn a_false_checkpoint_does_not_lead_past_the_good_ones() {
    let mut world = World::new();
    let first = world.anna_writes(1);
    let good = world.anna_writes(1);
    let note = world.noted(&good);
    world.log.go_back_to(&first);
    let beside = world.bob_writes_with(|body| body.position = at(5, 0));
    let false_one = world.bob_writes_with(|body| {
        body.position = at(5, 0);
        body.kind = checkpoint(&first, vec![good.hash(), beside.hash()]);
    });
    let false_one = world.taken(&false_one);
    assert_eq!(world.goes_on(&note, &false_one), GoesOn::Yes);
    let ours = world.walk(&note, &false_one, |walk| walk.remember());
    let ours = ours.unwrap();
    world.bob_is_out_and_the_new_key_names(&first);
    let part = world.part(&ours, &world.taken(&first)).unwrap();
    assert!(counts_up_to(&part, &good), "{:?}", part.ours);
}

/// A manager has named entry 2, and Anna has written a 3 on top of it. Bob's checkpoint lists a 2 and a 3 of his own beside them. His fall,
/// and that is no reason why hers should.
#[test]
fn a_false_entry_beside_the_named_one_takes_no_good_one_with_it() {
    let mut world = World::new();
    let first = world.anna_writes(1);
    let named = world.anna_writes(1);
    let good = world.anna_writes(1);
    let note = world.noted(&good);
    // On the way back his 2 comes before the named one.
    let beside = (1..).map(|second| {
        world.log.go_back_to(&first);
        world.bob_writes_with(|body| {
            body.position = at(5, 0);
            body.made_at = UnixTime::from_secs(second);
        })
    });
    let beside = beside
        .take(100)
        .find(|beside| beside.point > named.point)
        .unwrap();
    let on_top = world.bob_writes_with(|body| body.position = at(5, 0));
    let listed = [&named, &good, &beside, &on_top].map(EntryRef::hash);
    let false_one = world.bob_writes_with(|body| {
        body.position = at(5, 0);
        body.kind = checkpoint(&first, listed.to_vec());
    });
    let false_one = world.taken(&false_one);
    let ours = world.walk(&note, &false_one, |walk| walk.remember());
    let ours = ours.unwrap();
    world.bob_is_out_and_the_new_key_names(&named);
    let part = world.part(&ours, &world.taken(&named)).unwrap();
    // The reason is that of the oldest false one. His 2 has the number of the named entry and is another.
    let up_to_hers = Ours::CountUpTo {
        last: good.point,
        why: Refusal::OtherHistory { number: number(2) },
    };
    assert_eq!(part.ours, up_to_hers, "and his 3 is {on_top:?}");
    assert_eq!(part.common.unwrap().entry(), &named);
}

/// What a computer has after Bob's checkpoint, and what the storage shows.
struct Misled {
    first: EntryRef,
    /// Anna's entry 2. The computer has read it.
    good: EntryRef,
    /// The entry before the one that the storage shows.
    another_second: EntryRef,
    /// The storage shows this one. The computer knows it from Bob's list alone.
    shown: EntryRef,
    ours: Remembered,
}

/// The server has shown Anna's two computers two histories. On one of them she wrote a 2, on the other one another 2 and a 3. Bob makes a
/// checkpoint that lists the first 2 and then the 3, as if they were one history.
fn misled_by_a_list(world: &mut World) -> Misled {
    let first = world.anna_writes(1);
    let good = world.anna_writes(1);
    let note = world.noted(&good);
    world.log.go_back_to(&first);
    let another_second = world.anna_writes(1);
    let shown = world.anna_writes(1);
    let false_one = world.bob_writes_with(|body| {
        body.position = at(5, 0);
        body.kind = checkpoint(&first, vec![good.hash(), shown.hash()]);
    });
    let false_one = world.taken(&false_one);
    let ours = world.walk(&note, &false_one, |walk| walk.remember());
    Misled {
        first,
        good,
        another_second,
        shown,
        ours: ours.unwrap(),
    }
}

/// Bob's checkpoint names the entry 3 that the storage shows as the one before it. This computer has never read that 3, and its own 2 is
/// not in that history.
#[test]
fn the_word_of_a_false_entry_does_not_make_an_entry_the_common_one() {
    let mut world = World::new();
    let misled = misled_by_a_list(&mut world);
    world.bob_is_out_and_the_new_key_names(&misled.first);
    let theirs = world.taken(&misled.shown);
    let part = world.part(&misled.ours, &theirs).unwrap();
    assert!(counts_up_to(&part, &misled.good), "{:?}", part.ours);
    assert_eq!(part.common.unwrap().entry(), &misled.first);
    // Then a manager looks at both and names the one of the storage. The common entry is the same: the computer still has not read the 3.
    world.people.new_key(KeyChange {
        epoch: Epoch::new(3).unwrap(),
        at: at(9, 0),
        after: UpTo::Entry(misled.shown.point),
    });
    let part = world.part(&misled.ours, &theirs).unwrap();
    let fell = Refusal::OtherHistory { number: number(2) };
    assert_eq!(part.ours, Ours::Fell(fell));
    assert_eq!(part.common.unwrap().entry(), &misled.first);
}

/// The same, and the operator sets the storage back to that 3. If it counted as the one that both have, the program would take the files of
/// both its entries for deleted here.
#[test]
fn the_list_of_a_checkpoint_does_not_make_the_end_of_a_copy_the_common_entry() {
    let mut world = World::new();
    let misled = misled_by_a_list(&mut world);
    world.restores.push(restored_to(SPACE, 1, &misled.shown));
    let epoch = RestoreEpoch::new(1);
    let set_back = world.look_at(&world.head(6, 1, &misled.shown));
    let set_back = set_back.unwrap().entry().clone();
    // Later somebody sums up, and the 3 is in a list there as well.
    world.log.go_back_to(&misled.shown);
    let listed = vec![misled.another_second.hash(), misled.shown.hash()];
    world.anna_writes_with(|body| {
        body.number = number(7);
        body.restore_epoch = epoch;
        body.kind = checkpoint(&misled.first, listed);
    });
    for theirs in [set_back, world.newest_after(1)] {
        let part = world.part(&misled.ours, &theirs).unwrap();
        let on_another = Ours::OnAnotherHistory {
            epoch,
            set_back_to: misled.shown.point,
        };
        assert_eq!(part.ours, on_another);
        assert_eq!(part.common.unwrap().entry(), &misled.first);
    }
}

#[test]
fn the_common_entry_is_found_behind_a_checkpoint_and_when_there_is_nothing_new() {
    let mut world = World::new();
    let first = world.anna_writes(1);
    let common = world.anna_writes(5);
    let beside = world.anna_writes(2);
    let ours = world.taken(&beside).remember();
    world.log.go_back_to(&common);
    world.anna_writes(4);
    let checkpoint = world.anna_writes_a_checkpoint(&first);
    let last = world.anna_writes(1);
    let found = |world: &World, ours: &Remembered, theirs: &EntryRef| {
        let part = world.part(ours, &world.taken(theirs)).unwrap();
        *part.common.unwrap().entry()
    };
    assert_eq!(found(&world, &ours, &last), common);
    assert_eq!(found(&world, &ours, &checkpoint), common);
    // Ours is the newest one, and the storage shows one that it goes on from.
    assert_eq!(found(&world, &ours, &common), common);
    assert_eq!(found(&world, &ours, &beside), beside);
}

/// The server burnt down on Friday, and the copy is of Thursday. The team log stood at 10 and stands at 6 now. Anna's computer has taken an
/// entry that names place 10, and later there will be another entry at that place. So the lists say nothing about it.
#[test]
fn a_device_that_was_ahead_goes_on_after_a_restore_of_the_lists() {
    let mut world = World::new();
    let first = world.anna_writes_with(|body| body.position = at(4, 6));
    let in_the_copy = world.anna_writes_with(|body| body.position = at(4, 6));
    world.bob_writes_with(|body| body.position = at(5, 9));
    let ahead = world.anna_writes_with(|body| body.position = at(5, 10));
    let ours = world.noted(&ahead);
    let of_thursday = world.taken(&in_the_copy).remember();
    world.log.lose(&ahead);
    world.restores.push(restored_to(SPACE, 1, &in_the_copy));
    world.people.read_only_to(at(4, 6));

    let epoch = RestoreEpoch::new(1);
    let goes_on_from = |world: &World, theirs: &Checked, common: &EntryRef| {
        let set_back = GoesOn::SetBack { epoch };
        assert_eq!(world.goes_on(&ours, theirs), set_back);
        let part = world.part(&ours, theirs).unwrap();
        assert_eq!(part.common.unwrap().entry(), common);
        assert_eq!(part.ours, lost(1));
        // A computer that was away since Thursday does not notice anything.
        assert_eq!(world.goes_on(&of_thursday, theirs), GoesOn::Yes);
    };
    let taken = |world: &World, number: u64, entry: &EntryRef| {
        let head = world.head(number, 1, entry);
        world.look_at(&head).unwrap().entry().clone()
    };
    let write = |world: &mut World, number: u64, kind: Option<Kind>| {
        let entry = world.bob_writes_with(|body| {
            body.number = self::number(number);
            body.restore_epoch = epoch;
            body.position = at(4, 6);
            if let Some(kind) = kind {
                body.kind = kind;
            }
        });
        taken(world, number, &entry)
    };
    // The head stands under number 5 now, at the entry of the copy.
    let set_back = taken(&world, 5, &in_the_copy);
    goes_on_from(&world, &set_back, &in_the_copy);
    // Then somebody writes, and somebody sums up. The list of the checkpoint has the entry of the copy, and the note says where it lies.
    world.log.go_back_to(&in_the_copy);
    let after = write(&mut world, 6, None);
    goes_on_from(&world, &after, &in_the_copy);
    let listed = vec![in_the_copy.hash(), after.entry().hash()];
    let summed_up = write(&mut world, 7, Some(checkpoint(&first, listed)));
    goes_on_from(&world, &summed_up, &in_the_copy);
}

/// Restore 1 brings a copy with two entries, and restore 2 a better one with three. The third entry was lost once and is there again.
#[test]
fn an_entry_that_a_second_restore_brings_back_is_not_lost() {
    let mut world = World::new();
    let second = world.anna_writes(2);
    let third = world.anna_writes(1);
    let ours = world.taken(&third).remember();
    world.restores.push(restored_to(SPACE, 1, &second));
    let head = world.head(4, 1, &second);
    let after_the_first = world.look_at(&head).unwrap().entry().clone();
    assert_eq!(
        world.goes_on(&ours, &after_the_first),
        GoesOn::SetBack {
            epoch: RestoreEpoch::new(1),
        }
    );
    world.restores.push(restored_to(SPACE, 2, &third));
    let head = world.head(5, 2, &third);
    let after_the_second = world.look_at(&head).unwrap().entry().clone();
    assert_eq!(world.goes_on(&ours, &after_the_second), GoesOn::Yes);
}

/// Restore 1 goes back to entry 2, and this computer writes entry 5 on top of that. Restore 2 brings a better copy with three entries. Entry
/// 3 was never on this computer. If it counted as the one that both have, the program would miss its files here, take them for deleted, and
/// delete again what restore 2 has brought back.
#[test]
fn after_two_restores_both_have_only_what_this_device_had() {
    let mut world = World::new();
    let second = world.anna_writes(2);
    let ours = world.noted(&second);
    let third = world.anna_writes(1);
    world.restores.push(restored_to(SPACE, 1, &second));
    world.log.go_back_to(&second);
    let write = |world: &mut World, at: u64, epoch: u64| {
        let entry = world.anna_writes_with(|body| {
            body.number = number(at);
            body.restore_epoch = RestoreEpoch::new(epoch);
        });
        let head = world.head(at, epoch, &entry);
        world.look_at(&head).unwrap().entry().clone()
    };
    let on_top = write(&mut world, 5, 1);
    let ours = world.walk(&ours, &on_top, |walk| walk.remember()).unwrap();
    world.log.lose(ours.entry());
    world.restores.push(restored_to(SPACE, 2, &third));
    let head = world.head(6, 2, &third);
    let set_back = world.look_at(&head).unwrap().entry().clone();
    world.log.go_back_to(&third);
    let after = write(&mut world, 7, 2);

    let epoch = RestoreEpoch::new(2);
    for theirs in [&set_back, &after] {
        assert_eq!(world.goes_on(&ours, theirs), GoesOn::SetBack { epoch });
        let part = world.part(&ours, theirs).unwrap();
        assert_eq!(part.common.unwrap().entry(), &second);
        assert_eq!(part.ours, lost_from_further_back(2));
    }
    // The hashes say it, so the notice of restore 1 is not needed for that.
    world.restores = vec![restored_to(SPACE, 2, &third)];
    for theirs in [&set_back, &after] {
        let part = world.part(&ours, theirs).unwrap();
        assert_eq!(part.common.unwrap().entry(), &second);
        assert_eq!(part.ours, lost_from_further_back(2));
    }
}

/// This computer had entries 3 and 4 and lost them with restore 1. It has given up their files and written entry 6. Restore 2 brings a
/// better copy with entries 3 and 4. When the note still had their hashes, entry 4 would be the common one, and the program would take the
/// files of both for deleted.
#[test]
fn what_a_restore_took_away_is_not_in_the_note_any_more() {
    let mut world = World::new();
    let second = world.anna_writes(2);
    let fourth = world.anna_writes(2);
    let ours = world.noted(&fourth);
    world.restores.push(restored_to(SPACE, 1, &second));
    world.log.go_back_to(&second);
    let write = |world: &mut World, at: u64, epoch: u64| {
        world.anna_writes_with(|body| {
            body.number = number(at);
            body.restore_epoch = RestoreEpoch::new(epoch);
        });
        world.newest_after(epoch)
    };
    let sixth = write(&mut world, 6, 1);
    let ours = world.note_after_parting(&ours, &sixth).unwrap();
    assert_eq!(ours.entry(), sixth.entry());
    world.restores.push(restored_to(SPACE, 2, &fourth));
    world.log.go_back_to(&fourth);
    let theirs = write(&mut world, 8, 2);
    let part = world.part(&ours, &theirs).unwrap();
    assert_eq!(part.common.unwrap().entry(), &second);
    assert_eq!(part.ours, lost_from_further_back(2));
}

/// Of the entries that a device has come past only these are left in its note. That is how the note of a long history looks.
fn thinned_out(note: &Remembered, left: &[u64]) -> Remembered {
    let mut value = decode(&note.to_bytes(), &Limits::OBJECT).unwrap();
    let Value::Array(parts) = &mut value else {
        panic!("a note is a list");
    };
    let Some(Value::Array(history)) = parts.last_mut() else {
        panic!("the history is the last part of a note");
    };
    let before = history.len();
    history.retain(|it| {
        let number = it.as_array().and_then(|it| it.get(2)?.as_uint());
        number.is_some_and(|number| left.contains(&number))
    });
    assert!(history.len() == left.len() && left.len() < before);
    Remembered::from_bytes(&encode(&value, &Limits::OBJECT).unwrap()).unwrap()
}

/// A server shows this computer the entries 4 to 8, and all others another 4 and 5. Each of the two histories is sound. The operator sets the
/// storage back to the entry 5 that the others have. By its number this computer had an entry 5 too.
#[test]
fn after_a_false_history_the_common_entry_is_the_last_true_one() {
    let mut world = World::new();
    let first = world.anna_writes(1);
    let third = world.anna_writes(2);
    let false_one = world.anna_writes(5);
    let ours = world.noted(&false_one);
    world.log.go_back_to(&third);
    let fifth = world.anna_writes(2);
    world.restores.push(restored_to(SPACE, 1, &fifth));
    let epoch = RestoreEpoch::new(1);
    world.anna_writes_with(|body| {
        body.number = number(10);
        body.restore_epoch = epoch;
    });
    let theirs = world.newest_after(1);
    assert_eq!(world.goes_on(&ours, &theirs), GoesOn::SetBack { epoch });
    let misled = Ours::OnAnotherHistory {
        epoch,
        set_back_to: fifth.point,
    };
    let part = world.part(&ours, &theirs).unwrap();
    assert_eq!(part.common.unwrap().entry(), &third);
    assert_eq!(part.ours, misled);
    // One false entry in the note is enough, also when the note has a gap around the end of the copy.
    let ours = thinned_out(&ours, &[1, 4, 8]);
    let part = world.part(&ours, &theirs).unwrap();
    assert_eq!(part.common.unwrap().entry(), &first);
    assert_eq!(part.ours, misled);
}

/// The false history has no more entries than the copy, so by its number the entry of this computer could be in there. It named a place of
/// the lists that they do not have any more. What the operator has signed is enough to go on.
#[test]
fn a_false_history_that_is_shorter_than_the_copy_ends_with_the_restore_too() {
    for false_ones in [1, 2] {
        let mut world = World::new();
        let first = world.anna_writes_with(|body| body.position = at(4, 6));
        for _ in 0..false_ones {
            world.anna_writes_with(|body| body.position = at(5, 10));
        }
        let ours = world.noted(world.log.newest().unwrap());
        world.log.go_back_to(&first);
        let mut write = |entry: u64, restores: u64| {
            world.anna_writes_with(|body| {
                body.number = number(entry);
                body.restore_epoch = RestoreEpoch::new(restores);
                body.position = at(4, 6);
            })
        };
        write(2, 0);
        let end = write(3, 0);
        write(8, 1);
        world.restores.push(restored_to(SPACE, 1, &end));
        world.people.read_only_to(at(4, 6));
        let theirs = world.newest_after(1);
        let epoch = RestoreEpoch::new(1);
        let set_back = GoesOn::SetBack { epoch };
        assert_eq!(world.goes_on(&ours, &theirs), set_back, "{false_ones}");
        let part = world.part(&ours, &theirs).unwrap();
        assert_eq!(part.common.unwrap().entry(), &first);
        let misled = Ours::OnAnotherHistory {
            epoch,
            set_back_to: end.point,
        };
        assert_eq!(part.ours, misled, "{false_ones}");
    }
}

/// Restore 1 went back to entry 2, which all have. Restore 2 brings a better copy with the true entries 3 and 4, and this computer had been
/// shown false ones. By the first copy alone nothing would be wrong here.
#[test]
fn of_two_copies_the_better_one_tells_that_the_history_was_false() {
    let mut world = World::new();
    let second = world.anna_writes(2);
    world.anna_writes(3);
    let ours = world.noted(world.log.newest().unwrap());
    world.log.go_back_to(&second);
    let fourth = world.anna_writes(2);
    world.anna_writes_with(|body| {
        body.number = number(9);
        body.restore_epoch = RestoreEpoch::new(2);
    });
    world.restores.push(restored_to(SPACE, 1, &second));
    world.restores.push(restored_to(SPACE, 2, &fourth));
    let part = world.part(&ours, &world.newest_after(2)).unwrap();
    assert_eq!(part.common.unwrap().entry(), &second);
    let misled = Ours::OnAnotherHistory {
        epoch: RestoreEpoch::new(2),
        set_back_to: fourth.point,
    };
    assert_eq!(part.ours, misled);
}

#[test]
fn below_the_kept_hashes_the_common_entry_is_older_and_never_newer() {
    let mut world = World::new();
    let first = world.anna_writes(1);
    let fourth = world.anna_writes(3);
    let fifth = world.anna_writes(1);
    let ninth = world.anna_writes(4);
    let ours = world.noted(&ninth);
    world.restores.push(restored_to(SPACE, 1, &fifth));
    let head = world.head(11, 1, &fifth);
    let theirs = world.look_at(&head).unwrap().entry().clone();
    let part = world.part(&ours, &theirs).unwrap();
    assert_eq!(part.common.unwrap().entry(), &fifth);
    assert_eq!(part.ours, lost(1));
    // From an older entry on nobody can say that a file which is gone here was deleted after it.
    for (left, common) in [(&[1, 4, 6, 9][..], &fourth), (&[1, 9][..], &first)] {
        let part = world.part(&thinned_out(&ours, left), &theirs).unwrap();
        assert_eq!(part.common.unwrap().entry(), common);
        assert_eq!(part.ours, lost_from_further_back(1));
    }
    let part = world.part(&thinned_out(&ours, &[9]), &theirs).unwrap();
    assert_eq!(part.common, None);
    assert_eq!(part.ours, lost_from_further_back(1));
}

/// A checkpoint after the restore lists entries 2 to 5, and a prune has deleted 4 and 5. Their hashes are in the note, and nobody can read
/// their files any more.
#[test]
fn an_entry_that_a_prune_has_deleted_is_passed_over() {
    let mut world = World::new();
    let first = world.anna_writes(1);
    let entries: Vec<EntryRef> = (2..=6).map(|_| world.anna_writes(1)).collect();
    let [_, third, fourth, fifth, sixth] = entries[..] else {
        panic!("five entries");
    };
    let ours = world.noted(&sixth);
    world.restores.push(restored_to(SPACE, 1, &fifth));
    world.log.go_back_to(&fifth);
    let listed = entries[..4].iter().map(EntryRef::hash).collect();
    let epoch = RestoreEpoch::new(1);
    world.anna_writes_with(|body| {
        body.number = number(8);
        body.restore_epoch = epoch;
        body.kind = checkpoint(&first, listed);
    });
    let theirs = world.newest_after(1);
    world.log.lose(&fourth);
    world.log.lose(&fifth);
    let part = world.part(&ours, &theirs).unwrap();
    assert_eq!(part.common.unwrap().entry(), &third);
    assert_eq!(part.ours, lost_from_further_back(1));
}

/// Two histories without a restore. The checkpoint of the storage lists the last entry that both have, and a prune has deleted that one.
#[test]
fn without_a_restore_a_deleted_entry_is_passed_over_too() {
    let mut world = World::new();
    let first = world.anna_writes(1);
    let third = world.anna_writes(2);
    let fourth = world.anna_writes(1);
    let beside = world.anna_writes(1);
    let ours = world.noted(&beside);
    world.log.go_back_to(&fourth);
    world.anna_writes(1);
    let summed_up = world.anna_writes_a_checkpoint(&first);
    world.log.lose(&fourth);
    let part = world.part(&ours, &world.taken(&summed_up)).unwrap();
    assert_eq!(part.common.unwrap().entry(), &third);
    assert_eq!(part.ours, Ours::Count);
}

/// A computer comes into the space at entry 6 and reads back to the checkpoint before it. Then the storage is set back to entry 3, which only
/// stands in the list of that checkpoint.
#[test]
fn a_new_device_reads_back_to_the_newest_checkpoint() {
    let mut world = World::new();
    let first = world.anna_writes(1);
    let third = world.anna_writes(2);
    world.anna_writes_a_checkpoint(&first);
    let fifth = world.anna_writes(1);
    let sixth = world.anna_writes(1);
    let before = world.log.opened_so_far();
    let filled = world.noted(&sixth);
    // The entry itself, the one before it and the checkpoint.
    assert_eq!(world.log.opened_so_far() - before, 3);
    let bare = world.taken(&sixth).remember();
    let sixth = world.taken(&sixth);

    world.restores.push(restored_to(SPACE, 1, &third));
    let head = world.head(8, 1, &third);
    let theirs = world.look_at(&head).unwrap().entry().clone();
    // It has read entry 1 and not entry 3. All the same nobody has shown it anything false.
    let part = world.part(&filled, &theirs).unwrap();
    assert_eq!(part.common.unwrap().entry(), &third);
    assert_eq!(part.ours, lost(1));
    assert_eq!(world.part(&bare, &theirs).unwrap().common, None);
    // An entry on the way that is gone ends it. That is no reason to refuse anything.
    world.log.lose(&fifth);
    let shorter = world.in_space(|space| {
        let mut look = LookBack::new(space, &sixth);
        look.give(world.log.opened(&fifth).as_ref().map(Vec::as_slice));
        assert!(matches!(look.step(), Step::Done(())));
        look.remember()
    });
    assert_eq!(shorter, bare);
}

/// The storage was set back to entry 3. A member and a hacked server show a history that leaves out entries 2 and 3, and hide the place
/// where it does behind a checkpoint. The restore was real, and it is no reason for this.
#[test]
fn a_restore_is_no_reason_for_a_history_that_does_not_go_on_from_it() {
    let mut world = World::new();
    let first = world.anna_writes(1);
    let third = world.anna_writes(2);
    let fifth = world.anna_writes(2);
    let ours = world.taken(&fifth).remember();
    let stands_on_the_first = world.taken(&first).remember();
    world.restores.push(restored_to(SPACE, 1, &third));
    world.log.go_back_to(&first);
    let write = |world: &mut World, at: u64, kind: Option<Kind>| {
        world.anna_writes_with(|body| {
            body.number = number(at);
            body.restore_epoch = RestoreEpoch::new(1);
            if let Some(kind) = kind {
                body.kind = kind;
            }
        })
    };
    let false_one = write(&mut world, 8, None);
    write(
        &mut world,
        9,
        Some(checkpoint(&first, vec![false_one.hash()])),
    );
    let theirs = world.newest_after(1);
    assert_eq!(world.goes_on(&ours, &theirs), GoesOn::No);
    // The list of the checkpoint leaves out the entry that the signed restore names. A computer that stands on entry 1 sees that too.
    let left_out = Refusal::NotOnTheRestored {
        number: number(9),
        epoch: RestoreEpoch::new(1),
        set_back_to: UpTo::Entry(third.point),
    };
    assert_eq!(world.part(&ours, &theirs), Err(left_out.into()));
    assert_eq!(
        world.goes_on(&stands_on_the_first, &theirs),
        GoesOn::Refused(left_out)
    );
}

/// The same with two restores. The list has the entry that the second one names, and leaves out the one of the first. For what lies in
/// between there is only the word of the one who made the checkpoint, so the computer on entry 5 finds another history than its own.
#[test]
fn a_second_restore_is_no_reason_for_a_history_that_leaves_out_the_first() {
    let mut world = World::new();
    let first = world.anna_writes(1);
    let third = world.anna_writes(2);
    let fifth = world.anna_writes(2);
    let ours = world.noted(&fifth);
    world.log.go_back_to(&first);
    let write = |world: &mut World, at: u64, epoch: u64, kind: Option<Kind>| {
        world.anna_writes_with(|body| {
            body.number = number(at);
            body.restore_epoch = RestoreEpoch::new(epoch);
            if let Some(kind) = kind {
                body.kind = kind;
            }
        })
    };
    let false_one = write(&mut world, 7, 1, None);
    let on_top = write(&mut world, 8, 1, None);
    let listed = vec![false_one.hash(), on_top.hash()];
    write(&mut world, 12, 2, Some(checkpoint(&first, listed)));
    world.restores.push(restored_to(SPACE, 1, &third));
    world.restores.push(restored_to(SPACE, 2, &on_top));
    let theirs = world.newest_after(2);
    assert_eq!(world.goes_on(&ours, &theirs), GoesOn::No);
    let part = world.part(&ours, &theirs).unwrap();
    assert_eq!(part.common.unwrap().entry(), &first);
    assert_eq!(part.ours, Ours::Count);
}

/// The server burnt down, and the copy ends with entry 2. It cannot know that somebody has taken entry 8, and goes on with number 4.
#[test]
fn a_storage_that_goes_on_with_lower_numbers_after_a_restore_shows_no_other_history() {
    let mut world = World::new();
    let copy = world.anna_writes(2);
    let eighth = world.anna_writes(6);
    let ours = world.noted(&eighth);
    world.restores.push(restored_to(SPACE, 1, &copy));
    world.log.go_back_to(&copy);
    let mut newest = copy;
    for at in [4, 5] {
        newest = world.anna_writes_with(|body| {
            body.number = number(at);
            body.restore_epoch = RestoreEpoch::new(1);
        });
    }
    let head = world.head(5, 1, &newest);
    let theirs = world.look_at(&head).unwrap().entry().clone();
    let epoch = RestoreEpoch::new(1);
    assert_eq!(world.goes_on(&ours, &theirs), GoesOn::SetBack { epoch });
    let part = world.part(&ours, &theirs).unwrap();
    assert_eq!(part.common.unwrap().entry(), &copy);
    assert_eq!(part.ours, lost(1));
}

/// A guest's entry with place 12 of his account's log is lost with a restore of this one space. His other laptop has read up to place 11 and
/// writes. Everybody takes that, so this device has to take it too. It would refuse the space for ever otherwise.
#[test]
fn a_place_that_only_a_lost_entry_has_named_does_not_count() {
    let mut world = World::new();
    let one_laptop = Person::guest(4, 6, 12).unwrap();
    let other_laptop = Person::guest(5, 6, 11).unwrap();
    let first = world.anna_writes(1);
    world.people.let_in(&one_laptop, 0);
    world.people.let_in(&other_laptop, 0);
    let body = world.log.change(&one_laptop);
    let lost = world.log.add(&one_laptop, &body).unwrap();
    let ours = world.taken(&lost).remember();
    world.restores.push(restored_to(SPACE, 1, &first));
    world.log.go_back_to(&first);
    let mut body = world.log.change(&other_laptop);
    body.number = number(4);
    body.restore_epoch = RestoreEpoch::new(1);
    let after = world.log.add(&other_laptop, &body).unwrap();
    let head = world.head(4, 1, &after);
    let theirs = world.look_at(&head).unwrap().entry().clone();
    let epoch = RestoreEpoch::new(1);
    assert_eq!(world.goes_on(&ours, &theirs), GoesOn::SetBack { epoch });
}

/// The guest's account has taken out the old laptop, which stands at place 11 of its log. Entry 2 names place 12, so everybody knows.
/// Entry 4 names place 14. The storage is set back to entry 3, and now the old laptop tries again.
#[test]
fn a_restore_does_not_let_a_guests_old_device_back_in() {
    let mut world = World::new();
    let new_laptop = Person::guest(4, 6, 12).unwrap();
    let old_laptop = Person::guest(5, 6, 11).unwrap();
    let first = world.anna_writes(1);
    world.guest_writes(&new_laptop, |_| {});
    let third = world.anna_writes(1);
    let lost = world.guest_writes(&Person::guest(4, 6, 14).unwrap(), |_| {});
    let (first, lost) = (world.taken(&first).remember(), world.taken(&lost));
    let ours = world.walk(&first, &lost, |walk| walk.remember()).unwrap();

    world.restores.push(restored_to(SPACE, 1, &third));
    let epoch = RestoreEpoch::new(1);
    let after_the_restore = |at: u64| {
        move |body: &mut Body| {
            body.number = number(at);
            body.restore_epoch = epoch;
        }
    };
    let fell = |at: u64, before: u64| Refusal::GuestFell {
        number: number(at),
        named: azlin_seams::ChainSeq::new(11),
        before: azlin_seams::ChainSeq::new(before),
    };
    world.log.go_back_to(&third);
    world.guest_writes(&old_laptop, after_the_restore(6));
    let by_the_old = world.newest_after(1);
    assert_eq!(world.goes_on(&ours, &by_the_old), GoesOn::SetBack { epoch });
    assert_eq!(world.part(&ours, &by_the_old), Err(fell(6, 12).into()));
    assert_eq!(world.note_after_parting(&ours, &by_the_old), None);

    // Only the lost entry has named place 14. An entry with place 13 is as good here as on every other computer.
    world.log.go_back_to(&third);
    let one_more = Person::guest(6, 6, 13).unwrap();
    world.guest_writes(&one_more, after_the_restore(6));
    let by_one_more = world.newest_after(1);
    assert_eq!(
        world.goes_on(&ours, &by_one_more),
        GoesOn::SetBack { epoch }
    );
    let note = world.note_after_parting(&ours, &by_one_more).unwrap();
    assert_eq!(note.entry(), by_one_more.entry());
    world.guest_writes(&old_laptop, |body| body.restore_epoch = epoch);
    let by_the_old = world.newest_after(1);
    let refused = GoesOn::Refused(fell(7, 13));
    assert_eq!(world.goes_on(&note, &by_the_old), refused);
}

/// Entry 2 names place 12, and the entries 5 to 8 name four later ones. That is one more than a device keeps. The storage is set back to
/// entry 4, and the 12 has to be left.
#[test]
fn many_places_in_a_row_do_not_push_out_the_one_before_them() {
    let mut world = World::new();
    let old_laptop = Person::guest(5, 6, 11).unwrap();
    let first = world.anna_writes(1);
    world.guest_writes(&Person::guest(4, 6, 12).unwrap(), |_| {});
    let fourth = world.anna_writes(2);
    for place in 13..=16 {
        world.guest_writes(&Person::guest(4, 6, place).unwrap(), |_| {});
    }
    let eighth = world.taken(world.log.newest().unwrap());
    let first = world.taken(&first).remember();
    let ours = world.walk(&first, &eighth, |walk| walk.remember()).unwrap();
    world.restores.push(restored_to(SPACE, 1, &fourth));
    world.log.go_back_to(&fourth);
    world.guest_writes(&old_laptop, |body| {
        body.number = number(10);
        body.restore_epoch = RestoreEpoch::new(1);
    });
    let fell = Refusal::GuestFell {
        number: number(10),
        named: azlin_seams::ChainSeq::new(11),
        before: azlin_seams::ChainSeq::new(12),
    };
    let by_the_old = world.newest_after(1);
    assert_eq!(world.part(&ours, &by_the_old), Err(fell.into()));
}

/// This computer came from entry 1 to a checkpoint that lists entry 2, so it has never read what entry 2 names. The storage is set back to
/// entry 2, and the computer opens it now.
#[test]
fn the_place_that_the_common_entry_names_counts() {
    let mut world = World::new();
    let old_laptop = Person::guest(5, 6, 11).unwrap();
    let first = world.anna_writes(1);
    let by_the_new = world.guest_writes(&Person::guest(4, 6, 12).unwrap(), |_| {});
    world.anna_writes(1);
    let checkpoint = world.anna_writes_a_checkpoint(&first);
    let checkpoint = world.taken(&checkpoint);
    let first = world.taken(&first).remember();
    let ours = world
        .walk(&first, &checkpoint, |walk| walk.remember())
        .unwrap();
    world.restores.push(restored_to(SPACE, 1, &by_the_new));
    world.log.go_back_to(&by_the_new);
    world.guest_writes(&old_laptop, |body| {
        body.number = number(6);
        body.restore_epoch = RestoreEpoch::new(1);
    });
    let fell = Refusal::GuestFell {
        number: number(6),
        named: azlin_seams::ChainSeq::new(11),
        before: azlin_seams::ChainSeq::new(12),
    };
    let by_the_old = world.newest_after(1);
    assert_eq!(world.part(&ours, &by_the_old), Err(fell.into()));
}

/// Restore 1 goes back to entry 2, and restore 2 brings a better copy with four entries. The entry with place 12 was lost once and is there
/// again, so the place counts again.
#[test]
fn a_place_that_a_second_restore_brings_back_counts() {
    let mut world = World::new();
    let old_laptop = Person::guest(5, 6, 11).unwrap();
    let first = world.anna_writes(1);
    let second = world.anna_writes(1);
    world.guest_writes(&Person::guest(4, 6, 12).unwrap(), |_| {});
    let fourth = world.anna_writes(1);
    let (first, newest) = (world.taken(&first).remember(), world.taken(&fourth));
    let ours = world.walk(&first, &newest, |walk| walk.remember()).unwrap();
    world.restores.push(restored_to(SPACE, 1, &second));
    world.restores.push(restored_to(SPACE, 2, &fourth));
    world.guest_writes(&old_laptop, |body| {
        body.number = number(7);
        body.restore_epoch = RestoreEpoch::new(2);
    });
    let by_the_old = world.newest_after(2);
    let fell = Refusal::GuestFell {
        number: number(7),
        named: azlin_seams::ChainSeq::new(11),
        before: azlin_seams::ChainSeq::new(12),
    };
    assert_eq!(world.goes_on(&ours, &by_the_old), GoesOn::Refused(fell));
}

/// This computer has taken an entry of Bob that does not count, and goes on from the one before it. What the entries up to there have said
/// about the guest's account stays true.
#[test]
fn a_false_entry_does_not_let_a_guests_old_device_back_in() {
    let mut world = World::new();
    let new_laptop = Person::guest(4, 6, 12).unwrap();
    let old_laptop = Person::guest(5, 6, 11).unwrap();
    let first = world.anna_writes(1);
    let by_the_new = world.guest_writes(&new_laptop, |_| {});
    let false_one = world.bob_writes_with(|body| body.position = at(5, 0));
    let (first, false_one) = (world.taken(&first).remember(), world.taken(&false_one));
    let ours = world
        .walk(&first, &false_one, |walk| walk.remember())
        .unwrap();
    world.log.go_back_to(&by_the_new);
    let true_one = world.anna_writes(1);
    world.bob_is_out_and_the_new_key_names(&true_one);
    let true_one = world.taken(&true_one);
    let fell = |at: u64| Refusal::GuestFell {
        number: number(at),
        named: azlin_seams::ChainSeq::new(11),
        before: azlin_seams::ChainSeq::new(12),
    };

    assert!(matches!(
        world.goes_on(&ours, &true_one),
        GoesOn::OursFell(_)
    ));
    let note = world.note_after_parting(&ours, &true_one).unwrap();
    assert_eq!(note.entry(), true_one.entry());
    let by_the_old = world.guest_writes(&old_laptop, |_| {});
    let by_the_old = world.taken(&by_the_old);
    assert_eq!(world.goes_on(&note, &by_the_old), GoesOn::Refused(fell(4)));
    // Also when the storage shows the entry of the old laptop at once.
    assert_eq!(world.part(&ours, &by_the_old), Err(fell(4).into()));
}

/// A guest's laptop has read its account's log up to place 14, and a server shows the entry of this laptop to one computer only. Everybody
/// else goes on with another entry 2, and a manager names that history. There the guest's other laptop names place 13. Nobody but this
/// computer has ever seen the 14, so it must not refuse the 13.
#[test]
fn a_place_that_only_a_false_entry_has_named_does_not_count() {
    let mut world = World::new();
    let first = world.anna_writes(1);
    let beside = world.guest_writes(&Person::guest(4, 6, 14).unwrap(), |_| {});
    let ours = world.taken(&beside).remember();
    world.log.go_back_to(&first);
    let named = world.anna_writes(2);
    world.people.new_key(second_key(UpTo::Entry(named.point)));
    let by_the_other = world.guest_writes(&Person::guest(5, 6, 13).unwrap(), |_| {});
    let theirs = world.taken(&by_the_other);
    let fell = Refusal::OtherHistory { number: number(2) };
    assert_eq!(world.goes_on(&ours, &theirs), GoesOn::OursFell(fell));
    let part = world.part(&ours, &theirs).unwrap();
    assert_eq!(part.common.unwrap().entry(), &first);
    assert_eq!(part.ours, Ours::Fell(fell));
    assert!(world.note_after_parting(&ours, &theirs).is_some());
}

/// Two computers write into a shared folder at the same moment. A third entry brings both together, and both computers go on from there.
#[test]
fn both_sides_go_on_to_the_entry_that_brings_them_together() {
    let mut world = World::new();
    world.place = Place::AtTheSameTime;
    let first = world.anna_writes(1);
    let by_anna = world.anna_writes(2);
    world.log.go_back_to(&first);
    let by_bob = world.bob_writes_with(|_| {});
    let (anna, bob) = (world.taken(&by_anna), world.taken(&by_bob));
    assert_eq!(world.goes_on(&anna.remember(), &bob), GoesOn::No);
    let part = world.part(&anna.remember(), &bob).unwrap();
    assert_eq!(part.common.unwrap().entry(), &first);
    let next = Next::after_both(&anna, &bob).unwrap();
    assert_eq!(next.number, number(4));
    let both = world.anna_writes_with(|body| {
        body.number = next.number;
        body.before = next.before;
    });
    let both = world.taken(&both);
    assert_eq!(world.goes_on(&anna.remember(), &both), GoesOn::Yes);
    assert_eq!(world.goes_on(&bob.remember(), &both), GoesOn::Yes);
}

/// The other side of a merge is read as well, although ours was found on this one.
#[test]
fn a_wrong_entry_on_the_other_side_of_a_merge_is_refused() {
    let mut world = World::new();
    world.place = Place::AtTheSameTime;
    let first = world.anna_writes(1);
    let by_anna = world.anna_writes(1);
    let anna = world.taken(&by_anna);
    world.log.go_back_to(&first);
    let body = world.log.change(&world.carl);
    let by_carl = world.log.add(&world.carl, &body).unwrap();
    world.anna_writes(1);
    let on_top = world.taken(world.log.newest().unwrap());
    assert!(world.look(&by_carl).is_err());
    let next = Next::after_both(&anna, &on_top).unwrap();
    let both = world.anna_writes_with(|body| {
        body.number = next.number;
        body.before = next.before;
    });
    // The device knows entry 1, so it reads both sides.
    let first = world.taken(&first).remember();
    assert!(matches!(
        world.goes_on(&first, &world.taken(&both)),
        GoesOn::Refused(Refusal::NoRight { .. })
    ));
}
