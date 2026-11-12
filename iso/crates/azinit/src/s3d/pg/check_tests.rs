//! The operator's check on one server: whole chunks are green, a missing shard amber, a wrong
//! parity shard red and replaced, and the object's chunk list is compared when it is at hand.

use super::*;
use crate::s3d::pg::tests::{chunk, put_on, read, write, Chunk, Stage0};
use azlin_proto::hwcheck::Level;
use azlin_proto::placement::Placer;

const NOW: i64 = 4_000_000_000;

async fn run(s: &Stage0, req: CheckRequest, catalog: Option<&dyn Catalog>) -> Vec<ChunkCheck> {
    let (checks, errors) = s
        .engine
        .check(&s.members(), s.map.clone(), NOW, &req, catalog)
        .await;
    assert!(errors.is_empty(), "{errors:?}");
    checks
}

fn only(pg: u32) -> CheckRequest {
    CheckRequest {
        sample: None,
        pg: Some(pg),
        deep: false,
    }
}

#[tokio::test]
async fn sampled_chunks_with_all_six_shards_and_matching_parity_are_green() {
    let s = Stage0::new();
    for n in 0..3 {
        write(&s, &chunk(n), &[]).await;
    }
    let req = CheckRequest {
        sample: Some(10),
        pg: None,
        deep: false,
    };
    let checks = run(&s, req, None).await;
    assert_eq!(checks.len(), 3, "only groups with chunks are sampled");
    for c in &checks {
        assert_eq!(c.level(), Level::Green, "{c:?}");
        assert_eq!(c.present(), 6);
        assert_eq!((c.parity_ok, c.chunk_hash_ok), (Some(true), Some(true)));
        assert_eq!(c.catalog_ok, None, "no metadata on this node: not compared");
    }
}

#[tokio::test]
async fn a_chunk_with_a_shard_missing_is_amber() {
    let s = Stage0::new();
    let c = chunk(1);
    write(&s, &c, &[3]).await;
    let checks = run(&s, only(c.pg), None).await;
    assert_eq!(checks.len(), 1);
    assert_eq!(checks[0].present(), 5);
    assert_eq!(checks[0].shards[3].state, ShardState::Missing);
    assert_eq!(checks[0].level(), Level::Amber);
}

/// The check lists a group's chunks from its homes: a chunk missing from the first home that
/// answers is still listed by the others, and checked. It listed only the first, so a shard
/// missing at position 0 hid its whole chunk from the check (chaos check-finds-every-fault: the
/// missing shard was not reported).
#[tokio::test]
async fn a_chunk_missing_from_its_first_home_is_still_checked() {
    let s = Stage0::new();
    let c = chunk(4);
    write(&s, &c, &[0]).await;
    for deep in [false, true] {
        let req = CheckRequest {
            sample: None,
            pg: Some(c.pg),
            deep,
        };
        let checks = run(&s, req, None).await;
        assert_eq!(checks.len(), 1, "deep {deep}: {checks:?}");
        assert_eq!(checks[0].shards[0].state, ShardState::Missing);
        assert_eq!(checks[0].present(), 5);
        assert_eq!(checks[0].level(), Level::Amber);
    }
}

#[tokio::test]
async fn a_wrong_parity_shard_is_red_and_replaced_on_the_spot() {
    let s = Stage0::new();
    let c = chunk(2);
    let p = Placer::new(&s.map).place(c.pg).unwrap();
    for pos in 0..5u8 {
        put_on(&s, &c, pos, p.disks[pos as usize], &c.shards[pos as usize]).await;
    }
    let mut wrong = c.shards[5].clone();
    wrong[3] ^= 1;
    put_on(&s, &c, 5, p.disks[5], &wrong).await;
    let checks = run(&s, only(c.pg), None).await;
    assert_eq!(checks[0].parity_ok, Some(false));
    assert_eq!(
        checks[0].chunk_hash_ok,
        Some(true),
        "the data shards are right"
    );
    assert_eq!(checks[0].level(), Level::Red);
    assert_eq!(checks[0].fixed, vec![5]);
    let got = read(&s, p.disks[5], &c, 5).await;
    assert_eq!(got.as_deref(), Some(&c.shards[5][..]));
    let again = run(&s, only(c.pg), None).await;
    assert_eq!(again[0].level(), Level::Green, "replaced");
}

/// Writes `c`'s shards to their homes, `wrong` with one bit flipped (its own hash matches it, as
/// a buggy writer's would), the positions in `skip` left out; the bytes each position now has.
async fn write_with_wrong(s: &Stage0, c: &Chunk, wrong: u8, skip: &[u8]) -> Vec<Option<Vec<u8>>> {
    let p = Placer::new(&s.map).place(c.pg).unwrap();
    let mut on_disk = vec![None; 6];
    for pos in (0..6u8).filter(|p| !skip.contains(p)) {
        let mut bytes = c.shards[pos as usize].clone();
        if pos == wrong {
            bytes[7] ^= 0x10;
        }
        put_on(s, c, pos, p.disks[pos as usize], &bytes).await;
        on_disk[pos as usize] = Some(bytes);
    }
    on_disk
}

