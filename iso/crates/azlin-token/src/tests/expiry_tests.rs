//! An unpaid drive's end (AD-02, the documented expiry, under the account policy V7): writable
//! for 14 days after its period, then read-only for 90 days. After that the tick locks the
//! drive, once: nothing is read or written any more, its row in the archive's index tells the
//! operator to move its files to offline storage, and nothing is deleted. A drive paid again in
//! between is never locked.

use super::*;
use serde_json::{json, Value as J};

use crate::drives::pending_tests::{logged_actions, rows, T};
use crate::tests::{ready, scripted_sent, Row};

const DAY: i64 = 86_400;

/// Unpaid since 105 days: one day past its read-only time.
const PERIOD: i64 = T - 105 * DAY;

/// A drive the tick's query finds unpaid past its read-only time.
fn lapsed(status: &str) -> Row {
    vec![
        ("id", json!("d_x")),
        ("bucket", json!("d-x")),
        ("status", json!(status)),
        ("period_until", json!(PERIOD)),
    ]
}

fn sql_of(s: &J) -> &str {
    s["sql"].as_str().unwrap_or("")
}

#[test]
fn a_drive_unpaid_past_its_read_only_time_is_locked_once_and_nothing_is_deleted() {
    let mut a = rows("owner", false);
    a.insert(0, ("from drives d join buckets", vec![lapsed("read_only")]));
    let (svc, _, sent) = scripted_sent(a);
    let done = ready(lock_lapsed(&svc, T));
    assert!(done.is_ok(), "{:?}", done.err().map(|e| e.status));
    let actions = logged_actions(&sent);
    let sent = sent.lock().unwrap().clone();
    let query = sent
        .iter()
        .find(|s| sql_of(s).contains("from drives d join buckets"))
        .expect("the tick looks for lapsed drives");
    let cutoff = T - azlin_contract::WRITABLE_GRACE_SECS - azlin_contract::READ_ONLY_SECS;
    assert_eq!(cutoff, T - 104 * DAY);
    assert_eq!(
        query["args"][0]["value"],
        json!(cutoff.to_string()),
        "{query}"
    );
    // the drive row, guarded by its period: one paid meanwhile is not locked
    let lock = sent
        .iter()
        .find(|s| sql_of(s).starts_with("update drives set status = 'archived'"))
        .expect("the drive is locked");
    assert!(sql_of(lock).contains("period_until = ?"), "{lock}");
    assert_eq!(
        lock["args"][1]["value"],
        json!(PERIOD.to_string()),
        "{lock}"
    );
    // its row in the archive's index: locked at the end of its read-only time
    let row = sent
        .iter()
        .find(|s| sql_of(s).contains("into drive_archives"))
        .expect("the archive's index names it");
    assert!(
        sql_of(row).contains("where changes() = 1"),
        "only with the lock: {row}"
    );
    let locked_at = PERIOD + 104 * DAY;
    assert_eq!(
        row["args"][2]["value"],
        json!(locked_at.to_string()),
        "{row}"
    );
    // no date: the archive is one offline copy with no promised time, and nothing deletes one on
    // its own (the owner, 2026-10-29); the row names no keep_until
    assert!(!sql_of(row).contains("keep_until"), "{row}");
    assert_eq!(row["args"].as_array().map(Vec::len), Some(4), "{row}");
    let log = sent
        .iter()
        .find(|s| sql_of(s).contains("into lockdown_log"))
        .expect("the drive's log says it");
    let detail = log["args"][4]["value"].as_str().unwrap_or("");
    assert!(detail.contains("one offline copy"), "{detail}");
    assert!(
        !detail.contains("kept until") && !detail.contains("at the least"),
        "no time is promised: {detail}"
    );
    // nothing is marked deleted, closed or cut off
    for s in &sent {
        let q = sql_of(s);
        assert!(!q.starts_with("delete from"), "{q}");
        if q.starts_with("update drives") {
            assert!(!q.contains("deleted_at") && !q.contains("closed"), "{q}");
        }
        assert!(
            !q.contains("into revocations"),
            "no credential is revoked: {q}"
        );
    }
    // the bucket row, signed: locked, not deleted
    let bucket = sent
        .iter()
        .find(|s| sql_of(s).starts_with("update buckets set"))
        .expect("the bucket is locked");
    assert_eq!(bucket["args"][2]["value"], json!("1"), "{bucket}");
    assert_eq!(
        bucket["args"][6]["type"],
        json!("null"),
        "not deleted: {bucket}"
    );
    assert_eq!(bucket["args"][8]["value"], json!("archived"), "{bucket}");
    assert_eq!(
        actions,
        vec!["archived".to_string()],
        "logged once: {actions:?}"
    );
}

#[test]
fn a_drive_paid_while_the_tick_ran_is_not_locked() {
    let mut a = rows("owner", false);
    a.insert(0, ("from drives d join buckets", vec![lapsed("read_only")]));
    // the guarded update finds no row: the period moved
    a.insert(0, ("update drives set status = 'archived'", vec![]));
    let (svc, _, sent) = scripted_sent(a);
    assert!(ready(lock_lapsed(&svc, T)).is_ok());
    let sent = sent.lock().unwrap().clone();
    assert!(
        !sent
            .iter()
            .any(|s| sql_of(s).starts_with("update buckets set")),
        "its bucket stays open"
    );
}

#[test]
fn a_locked_drive_whose_bucket_missed_the_lock_gets_it_on_the_next_tick() {
    let mut a = rows("owner", false);
    a.insert(0, ("from drives d join buckets", vec![lapsed("archived")]));
    let (svc, _, sent) = scripted_sent(a);
    assert!(ready(lock_lapsed(&svc, T)).is_ok());
    let sent = sent.lock().unwrap().clone();
    let query = sent
        .iter()
        .find(|s| sql_of(s).contains("from drives d join buckets"))
        .unwrap();
    assert!(
        sql_of(query).contains("coalesce(b.read_only_reason, '') != 'archived'"),
        "{query}"
    );
    assert!(
        !sent.iter().any(|s| sql_of(s).starts_with("update drives")),
        "the drive is locked already"
    );
    let bucket = sent
        .iter()
        .find(|s| sql_of(s).starts_with("update buckets set"))
        .expect("the bucket takes the lock now");
    assert_eq!(bucket["args"][8]["value"], json!("archived"), "{bucket}");
}
