use std::collections::BTreeSet;

use azul_crypto::registry::{SUITE_CLASSIC, SUITE_HYBRID_768, SUITE_STRONG_1024};
use azul_crypto::{CryptoError, PeerRule, Policy, SuiteId};

use crate::error::TreeError;
use crate::ids::Epoch;
use crate::limits::TreeLimits;
use crate::reconcile::{default_suite, reconcile, Inputs, PendingWhy};
use crate::shape::Shape;
use crate::testkit::{
    g, m, people, person, publics, run, Scene, TestRng, DOCS, ENG, EVERYONE, FAST, SALES,
};
use crate::tree::{unlock, KeyRing, KeyTree};
use crate::wrap::{open_wrap, WrapTo};

fn epoch(n: u32) -> Epoch {
    Epoch::new(n).unwrap()
}

#[test]
fn the_first_run_makes_a_key_per_group_and_the_wraps_go_up() {
    let mut rng = TestRng::new(1);
    let people = people(&[1, 2, 3, 4, 5], &mut rng);
    let shape = crate::testkit::company();
    let mut tree = KeyTree::new();
    let mut ring = KeyRing::new();
    let report = run(&mut tree, &mut ring, &shape, &publics(&people), &mut rng);
    let created: BTreeSet<_> = report.created.iter().copied().collect();
    assert_eq!(
        created,
        BTreeSet::from([g(EVERYONE), g(ENG), g(DOCS), g(SALES)])
    );
    assert!(report.rekeyed.is_empty() && report.retired.is_empty() && report.pending.is_empty());
    assert_eq!(report.keys.len(), 4);
    // Docs: two members. Engineering: a member and the Docs key. Everyone: a member, the
    // Engineering key and the Sales key. Sales: a member.
    assert_eq!(report.added.len(), 2 + 2 + 3 + 1);
    assert_eq!(tree.wrap_count(), 8);
    assert!(tree
        .wraps()
        .any(|w| w.group == g(ENG) && w.to == WrapTo::Group(g(DOCS), epoch(1))));
    assert!(tree
        .wraps()
        .any(|w| w.group == g(EVERYONE) && w.to == WrapTo::Group(g(SALES), epoch(1))));
    // The maker holds every new key.
    assert_eq!(ring.len(), 4);
}

#[test]
fn membership_goes_up_and_never_down() {
    let scene = Scene::new();
    // Anna is in the Docs team and reaches the groups above it.
    assert_eq!(
        scene.reach(1),
        vec![(g(EVERYONE), 1), (g(ENG), 1), (g(DOCS), 1)]
    );
    // Ben is in Engineering: Engineering and Everyone, not the Docs team below.
    assert_eq!(scene.reach(2), vec![(g(EVERYONE), 1), (g(ENG), 1)]);
    assert_eq!(scene.reach(3), vec![(g(EVERYONE), 1)]);
    assert_eq!(scene.reach(5), vec![(g(EVERYONE), 1), (g(SALES), 1)]);
}

#[test]
fn somebody_outside_every_group_opens_nothing() {
    let mut scene = Scene::new();
    scene.add_person(9);
    assert!(scene.reach(9).is_empty());
}

#[test]
fn a_new_member_costs_one_wrap() {
    let mut scene = Scene::new();
    scene.add_person(6);
    scene.shape.add_member(&g(DOCS), m(6)).unwrap();
    let report = scene.run();
    assert_eq!(report.added.len(), 1);
    assert_eq!(report.added[0].to, WrapTo::Member(m(6)));
    assert!(report.created.is_empty() && report.rekeyed.is_empty() && report.retired.is_empty());
    assert_eq!(
        scene.reach(6),
        vec![(g(EVERYONE), 1), (g(ENG), 1), (g(DOCS), 1)]
    );
}

