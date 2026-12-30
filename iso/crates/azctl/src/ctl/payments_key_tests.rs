//! The payments key of a cluster of one's own is made once, and the map names it before anybody needs it.

use std::sync::Arc;

use azlin_proto::placement::fixture;
use azlin_proto::placement::map::Rule;

use super::super::keychain::tests::{run_with, Counting, LOCKED};
use super::*;

pub(crate) const T0: i64 = 1_760_000_000;
const DAY: i64 = 86_400;
const ENTRY: &str = "trial/payments-key";

/// The first map of a cluster with one server, as `azctl servers add` has it before anybody named a payments key.
pub(crate) fn first_map() -> ClusterMap {
    let mut map = fixture::first("eu1", Rule::ONE_SERVER, T0);
    map.dcs.push(fixture::dc(1));
    map.servers.push(fixture::server(1, 1));
    map.disks.extend((1..=12).map(|id| fixture::disk(id, 1)));
    map.seeds = vec![1];
    map.payments.clear();
    map
}

/// On a computer with an empty key store.
fn on_a_new_computer<T>(work: impl FnOnce(&Counting) -> T) -> T {
    let dir = tempfile::tempdir().expect("a folder");
    let store = Arc::new(Counting::default());
    let (_run, _entered) = crate::ctx::begin(run_with(&store, dir.path()));
    work(&store)
}

/// RED when the first server gets a map without a payments key: no server takes that map, and nobody can sign in.
#[test]
fn the_first_map_has_a_payments_key() {
    on_a_new_computer(|store| {
        let mut map = first_map();
        let First::Named { code } = name_first(&mut map, "trial", T0).expect("a key") else {
            panic!("the map had none");
        };
        assert_eq!(map.payments.len(), 1);
        assert_eq!(code, fingerprint(&map.payments[0].key.signer_id()));
        assert!(
            store.held(ENTRY).is_some(),
            "whoever closes azctl now loses it"
        );
        assert_eq!(
            (map.payments[0].from, map.payments[0].until),
            (T0, None),
            "the servers count it from the first map on"
        );
        // what this computer signs with it counts
        let key = own_in("trial", &map, T0).expect("the map names it");
        assert_eq!(public_of(&key).ok(), Some(map.payments[0].key.clone()));

        // the second server of the cluster changes nothing
        let named = map.clone();
        assert_eq!(
            name_first(&mut map, "trial", T0 + DAY).ok(),
            Some(First::HasOne)
        );
        assert_eq!(map, named);
    });
}

/// RED when a new key takes the place of one that could not be read: then the operator has two keys, and the map names the wrong one.
#[test]
fn a_key_store_that_does_not_answer_gives_no_new_key() {
    on_a_new_computer(|store| {
        let mut map = first_map();
        store.lock_up_item(Some(ENTRY));
        let why = name_first(&mut map, "trial", T0).expect_err("it is locked");
        assert!(format!("{why:#}").contains(LOCKED), "{why:#}");
        let why = own_in("trial", &map, T0).expect_err("it is locked");
        assert!(format!("{why:#}").contains(LOCKED), "{why:#}");
        assert!(map.payments.is_empty());
        store.lock_up_item(None);
        assert_eq!(store.held(ENTRY), None);
    });
}

/// The computer with the key is gone. RED when the new one says "done" for a key that the servers do not believe, or when what the
/// old key has signed ends on that day.
#[test]
fn a_lost_key_gets_a_successor() {
    let mut map = first_map();
    on_a_new_computer(|_| name_first(&mut map, "trial", T0).expect("a key"));
    on_a_new_computer(|_| {
        let why = own_in("trial", &map, T0 + DAY).expect_err("it has none");
        assert!(
            why.to_string().contains("azctl map payments-key set"),
            "{why}"
        );
        let public = own_or_new("trial").expect("another key");
        let why = own_in("trial", &map, T0 + DAY).expect_err("the map does not name it");
        assert!(
            why.to_string().contains("azctl map payments-key set"),
            "{why}"
        );
        map::name_payments_key(&mut map, &public, T0 + DAY).expect("a new one");
        assert!(own_in("trial", &map, T0 + DAY).is_ok());
        // the one before ends later
        let until = map.payments[0].until.expect("an end");
        assert!(until >= T0 + 45 * DAY, "{until}");
    });
}

#[test]
fn an_entry_that_is_no_key_is_not_written_over() {
    on_a_new_computer(|store| {
        super::super::keychain::set(ENTRY, "c2VjcmV0").expect("a slip of the operator");
        let why = own_or_new("trial").expect_err("it has six bytes");
        assert!(!why.to_string().contains("c2VjcmV0"), "{why}");
        assert_eq!(store.held(ENTRY).as_deref(), Some("c2VjcmV0"));
    });
}
