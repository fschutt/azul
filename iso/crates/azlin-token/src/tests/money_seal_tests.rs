//! What somebody who can write one of the databases gets out of it: nothing. Each test is one attack on a
//! real SQLite with the schema files; the last ones are what an honest customer must not notice.

use serde_json::{json, Value};

use crate::blind::Issuer;
use crate::drives::pending_tests::{body_of, call, T};
use crate::guards_sqlite_tests::period_token;
use crate::money_seal::{reseal, seal, voucher_msg, Resealed, Sale};
use crate::sqlite_db::{seed_drive, sqlite_service, Sqlite};
use crate::tests::{post, ready};
use crate::Service;

const DAY: i64 = 86_400;

fn master() -> azlin_proto::master::MasterKey {
    azlin_proto::master::MasterKey::new(0, [7; 32])
}

/// A server that gives nothing for a row without its seal, its database, and the public key of its issuer.
fn strict() -> (Service<Sqlite>, Sqlite, String) {
    static ISSUER: std::sync::OnceLock<Issuer> = std::sync::OnceLock::new();
    let issuer = ISSUER.get_or_init(|| Issuer::generate_dev().expect("an issuer key"));
    let pem = issuer.public_pem().expect("a pem");
    let (svc, db) = sqlite_service();
    {
        let mut cfg = svc.cfg.lock().unwrap();
        cfg.year = 2026;
        cfg.unsealed_rows_count = false;
    }
    let held = Issuer::from_pem(&issuer.to_pem().expect("a pem")).expect("the key again");
    svc.state
        .lock()
        .unwrap()
        .issuer_keys
        .insert("100GB/2026".into(), held);
    (svc, db, pem)
}

/// The paid checkout `id` of `months` months, a day old, as the server wrote it. Its issue key.
fn paid(db: &Sqlite, id: &str, months: i64) -> String {
    let (key, hash) = crate::payments::new_issue_key();
    let at = T - DAY;
    let sale = Sale {
        id: id.into(),
        tier: "100GB".into(),
        months,
        issue_key_hash: Some(hash.clone()),
        approved_at: Some(azlin_proto::units::UnixSecs::new(at)),
        recurring: false,
        amount_cents: 2990,
        currency: Some("EUR".into()),
        ladder_version: None,
    };
    let mac = seal(&master(), &sale.msg());
    db.exec(&format!(
        "insert into checkouts(id, tier, method, months, amount_cents, status, created_at, approved_at, currency, issue_key_hash, mac) \
         values('{id}', '100GB', 'card', {months}, 2990, 'approved', {at}, {at}, 'EUR', '{hash}', '{mac}')"
    ));
    key
}

/// One month asked for a checkout. Sent again, it is the same request.
struct Ask {
    body: String,
}

impl Ask {
    fn new(pem: &str, id: &str, key: &str) -> Ask {
        let (_, blinded) = crate::blind::client_blind(pem, "100GB", 2026).expect("blinded");
        let body = json!({"checkout_id": id, "issue_key": key, "key_id": "100GB/2026", "blinded": [blinded]});
        Ask {
            body: body.to_string(),
        }
    }

    fn send(&self, svc: &Service<Sqlite>, now: i64) -> (u16, Value) {
        let r = ready(svc.handle(post("/v1/tokens/issue", &self.body), now));
        (r.status, body_of(&r))
    }
}

fn months_of(db: &Sqlite, id: &str) -> Option<String> {
    db.column(&format!(
        "select tokens_issued from checkouts where id = '{id}'"
    ))[0]
        .clone()
}

