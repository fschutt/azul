//! Somebody leaves, and the space gets a new key.

use azlin_known::{Read, Why};
use azlin_seams::{Epoch, RestoreEpoch, UnixTime};
use azlin_space_log::testkit::at;
use azlin_space_log::{
    may_name, to_name, Author, Dated, Entries, EntryRef, HeadMove, KeyChange, LookedBack, MayWrite,
    Moves, NameAnother, Next, NotTaken, Place, Position, Refusal, Taken, ToName, Unknown, UpTo,
    WithTheKey,
};

use crate::world::{number, refused, restored_to, second_key, World, SPACE};

/// When Bob was taken out, in the tests that look at the time.
const REMOVED: UnixTime = UnixTime::from_secs(1_800_000_000);

const NO_MORE: MayWrite = MayWrite::NoMore { since: REMOVED };

/// Bob, as he appears in a refusal.
fn no_right_any_more(world: &World) -> Refusal {
    let author = world.bob.author();
    Refusal::NoRightAtTheNewKey {
        member: author.member,
        device: author.device,
        key: Epoch::new(2).unwrap(),
    }
}

#[test]
fn an_entry_from_after_the_removal_with_an_old_position_is_refused() {
    let mut world = World::new();
    let named = world.anna_writes(3);
    // Bob was taken out at place 7. He says that he had read as far as place 5.
    let by_bob = world.bob_writes_with(|body| body.position = at(5, 0));
    world.people.take_out(&world.bob, 7);
    // As long as the space has no new key nobody can tell this entry from an honest one that came late.
    assert!(world.look(&by_bob).is_ok());
    world.people.new_key(second_key(UpTo::Entry(named.point)));
    assert_eq!(refused(world.look(&by_bob)), no_right_any_more(&world));
    // With the true place he has no right at all.
    let honest = world.bob_writes_with(|body| body.position = at(7, 0));
    assert!(matches!(
        refused(world.look(&honest)),
        Refusal::NoRight { .. }
    ));
}

/// Bob leaves the team, and the member list of the space does not say so. The new key names how far the team log had come, so an old place
/// in that log does not help him either.
#[test]
fn an_old_position_in_the_team_log_does_not_help_either() {
    let mut world = World::new();
    let named = world.anna_writes(1);
    let by_bob = world.bob_writes_with(|body| body.position = at(8, 30));
    world.people.leaves_the_team(&world.bob, 40);
    let mut change = second_key(UpTo::Entry(named.point));
    change.at = at(8, 40);
    world.people.new_key(change);
    assert_eq!(refused(world.look(&by_bob)), no_right_any_more(&world));
}

/// A move of the head, as the node remembers it.
fn moved(entry: &EntryRef, with_the_key: WithTheKey) -> HeadMove {
    HeadMove {
        entry: entry.point,
        with_the_key,
    }
}

/// The node has forgotten nothing.
fn all(list: &[HeadMove]) -> Moves<'_> {
    Moves {
        all_from: number(1),
        list,
    }
}

/// The head of a space moves on all the time. A manager looks at it, and until his new key is with the node there are three more entries. The
/// node takes the key, and the three entries count.
#[test]
fn a_new_key_is_taken_in_a_space_where_somebody_writes_all_the_time() {
    let mut world = World::new();
    let first = world.anna_writes(1);
    let by_bob = world.bob_writes_with(|body| body.position = at(5, 0));
    // Bob is taken out here. Anna goes on under the old key, because there is no other yet.
    let named = world.anna_writes(1);
    let mut moves = vec![
        moved(&first, WithTheKey::Counts),
        moved(&by_bob, WithTheKey::Falls),
        moved(&named, WithTheKey::Counts),
    ];
    let meanwhile: Vec<EntryRef> = (0..3)
        .map(|_| world.anna_writes_with(|body| body.position = at(6, 0)))
        .collect();
    moves.extend(
        meanwhile
            .iter()
            .map(|entry| moved(entry, WithTheKey::Counts)),
    );
    assert_eq!(
        may_name(&UpTo::Entry(named.point), &[], &all(&moves)),
        Ok(())
    );
    world.bob_is_out_and_the_new_key_names(&named);
    for entry in &meanwhile {
        assert!(world.look(entry).is_ok(), "entry {}", entry.number());
    }
}

