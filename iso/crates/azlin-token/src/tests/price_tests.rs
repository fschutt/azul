//! The token server sells only from the operator's signed ladder: an unsigned row sells nothing,
//! a checkout records the version it bought from and a renewal keeps that price, a tier whose
//! full quota no longer fits is closed with a waitlist, and the growth alert reaches the
//! capacity status.

use azlin_proto::placement::map::{ClusterMap, Dc, Disk, DiskState, Rule, Server};
use azlin_proto::placement::sign::MapKey;
use azlin_proto::prices::{self, Ladder, TierPrice};
use serde_json::{json, Value};

use crate::drives::pending_tests::body_of;
use crate::tests::{post, ready, scripted_sent, Row, Scripted};
use crate::{tiers, PriceConfig, Request, Service};

pub(crate) const T0: i64 = 1_791_255_600; // 2026-10-06T03:00:00Z
const TB: u64 = 1_000_000_000_000;

/// The operator's key of these tests (a fixed seed: every helper signs with the same one).
pub(crate) fn operator_key() -> MapKey {
    MapKey::from_seed(0, [9; 32])
}

/// What the server is told: the operator key's anchor and the cluster.
pub(crate) fn prices_cfg() -> PriceConfig {
    PriceConfig {
        map_keys: vec![operator_key().anchor()],
        cluster: "eu1".into(),
    }
}

/// The user's ladder of 2026-10-15 as signed version `version`, sold from `from`.
pub(crate) fn decided(version: u64, from: i64) -> Ladder {
    let mut l = prices::seed("decided").expect("the decided seed");
    l.version = version;
    l.active_from = Some(from);
    l
}

pub(crate) fn with_price(mut l: Ladder, tier: &str, month: i64, year: i64) -> Ladder {
    if let Some(t) = l.tiers.iter_mut().find(|t| t.id == tier) {
        t.prices.insert(
            "EUR".into(),
            TierPrice {
                month_cents: month,
                year_cents: year,
            },
        );
    }
    l
}

fn ladder_row(l: &Ladder, signed: bool) -> Row {
    let r = prices::sign_ladder(&operator_key(), l, 0).expect("signs");
    let (gen, sig) = if signed {
        (json!(r.key_gen), json!(r.sig))
    } else {
        (Value::Null, Value::Null)
    };
    vec![
        ("version", json!(r.version)),
        ("body", json!(r.body)),
        ("hash", json!(r.hash)),
        ("key_gen", gen),
        ("sig", sig),
        ("created_at", json!(0)),
    ]
}

/// One server of 12 x 16 TB disks: 128 TB usable.
fn one_server() -> ClusterMap {
    let mut m = ClusterMap::first("eu1", Rule::ONE_SERVER, 0);
    m.dcs.push(Dc {
        id: 1,
        name: "ams1".into(),
        metro: "ams".into(),
    });
    m.servers.push(Server {
        id: 1,
        dc: 1,
        name: "ams1-s1".into(),
        sign_pubkey: "c2lnbg==".into(),
        cluster_addr: "10.0.0.1:7000".into(),
        public_url: "https://b1.example".into(),
    });
    for id in 1..=12 {
        m.disks.push(Disk {
            id,
            server: 1,
            tag: format!("t{id}"),
            capacity_gb: 16_000,
            state: DiskState::In,
            weight_milli: 1000,
        });
    }
    m
}

/// The database answers of a server with these ladders (signed or not) and a signed map.
pub(crate) fn priced_answers(ladders: &[(Ladder, bool)]) -> Vec<(&'static str, Vec<Row>)> {
    let key = operator_key();
    let root = key.root_row(0);
    let keys: Row = vec![
        ("gen", json!(root.gen)),
        ("pubkey", json!(root.pubkey)),
        ("vouched_by", Value::Null),
        ("vouch", Value::Null),
        ("activated_at", json!(0)),
        ("created_at", json!(0)),
    ];
    let map = key.sign(&one_server()).expect("a valid map");
    let maps: Row = vec![
        ("cluster", json!(map.cluster)),
        ("epoch", json!(map.epoch)),
        ("body", json!(map.body)),
        ("hash", json!(map.hash)),
        ("key_gen", json!(map.key_gen)),
        ("sig", json!(map.sig)),
        ("created_at", json!(0)),
    ];
    vec![
        (
            "from price_ladders",
            ladders.iter().map(|(l, s)| ladder_row(l, *s)).collect(),
        ),
        ("from map_keys", vec![keys]),
        ("from cluster_maps", vec![maps]),
    ]
}

