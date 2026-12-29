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

/// The name of a key that signs documents, computed by another program from planning/tables.md 2.5. The registry has the same one.
#[test]
fn the_name_of_a_signing_key_is_the_registrys() {
    let key = PublicKeys::from_bytes(&[7; PUBLIC_BYTES]).expect("a key");
    assert_eq!(
        key.signer_id().to_string(),
        "101dae1b5a7336e52b358665b118a49451e44acb909418202c85b9eafea221c3d6ab9744001b6ef5fa3049be65d28f69"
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

/// What a restore signs here; the real bytes come from the crate that writes the record.
const RECORD: &[u8] = b"restore 3: the team log goes to 6";

fn signed_restore(key: &MapKey) -> Vec<u8> {
    key.sign_restore(RECORD).expect("signs")
}

/// The map key signs price lists as well, and more often. Nobody can hand out such a signature as the word for a restore, even if the
/// signed bytes were the same.
#[test]
fn the_signature_of_a_price_list_is_no_restore() {
    let key = map_key(0);
    let name = key.public().map_key_id();
    let trust = trust(&[vouched(&key, T0)]);
    let good = signed_restore(&key);
    assert_eq!(trust.check_restore(&name, RECORD, &good, T0), Ok(()));

    let bad = Err(RestoreSigRefusal::BadSignature { key_gen: 0 });
    let price_list = key.sign_document(RECORD).expect("signs");
    let price_list = STANDARD.decode(price_list).expect("base64");
    assert_eq!(trust.check_restore(&name, RECORD, &price_list, T0), bad);
    let other = b"restore 3: the team log goes to 5";
    assert_eq!(trust.check_restore(&name, other, &good, T0), bad);
    // and the other way round
    let as_text = STANDARD.encode(&good);
    assert_eq!(
        key.public().verify(Purpose::Document, RECORD, &as_text),
        Err(BadSignature)
    );
}

/// The crate that writes the record names the same purpose, in a text of its own. If one of the two texts changes, no device follows a
/// restore any more.
#[test]
fn a_restore_is_signed_for_the_name_that_the_record_has() {
    let key = map_key(0);
    let policy = Policy::strongest();
    let set = SigSet::from_bytes(&signed_restore(&key), &policy.limits).expect("a set");
    let public = &key.public().0;
    assert!(sig::verify(&policy, public, "azlin-restore-record-v1", RECORD, &set).is_verified());
}

/// Three generations, the third from day 10 on. A week after its end somebody finds the key of generation 0 on an old disk: with it he
/// could set every device back, and it counts no more. Generation 1 has its last day, and generation 2 signs.
#[test]
fn a_restore_by_the_generation_before_the_last_is_refused() {
    let day = 86_400;
    let keys = [map_key(0), map_key(1), map_key(2)];
    let trust = trust(&[
        vouched(&keys[0], T0),
        vouched(&keys[1], T0 + day),
        vouched(&keys[2], T0 + 10 * day),
    ]);
    let check = |key: &MapKey, now: i64| {
        let name = key.public().map_key_id();
        trust.check_restore(&name, RECORD, &signed_restore(key), now)
    };
    let retired = |key_gen: u32| Err(RestoreSigRefusal::RetiredKey { key_gen });

    let first_ends = T0 + day + KEY_OVERLAP_SECS;
    assert_eq!(check(&keys[0], first_ends - 1), Ok(()));
    assert_eq!(check(&keys[0], first_ends), retired(0));
    let second_ends = T0 + 10 * day + KEY_OVERLAP_SECS;
    assert_eq!(check(&keys[0], second_ends - 1), retired(0));
    assert_eq!(check(&keys[1], second_ends - 1), Ok(()));
    assert_eq!(check(&keys[1], second_ends), retired(1));
    assert_eq!(check(&keys[2], i64::MAX), Ok(()));
}

/// Two keys that sign no restore: one under a number that the root gave to another key, and the root key itself, whether the record
/// names it or puts the name of the map key over its signature.
#[test]
fn a_restore_by_the_root_key_or_a_strange_key_is_refused() {
    let key = map_key(0);
    let trust = trust(&[vouched(&key, T0)]);
    let unknown = |key: MapKeyId| Err(RestoreSigRefusal::UnknownKey { key });

    let strange = map_key_of(&root(), 0, 9);
    let name = strange.public().map_key_id();
    let signature = signed_restore(&strange);
    assert_eq!(
        trust.check_restore(&name, RECORD, &signature, T0),
        unknown(name)
    );

    let by_root = root()
        .0
        .sign_bytes(Purpose::Restore, RECORD)
        .expect("signs");
    let name = root().0.public.map_key_id();
    assert_eq!(
        trust.check_restore(&name, RECORD, &by_root, T0),
        unknown(name)
    );
    let name = key.public().map_key_id();
    assert_eq!(
        trust.check_restore(&name, RECORD, &by_root, T0),
        Err(RestoreSigRefusal::BadSignature { key_gen: 0 })
    );

    // who was told no root believes no key, not even the right one
    let nobody = key_trust(None, &[], &[vouched(&key, T0)]);
    assert_eq!(
        nobody.check_restore(&name, RECORD, &signed_restore(&key), T0),
        unknown(name)
    );
}