/// TESTREVIEW27 (check_tests.rs:85, check.rs:345-390): the check rewrites shards, and only a
/// wrong parity shard with all 6 present was tested. A wrong data shard is found and replaced too.
#[tokio::test]
async fn a_wrong_data_shard_is_red_and_replaced_on_the_spot() {
    let s = Stage0::new();
    let c = chunk(5);
    write_with_wrong(&s, &c, 0, &[]).await;
    let p = Placer::new(&s.map).place(c.pg).unwrap();
    let checks = run(&s, only(c.pg), None).await;
    assert_eq!(checks[0].parity_ok, Some(false));
    assert_eq!(checks[0].chunk_hash_ok, Some(true), "4 others decode it");
    assert_eq!(checks[0].level(), Level::Red);
    assert_eq!(checks[0].fixed, vec![0]);
    let got = read(&s, p.disks[0], &c, 0).await;
    assert_eq!(
        got.as_deref(),
        Some(&c.shards[0][..]),
        "the right bytes now"
    );
    assert_eq!(run(&s, only(c.pg), None).await[0].level(), Level::Green);
}

/// With 5 present and one of them wrong, the other 4 still decode the chunk: the wrong one is
/// replaced, the missing one is the repair's.
#[tokio::test]
async fn a_wrong_shard_among_five_is_replaced_from_the_other_four() {
    let s = Stage0::new();
    let c = chunk(6);
    write_with_wrong(&s, &c, 1, &[5]).await;
    let p = Placer::new(&s.map).place(c.pg).unwrap();
    let checks = run(&s, only(c.pg), None).await;
    assert_eq!(checks[0].chunk_hash_ok, Some(true));
    assert_eq!(checks[0].parity_ok, Some(false));
    assert_eq!(checks[0].fixed, vec![1]);
    let got = read(&s, p.disks[1], &c, 1).await;
    assert_eq!(got.as_deref(), Some(&c.shards[1][..]));
    assert_eq!(
        read(&s, p.disks[5], &c, 5).await,
        None,
        "the check writes no missing shard"
    );
}

/// TESTREVIEW27 (check_tests.rs:85): with only 4 present and one of them wrong, no 4 decode to the
/// chunk's hash. The chunk is red and nothing is rewritten: re-encoding from a wrong codeword
/// would replace the 3 right shards with wrong ones.
#[tokio::test]
async fn a_wrong_shard_among_only_four_is_red_and_nothing_is_rewritten() {
    let s = Stage0::new();
    let c = chunk(7);
    let on_disk = write_with_wrong(&s, &c, 1, &[4, 5]).await;
    let p = Placer::new(&s.map).place(c.pg).unwrap();
    let checks = run(&s, only(c.pg), None).await;
    assert_eq!(checks[0].chunk_hash_ok, Some(false));
    assert_eq!(checks[0].level(), Level::Red);
    assert!(checks[0].fixed.is_empty(), "{:?}", checks[0].fixed);
    for pos in 0..4u8 {
        let got = read(&s, p.disks[pos as usize], &c, pos).await;
        assert_eq!(
            got, on_disk[pos as usize],
            "shard {pos} is byte for byte as it was"
        );
    }
    assert_ne!(
        on_disk[1].as_deref(),
        Some(&c.shards[1][..]),
        "setup: shard 1 is wrong"
    );
}

struct Known(Vec<([u8; 16], u32, [u8; 32])>);

impl Catalog for Known {
    fn chunk(
        &self,
        chunk: &[u8; 16],
    ) -> futures::future::BoxFuture<'_, azlin_proto::outcome::Read<(u32, [u8; 32])>> {
        let r: azlin_proto::outcome::Read<(u32, [u8; 32])> = {
            azlin_proto::outcome::Read::lookup(Ok::<_, String>(
                self.0
                    .iter()
                    .find(|(id, _, _)| id == chunk)
                    .map(|(_, l, h)| (*l, *h)),
            ))
        };
        Box::pin(std::future::ready(r))
    }
    fn receipts(
        &self,
        _chunk: &[u8; 16],
    ) -> futures::future::BoxFuture<
        '_,
        azlin_proto::outcome::Read<Vec<azlin_proto::receipt::Receipt>>,
    > {
        let r: azlin_proto::outcome::Read<Vec<azlin_proto::receipt::Receipt>> =
            { azlin_proto::outcome::Read::Absent };
        Box::pin(std::future::ready(r))
    }
}

