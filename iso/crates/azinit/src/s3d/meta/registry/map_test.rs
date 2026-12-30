//! The leader brings the signed map into the registry.

use azlin_proto::placement::fixture::{map_key, map_key_of, root_of, vouched, vouched_by};
use azlin_proto::placement::sign::Issuer;
use azlin_regbase::AnchorsFrom;
use azlin_registry::{Change, RegistryStore};

use super::super::checks::Follows;
use super::super::leader_tests::{Leader, SIGNED};
use super::super::look::{follows, look};
use super::super::SqlRegistry;
use super::*;
use crate::s3d::meta::db::MetaError;
use crate::s3d::meta::StateMachine;
use crate::s3d::BuildKind;

/// The number of the map in the registry.
async fn number(leader: &Leader) -> Option<u64> {
    let taken = look(&leader.sm, |view| view.taken_map()).await.unwrap();
    taken.map(|taken| taken.memory.epoch)
}

#[tokio::test]
async fn the_first_map_brings_the_root_key_and_who_votes_and_a_quiet_leader_logs_no_more() {
    let leader = Leader::without_a_map();
    let mut bringer = Bringer::default();
    let brought = bringer.look(&leader, &leader.maps).await.unwrap();
    assert_eq!(brought, Brought::Waits, "this server has no map yet");
    leader.hears_of_the_map();
    let brought = bringer.look(&leader, &leader.maps).await.unwrap();
    assert_eq!(brought, Brought::Taken);
    assert_eq!(number(&leader).await, Some(leader.map.epoch));
    let voters = look(&leader.sm, |view| view.voters()).await.unwrap();
    assert_eq!(voters.len(), 1);
    let brought = bringer.look(&leader, &leader.maps).await.unwrap();
    assert_eq!(brought, Brought::IsThere);
    assert_eq!(leader.entries(), 1);
}

/// Two leaders one after the other. The second one has not heard of map 2 yet, and the registry has it.
#[tokio::test]
async fn a_leader_with_an_older_map_sends_none() {
    let mut leader = Leader::new().await;
    let old = leader.maps.current().unwrap();
    leader.map = leader.map.successor(SIGNED);
    leader.hears_of_the_map();
    let mut bringer = Bringer::default();
    let brought = bringer.look(&leader, &leader.maps).await.unwrap();
    assert_eq!(brought, Brought::Taken);
    let entries = leader.entries();
    let behind = MapState::load("eu1", Some(leader.map.root), BuildKind::Release, None);
    let report = behind.judge(&[old.key.clone()], &[old.row.clone()], SIGNED);
    assert_eq!(report.took, Some(old.row.epoch));
    let brought = Bringer::default().look(&leader, &behind).await.unwrap();
    assert_eq!(brought, Brought::IsThere);
    assert_eq!(leader.entries(), entries);
    assert_eq!(number(&leader).await, Some(leader.map.epoch));
}

/// The operator has signed a map that names no key of the payments service.
#[tokio::test]
async fn a_map_that_was_refused_is_not_sent_again_and_the_next_one_is() {
    let mut leader = Leader::without_a_map();
    let payments = std::mem::take(&mut leader.map.payments);
    leader.hears_of_the_map();
    let mut bringer = Bringer::default();
    let brought = bringer.look(&leader, &leader.maps).await.unwrap();
    assert_eq!(brought, Brought::Refused(MapRefused::NoPaymentsKey));
    let brought = bringer.look(&leader, &leader.maps).await.unwrap();
    assert_eq!(brought, Brought::RefusedBefore);
    assert_eq!(leader.entries(), 1);
    leader.map = leader.map.successor(SIGNED);
    leader.map.payments = payments;
    leader.hears_of_the_map();
    let brought = bringer.look(&leader, &leader.maps).await.unwrap();
    assert_eq!(brought, Brought::Taken);
}

/// Somebody has the map key and signs another map with the number of the newest one.
#[tokio::test]
async fn while_two_maps_have_one_number_neither_is_sent() {
    let mut leader = Leader::new().await;
    leader.map = leader.map.successor(SIGNED);
    leader.hears_of_the_map();
    let mut other = leader.map.clone();
    other.dcs[0].metro = "Somewhere else".into();
    let key = map_key(0);
    let row = key.sign(&other).unwrap();
    leader.maps.judge(&[vouched(&key, SIGNED)], &[row], SIGNED);
    assert!(leader.maps.dispute().is_some());
    let entries = leader.entries();
    let brought = Bringer::default().look(&leader, &leader.maps).await;
    assert_eq!(brought.unwrap(), Brought::Waits);
    assert_eq!(leader.entries(), entries);
}

