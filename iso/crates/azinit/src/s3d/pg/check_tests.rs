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

struct Known(Vec<([u8; 16], u32, [u8; 32])>);

impl Catalog for Known {
    fn chunk(&self, chunk: &[u8; 16]) -> Option<(u32, [u8; 32])> {
        self.0
            .iter()
            .find(|(id, _, _)| id == chunk)
            .map(|(_, l, h)| (*l, *h))
    }
    fn receipts(&self, _chunk: &[u8; 16]) -> Option<Vec<azlin_proto::receipt::Receipt>> {
        None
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