#[test]
fn a_checkout_that_somebody_set_to_paid_gets_nothing() {
    let (svc, db, pem) = strict();
    let honest = paid(&db, "ck_mine", 1);
    assert_eq!(
        Ask::new(&pem, "ck_mine", &honest).send(&svc, T).0,
        200,
        "a real one does"
    );
    // a row made by hand, with a key its maker knows
    let (key, hash) = crate::payments::new_issue_key();
    db.exec(&format!(
        "insert into checkouts(id, tier, method, months, amount_cents, status, created_at, approved_at, issue_key_hash) \
         values('ck_made', '100GB', 'card', 1200, 99, 'approved', {T}, {T}, '{hash}')"
    ));
    let (status, said) = Ask::new(&pem, "ck_made", &key).send(&svc, T);
    assert_eq!(status, 500, "{said}");
    assert!(
        !said.to_string().contains("seal"),
        "the answer does not explain itself: {said}"
    );
    // each field that decides, changed on a real row
    for (n, change) in [
        "months = 24",
        "amount_cents = 1",
        "currency = 'PLN'",
        "ladder_version = 1",
        "tier = '1TB'",
        "approved_at = approved_at - 31536000",
        "recurring = 1",
    ]
    .into_iter()
    .enumerate()
    {
        let id = format!("ck_{n}");
        let key = paid(&db, &id, 1);
        db.exec(&format!("update checkouts set {change} where id = '{id}'"));
        let (status, said) = Ask::new(&pem, &id, &key).send(&svc, T + 1);
        assert_eq!(status, 500, "{change}: {said}");
    }
}

/// The seal, the months and the key of somebody else's paid checkout, under an id of one's own, and one's own
/// key on somebody else's row.
#[test]
fn a_row_copied_from_another_customer_gets_nothing() {
    let (svc, db, pem) = strict();
    let theirs = paid(&db, "ck_theirs", 12);
    let (mine, hash) = crate::payments::new_issue_key();
    db.exec(
        "insert into checkouts(id, tier, method, months, amount_cents, status, created_at, approved_at, currency, issue_key_hash, mac) \
         select 'ck_copy', tier, method, months, amount_cents, status, created_at, approved_at, currency, issue_key_hash, mac from checkouts where id = 'ck_theirs'",
    );
    assert_eq!(
        Ask::new(&pem, "ck_copy", &theirs).send(&svc, T).0,
        500,
        "another id"
    );
    db.exec(&format!(
        "update checkouts set issue_key_hash = '{hash}' where id = 'ck_theirs'"
    ));
    assert_eq!(
        Ask::new(&pem, "ck_theirs", &mine).send(&svc, T).0,
        500,
        "another key"
    );
}

/// The payments' database is put back to before the months were taken, with its true seals: the count in the
/// other database stands.
#[test]
fn months_that_were_taken_do_not_come_back_with_an_older_row() {
    let (svc, db, pem) = strict();
    let key = paid(&db, "ck_1", 1);
    assert_eq!(Ask::new(&pem, "ck_1", &key).send(&svc, T).0, 200);
    db.exec("update checkouts set tokens_issued = 0");
    db.exec("delete from token_issues");
    let (status, said) = Ask::new(&pem, "ck_1", &key).send(&svc, T + 1);
    assert_eq!(
        (status, said["error"].as_str()),
        (409, Some("already_issued")),
        "{said}"
    );
    // and the other way round: the note is gone, the row says what it gave
    db.exec("update checkouts set tokens_issued = 1");
    db.exec("delete from issued_months");
    let (_, said) = Ask::new(&pem, "ck_1", &key).send(&svc, T + 2);
    assert_eq!(said["error"], "already_issued", "{said}");
}

/// The server is cut between its two counts: the customer asks again and has the month, once.
#[test]
fn a_cut_between_the_two_counts_costs_the_customer_nothing() {
    let (svc, db, pem) = strict();
    let key = paid(&db, "ck_1", 1);
    let ask = Ask::new(&pem, "ck_1", &key);
    db.fail_once("insert into token_issues");
    assert!(ask.send(&svc, T).0 >= 500);
    db.assert_spent();
    assert_eq!(
        db.count("from issued_months where issued = 1"),
        1,
        "counted beside the drives"
    );
    assert_eq!(months_of(&db, "ck_1").as_deref(), Some("0"), "and not here");
    // somebody else's request in between does not take it
    let other = Ask::new(&pem, "ck_1", &key);
    assert_eq!(other.send(&svc, T + 1).1["error"], "already_issued");
    let (status, said) = ask.send(&svc, T + 2);
    assert_eq!(status, 200, "{said}");
    assert_eq!(months_of(&db, "ck_1").as_deref(), Some("1"));
    assert_eq!(
        ask.send(&svc, T + 3).1["blind_signatures"],
        said["blind_signatures"]
    );
    assert_eq!(db.count("from issued_months where issued = 1"), 1);
}

