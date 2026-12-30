//! The map's trust: only maps count that a map key signed for which the root vouches, a node never goes back to an older epoch or over
//! to a fork, and a rotated key takes over through the root's word.

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;

use super::*;
use crate::fixture::{
    even, grid, issuer, issuer_for, link, map_key, map_key_for, map_key_of, pay_at, root, root_of,
    time_servers, vouched, vouched_by, CLUSTER,
};
use crate::map::{
    AccountKind, Classes, FreeAccount, GroupKey, KeyNumbers, PaymentsKey, Rule, SignUp,
    StorageClass, VoterCount, MAX_TEXT,
};
use crate::names::{BoxId, RootId};
use crate::time_servers::TimeServers;

const T0: i64 = 1_760_000_000;

fn chain(key: &MapKey, n: u64) -> Vec<(ClusterMap, MapRow)> {
    let mut out = Vec::new();
    let mut m = grid(1, 1, 12, Rule::ONE_SERVER, even);
    m.cluster = CLUSTER.into();
    m.created_at = T0;
    for _ in 0..n {
        let row = key.sign(&m).expect("signs");
        out.push((m.clone(), row));
        m = m.successor(T0);
    }
    out
}

/// The root of the fixtures vouches for `key`, from T0 on.
fn anchored(key: &MapKey) -> MapTrust {
    key_trust(Some(&issuer()), &[], &[vouched(key, T0)])
}

/// Generation 0 from T0 on, generation 1 an hour later.
fn two_generations() -> (MapKey, MapKey, MapTrust) {
    let (k0, k1) = (map_key(0), map_key(1));
    let rows = [vouched(&k0, T0), vouched(&k1, T0 + 3600)];
    let trust = key_trust(Some(&issuer()), &[], &rows);
    assert_eq!(trust.trusted().len(), 2, "{:?}", trust.refused());
    (k0, k1, trust)
}

/// What a node keeps of `m`, signed by generation `key_gen`.
fn memory_by(m: &ClusterMap, key_gen: u32) -> MapMemory {
    MapMemory {
        cluster: m.cluster.clone(),
        epoch: m.epoch,
        hash: map_hash(m),
        key_gen,
        cluster_version: m.cluster_version,
        removed: Vec::new(),
        key_numbers: m.key_numbers.clone(),
        settles: false,
        dispute: None,
    }
}

fn memory(m: &ClusterMap) -> MapMemory {
    memory_by(m, 0)
}

/// The refused epochs with their reasons.
fn refused(out: &Outcome) -> Vec<(u64, Refusal)> {
    out.refused
        .iter()
        .map(|r| (r.epoch, r.refusal.clone()))
        .collect()
}

fn taken(out: &Outcome) -> Option<(u64, u32)> {
    out.take.as_ref().map(|(r, _)| (r.epoch, r.key_gen))
}

/// `row` with another text and the hash that fits it, but the old signature.
fn with_body(row: &MapRow, body: String) -> MapRow {
    MapRow {
        hash: MapHash::of(&body).to_string(),
        body,
        ..row.clone()
    }
}

/// `body` signed by `key` as it is, whatever it says: what a careless or stolen map key can produce.
fn signed_text(key: &MapKey, epoch: u64, body: &str) -> MapRow {
    // a text that is no map has no list of seeds, and the reader refuses it before it asks for one
    let seeds = read(body).map(|m| SeedList::of(&m, MapHash::of(body)).text());
    let over_map = key.sign_map(body).expect("signs");
    let over_seeds = key.sign_seeds(&seeds.unwrap_or_default()).expect("signs");
    MapRow {
        cluster: "eu1".into(),
        epoch,
        body: body.to_string(),
        hash: MapHash::of(body).to_string(),
        key_gen: key.gen,
        sig: format!("{over_map}.{over_seeds}"),
        created_at: T0,
    }
}

#[test]
fn a_map_signed_by_a_key_of_the_root_is_taken() {
    let key = map_key(0);
    let maps = chain(&key, 3);
    let rows: Vec<MapRow> = maps.iter().map(|(_, r)| r.clone()).collect();
    let out = accept(&anchored(&key), None, "eu1", &rows, T0);
    assert!(out.refused.is_empty(), "{:?}", out.refused);
    let (row, map) = out.take.expect("the newest");
    assert_eq!((row.epoch, map.epoch), (3, 3));
    assert_eq!(
        map.prev,
        map_hash(&maps[1].0),
        "the chain links epoch 3 to epoch 2"
    );
}

#[test]
fn a_forged_map_is_refused() {
    let key = map_key(0);
    let trust = anchored(&key);
    let (map, row) = chain(&key, 1).remove(0);
    // signed by someone else's key under the number of the trusted generation
    let thief = map_key_of(&root(), 0, 9);
    let forged = thief.sign(&map).expect("signs");
    assert_eq!(
        verify_row(&trust, &forged, T0),
        Err(Refusal::BadSignature { key_gen: 0 })
    );
    // a valid row whose body was changed afterwards (one more disk for a rogue server)
    let mut bigger = map.clone();
    bigger.disks[0].capacity_gb = 99_000;
    let mut tampered = with_body(&row, text_of(&bigger));
    assert_eq!(
        verify_row(&trust, &tampered, T0),
        Err(Refusal::BadSignature { key_gen: 0 })
    );
    // the row around a good body: another hash, another epoch
    tampered = row.clone();
    tampered.hash = map_hash(&bigger).to_string();
    assert_eq!(
        verify_row(&trust, &tampered, T0),
        Err(Refusal::HashMismatch)
    );
    tampered = row.clone();
    tampered.epoch = 9;
    assert!(matches!(
        verify_row(&trust, &tampered, T0),
        Err(Refusal::WrongRow { .. })
    ));
    let mut unsigned = row.clone();
    unsigned.sig = String::new();
    assert_eq!(verify_row(&trust, &unsigned, T0), Err(Refusal::Unsigned));
    // a generation nobody vouched for
    let mut other_gen = thief.sign(&map).expect("signs");
    other_gen.key_gen = 7;
    assert_eq!(
        verify_row(&trust, &other_gen, T0),
        Err(Refusal::UntrustedKey { key_gen: 7 })
    );
    let out = accept(&trust, None, "eu1", &[forged], T0);
    assert!(out.take.is_none());
    assert!(
        out.refused[0].refusal.alerts(),
        "a forged signature alerts the operator"
    );
}

/// Somebody can write into the database and has no key that may sign maps. Every row that he can make above map 3 is passed over, so map 3
/// is still the newest one. RED when one of them hides it.
#[test]
fn a_row_that_anybody_can_write_does_not_hide_the_newest_map() {
    let (key, next, trust) = two_generations();
    let row = chain(&key, 3).remove(2).1;
    let may_be = |row: &MapRow| may_be_newest(&trust, None, row, T0);
    assert_eq!(may_be(&row), Ok(()));

    let sig = |sig: String| MapRow { sig, ..row.clone() };
    let bigger = with_body(&row, row.body.replace("Azlin", "Somebody"));
    let bad = [
        sig(String::new()),
        sig(format!("{}.AAAA", row.sig)),
        MapRow {
            epoch: 900,
            ..row.clone()
        },
        MapRow {
            hash: MapHash::of("x").to_string(),
            ..row.clone()
        },
        MapRow {
            key_gen: 7,
            ..row.clone()
        },
        MapRow {
            key_gen: next.gen,
            ..row.clone()
        },
        with_body(&row, " ".repeat(MAX_BODY + 1)),
        bigger,
    ];
    for row in bad {
        let refusal = verify_row(&trust, &row, T0).expect_err("a bad row");
        assert_eq!(may_be(&row), Err(refusal));
    }
}