/// The sold quota the server counts: `drives` live drives of `tier`, `bytes` of quota.
pub(crate) fn sold(tier: &str, drives: u64, bytes: u64) -> (&'static str, Vec<Row>) {
    let row: Row = vec![
        ("tier", json!(tier)),
        ("n", json!(drives)),
        ("q", json!(bytes)),
    ];
    ("from drives where status in", vec![row])
}

/// A server on a scripted database, told the operator's key.
pub(crate) fn priced(
    answers: Vec<(&'static str, Vec<Row>)>,
) -> (
    Service<Scripted>,
    std::sync::Arc<std::sync::Mutex<Vec<Value>>>,
) {
    let (svc, _, sent) = scripted_sent(answers);
    (priced_service(svc), sent)
}

/// [`priced`] on a database of the test's own (a [`Scripted`] with faults).
pub(crate) fn priced_on(db: Scripted) -> Service<Scripted> {
    priced_service(crate::tests::service_on(db))
}

fn priced_service(svc: Service<Scripted>) -> Service<Scripted> {
    // as a Worker given its ISSUER_KEYS: a tier without a key for the year is not sold
    {
        let mut cfg = svc.cfg.lock().unwrap();
        let year = cfg.year;
        for id in tiers::known_tier_ids() {
            cfg.issuer_keys
                .insert(format!("{id}/{year}"), "a key".into());
        }
    }
    svc.with_prices(prices_cfg())
}

/// A client learns the cluster map's epoch and hash at its credential refresh: with them it sends
/// `x-azlin-map`, and a node answers 409 with the newer one only once the map moved on. A server
/// that holds no map it trusts names none.
#[test]
fn the_credential_refresh_names_the_map_epoch_and_hash() {
    use crate::drives::pending_tests::{call, rows, T};
    let mut answers = priced_answers(&[(decided(1, T0), true)]);
    answers.extend(rows("owner", false));
    let (svc, _) = priced(answers);
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/credentials", "{}"), T));
    let out = body_of(&r);
    assert_eq!(r.status, 200, "{out}");
    let map = operator_key().sign(&one_server()).expect("a valid map");
    assert_eq!(
        out["map"],
        json!({"cluster": "eu1", "epoch": map.epoch, "hash": map.hash}),
        "{out}"
    );
    let (svc, _) = priced(rows("owner", false));
    let r = ready(svc.handle(call("POST", "/v1/drives/d_x/credentials", "{}"), T));
    let out = body_of(&r);
    assert_eq!(r.status, 200, "{out}");
    assert!(out.get("map").is_some_and(Value::is_null), "{out}");
}

fn get(path: &str) -> Request {
    let mut r = post(path, "");
    r.method = "GET".into();
    r
}

fn checkout(tier: &str, months: i64, renews: Option<(&str, &str)>) -> Request {
    let (_, public) = azlin_proto::claim::generate();
    let mut body = json!({
        "tier": tier, "method": "sepa", "months": months, "country": "DE",
        "claim_key": azlin_proto::b64(&public),
    });
    if let Some((id, key)) = renews {
        body["renews"] = json!({"checkout_id": id, "issue_key": key});
    }
    post("/v1/checkout", &body.to_string())
}

fn ids(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|t| t["id"].as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn an_unsigned_ladder_row_sells_nothing() {
    let (svc, _) = priced(priced_answers(&[(decided(1, 0), false)]));
    let r = ready(svc.handle(get("/v1/tiers"), T0));
    let body = body_of(&r);
    assert_eq!(r.status, 200, "{body}");
    assert!(ids(&body["tiers"]).is_empty(), "{body}");
    assert_eq!(body["unavailable_reason"], "no_price_ladder", "{body}");
    let r = ready(svc.handle(checkout("1TB", 12, None), T0));
    let body = body_of(&r);
    assert_eq!(r.status, 503, "{body}");
    assert_eq!(body["error"], "no_price_ladder", "{body}");
}

#[test]
fn the_signed_ladder_is_what_the_tiers_and_a_checkout_show() {
    let (svc, sent) = priced(priced_answers(&[(decided(1, 0), true)]));
    let r = ready(svc.handle(get("/v1/tiers"), T0));
    let body = body_of(&r);
    assert_eq!(
        ids(&body["tiers"]),
        ["100GB", "200GB", "500GB", "1TB", "2TB", "5TB", "10TB", "20TB"],
        "{body}"
    );
    assert_eq!(body["tiers"][3]["price_cents_month"], 599, "{body}");
    assert_eq!(body["ladder"]["version"], 1, "{body}");
    let r = ready(svc.handle(checkout("1TB", 12, None), T0));
    let body = body_of(&r);
    assert_eq!(r.status, 201, "{body}");
    assert_eq!(body["amount_cents"], 5999, "{body}");
    assert_eq!(body["ladder_version"], 1, "{body}");
    let sent = sent.lock().unwrap().clone();
    let insert = sent
        .iter()
        .find(|s| {
            s["sql"]
                .as_str()
                .unwrap_or("")
                .starts_with("insert into checkouts")
        })
        .expect("the checkout is stored");
    assert!(
        insert["sql"]
            .as_str()
            .unwrap_or("")
            .contains("ladder_version"),
        "{insert}"
    );
}

#[test]
fn a_renewal_keeps_the_price_of_the_version_its_checkout_locked() {
    let (key, hash) = crate::payments::new_issue_key();
    let earlier: Row = vec![
        ("id", json!("ck_old")),
        ("tier", json!("1TB")),
        ("status", json!("approved")),
        ("ladder_version", json!(1)),
        ("issue_key_hash", json!(hash)),
        ("renewed_by", Value::Null),
    ];
    let v2 = with_price(decided(2, T0 - 86_400), "1TB", 699, 6999);
    let mut answers = priced_answers(&[(decided(1, 0), true), (v2, true)]);
    answers.push(("renewed_by from checkouts where id", vec![earlier]));
    let (svc, _) = priced(answers);
    let new = ready(svc.handle(checkout("1TB", 12, None), T0));
    assert_eq!(body_of(&new)["amount_cents"], 6999, "a new customer");
    let r = ready(svc.handle(checkout("1TB", 12, Some(("ck_old", &key))), T0));
    let body = body_of(&r);
    assert_eq!(r.status, 201, "{body}");
    assert_eq!(body["amount_cents"], 5999, "the locked price: {body}");
    assert_eq!(body["ladder_version"], 1, "{body}");
    let wrong = ready(svc.handle(checkout("1TB", 12, Some(("ck_old", "not-the-key"))), T0));
    assert_eq!(wrong.status, 403, "{}", body_of(&wrong));
}

/// TESTREVIEW27 (price_tests.rs:264): a price lock renews once. A lock a paid renewal used is
/// refused (409 lock_used), and so is one whose claim another renewal won between this one's
/// read and its write (the guarded update changes no row) - with no checkout made. A lock of an
/// unpaid checkout, or of another tier, renews nothing either.
#[test]
fn a_price_lock_renews_once() {
    let (key, hash) = crate::payments::new_issue_key();
    let earlier = |status: &str, tier: &str, renewed_by: Value| -> Row {
        vec![
            ("id", json!("ck_old")),
            ("tier", json!(tier)),
            ("status", json!(status)),
            ("ladder_version", json!(1)),
            ("issue_key_hash", json!(hash.clone())),
            ("renewed_by", renewed_by),
        ]
    };
    let v2 = with_price(decided(2, T0 - 86_400), "1TB", 699, 6999);
    let base = || priced_answers(&[(decided(1, 0), true), (v2.clone(), true)]);
    let made = |sent: &std::sync::Mutex<Vec<Value>>| {
        sent.lock().unwrap().iter().any(|s| {
            s["sql"]
                .as_str()
                .is_some_and(|q| q.starts_with("insert into checkouts"))
        })
    };
    // its lock used by a paid renewal
    let mut a = base();
    a.insert(
        0,
        (
            "select status from checkouts where id",
            vec![vec![("status", json!("approved"))]],
        ),
    );
    a.push((
        "renewed_by from checkouts where id",
        vec![earlier("approved", "1TB", json!("ck_paid"))],
    ));
    let (svc, sent) = priced(a);
    let r = ready(svc.handle(checkout("1TB", 12, Some(("ck_old", &key))), T0));
    assert_eq!(r.status, 409, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "lock_used");
    assert!(!made(&sent), "no checkout");
    // another renewal won the lock between this one's read and its claim
    let mut a = base();
    a.insert(0, ("update checkouts set renewed_by", vec![]));
    a.push((
        "renewed_by from checkouts where id",
        vec![earlier("approved", "1TB", Value::Null)],
    ));
    let (svc, sent) = priced(a);
    let r = ready(svc.handle(checkout("1TB", 12, Some(("ck_old", &key))), T0));
    assert_eq!(r.status, 409, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "lock_used");
    assert!(!made(&sent), "no checkout");
    // an unpaid earlier checkout, or another tier
    for (status, tier, code) in [
        ("pending", "1TB", "not_paid"),
        ("approved", "100GB", "lock_tier"),
    ] {
        let mut a = base();
        a.push((
            "renewed_by from checkouts where id",
            vec![earlier(status, tier, Value::Null)],
        ));
        let (svc, sent) = priced(a);
        let r = ready(svc.handle(checkout("1TB", 12, Some(("ck_old", &key))), T0));
        assert_eq!(body_of(&r)["error"], code, "{}", body_of(&r));
        assert!(!made(&sent), "{code}: no checkout");
    }
}

#[test]
fn a_tier_whose_full_quota_no_longer_fits_is_closed_with_a_waitlist() {
    let mut answers = priced_answers(&[(decided(1, 0), true)]);
    answers.push(sold("1TB", 110, 110 * TB));
    let (svc, sent) = priced(answers);
    let r = ready(svc.handle(get("/v1/tiers"), T0));
    let body = body_of(&r);
    let open = ids(&body["tiers"]);
    assert!(open.contains(&"10TB".to_string()), "{body}");
    assert!(!open.contains(&"20TB".to_string()), "{body}");
    let closed = body["unavailable"].as_array().cloned().unwrap_or_default();
    let twenty = closed
        .iter()
        .find(|t| t["id"] == "20TB")
        .expect("20TB is listed as unavailable");
    assert_eq!(twenty["reason"], "temporarily_unavailable", "{body}");
    assert_eq!(twenty["waitlist"], true, "{body}");
    let r = ready(svc.handle(checkout("20TB", 12, None), T0));
    let body = body_of(&r);
    assert_eq!(r.status, 409, "{body}");
    assert_eq!(body["error"], "tier_unavailable", "{body}");
    assert_eq!(body["waitlist"], true, "{body}");
    let sent = sent.lock().unwrap().clone();
    let demand = sent.iter().any(|s| {
        s["sql"]
            .as_str()
            .unwrap_or("")
            .contains("capacity_refusals")
    });
    assert!(demand, "the refusal is counted as demand");
}

#[test]
fn the_growth_alert_fires_in_the_capacity_status() {
    let mut answers = priced_answers(&[(decided(1, 0), true)]);
    answers.push(sold("1TB", 90, 90 * TB));
    let (svc, sent) = priced(answers);
    ready(tiers::report(&svc, T0));
    let sent = sent.lock().unwrap().clone();
    let status = sent
        .iter()
        .find(|s| {
            s["sql"]
                .as_str()
                .unwrap_or("")
                .contains("into capacity_status")
        })
        .expect("the capacity status is written");
    assert_eq!(
        status["args"][2],
        json!({"type": "integer", "value": "1"}),
        "growth: {status}"
    );
    let body: Value = serde_json::from_str(status["args"][1]["value"].as_str().unwrap_or("{}"))
        .unwrap_or_default();
    assert_eq!(body["used_permille"], 703, "{body}");
}

#[test]
fn a_renewal_gets_its_period_tokens_without_a_new_drive() {
    let (_, public) = azlin_proto::claim::generate();
    let checkout: Row = vec![
        ("id", json!("ck_new")),
        ("status", json!("pending")),
        ("tier", json!("1TB")),
        ("months", json!(12)),
        ("amount_cents", json!(5999)),
        ("mandate_ref", Value::Null),
        ("renews", json!("ck_old")),
        ("claim_key", json!(azlin_proto::b64(&public))),
    ];
    let (svc, sent) = priced(vec![("from checkouts where id", vec![checkout])]);
    let done = ready(crate::payments::approve(&svc, "ck_new", T0));
    assert!(done.is_ok(), "{done:?}");
    let sent = sent.lock().unwrap().clone();
    let sql: Vec<&str> = sent.iter().filter_map(|s| s["sql"].as_str()).collect();
    assert!(
        !sql.iter().any(|s| s.contains("drive_pool")),
        "no pool drive: {sql:#?}"
    );
    assert!(
        sql.iter().any(|s| s.contains("into signup_handoff")),
        "{sql:#?}"
    );
}

/// A voucher of whole months is worth 30 days a month on any tier, so redeeming it needs no
/// price: a token server that cannot read a ladder still honours it. A voucher of an amount is
/// worth what the tier costs, so without a price it is refused and stays unredeemed.
#[test]
fn a_voucher_of_whole_months_redeems_without_a_price_and_one_of_an_amount_waits_for_it() {
    use crate::drives::pending_tests::{call, rows, T};
    let voucher = |months: i64, value_cents: i64| -> Row {
        vec![
            ("tier", json!(null)),
            ("months", json!(months)),
            ("value_cents", json!(value_cents)),
            ("redeemed", json!(0)),
            ("voided", json!(0)),
        ]
    };
    let body = json!({"code": azlin_proto::voucher::generate(), "drive_id": "d_x"}).to_string();
    let mut answers = rows("owner", false);
    answers.push(("from vouchers where code_hash", vec![voucher(1, 0)]));
    let (svc, _, sent) = scripted_sent(answers);
    let r = ready(svc.handle(call("POST", "/v1/vouchers/redeem", &body), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let sent = sent.lock().unwrap().clone();
    let sql: Vec<&str> = sent.iter().filter_map(|s| s["sql"].as_str()).collect();
    assert!(
        sql.iter()
            .any(|s| s.contains("update drives set period_until")),
        "{sql:#?}"
    );
    let mut answers = rows("owner", false);
    answers.push(("from vouchers where code_hash", vec![voucher(0, 500)]));
    let (svc, _, sent) = scripted_sent(answers);
    let r = ready(svc.handle(call("POST", "/v1/vouchers/redeem", &body), T));
    assert_eq!(r.status, 503, "{}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "no_price_ladder");
    let sent = sent.lock().unwrap().clone();
    let sql: Vec<&str> = sent.iter().filter_map(|s| s["sql"].as_str()).collect();
    assert!(
        !sql.iter().any(|s| s.contains("update vouchers")),
        "not redeemed: {sql:#?}"
    );
}

/// The sealed sign-up of a checkout without a drive, opened with its claim secret.
fn opened_signup(sent: &[Value], checkout_id: &str, secret: &[u8; 32]) -> Value {
    let handoff = sent
        .iter()
        .find(|s| {
            s["sql"]
                .as_str()
                .unwrap_or("")
                .contains("into signup_handoff")
        })
        .expect("the sign-up is handed over");
    let sealed = handoff["args"][1]["value"].as_str().expect("sealed");
    let plain = azlin_proto::claim::open(secret, checkout_id, sealed).expect("opens");
    serde_json::from_slice(&plain).expect("JSON")
}

/// AD-02: a drive without a kept lock (or a change of its tier) buys period tokens only: no
/// pool drive, the sign-up says so (`grant`), and the app claims its months for its drive.
#[test]
fn a_tokens_only_checkout_gets_its_period_tokens_without_a_new_drive() {
    let (secret, public) = azlin_proto::claim::generate();
    let checkout: Row = vec![
        ("id", json!("ck_tok")),
        ("status", json!("pending")),
        ("tier", json!("1TB")),
        ("months", json!(1)),
        ("amount_cents", json!(599)),
        ("mandate_ref", Value::Null),
        ("renews", Value::Null),
        ("tokens_only", json!(1)),
        ("recurring", json!(0)),
        ("claim_key", json!(azlin_proto::b64(&public))),
    ];
    let (svc, sent) = priced(vec![("from checkouts where id", vec![checkout])]);
    let done = ready(crate::payments::approve(&svc, "ck_tok", T0));
    assert!(done.is_ok(), "{done:?}");
    let sent = sent.lock().unwrap().clone();
    let sql: Vec<&str> = sent.iter().filter_map(|s| s["sql"].as_str()).collect();
    assert!(
        !sql.iter().any(|s| s.contains("drive_pool")),
        "no pool drive: {sql:#?}"
    );
    let signup: azlin_contract::RenewalSignup =
        serde_json::from_value(opened_signup(&sent, "ck_tok", &secret)).expect("a renewal's");
    assert_eq!(signup.renewal_of, None);
    assert_eq!(signup.grant, azlin_contract::GrantKind::PeriodTokens);
    assert_eq!(
        (signup.tier.as_str(), signup.period_tokens.months),
        ("1TB", 1)
    );
}

/// R1: a monthly plan's sign-up says it is one, so the app keeps its issue key for the months
/// each payment adds.
#[test]
fn a_monthly_plans_signup_says_it_recurs() {
    let (secret, public) = azlin_proto::claim::generate();
    let checkout: Row = vec![
        ("id", json!("ck_plan")),
        ("status", json!("pending")),
        ("tier", json!("1TB")),
        ("months", json!(1)),
        ("amount_cents", json!(599)),
        ("mandate_ref", Value::Null),
        ("renews", json!("ck_old")),
        ("recurring", json!(1)),
        ("claim_key", json!(azlin_proto::b64(&public))),
    ];
    let (svc, sent) = priced(vec![("from checkouts where id", vec![checkout])]);
    assert!(ready(crate::payments::approve(&svc, "ck_plan", T0)).is_ok());
    let sent = sent.lock().unwrap().clone();
    let signup = opened_signup(&sent, "ck_plan", &secret);
    assert_eq!(signup["period_tokens"]["recurring"], true, "{signup}");
    assert_eq!(signup["grant"], "period_tokens", "{signup}");
    assert_eq!(signup["renewal_of"], "ck_old", "{signup}");
}

/// A tokens-only order is kept as one: its approval makes no drive.
#[test]
fn a_tokens_only_order_is_stored_as_one() {
    let (svc, sent) = priced(priced_answers(&[(decided(1, 0), true)]));
    let (_, public) = azlin_proto::claim::generate();
    let body = json!({
        "tier": "1TB", "method": "sepa", "months": 1, "country": "DE",
        "claim_key": azlin_proto::b64(&public), "grant": "period_tokens", "upgrade": false,
    });
    let r = ready(svc.handle(post("/v1/checkout", &body.to_string()), T0));
    assert_eq!(r.status, 201, "{}", body_of(&r));
    let sent = sent.lock().unwrap().clone();
    let insert = sent
        .iter()
        .find(|s| {
            s["sql"]
                .as_str()
                .unwrap_or("")
                .starts_with("insert into checkouts")
        })
        .expect("the checkout is stored");
    let sql = insert["sql"].as_str().unwrap_or("");
    assert!(sql.contains("tokens_only"), "{sql}");
    assert_eq!(
        insert["args"]
            .as_array()
            .and_then(|a| a.last())
            .map(|v| v["value"].clone()),
        Some(json!("1")),
        "{insert}"
    );
}

/// A checkout whose answer was lost is asked again with its idempotency key and the same order:
/// the first checkout comes back, no second one is made. The same key with another order is
/// refused and makes none either.
#[test]
fn a_checkout_asked_again_with_its_key_is_one_checkout() {
    use crate::grant_tests::{kept_row, keyed, wrote, KEY};
    use crate::tests::service_on;
    let (_, public) = azlin_proto::claim::generate();
    let order = |months: i64| {
        json!({
            "tier": "1TB", "method": "sepa", "months": months, "country": "DE",
            "claim_key": azlin_proto::b64(&public),
        })
        .to_string()
    };
    let run = |a: Vec<(&'static str, Vec<Row>)>, body: &str, now: i64| {
        let db = Scripted::new(a);
        let probe = db.probe();
        let svc = service_on(db);
        {
            let mut cfg = svc.cfg.lock().unwrap();
            let year = cfg.year;
            for id in tiers::known_tier_ids() {
                cfg.issuer_keys
                    .insert(format!("{id}/{year}"), "a key".into());
            }
        }
        let svc = svc.with_prices(prices_cfg());
        let req = keyed(post("/v1/checkout", body), KEY);
        (ready(svc.handle(req, now)), probe)
    };
    let (r, first) = run(priced_answers(&[(decided(1, 0), true)]), &order(12), T0);
    let body = body_of(&r);
    assert_eq!(r.status, 201, "{body}");
    assert!(
        wrote(&first, "insert into checkouts"),
        "{:#?}",
        first.applied()
    );
    assert!(
        wrote(&first, "insert into idempotent_answers"),
        "the answer is kept: {:#?}",
        first.applied()
    );
    // the answer never arrived: the same order again, under the same key
    let mut a = priced_answers(&[(decided(1, 0), true)]);
    a.insert(0, ("from idempotent_answers where", vec![kept_row(&first)]));
    let (again, second) = run(a.clone(), &order(12), T0 + 60);
    assert_eq!(again.status, 201, "{}", body_of(&again));
    assert_eq!(body_of(&again), body, "the first checkout");
    assert!(
        !wrote(&second, "insert into checkouts"),
        "no second checkout: {:#?}",
        second.applied()
    );
    // another order under the same key: refused, nothing made
    let (other, third) = run(a, &order(6), T0 + 60);
    let refused = body_of(&other);
    assert_eq!(other.status, 422, "{refused}");
    assert_eq!(
        refused["error"],
        azlin_contract::IDEMPOTENCY_KEY_REUSED,
        "{refused}"
    );
    assert!(
        !wrote(&third, "insert into checkouts"),
        "{:#?}",
        third.applied()
    );
}

/// TESTREVIEW27 (price_tests.rs:531): two tries of one checkout under one key at the same
/// moment. The second's lookup finds no kept answer yet, its transaction meets the first's kept
/// answer (UNIQUE) and writes nothing - no second checkout - and it answers the first's checkout,
/// not its own.
#[test]
fn two_checkouts_under_one_key_at_once_answer_the_first() {
    use crate::grant_tests::{kept_row, keyed, wrote, KEY};
    use crate::tests::service_on;
    let (_, public) = azlin_proto::claim::generate();
    let order = json!({
        "tier": "1TB", "method": "sepa", "months": 12, "country": "DE",
        "claim_key": azlin_proto::b64(&public),
    })
    .to_string();
    let run = |db: Scripted, now: i64| {
        let probe = db.probe();
        let svc = service_on(db);
        {
            let mut cfg = svc.cfg.lock().unwrap();
            let year = cfg.year;
            for id in tiers::known_tier_ids() {
                cfg.issuer_keys
                    .insert(format!("{id}/{year}"), "a key".into());
            }
        }
        let svc = svc.with_prices(prices_cfg());
        let req = keyed(post("/v1/checkout", &order), KEY);
        (ready(svc.handle(req, now)), probe)
    };
    let (r, first) = run(Scripted::new(priced_answers(&[(decided(1, 0), true)])), T0);
    let body = body_of(&r);
    assert_eq!(r.status, 201, "{body}");
    // the second: nothing kept at its lookup, the first's answer there at its commit
    let db = Scripted::new(priced_answers(&[(decided(1, 0), true)]))
        .answer_later("from idempotent_answers where", 1, vec![kept_row(&first)])
        .refuse_with(
            "insert into idempotent_answers",
            "UNIQUE constraint failed: idempotent_answers.scope, idempotent_answers.key_hash, idempotent_answers.caller_hash",
        );
    let (again, second) = run(db, T0);
    assert_eq!(again.status, 201, "{}", body_of(&again));
    assert_eq!(
        body_of(&again),
        body,
        "the first checkout, not a second one"
    );
    assert!(
        !wrote(&second, "insert into checkouts"),
        "no second checkout: {:#?}",
        second.applied()
    );
    let refused = second
        .seen()
        .iter()
        .any(|s| s.starts_with("insert into idempotent_answers"));
    assert!(
        refused,
        "the second tried to keep its answer and was refused"
    );
}

/// TESTREVIEW27 (price_tests.rs:379, payments.rs:1879; ARCH27 K8-12): an amount voucher on a
/// drive buys its worth in the drive's tier, read in euros (the voucher's currency): a monthly
/// price, a twelfth of the year for a tier sold only yearly, and never a price in another
/// currency, where the euros bought a quarter of their worth (EUR 10 against PLN 6.49).
#[test]
fn an_amount_voucher_buys_its_worth_in_the_drives_tier_in_euros() {
    use crate::drives::pending_tests::{call, rows, T};
    let body = json!({"code": azlin_proto::voucher::generate(), "drive_id": "d_x"}).to_string();
    let redeem = |ladder: Ladder| -> (u16, Value, Vec<String>) {
        let mut answers = rows("owner", false);
        let voucher: Row = vec![
            ("tier", json!(null)),
            ("months", json!(0)),
            ("value_cents", json!(1000)),
            ("redeemed", json!(0)),
            ("voided", json!(0)),
        ];
        answers.push(("from vouchers where code_hash", vec![voucher]));
        answers.extend(priced_answers(&[(ladder, true)]));
        let (svc, sent) = priced(answers);
        let r = ready(svc.handle(call("POST", "/v1/vouchers/redeem", &body), T));
        let sql = sent
            .lock()
            .unwrap()
            .iter()
            .filter_map(|s| s["sql"].as_str().map(String::from))
            .collect();
        (r.status, body_of(&r), sql)
    };
    // EUR 10 on 100GB at EUR 1.49 a month: 1000 x 30 / 149 = 201 days
    let monthly = with_price(decided(1, 0), "100GB", 149, 1490);
    let (status, answer, sql) = redeem(monthly.clone());
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["days_added"], 201, "{answer}");
    assert!(sql.iter().any(|s| s.contains("update vouchers")));
    // sold only yearly at EUR 14.99: a month is 1499 / 12 = 124 cents, so 241 days
    let mut yearly = with_price(decided(1, 0), "100GB", 0, 1499);
    if let Some(t) = yearly.tiers.iter_mut().find(|t| t.id == "100GB") {
        t.yearly_only = true;
    }
    let (status, answer, _) = redeem(yearly);
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["days_added"], 241, "{answer}");
    // a ladder in zloty only: the euros are never divided by zloty; the voucher stays unspent
    let mut zloty = monthly;
    zloty.currency = "PLN".into();
    for t in zloty.tiers.iter_mut() {
        let p = t.price("EUR").cloned();
        t.prices.clear();
        if let Some(p) = p {
            t.prices.insert(
                "PLN".into(),
                TierPrice {
                    month_cents: p.month_cents * 435 / 100,
                    year_cents: p.year_cents * 435 / 100,
                },
            );
        }
    }
    let (status, answer, sql) = redeem(zloty);
    assert_eq!(
        (status, answer["error"].as_str()),
        (503, Some("no_price_ladder")),
        "{answer}"
    );
    assert!(
        !sql.iter().any(|s| s.contains("update vouchers")),
        "not spent: {sql:#?}"
    );
}

#[test]
fn a_voucher_of_an_absurd_value_never_overflows_its_days() {
    use crate::payments::{voucher_days, VOUCHER_DAYS_MAX};
    assert_eq!(voucher_days(0, i64::MAX, 1), VOUCHER_DAYS_MAX);
    assert_eq!(voucher_days(i64::MAX, i64::MAX, 1), VOUCHER_DAYS_MAX);
    assert!(VOUCHER_DAYS_MAX.checked_mul(86_400).is_some());
    assert_eq!(voucher_days(2, 0, 0), 60);
    assert_eq!(voucher_days(0, 1000, 599), 50, "EUR 10 on 1TB at 5.99");
}

/// TESTREVIEW27 (tiers.rs:222): the pool's ready slots are drives made ahead and sold to nobody:
/// they come off the sold quota, whatever case or spacing the tier ids were written in, and a
/// tier never goes below nothing sold.
#[test]
fn the_pools_ready_slots_are_not_sold_quota() {
    use azlin_proto::hrana::{Rows, Value as V};
    let rows = |cols: &[&str], rows: Vec<Vec<V>>| Rows {
        cols: cols.iter().map(|c| c.to_string()).collect(),
        rows,
        affected_rows: 0,
        last_insert_rowid: None,
    };
    let tb = 1_000_000_000_000i64;
    let drives = rows(
        &["tier", "n", "q"],
        vec![
            vec![V::Text("1TB".into()), V::Integer(10), V::Integer(10 * tb)],
            vec![
                V::Text("100GB".into()),
                V::Integer(2),
                V::Integer(2 * tb / 10),
            ],
        ],
    );
    let pool = rows(
        &["tier", "n"],
        vec![
            vec![V::Text("1tb".into()), V::Integer(4)],
            vec![V::Text(" 100 GB".into()), V::Integer(5)],
        ],
    );
    let (sold, slots) = tiers::sold_from(&drives, &pool);
    let one = &sold.tiers["1TB"];
    assert_eq!((one.drives, one.quota_bytes), (6, 6 * TB));
    let small = &sold.tiers["100GB"];
    assert_eq!(
        (small.drives, small.quota_bytes),
        (0, 0),
        "more ready slots than drives: nothing sold, never below"
    );
    assert_eq!(slots.get("1TB"), Some(&4));
    assert_eq!(slots.get("100GB"), Some(&5));
    assert_eq!(sold.total(), 6 * TB);
}
