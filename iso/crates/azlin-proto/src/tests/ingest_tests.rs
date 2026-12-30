//! The metadata group's checks of a placed write: chunk ids come from the session's nonce, and a
//! chunk counts as saved only with five valid receipts on candidate disks, spread as the rule
//! allows.

use ed25519_dalek::SigningKey;

use crate::ingest::{self, AckCheck, AckRefusal, ServerKeys, ACK_RECEIPTS, MAX_RECEIPTS_PER_CHUNK};
use crate::placement::fixture;
use crate::placement::liveness::OutSet;
use crate::placement::map::{ClusterMap, DiskState, Rule};
use crate::placement::{pg_of, Placer, SHARDS};
use crate::raft::ChunkRef;
use crate::receipt::Receipt;
use crate::shard::shard_len;

const BUCKET: &str = "drive-a";

fn key_of(server: u32) -> SigningKey {
    SigningKey::from_bytes(&[server as u8; 32])
}

/// `n_dc` datacenters of `n_srv` servers of `n_disk` disks, ids from 1; server i signs with
/// `key_of(i)`.
fn cluster(n_dc: u32, n_srv: u32, n_disk: u32, rule: Rule) -> ClusterMap {
    let mut m = fixture::grid(n_dc, n_srv, n_disk, rule, fixture::even);
    m.epoch = 3;
    for s in &mut m.servers {
        s.sign_pubkey = crate::b64(key_of(s.id).verifying_key().as_bytes());
    }
    m
}

fn chunk(seed: u8, epoch: u64) -> ChunkRef {
    ChunkRef::placed([seed; 16], 4 << 20, [seed ^ 0x5a; 32], epoch)
}

/// The receipt the server of `disk` signs for shard `pos` of `c`.
fn receipt(map: &ClusterMap, c: &ChunkRef, pos: u8, disk: u32) -> Receipt {
    let server = map.disk(disk).expect("a disk of the map").server;
    Receipt {
        epoch: map.epoch,
        bucket: ingest::bucket_id(BUCKET),
        chunk: c.id,
        pos,
        disk,
        len: shard_len(c.len as usize, crate::placement::DATA_SHARDS) as u32,
        blake3: [pos; 32],
        sig: [0; 64],
    }
    .signed(&key_of(server))
}

/// Receipts for the positions in `positions`, each on the placement's disk.
fn receipts_on_placement(map: &ClusterMap, c: &ChunkRef, positions: &[u8]) -> Vec<Receipt> {
    let p = Placer::new(map).place(pg_of(&c.id)).expect("placeable");
    positions
        .iter()
        .map(|&pos| receipt(map, c, pos, p.disks[pos as usize]))
        .collect()
}

fn check(map: &ClusterMap) -> AckCheck {
    AckCheck::new(map, &OutSet::default())
}

#[test]
fn a_chunk_id_comes_from_the_session_nonce_and_a_retry_gets_the_same_one() {
    let nonce = [7u8; 32];
    let a = ingest::chunk_id(&nonce, 0, 3);
    assert_eq!(a, ingest::chunk_id(&nonce, 0, 3), "a retry of chunk 3");
    assert_ne!(a, ingest::chunk_id(&nonce, 0, 4), "the next chunk");
    assert_ne!(
        a,
        ingest::chunk_id(&nonce, 1, 3),
        "the next object of the session"
    );
    assert_ne!(a, ingest::chunk_id(&[8u8; 32], 0, 3), "another session");
}

#[test]
fn a_bucket_id_is_the_same_everywhere_and_differs_between_buckets() {
    assert_eq!(ingest::bucket_id("drive-a"), ingest::bucket_id("drive-a"));
    assert_ne!(ingest::bucket_id("drive-a"), ingest::bucket_id("drive-b"));
    assert_ne!(ingest::bucket_id(""), 0, "even the empty name has an id");
}

#[test]
fn a_placed_chunk_carries_its_hash_and_epoch_and_no_locators() {
    let c = chunk(1, 3);
    assert!(c.is_placed());
    assert!(c.pieces.is_empty());
    assert_eq!(c.epoch, 3);
    assert_eq!(c.blake3, [1 ^ 0x5a; 32]);
    assert_eq!(
        c.piece_len as usize,
        shard_len(4 << 20, 4),
        "the shard length readers expect"
    );
    let mut block = c.clone();
    block.epoch = 0;
    assert!(!block.is_placed(), "a block-era chunk has epoch 0");
}