/// Somebody changes the root key in the node.toml of one server and signs maps with his own keys. This server believes them, and it becomes
/// the leader.
#[tokio::test]
async fn a_server_with_another_root_key_brings_no_map_into_the_group() {
    let leader = Leader::new().await;
    let thief = root_of(9);
    let maps = MapState::load("eu1", Some(thief.id()), BuildKind::Release, None);
    let key = map_key_of(&thief, 0, 1);
    let mut map = leader.map.successor(SIGNED);
    map.root = thief.id();
    let row = key.sign(&map).unwrap();
    let report = maps.judge(&[vouched_by(&thief, &key, SIGNED)], &[row], SIGNED);
    assert_eq!(report.took, Some(map.epoch), "{report:?}");
    let before = look(&leader.sm, |view| view.anchors()).await.unwrap();
    assert_ne!(before.from, AnchorsFrom::NoMap);
    let brought = Bringer::default().look(&leader, &maps).await.unwrap();
    assert_eq!(brought, Brought::Refused(MapRefused::NotSigned));
    let after = look(&leader.sm, |view| view.anchors()).await.unwrap();
    assert_eq!(after, before);
}

/// The first leader belonged to a thief, and the group follows his root key. No other server can refuse that entry, because all of them have
/// the same rows. But none that was set up with the operator's key answers a question from these rows, or gives out a credential.
#[tokio::test]
async fn a_server_believes_no_registry_that_follows_another_root_key() {
    let leader = Leader::new().await;
    look(&leader.sm, |_| Ok(())).await.unwrap();
    assert_eq!(follows(&leader.sm).await.unwrap(), Follows::Ours);
    let ours = look(&leader.sm, |view| view.issuer()).await;
    let ours = ours.unwrap().unwrap();
    let theirs = Issuer {
        root: root_of(9).id(),
        ..ours.clone()
    };
    leader.commit(&[Change::PutIssuer(theirs.clone())]);
    let another = Follows::Another { theirs, ours };
    assert_eq!(follows(&leader.sm).await.unwrap(), another);
    let read = look(&leader.sm, |view| view.anchors()).await;
    assert!(matches!(read, Err(MetaError::Unread(_))), "{read:?}");
    let entries = leader.entries();
    let brought = Bringer::default().look(&leader, &leader.maps).await;
    assert!(brought.is_err(), "{brought:?}");
    assert_eq!(leader.entries(), entries);
}

/// A new server that a thief keeps away from the database of the maps. It has no map to compare with, and it was set up with the operator's
/// root key. RED when it compares only once it has a map: until then it gives out what the thief wrote.
#[tokio::test]
async fn a_server_without_a_map_believes_no_registry_of_another_root_key() {
    let leader = Leader::without_a_map();
    assert!(leader.maps.current().is_none());
    assert_eq!(follows(&leader.sm).await.unwrap(), Follows::NobodyYet);
    let ours = leader.maps.starts_from().unwrap();
    let theirs = Issuer {
        root: root_of(9).id(),
        ..ours.clone()
    };
    leader.commit(&[Change::PutIssuer(theirs.clone())]);
    let another = Follows::Another {
        theirs,
        ours: ours.clone(),
    };
    assert_eq!(follows(&leader.sm).await.unwrap(), another);
    let read = look(&leader.sm, |view| view.anchors()).await;
    assert!(matches!(read, Err(MetaError::Unread(_))), "{read:?}");

    leader.commit(&[Change::PutIssuer(ours)]);
    assert_eq!(follows(&leader.sm).await.unwrap(), Follows::Ours);
}

/// A server opens its database at the start in one way only, and that way compares. RED when the start forgets the root key: then every
/// registry is believed, and no other test notices it.
#[tokio::test]
async fn a_server_that_starts_compares_from_the_beginning() {
    let leader = Leader::without_a_map();
    let ours = leader.maps.starts_from().unwrap();
    let theirs = Issuer {
        root: root_of(9).id(),
        ..ours.clone()
    };
    let dir = tempfile::tempdir().unwrap();
    let (db, snaps) = (dir.path().join("meta.db"), dir.path().join("snaps"));
    let before = StateMachine::open(&db, &snaps).unwrap();
    let put = Change::PutIssuer(theirs.clone());
    SqlRegistry::new(&before.lock().conn)
        .commit(&[put])
        .unwrap();
    drop(before);

    let opened = StateMachine::open_checked(&db, &snaps, None, None, &leader.maps);
    let (sm, _) = opened.unwrap();
    let another = Follows::Another { theirs, ours };
    assert_eq!(follows(&sm).await.unwrap(), another);
}
