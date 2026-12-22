//! The map's trust: only maps the operator's map key signed count, a node never goes back to an
//! older epoch or over to a fork, and a rotated key takes over through the chain.

use super::vectors::{even, grid};
use crate::master::{self, GenerationRow, Pin};
use crate::placement::map::DiskState;
use crate::placement::map::{ClusterMap, Rule, ZERO_HASH};
use crate::placement::sign::{
    accept, accept_over, canonical, key_trust, map_hash_hex, verify_row, MapKey, MapMemory, MapRow,
    Refusal, KEY_OVERLAP_SECS, MAX_BODY,
};

const T0: i64 = 1_760_000_000;

fn chain(key: &MapKey, n: u64) -> Vec<(ClusterMap, MapRow)> {
    let mut out = Vec::new();
    let mut m = grid(1, 1, 12, Rule::ONE_SERVER, even);
    m.cluster = "eu1".into();
    m.created_at = T0;
    for _ in 0..n {
        let row = key.sign(&m).expect("signs");
        out.push((m.clone(), row));
        m = m.successor(T0);
    }
    out
}

fn anchored(key: &MapKey) -> crate::master::Trust {
    key_trust(&[key.pin(0)], &[], &[key.root_row(T0)], false)
}

fn memory(m: &ClusterMap) -> MapMemory {
    MapMemory {
        cluster: m.cluster.clone(),
        epoch: m.epoch,
        hash: map_hash_hex(m),
        key_gen: None,
    }
}

#[test]
fn a_map_signed_by_the_anchored_key_is_taken() {
    let key = MapKey::generate(0);
    let maps = chain(&key, 3);
    let rows: Vec<MapRow> = maps.iter().map(|(_, r)| r.clone()).collect();
    let out = accept(&anchored(&key), None, "eu1", &rows, T0);
    assert!(out.refused.is_empty(), "{:?}", out.refused);
    let (row, map) = out.take.expect("the newest");
    assert_eq!((row.epoch, map.epoch), (3, 3));
    assert_eq!(
        map.prev,
        map_hash_hex(&maps[1].0),
        "the chain links epoch 3 to epoch 2"
    );
}

