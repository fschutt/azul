//! A prepay's period tokens come one month at a time (the k-th from its approval plus k times 30
//! days), so a refund stops the months not issued yet; the answer names the next one, an early
//! ask is refused `not_due` with nothing signed or counted. The keys name every tier a checkout
//! still has months of, and an issue's answer is kept for as long as its tokens can be redeemed.

use super::*;
use azlin_contract::{IssueAnswer, IssueRefusal, IssueSchedule, Rfc3339, INSTALMENT_SECS};
use azlin_proto::hrana::Client;
use serde_json::{json, Value as J};

use crate::grant_tests::statement;
use crate::tests::{post, ready, Probe, Row, Scripted};

const T: i64 = 1_791_255_600; // 2026-10-06
const DAY: i64 = 86_400;

/// One issuer key for every test here: generating an RSA key is slow.
fn issuer() -> &'static Issuer {
    static ISSUER: std::sync::OnceLock<Issuer> = std::sync::OnceLock::new();
    ISSUER.get_or_init(|| Issuer::generate_dev().expect("an issuer key"))
}

/// A server holding the issuer key of 100GB/2026 and of the retired 6TB/2026, on a database
/// answering `answers`.
fn server(mut answers: Vec<(&'static str, Vec<Row>)>) -> (Service<Scripted>, Probe) {
    answers.push(crate::control_tests::generations());
    let cfg = crate::tests::service(false).config();
    let pem = issuer().to_pem().expect("pem");
    let db = Scripted::new(answers);
    let probe = db.probe();
    let svc = Service::new(Client::new(db, "http://127.0.0.1:1", None), cfg);
    // held already: a real server takes no key as short as the tests' from its settings
    for id in ["100GB/2026", "6TB/2026"] {
        let key = Issuer::from_pem(&pem).expect("the key again");
        svc.state.lock().unwrap().issuer_keys.insert(id.into(), key);
    }
    (svc, probe)
}

/// Checkout `ck_1` of `months` approved at `T`, `issued` of them signed, as `status`.
fn checkout(key_hash: &str, months: i64, issued: i64, status: &str) -> (&'static str, Vec<Row>) {
    let row: Row = vec![
        ("status", json!(status)),
        ("tier", json!("100GB")),
        ("months", json!(months)),
        ("tokens_issued", json!(issued)),
        ("mandate_ref", json!(null)),
        ("issue_key_hash", json!(key_hash)),
        ("approved_at", json!(T)),
        ("created_at", json!(T - 600)),
    ];
    ("from checkouts where id", vec![row])
}

fn blinded(n: usize) -> Vec<String> {
    let pem = issuer().public_pem().expect("pem");
    (0..n)
        .map(|_| client_blind(&pem, "100GB", 2026).expect("blinds").1)
        .collect()
}

fn issue(key: &str, blinded: &[String]) -> Request {
    let body = json!({"checkout_id": "ck_1", "issue_key": key, "key_id": "100GB/2026", "blinded": blinded});
    post("/v1/tokens/issue", &body.to_string())
}

fn body_of(r: &Response) -> J {
    serde_json::from_slice(&r.body).unwrap_or_default()
}

fn counted(probe: &Probe) -> bool {
    probe
        .seen()
        .iter()
        .any(|s| s.contains("set tokens_issued = ?"))
}

#[test]
fn the_first_month_of_a_prepay_is_issued_at_once_and_the_answer_names_the_next() {
    let (key, hash) = crate::payments::new_issue_key();
    let (svc, probe) = server(vec![checkout(&hash, 12, 0, "approved")]);
    let r = ready(svc.handle(issue(&key, &blinded(1)), T + 60));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let answer: IssueAnswer = serde_json::from_value(body_of(&r)).expect("the contract's answer");
    assert_eq!(answer.blind_signatures.len(), 1);
    assert_eq!(
        answer.schedule,
        IssueSchedule {
            months: 12,
            issued: 1,
            next_issue_at: Some(Rfc3339::from_unix(T + INSTALMENT_SECS)),
        }
    );
    assert!(counted(&probe));
}

#[test]
fn a_month_asked_for_before_its_instalment_is_due_is_not_due_and_nothing_is_signed_or_counted() {
    let (key, hash) = crate::payments::new_issue_key();
    // the second month, a day early
    let (svc, probe) = server(vec![checkout(&hash, 12, 1, "approved")]);
    let r = ready(svc.handle(issue(&key, &blinded(1)), T + 29 * DAY));
    assert_eq!(r.status, 409, "{}", body_of(&r));
    let refusal: IssueRefusal =
        serde_json::from_value(body_of(&r)).expect("the contract's refusal");
    assert_eq!(
        refusal,
        IssueRefusal::NotDue {
            schedule: IssueSchedule {
                months: 12,
                issued: 1,
                next_issue_at: Some(Rfc3339::from_unix(T + INSTALMENT_SECS)),
            }
        }
    );
    assert!(!refusal.is_final(), "asked again when it is due");
    assert!(!counted(&probe), "nothing counted");
    // the whole prepay at once: only the first month is due
    let (svc, probe) = server(vec![checkout(&hash, 12, 0, "approved")]);
    let r = ready(svc.handle(issue(&key, &blinded(3)), T + 60));
    assert_eq!(
        (r.status, body_of(&r)["error"].as_str()),
        (409, Some("not_due"))
    );
    assert!(!counted(&probe));
}

#[test]
fn the_next_month_is_issued_once_its_instalment_is_due_and_the_count_holds_to_the_schedule() {
    let (key, hash) = crate::payments::new_issue_key();
    let (svc, probe) = server(vec![checkout(&hash, 12, 1, "approved")]);
    let r = ready(svc.handle(issue(&key, &blinded(1)), T + INSTALMENT_SECS));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let answer: IssueAnswer = serde_json::from_value(body_of(&r)).expect("the contract's answer");
    assert_eq!(answer.schedule.issued, 2);
    assert_eq!(
        answer.schedule.next_issue_at,
        Some(Rfc3339::from_unix(T + 2 * INSTALMENT_SECS))
    );
    // the count's guard is the instalments due, not the months paid: two requests at once never
    // sign a month early
    let count = statement(&probe, "update checkouts set tokens_issued").expect("counted");
    let sql = count["sql"].as_str().unwrap_or_default();
    assert!(sql.ends_with("tokens_issued <= ? and ? <= ?"), "{sql}");
    assert_eq!(count["args"][4]["value"], json!("2"), "{count}");
}

#[test]
fn a_prepay_whose_payment_went_back_after_its_approval_issues_no_more_months() {
    let (key, hash) = crate::payments::new_issue_key();
    let (svc, probe) = server(vec![checkout(&hash, 12, 1, "reversed")]);
    let r = ready(svc.handle(issue(&key, &blinded(1)), T + INSTALMENT_SECS));
    let refusal: IssueRefusal =
        serde_json::from_value(body_of(&r)).expect("the contract's refusal");
    assert_eq!((r.status, refusal.clone()), (409, IssueRefusal::NotPaid));
    assert!(refusal.is_final());
    assert!(!counted(&probe));
}

#[test]
fn the_keys_name_every_tier_a_checkout_still_has_months_of() {
    // 6TB is in no ladder any more; a prepay of it still has months to issue
    let owed: Row = vec![("tier", json!("6TB"))];
    let (svc, _) = server(vec![("distinct tier from checkouts", vec![owed])]);
    let r = ready(svc.handle(
        Request {
            method: "GET".into(),
            ..post("/v1/tokens/keys", "")
        },
        T,
    ));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let keys = body_of(&r)["keys"].clone();
    let named: Vec<&str> = keys
        .as_array()
        .map(|a| a.iter().filter_map(|k| k["key_id"].as_str()).collect())
        .unwrap_or_default();
    assert!(named.contains(&"6TB/2026"), "{keys}");
}

/// REVIEW28 T1-2: `GET /v1/tokens/keys` is open to anyone, and each request scanned `checkouts`
/// and wrote one `issuer_keys` row per listed tier. The owed tiers are read once a minute per
/// isolate and each key is written once per isolate: five reads in a row cost one scan and one
/// write per tier, a read a minute later scans again and writes nothing.
#[test]
fn t1_2_the_keys_route_writes_each_key_once_and_scans_the_checkouts_once() {
    let owed: Row = vec![("tier", json!("6TB"))];
    let (svc, probe) = server(vec![("distinct tier from checkouts", vec![owed])]);
    let ask = |at: i64| {
        ready(svc.handle(
            Request {
                method: "GET".into(),
                ..post("/v1/tokens/keys", "")
            },
            at,
        ))
    };
    let first = ask(T);
    assert_eq!(first.status, 200, "{}", body_of(&first));
    let listed = body_of(&first)["keys"].as_array().map_or(0, Vec::len);
    assert!(listed >= 1, "the owed tier is listed: {}", body_of(&first));
    for i in 1..5 {
        let r = ask(T + i);
        assert_eq!(body_of(&r), body_of(&first), "the same list, read {i}");
    }
    let count = |needle: &str, starts: bool| {
        probe
            .seen()
            .iter()
            .filter(|s| {
                if starts {
                    s.starts_with(needle)
                } else {
                    s.contains(needle)
                }
            })
            .count()
    };
    let writes = "insert or replace into issuer_keys";
    assert_eq!(count(writes, true), listed, "each key written once");
    assert_eq!(count("distinct tier from checkouts", false), 1, "one scan");
    // a minute later: the owed tiers are read again, the keys are not written again
    let r = ask(T + 61);
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(count("distinct tier from checkouts", false), 2);
    assert_eq!(count(writes, true), listed, "nothing written again");
}

#[test]
fn an_issue_answer_is_kept_for_as_long_as_its_tokens_can_be_redeemed() {
    // the app was not started for 31 days after its answer was lost: the answer is still there
    let (svc, probe) = server(vec![]);
    ready(purge_issues(&svc, T + 31 * DAY));
    let purge = statement(&probe, "delete from token_issues").expect("the purge");
    let cutoff: i64 = purge["args"][0]["value"]
        .as_str()
        .and_then(|v| v.parse().ok())
        .expect("a day");
    // the purge runs 31 days after the answer: that answer stays, and every answer stays for
    // the years its tokens are valid, counted from the purge's day
    let today = (T + 31 * DAY).div_euclid(DAY);
    assert!(
        cutoff <= T.div_euclid(DAY),
        "the answer of 31 days ago is purged"
    );
    assert!(
        cutoff <= today - TOKEN_VALID_YEARS * 365,
        "kept {} days, not as long as its tokens",
        today - cutoff
    );
}

/// R1: a monthly plan paid up waits for its next payment (`not_due` with the schedule), so the
/// app keeps its issue key and asks again; one whose plan ended has every month issued.
#[test]
fn a_running_monthly_plan_paid_up_is_not_due_and_an_ended_one_is_complete() {
    let (key, hash) = crate::payments::new_issue_key();
    let plan = |ended: Option<i64>| {
        let (sql, mut rows) = checkout(&hash, 2, 2, "approved");
        rows[0].push(("recurring", json!(1)));
        rows[0].push(("recurring_ended", json!(ended)));
        (sql, rows)
    };
    let now = T + 40 * DAY;
    let (svc, probe) = server(vec![plan(None)]);
    let r = ready(svc.handle(issue(&key, &blinded(1)), now));
    assert_eq!(r.status, 409, "{}", body_of(&r));
    let refusal: IssueRefusal =
        serde_json::from_value(body_of(&r)).expect("the contract's refusal");
    assert_eq!(
        refusal,
        IssueRefusal::NotDue {
            schedule: IssueSchedule::recurring_at(2, 2, T, now)
        }
    );
    assert!(!refusal.is_final(), "the plan's key is kept");
    assert!(!counted(&probe));
    let (svc, _) = server(vec![plan(Some(T + 35 * DAY))]);
    let r = ready(svc.handle(issue(&key, &blinded(1)), now));
    assert_eq!(
        (r.status, body_of(&r)["error"].as_str()),
        (409, Some("already_issued"))
    );
}

/// The last month a running plan paid is answered with the plan's next payment as its next
/// month: never a schedule that reads complete.
#[test]
fn the_last_paid_month_of_a_running_plan_names_the_next_payment() {
    let (key, hash) = crate::payments::new_issue_key();
    let (sql, mut rows) = checkout(&hash, 2, 1, "approved");
    rows[0].push(("recurring", json!(1)));
    rows[0].push(("recurring_ended", json!(null)));
    let (svc, _) = server(vec![(sql, rows)]);
    let now = T + INSTALMENT_SECS;
    let r = ready(svc.handle(issue(&key, &blinded(1)), now));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let answer: IssueAnswer = serde_json::from_value(body_of(&r)).expect("the contract's answer");
    assert_eq!(answer.schedule, IssueSchedule::recurring_at(2, 2, T, now));
    assert!(!answer.schedule.is_complete());
}

#[test]
fn a_stopped_mandate_gets_no_more_period_tokens_and_nothing_is_counted() {
    let (key, hash) = crate::payments::new_issue_key();
    let on_mandate = || {
        let (needle, mut rows) = checkout(&hash, 12, 0, "approved");
        for (column, value) in rows[0].iter_mut() {
            if *column == "mandate_ref" {
                *value = json!("MD1");
            }
        }
        (needle, rows)
    };
    let stopped = (
        "select 1 as stopped from payment_events",
        vec![vec![("stopped", json!(1))]],
    );
    let (svc, probe) = server(vec![on_mandate(), stopped]);
    let r = ready(svc.handle(issue(&key, &blinded(1)), T + 60));
    let refusal: IssueRefusal =
        serde_json::from_value(body_of(&r)).expect("the contract's refusal");
    assert_eq!((r.status, refusal), (409, IssueRefusal::MandateStopped));
    assert!(!counted(&probe), "nothing counted");
    // the same checkout on a mandate that runs gets its month
    let (svc, probe) = server(vec![on_mandate()]);
    let r = ready(svc.handle(issue(&key, &blinded(1)), T + 60));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert!(counted(&probe));
}