/// Bob wrote entry 2 while he had the right, and is taken out then. A new key that names entry 1 would throw his work away.
#[test]
fn a_new_key_that_would_lose_honest_work_has_to_name_a_later_entry() {
    let mut world = World::new();
    let first = world.anna_writes(1);
    let by_bob = world.bob_writes_with(|_| {});
    let last = world.anna_writes(1);
    let moves = [
        moved(&last, WithTheKey::Counts),
        moved(&by_bob, WithTheKey::Falls),
        moved(&first, WithTheKey::Counts),
    ];
    let at_least = Err(NameAnother::AtLeast(by_bob.point));
    assert_eq!(may_name(&UpTo::Nothing, &[], &all(&moves)), at_least);
    assert_eq!(
        may_name(&UpTo::Entry(first.point), &[], &all(&moves)),
        at_least
    );
    for enough in [by_bob, last] {
        assert_eq!(
            may_name(&UpTo::Entry(enough.point), &[], &all(&moves)),
            Ok(())
        );
    }
    // An entry with a number of the log and another hash is none of the log.
    let mut false_one = last.point;
    false_one.hash = first.hash();
    assert_eq!(
        may_name(&UpTo::Entry(false_one), &[], &all(&moves)),
        Err(NameAnother::NotInTheLog(false_one))
    );
}

/// The node remembers only who wrote the entries from 5 on. Whether somebody wrote entry 4 who is out now it cannot say, so a key that names
/// entry 3 is not taken in silence.
#[test]
fn a_node_that_forgot_who_wrote_says_so() {
    let mut world = World::new();
    let third = world.anna_writes(3);
    let fourth = world.anna_writes(1);
    let list = [
        moved(&world.anna_writes(1), WithTheKey::Counts),
        moved(&world.anna_writes(1), WithTheKey::Counts),
    ];
    let moves = Moves {
        all_from: number(5),
        list: &list,
    };
    let forgotten = Err(NameAnother::Forgotten {
        all_from: number(5),
    });
    for named in [
        UpTo::Nothing,
        UpTo::Entry(third.point),
        UpTo::Entry(fourth.point),
    ] {
        assert_eq!(may_name(&named, &[], &moves), forgotten, "{named:?}");
    }
    // An earlier key has named entry 4, so it is in the log, and everybody who wrote after it is known.
    let named = UpTo::Entry(fourth.point);
    assert_eq!(may_name(&named, &[second_key(named)], &moves), Ok(()));
    assert_eq!(may_name(&UpTo::Entry(list[0].entry), &[], &moves), Ok(()));
}

impl World {
    /// What Anna's program finds for the new key. Before it read that Bob is out it had taken `taken`.
    fn to_name(
        &self,
        taken: Option<&EntryRef>,
        newest: &EntryRef,
        about_bob: Read<MayWrite>,
    ) -> Result<ToName, NotTaken> {
        let bob = self.bob.author();
        let still = |author: &Author, _: &Position| {
            if *author == bob {
                about_bob
            } else {
                Read::Known(MayWrite::Still)
            }
        };
        let taken = taken.map(|taken| self.taken(taken).remember());
        let newest = self.taken(newest);
        self.in_space(|space| to_name(space, taken.as_ref(), &newest, still, &self.log))
    }

    /// The entries that the managers get to see.
    fn seen_late(&self, taken: Option<&EntryRef>, newest: &EntryRef) -> Vec<(EntryRef, Dated)> {
        let found = self.to_name(taken, newest, Read::Known(NO_MORE)).unwrap();
        assert_eq!(found.after, UpTo::Entry(newest.point));
        assert_eq!(found.looked_back, LookedBack::ToTheEnd);
        let late = found.seen_late.iter();
        late.map(|late| (*late.entry.entry(), late.dated)).collect()
    }
}