#[test]
fn six_receipts_on_the_placed_disks_of_one_server_save_a_chunk() {
    let map = cluster(1, 1, 12, Rule::ONE_SERVER);
    let c = chunk(1, map.epoch);
    let rs = receipts_on_placement(&map, &c, &[0, 1, 2, 3, 4, 5]);
    let have = check(&map)
        .chunk(ingest::bucket_id(BUCKET), &c, &rs)
        .expect("saved");
    assert_eq!(have, 0b11_1111);
}

#[test]
fn five_receipts_save_a_chunk_and_the_sixth_position_is_reported_missing() {
    let map = cluster(1, 1, 12, Rule::ONE_SERVER);
    let c = chunk(2, map.epoch);
    let rs = receipts_on_placement(&map, &c, &[0, 1, 2, 3, 5]);
    let have = check(&map)
        .chunk(ingest::bucket_id(BUCKET), &c, &rs)
        .expect("five are enough");
    assert_eq!(have, 0b10_1111);
    assert_eq!(ACK_RECEIPTS, SHARDS - 1);
}

#[test]
fn four_receipts_never_save_a_chunk() {
    let map = cluster(1, 1, 12, Rule::ONE_SERVER);
    let c = chunk(3, map.epoch);
    let rs = receipts_on_placement(&map, &c, &[0, 1, 2, 3]);
    match check(&map).chunk(ingest::bucket_id(BUCKET), &c, &rs) {
        Err(AckRefusal::TooFew { have, .. }) => assert_eq!(have, 4),
        other => panic!("four of six must not count as saved: {other:?}"),
    }
}

#[test]
fn a_receipt_signed_with_another_servers_key_does_not_count() {
    let map = cluster(3, 1, 6, Rule::THREE_DCS_ONE_SERVER);
    let c = chunk(4, map.epoch);
    let mut rs = receipts_on_placement(&map, &c, &[0, 1, 2, 3, 4]);
    // the receipt of position 0, signed by a server that does not hold that disk
    let mut forged = rs[0];
    let owner = map.disk(forged.disk).expect("disk").server;
    let other = if owner == 1 { 2 } else { 1 };
    forged = forged.signed(&key_of(other));
    rs[0] = forged;
    match check(&map).chunk(ingest::bucket_id(BUCKET), &c, &rs) {
        Err(AckRefusal::TooFew { have, dropped, .. }) => {
            assert_eq!(have, 4);
            assert!(
                dropped.iter().any(|d| d.contains("signature")),
                "{dropped:?}"
            );
        }
        other => panic!("a forged receipt counted: {other:?}"),
    }
}

#[test]
fn two_positions_on_one_disk_count_once() {
    let map = cluster(1, 1, 12, Rule::ONE_SERVER);
    let c = chunk(5, map.epoch);
    let p = Placer::new(&map).place(pg_of(&c.id)).expect("placeable");
    let mut rs = receipts_on_placement(&map, &c, &[0, 1, 2, 3]);
    // position 5 claimed on the disk that holds position 0
    rs.push(receipt(&map, &c, 5, p.disks[0]));
    assert!(matches!(
        check(&map).chunk(ingest::bucket_id(BUCKET), &c, &rs),
        Err(AckRefusal::TooFew { have: 4, .. })
    ));
}

