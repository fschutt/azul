//! An unpaid drive's end (AD-02, the documented expiry): writable for 14 days after its period,
//! then read-only for 90 days, then closed - its bucket marked deleted (the leader purges it 30
//! days later), its credentials cut, its log saying so. A drive paid again in between is never
//! closed.

use super::*;
use serde_json::json;

use crate::drives::pending_tests::{logged_actions, rows, T};
use crate::tests::{ready, scripted_sent, Row};

const DAY: i64 = 86_400;

/// A drive the tick's query finds unpaid past its read-only time.
fn lapsed() -> Row {
    vec![("id", json!("d_x")), ("bucket", json!("d-x"))]
}

#[test]
fn a_drive_unpaid_past_its_read_only_time_is_closed_and_its_bucket_marked_deleted() {
    let mut a = rows("owner", false);
    a.insert(0, ("from drives d join buckets", vec![lapsed()]));
    let (svc, _, sent) = scripted_sent(a);
    let done = ready(close_lapsed(&svc, T));
    assert!(done.is_ok(), "{:?}", done.err().map(|e| e.status));
    let actions = logged_actions(&sent);
    let sent = sent.lock().unwrap().clone();
    let sql: Vec<&str> = sent.iter().filter_map(|s| s["sql"].as_str()).collect();
    let query = sent
        .iter()
        .find(|s| {
            s["sql"]
                .as_str()
                .unwrap_or("")
                .contains("from drives d join buckets")
        })
        .expect("the tick looks for lapsed drives");
    let cutoff = T - azlin_contract::WRITABLE_GRACE_SECS - azlin_contract::READ_ONLY_SECS;
    assert_eq!(
        query["args"][0]["value"],
        json!(cutoff.to_string()),
        "{query}"
    );
    assert_eq!(cutoff, T - 104 * DAY);
    let closed = sql
        .iter()
        .find(|s| s.starts_with("update drives set status = 'closed'"))
        .expect("the drive is closed");
    assert!(
        closed.contains("period_until < ?"),
        "never one paid meanwhile: {closed}"
    );
    let bucket = sent
        .iter()
        .find(|s| {
            s["sql"]
                .as_str()
                .unwrap_or("")
                .starts_with("update buckets set")
        })
        .expect("the bucket is marked deleted");
    assert_eq!(bucket["args"][6]["value"], json!(T.to_string()), "{bucket}");
    assert!(
        sql.iter().any(|s| s.contains("into revocations")),
        "{sql:#?}"
    );
    assert!(actions.iter().any(|a| a == "lapsed_closed"), "{actions:?}");
}