/// Bob is taken out. One of his entries was here before that. Two come later: one that he made in the train in the morning, and one that
/// he made in the evening, with an old place in it. The new key names all of them, and the managers see the two.
#[test]
fn changes_seen_only_after_the_removal_are_shown_to_the_managers() {
    let mut world = World::new();
    let first = world.anna_writes(1);
    let bob_writes_at = |world: &mut World, seconds: u64| {
        world.bob_writes_with(|body| body.made_at = UnixTime::from_secs(seconds))
    };
    let early = bob_writes_at(&mut world, REMOVED.as_secs() - 7_200);
    let in_the_train = bob_writes_at(&mut world, REMOVED.as_secs() - 60);
    world.anna_writes(1);
    let in_the_evening = bob_writes_at(&mut world, REMOVED.as_secs() + 60);
    let newest = world.anna_writes(1);
    world.people.take_out(&world.bob, 7);
    let late = [
        (in_the_train, Dated::BeforeTheRemoval),
        (in_the_evening, Dated::AfterTheRemoval),
    ];
    assert_eq!(world.seen_late(Some(&early), &newest), late);
    // The newest entry itself can be one of his.
    assert_eq!(
        world.seen_late(Some(&in_the_train), &in_the_evening),
        late[1..]
    );
    assert!(world.seen_late(Some(&newest), &newest).is_empty());
    // Whoever knows only an older entry, or none, is shown more and not less.
    let more = [(early, Dated::BeforeTheRemoval), late[0], late[1]];
    assert_eq!(world.seen_late(Some(&first), &newest), more);
    assert_eq!(world.seen_late(None, &newest), more);
}

/// Bob was suspended for a few days and is back. One entry of his names a place from before he came back, and the other one a place from today.
/// Only the first one can have been made while he was out.
#[test]
fn a_change_from_before_somebody_came_back_is_shown_to_the_managers() {
    let mut world = World::new();
    let first = world.anna_writes(1);
    let back = at(1, 9);
    let in_between = world.bob_writes_with(|body| body.position = at(1, 0));
    let today = world.bob_writes_with(|body| body.position = back);
    let newest = world.anna_writes_with(|body| body.position = back);
    let asks = |author: &Author, named: &Position| {
        Read::Known(if *author == world.bob.author() && !named.reaches(&back) {
            MayWrite::WasOut { since: REMOVED }
        } else {
            MayWrite::Still
        })
    };
    let found = world.in_space(|space| {
        let (first, newest) = (world.taken(&first).remember(), world.taken(&newest));
        to_name(space, Some(&first), &newest, asks, &world.log)
    });
    let found = found.unwrap();
    assert_eq!(
        found.after,
        UpTo::Entry(newest.point),
        "the key names all of them"
    );
    let late: Vec<_> = found
        .seen_late
        .iter()
        .map(|late| *late.entry.entry())
        .collect();
    assert_eq!(late, [in_between]);
    assert_ne!(late, [today]);
}

/// Anna has not heard that Bob is out, and her checkpoint lists his entry. With the checkpoint nothing is wrong.
#[test]
fn a_change_in_the_list_of_a_checkpoint_is_shown_to_the_managers_too() {
    let mut world = World::new();
    let first = world.anna_writes(1);
    let by_bob = world.bob_writes_with(|_| {});
    world.anna_writes(2);
    world.anna_writes_a_checkpoint(&first);
    let newest = world.anna_writes(1);
    world.people.take_out(&world.bob, 7);
    let late = [(by_bob, Dated::BeforeTheRemoval)];
    assert_eq!(world.seen_late(Some(&first), &newest), late);
}

/// In a shared folder Bob's entry lies on the other side of a merge, with the same number as the one that Anna's program had taken.
#[test]
fn a_change_on_the_other_side_of_a_merge_is_shown_to_the_managers_too() {
    let mut world = World::new();
    world.place = Place::AtTheSameTime;
    let before = world.bob_writes_with(|_| {});
    let by_anna = world.anna_writes(1);
    world.log.go_back_to(&before);
    let by_bob = world.bob_writes_with(|_| {});
    let next = Next::after_both(&world.taken(&by_anna), &world.taken(&by_bob)).unwrap();
    let both = world.anna_writes_with(|body| {
        body.number = next.number;
        body.before = next.before;
    });
    world.people.take_out(&world.bob, 7);
    // What lies before both was there earlier.
    let late = [(by_bob, Dated::BeforeTheRemoval)];
    assert_eq!(world.seen_late(Some(&by_anna), &both), late);
}

