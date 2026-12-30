//! With which identity keys a server checks a credential.

use azlin_cluster_map::fixture::{even, grid};
use azlin_cluster_map::keys::PublicKeys;
use azlin_cluster_map::map::{ClusterMap, GroupKey, Rule};
use azlin_regbase::{AnchorSet, AnchorsFrom, KeyWindow, LeaderTime, MapMark, MetaGroupId};

use crate::check::identity_keys_now;
use crate::dispatch::map::{identity_keys, MapRefused};
use crate::store::{Change, MemRegistry, RegistryRead};
use crate::testkit::{another_map, filler_signer, map_mark, FaultyRead};

const TODAY: u64 = 1_800_000_000;

fn at(secs: u64) -> LeaderTime {
    LeaderTime::from_secs(TODAY + secs)
}

/// The identity key `n` of the first group. It counts from `from` on and before `until`.
fn key(n: u8, from: u64, until: Option<u64>) -> (MetaGroupId, KeyWindow) {
    let window = KeyWindow {
        public: filler_signer(n),
        not_before: at(from),
        not_after: until.map(at),
        revoked_from: None,
    };
    (MetaGroupId::FIRST, window)
}

fn out_of(map: MapMark, identity: Vec<(MetaGroupId, KeyWindow)>) -> AnchorSet {
    AnchorSet {
        identity,
        from: AnchorsFrom::Map(map),
        ..AnchorSet::empty()
    }
}

/// A registry with the keys of this map.
fn registry(keys: AnchorSet) -> MemRegistry {
    let mut registry = MemRegistry::new();
    registry.seed(&[Change::PutAnchors(keys)]);
    registry
}

/// The operator has dropped key 1, which somebody has stolen, and map 8 names key 2. No voter leads at this
/// moment, so the registry still has the keys of map 7. The server has read map 8, and goes by it.
#[test]
fn a_new_map_without_a_leader_stops_no_reader() {
    let behind = registry(out_of(map_mark(7), vec![key(1, 0, None)]));
    let own = out_of(map_mark(8), vec![key(2, 0, None)]);
    let now = identity_keys_now(&behind, Some(&own)).unwrap();
    assert_eq!(now, own, "whoever has a credential of key 2 gets in");
    assert!(now.identity_at(MetaGroupId::FIRST, at(5)).len() == 1);
}

/// The other way round: the server was away for a week. Its registry has caught up, and its own map is still
/// the one of last week, with the stolen key in it.
#[test]
fn a_server_with_an_old_map_goes_by_the_registry() {
    let stored = out_of(map_mark(8), vec![key(2, 0, None)]);
    let registry = registry(stored.clone());
    let own = out_of(map_mark(7), vec![key(1, 0, None)]);
    assert_eq!(identity_keys_now(&registry, Some(&own)), Ok(stored.clone()));
    // and so does one that has no map at all
    assert_eq!(identity_keys_now(&registry, None), Ok(stored.clone()));
    let none = AnchorSet::empty();
    assert_eq!(
        identity_keys_now(&registry, Some(&none)),
        Ok(stored.clone())
    );
    // the same map twice
    assert_eq!(identity_keys_now(&registry, Some(&stored)), Ok(stored));
}

/// Two operators have signed two maps with the number 8. One of them dropped key 1, and the other one did
/// not know that. Key 2 stands in both.
#[test]
fn of_two_maps_with_one_number_only_the_keys_in_both_count() {
    let one = out_of(
        map_mark(8),
        vec![key(1, 0, None), key(2, 100, None), key(3, 0, Some(50))],
    );
    let other = out_of(another_map(8), vec![key(2, 0, Some(900)), key(3, 60, None)]);
    for (stored, own) in [(&one, &other), (&other, &one)] {
        let now = identity_keys_now(&registry(stored.clone()), Some(own)).unwrap();
        assert_eq!(now.from, stored.from);
        let counts = |secs| {
            let keys = now.identity_at(MetaGroupId::FIRST, at(secs));
            keys.into_iter()
                .map(|key| key.public.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(counts(99), [], "one map gives key 2 this time, not both");
        assert_eq!(counts(100), [filler_signer(2)]);
        assert_eq!(counts(899), [filler_signer(2)]);
        assert_eq!(counts(900), []);
        assert_eq!(counts(10), [], "no time of key 3 stands in both maps");
        assert_eq!(counts(70), []);
    }
}

/// The keys of the payments service and of the operator are for other papers.
#[test]
fn only_the_identity_keys_are_in_the_answer() {
    let (_, payments) = key(5, 0, None);
    let stored = AnchorSet {
        payments: vec![payments.clone()],
        operator: vec![payments],
        ..out_of(map_mark(3), vec![key(2, 0, None)])
    };
    let now = identity_keys_now(&registry(stored.clone()), None).unwrap();
    assert_eq!(now, out_of(map_mark(3), stored.identity));
}

#[test]
fn a_registry_that_is_not_read_has_no_say_for_the_own_map() {
    let registry = registry(out_of(map_mark(9), vec![key(2, 0, None)]));
    let own = out_of(map_mark(8), vec![key(1, 0, None)]);
    let broken = FaultyRead::new(&registry, 1);
    assert!(identity_keys_now(&broken, Some(&own)).is_err());
    assert!(registry.anchors().is_ok());
}

/// What a server takes out of its own map is what the registry takes out of it.
#[test]
fn the_identity_keys_of_a_map_have_their_names_and_times() {
    let mut map: ClusterMap = grid(1, 1, 1, Rule::ONE_SERVER, even);
    let public = PublicKeys::from_bytes(filler_signer(4).keys()).unwrap();
    let named = |from, until| GroupKey {
        group: 0,
        key: public.clone(),
        from,
        until,
    };
    let secs = i64::try_from(TODAY).unwrap();
    map.groups = vec![named(secs, Some(secs + 60))];
    let keys = identity_keys(&map, map_mark(2)).unwrap();
    assert_eq!(keys, out_of(map_mark(2), vec![key(4, 0, Some(60))]));

    map.groups = vec![named(-1, None)];
    let refused = identity_keys(&map, map_mark(2));
    assert_eq!(refused, Err(MapRefused::Unreadable));
}
