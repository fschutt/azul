//! An unpaid drive's end (AD-02, the documented expiry, under the account policy V7): writable
//! for 14 days after its period, then read-only for 90 days. After that the tick locks the
//! drive, once: nothing is read or written any more, its row in the archive's index tells the
//! operator to move its files to offline storage, and nothing is deleted. A drive paid again in
//! between is never locked.

use super::*;
use serde_json::{json, Value as J};

use crate::drives::pending_tests::{entitled, rows, T};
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
fn a_locked_drive_whose_bucket_missed_the_lock_gets_it_on_the_next_tick() {
    let mut a = rows("owner", false);
    a.insert(0, ("from drives d join buckets", vec![lapsed("archived")]));
    // the tick judges the drive as its MAC vouches for it (WO-1), read by its id
    a.insert(0, entitled("archived", PERIOD));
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
