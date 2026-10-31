//! A grant whose answer was lost is answered again: the lockdown, a pick-up's claim, a member's
//! family and a restore carry the client's idempotency key, write their grant and its kept
//! answer in one transaction, and the same request again gets the same grant (a family rotated
//! once more) instead of a second one or a revoked caller.

use azlin_contract::{ALREADY_ANSWERED, IDEMPOTENCY_HEADER};
use azlin_proto::master::MasterKey;
use azlin_proto::rowsig::{self, FamilyRow};
use serde_json::{json, Value as J};

use crate::drives::pending_tests::{body_of, call, rows, T};
use crate::pool::{self, CLAIMS_MAX};
use crate::tests::{post, ready, service_on, Fail, Probe, Row, Scripted};
use crate::{token_hash, Request, Response};

/// The contract fixture's key; [`OTHER`] another one.
pub(crate) const KEY: &str = "AAECAwQFBgcICQoLDA0ODw";
const OTHER: &str = "DwwODQsKCQgHBgUEAwIBAA";
/// The first token of the pool drive whose claim ticket the pick-ups present.
const FIRST: &str = "dt_f_first.0.the-first-token-of-the-pool-drive";

pub(crate) type Answers = Vec<(&'static str, Vec<Row>)>;

fn master() -> MasterKey {
    MasterKey::new(0, [7; 32])
}

pub(crate) fn keyed(mut r: Request, key: &str) -> Request {
    r.headers.push((IDEMPOTENCY_HEADER.into(), key.into()));
    r
}

/// One request on a database answering `a` (`fault`: the statement that fails, and how), at
/// `now`: the answer and what the database was sent and kept.
pub(crate) fn run(
    a: Answers,
    fault: Option<(&'static str, Fail)>,
    req: Request,
    now: i64,
) -> (Response, Probe) {
    let mut db = Scripted::new(a);
    if let Some((prefix, how)) = fault {
        db = db.fail_with(prefix, 1, how);
    }
    let probe = db.probe();
    let r = ready(service_on(db).handle(req, now));
    (r, probe)
}

/// A typed Hrana argument as the plain JSON value a scripted row holds.
pub(crate) fn plain(v: &J) -> J {
    match v["type"].as_str() {
        Some("integer") => json!(v["value"].as_str().and_then(|n| n.parse::<i64>().ok())),
        Some("text") => v["value"].clone(),
        _ => J::Null,
    }
}

/// The first statement sent whose SQL starts with `prefix`.
pub(crate) fn statement(probe: &Probe, prefix: &str) -> Option<J> {
    probe
        .sent()
        .into_iter()
        .find(|s| s["sql"].as_str().is_some_and(|q| q.starts_with(prefix)))
}

pub(crate) fn wrote(probe: &Probe, needle: &str) -> bool {
    probe.applied().iter().any(|s| s.contains(needle))
}

pub(crate) fn sent_any(probe: &Probe, needle: &str) -> bool {
    probe.seen().iter().any(|s| s.contains(needle))
}

/// The kept answer the first try wrote, as the database answers its lookup.
pub(crate) fn kept_row(probe: &Probe) -> Row {
    let insert = statement(probe, "insert into idempotent_answers")
        .expect("the answer is kept with the grant");
    let a = &insert["args"];
    vec![("answer", plain(&a[3])), ("mac", plain(&a[4]))]
}

/// The kept answer as a repeat moved it to its family's new generation.
pub(crate) fn rekept_row(probe: &Probe) -> Row {
    let update = statement(probe, "update idempotent_answers set answer")
        .expect("the repeat keeps its new answer");
    let a = &update["args"];
    vec![("answer", plain(&a[0])), ("mac", plain(&a[1]))]
}

/// The family the first try inserted (`rowsig::family_insert`'s columns), as stored.
pub(crate) fn family_of_insert(probe: &Probe) -> FamilyRow {
    let insert = statement(probe, "insert into drive_tokens").expect("a family was made");
    let a = &insert["args"];
    let text = |i: usize| plain(&a[i]).as_str().unwrap_or_default().to_string();
    let int = |i: usize| plain(&a[i]).as_i64();
    FamilyRow {
        family: text(0),
        drive: text(1),
        member: text(2),
        current_hash: text(3),
        generation: int(4).unwrap_or(0),
        used_hashes: text(5),
        created_at: int(6).unwrap_or(0),
        last_used_at: int(7),
        revoked_at: int(8),
        current_used: int(10).is_none_or(|v| v != 0),
    }
}

/// The family as a rotation of `before` that `probe` saw left it.
pub(crate) fn family_after_rotation(probe: &Probe, before: &FamilyRow) -> FamilyRow {
    let update = statement(probe, "update drive_tokens set current_hash").expect("rotated");
    let a = &update["args"];
    FamilyRow {
        current_hash: plain(&a[0]).as_str().unwrap_or_default().to_string(),
        generation: plain(&a[1]).as_i64().unwrap_or(-1),
        used_hashes: plain(&a[2]).as_str().unwrap_or_default().to_string(),
        last_used_at: plain(&a[3]).as_i64(),
        current_used: plain(&a[5]).as_i64() != Some(0),
        ..before.clone()
    }
}

/// `f` as a `drive_tokens` row, MAC'd as the server does.
pub(crate) fn family_row(f: &FamilyRow) -> Row {
    let mac = rowsig::row_mac(&master(), &rowsig::family_msg(f));
    vec![
        ("family", json!(f.family)),
        ("drive", json!(f.drive)),
        ("member", json!(f.member)),
        ("current_hash", json!(f.current_hash)),
        ("generation", json!(f.generation)),
        ("used_hashes", json!(f.used_hashes)),
        ("created_at", json!(f.created_at)),
        ("last_used_at", json!(f.last_used_at)),
        ("revoked_at", json!(f.revoked_at)),
        ("current_used", json!(i64::from(f.current_used))),
        ("mac", json!(mac)),
    ]
}

/// `a` after a first try: its kept answer `kept`, and the family it granted `granted`.
pub(crate) fn after_first(mut a: Answers, kept: Row, granted: &FamilyRow) -> Answers {
    a.insert(0, ("from idempotent_answers where", vec![kept]));
    a.insert(
        0,
        (
            "from drive_tokens where drive = ? and family",
            vec![family_row(granted)],
        ),
    );
    a
}

/// The family a drive token names.
pub(crate) fn family_in(token: &str) -> &str {
    token
        .strip_prefix("dt_")
        .and_then(|t| t.split('.').next())
        .unwrap_or_default()
}

pub(crate) fn generation_in(token: &str) -> i64 {
    token
        .split('.')
        .nth(1)
        .and_then(|g| g.parse().ok())
        .unwrap_or(-1)
}

// ---- the lockdown from a device ----

/// The asking family `f_p` of [`rows`], revoked by a lockdown at `at`.
fn revoked_caller(mut a: Answers, at: i64) -> Answers {
    for (needle, found) in a.iter_mut() {
        if *needle == "from drive_tokens where family" {
            for (col, value) in found[0].iter_mut() {
                if *col == "revoked_at" {
                    *value = json!(at);
                }
            }
        }
    }
    a
}

fn lockdown(key: &str) -> Request {
    keyed(call("POST", "/v1/drives/d_x/lockdown", "{}"), key)
}

#[test]
fn a_lockdown_whose_writes_fail_after_the_revocation_answers_the_same_device_again() {
    // the revocation stands, a write after it fails: the device holds only its revoked token
    let (r, first) = run(
        rows("owner", false),
        Some(("update buckets", Fail::Stmt)),
        lockdown(KEY),
        T,
    );
    assert_eq!(r.status, 503, "{}", body_of(&r));
    assert!(
        wrote(&first, "revoked_reason"),
        "the lockdown revoked the families"
    );
    assert!(
        wrote(&first, "insert into idempotent_answers"),
        "the revocation is written with the answer it owes: {:#?}",
        first.applied()
    );
    let granted = family_of_insert(&first);
    assert!(!granted.current_used, "{granted:?}");
    // the same device asks again with its revoked token and the same key
    let a = after_first(
        revoked_caller(rows("owner", false), T),
        kept_row(&first),
        &granted,
    );
    let (r, again) = run(a, None, lockdown(KEY), T + 60);
    let body = body_of(&r);
    assert_eq!(r.status, 200, "{body}");
    let token = body["drive_token"].as_str().unwrap_or_default();
    assert_eq!(
        family_in(token),
        granted.family,
        "the grant of the first try: {body}"
    );
    assert_eq!(generation_in(token), 1, "rotated once more: {body}");
    assert!(
        body["credentials"]["access_key_id"].is_string(),
        "a whole grant: {body}"
    );
    assert!(
        !sent_any(&again, "insert into drive_tokens"),
        "no second family"
    );
    assert!(
        sent_any(&again, "update buckets"),
        "the writes after the revocation are done now: {:#?}",
        again.seen()
    );
}

#[test]
fn a_lockdown_whose_transaction_fails_revokes_nobody_and_makes_no_family() {
    for (prefix, how) in [
        ("insert into lockdown_log", Fail::Stmt),
        ("update drives set lockdown_at", Fail::Transport),
    ] {
        let (r, probe) = run(rows("owner", false), Some((prefix, how)), lockdown(KEY), T);
        assert_eq!(r.status, 503, "{prefix}: {}", body_of(&r));
        assert!(
            !wrote(&probe, "revoked_reason"),
            "{prefix}: {:#?}",
            probe.applied()
        );
        assert!(
            !wrote(&probe, "insert into drive_tokens"),
            "{prefix}: {:#?}",
            probe.applied()
        );
    }
}

#[test]
fn a_lockdown_asked_again_after_its_grant_was_used_is_refused() {
    let (_, first) = run(
        rows("owner", false),
        Some(("update buckets", Fail::Stmt)),
        lockdown(KEY),
        T,
    );
    let granted = family_of_insert(&first);
    // its token presented, or refreshed (its next one not presented yet)
    let used = FamilyRow {
        current_used: true,
        ..granted.clone()
    };
    let refreshed = FamilyRow {
        generation: 1,
        current_hash: token_hash("dt_f.1.refreshed"),
        used_hashes: granted.current_hash.clone(),
        ..granted.clone()
    };
    for family in [used, refreshed] {
        let a = after_first(
            revoked_caller(rows("owner", false), T),
            kept_row(&first),
            &family,
        );
        let (r, again) = run(a, None, lockdown(KEY), T + 60);
        assert_eq!(r.status, 409, "{family:?}: {}", body_of(&r));
        assert_eq!(body_of(&r)["error"], ALREADY_ANSWERED);
        assert!(
            !sent_any(&again, "update drive_tokens set current_hash"),
            "nothing rotated"
        );
    }
}

#[test]
fn a_lockdown_asked_again_ten_minutes_later_or_with_another_key_grants_nothing() {
    let (_, first) = run(
        rows("owner", false),
        Some(("update buckets", Fail::Stmt)),
        lockdown(KEY),
        T,
    );
    let granted = family_of_insert(&first);
    let cases = [(KEY, T + 601, 401), (OTHER, T + 60, 401)];
    for (key, at, status) in cases {
        let a = after_first(
            revoked_caller(rows("owner", false), T),
            kept_row(&first),
            &granted,
        );
        let (r, again) = run(a, None, lockdown(key), at);
        assert_eq!(r.status, status, "{key} at +{}: {}", at - T, body_of(&r));
        assert!(
            !sent_any(&again, "update drive_tokens set current_hash"),
            "{key}"
        );
        assert!(!sent_any(&again, "insert into drive_tokens"), "{key}");
    }
}

/// TESTREVIEW27 (grant_tests.rs:302): a kept answer is never given to another caller under the
/// same key - another device's family asking with the first's key looks up its own caller's
/// answer (none), and the first's, were it handed back, does not verify as this caller's: no
/// token family of the first is rotated for it.
#[test]
fn a_kept_answer_is_never_given_to_another_caller_with_the_same_key() {
    let (_, first) = run(
        rows("owner", false),
        Some(("update buckets", Fail::Stmt)),
        lockdown(KEY),
        T,
    );
    let granted = family_of_insert(&first);
    let a = after_first(
        revoked_caller(rows("owner", false), T),
        kept_row(&first),
        &granted,
    );
    let mut req = lockdown(KEY);
    for (name, value) in req.headers.iter_mut() {
        if name.eq_ignore_ascii_case("authorization") {
            *value = "Bearer dt_f_q.0.another-device-token".into();
        }
    }
    let (r, again) = run(a, None, req, T + 60);
    assert_ne!(r.status, 200, "{}", body_of(&r));
    assert!(!sent_any(&again, "update drive_tokens set current_hash"));
    let lookup = statement(&again, "select answer, mac from idempotent_answers")
        .expect("the kept answer is looked up");
    let theirs = azlin_proto::hex(&azlin_proto::sha256(b"family:f_q"));
    assert_eq!(
        plain(&lookup["args"][2]),
        json!(theirs),
        "this caller's: {lookup}"
    );
}

#[test]
fn a_kept_answer_a_database_writer_planted_grants_nothing() {
    let (_, first) = run(
        rows("owner", false),
        Some(("update buckets", Fail::Stmt)),
        lockdown(KEY),
        T,
    );
    let granted = family_of_insert(&first);
    let mut kept = kept_row(&first);
    kept[1].1 = json!(format!("g0:{}", "00".repeat(32)));
    let a = after_first(revoked_caller(rows("owner", false), T), kept, &granted);
    let (r, again) = run(a, None, lockdown(KEY), T + 60);
    assert_eq!(r.status, 401, "{}", body_of(&r));
    assert!(!sent_any(&again, "update drive_tokens set current_hash"));
}

#[test]
fn a_key_that_does_not_read_is_refused_before_anything_is_written() {
    let (r, probe) = run(rows("owner", false), None, lockdown("not a key"), T);
    assert_eq!(r.status, 400, "{}", body_of(&r));
    let writes: Vec<String> = probe
        .applied()
        .into_iter()
        .filter(|s| {
            ["insert", "update", "delete", "create"]
                .iter()
                .any(|w| s.starts_with(w))
        })
        .collect();
    assert!(writes.is_empty(), "{writes:#?}");
}

/// An app names every grant: one that says who it is (`x-azlin-client`) and sends a grant
/// without its key is refused before anything is written, so no retry of it can grant twice.
/// A caller that is no app (an operator's tool) is answered as before.
#[test]
fn an_app_s_grant_without_its_key_is_refused_before_anything_is_written() {
    let mut unnamed = call("POST", "/v1/drives/d_x/lockdown", "{}");
    let hello = format!(
        "azdrive/0.3.0; contract={}",
        azlin_contract::CONTRACT_VERSION
    );
    unnamed
        .headers
        .push((azlin_contract::CLIENT_HEADER.into(), hello));
    let (r, probe) = run(rows("owner", false), None, unnamed, T);
    assert_eq!(r.status, 400, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], azlin_contract::IDEMPOTENCY_REQUIRED);
    let writes: Vec<String> = probe
        .applied()
        .into_iter()
        .filter(|s| {
            ["insert", "update", "delete", "create"]
                .iter()
                .any(|w| s.starts_with(w))
        })
        .collect();
    assert!(writes.is_empty(), "{writes:#?}");
    let (tool, _) = run(
        rows("owner", false),
        None,
        call("POST", "/v1/drives/d_x/lockdown", "{}"),
        T,
    );
    assert_ne!(tool.status, 400, "{}", body_of(&tool));
}

// ---- a pick-up's claim ----

/// Drive `d_x` with its claims row: `claims` taken, its window open for another day.
fn claim_rows(claims: i64) -> Answers {
    let hash = token_hash(&pool::claim_ticket(FIRST));
    let mac = rowsig::row_mac(&master(), &rowsig::claim_msg("d_x", &hash));
    let row: Row = vec![
        ("drive", json!("d_x")),
        ("ticket_hash", json!(hash)),
        ("claims", json!(claims)),
        ("until", json!(T + 86_400)),
        ("mac", json!(mac)),
    ];
    let mut a = rows("owner", false);
    a.insert(0, ("from drive_claims where drive", vec![row]));
    a
}

fn claim(key: &str) -> Request {
    let body = json!({ "ticket": pool::claim_ticket(FIRST) }).to_string();
    keyed(post("/v1/drives/d_x/claim", &body), key)
}

#[test]
fn a_claim_whose_family_cannot_be_made_counts_no_pick_up() {
    for how in [Fail::Stmt, Fail::Transport] {
        let (r, probe) = run(
            claim_rows(0),
            Some(("insert into drive_tokens", how)),
            claim(KEY),
            T,
        );
        assert_eq!(r.status, 503, "{how:?}: {}", body_of(&r));
        assert!(
            !wrote(&probe, "claims = claims + 1"),
            "{how:?}: {:#?}",
            probe.applied()
        );
        assert!(!wrote(&probe, "insert into lockdown_log"), "{how:?}");
    }
}

#[test]
fn a_claim_whose_answer_was_lost_is_one_pick_up_however_often_it_is_asked_again() {
    let (r, first) = run(
        claim_rows(0),
        Some(("insert into drive_tokens", Fail::LostAnswer)),
        claim(KEY),
        T,
    );
    assert_eq!(r.status, 503, "{}", body_of(&r));
    assert!(
        wrote(&first, "claims = claims + 1"),
        "the first try was written whole"
    );
    let mut granted = family_of_insert(&first);
    let mut kept = kept_row(&first);
    for n in 1..=2 {
        let a = after_first(claim_rows(1), kept, &granted);
        let (r, again) = run(a, None, claim(KEY), T + 5 * n);
        let body = body_of(&r);
        assert_eq!(r.status, 201, "repeat {n}: {body}");
        assert_eq!(
            body["member"], "pickup-1",
            "the first pick-up's member: {body}"
        );
        assert_eq!(
            body["claims_left"],
            CLAIMS_MAX - 1,
            "one pick-up counted: {body}"
        );
        let token = body["drive_token"].as_str().unwrap_or_default();
        assert_eq!(family_in(token), granted.family, "repeat {n}: {body}");
        assert_eq!(generation_in(token), n, "repeat {n}: {body}");
        assert!(
            !sent_any(&again, "claims = claims + 1"),
            "repeat {n} counted again"
        );
        assert!(
            !sent_any(&again, "insert into drive_tokens"),
            "repeat {n}: a second family"
        );
        granted = family_after_rotation(&again, &granted);
        kept = rekept_row(&again);
    }
}

#[test]
fn the_last_pick_up_whose_answer_was_lost_is_answered_although_none_is_left() {
    let fault = Some(("insert into drive_tokens", Fail::LostAnswer));
    let (_, first) = run(claim_rows(CLAIMS_MAX - 1), fault, claim(KEY), T);
    let granted = family_of_insert(&first);
    let a = after_first(claim_rows(CLAIMS_MAX), kept_row(&first), &granted);
    let (r, _) = run(a, None, claim(KEY), T + 5);
    let body = body_of(&r);
    assert_eq!(r.status, 201, "{body}");
    assert_eq!(body["claims_left"], 0, "{body}");
}

#[test]
fn a_claim_is_counted_with_its_family_and_its_log_in_one_transaction() {
    let (r, probe) = run(claim_rows(0), None, claim(KEY), T);
    assert_eq!(r.status, 201, "{}", body_of(&r));
    let seen = probe.seen();
    let at = |needle: &str| seen.iter().position(|s| s.contains(needle));
    let (begin, commit) = (at("BEGIN"), at("COMMIT"));
    for needle in [
        "claims = claims + 1",
        "insert into drive_tokens",
        "insert into lockdown_log",
    ] {
        let i = at(needle);
        assert!(
            begin < i && i < commit && begin.is_some(),
            "{needle} inside the transaction: {seen:#?}"
        );
    }
}

// ---- a member's family, a restore ----

fn add_member(key: &str) -> Request {
    keyed(
        call("POST", "/v1/drives/d_x/members", r#"{"member": "laptop"}"#),
        key,
    )
}

#[test]
fn a_member_whose_answer_was_lost_is_the_same_member_when_asked_again() {
    let fault = Some(("insert into drive_tokens", Fail::LostAnswer));
    let (r, first) = run(rows("owner", false), fault, add_member(KEY), T);
    assert_eq!(r.status, 503, "{}", body_of(&r));
    let granted = family_of_insert(&first);
    let a = after_first(rows("owner", false), kept_row(&first), &granted);
    let (r, again) = run(a, None, add_member(KEY), T + 5);
    let body = body_of(&r);
    assert_eq!(r.status, 201, "{body}");
    assert_eq!(body["member"], "laptop", "{body}");
    let token = body["drive_token"].as_str().unwrap_or_default();
    assert_eq!(family_in(token), granted.family, "{body}");
    assert!(
        !sent_any(&again, "insert into drive_tokens"),
        "no second device"
    );
}

fn restore(key: &str) -> Request {
    let body = json!({"prefix": "docs/", "as_of": T - 3600}).to_string();
    keyed(call("POST", "/v1/drives/d_x/restore", &body), key)
}

#[test]
fn a_restore_whose_answer_was_lost_is_queued_once() {
    let fault = Some(("insert into restore_requests", Fail::LostAnswer));
    let (r, first) = run(rows("owner", false), fault, restore(KEY), T);
    assert_eq!(r.status, 503, "{}", body_of(&r));
    let queued = statement(&first, "insert into restore_requests").expect("queued");
    let id = plain(&queued["args"][0]);
    let mut a = rows("owner", false);
    a.insert(0, ("from idempotent_answers where", vec![kept_row(&first)]));
    let (r, again) = run(a, None, restore(KEY), T + 5);
    let body = body_of(&r);
    assert_eq!(r.status, 202, "{body}");
    assert_eq!(body["request_id"], id, "the same request: {body}");
    assert!(
        !sent_any(&again, "insert into restore_requests"),
        "queued once"
    );
}

#[test]
fn kept_answers_go_after_their_30_days() {
    let now = 1_791_590_400;
    let gone = crate::retention(now)
        .into_iter()
        .find(|s| {
            s.sql
                .starts_with("delete from idempotent_answers where day < ?")
        })
        .expect("a retention rule for the kept answers");
    assert_eq!(
        gone.args[0],
        azlin_proto::hrana::Value::Integer(now.div_euclid(86_400) - 30)
    );
    let schema = crate::SCHEMA_SQL;
    assert!(
        schema.contains("create table if not exists idempotent_answers"),
        "the table is in the schema"
    );
}
