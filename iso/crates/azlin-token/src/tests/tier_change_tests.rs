//! A tier change is a redemption of a token of another tier (decision 5): a bigger tier is taken
//! at once, the drive's remaining days credited at their worth in it; a smaller one only from a
//! week before the period ends and only when the drive's stored bytes fit - refused otherwise,
//! the token unspent. A token of another tier without a change (a month left from before a
//! change) buys its worth in the drive's tier.

use super::*;
use azlin_contract::{RedeemAnswer, RedeemRefusal, Rfc3339, StoredBytes};
use serde_json::{json, Value as J};

use crate::drives::pending_tests::{body_of, call, rows, steps, T};
use crate::tests::{ready, scripted_failing, Row};

const DAY: i64 = 86_400;
const GB: i64 = 1_000_000_000;

fn issuer() -> &'static Issuer {
    static ISSUER: std::sync::OnceLock<Issuer> = std::sync::OnceLock::new();
    ISSUER.get_or_init(|| Issuer::generate_dev().expect("an issuer key"))
}

/// A valid `tier`/2026 token: the redeem body.
fn token(tier: &str) -> J {
    let pem = issuer().public_pem().unwrap();
    let (tok, blinded) = client_blind(&pem, tier, 2026).unwrap();
    let raw = azlin_proto::b64_decode(&blinded).unwrap();
    let blind_sig = issuer().sk.blind_sign(&raw).unwrap();
    let (sig, randomizer) =
        client_finalize(&pem, tier, 2026, &tok, &azlin_proto::b64(&blind_sig)).unwrap();
    json!({"tier": tier, "year": 2026, "nonce": tok.nonce_hex, "signature": sig, "randomizer": randomizer})
}

/// Drive `d_x` (100GB, paid until `T + 30 days`) and the drive as the change leaves it.
fn answers(after: Row) -> Vec<(&'static str, Vec<Row>)> {
    let mut a = rows("m_owner", false);
    let pem = issuer().public_pem().unwrap();
    a.push((
        "from issuer_keys where",
        vec![vec![("pubkey_pem", json!(pem))]],
    ));
    a.push((
        "select period_until, tier, quota_bytes from drives where id",
        vec![after],
    ));
    a.push((
        "select period_until from drives where id",
        vec![vec![("period_until", json!(T + 60 * DAY))]],
    ));
    a
}

/// The node of drive `d_x`'s block (`d-x` on block 1), with the identity `seed` signs with; its row is signed by the
/// token master.
fn node_of_block(seed: &azlin_proto::keys::Seed) -> (&'static str, Vec<Row>) {
    let (sign_pubkey, box_pubkey) = seed.public_keys();
    let n = azlin_proto::control::Node {
        id: 3,
        block_id: 1,
        slot: 0,
        name: "n3".into(),
        sign_pubkey,
        mesh_id: String::new(),
        box_pubkey,
        cluster_addr: "127.0.0.1:7000".into(),
        public_url: "http://127.0.0.1:9000".into(),
        desired_release: None,
        created_at: T - DAY,
        ipv4: None,
        ipv6: None,
        site: None,
        profile: None,
        datacenter: None,
    };
    let master = crate::sqlite_db::master_of_these_tests();
    let sig = master.sign_row(&azlin_proto::rowsig::node_msg(&n, 1));
    let node: Row = vec![
        ("id", json!(n.id)),
        ("block_id", json!(n.block_id)),
        ("slot", json!(n.slot)),
        ("name", json!(n.name)),
        ("sign_pubkey", json!(n.sign_pubkey)),
        ("box_pubkey", json!(n.box_pubkey)),
        ("cluster_addr", json!(n.cluster_addr)),
        ("public_url", json!(n.public_url)),
        ("created_at", json!(n.created_at)),
        ("version", json!(1)),
        ("sig", json!(sig)),
    ];
    ("from nodes where block_id", vec![node])
}