#[test]
fn a_receipt_for_another_bucket_or_with_the_wrong_shard_length_does_not_count() {
    let map = cluster(1, 1, 12, Rule::ONE_SERVER);
    let c = chunk(6, map.epoch);
    let p = Placer::new(&map).place(pg_of(&c.id)).expect("placeable");
    let mut rs = receipts_on_placement(&map, &c, &[0, 1, 2, 3]);
    let server = map.disk(p.disks[4]).expect("disk").server;
    let mut other_bucket = receipt(&map, &c, 4, p.disks[4]);
    other_bucket.bucket = ingest::bucket_id("drive-b");
    rs.push(other_bucket.signed(&key_of(server)));
    let mut short = receipt(&map, &c, 5, p.disks[5]);
    short.len -= 64;
    rs.push(short.signed(&key_of(server)));
    match check(&map).chunk(ingest::bucket_id(BUCKET), &c, &rs) {
        Err(AckRefusal::TooFew { have, dropped, .. }) => {
            assert_eq!(have, 4);
            assert_eq!(dropped.len(), 2, "{dropped:?}");
        }
        other => panic!("{other:?}"),
    }
    // TESTREVIEW27 (ingest_tests.rs:205): a receipt with no epoch, signed by its server, is
    // dropped as such; the same receipt with its epoch counts
    let mut rs = receipts_on_placement(&map, &c, &[0, 1, 2, 3]);
    let mut no_epoch = receipt(&map, &c, 4, p.disks[4]);
    no_epoch.epoch = 0;
    rs.push(no_epoch.signed(&key_of(server)));
    match check(&map).chunk(ingest::bucket_id(BUCKET), &c, &rs) {
        Err(AckRefusal::TooFew { have, dropped, .. }) => {
            assert_eq!(have, 4);
            assert_eq!(dropped.len(), 1, "{dropped:?}");
            assert!(dropped[0].contains("no epoch"), "{dropped:?}");
        }
        other => panic!("{other:?}"),
    }
    let mut rs = receipts_on_placement(&map, &c, &[0, 1, 2, 3]);
    rs.push(receipt(&map, &c, 4, p.disks[4]));
    assert!(check(&map)
        .chunk(ingest::bucket_id(BUCKET), &c, &rs)
        .is_ok());
}

#[test]
fn a_substitute_disk_counts_for_its_position() {
    let map = cluster(1, 1, 12, Rule::ONE_SERVER);
    let c = chunk(7, map.epoch);
    let placer = Placer::new(&map);
    let pg = pg_of(&c.id);
    let p = placer.place(pg).expect("placeable");
    // the home of position 2 does not answer: the writer uses the next candidate
    let mut dead = OutSet::default();
    dead.disks.insert(p.disks[2]);
    let subs = placer.substitutes(pg, &p, &dead);
    let sub = subs[2].expect("a substitute");
    assert_ne!(sub, p.disks[2]);
    let mut rs = receipts_on_placement(&map, &c, &[0, 1, 3, 4]);
    rs.push(receipt(&map, &c, 2, sub));
    let have = check(&map)
        .chunk(ingest::bucket_id(BUCKET), &c, &rs)
        .expect("the substitute counts");
    assert_eq!(have, 0b01_1111);
}

#[test]
fn a_disk_that_is_not_in_the_map_or_takes_no_shards_does_not_count() {
    let mut map = cluster(1, 1, 13, Rule::ONE_SERVER);
    // disk 13 is still burning in: it takes no shards and is no candidate
    if let Some(d) = map.disk_mut(13) {
        d.state = DiskState::BurnIn;
    }
    let c = chunk(8, map.epoch);
    let mut rs = receipts_on_placement(&map, &c, &[0, 1, 2, 3]);
    rs.push(receipt(&map, &c, 4, 13));
    assert!(matches!(
        check(&map).chunk(ingest::bucket_id(BUCKET), &c, &rs),
        Err(AckRefusal::TooFew { have: 4, .. })
    ));
}

#[test]
fn three_shards_in_one_datacenter_break_the_rule_while_all_three_are_up() {
    let map = cluster(3, 1, 6, Rule::THREE_DCS_ONE_SERVER);
    let placer = Placer::new(&map);
    // find a chunk, and a position whose next candidate lies in another datacenter
    for seed in 0..=255u8 {
        let c = chunk(seed, map.epoch);
        let pg = pg_of(&c.id);
        let p = placer.place(pg).expect("placeable");
        for pos in 0..SHARDS as u8 {
            let home_dc = map.dc_of_disk(p.disks[pos as usize]);
            let others: Vec<u32> = p.disks.to_vec();
            let foreign = map
                .disks
                .iter()
                .find(|d| map.dc_of_disk(d.id) != home_dc && !others.contains(&d.id));
            let Some(foreign) = foreign else { continue };
            let mut rs = Vec::new();
            for q in 0..SHARDS as u8 {
                let disk = if q == pos {
                    foreign.id
                } else {
                    p.disks[q as usize]
                };
                rs.push(receipt(&map, &c, q, disk));
            }
            match check(&map).chunk(ingest::bucket_id(BUCKET), &c, &rs) {
                Err(AckRefusal::Spread { shards, limit, .. }) => {
                    assert_eq!((shards, limit), (3, 2));
                    return;
                }
                Err(AckRefusal::TooFew { .. }) => continue,
                other => panic!("3 in one datacenter saved a chunk: {other:?}"),
            }
        }
    }
    panic!("no case found");
}

