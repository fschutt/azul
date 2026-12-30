use std::sync::Arc;

use azlin_proto::placement::fixture::{map_key, root, vouched};
use azlin_proto::placement::sign::PublicKeys;
use azlin_regbase::{AnchorsFrom, KeyEpoch, LeaderTime, MetaGroupId, SignerId};
use azlin_registry::check::SignedWith;
use azlin_registry::keys::{KeyStanding, PinFault};
use azlin_registry::rows::KeyKind;

use super::super::bed::{at, clock_of, Bed, GROUP, ME, T0};
use super::super::identity::Waiting;
use super::super::{Before, Keys, Pins};
use crate::s3d::map::MapState;
use crate::s3d::meta::StateMachine;
use crate::s3d::BuildKind;

/// The newest credential key of the group, as a certificate names it.
fn key_of(bed: &Bed) -> (SignedWith, SignerId) {
    let rows = bed.key_rows().into_iter();
    let rows = rows.filter(|row| row.kind == KeyKind::Credential);
    let newest = rows.max_by_key(|row| row.epoch).unwrap();
    let signed = SignedWith {
        group: GROUP,
        epoch: newest.epoch,
    };
    (signed, newest.public.id())
}

/// Another server with the same rows and these maps. It has a folder of its own, and has never led.
fn beside(bed: &Bed, folder: &std::path::Path, maps: &Arc<MapState>) -> Keys {
    let db = bed.dir.path().join("meta.db");
    let sm = StateMachine::open(&db, &folder.join("snaps")).unwrap();
    let folders = [folder.to_path_buf()];
    let pins = Arc::new(Pins::open(&folders, bed.seed.clone(), ME, Before::New));
    let clock = clock_of(&bed.time);
    Keys::with_clock(&bed.seed, ME, folder, pins, maps.clone(), sm, clock)
}

async fn stands(
    keys: &Keys,
    (signed, key): (SignedWith, SignerId),
    now: LeaderTime,
) -> KeyStanding {
    keys.standing(signed, key, now).await.unwrap()
}

#[tokio::test]
async fn only_the_key_of_the_group_is_good() {
    let mut bed = Bed::founded().await;
    let (signed, key) = key_of(&bed);
    assert_eq!(
        stands(&bed.keys, (signed, key), at(5)).await,
        KeyStanding::Good
    );

    // Somebody who has the identity key vouches for a key of his own, and gives it the number of the real one.
    let folder = tempfile::tempdir().unwrap();
    let his = Waiting::open(folder.path(), &bed.seed.box_key(), ME);
    let his = his.public().unwrap().id();
    assert_eq!(
        stands(&bed.keys, (signed, his), at(5)).await,
        KeyStanding::AnotherKey
    );
    let next = SignedWith {
        epoch: KeyEpoch::new(signed.epoch.get() + 1),
        ..signed
    };
    assert_eq!(
        stands(&bed.keys, (next, his), at(5)).await,
        KeyStanding::Unknown
    );

    bed.revoke(signed.epoch, at(6));
    assert_eq!(
        stands(&bed.keys, (signed, key), at(7)).await,
        KeyStanding::Revoked
    );
}

/// RED when only a server that leads looks at the map for its numbers: all others let nobody in then.
#[tokio::test]
async fn a_server_that_never_led_knows_the_key_too() {
    let bed = Bed::founded().await;
    let folder = tempfile::tempdir().unwrap();
    let follower = beside(&bed, folder.path(), &bed.maps);
    assert_eq!(
        stands(&follower, key_of(&bed), at(5)).await,
        KeyStanding::Good
    );

    // no map has named this one yet, so it has no numbers and cannot say
    let folder = tempfile::tempdir().unwrap();
    let release = BuildKind::Release;
    let no_map = MapState::load("eu1", Some(root().id()), release, None);
    let unnamed = beside(&bed, folder.path(), &Arc::new(no_map));
    assert_eq!(
        stands(&unnamed, key_of(&bed), at(5)).await,
        KeyStanding::NoNumbers(PinFault::Missing)
    );
}

/// The operator signs a map with another identity key, and the group has no leader who takes it. A server that has read this map goes by it.
/// One that has read no map goes by the registry.
#[tokio::test]
async fn the_newest_map_says_which_identity_keys_count() {
    let mut bed = Bed::founded().await;
    let first = bed.keys.identity_keys_now().await.unwrap();
    let mark = bed.maps.current().unwrap().memory.mark().unwrap();
    assert_eq!(first.from, AnchorsFrom::Map(mark));
    assert_eq!(first.identity.len(), 1);

    let folder = tempfile::tempdir().unwrap();
    let another = Waiting::open(folder.path(), &bed.seed.box_key(), ME);
    let another = another.public().unwrap();
    bed.map = bed.map.successor(T0);
    bed.map.groups[0].key = PublicKeys::from_bytes(another.keys()).unwrap();
    let key = map_key(0);
    let row = key.sign(&bed.map).unwrap();
    let report = bed.maps.judge(&[vouched(&key, T0)], &[row], T0);
    assert_eq!(report.took, Some(bed.map.epoch), "{report:?}");

    let now = bed.keys.identity_keys_now().await.unwrap();
    let mark = bed.maps.current().unwrap().memory.mark().unwrap();
    assert_eq!(now.from, AnchorsFrom::Map(mark));
    let keys = now
        .identity
        .iter()
        .map(|(group, key)| (*group, &key.public));
    assert_eq!(keys.collect::<Vec<_>>(), [(MetaGroupId::FIRST, &another)]);

    let folder = tempfile::tempdir().unwrap();
    let release = BuildKind::Release;
    let no_map = MapState::load("eu1", Some(root().id()), release, None);
    let behind = beside(&bed, folder.path(), &Arc::new(no_map));
    assert_eq!(behind.identity_keys_now().await.unwrap(), first);
}