/// Anna sets up a new laptop, or was away since entry 1. Entries that nobody needs were deleted meanwhile. The new key does not wait for
/// something that never comes back, and the managers get to see from where on the list is complete.
#[test]
fn a_new_key_is_made_when_old_entries_are_gone() {
    let mut world = World::new();
    let first = world.anna_writes(1);
    world.bob_writes_with(|_| {});
    let gone = world.anna_writes(1);
    let by_bob = world.bob_writes_with(|_| {});
    let newest = world.anna_writes(1);
    world.people.take_out(&world.bob, 7);
    world.log.lose(&gone);
    for taken in [None, Some(&first)] {
        let found = world.to_name(taken, &newest, Read::Known(NO_MORE)).unwrap();
        assert_eq!(found.after, UpTo::Entry(newest.point));
        assert_eq!(found.looked_back, LookedBack::NotTo(gone.number()));
        let late: Vec<_> = found
            .seen_late
            .iter()
            .map(|late| *late.entry.entry())
            .collect();
        assert_eq!(late, [by_bob]);
    }
    // The last entry that was taken was lost, for example with a restore. Then more is shown and not less.
    let mut world = World::new();
    let before = world.bob_writes_with(|_| {});
    let taken = world.anna_writes(1);
    world.log.go_back_to(&before);
    let newest = world.anna_writes_with(|body| body.position = at(1, 0));
    let taken = world.taken(&taken).remember();
    world.log.lose(taken.entry());
    let still = |_: &Author, _: &Position| Read::Known(NO_MORE);
    let found = world
        .in_space(|space| {
            let newest = world.taken(&newest);
            to_name(space, Some(&taken), &newest, still, &world.log)
        })
        .unwrap();
    assert_eq!(found.looked_back, LookedBack::ToTheEnd);
    assert_eq!(found.seen_late.len(), 2);
}

/// A storage that does not answer.
struct NoAnswer;

impl Entries for NoAnswer {
    fn opened(&self, _: &EntryRef) -> Read<Vec<u8>> {
        Read::NotKnown(Why::NoAnswer)
    }
}

/// "It is gone" and "I got no answer" are two things. After the second the program asks again.
#[test]
fn without_an_answer_the_list_is_not_made() {
    let mut world = World::new();
    let first = world.anna_writes(1);
    let first = world.taken(&first).remember();
    world.bob_writes_with(|_| {});
    let newest = world.anna_writes(1);
    let newest = world.taken(&newest);
    let still = |_: &Author, _: &Position| Read::Known(MayWrite::Still);
    let answer = world.in_space(|space| to_name(space, Some(&first), &newest, still, &NoAnswer));
    let unread = NotTaken::NotKnown(Unknown::NotRead(Why::NoAnswer));
    assert_eq!(answer, Err(unread));
}

/// A program that cannot say who wrote an entry has no list for the managers, and says so. An empty one would mean that all is well.
#[test]
fn without_the_lists_nobody_says_that_there_is_nothing_to_look_at() {
    let mut world = World::new();
    let first = world.anna_writes(1);
    let by_bob = world.bob_writes_with(|_| {});
    let unread = Read::NotKnown(Why::NoAnswer);
    assert_eq!(
        world.to_name(Some(&first), &by_bob, unread),
        Err(NotTaken::NotKnown(Unknown::Members(Why::NoAnswer)))
    );
}

/// The newest key names entry 2, and the storage is set back to entry 1. Then Carl is taken out, and nobody has written since. A key that
/// could name neither entry 1 (it is before the last key) nor entry 2 (it is gone) would have to wait until somebody writes.
#[test]
fn after_a_restore_to_before_the_newest_key_the_next_key_is_taken() {
    let mut world = World::new();
    let back = world.anna_writes(1);
    let gone = world.anna_writes(1);
    world.bob_is_out_and_the_new_key_names(&gone);
    let second = second_key(UpTo::Entry(gone.point));
    world.restores.push(restored_to(SPACE, 1, &back));
    world.log.go_back_to(&back);
    let head = world.head(3, 1, &back);
    assert!(matches!(world.look_at(&head), Ok(Taken::Restored { .. })));

    let mut moves = vec![moved(&back, WithTheKey::Counts)];
    assert_eq!(may_name(&second.after, &[second], &all(&moves)), Ok(()));
    // Nobody has named it: then it is an entry that this log does not have.
    assert_eq!(
        may_name(&second.after, &[], &all(&moves)),
        Err(NameAnother::NotInTheLog(gone.point))
    );
    let third = KeyChange {
        epoch: Epoch::new(3).unwrap(),
        at: at(10, 0),
        after: second.after,
    };
    world.people.new_key(third);

    // Every device takes the old entry and the next one with this key, and Bob comes in with neither.
    assert!(matches!(world.look_at(&head), Ok(Taken::Restored { .. })));
    let mut after_the_restore = |by_bob: bool, place: u64, key: u32| {
        world.log.go_back_to(&back);
        let change = |body: &mut azlin_space_log::Body| {
            body.number = number(4);
            body.restore_epoch = RestoreEpoch::new(1);
            body.position = at(place, 0);
            body.key_epoch = Epoch::new(key).unwrap();
        };
        let entry = if by_bob {
            world.bob_writes_with(change)
        } else {
            world.anna_writes_with(change)
        };
        (entry, world.look_at(&world.head(4, 1, &entry)))
    };
    let (by_anna, taken) = after_the_restore(false, 10, 3);
    assert!(matches!(taken, Ok(Taken::Newest(_))));
    let (_, by_bob) = after_the_restore(true, 5, 1);
    assert!(matches!(
        refused(by_bob),
        Refusal::NoRightAtTheNewKey { .. }
    ));

    // What somebody wrote after the restore, before he was taken out, is not lost with the old name.
    moves.push(moved(&by_anna, WithTheKey::Falls));
    assert_eq!(
        may_name(&second.after, &[second], &all(&moves)),
        Err(NameAnother::AtLeast(by_anna.point))
    );
}

