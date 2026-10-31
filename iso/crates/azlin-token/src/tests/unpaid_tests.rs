//! M22: an unpaid drive turns read-only on the server when its grace ends, whether or not a
//! device refreshes: the tick marks the drive and its bucket (signed), so a long-lived key or
//! credentials issued before stop writing. A read-only drive gets no new key that writes, and a
//! drive holds a bounded number of long-lived keys.

use super::*;
use azlin_proto::keys::BoxKey;
use serde_json::{json, Value as J};

use crate::drives::pending_tests::{body_of, call, logged_actions, rows, rows_of, writes, T};
use crate::tests::{ready, scripted_failing, scripted_sent, Row};

const DAY: i64 = 86_400;
/// The tick's query for the unpaid drives past their grace.
const DUE: &str = "and d.lockdown_pending_until is null";

/// Unpaid since 15 days: one day past its 14-day grace.
const PERIOD: i64 = T - 15 * DAY;

/// A drive the tick's query finds: `status`, its bucket read-only or not.
fn due(status: &str, bucket_read_only: bool) -> Row {
    vec![
        ("id", json!("d_x")),
        ("bucket", json!("d-x")),
        ("status", json!(status)),
        ("period_until", json!(PERIOD)),
        ("bucket_read_only", json!(i64::from(bucket_read_only))),
    ]
}

fn sql_of(s: &J) -> &str {
    s["sql"].as_str().unwrap_or("")
}

fn answers(found: Vec<Row>) -> Vec<(&'static str, Vec<Row>)> {
    let mut a = rows("owner", false);
    a.insert(0, (DUE, found));
    a
}

#[test]
fn an_unpaid_drive_past_its_grace_turns_read_only_at_the_tick_without_any_refresh() {
    let (svc, _, sent) = scripted_sent(answers(vec![due("active", false)]));
    let done = ready(read_only_lapsed(&svc, T));
    assert!(done.is_ok(), "{:?}", done.err().map(|e| e.status));
    let actions = logged_actions(&sent);
    let sent = sent.lock().unwrap().clone();
    let query = sent
        .iter()
        .find(|s| sql_of(s).contains(DUE))
        .expect("the tick looks for drives past their grace");
    let cutoff = T - azlin_contract::WRITABLE_GRACE_SECS;
    assert_eq!(
        query["args"][0]["value"],
        json!(cutoff.to_string()),
        "{query}"
    );
    // the drive row, guarded by its period: one paid meanwhile stays active
    let mark = sent
        .iter()
        .find(|s| sql_of(s).starts_with("update drives set status = 'read_only'"))
        .expect("the drive is marked read-only");
    assert!(sql_of(mark).contains("period_until = ?"), "{mark}");
    assert_eq!(
        mark["args"][1]["value"],
        json!(PERIOD.to_string()),
        "{mark}"
    );
    // the bucket row, signed: read-only because unpaid, which every key of it meets on the node
    let bucket = sent
        .iter()
        .find(|s| sql_of(s).starts_with("update buckets set"))
        .expect("the bucket turns read-only");
    assert_eq!(bucket["args"][2]["value"], json!("1"), "{bucket}");
    assert_eq!(bucket["args"][8]["value"], json!("unpaid"), "{bucket}");
    assert_eq!(
        actions,
        vec!["read_only".to_string()],
        "logged once: {actions:?}"
    );
    // nothing is deleted, revoked or locked
    for s in &sent {
        let q = sql_of(s);
        assert!(!q.starts_with("delete from"), "{q}");
        assert!(!q.contains("into revocations"), "{q}");
        assert!(!q.contains("'archived'"), "{q}");
    }
}

#[test]
fn the_tick_runs_the_read_only_step() {
    let (svc, seen, _) = scripted_sent(answers(vec![]));
    ready(svc.tick(T, &crate::SchedulerToken::scheduler()));
    let seen = seen.lock().unwrap().clone();
    assert!(seen.iter().any(|s| s.contains(DUE)), "{seen:#?}");
}

