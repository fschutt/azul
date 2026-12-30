//! RF2 (ARCH27 K5): what the placement-group engine and its check do when the metadata does
//! not read. A failed read is never "no commit references it".

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use azlin_proto::hwcheck::Level;
use azlin_proto::outcome::Read;
use azlin_proto::receipt::Receipt;

use super::check::{Catalog, CheckRequest, Known};
use super::tests::{chunk, read, write, Stage0};
use super::{Ring, UNANSWERED_PASSES};

/// Later than any shard the tests write, so none counts as young.
const NOW: i64 = 4_000_000_000;

/// A metadata group whose rows for one chunk do not read (a meta.db I/O error, a row that does
/// not decode). It counts the questions about that chunk: the proof the fault fired.
struct Unreadable {
    chunk: [u8; 16],
    asked: AtomicU64,
}

impl Unreadable {
    fn new(chunk: [u8; 16]) -> Arc<Unreadable> {
        Arc::new(Unreadable {
            chunk,
            asked: AtomicU64::new(0),
        })
    }
}

impl Catalog for Unreadable {
    fn chunk(&self, chunk: &[u8; 16]) -> futures::future::BoxFuture<'_, Read<(u32, [u8; 32])>> {
        let r = (|| -> Read<(u32, [u8; 32])> {
            if *chunk != self.chunk {
                return Read::Absent;
            }
            self.asked.fetch_add(1, Ordering::Relaxed);
            Read::Failed("database disk image is malformed".into())
        })();
        Box::pin(std::future::ready(r))
    }

    fn receipts(&self, chunk: &[u8; 16]) -> futures::future::BoxFuture<'_, Read<Vec<Receipt>>> {
        let r = (|| -> Read<Vec<Receipt>> {
            if *chunk != self.chunk {
                return Read::Absent;
            }
            self.asked.fetch_add(1, Ordering::Relaxed);
            Read::Failed("database disk image is malformed".into())
        })();
        Box::pin(std::future::ready(r))
    }
}

/// Metadata that says the same of every chunk.
struct Says(Known);

impl Catalog for Says {
    fn chunk(&self, _chunk: &[u8; 16]) -> futures::future::BoxFuture<'_, Read<(u32, [u8; 32])>> {
        Box::pin(std::future::ready(match &self.0 {
            Known::Is(read) => read.clone(),
            Known::NotYet => Read::Failed("the copy is behind".into()),
        }))
    }

    fn known<'a>(&'a self, _chunk: &'a [u8; 16]) -> futures::future::BoxFuture<'a, Known> {
        Box::pin(std::future::ready(self.0.clone()))
    }

    fn receipts(&self, _chunk: &[u8; 16]) -> futures::future::BoxFuture<'_, Read<Vec<Receipt>>> {
        Box::pin(std::future::ready(Read::Absent))
    }
}

/// A server is killed in the middle of a write, which leaves three shards, and starts again. As long as its copy of the
/// metadata is behind, nobody can tell them from a saved file that lost three. RED when that rings as a loss, is asked of
/// the off-site copy, or lets an update go on; iso/mutants/BEHIND-IS-LOST.patch makes it ring. When the copy is there it
/// is one or the other.
#[tokio::test]
async fn what_a_killed_write_left_is_no_loss_while_the_metadata_is_behind() {
    let s = Stage0::new();
    let c = chunk(3);
    write(&s, &c, &[0, 1, 2]).await;
    let may_go_down = || {
        let health = s.engine.health();
        let now = azlin_proto::units::UnixSecs::new(NOW);
        crate::s3d::upgrade::placed_gate(&health, s.map.epoch, false, now)
    };
    // longer than a disk may go without an answer
    s.engine.set_catalog(Arc::new(Says(Known::NotYet)));
    for pass in 0..=UNANSWERED_PASSES {
        let report = s.pass(NOW).await;
        assert_eq!((report.short.all, report.short.behind), (1, 1), "{pass}");
        assert_eq!(report.short.ring(), Ring::Warning, "{pass}");
        assert!(report.lost.is_empty(), "{pass}: {:?}", report.lost);
        assert_eq!(s.engine.health().lost_chunks, 1, "{pass}");
        assert!(may_go_down().is_err(), "{pass}");
    }

    s.engine
        .set_catalog(Arc::new(Says(Known::Is(Read::Absent))));
    let report = s.pass(NOW).await;
    let orphans: u64 = report.healed.iter().map(|(_, h)| h.orphans).sum();
    assert_eq!((report.short.all, orphans), (0, 1));
    assert_eq!(s.engine.health().lost_chunks, 0);

    let found = Known::Is(Read::Found((0, [0; 32])));
    s.engine.set_catalog(Arc::new(Says(found)));
    let report = s.pass(NOW).await;
    assert_eq!(report.short.ring(), Ring::Alarm);
    assert_eq!(report.lost, [(c.pg, c.id)]);
}

