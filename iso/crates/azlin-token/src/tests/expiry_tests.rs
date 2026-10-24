//! An unpaid drive's end (AD-02, the documented expiry, under the account policy V7): writable
//! for 14 days after its period, then read-only for 90 days. After that the tick hands the drive
//! to an operator's review, once, and deletes nothing: the drive stays read-only with its files
//! until it is paid again or an operator who reviewed it deletes it. A drive paid again in
//! between is never handed over.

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
fn a_drive_unpaid_past_its_read_only_time_goes_to_an_operator_s_review_and_nothing_is_deleted() {
    let mut a = rows("owner", false);
    a.insert(0, ("from drives d join buckets", vec![lapsed()]));
    let (svc, _, sent) = scripted_sent(a);
    let done = ready(review_lapsed(&svc, T));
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
    let q = query["sql"].as_str().unwrap_or("");
    assert!(
        q.contains("lapsed_review") && q.contains("not exists"),
        "a drive goes to the review once: {q}"
    );
    // nothing is marked deleted or closed: the drive row stays, read-only
    for s in &sql {
        if s.starts_with("update drives") {
            assert!(
                !s.contains("deleted_at") && !s.contains("closed"),
                "the drive is never deleted by the policy: {s}"
            );
            assert!(s.contains("status = 'read_only'"), "{s}");
            assert!(s.contains("status = 'active'"), "only an active one: {s}");
        }
    }
    let bucket = sent
        .iter()
        .find(|s| {
            s["sql"]
                .as_str()
                .unwrap_or("")
                .starts_with("update buckets set")
        })
        .expect("the bucket is kept read-only");
    assert_eq!(
        bucket["args"][2]["value"],
        json!("1"),
        "read-only: {bucket}"
    );
    assert_eq!(
        bucket["args"][6]["type"],
        json!("null"),
        "not deleted: {bucket}"
    );
    assert!(
        !sql.iter().any(|s| s.contains("into revocations")),
        "its owner still reads and copies its files: {sql:#?}"
    );
    assert_eq!(actions, vec!["lapsed_review".to_string()], "{actions:?}");
}
