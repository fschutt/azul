//! Somebody leaves, and the space gets a new key.

use azlin_seams::Epoch;
use azlin_space_log::testkit::at;
use azlin_space_log::{Place, Refusal, UpTo};

use crate::world::{number, refused, second_key, World};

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