#[test]
fn without_the_secret_the_wrap_is_pending_and_a_holder_does_it_later() {
    let mut scene = Scene::new();
    scene.add_person(6);
    scene.shape.add_member(&g(DOCS), m(6)).unwrap();
    // An admin who is in no group holds no key.
    scene.ring = KeyRing::new();
    let before = scene.tree.clone();
    let report = scene.run();
    assert!(report.added.is_empty());
    assert_eq!(report.pending.len(), 1);
    assert_eq!(report.pending[0].why, PendingWhy::NoGroupSecret);
    assert_eq!(report.pending[0].group, g(DOCS));
    assert_eq!(report.pending[0].to, WrapTo::Member(m(6)));
    assert_eq!(scene.tree, before);
    // Anna holds the Docs key. Her ring comes from the stored wraps.
    scene.ring = scene.ring_of(1);
    let report = scene.run();
    assert_eq!(report.added.len(), 1);
    assert!(report.pending.is_empty());
    assert_eq!(scene.reach(6).len(), 3);
}

#[test]
fn a_second_run_changes_nothing() {
    let mut scene = Scene::new();
    let before = scene.tree.clone();
    let report = scene.run();
    assert!(report.is_empty());
    assert!(report.pending.is_empty());
    assert_eq!(scene.tree, before);
}

#[test]
fn a_removal_rekeys_the_group_and_the_groups_above_only() {
    let mut scene = Scene::new();
    let dora_before = scene.ring_of(4);
    assert_eq!(dora_before.len(), 3);
    scene.shape.remove_member(&g(DOCS), &m(4)).unwrap();
    let report = scene.run();

    // Docs, Engineering and Everyone get epoch 2, the deepest first. Sales is not touched.
    let order: Vec<_> = report
        .rekeyed
        .iter()
        .map(|r| (r.group, r.from.get(), r.to.get()))
        .collect();
    assert_eq!(
        order,
        vec![(g(DOCS), 1, 2), (g(ENG), 1, 2), (g(EVERYONE), 1, 2)]
    );
    assert!(report.created.is_empty());
    assert_eq!(scene.tree.current(&g(SALES)).unwrap().epoch, epoch(1));
    // New wraps: Docs 1 (Anna), Engineering 2 (Ben, Docs), Everyone 3 (Clara, Engineering, Sales).
    assert_eq!(report.added.len(), 1 + 2 + 3);
    assert_eq!(
        report.retired,
        vec![(g(DOCS), epoch(1), WrapTo::Member(m(4)))]
    );
    assert!(report.pending.is_empty());

    // Dora reaches nothing any more.
    assert!(scene.reach(4).is_empty());
    // The keys she had are epoch 1. They do not open the new wrap of the Docs key in Engineering.
    let wrap = scene
        .tree
        .wraps()
        .find(|w| w.group == g(ENG) && w.epoch == epoch(2) && matches!(w.to, WrapTo::Group(..)))
        .unwrap();
    let old_docs = dora_before.get(&g(DOCS), epoch(1)).unwrap();
    let err = open_wrap(&Policy::strongest(), wrap, old_docs).unwrap_err();
    assert_eq!(err, TreeError::Crypto(CryptoError::WrongKey));
    // Anna keeps the history and gets the new epoch.
    assert_eq!(
        scene.reach(1),
        vec![
            (g(EVERYONE), 1),
            (g(EVERYONE), 2),
            (g(ENG), 1),
            (g(ENG), 2),
            (g(DOCS), 1),
            (g(DOCS), 2)
        ]
    );
    // The sibling group keeps its key and its member reads the new Everyone key.
    assert_eq!(
        scene.reach(5),
        vec![(g(EVERYONE), 1), (g(EVERYONE), 2), (g(SALES), 1)]
    );
}

#[test]
fn a_member_removed_from_a_top_group_rekeys_only_that_group() {
    let mut scene = Scene::new();
    scene.shape.remove_member(&g(EVERYONE), &m(3)).unwrap();
    let report = scene.run();
    let order: Vec<_> = report.rekeyed.iter().map(|r| r.group).collect();
    assert_eq!(order, vec![g(EVERYONE)]);
    assert!(scene.reach(3).is_empty());
}