#[tokio::test]
async fn the_object_s_chunk_list_is_compared_when_the_node_has_it() {
    let s = Stage0::new();
    let c = chunk(3);
    write(&s, &c, &[]).await;
    let right = Known(vec![(
        c.id,
        c.data.len() as u32,
        *blake3::hash(&c.data).as_bytes(),
    )]);
    let checks = run(&s, only(c.pg), Some(&right)).await;
    assert_eq!(checks[0].catalog_ok, Some(true));
    let wrong = Known(vec![(c.id, c.data.len() as u32, [0; 32])]);
    let checks = run(&s, only(c.pg), Some(&wrong)).await;
    assert_eq!(checks[0].catalog_ok, Some(false));
    assert_eq!(checks[0].level(), Level::Red);
}

/// Two chunks of one group.
fn same_group() -> (Chunk, Chunk) {
    let a = chunk(0);
    let mut n = 1;
    loop {
        let b = chunk(n);
        if b.pg == a.pg {
            return (a, b);
        }
        n += 1;
    }
}

#[tokio::test]
async fn a_deep_check_reads_every_chunk_of_the_group() {
    let s = Stage0::new();
    let (a, b) = same_group();
    write(&s, &a, &[]).await;
    write(&s, &b, &[]).await;
    let one = run(&s, only(a.pg), None).await;
    assert_eq!(one.len(), 1);
    let deep = CheckRequest {
        sample: None,
        pg: Some(a.pg),
        deep: true,
    };
    let all = run(&s, deep, None).await;
    assert_eq!(all.len(), 2);
    let ids: Vec<String> = all.iter().map(|c| c.chunk.clone()).collect();
    assert!(ids.contains(&azlin_proto::hex(&a.id)));
    assert!(ids.contains(&azlin_proto::hex(&b.id)));
}

/// A shard whose header on the disk names another epoch than the store recorded for it is not
/// the write the store indexed (`stale_epoch` in `azctl check`): the check reports it stale,
/// decodes the chunk from the other shards and replaces it, and a second check finds it whole.
#[tokio::test]
async fn a_shard_whose_header_names_another_epoch_is_stale_and_replaced() {
    use azlin_proto::needle::{ShardHeader, SHARD_HEADER_LEN};
    use std::io::{Read, Seek, SeekFrom, Write};
    let s = Stage0::new();
    let c = chunk(9);
    write(&s, &c, &[]).await;
    let home = s.placement(c.pg).disks[2];
    let key = crate::s3d::pg::tests::skey(&c, 2);
    let (path, at, _) = s.store.locate(home, &key).await.unwrap();
    let mut f = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&path)
        .unwrap();
    let mut buf = vec![0u8; SHARD_HEADER_LEN];
    f.seek(SeekFrom::Start(at)).unwrap();
    f.read_exact(&mut buf).unwrap();
    let mut h = ShardHeader::decode(&buf).expect("a shard header at the needle");
    assert_eq!(h.epoch, 1);
    h.epoch = 0;
    f.seek(SeekFrom::Start(at)).unwrap();
    f.write_all(&h.encode()).unwrap();
    f.sync_all().unwrap();
    drop(f);
    let checks = run(&s, only(c.pg), None).await;
    assert_eq!(checks[0].shards[2].state, ShardState::Stale, "{checks:?}");
    assert!(checks[0].fixed.contains(&2), "{:?}", checks[0].fixed);
    let again = run(&s, only(c.pg), None).await;
    assert_eq!(again[0].shards[2].state, ShardState::Ok);
    assert_eq!(again[0].level(), Level::Green);
}

/// The metadata's receipts for every position of a chunk; none of its chunk list.
struct Receipted(Vec<azlin_proto::receipt::Receipt>);

impl Catalog for Receipted {
    fn chunk(
        &self,
        _chunk: &[u8; 16],
    ) -> futures::future::BoxFuture<'_, azlin_proto::outcome::Read<(u32, [u8; 32])>> {
        let r: azlin_proto::outcome::Read<(u32, [u8; 32])> = { azlin_proto::outcome::Read::Absent };
        Box::pin(std::future::ready(r))
    }
    fn receipts(
        &self,
        _chunk: &[u8; 16],
    ) -> futures::future::BoxFuture<
        '_,
        azlin_proto::outcome::Read<Vec<azlin_proto::receipt::Receipt>>,
    > {
        let r: azlin_proto::outcome::Read<Vec<azlin_proto::receipt::Receipt>> =
            { azlin_proto::outcome::Read::Found(self.0.clone()) };
        Box::pin(std::future::ready(r))
    }
}

