//! S34A-15: the decision table is total, and it is the plan's.
//!
//! The expected decisions below are a literal table, written from the plan's sentences (planning/architecture.md 2.4
//! "Reads go to any replica where that is safe" and "Without a majority, read-only", 2.5 `lagging`, 12 E7) and not from
//! the function: every `ReadKind` x `Found` x {leader, replica} x {majority, none} x {hint behind, hint reached, no
//! hint}, with the replica's heartbeat once proving it current and once not.

use azlin_proto::pins::gate::{files, Root};

use super::support::t;
use crate::queue::MonoTime;
use crate::replica::ReadDecision::{
    Lagging as G, Leader as L, NotFound as N, RetryAfter as R, Serve as S, ServePossiblyStale as P,
};
use crate::replica::{
    replica_decision, Found, ReadDecision, ReadKind, ReplicaPolicy, ReplicaState,
};

/// The 12 decisions of one (kind, found) pair, in the order of `cell`: role (leader, replica) x majority (yes, no) x
/// hint (behind, reached, none).
type Cells = [ReadDecision; 12];

struct Row {
    kind: ReadKind,
    found: Found,
    /// The replica's heartbeat proves it current (heard the leader just now, not behind).
    proved: Cells,
    /// The replica never heard its leader.
    deaf: Cells,
}

/// A kind of the table's first column, written with an exhaustive `match`: a new `ReadKind` does not compile until this
/// test knows it, and `every_kind_has_its_rows` then fails until the table has its rows.
fn all_kinds() -> [ReadKind; 8] {
    let kinds = [
        ReadKind::ObjectGet,
        ReadKind::ObjectLocate,
        ReadKind::HeadGet,
        ReadKind::HeadList,
        ReadKind::LogGet,
        ReadKind::ObjectVerify,
        ReadKind::RegistryCheck,
        ReadKind::Write,
    ];
    for kind in kinds {
        match kind {
            ReadKind::ObjectGet
            | ReadKind::ObjectLocate
            | ReadKind::HeadGet
            | ReadKind::HeadList
            | ReadKind::LogGet
            | ReadKind::ObjectVerify
            | ReadKind::RegistryCheck
            | ReadKind::Write => {}
        }
    }
    kinds
}

fn table() -> Vec<Row> {
    // the rows that never change, `head_get` and the two append-only reads: a row the node has is served by anyone, always
    const SERVED: Cells = [S, S, S, S, S, S, S, S, S, S, S, S];
    // ... and a row it lacks: the leader that has not caught up with the client says `retry_after`; without a majority
    // the answer is served marked possibly stale unless the client's index proves absence; a replica says `lagging`
    // unless the client's index or its own heartbeat proves absence
    const ABSENT_PROVED: Cells = [R, N, N, P, N, P, G, N, N, P, N, P];
    const ABSENT_DEAF: Cells = [R, N, N, P, N, P, G, N, G, P, N, P];
    // `object_verify`: durability evidence, only the leader's; no majority, nobody to ask: possibly stale
    const VERIFY_ROW: Cells = [S, S, S, P, P, P, L, L, L, P, P, P];
    const VERIFY_ABSENT: Cells = [R, N, N, P, P, P, L, L, L, P, P, P];
    // the access check: never without a majority; a replica only when current and not behind the client's commit
    const CHECK_PROVED: Cells = [S, S, S, R, R, R, L, S, S, R, R, R];
    const CHECK_DEAF: Cells = [S, S, S, R, R, R, L, L, L, R, R, R];
    // a write: the leader with a majority serves it, a replica forwards it, no majority is `retry_after`
    const WRITE: Cells = [S, S, S, R, R, R, L, L, L, R, R, R];

    let mut rows = Vec::new();
    for kind in [
        ReadKind::ObjectGet,
        ReadKind::ObjectLocate,
        ReadKind::HeadGet,
        ReadKind::HeadList,
        ReadKind::LogGet,
    ] {
        rows.push(Row {
            kind,
            found: Found::Row,
            proved: SERVED,
            deaf: SERVED,
        });
        rows.push(Row {
            kind,
            found: Found::Absent,
            proved: ABSENT_PROVED,
            deaf: ABSENT_DEAF,
        });
    }
    rows.push(Row {
        kind: ReadKind::ObjectVerify,
        found: Found::Row,
        proved: VERIFY_ROW,
        deaf: VERIFY_ROW,
    });
    rows.push(Row {
        kind: ReadKind::ObjectVerify,
        found: Found::Absent,
        proved: VERIFY_ABSENT,
        deaf: VERIFY_ABSENT,
    });
    for found in [Found::Row, Found::Absent] {
        rows.push(Row {
            kind: ReadKind::RegistryCheck,
            found,
            proved: CHECK_PROVED,
            deaf: CHECK_DEAF,
        });
        rows.push(Row {
            kind: ReadKind::Write,
            found,
            proved: WRITE,
            deaf: WRITE,
        });
    }
    rows
}