#[test]
fn a_group_that_moves_ends_the_old_parent_and_joins_the_new() {
    let mut scene = Scene::new();
    // Sven is in Sales and holds the Sales key.
    scene.ring = scene.ring_of(5);
    scene.shape.move_group(&g(DOCS), Some(g(SALES))).unwrap();
    let report = scene.run();
    let order: Vec<_> = report
        .rekeyed
        .iter()
        .map(|r| (r.group, r.to.get()))
        .collect();
    assert_eq!(order, vec![(g(ENG), 2), (g(EVERYONE), 2)]);
    // Sales gets the Docs key from Sven's ring: one wrap, no rekey of Sales.
    assert!(report
        .added
        .iter()
        .any(|w| w.group == g(SALES) && w.to == WrapTo::Group(g(DOCS), epoch(1))));
    assert_eq!(scene.tree.current(&g(SALES)).unwrap().epoch, epoch(1));
    assert!(report.pending.is_empty());
    assert!(report
        .retired
        .contains(&(g(ENG), epoch(1), WrapTo::Group(g(DOCS), epoch(1)))));
    // Anna now reaches Sales and Everyone through the Docs team, and no Engineering key.
    let reach = scene.reach(1);
    assert!(
        reach.contains(&(g(SALES), 1))
            && reach.contains(&(g(DOCS), 1))
            && reach.contains(&(g(EVERYONE), 2))
    );
    assert!(reach.iter().all(|(group, _)| *group != g(ENG)));
    // Ben, in Engineering, no longer reaches Docs, and still Everyone.
    assert_eq!(
        scene.reach(2),
        vec![(g(EVERYONE), 1), (g(EVERYONE), 2), (g(ENG), 1), (g(ENG), 2)]
    );
}

#[test]
fn a_move_without_the_new_parents_key_leaves_the_wrap_pending() {
    let mut scene = Scene::new();
    scene.ring = KeyRing::new();
    scene.shape.move_group(&g(DOCS), Some(g(SALES))).unwrap();
    let report = scene.run();
    assert!(report
        .pending
        .iter()
        .any(|p| p.group == g(SALES) && p.why == PendingWhy::NoGroupSecret));
    // A holder of the Sales key finishes it.
    scene.ring = scene.ring_of(5);
    let report = scene.run();
    assert_eq!(report.added.len(), 1);
    assert!(report.pending.is_empty());
}

#[test]
fn a_deleted_group_retires_its_wraps_and_rekeys_the_groups_above() {
    let mut scene = Scene::new();
    scene.shape.remove_group(&g(DOCS)).unwrap();
    let report = scene.run();
    assert_eq!(report.dropped, vec![g(DOCS)]);
    let order: Vec<_> = report.rekeyed.iter().map(|r| r.group).collect();
    assert_eq!(order, vec![g(ENG), g(EVERYONE)]);
    assert!(scene.tree.current(&g(DOCS)).is_none());
    assert!(report
        .retired
        .contains(&(g(DOCS), epoch(1), WrapTo::Member(m(1)))));
    assert!(report
        .retired
        .contains(&(g(ENG), epoch(1), WrapTo::Group(g(DOCS), epoch(1)))));
    // Anna is in no group now.
    assert!(scene.reach(1).is_empty());
}

#[test]
fn a_forced_rekey_rotates_the_path_and_changes_no_shape() {
    let mut scene = Scene::new();
    let policy = Policy::strongest();
    let limits = TreeLimits::default();
    let keys = publics(&scene.people);
    let force = [g(DOCS)];
    let inputs = Inputs {
        shape: &scene.shape,
        members: &keys,
        policy: &policy,
        limits: &limits,
        suite: FAST,
        force_rekey: &force,
    };
    let report = reconcile(&mut scene.tree, &mut scene.ring, &inputs, &mut scene.rng).unwrap();
    let order: Vec<_> = report.rekeyed.iter().map(|r| r.group).collect();
    assert_eq!(order, vec![g(DOCS), g(ENG), g(EVERYONE)]);
    assert!(report.retired.is_empty());
    assert_eq!(scene.tree.current(&g(SALES)).unwrap().epoch, epoch(1));
}