/// The payment went back to the bank, and somebody sets the row to paid again.
#[test]
fn a_payment_that_was_taken_back_stays_taken_back() {
    let (svc, db, pem) = strict();
    let key = paid(&db, "ck_1", 12);
    let fx = crate::payments::Fx {
        currency: "EUR",
        eur_cents: None,
    };
    let back = crate::payments::record_reversal(
        &svc,
        "ck_1",
        "chargeback",
        2990,
        Some("dp_1".into()),
        fx,
        T,
        None,
    );
    assert!(ready(back).is_ok());
    db.exec("update checkouts set status = 'approved'");
    db.exec("delete from payment_events");
    let (_, said) = Ask::new(&pem, "ck_1", &key).send(&svc, T + 1);
    assert_eq!(said["error"], "not_paid", "{said}");
}

/// Somebody changes his own order while its payment is on the way: one month ordered, twelve in the row.
#[test]
fn an_order_that_changed_before_it_was_paid_is_not_approved() {
    let (svc, db, _) = strict();
    let order = crate::money_seal::Order {
        id: "ck_1".into(),
        tier: "100GB".into(),
        method: "card".into(),
        months: 1,
        amount_cents: 99,
        currency: Some("EUR".into()),
        renews: None,
        provider: None,
        recurring: false,
        tokens_only: true,
        ladder_version: None,
    };
    let (_, public) = azlin_proto::claim::generate();
    let named = json!({"claim_key": azlin_proto::b64(&public)});
    let claim_key = crate::claim_key::ClaimKey::of_order(&named)
        .unwrap_or_else(|e| panic!("a claim key: {}", e.status))
        .to_row(&master(), "ck_1");
    db.exec(&format!(
        "insert into checkouts(id, tier, method, months, amount_cents, status, created_at, currency, tokens_only, claim_key, mac) \
         values('ck_1', '100GB', 'card', 1, 99, 'pending', {T}, 'EUR', 1, '{claim_key}', '{}')",
        seal(&master(), &order.msg())
    ));
    for change in [
        "months = 12",
        "tier = '1TB'",
        "amount_cents = 1",
        "tokens_only = 0",
        "recurring = 1",
        "ladder_version = 1",
        "claim_key = null",
    ] {
        db.exec(&format!("update checkouts set {change}"));
        let e = ready(crate::payments::approve(&svc, "ck_1", T)).expect_err(change);
        assert_eq!(e.status, 500, "{change}");
        assert_eq!(
            db.count("from payment_events"),
            0,
            "{change}: nothing is booked"
        );
        db.exec("update checkouts set months = 1, tier = '100GB', amount_cents = 99, tokens_only = 1, recurring = 0, ladder_version = null");
        db.exec(&format!("update checkouts set claim_key = '{claim_key}'"));
    }
    ready(crate::payments::approve(&svc, "ck_1", T)).expect("as it was ordered");
    assert_eq!(
        db.count("from checkouts where status = 'approved' and mac is not null"),
        1
    );
    // the seal is another one now: what it may take
    let r = db.column("select issue_key_hash from checkouts");
    let sale = Sale {
        id: "ck_1".into(),
        tier: "100GB".into(),
        months: 1,
        issue_key_hash: r[0].clone(),
        approved_at: Some(azlin_proto::units::UnixSecs::new(
            azlin_proto::time::day_start(T),
        )),
        recurring: false,
        amount_cents: 99,
        currency: Some("EUR".into()),
        ladder_version: None,
    };
    let mac = db.column("select mac from checkouts")[0].clone();
    assert!(azlin_proto::rowsig::mac_ok(
        &[master()],
        &sale.msg(),
        mac.as_deref()
    ));
}

/// The row of an unpaid order of one month: `claim_key` and `mac` as SQL has them.
fn ordered(db: &Sqlite, id: &str, claim_key: &str, mac: &str) {
    db.exec(&format!(
        "insert into checkouts(id, tier, method, months, amount_cents, status, created_at, currency, tokens_only, claim_key, mac) \
         values('{id}', '100GB', 'card', 1, 99, 'pending', {T}, 'EUR', 1, {claim_key}, {mac})"
    ));
}

/// What the server seals on the order that [`ordered`] writes.
fn seal_of_the_order(id: &str) -> String {
    let order = crate::money_seal::Order {
        id: id.into(),
        tier: "100GB".into(),
        method: "card".into(),
        months: 1,
        amount_cents: 99,
        currency: Some("EUR".into()),
        renews: None,
        provider: None,
        recurring: false,
        tokens_only: true,
        ladder_version: None,
    };
    format!("'{}'", seal(&master(), &order.msg()))
}