#[test]
fn with_a_datacenter_out_three_and_three_save_a_chunk() {
    let map = cluster(3, 1, 6, Rule::THREE_DCS_ONE_SERVER);
    let mut out = OutSet::default();
    out.dcs.insert(3);
    let ack = AckCheck::new(&map, &out);
    let c = chunk(9, map.epoch);
    let p = ack.placer().place(pg_of(&c.id)).expect("placeable");
    let rs: Vec<Receipt> = (0..SHARDS as u8)
        .map(|pos| receipt(&map, &c, pos, p.disks[pos as usize]))
        .collect();
    let have = ack
        .chunk(ingest::bucket_id(BUCKET), &c, &rs)
        .expect("3 + 3 while the third datacenter is out");
    assert_eq!(have, 0b11_1111);
}

/// CHAOSSTORE28 dc-down-substitutes: a datacenter of three (one server) away past
/// `DC_SUBSTITUTE_SECS` is never counted out, only gone around by writers (the skip set). Their
/// substitutes put 3 + 3 into the other two datacenters, and the leader's check refused every
/// such commit as "3 shards in datacenter 1, at most 2": no write was acknowledged. A writer
/// that goes around nothing is still held to 2.
#[test]
fn chaosstore28_writes_around_a_skipped_datacenter_save_three_and_three() {
    let map = cluster(3, 1, 6, Rule::THREE_DCS_ONE_SERVER);
    let gone = map
        .servers
        .iter()
        .find(|s| s.dc == 3)
        .expect("a server in dc 3")
        .id;
    let mut skip = OutSet::default();
    skip.servers.insert(gone);
    let ack = AckCheck::with_skip(&map, &OutSet::default(), skip.clone());
    let c = chunk(11, map.epoch);
    let pg = pg_of(&c.id);
    let p = ack.placer().place(pg).expect("placeable");
    let (subs, relax) = ack.placer().substituted(pg, &p, &skip);
    assert!(
        relax > p.relax,
        "the substitutes needed no loosening: {relax}"
    );
    let rs: Vec<Receipt> = subs
        .iter()
        .enumerate()
        .map(|(pos, d)| {
            receipt(
                &map,
                &c,
                pos as u8,
                d.expect("a substitute for every position"),
            )
        })
        .collect();
    assert!(rs
        .iter()
        .all(|r| map.disk(r.disk).expect("disk").server != gone));
    let have = ack
        .chunk(ingest::bucket_id(BUCKET), &c, &rs)
        .expect("3 + 3 around the skipped datacenter");
    assert_eq!(have, 0b11_1111);
    assert!(
        matches!(
            check(&map).chunk(ingest::bucket_id(BUCKET), &c, &rs),
            Err(AckRefusal::Spread {
                shards: 3,
                limit: 2,
                ..
            })
        ),
        "with nothing gone around, 3 in one datacenter still refused"
    );
}

#[test]
fn a_receipt_from_a_newer_epoch_than_the_checkers_map_is_refused_as_stale() {
    let map = cluster(1, 1, 12, Rule::ONE_SERVER);
    let c = chunk(10, map.epoch);
    let mut rs = receipts_on_placement(&map, &c, &[0, 1, 2, 3, 4]);
    let server = map.disk(rs[4].disk).expect("disk").server;
    let mut newer = rs[4];
    newer.epoch = map.epoch + 1;
    rs[4] = newer.signed(&key_of(server));
    assert!(matches!(
        check(&map).chunk(ingest::bucket_id(BUCKET), &c, &rs),
        Err(AckRefusal::NewerEpoch { .. })
    ));
}

#[test]
fn a_commit_names_every_chunk_that_was_saved_with_a_position_missing() {
    let map = cluster(1, 1, 12, Rule::ONE_SERVER);
    let full = chunk(11, map.epoch);
    let five = chunk(12, map.epoch);
    let mut rs = receipts_on_placement(&map, &full, &[0, 1, 2, 3, 4, 5]);
    rs.extend(receipts_on_placement(&map, &five, &[1, 2, 3, 4, 5]));
    let missing = check(&map)
        .commit(ingest::bucket_id(BUCKET), &[full, five.clone()], &rs)
        .expect("both saved");
    assert_eq!(missing, vec![(five.id, 0b00_0001)]);
}