/// What the node of [`node_of_block`] says `d-x` holds at `at`, as HeadBucket sends it.
fn usage_proof(seed: &azlin_proto::keys::Seed, held: i64, at: i64) -> J {
    usage_proof_with(seed, held, None, at)
}

/// [`usage_proof`] of a node that names the bucket's `retained` bytes too.
fn usage_proof_with(
    seed: &azlin_proto::keys::Seed,
    held: i64,
    retained: Option<i64>,
    at: i64,
) -> J {
    let proof = azlin_proto::usage::UsageProof {
        node_id: 3,
        bucket: "d-x".into(),
        held: u64::try_from(held).unwrap(),
        retained: retained.map(|r| u64::try_from(r).unwrap()),
        at,
    };
    json!(proof.header(seed))
}

fn redeem(body: &J) -> Request {
    call("POST", "/v1/drives/d_x/redeem", &body.to_string())
}

fn spent(committed: &std::sync::Mutex<Vec<String>>) -> bool {
    committed
        .lock()
        .unwrap()
        .iter()
        .any(|q| q.contains("into period_tokens"))
}

/// Without a price ladder the days are credited by the tiers' sizes: 100 GB's remaining days
/// are a tenth as many of 1 TB.
#[test]
fn a_bigger_tier_is_taken_at_once_with_the_remaining_days_credited() {
    let tomorrow = azlin_proto::time::day_start(T) + DAY;
    let left = T + 30 * DAY - tomorrow;
    let credited = left / 10;
    let until = tomorrow + credited + 30 * DAY;
    let after: Row = vec![
        ("period_until", json!(until)),
        ("tier", json!("1TB")),
        ("quota_bytes", json!(1000 * GB)),
    ];
    let (svc, _, sent, committed) = scripted_failing(answers(after), vec![]);
    let mut body = token("1TB");
    body["change_tier"] = json!(true);
    let r = ready(svc.handle(redeem(&body), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let answer: RedeemAnswer = serde_json::from_value(body_of(&r)).expect("the contract's answer");
    assert_eq!(answer.period_until, Rfc3339::from_unix(until));
    assert_eq!(answer.tier.as_deref(), Some("1TB"));
    assert_eq!(
        answer.credited_days,
        Some(u32::try_from(credited / DAY).unwrap())
    );
    assert!(spent(&committed));
    // the drive's row (MAC'd, WO-1): the new tier and quota, the credited period, open, written
    // only over the version the plan was made from - and the plan itself only for the tier and the
    // period the drive had (a drive that moved is a drive that changed)
    let moved = steps(&sent);
    assert_eq!(moved.len(), 1, "{moved:?}");
    assert_eq!(
        (
            moved[0].tier.as_str(),
            moved[0].quota_bytes,
            moved[0].status.as_str(),
            moved[0].period_until,
            moved[0].was
        ),
        ("1TB", 1000 * GB, "active", Some(until), 0),
        "{moved:?}"
    );
    let sent = sent.lock().unwrap().clone();
    // the bucket's quota follows, signed
    assert!(
        sent.iter().any(|s| s["sql"]
            .as_str()
            .is_some_and(|q| q.contains("update buckets"))),
        "{sent:#?}"
    );
}

#[test]
fn a_smaller_tier_waits_for_the_period_end_with_the_token_unspent() {
    let (svc, _, _, committed) = scripted_failing(answers(Vec::new()), vec![]);
    let mut body = token("50GB");
    body["change_tier"] = json!(true);
    let r = ready(svc.handle(redeem(&body), T));
    assert_eq!(r.status, 409, "{}", body_of(&r));
    let refusal: RedeemRefusal =
        serde_json::from_value(body_of(&r)).expect("the contract's refusal");
    assert_eq!(
        refusal,
        RedeemRefusal::ChangeNotDue {
            from: Rfc3339::from_unix(T + 30 * DAY - azlin_contract::CHANGE_AHEAD_SECS)
        }
    );
    assert!(!spent(&committed));
}

/// The stored bytes are the node's count, signed by the node and fresh: the app's own figure
/// (a `stored_bytes` it sends) decides nothing, so a drive cannot move to a tier its data does
/// not fit by under-reporting it.
#[test]
fn a_smaller_tier_the_stored_bytes_do_not_fit_is_refused_with_the_token_unspent() {
    let near_end = T + 26 * DAY;
    let seed = azlin_proto::keys::Seed::generate();
    let mut script = answers(Vec::new());
    script.push(node_of_block(&seed));
    let (svc, _, _, committed) = scripted_failing(script, vec![]);
    let mut body = token("50GB");
    body["change_tier"] = json!(true);
    let r = ready(svc.handle(redeem(&body), near_end));
    assert_eq!(r.status, 400, "the stored bytes are named: {}", body_of(&r));
    assert_eq!(body_of(&r)["error"], "stored_bytes_required");
    // the app's word alone is not the node's count
    body["stored_bytes"] = json!(10 * GB);
    let r = ready(svc.handle(redeem(&body), near_end));
    assert_eq!(
        r.status,
        400,
        "the app's figure is no proof: {}",
        body_of(&r)
    );
    assert_eq!(body_of(&r)["error"], "stored_bytes_required");
    // a statement of another node, or one too old, neither
    let other = azlin_proto::keys::Seed::generate();
    body["usage_proof"] = usage_proof(&other, 10 * GB, near_end);
    let r = ready(svc.handle(redeem(&body), near_end));
    assert_eq!(
        body_of(&r)["error"],
        "stored_bytes_required",
        "{}",
        body_of(&r)
    );
    body["usage_proof"] = usage_proof(&seed, 10 * GB, near_end - 2 * 3_600);
    let r = ready(svc.handle(redeem(&body), near_end));
    assert_eq!(
        body_of(&r)["error"],
        "stored_bytes_required",
        "{}",
        body_of(&r)
    );
    assert!(!spent(&committed));
    // the node counts 80 GB, whatever the app says
    body["usage_proof"] = usage_proof(&seed, 80 * GB, near_end - 60);
    let r = ready(svc.handle(redeem(&body), near_end));
    assert_eq!(r.status, 409, "{}", body_of(&r));
    let refusal: RedeemRefusal =
        serde_json::from_value(body_of(&r)).expect("the contract's refusal");
    assert_eq!(
        refusal,
        RedeemRefusal::DoesNotFit {
            stored: StoredBytes(80_000_000_000),
            quota: StoredBytes(50_000_000_000),
        }
    );
    assert!(!spent(&committed));
}

#[test]
fn a_smaller_tier_that_fits_is_taken_at_the_period_end() {
    let near_end = T + 26 * DAY;
    let until = T + 60 * DAY;
    let after: Row = vec![
        ("period_until", json!(until)),
        ("tier", json!("50GB")),
        ("quota_bytes", json!(50 * GB)),
    ];
    let seed = azlin_proto::keys::Seed::generate();
    let mut script = answers(after);
    script.push(node_of_block(&seed));
    let (svc, _, sent, committed) = scripted_failing(script, vec![]);
    let mut body = token("50GB");
    body["change_tier"] = json!(true);
    body["usage_proof"] = usage_proof(&seed, 10 * GB, near_end - 60);
    let r = ready(svc.handle(redeem(&body), near_end));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert_eq!(body_of(&r)["tier"], "50GB");
    assert!(spent(&committed));
    // TESTREVIEW27 (tier_change_tests.rs:220), WO-1: the paid period's end, then the new tier's
    // month, made from the row as read (a 100 GB drive paid until T + 30 days) and written over its
    // version: the new tier's quota and one month from the end of the paid period
    let moved = steps(&sent);
    assert_eq!(moved.len(), 1, "{moved:?}");
    let tomorrow = azlin_proto::time::day_start(near_end) + DAY;
    assert!(
        tomorrow < T + 30 * DAY,
        "the paid period's end is the later"
    );
    assert_eq!(
        (
            moved[0].tier.as_str(),
            moved[0].quota_bytes,
            moved[0].status.as_str(),
            moved[0].period_until,
            moved[0].drive.as_str(),
            moved[0].was
        ),
        (
            "50GB",
            50 * GB,
            "active",
            Some(T + 30 * DAY + 2_592_000),
            "d_x",
            0
        ),
        "{moved:?}"
    );
}

/// TESTREVIEW27 (tier_change_tests.rs:163/:220): a drive exactly as full as the smaller tier's
/// quota moves; one byte more does not.
#[test]
fn a_downgrade_fits_at_exactly_its_quota_and_not_one_byte_over() {
    let near_end = T + 26 * DAY;
    let seed = azlin_proto::keys::Seed::generate();
    for (held, fits) in [(50 * GB, true), (50 * GB + 1, false)] {
        let after: Row = vec![
            ("period_until", json!(T + 60 * DAY)),
            ("tier", json!("50GB")),
            ("quota_bytes", json!(50 * GB)),
        ];
        let mut script = answers(after);
        script.push(node_of_block(&seed));
        let (svc, _, _, committed) = scripted_failing(script, vec![]);
        let mut body = token("50GB");
        body["change_tier"] = json!(true);
        body["usage_proof"] = usage_proof(&seed, held, near_end - 60);
        let r = ready(svc.handle(redeem(&body), near_end));
        if fits {
            assert_eq!(r.status, 200, "{held}: {}", body_of(&r));
            assert!(spent(&committed));
        } else {
            assert_eq!(r.status, 409, "{held}: {}", body_of(&r));
            assert_eq!(body_of(&r)["error"], "does_not_fit", "{}", body_of(&r));
            assert!(!spent(&committed));
        }
    }
}

/// A month of another tier without a change (left from a prepay bought before the drive moved)
/// buys its worth in the drive's tier: 1 TB's month on a 100 GB drive is ten months' days.
#[test]
fn a_token_of_another_tier_without_a_change_buys_its_worth() {
    let after: Row = vec![
        ("period_until", json!(T + 330 * DAY)),
        ("tier", json!("100GB")),
        ("quota_bytes", json!(100 * GB)),
    ];
    let (svc, _, sent, committed) = scripted_failing(answers(after), vec![]);
    let r = ready(svc.handle(redeem(&token("1TB")), T));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert!(spent(&committed));
    let moved = steps(&sent);
    assert_eq!(moved.len(), 1, "the credit: {moved:?}");
    assert_eq!(
        moved[0].period_until,
        Some(T + 30 * DAY + 300 * DAY),
        "ten months' days, added to the paid period: {moved:?}"
    );
    assert_eq!(moved[0].tier, "100GB", "the drive's own tier");
}

/// ARCH27 K1-3 (TESTREVIEW27 tier_change_tests.rs:163): the downgrade checked the held bytes
/// only, while the node's write gate counts trash and versions past the quota too. 50 GB held
/// and 70 GB retained fit 100 GB as held alone; at 50 GB the gate counts 50 + 20 and refuses
/// every write. Refused with the token unspent; with the retained bytes under the new quota the
/// move is taken.
#[test]
fn a_downgrade_counts_retained_bytes_past_the_new_quota() {
    let near_end = T + 26 * DAY;
    let seed = azlin_proto::keys::Seed::generate();
    let mut script = answers(Vec::new());
    script.push(node_of_block(&seed));
    let (svc, _, _, committed) = scripted_failing(script, vec![]);
    let mut body = token("50GB");
    body["change_tier"] = json!(true);
    body["usage_proof"] = usage_proof_with(&seed, 40 * GB, Some(70 * GB), near_end - 60);
    let r = ready(svc.handle(redeem(&body), near_end));
    assert_eq!(r.status, 409, "{}", body_of(&r));
    let refusal: RedeemRefusal =
        serde_json::from_value(body_of(&r)).expect("the contract's refusal");
    assert_eq!(
        refusal,
        RedeemRefusal::DoesNotFit {
            stored: StoredBytes(60_000_000_000),
            quota: StoredBytes(50_000_000_000),
        },
        "40 GB held and the 20 GB of versions past 50 GB"
    );
    assert!(!spent(&committed));
    // the same drive with its retained bytes within the new quota moves
    let after: Row = vec![
        ("period_until", json!(T + 60 * DAY)),
        ("tier", json!("50GB")),
        ("quota_bytes", json!(50 * GB)),
    ];
    let mut script = answers(after);
    script.push(node_of_block(&seed));
    let (svc, _, _, committed) = scripted_failing(script, vec![]);
    body["usage_proof"] = usage_proof_with(&seed, 40 * GB, Some(50 * GB), near_end - 60);
    let r = ready(svc.handle(redeem(&body), near_end));
    assert_eq!(r.status, 200, "{}", body_of(&r));
    assert!(spent(&committed));
}

/// TESTREVIEW27 (tier_change_tests.rs:100, :252): with a signed price ladder the remaining days
/// are credited at the tiers' prices, not their sizes: 100 GB at 1.49 a month to 1 TB at 5.99
/// credits left x 149 / 599; a tier sold only yearly is worth a twelfth of its year; a drive
/// whose period ended is credited nothing.
#[test]
fn a_bigger_tier_credits_the_remaining_days_at_the_ladders_prices() {
    use crate::price_tests::{decided, priced_answers, prices_cfg, with_price};
    let ladder = with_price(
        with_price(decided(1, 0), "100GB", 149, 1490),
        "1TB",
        599,
        5990,
    );
    let mut yearly = ladder.clone();
    if let Some(t) = yearly.tiers.iter_mut().find(|t| t.id == "1TB") {
        t.yearly_only = true;
        let eur = t.prices.get_mut("EUR").expect("a euro price");
        eur.year_cents = 5999;
        eur.month_cents = 0;
    }
    let change = |l: &azlin_proto::prices::Ladder, now: i64| {
        // the drive as read back after the change; the period asserted is the update's own
        let mut script = answers(vec![
            ("period_until", json!(now + 60 * DAY)),
            ("tier", json!("1TB")),
            ("quota_bytes", json!(1000 * GB)),
        ]);
        script.extend(priced_answers(&[(l.clone(), true)]));
        let (svc, _, sent, committed) = scripted_failing(script, vec![]);
        let svc = svc.with_prices(prices_cfg());
        let mut body = token("1TB");
        body["change_tier"] = json!(true);
        let r = ready(svc.handle(redeem(&body), now));
        assert_eq!(r.status, 200, "{}", body_of(&r));
        assert!(spent(&committed));
        let moved = steps(&sent);
        assert_eq!(moved.len(), 1, "the change: {moved:?}");
        let until: i64 = moved[0].period_until.expect("the new period end");
        (until, body_of(&r))
    };
    let tomorrow = azlin_proto::time::day_start(T) + DAY;
    let left = T + 30 * DAY - tomorrow;
    let (until, answer) = change(&ladder, T);
    let credited = left * 149 / 599;
    assert_eq!(until, tomorrow + credited + 30 * DAY, "{answer}");
    assert_eq!(answer["credited_days"], json!(credited / DAY));
    assert_ne!(credited, left / 10, "not by the sizes");
    // 1 TB sold only yearly at 59.99: a month is 5999 / 12 = 499 cents
    let (until, answer) = change(&yearly, T);
    assert_eq!(until, tomorrow + left * 149 / 499 + 30 * DAY, "{answer}");
    // the period ended ten days ago: nothing left to credit, the token's month from tomorrow
    let later = T + 40 * DAY;
    let (until, answer) = change(&ladder, later);
    let tomorrow = azlin_proto::time::day_start(later) + DAY;
    assert_eq!(until, tomorrow + 30 * DAY, "{answer}");
    assert_eq!(answer["credited_days"], json!(0));
}
