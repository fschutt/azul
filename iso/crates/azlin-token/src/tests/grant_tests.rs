//! A grant whose answer was lost is answered again: the lockdown, a pick-up's claim, a member's
//! family and a restore carry the client's idempotency key, write their grant and its kept
//! answer in one transaction, and the same request again gets the same grant (a family rotated
//! once more) instead of a second one or a revoked caller. The repeats themselves run on Turso's
//! SQL (`tests/repeats_sqlite_tests.rs`); what stays here is what a script shows as well: what a
//! request sends, and a failure that writes nothing.

use azlin_contract::IDEMPOTENCY_HEADER;
use azlin_proto::master::MasterKey;
use azlin_proto::rowsig::{self, FamilyRow};
use serde_json::{json, Value as J};

use crate::drives::pending_tests::{body_of, call, rows, T};
use crate::pool;
use crate::tests::{post, ready, service_on, Fail, Probe, Row, Scripted};
use crate::{token_hash, Request, Response};

/// The contract fixture's key.
pub(crate) const KEY: &str = "AAECAwQFBgcICQoLDA0ODw";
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

/// The kept answer the first try wrote, as the database answers its lookup.
pub(crate) fn kept_row(probe: &Probe) -> Row {
    let insert = statement(probe, "insert into idempotent_answers")
        .expect("the answer is kept with the grant");
    let a = &insert["args"];
    vec![("answer", plain(&a[3])), ("mac", plain(&a[4]))]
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

fn lockdown(key: &str) -> Request {
    keyed(call("POST", "/v1/drives/d_x/lockdown", "{}"), key)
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

// ---- the kept answers ----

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
