//! REVIEW27 regression tests (REGRESS27): one per finding, each reproducing the failure on the code REVIEW27
//! read. A known open bug is `#[ignore = "RNN open: ..."]`; its fix lane removes the marker in the commit of the
//! fix. Index: iso/docs/REVIEW27-TESTS.md.
//!
//! The state machine (`meta/sm.rs`): R35 (a failed snapshot install left an empty in-memory meta.db behind;
//! fixed), R36 (the meta renames had no directory fsync after them; fixed by b3c73b5d).

use openraft::storage::{RaftSnapshotBuilder, RaftStateMachine};

use super::*;

fn entry(index: u64, key: &str) -> Entry {
    Entry {
        log_id: LogId::new(openraft::CommittedLeaderId::new(1, 1), index),
        payload: EntryPayload::Normal(RaftRequest::Put {
            bucket: "b".into(),
            key: key.into(),
            meta: azlin_proto::raft::ObjectMeta {
                size: 1,
                etag: "e".into(),
                ..Default::default()
            },
            if_match: None,
            if_none_match_any: false,
            quota: azlin_proto::raft::QuotaCheck::Enforce(azlin_proto::raft::StoredBytes(u64::MAX)),
        }),
    }
}

/// R35: `install_snapshot` swaps meta.db for an in-memory placeholder under the lock, then
/// removes the WAL, renames the received file over meta.db and opens it. Any error on that way
/// (the WAL removal, the rename, `MetaDb::open` on ENOSPC) returned with the placeholder still in
/// place: Raft went fatal (R04) and every local read (`uploads_list`, `usage`, `held`, the PG
/// engine's and the admin reads) answered from an empty database. Fixed by abd59771 (the file as
/// it is opens again after a failed install). Here the rename over meta.db fails (an injected
/// fault, keyed by the follower's path: a read-only directory does not stop root, so the test
/// runs in CI's containers too): the install fails, and the state machine still answers from the
/// old file.
#[tokio::test]
async fn r35_a_failed_snapshot_install_keeps_the_old_meta_db() {
    let dir = tempfile::tempdir().unwrap();
    let mut leader =
        StateMachine::open(&dir.path().join("l/l.db"), &dir.path().join("ls")).unwrap();
    leader
        .apply(vec![entry(1, "k1"), entry(2, "k2")])
        .await
        .unwrap();
    let snap = leader.build_snapshot().await.unwrap();
    // the follower's meta.db in a directory of its own, its snapshots elsewhere
    let fdir = dir.path().join("f");
    let fdb = fdir.join("f.db");
    let mut follower = StateMachine::open(&fdb, &dir.path().join("fs")).unwrap();
    follower.apply(vec![entry(1, "old")]).await.unwrap();
    let mut incoming = follower.begin_receiving_snapshot().await.unwrap();
    let mut from = snap.snapshot;
    tokio::io::copy(&mut from, &mut incoming).await.unwrap();
    tokio::io::AsyncWriteExt::shutdown(&mut incoming)
        .await
        .unwrap();
    *crate::s3d::meta::sm::FAIL_INSTALL_AT.lock().unwrap() = Some(fdb.clone());
    let installed = follower.install_snapshot(&snap.meta, incoming).await;
    assert!(
        crate::s3d::meta::sm::FAIL_INSTALL_AT
            .lock()
            .unwrap()
            .is_none(),
        "the fault never fired: the install did not reach its rename"
    );
    assert!(installed.is_err(), "the rename over meta.db failed");
    let db = follower.lock();
    let old = db.object("b", "old", false);
    assert!(
        matches!(old, Ok(Some(_))),
        "R35: after a failed snapshot install the state machine answers from an empty in-memory \
         placeholder instead of the old meta.db: object b/old = {old:?}"
    );
    assert!(
        matches!(db.object("b", "k1", false), Ok(None)),
        "the snapshot was installed after all"
    );
}

/// A source file's code before its tests, `//` comments taken out (lines kept, so line numbers
/// stay).
fn code(src: &str) -> String {
    let before = src.split("#[cfg(test)]").next().unwrap_or(src);
    before
        .lines()
        .map(|l| l.split("//").next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n")
}

/// R36: meta.db, the snapshots and raft.db are put in place by `rename` (the mirror's snapshot,
/// the heal, the restore of meta.db, the snapshot install over meta.db, `rebuild_broken`), and
/// the snapshot pointers `current.json`/`previous.json` are replaced. No rename was followed by an
/// fsync of its directory. A power cut right after one can bring the old name back or lose the new
/// file, although the node went on as if it were there: `current.json` pointing at an older
/// snapshot whose log entries were purged already.
///
/// No fault layer models directory entries, so this checks the code itself: nothing in meta/
/// renames, writes or replaces a file raw (`fs::rename(`, `tokio::fs::rename(`, `fs::write(`,
/// `write_atomic(`); every rename goes through `util::durable::rename_synced` and every replace
/// through `DurableFile`, whose own test (`k3_11_a_replace_syncs_the_file_then_renames_then_syncs_
/// the_directory`) proves the directory sync, and meta uses them.
#[test]
fn r36_every_meta_rename_is_followed_by_a_directory_sync() {
    let sources = [
        ("meta/sm.rs", include_str!("../meta/sm.rs")),
        ("meta/logstore.rs", include_str!("../meta/logstore.rs")),
        ("meta/db.rs", include_str!("../meta/db.rs")),
        ("meta/mod.rs", include_str!("../meta/mod.rs")),
    ];
    let mut raw = Vec::new();
    for (name, src) in sources {
        let code = code(src);
        for (i, line) in code.lines().enumerate() {
            for pat in [
                "fs::rename(",
                "fs::write(",
                "write_atomic(",
                "fn rename_synced",
            ] {
                if line.contains(pat) {
                    raw.push(format!("{name}:{} {}", i + 1, line.trim()));
                }
            }
        }
    }
    assert!(
        raw.is_empty(),
        "R36: these put meta files in place around util::durable, with no directory fsync after \
         them, so a power cut can undo them: {raw:#?}"
    );
    let sm = code(include_str!("../meta/sm.rs"));
    assert!(
        sm.lines()
            .any(|l| l.starts_with("use crate::util::durable::") && l.contains("rename_synced")),
        "meta/sm.rs renames through the helper that syncs the directory"
    );
    assert!(
        sm.contains("DurableFile::new(&snap_dir.join(CURRENT))"),
        "current.json is replaced durably"
    );
}
