use std::collections::{BTreeMap, BTreeSet};

use azlin_keys::strong::StrongError;
use azlin_keys::{EntropyError, Epoch, GroupId};
use azul_crypto::registry::{SUITE_CLASSIC, SUITE_HYBRID_768, SUITE_STRONG_1024};
use azul_crypto::{CryptoError, SuiteId};

use crate::error::TreeError;
use crate::limits::TreeLimits;
use crate::reconcile::{default_suite, MemberKey, Pending, PendingWhy, Receiver, Report, Stands};
use crate::retire::InUse;
use crate::shape::Shape;
use crate::testkit::{
    device, epoch, g, m, person, Scene, TestRng, DOCS, ENG, EVERYONE, FAST, SALES,
};
use crate::tree::{unlock, KeyRecord, KeyRing, KeyTree};
use crate::wrap::open_wrap;

/// The groups that got a key, in order, with its number.
fn made(report: &Report) -> Vec<(GroupId, u32)> {
    let keys = report.keys.iter();
    keys.map(|key| (key.group, key.epoch.get())).collect()
}

fn pending(group: u8, to: Receiver, why: PendingWhy) -> Pending {
    Pending {
        group: g(group),
        to,
        why,
    }
}

// ---- the first keys and new people -----------------------------------------------------------------------

#[test]
fn the_first_run_makes_a_key_per_group_and_the_wraps_go_up() {
    let mut scene = Scene::without_keys();
    let report = scene.run();
    assert_eq!(
        made(&report),
        vec![(g(DOCS), 1), (g(ENG), 1), (g(SALES), 1), (g(EVERYONE), 1)],
        "the deepest first"
    );
    // Docs: two members. Engineering: a member and the Docs key. Everyone: a member, the Engineering key
    // and the Sales key. Sales: a member.
    assert_eq!(report.wraps.len(), 2 + 2 + 3 + 1);
    assert_eq!(scene.tree.wrap_count(), 8);
    let first = Epoch::FIRST;
    for (group, below) in [(ENG, DOCS), (EVERYONE, ENG), (EVERYONE, SALES)] {
        let slot = (g(group), first, scene.id_of_group(below));
        assert!(scene.tree.wraps.contains_key(&slot), "{below} in {group}");
    }
    assert!(report
        .wraps
        .iter()
        .all(|wrap| *wrap.envelope.signer() == device(1)));
    // The maker has every new key.
    assert_eq!(scene.ring.len(), 4);
}

#[test]
fn membership_goes_up_and_never_down() {
    let mut scene = Scene::new();
    // Anna is in the Docs team and reaches the groups above it.
    let up = vec![(g(EVERYONE), 1), (g(ENG), 1), (g(DOCS), 1)];
    assert_eq!(scene.reach(1), up);
    // Ben is in Engineering: Engineering and Everyone, not the Docs team below.
    assert_eq!(scene.reach(2), vec![(g(EVERYONE), 1), (g(ENG), 1)]);
    assert_eq!(scene.reach(3), vec![(g(EVERYONE), 1)]);
    assert_eq!(scene.reach(5), vec![(g(EVERYONE), 1), (g(SALES), 1)]);
    // Somebody outside of every group opens none.
    scene.add_person(9);
    assert_eq!(scene.reach(9), vec![]);
}

#[test]
fn a_new_member_costs_one_wrap_and_no_new_key() {
    let mut scene = Scene::new();
    scene.add_person(6);
    scene.shape.add_member(&g(DOCS), m(6)).unwrap();
    let report = scene.run();
    assert_eq!(made(&report), vec![]);
    assert_eq!(report.wraps.len(), 1);
    assert_eq!(report.wraps[0].to, scene.id_of(6));
    assert_eq!(scene.reach(6), scene.reach(1));
}

#[test]
fn without_the_key_the_wrap_is_pending_and_somebody_with_it_makes_it_later() {
    let mut scene = Scene::new();
    scene.add_person(6);
    scene.shape.add_member(&g(DOCS), m(6)).unwrap();
    // An administrator who is in no group has none of the keys.
    scene.ring = KeyRing::new();
    let before = scene.tree.clone();
    let report = scene.run();
    assert!(report.is_empty());
    let missing = pending(DOCS, Receiver::Member(m(6)), PendingWhy::NoGroupSecret);
    assert_eq!(report.pending, vec![missing]);
    assert_eq!(scene.tree, before);
    // Anna has the Docs key.
    scene.ring = scene.ring_of(1);
    let report = scene.run();
    assert_eq!(report.wraps.len(), 1);
    assert_eq!(report.pending, vec![]);
    assert_eq!(scene.reach(6).len(), 3);
}

