use azul_crypto::{CryptoError, Policy};

use crate::error::TreeError;
use crate::ids::Epoch;
use crate::limits::TreeLimits;
use crate::testkit::{g, m, Scene, DOCS, ENG, EVERYONE, SALES};
use crate::tree::{unlock, KeyRecord, KeyRing, KeyTree};
use crate::wrap::{open_wrap, WrapTo};

fn epoch(n: u32) -> Epoch {
    Epoch::new(n).unwrap()
}

#[test]
fn the_stored_rows_make_the_same_tree() {
    let mut scene = Scene::new();
    scene.shape.remove_member(&g(DOCS), &m(4)).unwrap();
    scene.run();
    let keys: Vec<KeyRecord> = scene.tree.keys().cloned().collect();
    let wraps: Vec<_> = scene.tree.wraps().cloned().collect();
    let again = KeyTree::from_parts(keys, wraps, &TreeLimits::default()).unwrap();
    assert_eq!(again, scene.tree);
}

#[test]
fn bad_rows_are_refused() {
    let scene = Scene::new();
    let keys: Vec<KeyRecord> = scene.tree.keys().cloned().collect();
    let wraps: Vec<_> = scene.tree.wraps().cloned().collect();
    let limits = TreeLimits::default();

    let mut twice = keys.clone();
    twice.push(keys[0].clone());
    assert_eq!(
        KeyTree::from_parts(twice, wraps.clone(), &limits),
        Err(TreeError::BadRecord("key-duplicate"))
    );

    let mut dup = wraps.clone();
    dup.push(wraps[0].clone());
    assert_eq!(
        KeyTree::from_parts(keys.clone(), dup, &limits),
        Err(TreeError::BadRecord("wrap-duplicate"))
    );

    let mut future = wraps.clone();
    future[0].epoch = epoch(5);
    assert_eq!(
        KeyTree::from_parts(keys.clone(), future, &limits),
        Err(TreeError::BadRecord("wrap-from-the-future"))
    );

    let small = TreeLimits {
        max_wraps: 2,
        ..TreeLimits::default()
    };
    assert_eq!(
        KeyTree::from_parts(keys.clone(), wraps.clone(), &small)
            .unwrap_err()
            .code(),
        "tree-too-many"
    );
    let few = TreeLimits {
        max_groups: 2,
        ..TreeLimits::default()
    };
    assert_eq!(
        KeyTree::from_parts(keys, wraps, &few).unwrap_err().code(),
        "tree-too-many"
    );
}

#[test]
fn a_wrap_belongs_to_its_slot() {
    let scene = Scene::new();
    let policy = Policy::strongest();
    let anna = &scene.people[&m(1)];
    let wrap = scene
        .tree
        .wraps()
        .find(|w| w.group == g(DOCS) && w.to == WrapTo::Member(m(1)))
        .unwrap()
        .clone();
    assert!(open_wrap(&policy, &wrap, &anna.secret).is_ok());

    // The envelope moved to another group, another epoch, another key id or another recipient
    // is not opened.
    let mut other_group = wrap.clone();
    other_group.group = g(ENG);
    assert_eq!(
        open_wrap(&policy, &other_group, &anna.secret).unwrap_err(),
        TreeError::Crypto(CryptoError::AuthFailed)
    );
    let mut other_epoch = wrap.clone();
    other_epoch.epoch = epoch(2);
    assert_eq!(
        open_wrap(&policy, &other_epoch, &anna.secret).unwrap_err(),
        TreeError::Crypto(CryptoError::AuthFailed)
    );
    let mut other_key = wrap.clone();
    other_key.key_id = scene.tree.current(&g(ENG)).unwrap().public.key_id();
    assert_eq!(
        open_wrap(&policy, &other_key, &anna.secret).unwrap_err(),
        TreeError::Crypto(CryptoError::AuthFailed)
    );
    let mut other_to = wrap.clone();
    other_to.to = WrapTo::Member(m(2));
    assert_eq!(
        open_wrap(&policy, &other_to, &anna.secret).unwrap_err(),
        TreeError::Crypto(CryptoError::AuthFailed)
    );
    // Another person's secret is the wrong key.
    let ben = &scene.people[&m(2)];
    assert_eq!(
        open_wrap(&policy, &wrap, &ben.secret).unwrap_err(),
        TreeError::Crypto(CryptoError::WrongKey)
    );
}

#[test]
fn a_changed_wrap_is_listed_and_the_others_still_open() {
    let mut scene = Scene::new();
    // Anna is in the Docs team and, now, in Sales.
    scene.shape.add_member(&g(SALES), m(1)).unwrap();
    scene.ring = scene.ring_of(5);
    scene.run();
    let docs_slot = (g(DOCS), epoch(1), WrapTo::Member(m(1)));
    let mut rows: Vec<_> = scene.tree.wraps().cloned().collect();
    for wrap in &mut rows {
        if wrap.slot() == docs_slot {
            let last = wrap.envelope.len() - 1;
            wrap.envelope[last] ^= 1;
        }
    }
    let keys: Vec<KeyRecord> = scene.tree.keys().cloned().collect();
    let tree = KeyTree::from_parts(keys, rows, &TreeLimits::default()).unwrap();
    let anna = &scene.people[&m(1)];
    let opened = unlock(
        &tree,
        &anna.id,
        &anna.secret,
        &Policy::strongest(),
        &TreeLimits::default(),
    );
    assert_eq!(opened.failed.len(), 1);
    assert_eq!(opened.failed[0].slot, docs_slot);
    assert_eq!(opened.failed[0].code, "crypto-auth-failed");
    // Sales and Everyone open through the second wrap. The Docs key and Engineering do not.
    assert_eq!(opened.ring.groups(), vec![g(EVERYONE), g(SALES)]);
}

#[test]
fn wraps_are_found_by_group_and_epoch() {
    let mut scene = Scene::new();
    scene.shape.remove_member(&g(DOCS), &m(4)).unwrap();
    scene.run();
    assert_eq!(scene.tree.wraps_at(g(DOCS), epoch(1)).count(), 1);
    assert_eq!(scene.tree.wraps_at(g(DOCS), epoch(2)).count(), 1);
    assert_eq!(scene.tree.wraps_at(g(EVERYONE), epoch(2)).count(), 3);
    assert_eq!(scene.tree.wraps_at(g(SALES), epoch(2)).count(), 0);
    assert_eq!(scene.tree.wrap_count(), 8 - 1 + 6);
}

#[test]
fn a_ring_lists_its_keys_and_hides_them() {
    let scene = Scene::new();
    let ring = scene.ring_of(1);
    assert_eq!(ring.len(), 3);
    assert_eq!(ring.epochs_of(&g(DOCS)), vec![epoch(1)]);
    assert!(ring.has(&g(ENG), epoch(1)));
    assert!(!ring.has(&g(ENG), epoch(2)));
    assert_eq!(format!("{ring:?}"), "KeyRing(3 keys, ..)");
    assert!(KeyRing::new().is_empty());
}
