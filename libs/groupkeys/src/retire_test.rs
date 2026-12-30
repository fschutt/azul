use std::collections::BTreeSet;

use crate::reconcile::{MemberKey, Stands};
use crate::retire::InUse;
use crate::testkit::{epoch, g, m, Scene, DOCS, ENG, EVERYONE, SALES};
use crate::wrap::Slot;

fn free() -> BTreeSet<(azlin_keys::GroupId, azlin_keys::Epoch)> {
    BTreeSet::new()
}

/// The groups and numbers of these places, each once.
fn keys(slots: &[Slot]) -> Vec<(azlin_keys::GroupId, u32)> {
    let all: BTreeSet<_> = slots
        .iter()
        .map(|(group, epoch, _)| (*group, epoch.get()))
        .collect();
    all.into_iter().collect()
}

#[test]
fn the_wraps_of_an_old_key_go_when_everybody_has_the_new_one() {
    let mut scene = Scene::new();
    assert_eq!(scene.may_go(InUse::Known(&free())), vec![]);
    scene.leaves(4, DOCS);
    assert_eq!(
        scene.may_go(InUse::Known(&free())),
        vec![],
        "the new keys are not there yet"
    );
    scene.run();
    let go = scene.may_go(InUse::Known(&free()));
    assert_eq!(keys(&go), vec![(g(EVERYONE), 1), (g(ENG), 1), (g(DOCS), 1)]);
    assert_eq!(go.len(), 3 + 2 + 2);
    scene.delete(&go);
    assert_eq!(
        scene.reach(1),
        vec![(g(EVERYONE), 2), (g(ENG), 2), (g(DOCS), 2)]
    );
    assert_eq!(scene.reach(5), vec![(g(EVERYONE), 2), (g(SALES), 1)]);
    assert_eq!(scene.reach(4), vec![]);
    assert_eq!(scene.may_go(InUse::Known(&free())), vec![]);
}

#[test]
fn nothing_of_a_group_goes_while_somebody_waits_for_his_wrap() {
    let mut scene = Scene::new();
    scene.members.insert(m(1), MemberKey::Due);
    scene.leaves(4, DOCS);
    scene.shape.add_member(&g(DOCS), m(2)).unwrap();
    scene.run();
    // Anna has no wrap of the new Docs key. Engineering and Everyone are complete.
    let go = scene.may_go(InUse::Known(&free()));
    assert_eq!(keys(&go), vec![(g(EVERYONE), 1), (g(ENG), 1)]);
    scene.new_key_of(1);
    scene.delete(&go);
    assert_eq!(
        scene.may_go(InUse::Known(&free())),
        vec![],
        "her wrap is not there yet"
    );
    scene.run();
    assert_eq!(
        keys(&scene.may_go(InUse::Known(&free()))),
        vec![(g(DOCS), 1)]
    );
}

#[test]
fn an_older_key_that_a_space_still_needs_stays() {
    let mut scene = Scene::new();
    scene.leaves(4, DOCS);
    scene.run();
    let used = BTreeSet::from([(g(ENG), epoch(1))]);
    let go = scene.may_go(InUse::Known(&used));
    // The people of Docs reach the old key of Engineering through the old key of Docs, so that one stays too.
    assert_eq!(keys(&go), vec![(g(EVERYONE), 1)]);
    assert_eq!(scene.may_go(InUse::NotKnown), vec![]);
}

#[test]
fn the_wrap_for_a_key_that_a_member_had_before_goes() {
    let mut scene = Scene::new();
    let old = scene.id_of(1);
    scene.new_key_of(1);
    assert_eq!(
        scene.may_go(InUse::NotKnown),
        vec![],
        "the new wrap comes first"
    );
    scene.run();
    assert_eq!(
        scene.may_go(InUse::NotKnown),
        vec![(g(DOCS), epoch(1), old)]
    );
}

#[test]
fn a_group_that_is_due_or_gone_stays_as_it_is() {
    let mut scene = Scene::new();
    scene.leaves(4, DOCS);
    scene.run();
    scene.leaves(3, EVERYONE);
    // Docs is deleted in the log, and nobody has said so to its wraps.
    scene.shape.remove_group(&g(DOCS)).unwrap();
    scene.groups.insert(g(ENG), Stands::DueElsewhere);
    assert_eq!(scene.may_go(InUse::Known(&free())), vec![]);
}