#[test]
fn a_forged_map_is_refused() {
    let key = MapKey::generate(0);
    let trust = anchored(&key);
    let (map, row) = chain(&key, 1).remove(0);
    // signed by someone else's key under the anchored generation's number
    let thief = MapKey::generate(0);
    let forged = thief.sign(&map).expect("signs");
    assert_eq!(
        verify_row(&trust, &forged, T0),
        Err(Refusal::BadSignature { key_gen: 0 })
    );
    // a valid row whose body was changed afterwards (one more disk for a rogue server)
    let mut bigger = map.clone();
    bigger.disks[0].capacity_gb = 99_000;
    let mut tampered = row.clone();
    tampered.body = serde_json::to_string(&bigger).expect("json");
    assert_eq!(
        verify_row(&trust, &tampered, T0),
        Err(Refusal::HashMismatch)
    );
    tampered.hash = map_hash_hex(&bigger);
    assert_eq!(
        verify_row(&trust, &tampered, T0),
        Err(Refusal::BadSignature { key_gen: 0 })
    );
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

#[test]
fn a_node_without_an_anchored_map_key_takes_no_map() {
    let key = MapKey::generate(0);
    let (_, row) = chain(&key, 1).remove(0);
    let release = key_trust(&[], &[], &[key.root_row(T0)], false);
    assert_eq!(verify_row(&release, &row, T0), Err(Refusal::NoTrustedKey));
    // a dev build trusts the first key it sees, once
    let dev = key_trust(&[], &[], &[key.root_row(T0)], true);
    assert!(verify_row(&dev, &row, T0).is_ok());
}

#[test]
fn an_old_epoch_is_refused_after_the_newest_was_deleted_from_turso() {
    let key = MapKey::generate(0);
    let maps = chain(&key, 3);
    let held = memory(&maps[2].0);
    // Turso lost epoch 3; epochs 1 and 2 are still there
    let rows: Vec<MapRow> = maps[..2].iter().map(|(_, r)| r.clone()).collect();
    let out = accept(&anchored(&key), Some(&held), "eu1", &rows, T0);
    assert!(out.take.is_none(), "the node keeps epoch 3");
    assert_eq!(out.refused.len(), 1);
    assert_eq!(out.refused[0].epoch, 2);
    assert_eq!(out.refused[0].refusal, Refusal::Older { held: 3 });
    assert!(out.refused[0].refusal.alerts());
}

#[test]
fn a_fork_is_refused() {
    let key = MapKey::generate(0);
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
    // and an epoch 3 built on the fork does not chain onto what the node holds
    let on_fork = key.sign(&other.successor(T0)).expect("signs");
    let out = accept(&anchored(&key), Some(&held), "eu1", &[on_fork], T0);
    assert!(out.take.is_none());
    assert_eq!(
        out.refused[0].refusal,
        Refusal::BrokenChain { prev_epoch: 2 }
    );
    // two different maps at one epoch in one poll: neither is taken
    let out = accept(&anchored(&key), None, "eu1", &[maps[1].1.clone(), fork], T0);
    assert_eq!(out.take.map(|(r, _)| r.epoch), None);
}

#[test]
fn a_rotated_key_takes_over_through_the_chain() {
    let k0 = MapKey::generate(0);
    let k1 = MapKey::generate(1);
    let rows = vec![k0.root_row(T0), k0.vouch(&k1, T0 + 3600)];
    let trust = key_trust(&[k0.pin(0)], &[], &rows, false);
    assert_eq!(trust.trusted.len(), 2, "{:?}", trust.refused);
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
    assert_eq!(out.take.map(|(r, _)| (r.epoch, r.key_gen)), Some((2, 1)));
    // a key that vouches for itself under another number is not part of the chain
    let rogue = MapKey::generate(2);
    let self_vouched = rogue.vouch(&rogue, T0);
    let trust = key_trust(&[k0.pin(0)], &[], &[k0.root_row(T0), self_vouched], false);
    assert_eq!(trust.trusted.len(), 1);
}

#[test]
fn a_retired_key_signs_no_new_epoch() {
    let k0 = MapKey::generate(0);
    let k1 = MapKey::generate(1);
    let rows = vec![k0.root_row(T0), k0.vouch(&k1, T0 + 3600)];
    let trust = key_trust(&[k0.pin(0)], &[], &rows, false);
    let (_, row) = chain(&k0, 1).remove(0);
    let late = T0 + 3600 + KEY_OVERLAP_SECS.to_i64();
    assert_eq!(
        verify_row(&trust, &row, late),
        Err(Refusal::RetiredKey { key_gen: 0 })
    );
    assert!(verify_row(&trust, &row, late - 1).is_ok());
}

/// X-DELTA-EDGE-10: the generation that signs the chain never goes back. Retiring a generation by the
/// clock alone ([`master::Trust::accepts`]: its successor's activation plus the overlap, read against the
/// node's own clock) lets a retired key's NEXT epoch in for as long as the node's clock is behind that end:
/// the epoch chain refused an older epoch, but the retired generation's epoch above the held one was taken.
/// `held_gen` (the generation that signed the held map) and the order of one poll's rows decide it with no
/// clock: a row above the held epoch signed by an older generation is refused as retired, one that follows
/// a newer generation's row too, and a generation that did not go back (the same, or a newer one) is taken.
/// The clock below is a year behind the end of generation 0.
#[test]
fn x_delta_edge_10_the_generation_that_signs_the_chain_never_goes_back() {
    let k0 = MapKey::generate(0);
    let k1 = MapKey::generate(1);
    let rows = vec![k0.root_row(T0), k0.vouch(&k1, T0 + 3600)];
    let trust = key_trust(&[k0.pin(0)], &[], &rows, false);
    let maps = chain(&k0, 4);
    let by0 = |i: usize| maps[i].1.clone();
    let by1 = |i: usize| k1.sign(&maps[i].0).expect("signs");
    let behind = T0 + 3600 + KEY_OVERLAP_SECS.to_i64() - 365 * 86_400;
    // (a) epoch 2 is held, signed by generation 1: generation 0's epoch 3 is refused whatever the clock
    // says - and without the generation (what the old code knew) the clock alone takes it
    let held = memory(&maps[1].0);
    let old = accept_over(&trust, Some(&held), None, None, "eu1", &[by0(2)], behind);
    assert_eq!(
        old.take.map(|(r, _)| (r.epoch, r.key_gen)),
        Some((3, 0)),
        "setup: the clock alone takes the retired generation's epoch"
    );
    let out = accept_over(&trust, Some(&held), None, Some(1), "eu1", &[by0(2)], behind);
    assert!(out.take.is_none(), "taken: {:?}", out.take);
    assert_eq!(out.refused.len(), 1, "{:?}", out.refused);
    assert_eq!(
        (out.refused[0].epoch, &out.refused[0].refusal),
        (3, &Refusal::RetiredKey { key_gen: 0 })
    );
    // (b) held signed by generation 0: generation 0 goes on, the chain did not go back
    let out = accept_over(&trust, Some(&held), None, Some(0), "eu1", &[by0(2)], behind);
    assert_eq!(out.take.map(|(r, _)| (r.epoch, r.key_gen)), Some((3, 0)));
    // (c) one poll: epoch 3 by generation 1, epoch 4 by generation 0 - epoch 3 is taken, epoch 4 refused
    let out = accept_over(
        &trust,
        Some(&held),
        None,
        Some(0),
        "eu1",
        &[by1(2), by0(3)],
        behind,
    );
    assert_eq!(out.take.map(|(r, _)| (r.epoch, r.key_gen)), Some((3, 1)));
    assert_eq!(
        out.refused
            .iter()
            .map(|r| (r.epoch, r.refusal.clone()))
            .collect::<Vec<_>>(),
        vec![(4, Refusal::RetiredKey { key_gen: 0 })]
    );
    // (d) a newer generation is taken whatever came before
    let out = accept_over(&trust, Some(&held), None, Some(0), "eu1", &[by1(2)], behind);
    assert_eq!(out.take.map(|(r, _)| (r.epoch, r.key_gen)), Some((3, 1)));
}

/// X-DELTA-NODE5-11: the generation guard of X-DELTA-EDGE-10 held only while the node had the held map's
/// ROW: `held_gen` came from it, and a cached map whose body no longer matches its hash (the disk changed
/// under the node) was kept as memory alone - epoch and hash - so the guard was off exactly when the node
/// had just lost evidence. The memory carries the generation now (`MapMemory::key_gen`, additive in its
/// file: `serde(default)`), and `accept_over` reads it when it is given no `held_gen`: the retired
/// generation's next epoch is refused with no map in hand and a clock a year behind its end. Controls: a
/// memory with no generation (written before the field) leaves the clock to decide, as before; the same
/// generation and a newer one are taken; and a memory serialised without the field reads back as one.
#[test]
fn x_delta_node5_11_the_generation_in_the_memory_guards_the_chain_when_the_held_map_is_gone() {
    let k0 = MapKey::generate(0);
    let k1 = MapKey::generate(1);
    let rows = vec![k0.root_row(T0), k0.vouch(&k1, T0 + 3600)];
    let trust = key_trust(&[k0.pin(0)], &[], &rows, false);
    let maps = chain(&k0, 4);
    let by0 = |i: usize| maps[i].1.clone();
    let by1 = |i: usize| k1.sign(&maps[i].0).expect("signs");
    let behind = T0 + 3600 + KEY_OVERLAP_SECS.to_i64() - 365 * 86_400;
    let held = MapMemory {
        key_gen: Some(1),
        ..memory(&maps[1].0)
    };
    // (a) epoch 2 was taken, signed by generation 1, and only the memory of it is left: generation 0's
    // epoch 3 is refused whatever the clock says
    let out = accept_over(&trust, Some(&held), None, None, "eu1", &[by0(2)], behind);
    assert!(out.take.is_none(), "taken: {:?}", out.take);
    assert_eq!(
        out.refused
            .iter()
            .map(|r| (r.epoch, r.refusal.clone()))
            .collect::<Vec<_>>(),
        vec![(3, Refusal::RetiredKey { key_gen: 0 })]
    );
    // `accept` is the memory-only judge: the same
    let out = accept(&trust, Some(&held), "eu1", &[by0(2)], behind);
    assert!(out.take.is_none(), "taken by accept: {:?}", out.take);
    // (b) the memory of a map signed by generation 0: generation 0 goes on; a newer generation is taken
    let held0 = MapMemory {
        key_gen: Some(0),
        ..memory(&maps[1].0)
    };
    let out = accept_over(&trust, Some(&held0), None, None, "eu1", &[by0(2)], behind);
    assert_eq!(out.take.map(|(r, _)| (r.epoch, r.key_gen)), Some((3, 0)));
    let out = accept_over(&trust, Some(&held0), None, None, "eu1", &[by1(2)], behind);
    assert_eq!(out.take.map(|(r, _)| (r.epoch, r.key_gen)), Some((3, 1)));
    // (c) a memory with no generation: nothing to go on, the clock decides (setup of the test above)
    let none = memory(&maps[1].0);
    let out = accept_over(&trust, Some(&none), None, None, "eu1", &[by0(2)], behind);
    assert_eq!(out.take.map(|(r, _)| (r.epoch, r.key_gen)), Some((3, 0)));
    // (d) a `held_gen` that is given wins over the memory's (the held row is the evidence at hand)
    let out = accept_over(&trust, Some(&held), None, Some(0), "eu1", &[by0(2)], behind);
    assert_eq!(out.take.map(|(r, _)| (r.epoch, r.key_gen)), Some((3, 0)));
    // (e) the field is additive: a memory written without it reads back as none, and none is not written
    let old = r#"{"cluster":"eu1","epoch":2,"hash":"ab"}"#;
    let read: MapMemory = serde_json::from_str(old).unwrap();
    assert_eq!(read.key_gen, None);
    assert_eq!(serde_json::to_string(&read).unwrap(), old);
    let with = serde_json::to_string(&held).unwrap();
    assert!(with.contains(r#""key_gen":1"#), "{with}");
    // ... and a reader that does not know the field - a node of the release before - reads the same file
    #[derive(serde::Deserialize)]
    struct Before {
        cluster: String,
        epoch: u64,
        hash: String,
    }
    let before: Before = serde_json::from_str(&with).unwrap();
    assert_eq!((before.cluster.as_str(), before.epoch), ("eu1", 2));
    assert_eq!(before.hash, held.hash);
}

#[test]
fn a_map_key_vouch_never_counts_as_a_token_master_vouch() {
    let k0 = MapKey::generate(0);
    let k1 = MapKey::generate(1);
    let row: GenerationRow = k0.vouch(&k1, T0);
    assert!(
        !row.vouch_verifies(&k0.public_b64()),
        "the token-master domain refuses it"
    );
    let anchors = [Pin {
        gen: 0,
        pubkey: k0.public_b64(),
        activated_at: 0,
    }];
    let as_master = master::evaluate(&anchors, &[], &[k0.root_row(T0), row]);
    assert_eq!(as_master.trusted.len(), 1);
}

#[test]
fn the_bytes_do_not_depend_on_the_json_order_and_the_chain_names_them() {
    let m = grid(1, 2, 3, Rule::ONE_SERVER, even);
    let mut shuffled = m.clone();
    shuffled.disks.reverse();
    shuffled.servers.reverse();
    assert_eq!(canonical(&m), canonical(&shuffled));
    let next = m.successor(T0);
    assert_eq!(next.epoch, 2);
    assert_eq!(next.prev, map_hash_hex(&m));
    assert_eq!(m.prev, ZERO_HASH);
    let mut changed = m.clone();
    changed.disks[0].weight_milli = 999;
    assert_ne!(canonical(&m), canonical(&changed), "every field is signed");
}

#[test]
fn a_huge_body_is_refused_before_it_is_parsed() {
    let key = MapKey::generate(0);
    let (_, mut row) = chain(&key, 1).remove(0);
    row.body = format!("{{\"x\":\"{}\"}}", "a".repeat(MAX_BODY));
    assert!(matches!(
        verify_row(&anchored(&key), &row, T0),
        Err(Refusal::BadBody { .. })
    ));
}

#[test]
fn a_key_entry_round_trips_and_its_anchor_parses() {
    let k = MapKey::generate(3);
    let back = MapKey::from_entry(&k.entry()).expect("parses");
    assert_eq!(back.public_b64(), k.public_b64());
    assert_eq!(back.gen, 3);
    let pin = Pin::parse_anchor(&k.anchor()).expect("an anchor");
    assert_eq!(pin.pubkey, k.public_b64());
    assert!(
        !format!("{k:?}").contains(&k.entry()),
        "Debug never prints the key"
    );
}

/// TESTREVIEW27 (sign_tests.rs:262): a disk cannot leave the map and come back "new". A signed
/// successor that drops a disk holding shards is refused with an alert (DroppedDisk), so the epoch
/// after it, which lists the same disk again in burn-in (which writes the whole disk), is never
/// reached either - whether the node sees both epochs in one poll or holds the map below and sees
/// only the re-add. Before, the drop counted as nothing and the re-added disk as new.
#[test]
fn a_disk_dropped_and_readded_to_burn_in_is_refused() {
    let key = MapKey::generate(0);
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
        None,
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
        None,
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
    let key = MapKey::generate(0);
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
            None,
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
    let key = MapKey::generate(0);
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
        let out = accept_over(&trust, Some(&held), Some(&first), None, "eu1", alone, T0);
        assert!(out.take.is_none());
        assert_eq!(out.refused[0].refusal, want);
        // a held map that is not the one the memory names is not believed
        let mut other = first.clone();
        other.disks[3].state = DiskState::Out;
        let out = accept_over(&trust, Some(&held), Some(&other), None, "eu1", alone, T0);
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