/// K5-3: a chunk below 4 of 6 whose chunk row does not read is lost, named for the off-site
/// repair and counted toward chunks-lost. Before the fix the failed read was `None`, the same as
/// "no commit references it", and the chunk was counted as an orphan: no repair, no page.
#[tokio::test]
async fn k5_3_a_short_chunk_whose_metadata_does_not_read_is_lost_not_an_orphan() {
    let s = Stage0::new();
    let c = chunk(3);
    // 3 of 6 shards: short
    write(&s, &c, &[0, 1, 2]).await;
    let cat = Unreadable::new(c.id);
    s.engine.set_catalog(cat.clone());
    let r = s.pass(NOW).await;
    assert!(
        cat.asked.load(Ordering::Relaxed) > 0,
        "setup: the engine asked the metadata about the short chunk (the fault fired)"
    );
    let h = r
        .healed
        .iter()
        .find(|(pg, _)| *pg == c.pg)
        .map(|(_, h)| h.clone())
        .expect("the short chunk's group was healed");
    assert_eq!(h.orphans, 0, "K5-3: an unread chunk counted as an orphan");
    assert_eq!(
        h.lost, 1,
        "K5-3: the unread short chunk is not counted lost"
    );
    assert_eq!(
        r.lost,
        vec![(c.pg, c.id)],
        "K5-3: the unread short chunk is not named for the off-site repair"
    );
    assert_eq!(
        s.engine.health().lost_chunks,
        1,
        "K5-3: the unread short chunk does not count toward chunks-lost"
    );
    assert!(
        h.errors.iter().any(|e| e.contains("does not read")),
        "the failed read is reported: {:?}",
        h.errors
    );
}

/// K5-3, the check's side: metadata that does not read confirms nothing. The chunk's check is
/// red with `catalog_ok: false`, never `null` ("no metadata to compare with").
#[tokio::test]
async fn k5_3_the_check_of_a_chunk_whose_metadata_does_not_read_is_red() {
    let s = Stage0::new();
    let c = chunk(3);
    write(&s, &c, &[]).await;
    let cat = Unreadable::new(c.id);
    let req = CheckRequest {
        sample: None,
        pg: Some(c.pg),
        deep: false,
    };
    let (checks, _) = s
        .engine
        .check(
            &s.members(),
            s.map.clone(),
            NOW,
            &req,
            Some(cat.as_ref() as &dyn Catalog),
        )
        .await;
    assert!(
        cat.asked.load(Ordering::Relaxed) >= 2,
        "setup: the check asked the metadata for the chunk row and its receipts"
    );
    let one = checks.first().expect("the group's chunk was checked");
    assert_eq!(
        one.catalog_ok,
        Some(false),
        "K5-3: an unread chunk row passes"
    );
    assert_eq!(one.receipts_ok, Some(false), "K5-3: unread receipts pass");
    assert_eq!(one.level(), Level::Red);
}

/// K5 (pg/mod.rs maps file): a `pg-maps.json` that does not decode was dropped with `.ok()`,
/// and a restart forgot the earlier epochs' holders without a word. It is said now; a file that
/// is not there is still nothing to say.
#[test]
fn k5_an_unreadable_maps_file_is_said_not_read_as_no_earlier_maps() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(super::MAPS_FILE);
    let (kept, problem) = super::load_maps(&path);
    assert!(kept.last.is_none() && kept.earlier.is_empty());
    assert_eq!(problem, None, "no file is nothing to say");
    std::fs::write(&path, br#"{"v":1,"last":null,"earlier":[]}"#).unwrap();
    assert_eq!(super::load_maps(&path).1, None, "setup: a whole file reads");
    std::fs::write(&path, b"{\"v\":1,\"last\":").unwrap();
    let (kept, problem) = super::load_maps(&path);
    assert!(kept.last.is_none() && kept.earlier.is_empty());
    let why = problem.expect("K5: a broken maps file read as no earlier maps, unsaid");
    assert!(why.contains("pg-maps.json"), "{why}");
}

