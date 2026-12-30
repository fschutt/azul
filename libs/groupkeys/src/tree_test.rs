use azlin_keys::strong::hierarchy::{group_ctx, new_group_key};
use azlin_keys::strong::{self, Signer, StrongEnvelope, StrongError, Target, STRONG_SUITE};
use azlin_keys::KeyId;
use azul_crypto::CryptoError;

use crate::error::TreeError;
use crate::limits::TreeLimits;
use crate::testkit::{device, epoch, g, m, Scene, DOCS, ENG, EVERYONE, SALES};
use crate::tree::{unlock, KeyRecord, KeyRing, KeyTree, ReadTree, Refused, WhyRefused};
use crate::wrap::{open_wrap, seal_key, KeyRef, Wrap};

fn rows(tree: &KeyTree) -> (Vec<KeyRecord>, Vec<Wrap>) {
    (
        tree.keys().cloned().collect(),
        tree.wraps().cloned().collect(),
    )
}

fn read(named: Vec<KeyRecord>, stored: Vec<Wrap>) -> ReadTree {
    KeyTree::read(named, stored, &TreeLimits::default()).unwrap()
}

/// The same envelope with one byte of the sealed part changed.
fn broken(scene: &Scene, wrap: &Wrap) -> Wrap {
    let mut bytes = wrap.envelope.to_bytes();
    let head = 4 + 1 + 16 + 2 + wrap.envelope.ctx().to_string().len() + 4;
    bytes[head + wrap.envelope.sealed_len() - 1] ^= 1;
    Wrap {
        envelope: StrongEnvelope::from_bytes(&scene.policy, &bytes).unwrap(),
        ..wrap.clone()
    }
}

// ---- what the server delivers ------------------------------------------------------------------------------

#[test]
fn the_named_keys_and_the_stored_wraps_make_the_same_tree() {
    let mut scene = Scene::new();
    scene.leaves(4, DOCS);
    scene.run();
    let (named, stored) = rows(&scene.tree);
    let again = read(named, stored);
    assert_eq!(again.tree, scene.tree);
    assert_eq!(again.refused, vec![]);
}

#[test]
fn a_group_key_that_only_a_row_names_is_refused() {
    // The server makes a key for Sales, seals it to Sven and calls it number 2. The log names number 1.
    let mut scene = Scene::new();
    let (named, stored) = rows(&scene.tree);
    scene.leaves(5, SALES);
    scene.shape.add_member(&g(SALES), m(5)).unwrap();
    let servers = scene.run().wraps;
    let slot = servers[0].slot();
    assert_eq!(slot, (g(SALES), epoch(2), scene.id_of(5)));
    let again = read(named, stored.into_iter().chain(servers).collect());
    let why = WhyRefused::NotNamed;
    assert!(again.refused.contains(&Refused { slot, why }));
    assert_eq!(again.tree.current(&g(SALES)).unwrap().epoch, epoch(1));
}

#[test]
fn an_older_group_key_from_the_server_is_refused() {
    // Dora left, and the server goes on delivering only the wraps from before that.
    let mut scene = Scene::new();
    let (_, before) = rows(&scene.tree);
    scene.leaves(4, DOCS);
    scene.run();
    let (named, _) = rows(&scene.tree);
    let again = read(named, before).tree;
    let newest = again.current(&g(DOCS)).unwrap().epoch;
    assert_eq!(newest, epoch(2), "the log says which one is the newest");
    let anna = &scene.people[&m(1)].secret;
    let ring = unlock(&again, &[anna], &scene.policy).unwrap().ring;
    assert!(ring.has(&g(DOCS), epoch(1)));
    assert!(
        !ring.has(&g(DOCS), newest),
        "Anna sees that hers is missing"
    );
}