#[test]
fn a_commit_with_one_unsaved_chunk_is_refused_whole() {
    let map = cluster(1, 1, 12, Rule::ONE_SERVER);
    let ok = chunk(13, map.epoch);
    let short = chunk(14, map.epoch);
    let mut rs = receipts_on_placement(&map, &ok, &[0, 1, 2, 3, 4, 5]);
    rs.extend(receipts_on_placement(&map, &short, &[0, 1, 2]));
    assert!(matches!(
        check(&map).commit(ingest::bucket_id(BUCKET), &[ok, short], &rs),
        Err(AckRefusal::TooFew { have: 3, .. })
    ));
}

#[test]
fn a_commit_of_a_block_era_chunk_or_with_too_many_receipts_is_refused_before_any_signature() {
    let map = cluster(1, 1, 12, Rule::ONE_SERVER);
    let mut block = chunk(15, map.epoch);
    block.epoch = 0;
    assert!(matches!(
        check(&map).commit(ingest::bucket_id(BUCKET), &[block], &[]),
        Err(AckRefusal::NotPlaced { .. })
    ));
    let c = chunk(16, map.epoch);
    let one = receipts_on_placement(&map, &c, &[0]);
    let flood = vec![one[0]; MAX_RECEIPTS_PER_CHUNK + 1];
    assert!(matches!(
        check(&map).commit(ingest::bucket_id(BUCKET), std::slice::from_ref(&c), &flood),
        Err(AckRefusal::TooMany { .. })
    ));
    // TESTREVIEW27 (ingest_tests.rs:205): the line itself - exactly MAX_RECEIPTS_PER_CHUNK per
    // chunk is judged (one position: too few), one more is too many, two chunks take twice
    let at_max = vec![one[0]; MAX_RECEIPTS_PER_CHUNK];
    assert!(matches!(
        check(&map).commit(ingest::bucket_id(BUCKET), std::slice::from_ref(&c), &at_max),
        Err(AckRefusal::TooFew { have: 1, .. })
    ));
    let d = chunk(17, map.epoch);
    let twice = vec![one[0]; 2 * MAX_RECEIPTS_PER_CHUNK];
    assert!(!matches!(
        check(&map).commit(ingest::bucket_id(BUCKET), &[c.clone(), d.clone()], &twice),
        Err(AckRefusal::TooMany { .. })
    ));
    let over = vec![one[0]; 2 * MAX_RECEIPTS_PER_CHUNK + 1];
    assert!(matches!(
        check(&map).commit(ingest::bucket_id(BUCKET), &[c, d], &over),
        Err(AckRefusal::TooMany { receipts, chunks: 2, max: MAX_RECEIPTS_PER_CHUNK }) if receipts == over.len()
    ));
}

/// A disk that may take a second copy of shard `pos` of `c`: on another server than the first copy, and no other shard's
/// home.
fn second_place(map: &ClusterMap, ack: &AckCheck, c: &ChunkRef, pos: u8, first: u32) -> u32 {
    let pg = pg_of(&c.id);
    let homes = ack.placer().place(pg).expect("placeable").disks;
    let server = |disk| map.disk(disk).expect("a disk of the map").server;
    map.disks
        .iter()
        .map(|d| d.id)
        .find(|d| !homes.contains(d) && server(*d) != server(first) && ack.may_hold(pg, pos, *d))
        .expect("a place on another server")
}