#[test]
fn a_forced_group_that_does_not_exist_is_an_error_and_changes_nothing() {
    let mut scene = Scene::new();
    let policy = Policy::strongest();
    let limits = TreeLimits::default();
    let keys = publics(&scene.people);
    let force = [g(77)];
    let before = scene.tree.clone();
    let inputs = Inputs {
        shape: &scene.shape,
        members: &keys,
        policy: &policy,
        limits: &limits,
        suite: FAST,
        force_rekey: &force,
    };
    let err = reconcile(&mut scene.tree, &mut scene.ring, &inputs, &mut scene.rng).unwrap_err();
    assert_eq!(err, TreeError::UnknownGroup(g(77)));
    assert_eq!(scene.tree, before);
}

#[test]
fn a_member_without_a_key_is_pending_and_the_rest_is_done() {
    let mut scene = Scene::new();
    scene.shape.add_member(&g(DOCS), m(6)).unwrap();
    scene.shape.add_member(&g(SALES), m(7)).unwrap();
    scene.add_person(7);
    let report = scene.run();
    assert_eq!(report.added.len(), 1);
    assert_eq!(report.pending.len(), 1);
    assert_eq!(report.pending[0].why, PendingWhy::NoMemberKey);
    assert_eq!(report.pending[0].to, WrapTo::Member(m(6)));
    // The key arrives. The ring of the first run still holds the secrets.
    scene.add_person(6);
    let report = scene.run();
    assert_eq!(report.added.len(), 1);
    assert!(report.pending.is_empty());
    assert_eq!(scene.reach(6).len(), 3);
}

#[test]
fn a_weaker_member_key_is_refused_and_a_peer_rule_allows_it_visibly() {
    let mut scene = Scene::new();
    let old = person(6, SUITE_HYBRID_768, &mut scene.rng);
    scene.shape.add_member(&g(DOCS), old.id).unwrap();
    let mut keys = publics(&scene.people);
    keys.insert(old.id, old.public.clone());
    let limits = TreeLimits::default();

    // Without a rule the policy refuses. The wrap stays pending and the others are fine.
    let policy = Policy::strongest().at(1_000_000);
    let inputs = Inputs {
        shape: &scene.shape,
        members: &keys,
        policy: &policy,
        limits: &limits,
        suite: FAST,
        force_rekey: &[],
    };
    let report = reconcile(&mut scene.tree, &mut scene.ring, &inputs, &mut scene.rng).unwrap();
    assert!(report.added.is_empty() && report.weaker.is_empty());
    assert_eq!(report.pending.len(), 1);
    assert!(matches!(report.pending[0].why, PendingWhy::Refused(_)));

    // With a rule for this one member it is written, and the use is in the report.
    let rule = PeerRule::new(
        &old.id.to_hex(),
        &[SUITE_HYBRID_768],
        &[],
        "an old phone",
        "admin",
        1_000_000,
    )
    .unwrap();
    let policy = Policy::strongest().at(1_000_000).with_peer_rule(rule);
    let inputs = Inputs {
        shape: &scene.shape,
        members: &keys,
        policy: &policy,
        limits: &limits,
        suite: FAST,
        force_rekey: &[],
    };
    let report = reconcile(&mut scene.tree, &mut scene.ring, &inputs, &mut scene.rng).unwrap();
    assert_eq!(report.added.len(), 1);
    assert_eq!(report.weaker.len(), 1);
    assert_eq!(report.weaker[0].peer, old.id.to_hex());
    assert!(report.pending.is_empty());

    // The member opens it with a policy that reads the old suite.
    let reads = Policy::strongest().reading_old().at(1_000_000);
    let opened = unlock(&scene.tree, &old.id, &old.secret, &reads, &limits);
    assert!(opened.failed.is_empty());
    assert_eq!(opened.ring.len(), 3);
}