#[test]
fn a_wrap_at_another_place_is_refused_and_the_others_are_read() {
    let scene = Scene::new();
    let (named, stored) = rows(&scene.tree);
    let at = |place: &dyn Fn(&mut Wrap)| {
        let mut moved = stored.clone();
        place(&mut moved[0]);
        read(named.clone(), moved)
    };
    let other_group = at(&|wrap| wrap.group = g(SALES));
    let other_receiver = at(&|wrap| wrap.to = KeyId::from_bytes([7; 32]));
    for again in [other_group, other_receiver] {
        assert_eq!(again.refused.len(), 1);
        assert_eq!(again.refused[0].why, WhyRefused::OtherPlace);
        assert_eq!(again.tree.wrap_count(), stored.len() - 1);
    }
    let twice = stored.iter().chain(&stored[..1]).cloned().collect();
    let again = read(named, twice);
    let (slot, why) = (stored[0].slot(), WhyRefused::Twice);
    assert_eq!(again.refused, vec![Refused { slot, why }]);
}

#[test]
fn too_much_and_a_number_twice_are_errors() {
    let scene = Scene::new();
    let (named, stored) = rows(&scene.tree);
    let twice = named.iter().chain(&named[..1]).cloned().collect();
    let outcome = KeyTree::read(twice, vec![], &TreeLimits::default());
    assert_eq!(outcome, Err(TreeError::NamedTwice(named[0].group)));
    let few_wraps = TreeLimits {
        max_wraps: 2,
        ..TreeLimits::default()
    };
    let few_keys = TreeLimits {
        max_keys: 2,
        ..TreeLimits::default()
    };
    for (limits, what) in [(few_wraps, "wraps"), (few_keys, "keys")] {
        let outcome = KeyTree::read(named.clone(), stored.clone(), &limits).unwrap_err();
        assert!(matches!(outcome, TreeError::TooMany { what: is, .. } if is == what));
    }
}

// ---- what opens --------------------------------------------------------------------------------------------

#[test]
fn a_wrap_opens_only_at_its_place_and_for_its_receiver() {
    let scene = Scene::new();
    let anna = &scene.people[&m(1)].secret;
    let slot = (g(DOCS), epoch(1), scene.id_of(1));
    let wrap = &scene.tree.wraps[&slot];
    let named = &scene.tree.current(&g(DOCS)).unwrap().public;
    assert!(open_wrap(&scene.policy, wrap, named, anna).is_ok());

    let as_another = |group, number| Wrap {
        group: g(group),
        epoch: epoch(number),
        ..wrap.clone()
    };
    for moved in [as_another(ENG, 1), as_another(DOCS, 2)] {
        let outcome = open_wrap(&scene.policy, &moved, named, anna);
        assert_eq!(outcome.err(), Some(StrongError::CtxMismatch));
    }
    let ben = &scene.people[&m(2)].secret;
    let outcome = open_wrap(&scene.policy, wrap, named, ben);
    let wrong_key = StrongError::Crypto(CryptoError::WrongKey);
    assert_eq!(outcome.err(), Some(wrong_key));
}

#[test]
fn a_wrong_key_in_a_wrap_does_not_open_and_says_who_made_it() {
    // A thief has the device of somebody in Docs. He seals the key of Sales to Anna and says that it is that of Docs.
    let mut scene = Scene::new();
    let secret = scene.ring.get(&g(SALES), epoch(1)).unwrap();
    let thief = crate::testkit::device_keys(9);
    let signer = Signer {
        device: &device(9),
        keys: &thief,
    };
    let to = &scene.people[&m(1)].public;
    let (named, mut stored) = rows(&scene.tree);
    let slot = (g(DOCS), epoch(1), scene.id_of(1));
    let ctx = group_ctx(
        &g(DOCS),
        epoch(1),
        &scene.tree.named[&(g(DOCS), epoch(1))].public,
    );
    let target = Target { to, ctx: &ctx };
    let envelope = strong::wrap(
        &scene.policy,
        &target,
        &secret.to_bytes(),
        &signer,
        &mut scene.rng,
    )
    .unwrap();
    for wrap in stored.iter_mut().filter(|wrap| wrap.slot() == slot) {
        wrap.envelope = envelope.clone();
    }
    // No server and no list can see that. Anna sees it when she opens it.
    let again = read(named, stored);
    assert_eq!(again.refused, vec![]);
    let anna = &scene.people[&m(1)].secret;
    let opened = unlock(&again.tree, &[anna], &scene.policy).unwrap();
    assert!(opened.ring.is_empty());
    assert_eq!(opened.failed.len(), 1);
    assert_eq!(
        (opened.failed[0].slot, opened.failed[0].made_by),
        (slot, device(9))
    );
    assert!(matches!(opened.failed[0].why, StrongError::Key(_)));
}