/// Shard 0 lies on two servers. RED when the second receipt is passed over: the record then does not say that one of the
/// two servers may fail. RED too when the copy makes a third shard in its datacenter, so that a write is refused that is
/// saved without it.
#[test]
fn two_receipts_for_one_piece_from_two_servers_are_both_kept() {
    let map = cluster(3, 1, 6, Rule::THREE_DCS_ONE_SERVER);
    let ack = check(&map);
    for seed in 0..32 {
        let c = chunk(seed, map.epoch);
        let homes = receipts_on_placement(&map, &c, &[0, 1, 2, 3, 4, 5]);
        let copy = receipt(&map, &c, 0, second_place(&map, &ack, &c, 0, homes[0].disk));
        for at in [0, 1, 6] {
            let mut rs = homes.clone();
            rs.insert(at, copy);
            let (have, saved) = ack
                .chunk_shards(ingest::bucket_id(BUCKET), &c, &rs)
                .expect("saved with the copy as without it");
            assert_eq!(have, 0b11_1111);
            assert_eq!(saved.len(), 7, "{seed}, {at}");
            for r in &rs {
                assert!(saved.contains(&(r.pos, r.disk, r.blake3)), "{seed}, {at}");
            }
        }
    }
}

/// RED when receipts are counted and not shards: four shards that lie on two servers each would be eight.
#[test]
fn one_piece_on_two_servers_counts_once_for_saved() {
    let map = cluster(3, 1, 6, Rule::THREE_DCS_ONE_SERVER);
    let ack = check(&map);
    let c = chunk(20, map.epoch);
    let mut rs = receipts_on_placement(&map, &c, &[0, 1, 2, 3]);
    let mut taken: Vec<u32> = Vec::new();
    for pos in 0..4u8 {
        let first = rs[usize::from(pos)].disk;
        let copy = second_place(&map, &ack, &c, pos, first);
        if !taken.contains(&copy) {
            taken.push(copy);
            rs.push(receipt(&map, &c, pos, copy));
        }
    }
    assert!(rs.len() > 4, "setup: at least one copy");
    match ack.chunk(ingest::bucket_id(BUCKET), &c, &rs) {
        Err(AckRefusal::TooFew { have, dropped, .. }) => {
            assert_eq!(have, 4);
            assert!(dropped.is_empty(), "every receipt is good: {dropped:?}");
        }
        other => panic!("four of six shards count as saved: {other:?}"),
    }
}

/// One datacenter of three is away, and each of the two others holds four different shards: when one more fails, the
/// last one still has enough. RED when that is refused as too many in one datacenter.
#[test]
fn four_different_pieces_in_each_of_two_datacenters_are_saved() {
    let map = cluster(3, 1, 6, Rule::THREE_DCS_ONE_SERVER);
    let mut skip = OutSet::default();
    skip.servers.insert(3);
    let ack = AckCheck::with_skip(&map, &OutSet::default(), skip.clone());
    let c = chunk(21, map.epoch);
    let pg = pg_of(&c.id);
    let p = ack.placer().place(pg).expect("placeable");
    let disks: Vec<u32> = ack
        .placer()
        .substitutes(pg, &p, &skip)
        .into_iter()
        .map(|d| d.expect("a substitute"))
        .collect();
    let mut rs: Vec<Receipt> = (0u8..)
        .zip(&disks)
        .map(|(pos, d)| receipt(&map, &c, pos, *d))
        .collect();
    for (here, there) in [(1, 2), (2, 1)] {
        let server = |disk| map.disk(disk).expect("a disk of the map").server;
        // one of those that `there` holds, once more on `here`
        let copy = rs
            .iter()
            .filter(|r| server(r.disk) == there)
            .find_map(|r| {
                let used = |d: u32| rs.iter().any(|r| r.disk == d);
                map.disks
                    .iter()
                    .map(|d| d.id)
                    .find(|d| server(*d) == here && !used(*d) && ack.may_hold(pg, r.pos, *d))
                    .map(|d| receipt(&map, &c, r.pos, d))
            })
            .expect("a place for a fourth shard");
        rs.push(copy);
    }
    let (have, saved) = ack
        .chunk_shards(ingest::bucket_id(BUCKET), &c, &rs)
        .expect("saved");
    assert_eq!((have, saved.len()), (0b11_1111, 8));
}

