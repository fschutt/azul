//! REVIEW27 regression tests (REGRESS27): one per finding, each reproducing the failure on the code REVIEW27
//! read. A known open bug is `#[ignore = "RNN open: ..."]`; its fix lane removes the marker in the commit of the
//! fix. Index: iso/docs/REVIEW27-TESTS.md.
//!
//! The Raft log store (`meta/logstore.rs`): R28 (a copy that failed one write while the core went on stayed
//! out until the next start, and a later start could take it as the truth; fixed).

use std::time::{Duration, Instant};

use super::*;

fn rows(from: u64, to: u64) -> Vec<(u64, Vec<u8>)> {
    (from..to)
        .map(|i| (i, format!("entry {i}").into_bytes()))
        .collect()
}

/// A second connection to a copy, as a test reaches under the store.
fn raw(path: &Path) -> Connection {
    Connection::open(path).unwrap()
}

fn mirror_last(m: &Path) -> Option<i64> {
    raw(m)
        .query_row("select max(idx) from log", [], |r| r.get(0))
        .unwrap()
}

/// R28: one write on the mirror's device fails (a bus reset, a moment of ENOSPC): the copy is
/// marked failed. It stayed out until the next start while the core went on with the SSD alone,
/// and when the SSD was then lost, the start took the stale mirror as the truth: an old vote (a
/// voter can vote twice in a term) and acknowledged entries gone. Fixed by ae9ac489: the first
/// write 10 s after the failure (then at doubling pauses while it keeps failing) rebuilds the
/// copy from the healthy one and writes to it again. Here the node goes on writing; within 30 s
/// the mirror is back and holds everything, and losing the SSD then loses nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn r28_a_copy_that_failed_one_write_catches_up_without_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("ssd/raft.db");
    let m = dir.path().join("hdd/raft.db");
    let log = LogStore::open_mirrored(&p, Some(&m)).unwrap();
    log.append_rows(rows(1, 3)).unwrap();
    log.set_kv("vote", b"term 4").unwrap();
    // one write fails on the mirror's device, then the device works again
    raw(&m)
        .execute_batch(
            "create trigger r28_hiccup before insert on log begin select raise(abort, 'disk I/O error'); end;",
        )
        .unwrap();
    log.append_rows(rows(3, 5)).unwrap();
    raw(&m).execute_batch("drop trigger r28_hiccup").unwrap();
    let st = log.status();
    assert_eq!(
        st.get(1).map(|c| c.failed),
        Some(true),
        "the mirror is left out after its failed write: {st:?}"
    );
    // the SSD takes a vote and acknowledged entries meanwhile
    log.set_kv("vote", b"term 9").unwrap();
    log.append_rows(rows(5, 9)).unwrap();
    let mut next = 9u64;
    // the node goes on writing; the copy is tried again 10 s after its failure
    let deadline = Instant::now() + Duration::from_secs(30);
    while mirror_last(&m) != Some(next as i64 - 1) && Instant::now() < deadline {
        log.append_rows(rows(next, next + 1)).unwrap();
        next += 1;
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let st = log.status();
    assert_eq!(
        st.get(1).map(|c| c.failed),
        Some(false),
        "R28: the mirror is still left out 30 s after its one failed write, while its device \
         works again: {st:?}"
    );
    assert_eq!(
        mirror_last(&m),
        Some(next as i64 - 1),
        "R28: the mirror taken back holds every entry"
    );
    drop(log);
    // then the SSD is lost: the next start has the mirror alone
    std::fs::remove_dir_all(p.parent().unwrap()).unwrap();
    let log = LogStore::open_mirrored(&p, Some(&m)).unwrap();
    assert_eq!(
        log.get_kv("vote").unwrap().as_deref(),
        Some(&b"term 9"[..]),
        "R28: the mirror came back as the truth with an old vote"
    );
    let got = log.read_rows(1, next).unwrap();
    assert_eq!(
        got.len(),
        rows(1, next).len(),
        "R28: entries acknowledged after the mirror's one failed write are gone with the SSD (the \
         mirror holds up to {:?} of {})",
        got.last().map(|(i, _)| *i),
        next - 1
    );
    assert_eq!(got, rows(1, next));
}