#[test]
fn a_wrap_of_the_key_that_lost_does_not_count() {
    // Two laptops made a key 1 of Docs at the same time, and the log has the other one.
    let mut scene = Scene::new();
    let (named, mut stored) = rows(&scene.tree);
    let (_, lost) = new_group_key(STRONG_SUITE, &mut scene.rng).unwrap();
    let key = KeyRef {
        group: g(DOCS),
        epoch: epoch(1),
        secret: &lost,
    };
    let laptop = crate::testkit::device_keys(9);
    let signer = Signer {
        device: &device(9),
        keys: &laptop,
    };
    let to = &scene.people[&m(1)].public;
    let of_the_lost = seal_key(&scene.policy, &key, to, &signer, &mut scene.rng).unwrap();
    let slot = of_the_lost.slot();
    for wrap in stored.iter_mut().filter(|wrap| wrap.slot() == slot) {
        *wrap = of_the_lost.clone();
    }
    let again = read(named, stored);
    let why = WhyRefused::OtherPlace;
    assert_eq!(again.refused, vec![Refused { slot, why }]);
}

#[test]
fn a_changed_wrap_is_listed_and_the_others_still_open() {
    let mut scene = Scene::new();
    // Anna is in the Docs team and, now, in Sales.
    scene.shape.add_member(&g(SALES), m(1)).unwrap();
    scene.run();
    let slot = (g(DOCS), epoch(1), scene.id_of(1));
    let changed = broken(&scene, &scene.tree.wraps[&slot]);
    scene.tree.wraps.insert(slot, changed);
    let anna = &scene.people[&m(1)].secret;
    let opened = unlock(&scene.tree, &[anna], &scene.policy).unwrap();
    assert_eq!(opened.failed.len(), 1);
    assert_eq!(opened.failed[0].slot, slot);
    let auth_failed = StrongError::Crypto(CryptoError::AuthFailed);
    assert_eq!(opened.failed[0].why, auth_failed);
    // Sales and Everyone open through the second wrap. The Docs key and Engineering do not.
    let held: Vec<_> = opened.ring.held().collect();
    assert_eq!(held, vec![(g(EVERYONE), epoch(1)), (g(SALES), epoch(1))]);
}

#[test]
fn an_older_key_of_her_own_opens_what_was_sealed_to_it() {
    // Anna's key is new since yesterday, and nobody has wrapped the key of Docs to it yet.
    let mut scene = Scene::new();
    let old = scene.people.remove(&m(1)).unwrap();
    scene.new_key_of(1);
    let new = &scene.people[&m(1)].secret;
    assert!(unlock(&scene.tree, &[new], &scene.policy)
        .unwrap()
        .ring
        .is_empty());
    let both = unlock(&scene.tree, &[new, &old.secret], &scene.policy).unwrap();
    assert_eq!(both.ring.len(), 3);
}

#[test]
fn wraps_are_found_by_group_and_number() {
    let mut scene = Scene::new();
    scene.leaves(4, DOCS);
    scene.run();
    let count = |group, number| scene.tree.wraps_at(g(group), epoch(number)).count();
    assert_eq!(
        count(DOCS, 1),
        2,
        "the old ones stay until somebody deletes them"
    );
    assert_eq!(count(DOCS, 2), 1);
    assert_eq!(count(EVERYONE, 2), 3);
    assert_eq!(count(SALES, 2), 0);
    assert_eq!(scene.tree.wrap_count(), 8 + 6);
}

#[test]
fn a_ring_says_which_keys_it_has_and_shows_none() {
    let scene = Scene::new();
    let ring = scene.ring_of(1);
    assert_eq!(ring.len(), 3);
    assert!(ring.has(&g(ENG), epoch(1)));
    assert!(!ring.has(&g(ENG), epoch(2)));
    assert_eq!(format!("{ring:?}"), "KeyRing(3 keys, ..)");
    assert!(KeyRing::new().is_empty());
}