#[test]
fn a_second_run_changes_nothing() {
    let mut scene = Scene::new();
    let before = scene.tree.clone();
    let report = scene.run();
    assert_eq!(report, Report::default());
    assert_eq!(scene.tree, before);
}

#[test]
fn a_changed_member_key_is_a_missing_wrap() {
    let mut scene = Scene::new();
    let old = scene.id_of(1);
    scene.new_key_of(1);
    let report = scene.run();
    assert_eq!(made(&report), vec![]);
    assert_eq!(report.wraps.len(), 1);
    assert_eq!(report.wraps[0].slot(), (g(DOCS), epoch(1), scene.id_of(1)));
    assert_ne!(scene.id_of(1), old);
    assert_eq!(scene.reach(1).len(), 3);
}

#[test]
fn a_group_with_nobody_in_it_gets_neither_a_key_nor_a_wrap() {
    let mut scene = Scene::new();
    scene.shape.add_group(g(7), Some(g(EVERYONE))).unwrap();
    scene.groups.insert(g(7), Stands::NobodyIn);
    assert_eq!(scene.run(), Report::default());
}

// ---- who leaves --------------------------------------------------------------------------------------------

#[test]
fn who_left_a_group_opens_no_later_key_of_it_or_of_the_groups_above() {
    let mut scene = Scene::new();
    let doras = scene.ring_of(4);
    assert_eq!(doras.len(), 3);
    scene.leaves(4, DOCS);
    let report = scene.run();
    assert_eq!(
        made(&report),
        vec![(g(DOCS), 2), (g(ENG), 2), (g(EVERYONE), 2)],
        "the deepest first, and Sales is not touched"
    );
    // Docs 1 (Anna), Engineering 2 (Ben, Docs), Everyone 3 (Clara, Engineering, Sales).
    assert_eq!(report.wraps.len(), 1 + 2 + 3);
    assert_eq!(report.pending, vec![]);

    // Dora opens what she had before. None of her keys, and none of the keys that she opened with
    // them, opens a wrap of a new key.
    let before = vec![(g(EVERYONE), 1), (g(ENG), 1), (g(DOCS), 1)];
    assert_eq!(scene.reach(4), before);
    let dora = &scene.people[&m(4)];
    let mut hers = vec![&dora.secret];
    hers.extend(
        doras
            .held()
            .map(|(group, epoch)| doras.get(&group, epoch).unwrap()),
    );
    for wrap in &report.wraps {
        let named = &scene.tree.key(&wrap.group, wrap.epoch).unwrap().public;
        for secret in &hers {
            let outcome = open_wrap(&scene.policy, wrap, named, secret);
            let wrong_key = StrongError::Crypto(CryptoError::WrongKey);
            assert_eq!(outcome.err(), Some(wrong_key));
        }
    }
    // Anna, and Sven in the group beside, have all newest keys.
    for (who, count) in [(1, 6), (5, 3)] {
        let reach = scene.reach(who);
        assert_eq!(reach.len(), count);
        assert!(reach.contains(&(g(EVERYONE), 2)));
    }
}

#[test]
fn an_administrator_who_is_in_no_group_makes_the_next_keys() {
    let mut scene = Scene::new();
    scene.ring = KeyRing::new();
    scene.leaves(4, DOCS);
    let report = scene.run();
    assert_eq!(report.keys.len(), 3);
    assert_eq!(report.pending, vec![], "a new key is sealed to public keys");
}

#[test]
fn who_comes_back_gets_the_newest_key() {
    let mut scene = Scene::new();
    scene.leaves(4, DOCS);
    scene.run();
    let old = scene.may_go(InUse::Known(&BTreeSet::new()));
    scene.delete(&old);
    assert_eq!(scene.reach(4), vec![]);
    scene.shape.add_member(&g(DOCS), m(4)).unwrap();
    let report = scene.run();
    assert_eq!(made(&report), vec![]);
    assert_eq!(report.wraps.len(), 1);
    let newest = vec![(g(EVERYONE), 2), (g(ENG), 2), (g(DOCS), 2)];
    assert_eq!(scene.reach(4), newest);
}