/// Every order names the key that its drive is sealed to. One without it would be paid for a drive that nobody can open: it
/// is not approved and not booked, and it stays as it is, so that the provider's next try finds it again.
#[test]
fn an_order_without_a_claim_key_is_refused_and_never_booked() {
    let (svc, db, _) = strict();
    ordered(&db, "ck_1", "null", &seal_of_the_order("ck_1"));
    let e = ready(crate::payments::approve(&svc, "ck_1", T)).expect_err("not approved");
    assert_eq!(e.status, 500);
    assert_eq!(db.count("from payment_events"), 0, "nothing is booked");
    assert_eq!(db.count("from checkouts where status = 'pending'"), 1);
}

/// There is no switch that lets a row without a seal through: not for an order, and not for a voucher.
#[test]
fn an_order_or_voucher_without_a_seal_is_refused() {
    let (svc, db, _) = strict();
    let (_, public) = azlin_proto::claim::generate();
    let named = json!({"claim_key": azlin_proto::b64(&public)});
    let claim_key = crate::claim_key::ClaimKey::of_order(&named)
        .unwrap_or_else(|e| panic!("a claim key: {}", e.status))
        .to_row(&master(), "ck_1");
    ordered(&db, "ck_1", &format!("'{claim_key}'"), "null");
    let e = ready(crate::payments::approve(&svc, "ck_1", T)).expect_err("not approved");
    assert_eq!(e.status, 500);
    assert_eq!(db.count("from payment_events"), 0, "nothing is booked");

    seed_drive(&db, "active", T + 30 * DAY, T);
    let until = db.column("select period_until from drives where id = 'd_x'");
    let body = json!({"code": new_voucher(&db, 1, false), "drive_id": "d_x"}).to_string();
    let r = ready(svc.handle(call("POST", "/v1/vouchers/redeem", &body), T));
    assert_eq!(r.status, 500, "{}", body_of(&r));
    assert_eq!(db.count("from vouchers where redeemed = 1"), 0);
    let after = db.column("select period_until from drives where id = 'd_x'");
    assert_eq!(after, until, "the drive has no month more");
}

/// A key of one's own in `issuer_keys` would make every token signed with it worth a month.
#[test]
fn a_token_of_a_key_that_somebody_put_there_is_worth_nothing() {
    let (svc, db, _) = strict();
    svc.state.lock().unwrap().issuer_keys.clear();
    seed_drive(&db, "active", T + 30 * DAY, T);
    // `period_token` writes its issuer's key without a seal, as somebody with the database's token would
    let body = period_token(&db);
    let redeem = |now| {
        ready(svc.handle(
            call("POST", "/v1/drives/d_x/redeem", &body.to_string()),
            now,
        ))
    };
    let r = redeem(T);
    assert_eq!(r.status, 500, "{}", body_of(&r));
    assert_eq!(db.count("from period_tokens"), 0);
    let pem = db.column("select pubkey_pem from issuer_keys")[0]
        .clone()
        .expect("the key");
    let msg = crate::money_seal::issuer_msg("100GB", 2026, &pem);
    db.exec(&format!(
        "update issuer_keys set mac = '{}'",
        seal(&master(), &msg)
    ));
    assert_eq!(redeem(T + 1).status, 200, "a key this server published");
}

/// The note of a redeemed token is deleted: the token gives no second month.
#[test]
fn a_redeemed_token_gives_no_second_month_when_its_note_is_gone() {
    let (svc, db, _) = strict();
    svc.cfg.lock().unwrap().unsealed_rows_count = true;
    svc.state.lock().unwrap().issuer_keys.clear();
    seed_drive(&db, "active", T + 30 * DAY, T);
    let body = period_token(&db).to_string();
    let redeem = |now| ready(svc.handle(call("POST", "/v1/drives/d_x/redeem", &body), now));
    assert_eq!(redeem(T).status, 200);
    let until = db.column("select period_until from drives where id = 'd_x'");
    assert_eq!(redeem(T + 1).status, 200, "the lost answer is given again");
    db.exec("delete from period_tokens");
    let r = redeem(T + 2);
    assert_eq!(
        (r.status, body_of(&r)["error"].as_str()),
        (409, Some("token_used"))
    );
    assert_eq!(
        db.column("select period_until from drives where id = 'd_x'"),
        until,
        "one month"
    );
    // what stands beside the payments names no drive
    assert_eq!(db.column("select nonce_hash from spent_tokens").len(), 1);
    assert_eq!(
        db.tables_holding("d_x")
            .iter()
            .filter(|t| t.as_str() == "spent_tokens")
            .count(),
        0
    );
}