#[test]
fn a_key_of_an_unknown_suite_is_pending_and_never_a_crash() {
    let mut scene = Scene::new();
    scene.add_person(6);
    let mut keys = publics(&scene.people);
    if let Some(key) = keys.get_mut(&m(6)) {
        key.suite = SuiteId(0x7777);
    }
    scene.shape.add_member(&g(DOCS), m(6)).unwrap();
    let policy = Policy::strongest();
    let limits = TreeLimits::default();
    let inputs = Inputs {
        shape: &scene.shape,
        members: &keys,
        policy: &policy,
        limits: &limits,
        suite: FAST,
        force_rekey: &[],
    };
    let report = reconcile(&mut scene.tree, &mut scene.ring, &inputs, &mut scene.rng).unwrap();
    assert_eq!(report.pending.len(), 1);
    assert_eq!(report.pending[0].why, PendingWhy::BadKey);
}

#[test]
fn too_many_wraps_in_one_call_is_an_error_and_changes_nothing() {
    let mut rng = TestRng::new(1);
    let people = people(&[1, 2, 3, 4, 5], &mut rng);
    let shape = crate::testkit::company();
    let mut tree = KeyTree::new();
    let mut ring = KeyRing::new();
    let limits = TreeLimits {
        max_plan_wraps: 3,
        ..TreeLimits::default()
    };
    let policy = Policy::strongest();
    let keys = publics(&people);
    let inputs = Inputs {
        shape: &shape,
        members: &keys,
        policy: &policy,
        limits: &limits,
        suite: FAST,
        force_rekey: &[],
    };
    let err = reconcile(&mut tree, &mut ring, &inputs, &mut rng).unwrap_err();
    assert_eq!(
        err,
        TreeError::TooMany {
            what: "wraps-per-plan",
            len: 4,
            max: 3
        }
    );
    assert_eq!(tree, KeyTree::new());
    assert!(ring.is_empty());
}

#[test]
fn a_tree_over_the_wrap_cap_is_an_error_and_changes_nothing() {
    let mut rng = TestRng::new(1);
    let people = people(&[1, 2, 3, 4, 5], &mut rng);
    let shape = crate::testkit::company();
    let mut tree = KeyTree::new();
    let mut ring = KeyRing::new();
    let limits = TreeLimits {
        max_wraps: 5,
        ..TreeLimits::default()
    };
    let policy = Policy::strongest();
    let keys = publics(&people);
    let inputs = Inputs {
        shape: &shape,
        members: &keys,
        policy: &policy,
        limits: &limits,
        suite: FAST,
        force_rekey: &[],
    };
    let err = reconcile(&mut tree, &mut ring, &inputs, &mut rng).unwrap_err();
    assert_eq!(
        err,
        TreeError::TooMany {
            what: "wraps",
            len: 8,
            max: 5
        }
    );
    assert_eq!(tree, KeyTree::new());
    assert!(ring.is_empty());
}

#[test]
fn a_failed_random_source_changes_nothing() {
    let mut scene = Scene::new();
    let before = scene.tree.clone();
    let ring_before = scene.ring.len();
    scene.shape.remove_member(&g(DOCS), &m(4)).unwrap();
    // Enough bytes for the keys, not for all the wraps.
    scene.rng.fail_after = Some(scene.rng.drawn + 3 * 96 + 200);
    let policy = Policy::strongest();
    let limits = TreeLimits::default();
    let keys = publics(&scene.people);
    let inputs = Inputs {
        shape: &scene.shape,
        members: &keys,
        policy: &policy,
        limits: &limits,
        suite: FAST,
        force_rekey: &[],
    };
    let err = reconcile(&mut scene.tree, &mut scene.ring, &inputs, &mut scene.rng).unwrap_err();
    assert_eq!(err, TreeError::Crypto(CryptoError::Rng));
    assert_eq!(scene.tree, before);
    assert_eq!(scene.ring.len(), ring_before);
}

