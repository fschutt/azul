use super::*;
use crate::fixture::{
    issuer, issuer_for, map_key, map_key_for, map_key_of, root, root_of, vouched, vouched_by,
    vouched_for, CLUSTER,
};

const T0: i64 = 1_760_000_000;

fn trust(rows: &[KeyRow]) -> MapTrust {
    key_trust(Some(&issuer()), &[], rows)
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

/// The registry and the servers write the number of the suite before a key.
#[test]
fn a_key_of_another_suite_is_no_key_of_a_map() {
    let with_suite = |suite: [u8; 2]| [suite.as_slice(), &[7; PUBLIC_BYTES]].concat();
    let key = PublicKeys::from_bytes(&[7; PUBLIC_BYTES]);
    assert_eq!(PublicKeys::from_signer(&with_suite([0, 3])), key);
    for bytes in [
        with_suite([0, 1]),
        vec![0],
        vec![7; PUBLIC_BYTES],
        Vec::new(),
    ] {
        assert_eq!(PublicKeys::from_signer(&bytes), Err(NotAKey));
    }
}

#[test]
fn a_stored_map_key_reads_back_and_is_never_printed() {
    let key = map_key(3);
    let entry = key.entry();
    let back = MapKey::from_entry(&entry).expect("reads");
    assert_eq!(back.gen, 3);
    assert_eq!(back.issuer(), issuer());
    assert_eq!(back.public(), key.public());
    let secret = entry.split(':').nth(1).expect("the secret");
    assert!(!format!("{key:?}").contains(secret));
    assert!(!format!("{:?}", root()).contains(secret));
    // without the name of the cluster, or with a cut secret, it is no entry
    let (cut, _) = entry.rsplit_once(':').expect("the cluster");
    assert!(MapKey::from_entry(cut).is_err());
    assert!(MapKey::from_entry(&entry.replacen(secret, "AAAA", 1)).is_err());
    // the generation has one spelling
    for other in ["g03:", "g+3:", "3:"] {
        let text = entry.replacen("g3:", other, 1);
        assert!(MapKey::from_entry(&text).is_err(), "{other}");
    }
}

/// What lies open beside the key in the operator's keychain finds the key's row and gives nothing away.
#[test]
fn the_open_half_of_a_map_key_finds_its_row() {
    let key = map_key(3);
    let card = key.card();
    assert_eq!(MapKeyCard::parse(&card.to_string()), Ok(card));
    assert!(MapKeyCard::parse(&key.entry()).is_err());
    for other in ["g03:", "g+3:"] {
        let text = card.to_string().replacen("g3:", other, 1);
        assert_eq!(MapKeyCard::parse(&text), Err(NotACard), "{other}");
    }
    assert!(vouched(&key, T0).is_of(&card));
    let same_number = map_key_of(&root(), 3, 77);
    assert!(!vouched(&same_number, T0).is_of(&card));
}

/// The same secret bytes make two keys: a root key that was stored as a map key by mistake signs no map of its own cluster.
#[test]
fn a_root_key_and_a_map_key_of_one_secret_are_two_keys() {
    let seed = [7; SEED_BYTES];
    let root = RootKey::from_seed(&seed).expect("a root key");
    let map = MapKey::from_seed(0, issuer_for(&root, CLUSTER), &seed).expect("a map key");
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
                .sign(Purpose::Vouch, borrowed.vouched_text().as_bytes())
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
    let later = key_trust(Some(&issuer()), first.rows(), std::slice::from_ref(&row0));
    assert_eq!(later.rows(), [row0.clone(), row1.clone()]);
    assert!(faults(&later).is_empty());
    let second = vouched(&map_key_of(&root(), 1, 2), T0 + 1);
    let later = key_trust(Some(&issuer()), first.rows(), &[row0, second]);
    assert_eq!(later.pin(1).map(|p| p.key.to_string()), Some(row1.pubkey));
    assert_eq!(faults(&later), [(1, KeyFault::Taken)]);
}

#[test]
fn a_reader_without_a_root_believes_no_key() {
    let row = vouched(&map_key(0), T0);
    let none = key_trust(None, &[], std::slice::from_ref(&row));
    assert!(none.trusted().is_empty());
    assert_eq!(row.claimed_issuer(), Some(issuer()));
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
    let price_list = key.sign_prices(RECORD).expect("signs");
    let price_list = STANDARD.decode(price_list).expect("base64");
    assert_eq!(trust.check_restore(&name, RECORD, &price_list, T0), bad);
    let other = b"restore 3: the team log goes to 5";
    assert_eq!(trust.check_restore(&name, other, &good, T0), bad);
    // and the other way round
    let as_text = STANDARD.encode(&good);
    assert_eq!(
        key.public().verify(Purpose::Prices, RECORD, &as_text),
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
    assert!(sig::verify(&policy, public, "azlin-restore-record-v2", RECORD, &set).is_verified());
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

/// The operator locks an account with a map key that the root lets sign orders. RED when a key without that word can do it, when the
/// signature of one kind of order counts for the other, or when a key that was replaced still orders something.
#[test]
fn an_order_counts_only_from_a_key_that_may_sign_orders() {
    let (key, next) = (map_key(0), map_key(1));
    let row = |uses: Uses| root().vouch(&key, uses, 0, T0).expect("a vouch");
    let name = key.public().map_key_id();
    let lock = b"lock account 7";
    let signature = key.sign_order(Order::Account, lock).expect("signs");
    let check = |rows: &[KeyRow], order: Order, now: i64| {
        trust(rows).check_order(order, &name, lock, &signature, now)
    };
    let may = row(Uses::of(&[Use::Orders]));
    let all_but = row(Uses::of(&[
        Use::Map,
        Use::Seeds,
        Use::Prices,
        Use::Restores,
        Use::Skips,
        Use::Endpoints,
    ]));
    let replaced = [may.clone(), vouched(&next, T0)];
    let may = std::slice::from_ref(&may);

    assert_eq!(check(may, Order::Account, T0), Ok(()));
    let bad = Err(RestoreSigRefusal::BadSignature { key_gen: 0 });
    assert_eq!(check(may, Order::KeyRevoke, T0), bad);
    let not_its_use = Err(RestoreSigRefusal::NotItsUse { key_gen: 0 });
    assert_eq!(check(&[all_but], Order::Account, T0), not_its_use);
    let retired = Err(RestoreSigRefusal::RetiredKey { key_gen: 0 });
    let late = T0 + KEY_OVERLAP_SECS;
    assert_eq!(check(&replaced, Order::Account, late), retired);
}

/// The operator gives an order to one server, which knows the keys that may do that. RED when a key counts there that the root let sign
/// prices alone, or one that was replaced, or when the signature under such an order counts as an order about an account.
#[test]
fn a_server_takes_orders_only_from_the_keys_that_may_give_them() {
    let (key, next) = (map_key(0), map_key(1));
    let word =
        |key: &MapKey, one: Use| root().vouch(key, Uses::of(&[one]), 0, T0).expect("a vouch");
    let both = trust(&[word(&key, Use::Orders), word(&next, Use::Orders)]);
    let gens = |trust: &MapTrust, now: i64| -> Vec<u32> {
        trust.order_signers(now).iter().map(|one| one.0).collect()
    };
    assert_eq!(gens(&both, T0), [0, 1]);
    assert_eq!(gens(&both, T0 + KEY_OVERLAP_SECS), [1]);
    let prices = trust(&[word(&key, Use::Orders), word(&next, Use::Prices)]);
    assert_eq!(gens(&prices, T0), [0]);
    assert_eq!(both.root_key().as_ref(), Some(root().public()));
    assert_eq!(MapTrust::default().root_key(), None);

    let (_, public) = both.order_signers(T0).swap_remove(0);
    let policy = Policy::strongest();
    let (domain, order) = ("azlin-orders/1", b"restart".as_slice());
    let set = sig::sign(&policy, key.order_keys(), domain, order, &mut OsRng).expect("signs");
    assert!(sig::verify(&policy, &public.0, domain, order, &set).is_verified());
    let name = public.map_key_id();
    assert_eq!(
        both.check_order(Order::Account, &name, order, &set.to_bytes(), T0),
        Err(RestoreSigRefusal::BadSignature { key_gen: 0 })
    );
}

/// The word of the root key as another program would write it: six lines, and the name of what is signed. Whoever changes one of the two
/// makes every key that a root vouched for a stranger.
#[test]
fn the_word_of_the_root_key_is_the_written_one() {
    let key = map_key(2);
    let row = root()
        .vouch(&key, Uses::of(&[Use::Prices, Use::Map]), 1, T0)
        .expect("a vouch");
    let written = format!("2\n1\n1760000000\neu1\nmap,prices\n{}", key.public());
    let (voucher, signature) = row.vouch.split_once('.').expect("two parts");
    assert_eq!(voucher, root().public().to_string());
    let signature = STANDARD.decode(signature).expect("base64");
    let policy = Policy::strongest();
    let set = SigSet::from_bytes(&signature, &policy.limits).expect("a set");
    let holds = |domain: &str, text: &str| {
        sig::verify(&policy, &root().public().0, domain, text.as_bytes(), &set).is_verified()
    };
    assert!(holds("azlin-root-vouch-v2", &written));
    assert!(!holds("azlin-root-vouch-v1", &written));
    assert!(!holds(
        "azlin-root-vouch-v2",
        &written.replace("prices", "seeds")
    ));
}

#[test]
fn what_a_key_may_sign_has_one_spelling() {
    assert_eq!(
        Uses::ALL.to_string(),
        "map,seeds,prices,restores,skips,endpoints,orders"
    );
    let two = Uses::of(&[Use::Restores, Use::Seeds]);
    assert_eq!(two.to_string(), "seeds,restores");
    assert_eq!(Uses::parse("seeds,restores"), Ok(two));
    assert!(two.holds(Use::Seeds) && !two.holds(Use::Map));
    for other in [
        "",
        "restores,seeds",
        "map,map",
        "map, seeds",
        "Map",
        "map,",
        "all",
    ] {
        assert_eq!(Uses::parse(other), Err(NotUses), "{other}");
    }
}

/// A later release has one use more, and the root signs a key with it. This program does not know the word, and a server stops for it until it
/// is updated. RED when a row that the root never signed gives the same answer: then whoever can write into the database stops every
/// server with one row.
#[test]
fn only_the_word_of_the_root_says_that_a_later_release_is_needed() {
    let later = vouched_for(&map_key(0), "map,moon", T0);
    assert_eq!(
        faults(&trust(std::slice::from_ref(&later))),
        [(0, KeyFault::NoUses)]
    );
    for uses in ["everything", "map,moon", "", "map\nmoon"] {
        let forged = KeyRow {
            uses: uses.into(),
            ..vouched(&map_key(0), T0)
        };
        assert_eq!(faults(&trust(&[forged])), [(0, KeyFault::BadVouch)]);
    }
    // the word stands behind everything else that the root signed
    let elsewhere = KeyRow {
        cluster: "trials".into(),
        ..later
    };
    assert_eq!(faults(&trust(&[elsewhere])), [(0, KeyFault::BadVouch)]);
}

/// The operator has a cluster for trials and one for customers under one root key. The key of the trials counts for nobody who is about
/// the customers' cluster, and no other name can be written over the root's word.
#[test]
fn a_key_of_another_cluster_of_the_same_root_is_refused() {
    let trials = map_key_for(issuer_for(&root(), "trials"), 0, 1);
    let row = vouched(&trials, T0);
    assert_eq!(
        faults(&trust(std::slice::from_ref(&row))),
        [(0, KeyFault::OtherCluster)]
    );
    let own = issuer_for(&root(), "trials");
    assert_eq!(
        key_trust(Some(&own), &[], std::slice::from_ref(&row)).newest(),
        Some(0)
    );
    let renamed = KeyRow {
        cluster: CLUSTER.into(),
        ..row
    };
    assert_eq!(faults(&trust(&[renamed])), [(0, KeyFault::BadVouch)]);
}

/// Key 0 was stolen. The word for key 1 says "from 1 on", and key 0 ends for whoever has it: on a computer whose clock is a year behind
/// as well, and without the day of overlap.
#[test]
fn the_word_for_the_next_key_ends_a_stolen_one_at_once() {
    let (stolen, next) = (map_key(0), map_key(1));
    let word = |lowest: u32| {
        root()
            .vouch(&next, Uses::ALL, lowest, T0 + 3600)
            .expect("a vouch")
    };
    let after_a_theft = trust(&[vouched(&stolen, T0), word(1)]);
    assert_eq!(after_a_theft.lowest(), 1);
    assert_eq!(after_a_theft.retires_at(0), Some(T0 + 3600));
    for now in [0, T0, T0 + 3600] {
        assert!(!after_a_theft.accepts(0, now), "{now}");
        assert!(after_a_theft.accepts(1, now), "{now}");
    }
    let without_one = trust(&[vouched(&stolen, T0), word(0)]);
    assert!(without_one.accepts(0, T0 + 3600));

    // whoever writes the database cannot take the end out of the word, and a word that ends its own key is none
    let softer = KeyRow {
        lowest: 0,
        ..word(1)
    };
    assert_eq!(faults(&trust(&[softer])), [(1, KeyFault::BadVouch)]);
    assert_eq!(faults(&trust(&[word(2)])), [(1, KeyFault::EndsItself)]);
}

/// The root lets the key sign prices alone. A restore by it counts for nobody, although the signature holds.
#[test]
fn a_restore_by_a_key_for_prices_is_refused() {
    let key = map_key(0);
    let row = root()
        .vouch(&key, Uses::of(&[Use::Prices]), 0, T0)
        .expect("a vouch");
    let name = key.public().map_key_id();
    assert_eq!(
        trust(&[row]).check_restore(&name, RECORD, &signed_restore(&key), T0),
        Err(RestoreSigRefusal::NotItsUse { key_gen: 0 })
    );
}

/// The word that the group passes over an entry is a purpose of its own: the signature of a restore is none, a key for prices cannot give
/// it, and neither can a key that was replaced.
#[test]
fn only_a_key_that_may_skip_makes_the_group_pass_over_an_entry() {
    let (key, next) = (map_key(0), map_key(1));
    let name = key.public().map_key_id();
    let word = b"group 0, entry 7";
    let signature = key.sign_skip(word).expect("signs");
    let judge = |rows: &[KeyRow], signature: &[u8]| {
        trust(rows).check_skip(&name, word, signature, T0 + 3600)
    };
    let row = vouched(&key, T0);
    assert_eq!(judge(std::slice::from_ref(&row), &signature), Ok(()));
    let of_a_restore = key.sign_restore(word).expect("signs");
    assert_eq!(
        judge(std::slice::from_ref(&row), &of_a_restore),
        Err(RestoreSigRefusal::BadSignature { key_gen: 0 })
    );
    let for_prices = root()
        .vouch(&key, Uses::of(&[Use::Prices]), 0, T0)
        .expect("a vouch");
    assert_eq!(
        judge(&[for_prices], &signature),
        Err(RestoreSigRefusal::NotItsUse { key_gen: 0 })
    );
    let ends_it = root()
        .vouch(&next, Uses::ALL, 1, T0 + 3600)
        .expect("a vouch");
    assert_eq!(
        judge(&[row, ends_it], &signature),
        Err(RestoreSigRefusal::RetiredKey { key_gen: 0 })
    );
}