#[test]
fn a_deleted_wrap_hides_nobody_who_left() {
    // Dora is out, and the server deletes her wrap, so that the list looks as if she had never been in.
    let mut scene = Scene::new();
    let hers = (g(DOCS), epoch(1), scene.id_of(4));
    scene.delete(&[hers]);
    scene.leaves(4, DOCS);
    assert_eq!(scene.run().keys.len(), 3);

    // And a wrap for somebody who is not in the group makes no key due.
    let mut scene = Scene::new();
    assert!(scene.shape.remove_member(&g(DOCS), &m(4)).unwrap());
    assert_eq!(scene.run(), Report::default());
}

#[test]
fn a_group_that_moves_gets_its_wraps_at_the_new_place() {
    let mut scene = Scene::new();
    // The people of Docs go from Engineering to Sales. They stay in Everyone, so only the key of
    // Engineering is due.
    scene.shape.move_group(&g(DOCS), Some(g(SALES))).unwrap();
    scene.groups.insert(g(ENG), Stands::MakeNext);
    let report = scene.run();
    assert_eq!(made(&report), vec![(g(ENG), 2)]);
    assert_eq!(report.pending, vec![]);
    let slots: Vec<_> = report.wraps.iter().map(|wrap| wrap.slot()).collect();
    let expected = [
        (g(ENG), epoch(2), scene.id_of(2)),
        (g(SALES), epoch(1), scene.id_of_group(DOCS)),
        (g(EVERYONE), epoch(1), scene.id_of_group(ENG)),
    ];
    assert_eq!(slots, expected);
    assert!(scene.reach(1).contains(&(g(SALES), 1)));
    assert!(!scene.reach(1).contains(&(g(ENG), 2)));
}

// ---- keys that are due themselves --------------------------------------------------------------------------

#[test]
fn nobody_seals_to_a_key_that_is_due() {
    // Anna's laptop is stolen, so her own key is due, and so are the keys of her groups.
    let mut scene = Scene::new();
    scene.members.insert(m(1), MemberKey::Due);
    scene.due_from(DOCS);
    let stolen = scene.id_of(1);
    let report = scene.run();
    assert_eq!(report.keys.len(), 3);
    let anna = pending(DOCS, Receiver::Member(m(1)), PendingWhy::MemberKeyDue);
    assert_eq!(report.pending, vec![anna]);
    assert!(report.wraps.iter().all(|wrap| wrap.to != stolen));

    // An hour later her phone makes her new key. Now Dora, who has the key of Docs, wraps it to Anna.
    scene.new_key_of(1);
    scene.ring = scene.ring_of(4);
    let report = scene.run();
    assert_eq!(made(&report), vec![]);
    assert_eq!(report.wraps.len(), 1);
    assert_eq!(report.wraps[0].slot(), (g(DOCS), epoch(2), scene.id_of(1)));
}

#[test]
fn a_key_that_somebody_else_makes_is_waited_for() {
    // This device may make the key of Engineering, not that of Docs below it.
    let mut scene = Scene::new();
    scene.leaves(4, DOCS);
    scene.groups.insert(g(DOCS), Stands::DueElsewhere);
    scene.groups.insert(g(EVERYONE), Stands::Good);
    let report = scene.run();
    assert_eq!(made(&report), vec![(g(ENG), 2)]);
    let expected = [
        pending(DOCS, Receiver::Member(m(1)), PendingWhy::GroupKeyDue),
        pending(ENG, Receiver::Group(g(DOCS)), PendingWhy::ChildKeyDue),
    ];
    assert_eq!(report.pending, expected);
    let old = scene.id_of_group(DOCS);
    assert!(report.wraps.iter().all(|wrap| wrap.to != old));
}

#[test]
fn a_key_that_nobody_could_open_is_not_made() {
    let mut scene = Scene::new();
    scene.leaves(4, DOCS);
    scene.members.insert(m(1), MemberKey::Due);
    let report = scene.run();
    assert_eq!(report.not_made, vec![g(DOCS)]);
    assert_eq!(made(&report), vec![(g(ENG), 2), (g(EVERYONE), 2)]);
    let expected = [
        pending(DOCS, Receiver::Member(m(1)), PendingWhy::MemberKeyDue),
        pending(ENG, Receiver::Group(g(DOCS)), PendingWhy::ChildKeyDue),
    ];
    assert_eq!(report.pending, expected);
    // The next run makes it as soon as Anna has a key.
    scene.new_key_of(1);
    let report = scene.run();
    assert_eq!(made(&report), vec![(g(DOCS), 2)]);
    assert_eq!(report.wraps.len(), 2, "Anna, and Docs in Engineering");
}