#[test]
fn a_suite_the_policy_may_not_write_is_refused_before_a_key_is_made() {
    let mut rng = TestRng::new(1);
    let people = people(&[1, 2, 3, 4, 5], &mut rng);
    let shape = crate::testkit::company();
    let mut tree = KeyTree::new();
    let mut ring = KeyRing::new();
    let limits = TreeLimits::default();
    let policy = Policy::strongest();
    let keys = publics(&people);
    let drawn = rng.drawn;
    let inputs = Inputs {
        shape: &shape,
        members: &keys,
        policy: &policy,
        limits: &limits,
        suite: SUITE_CLASSIC,
        force_rekey: &[],
    };
    let err = reconcile(&mut tree, &mut ring, &inputs, &mut rng).unwrap_err();
    assert!(
        matches!(err, TreeError::Crypto(CryptoError::Refused(_))),
        "{err:?}"
    );
    assert_eq!(rng.drawn, drawn);
    assert_eq!(tree, KeyTree::new());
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
    let keys = std::collections::BTreeMap::from([(anna.id, anna.public.clone())]);
    let policy = Policy::strongest();
    let limits = TreeLimits::default();
    let inputs = Inputs {
        shape: &shape,
        members: &keys,
        policy: &policy,
        limits: &limits,
        suite: default_suite().unwrap(),
        force_rekey: &[],
    };
    let mut tree = KeyTree::new();
    let mut ring = KeyRing::new();
    let report = reconcile(&mut tree, &mut ring, &inputs, &mut rng).unwrap();
    assert_eq!(report.added.len(), 2);
    assert!(tree.keys().all(|k| k.public.suite == SUITE_STRONG_1024));
    let opened = unlock(&tree, &anna.id, &anna.secret, &policy, &limits);
    assert!(opened.failed.is_empty());
    assert_eq!(opened.ring.len(), 2);
}

#[test]
fn the_same_random_stream_gives_the_same_tree() {
    let a = Scene::new();
    let b = Scene::new();
    assert_eq!(a.tree, b.tree);
}

#[test]
fn a_chain_of_seventeen_groups_opens_from_the_bottom() {
    let mut rng = TestRng::new(3);
    let anna = person(1, FAST, &mut rng);
    let mut shape = Shape::new();
    shape.add_group(g(0), None).unwrap();
    for n in 1..=16u8 {
        shape.add_group(g(n), Some(g(n - 1))).unwrap();
    }
    shape.add_member(&g(16), anna.id).unwrap();
    let keys = std::collections::BTreeMap::from([(anna.id, anna.public.clone())]);
    let policy = Policy::strongest();
    let limits = TreeLimits::default();
    let inputs = Inputs {
        shape: &shape,
        members: &keys,
        policy: &policy,
        limits: &limits,
        suite: FAST,
        force_rekey: &[],
    };
    let mut tree = KeyTree::new();
    let mut ring = KeyRing::new();
    reconcile(&mut tree, &mut ring, &inputs, &mut rng).unwrap();
    let opened = unlock(&tree, &anna.id, &anna.secret, &policy, &limits);
    assert_eq!(opened.ring.len(), 17);
    // A removal at the bottom rekeys the whole chain.
    shape.remove_member(&g(16), &anna.id).unwrap();
    let inputs = Inputs {
        shape: &shape,
        members: &keys,
        policy: &policy,
        limits: &limits,
        suite: FAST,
        force_rekey: &[],
    };
    let report = reconcile(&mut tree, &mut ring, &inputs, &mut rng).unwrap();
    assert_eq!(report.rekeyed.len(), 17);
    assert_eq!(report.rekeyed[0].group, g(16));
    assert_eq!(report.rekeyed[16].group, g(0));
    assert!(unlock(&tree, &anna.id, &anna.secret, &policy, &limits)
        .ring
        .is_empty());
}
