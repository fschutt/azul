use super::super::tests::{chunks, written_around, Stage0};
use super::*;

fn written(at: i64) -> Newest {
    let entry = ListEntry {
        chunk: [0; 16],
        pos: 0,
        bucket: 0,
        len: 1,
        blake3: [0; 32],
        epoch: 1,
    };
    Newest {
        written_at: UnixSecs::new(at),
        disk: 1,
        pg: 7,
        entry,
    }
}

/// The newest go first, and only so many: what was written last lies on two servers for the shortest time only if
/// it does not wait for an hour of older ones. RED when the order is that of the index, or when nothing is left out.
#[test]
fn the_newest_go_first_and_the_oldest_wait() {
    let times = |found: &[Newest]| {
        found
            .iter()
            .map(|shard| shard.written_at.get())
            .collect::<Vec<i64>>()
    };
    let mut found: Vec<Newest> = [30, 10, 50, 20, 40].map(written).to_vec();
    assert!(!keep_newest(&mut found, 5));
    assert_eq!(times(&found), [50, 40, 30, 20, 10]);
    assert!(keep_newest(&mut found, 2));
    assert_eq!(times(&found), [50, 40]);
}

async fn push(s: &Stage0, newer: Newer) -> Homecoming {
    let now = UnixSecs::new(crate::util::now());
    let none = BTreeSet::new();
    let view = View::build(s.map.clone(), 1, &[], now, &[], &none);
    push_newest(
        &s.members(),
        &view,
        &Budgets::unlimited(),
        None,
        s.store.serving_ids(),
        &none,
        newer,
        &AtomicBool::new(false),
    )
    .await
}

/// A server with 12 disks brings home as much in one pass as one with a single disk. RED when each disk has the limit
/// for itself: that is up to 48 GiB before the pass comes to an end.
#[tokio::test]
async fn the_limit_holds_for_all_disks_of_a_server_together() {
    let s = Stage0::new();
    let mut disks = BTreeSet::new();
    for c in chunks(6) {
        disks.insert(written_around(&s, &c).await.1);
    }
    assert!(disks.len() > 1, "setup: the shards lie on several disks");
    let all = UnixSecs::new(i64::MAX);
    let first = push(
        &s,
        Newer {
            until: all,
            most: 2,
        },
    )
    .await;
    assert_eq!((first.pushed.copied, first.more), (2, true));
    let rest = push(
        &s,
        Newer {
            until: all,
            most: 4,
        },
    )
    .await;
    assert_eq!((rest.pushed.copied, rest.more), (4, false));
}

/// Somebody writes all the time, also after the return. RED when that counts: the passes find something new each time
/// and never come to an end with it.
#[tokio::test]
async fn what_was_written_after_the_return_waits_for_the_ordinary_way_home() {
    let s = Stage0::new();
    let before = UnixSecs::new(crate::util::now() - 1);
    for c in chunks(2) {
        written_around(&s, &c).await;
    }
    let newer = Newer {
        until: before,
        most: NEWEST_MOST,
    };
    assert_eq!(push(&s, newer).await, Homecoming::default());
}