/// A metadata group that no longer holds one chunk (its last reference was purged): it counts the
/// questions about it, the proof the engine asked before it wrote.
struct Purged {
    chunk: [u8; 16],
    asked: AtomicU64,
}

impl Purged {
    fn new(chunk: [u8; 16]) -> Arc<Purged> {
        Arc::new(Purged {
            chunk,
            asked: AtomicU64::new(0),
        })
    }
}

impl Catalog for Purged {
    fn chunk(&self, chunk: &[u8; 16]) -> futures::future::BoxFuture<'_, Read<(u32, [u8; 32])>> {
        if *chunk == self.chunk {
            self.asked.fetch_add(1, Ordering::Relaxed);
        }
        Box::pin(std::future::ready(Read::Absent))
    }

    fn receipts(&self, _chunk: &[u8; 16]) -> futures::future::BoxFuture<'_, Read<Vec<Receipt>>> {
        Box::pin(std::future::ready(Read::Absent))
    }
}

/// REVIEW28 B6-4: a delete of a shard the disk does not hold leaves no mark, and the repair asked
/// the metadata only for a SHORT chunk. A chunk at 5 of 6 whose last reference was purged between
/// the survey and the write got its sixth shard back, live, on the one home the purge found empty,
/// and kept it until the disk was replaced. It asks before it writes, for every rebuild: a chunk the
/// metadata no longer holds is an orphan and nothing is written. RED by reasoning: on the old code
/// the catalog was not asked for a chunk that is not short, and the shard was rebuilt.
#[tokio::test]
async fn b6_4_a_chunk_the_metadata_no_longer_holds_is_not_rebuilt() {
    let s = Stage0::new();
    let c = chunk(9);
    // 5 of 6 shards: degraded, not short
    write(&s, &c, &[2]).await;
    let cat = Purged::new(c.id);
    s.engine.set_catalog(cat.clone());
    let r = s.pass(NOW).await;
    assert!(
        cat.asked.load(Ordering::Relaxed) > 0,
        "setup: the engine asked the metadata before it wrote (the fault fired)"
    );
    let h = r
        .healed
        .iter()
        .find(|(pg, _)| *pg == c.pg)
        .map(|(_, h)| h.clone())
        .expect("the degraded chunk's group was healed");
    assert_eq!((h.rebuilt, h.orphans), (0, 1), "{h:?}");
    let home = s.placement(c.pg).disks[2];
    assert!(
        read(&s, home, &c, 2).await.is_none(),
        "B6-4: the purged chunk's missing shard was written back to its home"
    );
}

/// REVIEW28 B6-4 with K5: metadata that does not read is no leave to write. A degraded chunk whose
/// row does not read is not rebuilt this pass, and the failed read is reported.
#[tokio::test]
async fn b6_4_a_degraded_chunk_whose_metadata_does_not_read_is_not_rebuilt() {
    let s = Stage0::new();
    let c = chunk(11);
    write(&s, &c, &[4]).await;
    let cat = Unreadable::new(c.id);
    s.engine.set_catalog(cat.clone());
    let r = s.pass(NOW).await;
    assert!(
        cat.asked.load(Ordering::Relaxed) > 0,
        "setup: the engine asked the metadata (the fault fired)"
    );
    let h = r
        .healed
        .iter()
        .find(|(pg, _)| *pg == c.pg)
        .map(|(_, h)| h.clone())
        .expect("the degraded chunk's group was healed");
    assert_eq!(
        h.rebuilt, 0,
        "a chunk was rebuilt on metadata that does not read"
    );
    assert!(
        h.errors.iter().any(|e| e.contains("nothing is rebuilt")),
        "{:?}",
        h.errors
    );
    let home = s.placement(c.pg).disks[4];
    assert!(read(&s, home, &c, 4).await.is_none());
}

