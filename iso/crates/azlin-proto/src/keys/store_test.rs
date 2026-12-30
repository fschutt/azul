use super::*;

/// The rows that a store signs count under the key that the operator has registered for the server.
#[test]
fn the_store_signs_with_the_registered_key_of_its_server() {
    let seed = Seed::generate();
    let store = seed.store_keys();
    assert_eq!(store.sign_pubkey(), seed.public_keys().0);
    assert_eq!(
        crate::inventory::disk_tag(&store, "ZL2ABC12"),
        crate::inventory::disk_tag(&seed, "ZL2ABC12")
    );
}

/// What init hands to the store holds neither the seed nor a key that comes from it for something else.
#[test]
fn what_the_store_gets_has_no_other_key_of_the_server() {
    let seed = Seed::generate();
    let store = seed.store_keys();
    let text = serde_json::to_string(&store).unwrap();
    let again: StoreKeys = serde_json::from_str(&text).unwrap();
    assert_eq!(again.sign_pubkey(), store.sign_pubkey());
    let links = seed.mesh_keys().to_bytes();
    let mut others = vec![seed.0.to_vec()];
    others.extend(links.chunks(32).map(<[u8]>::to_vec));
    // a store that takes one of its own keys for a seed gets another box key than the server has
    for mine in [store.identity, store.disks] {
        assert!(!others.contains(&mine.to_vec()));
        assert_ne!(Seed(mine).strong_public(), seed.strong_public());
    }
    assert_ne!(store.identity, store.disks);
    assert_eq!(format!("{store:?}"), "StoreKeys(..)");
}