const APPLIED: u64 = 500;

fn now() -> MonoTime {
    t(1_000_000)
}

/// The state of cell `i`: its role, its majority, and its heartbeat as the table's column says.
fn state(i: usize, proved: bool) -> ReplicaState {
    let is_leader = i < 6;
    let has_majority = i % 6 < 3;
    let (leader_commit_seen, last_heard_leader) = if proved {
        (Some(APPLIED), Some(now()))
    } else {
        (None, None)
    };
    ReplicaState {
        applied: APPLIED,
        leader_commit_seen,
        last_heard_leader,
        is_leader,
        has_majority,
    }
}

/// The client's hint of cell `i`: behind, reached, none.
fn hint(i: usize) -> Option<u64> {
    match i % 3 {
        0 => Some(APPLIED + 1),
        1 => Some(APPLIED),
        _ => None,
    }
}

#[test]
fn s34a_15_the_table_is_total() {
    let rows = table();

    // every (kind, found) pair has exactly one row
    for kind in all_kinds() {
        for found in [Found::Row, Found::Absent] {
            let n = rows
                .iter()
                .filter(|r| r.kind == kind && r.found == found)
                .count();
            assert_eq!(n, 1, "{kind:?} {found:?} has {n} rows");
        }
    }
    assert_eq!(rows.len(), 16);

    // every cell: 8 kinds x 2 found x 12 (role, majority, hint) x 2 heartbeats
    let policy = ReplicaPolicy::default();
    let mut cells = 0;
    for row in &rows {
        for (proved, expected) in [(true, &row.proved), (false, &row.deaf)] {
            for (i, want) in expected.iter().enumerate() {
                let got = replica_decision(
                    row.kind,
                    row.found,
                    hint(i),
                    &state(i, proved),
                    &policy,
                    now(),
                );
                assert_eq!(
                    got,
                    *want,
                    "{:?} {:?}: cell {i} ({}, {}, hint {:?}), heartbeat {}",
                    row.kind,
                    row.found,
                    if i < 6 { "leader" } else { "replica" },
                    if i % 6 < 3 { "majority" } else { "no majority" },
                    hint(i),
                    if proved {
                        "current"
                    } else {
                        "never heard the leader"
                    },
                );
                cells += 1;
            }
        }
    }
    assert_eq!(cells, 16 * 12 * 2);
}

/// "The function has no wildcard arm": a new `ReadKind` is a compile error in `replica_decision` until it has its rule,
/// and the file holds no `_ =>`.
#[test]
fn s34a_15_the_function_has_no_wildcard_arm() {
    let all = files(&[Root {
        dir: "iso/crates/azlin-metabatch/src",
        min_files: 10,
    }]);
    let replica = all
        .iter()
        .find(|f| f.rel.ends_with("azlin-metabatch/src/replica.rs"))
        .expect("replica.rs is a compiled file of the crate");
    assert!(
        !replica.text.contains("_ =>"),
        "replica.rs has a wildcard arm: a new case would silently take it"
    );
    assert!(replica.text.contains("ReadKind::Write =>"));
}
