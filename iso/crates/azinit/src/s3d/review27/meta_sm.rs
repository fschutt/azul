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

#[cfg(unix)]
fn set_mode(dir: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(mode)).unwrap();
}

/// R35: `install_snapshot` swaps meta.db for an in-memory placeholder under the lock, then
/// removes the WAL, renames the received file over meta.db and opens it. Any error on that way
/// (the WAL removal, the rename, `MetaDb::open` on ENOSPC) returned with the placeholder still in
/// place: Raft went fatal (R04) and every local read (`uploads_list`, `usage`, `held`, the PG
/// engine's and the admin reads) answered from an empty database. Fixed by abd59771 (the file as
/// it is opens again after a failed install). Here meta.db's directory turns read-only (a file
/// system remounted read-only after an error), so the install cannot replace meta.db: it fails,
/// and the state machine still answers from the old file.
#[cfg(unix)]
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
    let mut follower = StateMachine::open(&fdir.join("f.db"), &dir.path().join("fs")).unwrap();
    follower.apply(vec![entry(1, "old")]).await.unwrap();
    let mut incoming = follower.begin_receiving_snapshot().await.unwrap();
    let mut from = snap.snapshot;
    tokio::io::copy(&mut from, &mut incoming).await.unwrap();
    tokio::io::AsyncWriteExt::shutdown(&mut incoming)
        .await
        .unwrap();
    set_mode(&fdir, 0o555);
    if std::fs::write(fdir.join("probe"), b"x").is_ok() {
        // root ignores the mode: the install cannot be made to fail this way here
        set_mode(&fdir, 0o755);
        eprintln!("r35: skipped, the directory stays writable (running as root)");
        return;
    }
    let installed = follower.install_snapshot(&snap.meta, incoming).await;
    set_mode(&fdir, 0o755);
    assert!(
        installed.is_err(),
        "the install cannot replace meta.db in a read-only directory"
    );
    let db = follower.lock();
    let old = db.object("b", "old", false);
    assert!(
        matches!(old, Ok(Some(_))),
        "R35: after a failed snapshot install the state machine answers from an empty in-memory \
         placeholder instead of the old meta.db: object b/old = {old:?}"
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

/// Whether a line starts a function.
fn starts_fn(line: &str) -> bool {
    let t = line.trim_start();
    [
        "fn ",
        "pub fn ",
        "async fn ",
        "pub async fn ",
        "pub(crate) fn ",
    ]
    .iter()
    .any(|p| t.starts_with(p))
}

/// R36: meta.db, the snapshots and raft.db are put in place by `rename` (the mirror's snapshot,
/// the heal, the restore of meta.db, the snapshot install over meta.db, `rebuild_broken`), and
/// no rename is followed by an fsync of its directory. A power cut right after one can bring the
/// old name back or lose the new file, although the node went on as if it were there.
///
/// No fault layer models directory entries, so this checks the code itself, as
/// `util::safe_fs`'s test does for unsynced renames: after every `std::fs::rename(` in
/// meta/sm.rs and meta/logstore.rs, the rest of its function syncs (a directory fsync, or a
/// helper whose name says it syncs). A rename through a helper that syncs the directory itself
/// passes too: it is no raw `std::fs::rename(` here.
#[test]
fn r36_every_meta_rename_is_followed_by_a_directory_sync() {
    let sources = [
        ("meta/sm.rs", include_str!("../meta/sm.rs")),
        ("meta/logstore.rs", include_str!("../meta/logstore.rs")),
    ];
    let mut unsynced = Vec::new();
    for (name, src) in sources {
        let code = code(src);
        let lines: Vec<&str> = code.lines().collect();
        for (i, line) in lines.iter().enumerate() {
            if !line.contains("std::fs::rename(") {
                continue;
            }
            let synced = lines
                .iter()
                .skip(i + 1)
                .take_while(|l| !starts_fn(l))
                .any(|l| l.replace("async", "").contains("sync"));
            if !synced {
                unsynced.push(format!("{name}:{} {}", i + 1, line.trim()));
            }
        }
    }
    assert!(
        unsynced.is_empty(),
        "R36: these renames put meta files in place with no directory fsync after them, so a power \
         cut can undo them: {unsynced:#?}"
    );
}