/// Receipts of `c`'s six shards as their writes signed them; `wrong_at`'s hash is not its shard's.
fn receipts_of(c: &Chunk, wrong_at: Option<u8>) -> Receipted {
    let receipts = (0..6u8)
        .map(|pos| {
            let shard = &c.shards[pos as usize];
            let mut hash = *blake3::hash(shard).as_bytes();
            if wrong_at == Some(pos) {
                hash[0] ^= 1;
            }
            azlin_proto::receipt::Receipt {
                epoch: 1,
                bucket: 0,
                chunk: c.id,
                pos,
                disk: 0,
                len: shard.len() as u32,
                blake3: hash,
                sig: [0; 64],
            }
        })
        .collect();
    Receipted(receipts)
}

/// A shard on a disk that died has its receipt but no bytes to compare with it: the chunk is
/// amber (a shard missing, the repair's work), not red. The hourly audit right after two disks
/// died called three chunks in four red, "failing their codeword" (chaos pg-at-4-pages). A shard
/// that is read and differs from its receipt is still red.
#[tokio::test]
async fn a_missing_shard_with_a_receipt_is_amber_and_a_read_one_that_differs_from_it_red() {
    let s = Stage0::new();
    let c = chunk(5);
    write(&s, &c, &[2]).await;
    let checks = run(&s, only(c.pg), Some(&receipts_of(&c, None))).await;
    assert_eq!(checks[0].receipts_ok, Some(true), "{:?}", checks[0]);
    assert_eq!(checks[0].present(), 5);
    assert_eq!(checks[0].level(), Level::Amber);
    let checks = run(&s, only(c.pg), Some(&receipts_of(&c, Some(4)))).await;
    assert_eq!(checks[0].receipts_ok, Some(false));
    assert_eq!(checks[0].level(), Level::Red);
}

/// X-DELTA-NODE3-3, the twin in the check: a shard that read corrupt was always forgotten with no place
/// and written again, so the writer's decision (the needle reads whole from the device: a flaky cable)
/// was overruled here too. The check now leaves a shard that read corrupt to `get()`: when the writer
/// kept it (live) nothing is replaced and nothing is voided; when `get()` took it out (it is bad on the
/// disk) it is absent and the check writes it again, as before. RED by the fix reverted: the first
/// shard is voided and rewritten (`fixed == [0]`, its needle void).
#[tokio::test]
async fn x_delta_node3_3_the_check_leaves_a_corrupt_read_to_get_and_writes_again_only_what_get_took_out(
) {
    // (a) a flaky cable: two reads fail, the needle is whole
    let s = Stage0::new();
    let c = chunk(3);
    write(&s, &c, &[]).await;
    let p = Placer::new(&s.map).place(c.pg).unwrap();
    let (path, offset, _) = s
        .store
        .locate(p.disks[0], &crate::s3d::pg::tests::skey(&c, 0))
        .await
        .unwrap();
    s.store.faults().set(
        &format!("azlin-data{}", p.disks[0]),
        crate::s3d::store::faults::DiskFault {
            bitflip_reads: 2,
            ..Default::default()
        },
    );
    let checks = run(&s, only(c.pg), None).await;
    assert_eq!(checks[0].shards[0].state, ShardState::Corrupt);
    assert!(
        checks[0].fixed.is_empty(),
        "a shard the writer found whole was replaced: {:?}",
        checks[0].fixed
    );
    assert!(
        crate::s3d::store::shard::volume::header_at(&path, offset)
            .unwrap()
            .is_some_and(|h| !h.is_void()),
        "the needle was voided on two reads of a flaky cable"
    );
    assert_eq!(
        read(&s, p.disks[0], &c, 0).await.as_deref(),
        Some(&c.shards[0][..])
    );
    // (b) bad on the disk: get() takes it out and the check writes it again
    let s = Stage0::new();
    let c = chunk(4);
    write(&s, &c, &[]).await;
    let p = Placer::new(&s.map).place(c.pg).unwrap();
    let (path, offset, len) = s
        .store
        .locate(p.disks[0], &crate::s3d::pg::tests::skey(&c, 0))
        .await
        .unwrap();
    {
        use std::io::{Seek, SeekFrom, Write};
        let mut f = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        f.seek(SeekFrom::Start(
            offset + azlin_proto::needle::shard_payload_at(len) + 5,
        ))
        .unwrap();
        f.write_all(&[0x5A; 8]).unwrap();
    }
    let checks = run(&s, only(c.pg), None).await;
    assert_eq!(checks[0].shards[0].state, ShardState::Corrupt);
    assert_eq!(
        checks[0].fixed,
        vec![0],
        "a shard bad on the disk is written again"
    );
    assert_eq!(
        read(&s, p.disks[0], &c, 0).await.as_deref(),
        Some(&c.shards[0][..])
    );
}
