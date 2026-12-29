use super::*;
use crate::fixture::{map_key, map_key_of, root, root_of, vouched, vouched_by};

const T0: i64 = 1_760_000_000;

fn trust(rows: &[KeyRow]) -> MapTrust {
    key_trust(Some(&root().id()), &[], rows)
}

fn faults(trust: &MapTrust) -> Vec<(u32, KeyFault)> {
    trust.refused().iter().map(|r| (r.gen, r.why)).collect()
}

#[test]
fn a_public_key_has_the_size_that_the_library_gives_it() {
    assert_eq!(
        azul_crypto::sig::sig_public_len(SUITE_STRONG_1024),
        Ok(PUBLIC_BYTES)
    );
    let key = map_key(0);
    let text = key.public().to_string();
    assert_eq!(PublicKeys::parse(&text), Ok(key.public().clone()));
    assert_eq!(
        PublicKeys::parse(text.get(4..).unwrap_or_default()),
        Err(NotAKey)
    );
}

/// The name of a root key, computed by another program: it stands in every `azlin://` text that was ever handed out.
#[test]
fn the_name_of_a_root_key_is_the_golden_one() {
    let key = PublicKeys::from_bytes(&[5; PUBLIC_BYTES]).expect("a key");
    assert_eq!(
        key.root_id().to_string(),
        "6beb0fd405538008e47fa6e3126075fa0ad9dfc460e474e09549eabc9e66b463d3fb27e3aff745d5151de1450d4c8ab4"
    );
}

#[test]
fn a_stored_map_key_reads_back_and_is_never_printed() {
    let key = map_key(3);
    let entry = key.entry();
    let back = MapKey::from_entry(&entry).expect("reads");
    assert_eq!(back.gen, 3);
    assert_eq!(back.root(), root().id());
    assert_eq!(back.public(), key.public());
    let secret = entry.split(':').nth(1).expect("the secret");
    assert!(!format!("{key:?}").contains(secret));
    assert!(!format!("{:?}", root()).contains(secret));
    // without the name of the root, or with a cut secret, it is no entry
    let (cut, _) = entry.rsplit_once(':').expect("the root");
    assert!(MapKey::from_entry(cut).is_err());
    assert!(MapKey::from_entry(&entry.replacen(secret, "AAAA", 1)).is_err());
}

/// What lies open beside the key in the operator's keychain finds the key's row and gives nothing away.
#[test]
fn the_open_half_of_a_map_key_finds_its_row() {
    let key = map_key(3);
    let card = key.card();
    assert_eq!(MapKeyCard::parse(&card.to_string()), Ok(card));
    assert!(MapKeyCard::parse(&key.entry()).is_err());
    assert!(vouched(&key, T0).is_of(&card));
    let same_number = map_key_of(&root(), 3, 77);
    assert!(!vouched(&same_number, T0).is_of(&card));
}

/// The same secret bytes make two keys: a root key that was stored as a map key by mistake signs no map of its own cluster.
#[test]
fn a_root_key_and_a_map_key_of_one_secret_are_two_keys() {
    let seed = [7; SEED_BYTES];
    let root = RootKey::from_seed(&seed).expect("a root key");
    let map = MapKey::from_seed(0, root.id(), &seed).expect("a map key");
    assert_ne!(root.id(), map.public().root_id());
}

#[test]
fn the_root_vouches_for_every_generation_itself() {
    let rows = [vouched(&map_key(0), T0), vouched(&map_key(1), T0 + 3600)];
    let trust = trust(&rows);
    assert!(faults(&trust).is_empty());
    assert_eq!(trust.newest(), Some(1));
    assert_eq!(trust.retires_at(0), Some(T0 + 3600 + KEY_OVERLAP_SECS));
    assert_eq!(trust.retires_at(1), None);
    assert!(trust.accepts(0, T0 + 3600 + KEY_OVERLAP_SECS - 1));
    assert!(!trust.accepts(0, T0 + 3600 + KEY_OVERLAP_SECS));
    assert!(trust.accepts(1, i64::MAX));
}

/// Whoever stole map key 0 and can write into the database makes a generation 1 of his own. Every way to say so without the root key is
/// refused: his own root, the old key as the voucher, the root's word for another key, number or time, and no word at all.
#[test]
fn a_stolen_map_key_cannot_name_its_successor() {
    let good = vouched(&map_key(0), T0);
    let his = map_key_of(&root(), 1, 9);
    let mut borrowed = good.clone();
    borrowed.gen = 1;
    borrowed.pubkey = his.public().to_string();
    let mut renumbered = good.clone();
    renumbered.gen = 1;
    let mut moved = good.clone();
    moved.gen = 0;
    moved.activated_at += 1;
    let mut none = vouched_by(&root_of(9), &his, T0);
    none.vouch = String::new();
    // the root's public key, so that the name fits, with the signature of the old map key
    let by_old_key = KeyRow {
        vouch: format!(
            "{}.{}",
            root().0.public,
            map_key(0)
                .secret
                .sign(
                    Purpose::Vouch,
                    vouch_message(1, &borrowed.pubkey, T0).as_bytes()
                )
                .expect("signs")
        ),
        ..borrowed.clone()
    };
    for (row, why) in [
        (vouched_by(&root_of(9), &his, T0), KeyFault::OtherRoot),
        (by_old_key, KeyFault::BadVouch),
        (borrowed, KeyFault::BadVouch),
        (renumbered, KeyFault::BadVouch),
        (moved, KeyFault::BadVouch),
        (none, KeyFault::NoVouch),
    ] {
        let gen = row.gen;
        assert_eq!(faults(&trust(&[row])), [(gen, why)]);
    }
}

/// Deleting generation 1 from the database does not bring generation 0 back, and a second key under a number that this reader holds is
/// not taken, although the root vouched for it.
#[test]
fn a_reader_keeps_the_keys_it_has_seen() {
    let (row0, row1) = (vouched(&map_key(0), T0), vouched(&map_key(1), T0 + 1));
    let first = trust(&[row1.clone(), row0.clone()]);
    assert_eq!(first.rows(), [row0.clone(), row1.clone()]);
    let later = key_trust(
        Some(&root().id()),
        first.rows(),
        std::slice::from_ref(&row0),
    );
    assert_eq!(later.rows(), [row0.clone(), row1.clone()]);
    assert!(faults(&later).is_empty());
    let second = vouched(&map_key_of(&root(), 1, 2), T0 + 1);
    let later = key_trust(Some(&root().id()), first.rows(), &[row0, second]);
    assert_eq!(later.pin(1).map(|p| p.key.to_string()), Some(row1.pubkey));
    assert_eq!(faults(&later), [(1, KeyFault::Taken)]);
}

#[test]
fn a_reader_without_a_root_believes_no_key() {
    let row = vouched(&map_key(0), T0);
    let none = key_trust(None, &[], std::slice::from_ref(&row));
    assert!(none.trusted().is_empty());
    assert_eq!(row.claimed_root(), Some(root().id()));
}