#[test]
fn a_drive_paid_while_the_tick_ran_stays_writable() {
    let mut a = answers(vec![due("active", false)]);
    // the guarded update finds no row: the period moved
    a.insert(0, ("update drives set status = 'read_only'", vec![]));
    let (svc, _, sent) = scripted_sent(a);
    assert!(ready(read_only_lapsed(&svc, T)).is_ok());
    let sent = sent.lock().unwrap().clone();
    assert!(
        !sent
            .iter()
            .any(|s| sql_of(s).starts_with("update buckets set")),
        "its bucket stays writable"
    );
    // its log line is written only with the change, in the same transaction
    let log = sent
        .iter()
        .find(|s| sql_of(s).starts_with("insert into lockdown_log"))
        .expect("the log line is part of the step");
    assert!(sql_of(log).contains("where changes() = 1"), "{log}");
}

#[test]
fn a_read_only_drive_whose_bucket_missed_the_step_gets_it_on_the_next_tick() {
    let (svc, _, sent) = scripted_sent(answers(vec![due("read_only", false)]));
    assert!(ready(read_only_lapsed(&svc, T)).is_ok());
    let sent = sent.lock().unwrap().clone();
    let query = sent.iter().find(|s| sql_of(s).contains(DUE)).unwrap();
    assert!(
        sql_of(query).contains("d.status = 'read_only' and b.read_only = 0"),
        "{query}"
    );
    assert!(
        !sent.iter().any(|s| sql_of(s).starts_with("update drives")),
        "the drive is read-only already"
    );
    let bucket = sent
        .iter()
        .find(|s| sql_of(s).starts_with("update buckets set"))
        .expect("the bucket takes the step now");
    assert_eq!(bucket["args"][8]["value"], json!("unpaid"), "{bucket}");
}

/// [`answers`] with the bucket row read-only for `reason` (its signed state).
fn answers_frozen(found: Vec<Row>, reason: &str) -> Vec<(&'static str, Vec<Row>)> {
    let mut a = answers(found);
    for (needle, rows) in a.iter_mut() {
        if *needle == "from buckets where name" {
            for (col, v) in rows[0].iter_mut() {
                match *col {
                    "read_only" => *v = json!(1),
                    "read_only_reason" => *v = json!(reason),
                    _ => {}
                }
            }
        }
    }
    a
}

/// K1-1: a bucket the operator froze keeps the operator's reason while the drive turns read-only
/// beneath it - the unpaid period's hold is written beside the operator's (lifting the freeze
/// later leaves the unpaid drive read-only), and the row still names the operator.
#[test]
fn a_bucket_the_operator_froze_keeps_its_reason_while_the_drive_turns_read_only() {
    let (svc, _, sent) = scripted_sent(answers_frozen(vec![due("active", true)], "operator"));
    assert!(ready(read_only_lapsed(&svc, T)).is_ok());
    let sent = sent.lock().unwrap().clone();
    assert!(sent
        .iter()
        .any(|s| sql_of(s).starts_with("update drives set status = 'read_only'")));
    let bucket = sent
        .iter()
        .find(|s| sql_of(s).starts_with("update buckets set"))
        .expect("the unpaid hold is written beneath the freeze");
    assert_eq!(bucket["args"][2]["value"], json!("1"), "{bucket}");
    assert_eq!(
        bucket["args"][8]["value"],
        json!("operator"),
        "the operator's reason still names the row: {bucket}"
    );
}

/// K2-18: the drive was paid after the tick's query found it read-only (status `read_only`, its
/// bucket writable): the unpaid hold is written only while the drive is still unpaid as the
/// transaction finds it, so the paid drive's bucket stays writable. Before, the hold was written
/// from the tick's read.
#[test]
fn k2_18_a_drive_paid_after_the_ticks_query_gets_no_unpaid_hold() {
    let mut a = answers(vec![due("read_only", false)]);
    // the transaction's check finds the drive active again: the payment came first
    a.insert(
        0,
        ("from drives where id = ? and status = 'read_only'", vec![]),
    );
    let (svc, _, sent) = scripted_sent(a);
    assert!(ready(read_only_lapsed(&svc, T)).is_ok());
    let sent = sent.lock().unwrap().clone();
    let checked = sent
        .iter()
        .any(|s| sql_of(s).contains("from drives where id = ? and status = 'read_only'"));
    assert!(
        checked,
        "the hold is checked against the drive as it is now"
    );
    assert!(
        !sent
            .iter()
            .any(|s| sql_of(s).starts_with("update buckets set")),
        "the paid drive's bucket stays writable"
    );
}