fn new_voucher(db: &Sqlite, months: i64, mac: bool) -> String {
    let code = azlin_proto::voucher::generate();
    let hash = azlin_proto::voucher::hash(&azlin_proto::voucher::normalize(&code).expect("a code"));
    let mac = if mac {
        format!(
            "'{}'",
            seal(&master(), &voucher_msg(&hash, None, Some(months), Some(0)))
        )
    } else {
        "null".into()
    };
    db.exec(&format!(
        "insert into vouchers(code_hash, tier, months, value_cents, channel, mac) values('{hash}', null, {months}, 0, 'site', {mac})"
    ));
    code
}

#[test]
fn a_voucher_is_worth_what_it_was_made_for_and_once() {
    let (svc, db, _) = strict();
    seed_drive(&db, "active", T + 30 * DAY, T);
    let redeem = |code: &str, now| {
        let body = json!({"code": code, "drive_id": "d_x"}).to_string();
        ready(svc.handle(call("POST", "/v1/vouchers/redeem", &body), now))
    };
    assert_eq!(
        redeem(&new_voucher(&db, 1200, false), T).status,
        500,
        "made by hand"
    );
    let code = new_voucher(&db, 1, true);
    db.exec("update vouchers set months = 24 where mac is not null");
    assert_eq!(
        redeem(&code, T).status,
        500,
        "worth more than it was made for"
    );
    db.exec("update vouchers set months = 1 where mac is not null");
    let r = redeem(&code, T);
    assert_eq!(r.status, 200, "{}", body_of(&r));
    let until = db.column("select period_until from drives where id = 'd_x'");
    db.exec("update vouchers set redeemed = 0");
    let r = redeem(&code, T + 60);
    assert_eq!(
        (r.status, body_of(&r)["error"].as_str()),
        (400, Some("voucher_invalid"))
    );
    assert_eq!(
        db.column("select period_until from drives where id = 'd_x'"),
        until
    );
}

/// A redemption that failed before it gave anything leaves the voucher good.
#[test]
fn a_voucher_whose_redemption_was_cut_can_be_redeemed() {
    let (svc, db, _) = strict();
    seed_drive(&db, "active", T + 30 * DAY, T);
    let code = new_voucher(&db, 1, true);
    let body = json!({"code": code, "drive_id": "d_x"}).to_string();
    let redeem = |now| ready(svc.handle(call("POST", "/v1/vouchers/redeem", &body), now));
    db.fail_once("update vouchers set redeemed = 1");
    assert!(redeem(T).status >= 500);
    db.assert_spent();
    assert_eq!(redeem(T + 1).status, 200);
    assert_eq!(
        db.count("from entitlement_marks where kind = 'voucher' and finished = 1"),
        1
    );
}

/// The token master is changed: what this server sealed is sealed again, or a paid order and a voucher would be
/// worth nothing once the old master is gone. A row that somebody changed is not made good by it.
#[test]
fn a_new_master_seals_what_the_old_one_sealed_and_nothing_else() {
    let (svc, db, _) = strict();
    paid(&db, "co_1", 3);
    paid(&db, "co_2", 3);
    db.exec("update checkouts set months = 1200 where id = 'co_2'");
    new_voucher(&db, 1, true);
    let next = azlin_proto::master::MasterKey::new(1, [8; 32]);
    let want = Resealed { sealed: 2, left: 1 };
    let old = [master()];
    assert_eq!(
        ready(reseal(&svc.db, &svc.db, &old, &next)).expect("it answers"),
        want
    );
    assert_eq!(
        ready(reseal(&svc.db, &svc.db, &[next.clone()], &next)).expect("it answers"),
        want,
        "the new seals verify"
    );
    let none = Resealed { sealed: 0, left: 3 };
    assert_eq!(
        ready(reseal(&svc.db, &svc.db, &old, &next)).expect("it answers"),
        none,
        "the old master made none of them"
    );
}