/// REVIEW28 B6-4, the stray push: the same window as the rebuild's. A copy of a purged chunk's
/// shard on a substitute disk must not be pushed home either (the GC's pass found the home empty and
/// left no mark). RED by reasoning: `push_strays` had no catalog, and the copy went home
/// (`copied` 1 where 0 is asked).
#[tokio::test]
async fn b6_4_a_stray_of_a_chunk_the_metadata_no_longer_holds_is_not_pushed_home() {
    use azlin_proto::placement::Placer;
    let s = Stage0::new();
    let c = chunk(13);
    write(&s, &c, &[5]).await;
    let p = s.placement(c.pg);
    let sub = Placer::new(&s.map).candidates(c.pg, &p, 5, 2)[1];
    super::tests::put_on(&s, &c, 5, sub, &c.shards[5]).await;
    let cat = Purged::new(c.id);
    s.engine.set_catalog(cat.clone());
    let r = s.pass(NOW).await;
    assert!(
        cat.asked.load(Ordering::Relaxed) > 0,
        "setup: the metadata was asked (the fault fired)"
    );
    let (_, pushed) = r.pushed.iter().find(|(d, _)| *d == sub).unwrap();
    assert_eq!(
        pushed.copied, 0,
        "a purged chunk's stray was pushed home: {pushed:?}"
    );
    assert!(
        read(&s, p.disks[5], &c, 5).await.is_none(),
        "B6-4: the home of the purged chunk's position holds a shard again"
    );
}

/// The same stray with the metadata reading and holding the chunk: the shard is rebuilt at home, as
/// before, and the stray dropped.
#[tokio::test]
async fn b6_4_a_stray_of_a_chunk_the_metadata_holds_is_dropped_once_its_home_holds_the_shard() {
    use azlin_proto::placement::Placer;
    let s = Stage0::new();
    let c = chunk(13);
    write(&s, &c, &[5]).await;
    let p = s.placement(c.pg);
    let sub = Placer::new(&s.map).candidates(c.pg, &p, 5, 2)[1];
    super::tests::put_on(&s, &c, 5, sub, &c.shards[5]).await;
    s.engine.set_catalog(Arc::new(Holds(c.id)));
    let r = s.pass(NOW).await;
    // the metadata holds the chunk. The position is present on a substitute, so the group does not
    // rebuild it from its five others (heal.rs: "another disk holds that very shard: its own server
    // pushes it home, one read instead of four"): it waits for the push. The push copies the stray
    // home (the negative control of the purged chunk's test above, at the same size: there the
    // metadata does not hold the chunk and nothing is copied) and drops its own copy once the home
    // holds the same bytes.
    let h = r
        .healed
        .iter()
        .find(|(pg, _)| *pg == c.pg)
        .map(|(_, h)| h.clone())
        .expect("the degraded chunk's group was healed");
    assert_eq!(
        (h.rebuilt, h.orphans, h.waiting),
        (0, 0, 1),
        "the stray's position is left to its push: {h:?}"
    );
    let (_, pushed) = r.pushed.iter().find(|(d, _)| *d == sub).unwrap();
    assert_eq!((pushed.copied, pushed.deleted), (1, 1), "{pushed:?}");
    assert_eq!(
        read(&s, p.disks[5], &c, 5).await.as_deref(),
        Some(&c.shards[5][..]),
        "the home holds the shard the stray carried"
    );
    assert!(
        read(&s, sub, &c, 5).await.is_none(),
        "the stray is dropped once its home holds the bytes"
    );
}

/// A metadata group that holds one chunk.
struct Holds([u8; 16]);

impl Catalog for Holds {
    fn chunk(&self, chunk: &[u8; 16]) -> futures::future::BoxFuture<'_, Read<(u32, [u8; 32])>> {
        let r = if *chunk == self.0 {
            Read::Found((0, [0; 32]))
        } else {
            Read::Absent
        };
        Box::pin(std::future::ready(r))
    }

    fn receipts(&self, _chunk: &[u8; 16]) -> futures::future::BoxFuture<'_, Read<Vec<Receipt>>> {
        Box::pin(std::future::ready(Read::Absent))
    }
}