/// Passing over a row is for rows that say nothing. RED when a reader goes on to an older map although the operator signed a newer one that
/// this program is too old for, or although it knows no map key at all, so that it can judge no row.
#[test]
fn a_row_that_says_something_is_not_passed_over() {
    let (key, _, trust) = two_generations();
    let row = chain(&key, 1).remove(0).1;
    let later = signed_text(&key, 4, r#"{"form":999,"map":{}}"#);
    assert!(matches!(
        verify_row(&trust, &later, T0),
        Err(Refusal::NewerRelease { .. })
    ));
    assert_eq!(may_be_newest(&trust, None, &later, T0), Ok(()));
    let none = MapTrust::default();
    assert_eq!(verify_row(&none, &row, T0), Err(Refusal::NoTrustedKey));
    assert_eq!(may_be_newest(&none, None, &row, T0), Ok(()));
}

/// The key of the held map has ended since. The row of that map still counts for the reader that has it, and another row of that key does
/// not.
#[test]
fn the_held_map_is_found_after_the_end_of_its_key() {
    let (key, _, trust) = two_generations();
    let maps = chain(&key, 2);
    let held = memory(&maps[0].0);
    let late = T0 + 3600 + KEY_OVERLAP_SECS;
    let may_be = |row: &MapRow| may_be_newest(&trust, Some(&held), row, late);
    assert_eq!(may_be(&maps[0].1), Ok(()));
    assert_eq!(may_be(&maps[1].1), Err(Refusal::RetiredKey { key_gen: 0 }));
}

/// The gate of the signature: one of the two is not enough. The Ed25519 half and the ML-DSA half are each taken out, and each is
/// replaced by the half of another key; every one of the four is refused, and the untouched signature is taken.
#[test]
fn a_map_with_one_signature_of_two_is_refused() {
    use azul_crypto::sig::SigSet;
    use azul_crypto::Policy;
    use base64::engine::general_purpose::STANDARD;
    use base64::Engine;

    let key = map_key(0);
    let trust = anchored(&key);
    let (map, row) = chain(&key, 1).remove(0);
    let set = |sig: &str| {
        let bytes = STANDARD.decode(sig).expect("base64");
        SigSet::from_bytes(&bytes, &Policy::strongest().limits).expect("a set")
    };
    let (over_map, over_seeds) = row.signatures().expect("two signatures");
    let whole = set(over_map);
    assert_eq!(whole.records.len(), 2, "Ed25519 and ML-DSA-87");
    let thief = map_key_of(&root(), 0, 9).sign(&map).expect("signs");
    let thief = set(thief.signatures().expect("two signatures").0);
    let judge = |set: &SigSet| {
        let row = MapRow {
            sig: format!("{}.{over_seeds}", STANDARD.encode(set.to_bytes())),
            ..row.clone()
        };
        verify_row(&trust, &row, T0)
    };
    assert!(judge(&whole).is_ok());
    for half in [0, 1] {
        let mut one = whole.clone();
        one.records.remove(half);
        assert_eq!(judge(&one), Err(Refusal::BadSignature { key_gen: 0 }));
        let mut mixed = whole.clone();
        mixed.records[half] = thief.records[half].clone();
        assert_eq!(judge(&mixed), Err(Refusal::BadSignature { key_gen: 0 }));
        // the thief's bytes under the good key's name
        mixed.records[half].key_id = whole.records[half].key_id;
        assert_eq!(judge(&mixed), Err(Refusal::BadSignature { key_gen: 0 }));
    }
}

#[test]
fn a_node_that_knows_no_root_takes_no_map() {
    let key = map_key(0);
    let (_, row) = chain(&key, 1).remove(0);
    let none = key_trust(None, &[], &[vouched(&key, T0)]);
    assert_eq!(verify_row(&none, &row, T0), Err(Refusal::NoTrustedKey));
    let other = key_trust(
        Some(&issuer_for(&root_of(2), CLUSTER)),
        &[],
        &[vouched(&key, T0)],
    );
    assert_eq!(verify_row(&other, &row, T0), Err(Refusal::NoTrustedKey));
}

/// The map key of a second cluster of the same database, vouched for by its own root, says it is of this one. It cannot sign such a
/// map with our crate; one made by hand is refused, and the operator is told.
#[test]
fn a_map_that_names_another_root_is_refused() {
    let key = map_key(0);
    let mut map = chain(&key, 1).remove(0).0;
    map.root = root_of(2).id();
    assert!(key.sign(&map).is_err());
    let row = signed_text(&key, 1, &text_of(&map));
    let refusal = verify_row(&anchored(&key), &row, T0).expect_err("another root");
    assert_eq!(refusal, Refusal::OtherRoot);
    assert!(refusal.alerts());
}

/// The key of the cluster for trials signs a map that says it is of the customers' cluster, and the key of the customers signs one that
/// says it is of the trials. Our crate signs neither; made by hand, both are refused.
#[test]
fn a_map_of_another_cluster_of_the_same_root_is_refused() {
    let ours = map_key(0);
    let trials = map_key_for(issuer_for(&root(), "trials"), 0, 1);
    let map = chain(&ours, 1).remove(0).0;
    assert!(trials.sign(&map).is_err());
    let by_trials = signed_text(&trials, 1, &text_of(&map));
    let both = key_trust(
        Some(&issuer()),
        &[],
        &[vouched(&trials, T0), vouched(&ours, T0)],
    );
    assert_eq!(
        verify_row(&both, &by_trials, T0),
        Err(Refusal::BadSignature { key_gen: 0 })
    );

    let mut renamed = map;
    renamed.cluster = "trials".into();
    assert!(ours.sign(&renamed).is_err());
    let row = MapRow {
        cluster: "trials".into(),
        ..signed_text(&ours, 1, &text_of(&renamed))
    };
    let refusal = verify_row(&anchored(&ours), &row, T0).expect_err("another cluster");
    assert_eq!(refusal, Refusal::OtherCluster);
    assert!(refusal.alerts());
}

/// One key for the map and another one for the prices: what each of them signs counts for its own purpose alone.
#[test]
fn a_key_signs_only_what_the_root_lets_it_sign() {
    let key = map_key(0);
    let (_, row) = chain(&key, 1).remove(0);
    let with = |uses: &[Use]| {
        let word = root().vouch(&key, Uses::of(uses), 0, T0).expect("a vouch");
        key_trust(Some(&issuer()), &[], &[word])
    };
    let list = b"a price list";
    let signature = key.sign_prices(list).expect("signs");
    let judge = |trust: &MapTrust| check_signature(trust, Purpose::Prices, 0, list, &signature, T0);
    let refusal = Refusal::NotItsUse { key_gen: 0 };

    let for_maps = with(&[Use::Map, Use::Seeds]);
    assert!(verify_row(&for_maps, &row, T0).is_ok());
    assert_eq!(judge(&for_maps), Err(refusal.clone()));
    let for_prices = with(&[Use::Prices]);
    assert_eq!(judge(&for_prices), Ok(()));
    assert_eq!(verify_row(&for_prices, &row, T0), Err(refusal.clone()));
    assert!(refusal.alerts());
    // a map brings its list of the seeds, so a key that may not sign one signs no map either
    assert_eq!(verify_row(&with(&[Use::Map]), &row, T0), Err(refusal));
}

#[test]
fn an_old_epoch_is_refused_after_the_newest_was_deleted_from_turso() {
    let key = map_key(0);
    let maps = chain(&key, 3);
    let held = memory(&maps[2].0);
    // Turso lost epoch 3; epochs 1 and 2 are still there
    let rows: Vec<MapRow> = maps[..2].iter().map(|(_, r)| r.clone()).collect();
    let out = accept(&anchored(&key), Some(&held), "eu1", &rows, T0);
    assert!(out.take.is_none(), "the node keeps epoch 3");
    assert_eq!(refused(&out), [(2, Refusal::Older { held: 3 })]);
    assert!(out.refused[0].refusal.alerts());
}

/// An empty table is no answer "there is nothing new" to a node that holds a map: somebody deleted the rows, or it is another database.
#[test]
fn a_database_without_any_map_is_reported_when_one_is_held() {
    let key = map_key(0);
    let held = memory(&chain(&key, 3)[2].0);
    let out = accept(&anchored(&key), Some(&held), "eu1", &[], T0);
    assert!(out.take.is_none());
    assert_eq!(refused(&out), [(3, Refusal::AllGone { held: 3 })]);
    assert!(out.refused[0].refusal.alerts());
    // a node that never had one is told nothing
    let out = accept(&anchored(&key), None, "eu1", &[], T0);
    assert!(out.refused.is_empty());
}

#[test]
fn a_fork_is_refused() {
    let key = map_key(0);
    let maps = chain(&key, 2);
    let held = memory(&maps[1].0);
    // a different epoch 2 (same predecessor, other content), properly signed
    let mut other = maps[1].0.clone();
    other.disks[3].weight_milli = 500;
    let fork = key.sign(&other).expect("signs");
    let out = accept(
        &anchored(&key),
        Some(&held),
        "eu1",
        std::slice::from_ref(&fork),
        T0,
    );
    assert!(out.take.is_none());
    assert!(matches!(out.refused[0].refusal, Refusal::Fork { .. }));
    assert!(out.refused[0].refusal.alerts());
    // and an epoch 3 built on the fork does not chain onto what the node holds: it names a second epoch 2, which nobody lists
    let on_fork = key.sign(&other.successor(T0)).expect("signs");
    let out = accept(&anchored(&key), Some(&held), "eu1", &[on_fork], T0);
    assert!(out.take.is_none());
    assert_eq!(
        refused(&out)[0],
        (3, Refusal::BrokenChain { prev_epoch: 2 })
    );
    assert_eq!(disputed(&out), Some(2));
    // two different maps at one epoch in one poll: neither is taken
    let out = accept(&anchored(&key), None, "eu1", &[maps[1].1.clone(), fork], T0);
    assert_eq!(taken(&out), None);
}

/// Two histories that part after map 1: `one` is 1, 2, 3 and `other` is 1, 2', 3'. In 2 disk 3 has another weight, in 2' disk 4.
struct TwoSides {
    key: MapKey,
    trust: MapTrust,
    one: Vec<(ClusterMap, MapRow)>,
    other: Vec<(ClusterMap, MapRow)>,
}

impl TwoSides {
    fn new() -> TwoSides {
        let key = map_key(0);
        let first = chain(&key, 1).remove(0);
        let side = |disk: usize| {
            let mut second = first.0.successor(T0);
            second.disks[disk].weight_milli = 500;
            let third = second.successor(T0);
            let signed = |map: ClusterMap| {
                let row = key.sign(&map).expect("signs");
                (map, row)
            };
            vec![first.clone(), signed(second), signed(third)]
        };
        TwoSides {
            trust: anchored(&key),
            one: side(3),
            other: side(4),
            key,
        }
    }

    /// The rows of `one` and of `other` with these numbers.
    fn rows(&self, one: &[usize], other: &[usize]) -> Vec<MapRow> {
        let of = |side: &[(ClusterMap, MapRow)], numbers: &[usize]| {
            let rows = numbers.iter().map(|n| side[n - 1].1.clone());
            rows.collect::<Vec<_>>()
        };
        [of(&self.one, one), of(&self.other, other)].concat()
    }

    fn hashes(&self, epoch: usize) -> [MapHash; 2] {
        [
            map_hash(&self.one[epoch - 1].0),
            map_hash(&self.other[epoch - 1].0),
        ]
    }

    /// Map 4 on top of `one`, with the word of `root` about `counts`.
    fn settled_by(&self, root: &RootKey, counts: &[(u64, MapHash)]) -> MapRow {
        let row = self.key.sign(&self.one[2].0.successor(T0)).expect("signs");
        root.settle(&row, counts.iter().copied().collect())
            .expect("settles")
    }

    /// Map 4 with a word that says it is of the root key and is signed by another one: what somebody without the root key can write.
    fn settled_by_a_stranger(&self, counts: &[(u64, MapHash)]) -> MapRow {
        let stranger = root_of(2);
        let mut map = self.one[2].0.successor(T0);
        let row = self.key.sign(&map).expect("signs");
        map.root = stranger.id();
        let theirs = map_key_of(&stranger, 0, 7).sign(&map).expect("signs");
        let word = stranger
            .settle(&theirs, counts.iter().copied().collect())
            .expect("settles");
        let word = word.word().expect("a word");
        MapRow {
            sig: format!("{}.{word}", row.sig),
            ..row
        }
    }

    /// Map 4 with a word that a thief of the map key writes: it names the root key and has the map key's signature.
    fn settled_by_the_map_key(&self) -> MapRow {
        let row = self.settled();
        let (signed, word) = row.sig.rsplit_once('.').expect("three parts");
        let mut word: serde_json::Value =
            serde_json::from_slice(&STANDARD.decode(word).expect("base64")).expect("a word");
        let text = word["word"].as_str().expect("a text").to_string();
        word["sig"] = self.key.sign_map(&text).expect("signs").into();
        let word = STANDARD.encode(word.to_string());
        MapRow {
            sig: format!("{signed}.{word}"),
            ..row
        }
    }

    /// Map 4 as the operator makes it: the maps of `one` count.
    fn settled(&self) -> MapRow {
        let counts = [(2, self.hashes(2)[0]), (3, self.hashes(3)[0])];
        self.settled_by(&root(), &counts)
    }

    /// A look at `rows` by a node that keeps `held`, and what it keeps after it.
    fn look(&self, held: &MapMemory, rows: &[MapRow]) -> (Outcome, MapMemory) {
        let out = accept(&self.trust, Some(held), "eu1", rows, T0);
        let mut keeps = match &out.take {
            Some((row, map)) => MapMemory::of(row, map),
            None => held.clone(),
        };
        keeps.dispute = out.dispute.clone();
        (out, keeps)
    }
}

/// The number of the dispute that is open after this look, when the node says so among its refusals as well.
fn disputed(out: &Outcome) -> Option<u64> {
    let said = out.refused.iter().find_map(|r| match &r.refusal {
        Refusal::Disputed { dispute } => Some(dispute),
        _ => None,
    });
    assert_eq!(said, out.dispute.as_ref(), "{:?}", out.refused);
    assert!(said.is_none() || out.refused.iter().any(|r| r.refusal.alerts()));
    said.map(|d| d.epoch)
}

/// RED when a node that has seen 2 and 2' jumps over the disputed number to map 3.
#[test]
fn the_map_after_a_disputed_one_is_not_taken() {
    let sides = TwoSides::new();
    let held = memory(&sides.one[0].0);
    let (out, keeps) = sides.look(&held, &sides.rows(&[1, 2, 3], &[2]));
    assert_eq!((taken(&out), disputed(&out)), (None, Some(2)));
    assert_eq!(
        keeps.dispute.map(|d| d.hashes),
        Some(sides.hashes(2).into_iter().collect())
    );
    // the maps below the disputed number are taken
    let fourth = sides.one[2].0.successor(T0);
    let mut other = fourth.clone();
    other.disks[5].weight_milli = 700;
    let mut rows = sides.rows(&[2, 3], &[]);
    rows.extend([fourth, other].map(|m| sides.key.sign(&m).expect("signs")));
    let (out, keeps) = sides.look(&held, &rows);
    assert_eq!((taken(&out), disputed(&out)), (Some((3, 0)), Some(4)));
    assert_eq!(keeps.epoch, 3);
}

/// RED when the held map falls out of the comparison because the database lists it beside the other one.
#[test]
fn two_rows_with_the_held_number_in_one_answer_stop_later_maps() {
    let sides = TwoSides::new();
    let held = memory(&sides.one[1].0);
    let (out, keeps) = sides.look(&held, &sides.rows(&[2, 3], &[2]));
    assert_eq!((taken(&out), disputed(&out)), (None, Some(2)));
    assert!(keeps.same_map(&held), "it keeps the map it has");
}

/// The database has one row for a number, so this is how a node really meets it: it holds 2, the row is replaced, and later maps of
/// both sides come. RED when the node forgets the dispute with the row.
#[test]
fn a_dispute_is_remembered_after_its_row_is_deleted_and_after_a_restart() {
    let sides = TwoSides::new();
    let held = memory(&sides.one[1].0);
    let (out, keeps) = sides.look(&held, &sides.rows(&[], &[2]));
    assert_eq!((taken(&out), disputed(&out)), (None, Some(2)));
    let looks = [
        sides.rows(&[2, 3], &[]),
        sides.rows(&[], &[2, 3]),
        sides.rows(&[3], &[]),
        sides.rows(&[1], &[]),
        Vec::new(),
    ];
    for rows in looks {
        // what the node reads back from its own disk after a restart
        let text = serde_json::to_string(&keeps).expect("writes");
        let read: MapMemory = serde_json::from_str(&text).expect("reads");
        let (out, after) = sides.look(&read, &rows);
        assert_eq!((taken(&out), disputed(&out)), (None, Some(2)));
        assert_eq!(after, keeps);
    }
}

/// A node of before has no such field in its file, and one without a dispute writes none.
#[test]
fn a_memory_without_a_dispute_reads_and_is_written_as_before() {
    let held = memory(&chain(&map_key(0), 1)[0].0);
    let text = serde_json::to_string(&held).expect("writes");
    assert!(!text.contains("dispute"), "{text}");
    let read: MapMemory = serde_json::from_str(&text).expect("reads");
    assert_eq!(read, held);
}

/// RED when the word of the root key does not bring every node to map 4, whichever side it is on and whatever it has seen.
#[test]
fn the_root_key_settles_a_dispute() {
    let sides = TwoSides::new();
    let settled = sides.settled();
    let one = |n: usize| memory(&sides.one[n - 1].0);
    let other = |n: usize| memory(&sides.other[n - 1].0);
    let cases = [
        ("holds 1", one(1), sides.rows(&[2, 3], &[2])),
        ("holds 2", one(2), sides.rows(&[], &[2])),
        ("holds 3", one(3), sides.rows(&[], &[3])),
        ("holds 2'", other(2), sides.rows(&[2, 3], &[])),
        ("holds 3'", other(3), sides.rows(&[2, 3], &[])),
        ("holds 3' and knows of nothing", other(3), Vec::new()),
    ];
    for (who, held, seen) in cases {
        let (out, keeps) = sides.look(&held, &seen);
        assert_eq!(taken(&out), None, "{who}: {:?}", out.refused);
        // in the same look, and later when only the last row is listed
        for (held, rows) in [
            (&held, [seen.clone(), vec![settled.clone()]].concat()),
            (&keeps, vec![settled.clone()]),
        ] {
            let (out, after) = sides.look(held, &rows);
            assert_eq!(taken(&out), Some((4, 0)), "{who}: {:?}", out.refused);
            assert_eq!(after.dispute, None, "{who}");
            assert_eq!(out.anew_from, Some(T0), "{who}");
            // and the chain goes on from there
            let fifth = out.take.expect("map 4").1.successor(T0);
            let fifth = sides.key.sign(&fifth).expect("signs");
            assert_eq!(taken(&sides.look(&after, &[fifth]).0), Some((5, 0)));
        }
    }
}

/// RED when a node goes on with its map 2 although a map 3 is built on another 2, or when it then no longer finds map 4, which settles it.
#[test]
fn a_map_that_names_another_one_before_it_opens_a_dispute() {
    let sides = TwoSides::new();
    let [ours, theirs] = [&sides.one, &sides.other].map(|side| memory(&side[1].0));
    let hashes = Some(sides.hashes(2).into_iter().collect());
    let (out, keeps) = sides.look(&ours, &sides.rows(&[1], &[3]));
    assert_eq!((taken(&out), disputed(&out)), (None, Some(2)));
    assert_eq!(keeps.dispute.map(|d| d.hashes), hashes);
    // map 2 is taken in the same look, and 3' does not follow it
    let (out, keeps) = sides.look(&memory(&sides.one[0].0), &sides.rows(&[2], &[3]));
    assert_eq!((taken(&out), disputed(&out)), (Some((2, 0)), Some(2)));
    assert_eq!(keeps.dispute.map(|d| d.hashes), hashes);

    let rows = [sides.rows(&[3], &[]), vec![sides.settled()]].concat();
    let (out, keeps) = sides.look(&theirs, &rows);
    assert_eq!((taken(&out), keeps.dispute), (Some((4, 0)), None));
}

/// The database was set back to map 1, and the operator signed a new map 2 there. RED when a node with map 3 says only that this one is
/// old, or when it also says so about the map 2 that its own is built on.
#[test]
fn a_node_knows_the_map_right_below_its_own() {
    let sides = TwoSides::new();
    let third = &sides.one[2].0;
    let held = memory(third);
    let look =
        |rows: Vec<MapRow>| accept_over(&sides.trust, Some(&held), Some(third), "eu1", &rows, T0);
    let out = look(sides.rows(&[1], &[2]));
    assert_eq!((taken(&out), disputed(&out)), (None, Some(2)));
    for rows in [
        sides.rows(&[1, 2], &[]),
        sides.rows(&[1], &[]),
        sides.rows(&[3], &[2]),
    ] {
        assert_eq!(look(rows).dispute, None);
    }
    // map 4 settled it. Somebody deletes 3 and 4 and puts 3' back
    let row = sides.settled();
    let fourth = row.parse().expect("a map");
    let held = MapMemory::of(&row, &fourth);
    let rows = sides.rows(&[1], &[3]);
    let out = accept_over(&sides.trust, Some(&held), Some(&fourth), "eu1", &rows, T0);
    assert_eq!(refused(&out), [(3, Refusal::Older { held: 4 })]);
}

/// 3 and 3' are both built on 2, and the one that counts is 2', which has no map 3. RED when nothing can end the dispute about 3 then.
#[test]
fn a_dispute_ends_when_the_history_left_the_other_one_below_it() {
    let sides = TwoSides::new();
    let mut again = sides.one[2].0.clone();
    again.disks[5].weight_milli = 700;
    let again = sides.key.sign(&again).expect("signs");
    let (_, keeps) = sides.look(
        &memory(&sides.one[1].0),
        &[sides.rows(&[3], &[]), vec![again]].concat(),
    );
    assert_eq!(keeps.dispute.as_ref().map(|d| d.epoch), Some(3));
    let word = sides.settled_by(&root(), &[(2, sides.hashes(2)[1])]);
    let (out, after) = sides.look(&keeps, &[word]);
    assert_eq!((taken(&out), after.dispute), (Some((4, 0)), None));
}

/// A node holds 2', and map 3 is gone from the database. Map 4 does not fit 2': a server that was removed there is a member. RED when
/// the node stops at it and never sees map 5, with which the root key says that 2 counts.
#[test]
fn a_word_of_the_root_key_is_found_behind_a_map_that_does_not_fit() {
    let key = map_key(0);
    let trust = anchored(&key);
    let (first, theirs, _) = with_a_removed_server(&key);
    let held = memory(&theirs);
    let ours = first.successor(T0 + 1);
    let fourth = ours.successor(T0).successor(T0);
    let fifth = key.sign(&fourth.successor(T0)).expect("signs");
    let counts = [(2, map_hash(&ours)), (4, map_hash(&fourth))];
    let word = root()
        .settle(&fifth, counts.into_iter().collect())
        .expect("settles");
    let fourth = key.sign(&fourth).expect("signs");
    let look = |rows: &[MapRow]| accept_over(&trust, Some(&held), Some(&theirs), "eu1", rows, T0);
    assert_eq!(taken(&look(&[fourth.clone(), fifth])), None);
    let out = look(&[fourth, word]);
    assert_eq!(taken(&out), Some((5, 0)), "{:?}", out.refused);
}

/// Files lie in the trash while nobody can fetch them back. RED when their time does not start anew with the map that settles the
/// dispute: also on a server that sees that map only together with later ones, or not at all, and on one that starts with a clock that is
/// ten days behind. RED too when an ordinary next map starts it anew.
#[test]
fn the_time_of_the_trash_starts_anew_with_the_map_that_settles_a_dispute() {
    let sides = TwoSides::new();
    let held = memory(&sides.one[1].0);
    let settled = sides.settled();
    let fifth = settled.parse().expect("a map").successor(T0);
    let sixth = sides.key.sign(&fifth.successor(T0)).expect("signs");
    let year = 365 * 86_400;
    let ahead = sides.key.sign(&fifth.successor(T0 + year)).expect("signs");
    let fifth = sides.key.sign(&fifth).expect("signs");
    let look = |rows: &[MapRow], now: i64| {
        let out = accept(&sides.trust, Some(&held), "eu1", rows, now);
        (taken(&out).map(|(epoch, _)| epoch), out.anew_from)
    };
    let day = 86_400;
    let third = sides.rows(&[3], &[]);
    assert_eq!(look(&third, T0), (Some(3), None));
    let all = [third, vec![settled.clone(), fifth, sixth.clone()]].concat();
    assert_eq!(look(&all, T0 + day), (Some(6), Some(T0 + day)));
    assert_eq!(look(&[settled], T0 - 10 * day), (Some(4), Some(T0)));
    assert_eq!(look(&[sixth], T0 + day), (Some(6), Some(T0 + day)));
    // the map key alone cannot say until when the trash is kept
    assert_eq!(look(&[ahead], T0), (Some(6), Some(T0)));
}

/// RED when a server whose copy of its map is damaged does not take the same map from a row that has lost the word of the root key: it
/// would stand still without a map.
#[test]
fn a_row_without_the_word_is_still_the_same_map() {
    let sides = TwoSides::new();
    let row = sides.settled();
    let map = row.parse().expect("a map");
    let settled = MapMemory::of(&row, &map);
    let mut plain = row.clone();
    let word = format!(".{}", row.word().expect("a word"));
    plain.sig = plain.sig.replace(&word, "");
    assert!(plain.word().is_none());
    assert!(MapMemory::of(&plain, &map).same_map(&settled));
    assert!(!memory(&sides.one[2].0).same_map(&settled));
}

/// RED when something ends a dispute that is not the word of this cluster's root key about this number and one of its maps.
#[test]
fn an_order_of_the_map_key_ends_no_dispute() {
    let sides = TwoSides::new();
    let (_, keeps) = sides.look(&memory(&sides.one[1].0), &sides.rows(&[], &[2]));
    let [ours, theirs] = sides.hashes(2);
    let third = map_hash(&sides.one[2].0);
    let plain = sides.key.sign(&sides.one[2].0.successor(T0)).expect("4");
    let mut moved = plain.clone();
    let word = sides.settled().word().expect("a word").to_string();
    moved.sig = format!("{}.{word}", moved.sig);
    let mut stolen = sides
        .key
        .sign(&sides.one[2].0.successor(T0 + 1))
        .expect("4");
    stolen.sig = format!("{}.{word}", stolen.sig);
    let mut broken = plain.clone();
    broken.sig.push_str(".AAAA");
    let bad = |out: &Outcome| {
        let is = |r: &MapRefusal| matches!(r.refusal, Refusal::BadSettlement { .. });
        out.refused.iter().any(is)
    };
    for (what, row, unreadable) in [
        ("no word", plain, false),
        (
            "another number",
            sides.settled_by(&root(), &[(3, ours)]),
            false,
        ),
        (
            "another root key",
            sides.settled_by_a_stranger(&[(2, ours)]),
            true,
        ),
        ("the word of another map", stolen, true),
        (
            "an order of the map key",
            sides.settled_by_the_map_key(),
            true,
        ),
        ("a broken word", broken, true),
    ] {
        let (out, after) = sides.look(&keeps, std::slice::from_ref(&row));
        assert_eq!(
            (taken(&out), disputed(&out)),
            (None, Some(2)),
            "{what}: {:?}",
            out.refused
        );
        assert_eq!(bad(&out), unreadable, "{what}: {:?}", out.refused);
        assert_eq!(after, keeps, "{what}");
    }
    // either of the two may be the one that counts, also a third one that this server never saw, and a word stays good with the row it
    // was made for
    let [theirs, third] = [theirs, third].map(|hash| sides.settled_by(&root(), &[(2, hash)]));
    for row in [theirs, third, moved] {
        assert_eq!(taken(&sides.look(&keeps, &[row]).0), Some((4, 0)));
    }
}

/// On the side that counts, a map with the word of the root key may change no more than any other: here the numbers of the keys go back
/// in map 4. RED
/// when it is taken, or when the node then no longer takes map 5, which the operator signs after he has seen that.
#[test]
fn what_no_map_may_change_holds_for_one_that_settles_too() {
    let sides = TwoSides::new();
    let one_key = KeyNumbers {
        given_out: 1,
        signs_from: 1,
    };
    let counted = vec![GroupNumbers {
        identity: one_key,
        ..GroupNumbers::none_yet(0)
    }];
    let held = MapMemory {
        key_numbers: counted.clone(),
        ..memory(&sides.one[1].0)
    };
    let (_, keeps) = sides.look(&held, &sides.rows(&[], &[2]));
    let fourth = sides.settled();
    let (out, after) = sides.look(&keeps, std::slice::from_ref(&fourth));
    assert_eq!((taken(&out), disputed(&out)), (None, Some(2)));
    assert!(
        matches!(out.refused[0].refusal, Refusal::LowerKeyNumbers { .. }),
        "{:?}",
        out.refused
    );
    assert_eq!(after, keeps);
    let mut fifth = fourth.parse().expect("a map").successor(T0);
    fifth.key_numbers = counted;
    let row = sides.key.sign(&fifth).expect("signs");
    let counts = std::collections::BTreeMap::from([(2, sides.hashes(2)[0])]);
    let row = root().settle(&row, counts).expect("settles");
    let (out, after) = sides.look(&keeps, &[fourth, row]);
    assert_eq!((taken(&out), after.dispute), (Some((5, 0)), None));
}

/// Somebody with the stolen map key signed 2': server 2 is removed there, disk 1 is out, the numbers of the keys are higher. RED when a
/// server that took 2' holds that against map 4, or when it empties a disk that has been in use.
#[test]
fn a_server_with_the_map_that_lost_takes_the_one_that_counts() {
    let key = map_key(0);
    let trust = anchored(&key);
    let (first, mut theirs, _) = with_a_removed_server(&key);
    theirs.disks[0].state = DiskState::Draining;
    theirs.key_numbers[0].identity = KeyNumbers {
        given_out: 9,
        signs_from: 9,
    };
    let held = MapMemory::of(&key.sign(&theirs).expect("signs"), &theirs);
    let ours = first.successor(T0 + 1);
    let third = |change: &dyn Fn(&mut ClusterMap)| {
        let mut next = ours.successor(T0);
        change(&mut next);
        let row = key.sign(&next).expect("signs");
        let counts = std::collections::BTreeMap::from([(2, map_hash(&ours))]);
        root().settle(&row, counts).expect("settles")
    };
    let look = |row: MapRow| accept_over(&trust, Some(&held), Some(&theirs), "eu1", &[row], T0);
    let out = look(third(&|_| ()));
    assert_eq!(taken(&out), Some((3, 0)), "{:?}", out.refused);
    let out = look(third(&|m| m.disks[0].state = DiskState::BurnIn));
    let emptied = Refusal::BadTransition {
        disk: first.disks[0].id,
        from: DiskState::Draining,
        to: DiskState::BurnIn,
    };
    assert_eq!((taken(&out), refused(&out)), (None, vec![(3, emptied)]));
    // pieces lie on disk 1, so it has to stay in the list
    let out = look(third(&|m| {
        m.disks.remove(0);
    }));
    let dropped = Refusal::DroppedDisk {
        disk: first.disks[0].id,
        was: DiskState::Draining,
    };
    assert_eq!((taken(&out), refused(&out)), (None, vec![(3, dropped)]));
}

/// RED when a person who reads the refusal does not learn what still works.
#[test]
fn the_text_of_a_dispute_says_what_stands_still_and_what_goes_on() {
    let sides = TwoSides::new();
    let (out, _) = sides.look(&memory(&sides.one[1].0), &sides.rows(&[], &[2]));
    let last = out.refused.last().expect("the dispute");
    let text = last.refusal.to_string();
    let [ours, theirs] = sides.hashes(2).map(|hash| hash.to_string());
    for part in [
        "2 signed maps have the number 2",
        &ours[..12],
        &theirs[..12],
        "Until the root key says which one counts, no new file is taken",
        "on an encrypted drive nothing can be saved, renamed or deleted",
        "Reading goes on",
        "taking a device or a person out works",
        "nothing is lost",
    ] {
        assert!(text.contains(part), "{part}: {text}");
    }
}

/// RED when somebody who only writes the database, or who found an old map key, can stop the cluster.
#[test]
fn a_map_without_a_good_signature_opens_no_dispute() {
    let sides = TwoSides::new();
    let held = memory(&sides.one[1].0);
    let mut forged = sides.other[1].1.clone();
    forged.sig = sides.one[1].1.sig.clone();
    let stranger = map_key_of(&root_of(2), 0, 7);
    let mut of_a_stranger = sides.other[1].0.clone();
    of_a_stranger.root = stranger.root();
    let of_a_stranger = stranger.sign(&of_a_stranger).expect("signs");
    let mut unsigned = sides.other[1].1.clone();
    unsigned.sig.clear();
    for bad in [forged, of_a_stranger, unsigned] {
        for held in [&held, &memory(&sides.one[0].0)] {
            let rows = [vec![bad.clone()], sides.rows(&[2, 3], &[])].concat();
            let (out, keeps) = sides.look(held, &rows);
            assert_eq!(taken(&out), Some((3, 0)), "{:?}", out.refused);
            assert_eq!(keeps.dispute, None);
        }
    }
    // the same map twice, and another one below the held number
    let rows = [sides.rows(&[2, 2, 3], &[]), sides.rows(&[3], &[])].concat();
    assert_eq!(sides.look(&held, &rows).1.dispute, None);
    let third = memory(&sides.one[2].0);
    let (out, _) = sides.look(&third, &sides.rows(&[3], &[2]));
    assert_eq!(out.dispute, None, "{:?}", out.refused);
}

#[test]
fn a_replaced_key_opens_no_dispute() {
    let (k0, k1, trust) = two_generations();
    let maps = chain(&k0, 2);
    let mut other = maps[1].0.clone();
    other.disks[3].weight_milli = 500;
    let by_new = k1.sign(&other).expect("signs");
    let rows = [maps[1].1.clone(), by_new];
    let now = T0 + 3600;
    let retired = Refusal::RetiredKey { key_gen: 0 };
    // held by the new key, and the old one still signs by the clock
    let held = memory_by(&other, 1);
    let out = accept(&trust, Some(&held), "eu1", &rows, now);
    assert_eq!(refused(&out), [(2, retired.clone())]);
    // the other way round it does: the held map is by the old key, and the new one signed another
    let held = memory_by(&maps[1].0, 0);
    let out = accept(&trust, Some(&held), "eu1", &rows, now);
    assert_eq!((taken(&out), disputed(&out)), (None, Some(2)));
    // after the end of the old key only the new one counts
    let below = memory_by(&maps[0].0, 0);
    let out = accept(&trust, Some(&below), "eu1", &rows, now + KEY_OVERLAP_SECS);
    assert_eq!((taken(&out), out.dispute.clone()), (Some((2, 1)), None));
}

#[test]
fn the_root_key_settles_only_what_lies_below_the_map() {
    let sides = TwoSides::new();
    let row = &sides.one[2].1;
    let hash = sides.hashes(2)[0];
    let settle = |counts: &[(u64, MapHash)]| root().settle(row, counts.iter().copied().collect());
    assert!(settle(&[(2, hash)]).is_ok());
    assert!(settle(&[]).is_err());
    assert!(settle(&[(2, hash), (3, hash)]).is_err());
    let counts = std::collections::BTreeMap::from([(2, hash)]);
    assert!(root_of(2).settle(row, counts).is_err());
}

#[test]
fn a_rotated_key_takes_over_through_the_roots_word() {
    let (k0, k1, trust) = two_generations();
    let maps = chain(&k0, 1);
    let next = maps[0].0.successor(T0 + 3600);
    let row = k1.sign(&next).expect("signs");
    let out = accept(
        &trust,
        Some(&memory(&maps[0].0)),
        "eu1",
        &[maps[0].1.clone(), row],
        T0 + 3600,
    );
    assert!(out.refused.is_empty(), "{:?}", out.refused);
    assert_eq!(taken(&out), Some((2, 1)));
}

#[test]
fn a_retired_key_signs_no_new_epoch() {
    let (k0, _, trust) = two_generations();
    let (_, row) = chain(&k0, 1).remove(0);
    let late = T0 + 3600 + KEY_OVERLAP_SECS;
    assert_eq!(
        verify_row(&trust, &row, late),
        Err(Refusal::RetiredKey { key_gen: 0 })
    );
    assert!(verify_row(&trust, &row, late - 1).is_ok());
}

/// X-DELTA-EDGE-10 and X-DELTA-NODE5-11: the generation that signs the chain never goes back, and the memory of the held map is enough
/// to know it. Retiring a generation by the clock alone lets a retired key's NEXT epoch in for as long as the node's clock is behind:
/// the clock here is a year behind the end of generation 0. A row above the held epoch signed by an older generation is refused, one
/// that follows a newer generation's row in the same poll too; the same generation and a newer one are taken.
#[test]
fn the_generation_that_signs_the_chain_never_goes_back() {
    let (k0, k1, trust) = two_generations();
    let maps = chain(&k0, 4);
    let by0 = |i: usize| maps[i].1.clone();
    let by1 = |i: usize| k1.sign(&maps[i].0).expect("signs");
    let behind = T0 + 3600 + KEY_OVERLAP_SECS - 365 * 86_400;
    assert!(
        trust.accepts(0, behind),
        "setup: the clock alone lets it in"
    );
    let retired = Refusal::RetiredKey { key_gen: 0 };
    // epoch 2 is held, signed by generation 1: generation 0's epoch 3 is refused, with the map and without
    let held1 = memory_by(&maps[1].0, 1);
    let out = accept_over(
        &trust,
        Some(&held1),
        Some(&maps[1].0),
        "eu1",
        &[by0(2)],
        behind,
    );
    assert_eq!(
        (taken(&out), refused(&out)),
        (None, vec![(3, retired.clone())])
    );
    let out = accept(&trust, Some(&held1), "eu1", &[by0(2)], behind);
    assert_eq!(
        (taken(&out), refused(&out)),
        (None, vec![(3, retired.clone())])
    );
    // held signed by generation 0: it goes on, and a newer one is taken whatever came before
    let held0 = memory_by(&maps[1].0, 0);
    let out = accept(&trust, Some(&held0), "eu1", &[by0(2)], behind);
    assert_eq!(taken(&out), Some((3, 0)));
    let out = accept(&trust, Some(&held0), "eu1", &[by1(2)], behind);
    assert_eq!(taken(&out), Some((3, 1)));
    // one poll: epoch 3 by generation 1, epoch 4 by generation 0 - epoch 3 is taken, epoch 4 refused
    let out = accept(&trust, Some(&held0), "eu1", &[by1(2), by0(3)], behind);
    assert_eq!(
        (taken(&out), refused(&out)),
        (Some((3, 1)), vec![(4, retired)])
    );
}

/// The first gate of the form: a field more, on any level, and a field less. The text is signed by the right key, so nothing but the
/// reading refuses it.
#[test]
fn a_field_nobody_knows_is_refused() {
    let key = map_key(0);
    let trust = anchored(&key);
    let mut map = golden();
    map.epoch = 1;
    let body = text_of(&map);
    let judge = |body: &str| verify_row(&trust, &signed_text(&key, 1, body), T0);
    assert_eq!(judge(&body), Ok(map));
    let more = [
        ("the text", r#"{"form":2,"#, r#"{"form":2,"note":"x","#),
        ("the map", r#""map":{"#, r#""map":{"note":"x","#),
        ("a datacenter", r#""dcs":[{"#, r#""dcs":[{"note":"x","#),
        ("a server", r#""servers":[{"#, r#""servers":[{"note":"x","#),
        ("a disk", r#""disks":[{"#, r#""disks":[{"note":"x","#),
        ("a class", r#""classes":[{"#, r#""classes":[{"note":"x","#),
        ("a rule", r#""rule":{"#, r#""rule":{"note":"x","#),
        ("a group key", r#""groups":[{"#, r#""groups":[{"note":"x","#),
        (
            "the numbers of a group",
            r#""key_numbers":[{"#,
            r#""key_numbers":[{"note":"x","#,
        ),
        (
            "the numbers of a kind of key",
            r#""identity":{"#,
            r#""identity":{"note":"x","#,
        ),
        (
            "a payments key",
            r#""payments":[{"#,
            r#""payments":[{"note":"x","#,
        ),
        ("the site", r#""site":{"#, r#""site":{"note":"x","#),
        ("a time server", r#""these":[{"#, r#""these":[{"note":"x","#),
    ];
    let less = [
        ("the seeds", r#","seeds":[1,2]"#, ""),
        ("the end of a key", r#","until":null"#, ""),
        (
            "where somebody pays",
            r#""pay_at":{"site":{"host":"pay.azlin.example"}},"#,
            "",
        ),
        ("the eligible servers", r#""meta_eligible":[1,2],"#, ""),
        ("the state of a server", r#""state":"member","#, ""),
        ("one of the four numbers", r#","signs_from":4"#, ""),
    ];
    for (what, from, to) in more.into_iter().chain(less) {
        assert!(body.contains(from), "setup: {what}");
        let changed = body.replacen(from, to, 1);
        assert!(
            matches!(judge(&changed), Err(Refusal::BadBody { .. })),
            "{what}"
        );
    }
    // the same map written in another way is no second text for it
    let spaced = body.replacen(r#"{"form":2,"#, r#"{ "form":2,"#, 1);
    assert_ne!(spaced, body, "setup");
    assert!(matches!(judge(&spaced), Err(Refusal::BadBody { .. })));
}

/// A map of a later release, with fields this program does not know, is no broken map: the program says that it needs an update. It
/// says so only when the operator signed it, or anybody could stop a server by writing a high number into the database.
#[test]
fn a_map_of_a_later_form_asks_for_an_update_only_when_it_is_signed() {
    let key = map_key(0);
    let trust = anchored(&key);
    let later = r#"{"form":3,"map":{"overrides":[]},"more":true}"#;
    let later_form = Refusal::NewerRelease {
        raised: LaterRelease::Form(3),
    };
    assert_eq!(
        verify_row(&trust, &signed_text(&key, 4, later), T0),
        Err(later_form.clone())
    );
    let thief = map_key_of(&root(), 0, 9);
    let forged = signed_text(&thief, 4, later);
    assert_eq!(
        verify_row(&trust, &forged, T0),
        Err(Refusal::BadSignature { key_gen: 0 })
    );
    // the node keeps what it has and goes on
    let maps = chain(&key, 2);
    let rows = [maps[1].1.clone(), signed_text(&key, 4, later)];
    let out = accept(&trust, Some(&memory(&maps[0].0)), "eu1", &rows, T0);
    assert_eq!(
        (taken(&out), refused(&out)),
        (Some((2, 0)), vec![(4, later_form)])
    );
    // the form before this one is not read either, also when everything else in it is right
    let same = maps[1].1.body.clone();
    let older = same.replacen(r#"{"form":2,"#, r#"{"form":1,"#, 1);
    assert_ne!(older, same, "setup");
    let judge = |body: &str| verify_row(&trust, &signed_text(&key, 2, body), T0);
    assert_eq!(judge(&same).as_ref(), Ok(&maps[1].0));
    assert!(matches!(judge(&older), Err(Refusal::BadBody { .. })));
}

/// A map with a placement function that this program does not have, or of a cluster whose servers write formats that it cannot read:
/// the program would look for every piece in the wrong place, or read half of what was written. It says that it needs an update, also
/// when the later release has other rules for the rest of the map (here a name that is too long for this one). Unsigned it says nothing
/// of the kind.
#[test]
fn a_map_of_a_later_version_asks_for_an_update_only_when_it_is_signed() {
    let key = map_key(0);
    let trust = anchored(&key);
    let map = chain(&key, 1).remove(0).0;
    let mut places = map.clone();
    places.placement_version = 2;
    let mut writes = map;
    writes.cluster_version = 2;
    writes.operator = "x".repeat(MAX_TEXT + 1);
    for (map, raised) in [
        (places, LaterRelease::PlacementVersion(2)),
        (writes, LaterRelease::ClusterVersion(2)),
    ] {
        assert_eq!(map.validate(), Err(MapError::Newer(raised)));
        assert!(key.sign(&map).is_err(), "azctl does not sign it either");
        let text = text_of(&map);
        assert_eq!(
            verify_row(&trust, &signed_text(&key, 1, &text), T0),
            Err(Refusal::NewerRelease { raised })
        );
        let thief = map_key_of(&root(), 0, 9);
        assert_eq!(
            verify_row(&trust, &signed_text(&thief, 1, &text), T0),
            Err(Refusal::BadSignature { key_gen: 0 })
        );
    }
}

/// Servers 1 to 3 with one disk each; server 2 taken out in epoch 2.
fn with_a_removed_server(key: &MapKey) -> (ClusterMap, ClusterMap, MapRow) {
    let mut first = grid(1, 3, 1, Rule::ONE_SERVER, even);
    first.cluster = "eu1".into();
    let mut second = first.successor(T0);
    second.servers[1].state = ServerState::Removed;
    second.disks[1].state = DiskState::Out;
    let row = key.sign(&second).expect("signs");
    (first, second, row)
}

/// S0573: a server that was removed is one of the cluster again, or its key is, under a new number or after its row was taken out. Each
/// of the maps is signed by the operator's own key. The node refuses each one when it holds the map below, when it missed the epochs
/// between, and when it has nothing but the memory of the map.
#[test]
fn a_removed_server_stays_removed() {
    let key = map_key(0);
    let trust = anchored(&key);
    let (_, second, row) = with_a_removed_server(&key);
    let memory = MapMemory::of(&row, &second);
    assert_eq!(
        memory.removed,
        [Gone {
            server: 2,
            link: link(2)
        }]
    );
    let back = |m: &mut ClusterMap| m.servers[1].state = ServerState::Member;
    let dropped = |m: &mut ClusterMap| {
        m.servers.remove(1);
        m.disks.remove(1);
    };
    let new_keys = |m: &mut ClusterMap| m.servers[1].link = link(9);
    // its key under a new number, its own row gone: it can be signed, but the row is missed
    let moved = |m: &mut ClusterMap| {
        m.servers[1].id = 4;
        m.servers[1].state = ServerState::Member;
        m.disks[1].server = 4;
    };
    let cases: [(&dyn Fn(&mut ClusterMap), Refusal); 4] = [
        (&back, Refusal::ServerBack { server: 2 }),
        (&dropped, Refusal::DroppedServer { server: 2 }),
        (&new_keys, Refusal::OtherKeys { server: 2 }),
        (&moved, Refusal::DroppedServer { server: 2 }),
    ];
    for (change, want) in cases {
        for gap in [0, 3] {
            let mut next = second.successor(T0);
            next.epoch += gap;
            change(&mut next);
            let rows = [key.sign(&next).expect("signs")];
            for held_map in [Some(&second), None] {
                let out = accept_over(&trust, Some(&memory), held_map, "eu1", &rows, T0);
                assert_eq!(taken(&out), None, "{want}");
                assert_eq!(refused(&out), [(next.epoch, want.clone())]);
                assert!(out.refused[0].refusal.alerts());
            }
        }
    }
    // its key under a new number beside its own row is no map at all
    let mut twice = second.successor(T0);
    twice.servers.push(crate::map::Server {
        id: 4,
        state: ServerState::Member,
        ..second.servers[1].clone()
    });
    assert!(key.sign(&twice).is_err());
    // what is allowed: the machine joins with a new key under a new number
    let mut joined = second.successor(T0);
    joined.servers.push(crate::fixture::server(4, 1));
    let rows = [key.sign(&joined).expect("signs")];
    let out = accept_over(&trust, Some(&memory), Some(&second), "eu1", &rows, T0);
    assert_eq!((taken(&out), refused(&out)), (Some((3, 0)), vec![]));
}

/// A server keeps the key it joined with: a map that gives its number to another key would let that machine take over what the others
/// hold for it.
#[test]
fn a_server_never_gets_other_keys_under_its_number() {
    let key = map_key(0);
    let trust = anchored(&key);
    let (first, row) = chain(&key, 1).remove(0);
    let memory = MapMemory::of(&row, &first);
    let link_key = |m: &mut ClusterMap| m.servers[0].link = link(9);
    let sign_key = |m: &mut ClusterMap| m.servers[0].sign_pubkey = "another".into();
    let box_key = |m: &mut ClusterMap| m.servers[0].seal = crate::fixture::server(9, 1).seal;
    let changes: [&dyn Fn(&mut ClusterMap); 3] = [&link_key, &sign_key, &box_key];
    for change in changes {
        let mut next = first.successor(T0);
        change(&mut next);
        let rows = [key.sign(&next).expect("signs")];
        let out = accept_over(&trust, Some(&memory), Some(&first), "eu1", &rows, T0);
        assert_eq!(taken(&out), None);
        assert_eq!(refused(&out), [(2, Refusal::OtherKeys { server: 1 })]);
    }
}

/// What was written in a new format cannot be read by the release before: the number never goes back, also when only the memory is left.
/// The held map is one of a later release here: the server was set back to this one afterwards.
#[test]
fn the_cluster_version_never_goes_back() {
    let key = map_key(0);
    let trust = anchored(&key);
    let mut first = chain(&key, 1).remove(0).0;
    first.cluster_version = 2;
    let row = signed_text(&key, 1, &text_of(&first));
    let memory = MapMemory::of(&row, &first);
    let mut next = first.successor(T0);
    next.cluster_version = 1;
    let rows = [key.sign(&next).expect("signs")];
    for held_map in [Some(&first), None] {
        let out = accept_over(&trust, Some(&memory), held_map, "eu1", &rows, T0);
        assert_eq!(taken(&out), None);
        assert_eq!(
            refused(&out),
            [(2, Refusal::OlderFormats { held: 2, seen: 1 })]
        );
    }
}

/// Key 5 of a metadata group was replaced after a theft, and the map says so. A later map in which one of the numbers is lower, or the
/// group's entry is gone, would let a new voter take key 5 again. The node refuses it when it holds the map below, when it missed the
/// maps between, and when it has nothing but the memory of the map. The operator's own key signed each of them.
#[test]
fn the_numbers_of_the_groups_keys_never_fall() {
    let key = map_key(0);
    let trust = anchored(&key);
    let numbers = |given_out, signs_from| KeyNumbers {
        given_out,
        signs_from,
    };
    let group = |group, identity, credential| GroupNumbers {
        group,
        identity,
        credential,
    };
    let held = group(0, numbers(6, 6), numbers(9, 8));
    let second = group(1, numbers(3, 3), numbers(3, 3));
    let mut first = chain(&key, 1).remove(0).0;
    first.key_numbers = vec![held, second];
    let row = key.sign(&first).expect("signs");
    let memory = MapMemory::of(&row, &first);
    let judge = |list: Vec<GroupNumbers>, gap: u64, held_map: Option<&ClusterMap>| {
        let mut next = first.successor(T0);
        next.epoch += gap;
        next.key_numbers = list;
        let rows = [key.sign(&next).expect("signs")];
        let out = accept_over(&trust, Some(&memory), held_map, "eu1", &rows, T0);
        (taken(&out).map(|(epoch, _)| epoch), refused(&out))
    };
    for seen in [
        group(0, numbers(5, 6), numbers(9, 8)),
        group(0, numbers(6, 5), numbers(9, 8)),
        group(0, numbers(6, 6), numbers(8, 8)),
        group(0, numbers(6, 6), numbers(9, 7)),
    ] {
        for (gap, held_map) in [(0, Some(&first)), (3, Some(&first)), (0, None), (3, None)] {
            let refusal = Refusal::LowerKeyNumbers { held, seen };
            assert!(refusal.alerts());
            assert_eq!(
                judge(vec![seen, second], gap, held_map),
                (None, vec![(2 + gap, refusal)])
            );
            assert_eq!(
                judge(vec![held], gap, held_map),
                (
                    None,
                    vec![(2 + gap, Refusal::DroppedKeyNumbers { group: 1 })]
                )
            );
        }
    }
    // what is allowed: the same numbers in another order, higher ones, one more group
    let higher = group(0, numbers(7, 6), numbers(10, 11));
    let third = GroupNumbers::none_yet(2);
    for list in [vec![second, held], vec![higher, second, third]] {
        assert_eq!(judge(list, 0, Some(&first)), (Some(2), vec![]));
    }
}

/// Zeros in place of numbers that are missing would mean "no key was ever replaced". So a map says them for each group, and the operator's
/// program does not sign one that leaves them out. A node refuses such a text too, whoever signed it.
#[test]
fn a_map_without_the_numbers_of_its_group_is_refused() {
    let key = map_key(0);
    let trust = anchored(&key);
    let mut good = golden();
    good.epoch = 1;
    let of = |group: u16| GroupNumbers {
        group,
        ..good.key_numbers[0]
    };
    let with = |change: &dyn Fn(&mut GroupNumbers)| {
        let mut n = of(0);
        change(&mut n);
        vec![n]
    };
    let judge = |map: &ClusterMap| {
        let by_node = match verify_row(&trust, &signed_text(&key, 1, &text_of(map)), T0) {
            Ok(_) => true,
            Err(Refusal::BadBody { .. }) => false,
            Err(other) => panic!("not refused for its text: {other}"),
        };
        (key.sign(map).is_ok(), by_node)
    };
    assert_eq!(judge(&good), (true, true));
    for (what, numbers) in [
        ("none at all", vec![]),
        ("those of another group", vec![of(1)]),
        ("twice", vec![of(0), of(0)]),
        (
            "identity keys sign from a number that comes after the next",
            with(&|n: &mut GroupNumbers| n.identity.signs_from = n.identity.given_out + 2),
        ),
        (
            "credential keys sign from a number that comes after the next",
            with(&|n: &mut GroupNumbers| n.credential.signs_from = n.credential.given_out + 2),
        ),
    ] {
        let mut map = good.clone();
        map.key_numbers = numbers;
        assert_eq!(judge(&map), (false, false), "{what}");
    }
    // a key of group 1, and only group 0 has numbers
    let mut map = good.clone();
    map.groups[0].group = 1;
    assert_eq!(judge(&map), (false, false));
    map.key_numbers.push(of(1));
    assert_eq!(judge(&map), (true, true));
    // the map names an identity key before the group gives it a number
    let mut map = good.clone();
    map.key_numbers = vec![GroupNumbers::none_yet(0)];
    assert_eq!(judge(&map), (true, true));
    // the whole field is gone
    let body = text_of(&good);
    let (before, rest) = body.split_once(r#""key_numbers":["#).expect("the field");
    let (_, after) = rest.split_once("],").expect("its end");
    let cut = signed_text(&key, 1, &format!("{before}{after}"));
    assert!(matches!(
        verify_row(&trust, &cut, T0),
        Err(Refusal::BadBody { .. })
    ));
}

/// A map with every field in use, written out by hand: this program and every later one read this text, and write it again.
fn golden() -> ClusterMap {
    let key = |n: u8| PublicKeys::from_bytes(&[n; crate::keys::PUBLIC_BYTES]).expect("a key");
    let mut m = grid(2, 1, 1, Rule::ONE_SERVER, even);
    m.cluster = CLUSTER.into();
    m.operator = "Azlin".into();
    m.root = root().id();
    m.epoch = 7;
    m.created_at = T0;
    m.classes = Classes::standard_by(Rule::MANY_DCS)
        .with(StorageClass {
            name: "wide".into(),
            k: 10,
            m: 4,
            rule: Rule {
                max_per_dc: 4,
                max_per_server: 2,
                whole_dc: true,
                whole_server: false,
            },
        })
        .expect("a class");
    m.meta_eligible = vec![1, 2];
    m.voters = VoterCount::One;
    m.receipts_needed = 2;
    m.groups = vec![GroupKey {
        group: 0,
        key: key(7),
        from: T0,
        until: None,
    }];
    m.key_numbers = vec![GroupNumbers {
        group: 0,
        identity: KeyNumbers {
            given_out: 2,
            signs_from: 2,
        },
        credential: KeyNumbers {
            given_out: 5,
            signs_from: 4,
        },
    }];
    m.payments = vec![PaymentsKey {
        key: key(8),
        from: T0,
        until: Some(T0 + 86_400),
    }];
    m.sign_up = SignUp::Free(FreeAccount {
        kind: AccountKind::Personal,
        bytes: 5_000_000_000,
        seats: 1,
    });
    m.pay_at = pay_at();
    m.time_servers = TimeServers::These(time_servers());
    m.seeds = vec![1, 2];
    m
}

/// [`golden`] as it stands in `golden/map-2.json`: with names that a test cannot compute.
fn golden_in_file() -> ClusterMap {
    let mut map = golden();
    map.root = RootId::from_bytes([0xab; 48]);
    map.prev = MapHash::from_bytes([0xcd; 48]);
    for (server, byte) in map.servers.iter_mut().zip([0x01, 0x02]) {
        server.link = LinkId::from_bytes([byte; 48]);
        server.seal = BoxId::from_bytes([byte + 0x10; 48]);
        server.sign_pubkey = format!("signer {byte}");
    }
    map.servers[1]
        .udp
        .push("[2001:db8::2]:12611".parse().expect("an address"));
    map
}

/// The golden map of form 2: the text and its hash were made by a program in another language, so this holds the form and not only the
/// code to itself.
#[test]
fn the_golden_map_reads_and_is_written_the_same() {
    let text = include_str!("../golden/map-2.json").trim_end();
    let map = golden_in_file();
    assert_eq!(read(text), Ok(map.clone()));
    assert_eq!(text_of(&map), text);
    assert_eq!(
        map_hash(&map).to_string(),
        include_str!("../golden/map-2.sha384").trim_end()
    );
}

/// The list of the seeds of that map, `golden/seeds-2.json`, made by the same other program from the map and its hash.
#[test]
fn the_golden_list_of_seeds_reads_and_is_written_the_same() {
    let text = include_str!("../golden/seeds-2.json").trim_end();
    let map = golden_in_file();
    let list = SeedList::of(&map, map_hash(&map));
    assert_eq!(list.text(), text);
    assert_eq!(crate::seeds::read(text), Ok(list));
}

#[test]
fn the_chain_names_the_whole_text() {
    let m = grid(1, 2, 3, Rule::ONE_SERVER, even);
    let next = m.successor(T0);
    assert_eq!(next.epoch, 2);
    assert_eq!(next.prev, map_hash(&m));
    assert_eq!(m.prev, MapHash::NONE);
    let mut changed = m.clone();
    changed.disks[0].weight_milli = 999;
    assert_ne!(map_hash(&m), map_hash(&changed));
}

#[test]
fn a_huge_body_is_refused_before_it_is_parsed() {
    let key = map_key(0);
    let (_, row) = chain(&key, 1).remove(0);
    let row = with_body(&row, format!("{{\"x\":\"{}\"}}", "a".repeat(MAX_BODY)));
    assert!(matches!(
        verify_row(&anchored(&key), &row, T0),
        Err(Refusal::BadBody { .. })
    ));
}

/// The signature of a price list is no signature of a map, also when the price list is the text of a map.
#[test]
fn the_signature_of_another_document_is_none_of_a_map() {
    let key = map_key(0);
    let trust = anchored(&key);
    let (_, row) = chain(&key, 1).remove(0);
    let bytes = row.body.as_bytes();
    let sig = key.sign_prices(bytes).expect("signs");
    let judge = |purpose, sig: &str| check_signature(&trust, purpose, 0, bytes, sig, T0);
    assert_eq!(judge(Purpose::Prices, &sig), Ok(()));
    let (over_map, over_seeds) = row.signatures().expect("two signatures");
    assert_eq!(judge(Purpose::Map, over_map), Ok(()));
    let crossed = Err(Refusal::BadSignature { key_gen: 0 });
    assert_eq!(judge(Purpose::Map, &sig), crossed);
    assert_eq!(judge(Purpose::Prices, over_map), crossed);
    assert_eq!(judge(Purpose::Seeds, over_seeds), crossed);
}

/// Readers of other crates check a price list without this one: the apps do. The name it is signed for is therefore a part of the form.
#[test]
fn a_document_is_signed_for_the_name_that_the_apps_check() {
    use azul_crypto::{registry::SUITE_STRONG_1024, sig, Policy};
    use base64::{engine::general_purpose::STANDARD, Engine as _};

    let key = map_key(0);
    let policy = Policy::strongest();
    let signature = key.sign_prices(b"a price list").expect("signs");
    let signature = STANDARD.decode(signature).expect("base64");
    let set = sig::SigSet::from_bytes(&signature, &policy.limits).expect("a set of signatures");
    let public = STANDARD
        .decode(key.public().to_string())
        .expect("base64 of the public halves");
    let keys = sig::VerifyKeys::from_bytes(SUITE_STRONG_1024, &public).expect("a public key");
    let good =
        |domain: &str| sig::verify(&policy, &keys, domain, b"a price list", &set).is_verified();
    assert!(good("azlin-operator-document-v1"));
    assert!(!good("azlin-map-v1") && !good("azlin-operator-card-v1"));
}

/// A server that takes a map can hand out its list of seeds: a row whose list is not signed, or signed as something else, is refused
/// here and not by the first stranger who asks.
#[test]
fn a_map_without_the_signature_of_its_seeds_is_refused() {
    let key = map_key(0);
    let trust = anchored(&key);
    let maps = chain(&key, 2);
    let row = &maps[1].1;
    let (over_map, _) = row.signatures().expect("two signatures");
    let (_, of_the_first) = maps[0].1.signatures().expect("two signatures");
    let judge = |sig: String| {
        let row = MapRow { sig, ..row.clone() };
        verify_row(&trust, &row, T0)
    };
    assert_eq!(judge(over_map.to_string()), Err(Refusal::Unsigned));
    let wrong = Err(Refusal::BadSignature { key_gen: 0 });
    assert_eq!(judge(format!("{over_map}.{over_map}")), wrong);
    assert_eq!(judge(format!("{over_map}.{of_the_first}")), wrong);
}

/// Every map key that a second root vouches for is a stranger, whatever number it has.
#[test]
fn another_operators_map_is_not_taken() {
    let theirs = root_of(2);
    let key = map_key_of(&theirs, 0, 1);
    let mut map = chain(&map_key(0), 1).remove(0).0;
    map.root = theirs.id();
    let row = key.sign(&map).expect("signs");
    let trust = key_trust(Some(&issuer()), &[], &[vouched_by(&theirs, &key, T0)]);
    let out = accept(&trust, None, "eu1", &[row], T0);
    assert_eq!(refused(&out), [(1, Refusal::NoTrustedKey)]);
}

/// TESTREVIEW27 (sign_tests.rs:262): a disk cannot leave the map and come back "new". A signed
/// successor that drops a disk holding shards is refused with an alert (DroppedDisk), so the epoch
/// after it, which lists the same disk again in burn-in (which writes the whole disk), is never
/// reached either - whether the node sees both epochs in one poll or holds the map below and sees
/// only the re-add. Before, the drop counted as nothing and the re-added disk as new.
#[test]
fn a_disk_dropped_and_readded_to_burn_in_is_refused() {
    let key = map_key(0);
    let trust = anchored(&key);
    let (first, first_row) = chain(&key, 1).remove(0);
    let held = memory(&first);
    let disk = first.disks[3].clone();
    assert_eq!(disk.state, DiskState::In, "the disk holds shards");
    let mut dropped = first.successor(T0);
    dropped.disks.retain(|k| k.id != disk.id);
    let dropped_row = key.sign(&dropped).expect("signs");
    let mut back = dropped.successor(T0);
    let mut again = disk.clone();
    again.state = DiskState::BurnIn;
    back.disks.push(again);
    let back_row = key.sign(&back).expect("signs");
    let want = Refusal::DroppedDisk {
        disk: disk.id,
        was: DiskState::In,
    };
    // the whole chain in one poll: refused at the drop, nothing above it taken
    let rows = [first_row.clone(), dropped_row.clone(), back_row.clone()];
    let out = accept(&trust, Some(&held), "eu1", &rows, T0);
    assert!(
        out.take.is_none(),
        "taken: {:?}",
        out.take.map(|(r, _)| r.epoch)
    );
    assert_eq!(out.refused.len(), 1, "{:?}", out.refused);
    assert_eq!((out.refused[0].epoch, &out.refused[0].refusal), (2, &want));
    assert!(out.refused[0].refusal.alerts(), "the operator is paged");
    // the held epoch's row gone from Turso: the node checks the drop against the map it holds
    let out = accept_over(
        &trust,
        Some(&held),
        Some(&first),
        "eu1",
        &[dropped_row.clone(), back_row.clone()],
        T0,
    );
    assert!(out.take.is_none());
    assert_eq!(out.refused[0].refusal, want);
    // only the re-add listed (the drop's row deleted): In -> burn-in across the gap is refused
    let out = accept_over(
        &trust,
        Some(&held),
        Some(&first),
        "eu1",
        std::slice::from_ref(&back_row),
        T0,
    );
    assert!(out.take.is_none(), "the re-add was taken across the gap");
    assert_eq!(
        out.refused[0].refusal,
        Refusal::BadTransition {
            disk: disk.id,
            from: DiskState::In,
            to: DiskState::BurnIn,
        }
    );
    // an Out disk dropped is refused too: its id is never reused
    let mut gone = first.successor(T0);
    gone.disks[3].state = DiskState::Out;
    let gone_row = key.sign(&gone).expect("signs");
    let mut pruned = gone.successor(T0);
    pruned.disks.retain(|k| k.id != disk.id);
    let pruned_row = key.sign(&pruned).expect("signs");
    let out = accept(
        &trust,
        Some(&held),
        "eu1",
        &[first_row, gone_row, pruned_row],
        T0,
    );
    assert_eq!(
        out.take.map(|(r, _)| r.epoch),
        Some(2),
        "out is a move the table allows"
    );
    assert_eq!(
        out.refused[0].refusal,
        Refusal::DroppedDisk {
            disk: disk.id,
            was: DiskState::Out,
        }
    );
}

/// TESTREVIEW27 (sign_tests.rs:262): a node holding epoch 1 while Turso lists only epoch 3 (it
/// was more than a poll behind, or epoch 2's row was deleted) checks epoch 3 against the map it
/// holds. A move no chain of allowed moves reaches (a disk with data back to burn-in or new, a
/// disk back from Out) is refused, and nothing is taken; a move two allowed steps make (burn-in ->
/// in -> draining) is taken. Before, a gap skipped the check.
#[test]
fn a_successor_after_an_epoch_gap_is_checked_against_the_held_map() {
    let key = map_key(0);
    let trust = anchored(&key);
    let (mut first, _) = chain(&key, 1).remove(0);
    first.disks[5].state = DiskState::BurnIn;
    first.disks[6].state = DiskState::Out;
    let held = memory(&first);
    let third = |change: &dyn Fn(&mut ClusterMap)| {
        let mut second = first.successor(T0);
        change(&mut second);
        key.sign(&second.successor(T0)).expect("signs")
    };
    let gap = |row: &MapRow| {
        accept_over(
            &trust,
            Some(&held),
            Some(&first),
            "eu1",
            std::slice::from_ref(row),
            T0,
        )
    };
    let id = |i: usize| first.disks[i].id;
    // allowed over two steps: burn-in -> in -> draining
    let fine = third(&|m: &mut ClusterMap| m.disks[5].state = DiskState::Draining);
    let out = gap(&fine);
    assert!(out.refused.is_empty(), "{:?}", out.refused);
    assert_eq!(out.take.map(|(r, _)| r.epoch), Some(3));
    for (i, to) in [
        (3, DiskState::BurnIn),
        (3, DiskState::New),
        (6, DiskState::In),
        (6, DiskState::BurnIn),
    ] {
        let from = first.disks[i].state;
        let out = gap(&third(&|m: &mut ClusterMap| m.disks[i].state = to));
        assert!(
            out.take.is_none(),
            "disk {} {from:?} -> {to:?} taken over the gap",
            id(i)
        );
        assert_eq!(out.refused.len(), 1, "{:?}", out.refused);
        assert_eq!(
            (out.refused[0].epoch, &out.refused[0].refusal),
            (
                3,
                &Refusal::BadTransition {
                    disk: id(i),
                    from,
                    to,
                }
            )
        );
        assert!(out.refused[0].refusal.alerts());
    }
    // a disk gone over the gap
    let out = gap(&third(&|m: &mut ClusterMap| {
        m.disks.retain(|k| k.id != id(3))
    }));
    assert!(out.take.is_none());
    assert_eq!(
        out.refused[0].refusal,
        Refusal::DroppedDisk {
            disk: id(3),
            was: DiskState::In,
        }
    );
}

/// Every pair of states: a move across any number of epochs is allowed exactly when a chain of
/// single moves the table allows makes it (TESTREVIEW27, the gap check's table).
#[test]
fn a_state_is_reachable_only_through_moves_the_table_allows() {
    use DiskState::*;
    let reach = [
        (New, vec![New, BurnIn, In, Draining, Out]),
        (BurnIn, vec![New, BurnIn, In, Draining, Out]),
        (In, vec![In, Draining, Out]),
        (Draining, vec![In, Draining, Out]),
        (Out, vec![Out]),
    ];
    for (from, to) in &reach {
        for next in [New, BurnIn, In, Draining, Out] {
            assert_eq!(
                from.may_reach(next),
                to.contains(&next),
                "{from:?} -> {next:?}"
            );
            if from.may_become(next) {
                assert!(
                    from.may_reach(next),
                    "one step is a chain: {from:?} -> {next:?}"
                );
            }
        }
    }
}

/// TESTREVIEW27 (place_tests:298): a signed successor that sends a disk with data back to burn-in
/// is refused with an alert, whether the epoch below comes in the same poll or only as the map
/// the node holds; the same successor with the disk draining is taken (the check is the table's).
#[test]
fn a_successor_map_that_burns_in_a_disk_with_data_is_refused() {
    let key = map_key(0);
    let trust = anchored(&key);
    let maps = chain(&key, 1);
    let (first, first_row) = maps[0].clone();
    assert_eq!(first.disks[3].state, DiskState::In, "the disk holds shards");
    let held = memory(&first);
    let successor = |state: DiskState| {
        let mut next = first.successor(T0);
        next.disks[3].state = state;
        let row = key.sign(&next).expect("signs");
        (next, row)
    };
    // the drain is a move the table allows: taken (the refusal below is not a blanket one)
    let (_, draining) = successor(DiskState::Draining);
    let out = accept(
        &trust,
        Some(&held),
        "eu1",
        &[first_row.clone(), draining.clone()],
        T0,
    );
    assert!(out.refused.is_empty(), "{:?}", out.refused);
    assert_eq!(out.take.map(|(r, _)| r.epoch), Some(2));
    for bad in [DiskState::BurnIn, DiskState::New] {
        let (_, row) = successor(bad);
        let disk = first.disks[3].id;
        let want = Refusal::BadTransition {
            disk,
            from: DiskState::In,
            to: bad,
        };
        // the held epoch's row is in the poll
        let out = accept(
            &trust,
            Some(&held),
            "eu1",
            &[first_row.clone(), row.clone()],
            T0,
        );
        assert!(out.take.is_none(), "{bad:?} taken");
        assert_eq!(out.refused.len(), 1, "{:?}", out.refused);
        assert_eq!((out.refused[0].epoch, &out.refused[0].refusal), (2, &want));
        assert!(out.refused[0].refusal.alerts(), "the operator is paged");
        // Turso no longer lists the held epoch: the node checks against the map it holds
        let alone = std::slice::from_ref(&row);
        let out = accept_over(&trust, Some(&held), Some(&first), "eu1", alone, T0);
        assert!(out.take.is_none());
        assert_eq!(out.refused[0].refusal, want);
        // a held map that is not the one the memory names is not believed
        let mut other = first.clone();
        other.disks[3].state = DiskState::Out;
        let out = accept_over(&trust, Some(&held), Some(&other), "eu1", alone, T0);
        assert_eq!(out.take.map(|(r, _)| r.epoch), Some(2));
    }
    // a disk never comes back from Out, even two epochs on
    let mut out_map = first.successor(T0);
    out_map.disks[3].state = DiskState::Out;
    let out_row = key.sign(&out_map).expect("signs");
    let mut back = out_map.successor(T0);
    back.disks[3].state = DiskState::In;
    let back_row = key.sign(&back).expect("signs");
    let out = accept(
        &trust,
        Some(&held),
        "eu1",
        &[first_row, out_row, back_row],
        T0,
    );
    assert_eq!(
        out.take.map(|(r, _)| r.epoch),
        Some(2),
        "epoch 2 (out) is fine"
    );
    assert!(matches!(
        out.refused[0].refusal,
        Refusal::BadTransition {
            from: DiskState::Out,
            to: DiskState::In,
            ..
        }
    ));
}

/// Key 0 was stolen, and the word for key 1 ends it at once. The map that a node took from key 0 before stays the map of the cluster,
/// and a new one by key 0 is refused, on a node whose clock is a year behind as well.
#[test]
fn a_map_that_was_taken_stays_good_when_its_key_is_ended() {
    let (stolen, next) = (map_key(0), map_key(1));
    let maps = chain(&stolen, 2);
    let word = root()
        .vouch(&next, Uses::ALL, 1, T0 + 3600)
        .expect("a vouch");
    let trust = key_trust(Some(&issuer()), &[], &[vouched(&stolen, T0), word]);
    let ended = Refusal::RetiredKey { key_gen: 0 };
    for now in [T0, T0 + 3600] {
        assert_eq!(verify_row(&trust, &maps[0].1, now), Err(ended.clone()));
        let held = memory(&maps[0].0);
        let out = accept(&trust, Some(&held), "eu1", &[maps[1].1.clone()], now);
        assert_eq!(refused(&out), [(2, ended.clone())]);
    }
    assert_eq!(verify_taken(&trust, &maps[0].1), Ok(maps[0].0.clone()));
    // the end of the key is the only thing that does not count
    let thief = map_key_of(&root(), 0, 9);
    let forged = thief.sign(&maps[0].0).expect("signs");
    assert_eq!(
        verify_taken(&trust, &forged),
        Err(Refusal::BadSignature { key_gen: 0 })
    );
}