/// K2-18: a refresh read the drive unpaid past its grace, and a payment came before its write.
/// The drive's step is guarded by the period it read, and the bucket's unpaid hold goes in its
/// transaction, only with it: the paid drive stays writable. Before, the refresh wrote the bucket
/// read-only from its read, and a drive paid a moment ago lost its writes.
#[test]
fn k2_18_a_drive_paid_between_the_refreshs_read_and_its_write_stays_writable() {
    let mut a = key_answers("active", PERIOD);
    // the guarded step finds no row: the payment moved the period
    a.insert(0, ("update drives set status = 'read_only'", vec![]));
    let (svc, _, sent) = scripted_sent(a);
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/credentials", "{}"), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let sent = sent.lock().unwrap().clone();
    let step = sent
        .iter()
        .find(|s| sql_of(s).starts_with("update drives set status = 'read_only'"))
        .expect("the refresh tries the step");
    assert!(
        sql_of(step).contains("period_until = ?"),
        "guarded by the period it read: {step}"
    );
    assert_eq!(
        step["args"][1]["value"],
        json!(PERIOD.to_string()),
        "{step}"
    );
    assert!(
        !sent
            .iter()
            .any(|s| sql_of(s).starts_with("update buckets set")),
        "no unpaid hold for a paid drive"
    );
}

// ---- long-lived keys ---------------------------------------------------------------------------

/// [`rows_of`] with a block whose box key seals, the drive in `status` and paid until `period`.
fn key_answers(status: &str, period: i64) -> Vec<(&'static str, Vec<Row>)> {
    let key = BoxKey::generate();
    let mut a = rows_of("owner", false, status);
    for (needle, found) in a.iter_mut() {
        if *needle == "from blocks where id" {
            *found = vec![crate::control_tests::block_row(1, &key.public_b64(), None)];
        }
        if *needle == "from drives d" {
            for (col, v) in found[0].iter_mut() {
                if *col == "period_until" {
                    *v = json!(period);
                }
            }
        }
    }
    a
}