#[test]
fn an_honest_entry_between_the_named_one_and_the_new_key_counts() {
    let mut world = World::new();
    let named = world.anna_writes(3);
    let meanwhile = world.anna_writes_with(|body| body.position = at(5, 0));
    world.bob_is_out_and_the_new_key_names(&named);
    assert!(world.look(&meanwhile).is_ok());
    // And Bob's own entry from before, when it is the named one.
    let mut world = World::new();
    let by_bob = world.bob_writes_with(|body| body.position = at(5, 0));
    world.bob_is_out_and_the_new_key_names(&by_bob);
    assert!(world.look(&by_bob).is_ok());
}

/// Somebody who was away when the key changed, and came back into the space later.
#[test]
fn an_author_who_was_let_in_again_counts_from_the_place_that_he_names() {
    let mut world = World::new();
    let named = world.anna_writes(1);
    world.people.new_key(second_key(UpTo::Entry(named.point)));
    let carl = azlin_space_log::testkit::Person::new(5).unwrap();
    world.people.let_in(&carl, 9);
    let mut body = world.log.change(&carl);
    body.position = at(9, 0);
    body.key_epoch = Epoch::new(2).unwrap();
    let entry = world.log.add(&carl, &body).unwrap();
    assert!(world.look(&entry).is_ok());
}

/// The new key names entry 3. Bob makes another entry 2 or 3, which nobody has ever seen, and the server shows it to a new computer.
#[test]
fn a_false_entry_beside_a_true_one_is_refused() {
    for beside in [2, 3] {
        let mut world = World::new();
        let before = world.anna_writes(beside - 1);
        let named = world.anna_writes(4 - beside);
        assert_eq!(named.number(), number(3));
        world.log.go_back_to(&before);
        let false_one = world.bob_writes_with(|body| body.position = at(5, 0));
        world.bob_is_out_and_the_new_key_names(&named);
        let expected = if beside == 2 {
            Refusal::Behind {
                shown: number(2),
                named: number(3),
            }
        } else {
            Refusal::OtherHistory { number: number(3) }
        };
        assert_eq!(refused(world.look(&false_one)), expected);
        assert!(world.look(&named).is_ok());
    }
}

/// In a folder two true entries can have one number, so the number alone decides nothing there. The author needs the right at the new key.
#[test]
fn a_false_entry_in_a_folder_is_refused_and_a_true_one_beside_the_named_counts() {
    let mut world = World::new();
    world.place = Place::AtTheSameTime;
    let first = world.anna_writes(1);
    let named = world.anna_writes(1);
    world.log.go_back_to(&first);
    let by_bob = world.bob_writes_with(|body| body.position = at(5, 0));
    world.log.go_back_to(&first);
    let by_anna = world.anna_writes_with(|body| body.position = at(5, 0));
    world.bob_is_out_and_the_new_key_names(&named);
    assert_eq!(refused(world.look(&by_bob)), no_right_any_more(&world));
    assert!(world.look(&by_anna).is_ok());
}

/// A space that got a new key before it had an entry.
#[test]
fn a_new_key_of_an_empty_space_counts_for_every_entry() {
    let mut world = World::new();
    world.people.take_out(&world.bob, 7);
    world.people.new_key(second_key(UpTo::Nothing));
    let by_bob = world.bob_writes_with(|body| body.position = at(5, 0));
    assert_eq!(refused(world.look(&by_bob)), no_right_any_more(&world));
}