/// A second receipt that is worth nothing does no harm: the write is saved as without it, and only the first copy is kept.
/// RED when a copy counts that nobody signed, that has other bytes, or that lies on the server which has the first one.
#[test]
fn a_second_copy_is_checked_like_the_first_one() {
    let map = cluster(3, 1, 6, Rule::THREE_DCS_ONE_SERVER);
    let ack = check(&map);
    let c = chunk(22, map.epoch);
    let pg = pg_of(&c.id);
    let homes = receipts_on_placement(&map, &c, &[0, 1, 2, 3, 4, 5]);
    let server = |disk| map.disk(disk).expect("a disk of the map").server;
    let there = second_place(&map, &ack, &c, 0, homes[0].disk);
    let good = receipt(&map, &c, 0, there);
    let forged = good.signed(&key_of(server(homes[0].disk)));
    let mut other_bytes = good;
    other_bytes.blake3 = [0xee; 32];
    let other_bytes = other_bytes.signed(&key_of(server(there)));
    let beside = map
        .disks
        .iter()
        .map(|d| d.id)
        .find(|d| {
            *d != homes[0].disk && server(*d) == server(homes[0].disk) && ack.may_hold(pg, 0, *d)
        })
        .expect("another disk of the same server");
    let beside = receipt(&map, &c, 0, beside);
    for bad in [forged, other_bytes, beside, homes[0]] {
        let mut rs = homes.clone();
        rs.push(bad);
        let (have, saved) = ack
            .chunk_shards(ingest::bucket_id(BUCKET), &c, &rs)
            .expect("saved as without it");
        assert_eq!((have, saved.len()), (0b11_1111, 6), "{bad:?}");
    }
}

/// Shard 0 has a copy on a disk, and shard 5 lies on that disk and nowhere else. One of the two receipts is wrong. RED
/// when the copy wins because it came first: the write would have five shards instead of six.
#[test]
fn a_copy_never_takes_the_disk_of_a_piece_that_has_only_that_one() {
    let map = cluster(1, 3, 6, Rule::THREE_SERVERS);
    let ack = check(&map);
    let c = chunk(23, map.epoch);
    let pg = pg_of(&c.id);
    let homes = receipts_on_placement(&map, &c, &[0, 1, 2, 3, 4]);
    let there = second_place(&map, &ack, &c, 0, homes[0].disk);
    assert!(ack.may_hold(pg, 5, there), "setup");
    let mut rs = homes;
    rs.push(receipt(&map, &c, 0, there));
    rs.push(receipt(&map, &c, 5, there));
    let (have, saved) = ack
        .chunk_shards(ingest::bucket_id(BUCKET), &c, &rs)
        .expect("saved");
    assert_eq!((have, saved.len()), (0b11_1111, 6));
    assert!(saved.contains(&(5, there, [5; 32])), "{saved:?}");
}

#[test]
fn server_keys_skip_a_server_whose_key_does_not_parse() {
    let mut map = cluster(1, 2, 6, Rule::THREE_SERVERS);
    map.servers[1].sign_pubkey = "not base64".into();
    let keys = ServerKeys::of(&map);
    assert!(keys.get(1).is_some());
    assert!(keys.get(2).is_none());
}

#[test]
fn a_disk_may_hold_a_position_as_its_home_or_a_candidate_never_as_another_positions_home() {
    let map = cluster(1, 1, 12, Rule::ONE_SERVER);
    let ack = check(&map);
    let pg = pg_of(&[5; 16]);
    let p = ack.placer().place(pg).expect("placeable");
    assert!(ack.may_hold(pg, 0, p.disks[0]));
    assert!(!ack.may_hold(pg, 0, p.disks[1]));
    assert!(!ack.may_hold(pg, 6, p.disks[0]), "there is no position 6");
    assert!(!ack.may_hold(pg, 0, 99), "not a disk of the map");
}

#[test]
fn a_commit_names_the_shards_each_saved_chunk_has() {
    let map = cluster(1, 1, 12, Rule::ONE_SERVER);
    let c = chunk(17, map.epoch);
    let rs = receipts_on_placement(&map, &c, &[0, 1, 2, 3, 5]);
    let (missing, shards) = check(&map)
        .commit_shards(ingest::bucket_id(BUCKET), std::slice::from_ref(&c), &rs)
        .expect("saved");
    assert_eq!(missing, vec![(c.id, 0b01_0000)]);
    assert_eq!(shards.len(), 1);
    let (id, list) = &shards[0];
    assert_eq!(*id, c.id);
    let got: Vec<(u8, u32)> = list.iter().map(|(p, d, _)| (*p, *d)).collect();
    let want: Vec<(u8, u32)> = rs.iter().map(|r| (r.pos, r.disk)).collect();
    assert_eq!(got, want);
    assert!(list.iter().all(|(p, _, h)| *h == [*p; 32]));
}