#[test]
fn a_group_without_an_answer_is_an_error_and_not_a_good_key() {
    let mut scene = Scene::new();
    scene.groups.remove(&g(SALES));
    let before = scene.tree.clone();
    assert_eq!(scene.try_run(), Err(TreeError::NoAnswer(g(SALES))));
    // Good, but the log names no key.
    scene.groups.insert(g(SALES), Stands::Good);
    scene.tree.named.remove(&(g(SALES), epoch(1)));
    assert_eq!(scene.try_run(), Err(TreeError::NoAnswer(g(SALES))));
    scene.tree = before;
    assert_eq!(scene.try_run(), Ok(Report::default()));
}

// ---- keys that do not work, caps, randomness ---------------------------------------------------------------

#[test]
fn a_member_whose_key_does_not_work_is_pending_and_the_rest_is_done() {
    let mut scene = Scene::new();
    for n in [6, 7, 8, 9] {
        scene.shape.add_member(&g(DOCS), m(n)).unwrap();
    }
    // 6 has no key. The key of 7 is of a suite that the policy does not write, that of 8 of one that nobody
    // knows. 9 is fine.
    let old = person(7, SUITE_HYBRID_768, &mut scene.rng);
    scene.members.insert(m(7), MemberKey::Good(old.public));
    let mut unknown = person(8, FAST, &mut scene.rng).public;
    unknown.suite = SuiteId(0x7777);
    scene.members.insert(m(8), MemberKey::Good(unknown));
    scene.add_person(9);
    let report = scene.run();
    assert_eq!(report.wraps.len(), 1);
    assert_eq!(report.wraps[0].to, scene.id_of(9));
    let whys: Vec<_> = report.pending.iter().map(|p| (p.to, p.why)).collect();
    assert_eq!(whys.len(), 3);
    assert_eq!(whys[0], (Receiver::Member(m(6)), PendingWhy::NoMemberKey));
    assert_eq!(whys[1].0, Receiver::Member(m(7)));
    assert!(matches!(whys[1].1, PendingWhy::Refused(_)));
    assert_eq!(whys[2], (Receiver::Member(m(8)), PendingWhy::BadKey));
}

#[test]
fn too_many_wraps_are_an_error_and_change_nothing() {
    let default = TreeLimits::default;
    let few_at_once = TreeLimits {
        max_plan_wraps: 3,
        ..default()
    };
    let few_in_all = TreeLimits {
        max_wraps: 5,
        ..default()
    };
    for (limits, what, len, max) in [
        (few_at_once, "wraps-per-plan", 4, 3),
        (few_in_all, "wraps", 8, 5),
    ] {
        let mut scene = Scene::without_keys();
        scene.limits = limits;
        assert_eq!(scene.try_run(), Err(TreeError::TooMany { what, len, max }));
        assert_eq!(scene.tree, KeyTree::new());
        assert!(scene.ring.is_empty());
    }
}

#[test]
fn a_failed_random_source_changes_nothing() {
    let mut scene = Scene::new();
    scene.leaves(4, DOCS);
    let (before, ring_before) = (scene.tree.clone(), scene.ring.len());
    // Enough for the first key, not for all.
    scene.rng.fail_after = Some(scene.rng.drawn + 500);
    let exhausted = StrongError::Entropy(EntropyError::Exhausted);
    assert_eq!(scene.try_run(), Err(TreeError::Keys(exhausted)));
    assert_eq!(scene.tree, before);
    assert_eq!(scene.ring.len(), ring_before);
}

#[test]
fn a_suite_that_the_policy_does_not_write_is_refused_before_a_key_is_made() {
    let mut scene = Scene::without_keys();
    scene.suite = SUITE_CLASSIC;
    let drawn = scene.rng.drawn;
    let outcome = scene.try_run().unwrap_err();
    let refused = matches!(
        outcome,
        TreeError::Keys(StrongError::Crypto(CryptoError::Refused(_)))
    );
    assert!(refused, "{outcome:?}");
    assert_eq!(scene.rng.drawn, drawn);
}