fn create_key(answers: Vec<(&'static str, Vec<Row>)>, perms: &str) -> (Response, Vec<String>) {
    let (svc, seen, _) = scripted_sent(answers);
    let body = json!({ "perms": perms }).to_string();
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/keys", &body), T));
    let written: Vec<String> = writes(&seen)
        .into_iter()
        .filter(|s| s.contains("into access_keys"))
        .collect();
    (r, written)
}

#[test]
fn a_read_only_drive_gets_no_long_lived_key_that_writes() {
    let paid = T + 30 * DAY;
    for (status, period) in [("read_only", paid), ("active", PERIOD)] {
        let (r, written) = create_key(key_answers(status, period), "rw");
        let out = body_of(&r);
        assert_eq!(r.status, 403, "{status}: {out}");
        assert_eq!(out["error"], "drive_read_only", "{status}: {out}");
        assert!(written.is_empty(), "{status}: {written:#?}");
        // reading is what a read-only drive does: a key that reads is still given
        let (r, written) = create_key(key_answers(status, period), "ro");
        assert_eq!(r.status, 201, "{status}: {}", body_of(&r));
        assert_eq!(written.len(), 1, "{status}");
    }
    let (r, _) = create_key(key_answers("active", paid), "rw");
    assert_eq!(r.status, 201, "a paid drive: {}", body_of(&r));
}

#[test]
fn a_drive_holds_a_bounded_number_of_long_lived_keys() {
    let count = |n: i64| ("from access_keys where bucket", vec![vec![("n", json!(n))]]);
    let mut a = key_answers("active", T + 30 * DAY);
    a.insert(0, count(KEYS_MAX));
    let (r, written) = create_key(a, "ro");
    let out = body_of(&r);
    assert_eq!(r.status, 409, "{out}");
    assert_eq!(out["error"], "too_many_keys", "{out}");
    assert!(written.is_empty(), "{written:#?}");
    let mut a = key_answers("active", T + 30 * DAY);
    a.insert(0, count(KEYS_MAX - 1));
    let (r, written) = create_key(a, "ro");
    assert_eq!(r.status, 201, "{}", body_of(&r));
    assert_eq!(written.len(), 1);
}

/// A key asked for by drive `d_x`'s device on a database answering `a`: the answer, whether the
/// insert was checked by `check` (a needle of its query), and what took effect.
fn key_with(a: Vec<(&'static str, Vec<Row>)>, check: &str) -> (Response, bool, Vec<String>) {
    let (svc, _, sent, committed) = scripted_failing(a, vec![]);
    let body = json!({ "perms": "rw" }).to_string();
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/keys", &body), T));
    let checked = sent
        .lock()
        .unwrap()
        .iter()
        .any(|s| sql_of(s).contains(check));
    let applied = committed.lock().unwrap().clone();
    (r, checked, applied)
}

/// ARCH27 K2-14: a long-lived key asked for by a device that a lockdown, a removal or a ban
/// revoked after the request's checks is not made: the insert holds only while the asking family
/// is still live. Before, the key was inserted unguarded and survived the lockdown for up to 366
/// days.
#[test]
fn k2_14_a_key_asked_by_a_device_revoked_meanwhile_is_not_made() {
    let guard = "from drive_tokens t join drives d on d.id = t.drive";
    let mut a = key_answers("active", T + 30 * DAY);
    a.insert(0, (guard, vec![]));
    let (r, checked, applied) = key_with(a, guard);
    assert_eq!(r.status, 401, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "credentials_revoked");
    assert!(checked, "the insert is checked as it commits");
    assert!(
        !applied.iter().any(|s| s.contains("into access_keys")),
        "no key made: {applied:#?}"
    );
}

/// ARCH27 K2-10, the token server's half: a long-lived key sealed to a block's box key that a
/// `block rekey` replaced after the read is not made (the fenced node holds the old key). Before,
/// it was inserted sealed to the old key, which the rekey never saw.
#[test]
fn k2_10_a_key_sealed_to_a_box_key_a_rekey_replaced_is_not_made() {
    let guard = "from blocks where id = ? and box_pubkey = ?";
    let mut a = key_answers("active", T + 30 * DAY);
    a.insert(0, (guard, vec![]));
    let (r, checked, applied) = key_with(a, guard);
    assert_eq!(r.status, 503, "{}", body_of(&r));
    assert!(
        checked,
        "the insert is checked against the block's key as it is now"
    );
    assert!(
        !applied.iter().any(|s| s.contains("into access_keys")),
        "no key made: {applied:#?}"
    );
}

/// TESTREVIEW27 (unpaid_tests.rs:142, ARCH27 K1-1): a refresh past the grace of a drive the
/// operator froze writes the unpaid hold beneath the operator's - the row keeps the operator's
/// reason. Before, it overwrote the reason with "unpaid", and a payment then lifted the freeze.
#[test]
fn k1_1_a_refresh_past_the_grace_keeps_an_operators_reason() {
    let mut a = key_answers("active", PERIOD);
    for (needle, rows) in a.iter_mut() {
        if *needle == "from buckets where name" {
            for (col, v) in rows[0].iter_mut() {
                match *col {
                    "read_only" => *v = json!(1),
                    "read_only_reason" => *v = json!("operator"),
                    _ => {}
                }
            }
        }
    }
    let (svc, _, sent) = scripted_sent(a);
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/credentials", "{}"), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let sent = sent.lock().unwrap().clone();
    let bucket = sent
        .iter()
        .find(|s| sql_of(s).starts_with("update buckets set"))
        .expect("the unpaid hold is written");
    assert_eq!(bucket["args"][2]["value"], json!("1"), "{bucket}");
    assert_eq!(bucket["args"][8]["value"], json!("operator"), "{bucket}");
}