#[test]
fn the_largest_number_has_no_next_one() {
    let mut scene = Scene::new();
    let last = epoch(u32::MAX);
    let public = scene.tree.current(&g(SALES)).unwrap().public.clone();
    let key = KeyRecord {
        group: g(SALES),
        epoch: last,
        public,
    };
    scene.tree.named.insert((g(SALES), last), key);
    scene.due_from(SALES);
    assert_eq!(scene.try_run(), Err(TreeError::EpochOverflow));
}

#[test]
fn the_default_suite_is_the_strongest_and_a_group_key_works_under_it() {
    assert_eq!(default_suite().unwrap(), SUITE_STRONG_1024);
    let mut rng = TestRng::new(5);
    let anna = person(1, SUITE_STRONG_1024, &mut rng);
    let mut shape = Shape::new();
    shape.add_group(g(1), None).unwrap();
    shape.add_group(g(2), Some(g(1))).unwrap();
    shape.add_member(&g(2), anna.id).unwrap();
    let mut scene = Scene::of(shape, BTreeMap::from([(anna.id, anna)]), rng);
    scene.suite = default_suite().unwrap();
    assert_eq!(scene.run().wraps.len(), 2);
    let mut keys = scene.tree.keys();
    assert!(keys.all(|key| key.public.suite == SUITE_STRONG_1024));
    assert_eq!(scene.reach(1).len(), 2);
}

#[test]
fn a_chain_of_seventeen_groups_opens_from_the_bottom() {
    let mut rng = TestRng::new(3);
    let people = crate::testkit::people(&[1, 2], &mut rng);
    let mut shape = Shape::new();
    shape.add_group(g(0), None).unwrap();
    for n in 1..=16u8 {
        shape.add_group(g(n), Some(g(n - 1))).unwrap();
    }
    shape.add_member(&g(16), m(1)).unwrap();
    shape.add_member(&g(16), m(2)).unwrap();
    let mut scene = Scene::of(shape, people, rng);
    scene.run();
    assert_eq!(scene.reach(1).len(), 17);
    // Who leaves at the bottom makes the whole chain new.
    scene.leaves(1, 16);
    let report = scene.run();
    let order: Vec<_> = report.keys.iter().map(|key| key.group).collect();
    assert_eq!(order, (0..=16u8).rev().map(g).collect::<Vec<_>>());
    assert!(scene.reach(1).iter().all(|(_, epoch)| *epoch == 1));
    let two = &scene.people[&m(2)].secret;
    let ring = unlock(&scene.tree, &[two], &scene.policy).unwrap().ring;
    assert!((0..=16u8).all(|n| ring.has(&g(n), epoch(2))));
}

// ---- the parts for the server ------------------------------------------------------------------------------

#[test]
fn the_parts_have_everything_once_and_no_wrap_before_its_key() {
    let mut scene = Scene::new();
    scene.leaves(4, DOCS);
    // One wrap of a key that is not new, too.
    scene.add_person(6);
    scene.shape.add_member(&g(SALES), m(6)).unwrap();
    let report = scene.run();
    assert_eq!((report.keys.len(), report.wraps.len()), (3, 7));
    for most_keys in 1..=4 {
        for most_wraps in 1..=8 {
            let parts = report.parts(most_keys, most_wraps);
            let mut named = Vec::new();
            let mut wraps = Vec::new();
            for part in &parts {
                assert!(part.keys.len() <= most_keys && part.wraps.len() <= most_wraps);
                assert!(!part.keys.is_empty() || !part.wraps.is_empty());
                named.extend(part.keys.iter().map(|key| (key.group, key.epoch)));
                for wrap in &part.wraps {
                    let of = (wrap.group, wrap.epoch);
                    let new = report.keys.iter().any(|key| (key.group, key.epoch) == of);
                    assert!(!new || named.contains(&of), "{most_keys} {most_wraps}");
                    wraps.push((*wrap).clone());
                }
            }
            assert_eq!(wraps, report.wraps);
            assert_eq!(named.len(), report.keys.len());
        }
    }
    assert_eq!(report.parts(4, 1000).len(), 1);
    assert!(Report::default().parts(4, 1000).is_empty());
}
