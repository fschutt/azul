//! The app buys from this server: azul's own client of the token server (`libs/cloud-kit`, as AzDrive
//! ships it) against this server's router, in process, on a real SQLite, with a Stripe that signs its
//! webhooks. No request and no answer is written down here by hand, so a field that only one side
//! renamed fails.
//!
//! The orders the client makes and the answers it got are the contract's fixture `purchase.json`, which
//! the client's own tests read in azul's repository. `AZ_BLESS=1` writes it into the azul checkout beside
//! this one.

use std::sync::{Arc, Mutex};

use azcloud_kit::token::{
    CheckoutFor, CheckoutStatus, CheckoutVia, OptionsQuery, Quote, TokenError, TokenServer,
};
use azcloud_kit::vault::RenewalLock;
use azcloud_kit::{period, ClaimKey, DriveBundle, SharedKeyring};
use azlin_contract::credits::TopupAnswer;
use azlin_proto::rowsig;
use azul_storage::keyring::{KeyringNamespace, MemoryKeyring};
use azul_storage::{HttpCall, HttpReply, Transport};
use serde_json::{json, Value};

use crate::credits_world::Server;
use crate::price_tests::{decided, T0};
use crate::sqlite_db::priced_sqlite;
use crate::tests::ready;
use crate::Request;

const BASE: &str = "https://token.azlin.io";
const YEAR: i64 = 2026;
/// The keys of the fixture's orders: a seed and a secret nobody uses.
const NEW_CLAIM: &str = "s3:ERERERERERERERERERERERERERERERERERERERERERE=";
const OLD_CLAIM: &str = "IiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIiIiI=";
const EARLIER_KEY: &str = "ik_earlier";

/// One call as it went over: method and path, what was sent, the status and the answer.
struct Call {
    what: String,
    sent: Value,
    status: u16,
    answer: Value,
}

/// The client's transport: straight into the router.
struct Wire {
    server: Server,
    now: Mutex<i64>,
    calls: Mutex<Vec<Call>>,
}

impl Wire {
    fn later(&self, seconds: i64) {
        *self.now.lock().unwrap() += seconds;
    }

    fn now(&self) -> i64 {
        *self.now.lock().unwrap()
    }

    fn client(&self) -> TokenServer<'_> {
        TokenServer::new(BASE, self)
            .expect("the token server")
            .with_retry_pause(std::time::Duration::ZERO)
    }

    fn last(&self) -> (Value, Value) {
        let calls = self.calls.lock().unwrap();
        let c = calls.last().expect("a call");
        (c.sent.clone(), c.answer.clone())
    }

    /// Stripe takes the money of the page the last order got, and says so.
    fn pay(&self) {
        let paid = self.paid_events();
        assert!(self.deliver(&paid).iter().all(|status| *status == 200));
    }

    /// Stripe's events about the money of the last order's page.
    fn paid_events(&self) -> Vec<Vec<u8>> {
        let (_, answer) = self.last();
        let url = answer.pointer("/surface/url").and_then(Value::as_str);
        let page = TopupAnswer {
            id: String::new(),
            url: url.expect("a page").into(),
            state: String::new(),
            code: None,
        };
        let (_, _, cents, currency, _) = self.server.session(&page);
        self.server
            .paid_events(&page, cents, &currency, self.now() as u64)
    }

    fn deliver(&self, events: &[Vec<u8>]) -> Vec<u16> {
        let now = self.now() as u64;
        events.iter().map(|e| self.server.deliver(e, now)).collect()
    }

    /// Every call was understood: no route this server lacks, no field it misses.
    fn all_understood(&self) {
        for c in self.calls.lock().unwrap().iter() {
            assert!(
                (200..300).contains(&c.status),
                "{}: {} {}",
                c.what,
                c.status,
                c.answer
            );
        }
    }
}

impl Transport for Wire {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        let path = call.url.strip_prefix(BASE).ok_or("another host")?;
        let (path, query) = path
            .split_once('?')
            .map_or((path, None), |(p, q)| (p, Some(q)));
        let mut headers = call.headers.clone();
        if !call.content_type.is_empty() {
            headers.push(("content-type".into(), call.content_type.clone()));
        }
        let method = call.method.as_str().to_string();
        let what = format!("{method} {path}");
        let req = Request {
            method,
            path: path.into(),
            query: query.map(Into::into),
            headers,
            body: call.body.clone(),
            client_ip: Some("192.0.2.7".into()),
        };
        let r = ready(self.server.svc.handle(req, self.now()));
        let json = |b: &[u8]| serde_json::from_slice(b).unwrap_or(Value::Null);
        self.calls.lock().unwrap().push(Call {
            what,
            sent: json(&call.body),
            status: r.status,
            answer: json(&r.body),
        });
        Ok(HttpReply {
            status: r.status,
            headers: r
                .headers
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            body: r.body,
        })
    }

    fn trust_class(&self) -> azul_storage::trust::TrustClass {
        azul_storage::trust::TrustClass::Azlin
    }
}

/// A shop that sells 1TB: a signed price list, one drive in its pool, an issuer key, cash by post, and
/// an earlier checkout whose price lock is free.
fn shop() -> Wire {
    let (svc, db) = priced_sqlite(&[(decided(1, 0), true)]);
    crate::pool_gate_tests::pool_x(&db);
    // and its pick-up ticket, which the pool writes with the drive
    let ticket = crate::token_hash(&crate::pool::claim_ticket(crate::sqlite_db::TOKEN));
    let master = azlin_proto::master::MasterKey::new(0, [7; 32]);
    let mac = rowsig::row_mac(&master, &rowsig::claim_msg("d_x", &ticket));
    db.exec(&format!(
        "insert into drive_claims(drive, ticket_hash, claims, mac) values('d_x', '{ticket}', 0, '{mac}')"
    ));
    let issuer = crate::blind::Issuer::generate_dev().expect("an issuer key");
    let key = format!("1TB/{YEAR}");
    {
        let mut cfg = svc.cfg.lock().unwrap();
        cfg.year = YEAR;
        cfg.issuer_keys
            .insert(key.clone(), issuer.to_pem().expect("a pem").into());
        let address = json!({"name": "Azlin", "lines": ["Example Street 1", "10115 Berlin"]});
        cfg.cash =
            crate::cash::CashConfig::from_parts(Some("k".into()), Some(&address.to_string()))
                .expect("an address");
    }
    svc.state.lock().unwrap().issuer_keys.insert(key, issuer);
    db.exec(&format!(
        "insert into checkouts(id, tier, method, months, amount_cents, status, created_at, ladder_version, currency, issue_key_hash) \
         values('ck_earlier', '1TB', 'card', 12, 5999, 'approved', {}, 1, 'EUR', '{}')",
        T0 - 300 * 86_400,
        crate::payments::issue_key_hash(EARLIER_KEY)
    ));
    Wire {
        server: Server::over(svc, db, (0, String::new())),
        now: Mutex::new(T0),
        calls: Mutex::default(),
    }
}

fn by_card() -> CheckoutVia<'static> {
    CheckoutVia {
        provider: "stripe",
        method: "card",
        surface: "page",
        vat_country: "DE",
        business_vat_id: None,
        withdrawal_consent: true,
        payer: &[],
    }
}

/// What the buyer reads in this shop: 1TB for EUR 59.99 a year, by list 1. It is the price of the free lock as well.
fn shown() -> Quote {
    Quote {
        list: 1,
        price: azlin_contract::Cents {
            amount: 5999,
            currency: azlin_contract::Currency::parse("EUR").expect("a currency"),
        },
        tier: "1TB".into(),
        months: 12,
        at_most: false,
    }
}

fn lock(checkout: &str, issue_key: &str) -> RenewalLock {
    RenewalLock {
        checkout_id: checkout.into(),
        tier: "1TB".into(),
        issue_key: issue_key.into(),
        ladder_version: None,
        kept_at: 0,
        used_by: None,
    }
}

/// Orders 1TB for a year by card, pays, and opens what comes back.
fn buy(shop: &Wire) -> (ClaimKey, String, DriveBundle) {
    let client = shop.client();
    let claim = ClaimKey::generate().expect("a key");
    let (order, _) = client
        .checkout_via(&shown(), &by_card(), &claim, CheckoutFor::NewDrive)
        .expect("an order");
    let id = order.checkout_id;
    let waiting = client.checkout_status(&id, &claim).expect("a status");
    assert_eq!(waiting, CheckoutStatus::Pending);
    // the order's own answer is the one with the page
    shop.calls.lock().unwrap().pop();
    shop.pay();
    shop.later(60);
    match client.checkout_status(&id, &claim).expect("a status") {
        CheckoutStatus::Approved(drive, paid) => {
            assert_eq!((paid.months, paid.tier.as_str()), (12, "1TB"));
            (claim, id, *drive)
        }
        other => panic!("paid, and no drive: {other:?}"),
    }
}

/// The whole of it: the price list, the ways to pay, the order, the payment, the drive opened with the
/// key the app made, kept as the app keeps it, its first refresh, its state, its months.
#[test]
fn the_app_buys_a_drive_and_opens_it() {
    let shop = shop();
    let client = shop.client();
    let news = client.tier_news_in("DE").expect("the price list");
    let tier = news
        .tiers
        .tiers
        .iter()
        .find(|t| t.id == "1TB")
        .expect("1TB is sold");
    assert!(tier.sells_months(12));
    let query = OptionsQuery {
        tier: "1TB",
        months: 12,
        country: "DE",
        currency: "EUR",
        surfaces: &["page", "browser"],
    };
    let offer = client
        .checkout_options(&query)
        .expect("an offer")
        .expect("ways to pay");
    let context = azul_pay::offer::OfferContext::for_token_url(BASE);
    let offer = azul_pay::offer::Offer::parse(&offer, &context).expect("the app reads the offer");
    let card = offer.providers.iter().flat_map(|p| &p.methods);
    assert!(
        card.into_iter().any(|m| m.method.as_str() == "card"),
        "{offer:?}"
    );

    let (claim, id, drive) = buy(&shop);
    assert_eq!(drive.drive_id(), "d_x");
    assert!(!drive.read_only);
    // the row keeps no key once it is paid, and the sealed text opens for thirty days
    let kept = "from checkouts where claim_key is not null and id != 'ck_earlier'";
    assert_eq!(shop.server.db.count(kept), 0);
    shop.later(29 * 86_400);
    assert!(matches!(
        client.checkout_status(&id, &claim),
        Ok(CheckoutStatus::Approved(..))
    ));
    let stranger = ClaimKey::generate().expect("a key");
    assert!(matches!(
        client.checkout_status(&id, &stranger),
        Ok(CheckoutStatus::Unopenable(_))
    ));

    // the app keeps the drive and refreshes it: the token of the sign-up is this server's
    let locks = azul_storage::testing::TempDir::new("app-purchase");
    let ring = SharedKeyring::with_lock_root(
        Arc::new(MemoryKeyring::new()),
        KeyringNamespace::azlin_shared(),
        locks.path(),
    );
    ring.keep_new_drive(&drive).expect("kept");
    let fresh = client
        .refresh(ring.spend("d_x").expect("a token"), None)
        .rotated()
        .expect("refreshed");
    assert_ne!(
        fresh.bundle().credentials.access_key_id,
        drive.credentials.access_key_id
    );
    let session = fresh.keep();
    assert_eq!(session.saved, Ok(()));
    let token = session.session.drive_token.as_str().to_string();
    let status = client.drive_status("d_x", &token).expect("a state");
    assert_eq!(status.tier.as_deref(), Some("1TB"));

    // the year it paid for: a month's token, blinded, signed, and spent on the drive
    let months = drive.period_tokens.as_ref().expect("the months");
    assert_eq!(
        (months.checkout_id.as_str(), months.months),
        (id.as_str(), 12)
    );
    let keys = client.issuer_keys().expect("the issuer's keys");
    let key = keys
        .iter()
        .find(|k| k.tier == "1TB")
        .expect("a key for 1TB");
    let issuer = period::Issuer::new(&key.tier, key.year, &key.public_key_pem).expect("a key");
    let blinded = issuer.blind().expect("blinded");
    let signed = client
        .issue_period_tokens(
            &id,
            &months.issue_key,
            &key.key_id,
            &[blinded.message().to_string()],
        )
        .expect("signed");
    let azcloud_kit::token::IssueAnswer::Signed(signed) = signed else {
        panic!("not signed: {signed:?}");
    };
    let month = issuer
        .finalize(&blinded, &signed.signatures[0])
        .expect("a token");
    let until = client
        .redeem_period_token("d_x", &token, &month)
        .expect("redeemed");
    assert!(
        until > status.period_until,
        "{until:?} after {:?}",
        status.period_until
    );
    shop.all_understood();
}

/// Another computer picks the drive up with the ticket of the sign-up.
#[test]
fn another_computer_picks_the_drive_up() {
    let shop = shop();
    let (_, _, drive) = buy(&shop);
    let ticket = drive.claim.as_ref().expect("a ticket");
    let key = azlin_contract::IdempotencyKey::fresh([7; 16]);
    let family = shop
        .client()
        .claim_drive("d_x", &ticket.ticket, &key)
        .expect("picked up");
    assert_ne!(family.drive_token, drive.drive_token);
    assert!(shop
        .client()
        .drive_status("d_x", &family.drive_token)
        .is_ok());
    shop.all_understood();
}

/// The next year, at the price of the first one: the renewal names the earlier order, and its sealed
/// answer holds months and no drive.
#[test]
fn the_app_renews_and_reads_its_months() {
    let shop = shop();
    let (_, first, drive) = buy(&shop);
    let months = drive.period_tokens.as_ref().expect("the months");
    let lock = lock(&first, &months.issue_key);
    let client = shop.client();
    for kind in [
        CheckoutFor::Renewal(&lock),
        CheckoutFor::PeriodTokens { upgrade: false },
    ] {
        let claim = ClaimKey::generate().expect("a key");
        let (order, _) = client
            .checkout_via(&shown(), &by_card(), &claim, kind)
            .expect("an order");
        shop.pay();
        shop.later(60);
        match client
            .checkout_status(&order.checkout_id, &claim)
            .expect("a status")
        {
            CheckoutStatus::Renewal(renewal, _) => {
                assert_eq!(renewal.period_tokens.months, 12, "{kind:?}");
                assert_eq!(renewal.period_tokens.checkout_id, order.checkout_id);
            }
            other => panic!("{kind:?}: no months: {other:?}"),
        }
    }
    shop.all_understood();
}

/// What ends an order before it is paid, and an order by cash with its code and its address.
#[test]
fn the_app_gives_an_order_up_and_orders_by_cash() {
    let shop = shop();
    let client = shop.client();
    let claim = ClaimKey::generate().expect("a key");
    let (order, _) = client
        .checkout_via(&shown(), &by_card(), &claim, CheckoutFor::NewDrive)
        .expect("an order");
    let ended = client.abandon_checkout(&order.checkout_id).expect("ended");
    assert!(ended.is_over(), "{ended:?}");
    assert!(matches!(
        client.checkout_status(&order.checkout_id, &claim),
        Ok(CheckoutStatus::Gone(_))
    ));
    let claim = ClaimKey::generate().expect("a key");
    let (order, answer) = client
        .checkout_cash(&shown(), "DE", None, true, &claim, CheckoutFor::NewDrive)
        .expect("an order by cash");
    assert!(
        answer["activation_code"]
            .as_str()
            .is_some_and(|c| !c.is_empty()),
        "{answer}"
    );
    assert!(answer["mail_to"]["lines"].is_array(), "{answer}");
    assert_eq!(
        client.checkout_status(&order.checkout_id, &claim),
        Ok(CheckoutStatus::Pending)
    );
    shop.all_understood();
}

/// The calls around a purchase that the tests above do not make: each is answered, or refused with the
/// word the client's contract has for it, never for a route or a field this server does not know.
#[test]
fn the_apps_other_calls_are_understood() {
    let shop = shop();
    let (claim, id, drive) = buy(&shop);
    let client = shop.client();
    let token = drive.drive_token.as_str();
    let key = |n: u8| azlin_contract::IdempotencyKey::fresh([n; 16]);
    let code = |e: TokenError| match e {
        TokenError::Refused { code, .. } => code,
        other => panic!("{other:?}"),
    };
    // the receipt, once the sale is in the books
    shop.later(600);
    shop.server.svc_tick(shop.now() as u64);
    let paid = client.checkout_paid(&id).expect("an answer").expect("paid");
    let receipt = paid.receipt.expect("a receipt");
    assert_eq!(
        (receipt.gross_cents, receipt.country.as_str()),
        (5999, "DE")
    );
    assert_eq!(receipt.checkout_id.as_str(), id);
    // a year that was paid at once has no plan to end or to confirm
    let issue_key = &drive.period_tokens.as_ref().expect("the months").issue_key;
    assert_eq!(
        client.cancel_plan(&id, issue_key).map_err(code),
        Err("not_recurring".into())
    );
    assert_eq!(
        client.plan_action(&id, issue_key).map_err(code),
        Err("not_recurring".into())
    );
    let voucher = client.redeem_voucher("AZV-0000", Some(("d_x", token)), "", &key(1));
    assert_eq!(
        voucher.map_err(code).err().as_deref(),
        Some("voucher_invalid")
    );
    // a second device, and it goes again
    let laptop = client
        .add_member("d_x", token, Some("laptop"), &key(2))
        .expect("a member");
    let laptop = laptop["drive_token"].as_str().expect("a token");
    let you = client.drive_status("d_x", laptop).expect("a state").you;
    assert_eq!(you.as_deref(), Some("laptop"));
    client
        .remove_member("d_x", token, "laptop", &key(3))
        .expect("removed");
    assert!(client.drive_status("d_x", laptop).is_err());
    // the recovery key, and the drive found by it
    let recovery = azcloud_kit::RecoveryKey::derive_findable(b"a code of a test");
    client
        .set_recovery_key("d_x", token, &recovery.public_base64(), &key(4))
        .expect("set");
    assert_eq!(client.recovery_keys("d_x", token).expect("a list").len(), 1);
    let sign = |m: &[u8]| Ok(recovery.sign_base64(m));
    let found = client
        .recovery_lookup(&recovery.public_base64(), sign)
        .expect("a lookup");
    assert_eq!(found.len(), 1);
    // an order that goes on in the browser
    let (order, _) = client
        .checkout_via(
            &shown(),
            &by_card(),
            &claim,
            CheckoutFor::PeriodTokens { upgrade: false },
        )
        .expect("an order");
    let surface = client
        .checkout_surface(&order.checkout_id, "browser")
        .expect("a page");
    assert!(surface.pointer("/surface/url").is_some(), "{surface}");
    // every other device out
    let left = client.lockdown("d_x", token, &key(5)).expect("locked down");
    assert!(left["drive_token"].is_string(), "{left}");
    for c in shop.calls.lock().unwrap().iter() {
        let word = c.answer["error"].as_str().unwrap_or_default();
        assert!(
            !matches!(word, "not_found" | "bad_request"),
            "{}: {}",
            c.what,
            c.answer
        );
    }
}

/// The AzDrive of 9 December buys with the key it makes, and opens its drive.
#[test]
fn the_published_app_buys_with_its_old_key() {
    let shop = shop();
    let client = shop.client();
    let claim = ClaimKey::from_base64(OLD_CLAIM).expect("an old key");
    let new = CheckoutFor::NewDrive;
    let (order, _) = client
        .checkout_via(&shown(), &by_card(), &claim, new)
        .expect("an order");
    shop.pay();
    shop.later(60);
    let status = client.checkout_status(&order.checkout_id, &claim);
    assert!(
        matches!(status, Ok(CheckoutStatus::Approved(..))),
        "{status:?}"
    );
}

/// The letter with the cash is opened seven weeks later: the key still waits, and the drive opens.
#[test]
fn a_drive_paid_by_cash_weeks_later_opens() {
    let shop = shop();
    shop.server.svc.cfg.lock().unwrap().webhook_secret = Some("whsec_cash".into());
    let client = shop.client();
    let claim = ClaimKey::generate().expect("a key");
    let (order, _) = client
        .checkout_cash(&shown(), "DE", None, true, &claim, CheckoutFor::NewDrive)
        .expect("an order by cash");
    let id = order.checkout_id;
    shop.later(49 * 86_400);
    // the pool is refilled meanwhile: a drive that waits longer than its age is not sold
    let day = shop.now().div_euclid(86_400);
    let until = crate::pool::pool_period_until(day);
    let db = &shop.server.db;
    db.exec(&format!("update drive_pool set day = {day}"));
    db.exec(&format!(
        "update drives set period_until = {until} where id = 'd_x'"
    ));
    let body = json!({"event": "paid", "event_id": format!("cash-{id}"), "created_at": shop.now(),
                      "checkout_id": id, "amount_cents": 5999, "provider_ref": "cash"})
    .to_string();
    let mut activated = crate::tests::post("/v1/webhook/provider", &body);
    let signature = crate::payments::webhook_signature("whsec_cash", body.as_bytes());
    activated
        .headers
        .push((crate::payments::SIGNATURE_HEADER.into(), signature));
    let r = ready(shop.server.svc.handle(activated, shop.now()));
    assert_eq!(r.status, 200, "{}", String::from_utf8_lossy(&r.body));
    let status = client.checkout_status(&id, &claim);
    assert!(
        matches!(status, Ok(CheckoutStatus::Approved(..))),
        "{status:?}"
    );
}

/// A key in the row that does not prove itself or does not read - another one put there, a text from
/// nowhere - stops the approval: nothing is booked, no drive leaves the pool, the
/// provider asks again, and the operator hears it before anybody pays. Repaired, it is one drive.
#[test]
fn an_order_whose_key_does_not_read_is_never_sold_without_a_drive() {
    let stranger = ClaimKey::generate().expect("a key").public_base64();
    let elsewhere = crate::claim_key_tests::row("ck_other", &[9; 32]);
    for bad in [stranger, elsewhere, "nonsense".into(), String::new()] {
        let shop = shop();
        let client = shop.client();
        let claim = ClaimKey::generate().expect("a key");
        let new = CheckoutFor::NewDrive;
        let (order, _) = client
            .checkout_via(&shown(), &by_card(), &claim, new)
            .expect("an order");
        let id = order.checkout_id;
        let events = shop.paid_events();
        let db = &shop.server.db;
        let key = format!("select claim_key from checkouts where id = '{id}'");
        let good = db.column(&key).into_iter().flatten().next().expect("a key");
        let told = || {
            ready(crate::claim_key::problem(
                &shop.server.svc,
                crate::credits::Now::new(shop.now()),
            ))
        };
        assert_eq!(told(), None, "a good one");
        db.exec(&format!(
            "update checkouts set claim_key = '{bad}' where id = '{id}'"
        ));
        assert!(
            told().is_some_and(|t| t.contains("1 waiting order")),
            "{bad}"
        );
        let answers = shop.deliver(&events);
        assert!(
            answers.iter().any(|s| *s >= 500),
            "{bad}: Stripe asks again: {answers:?}"
        );
        assert_eq!(
            db.count(&format!(
                "from checkouts where id = '{id}' and status = 'pending'"
            )),
            1
        );
        assert_eq!(db.count("from signup_handoff"), 0);
        assert_eq!(db.count("from drive_pool"), 1, "the drive is still there");
        assert_eq!(
            client.checkout_status(&id, &claim),
            Ok(CheckoutStatus::Pending)
        );
        db.exec(&format!(
            "update checkouts set claim_key = '{good}' where id = '{id}'"
        ));
        assert!(shop.deliver(&events).iter().all(|s| *s == 200));
        let status = client.checkout_status(&id, &claim);
        assert!(
            matches!(status, Ok(CheckoutStatus::Approved(..))),
            "{bad}: {status:?}"
        );
    }
}

/// The token master is replaced while an order waits for its money and a paid drive for its app. Both
/// go on under the new one; without the tick's step both would end thirteen hours later.
#[test]
fn a_new_token_master_ends_no_order_and_no_paid_drive() {
    for ticks in [true, false] {
        let shop = shop();
        let client = shop.client();
        let (claim, paid, _) = buy(&shop);
        let kind = CheckoutFor::PeriodTokens { upgrade: false };
        let (order, _) = client
            .checkout_via(&shown(), &by_card(), &claim, kind)
            .expect("an order");
        let events = shop.paid_events();
        shop.server.rotate(shop.now() as u64);
        shop.later(300);
        if ticks {
            ready(crate::claim_key::prove_again(
                &shop.server.svc,
                crate::credits::Now::new(shop.now()),
            ))
            .expect("proven");
        }
        shop.later(14 * 3600);
        let now = shop.now();
        let told = ready(crate::claim_key::problem(
            &shop.server.svc,
            crate::credits::Now::new(now),
        ));
        assert_eq!(told.is_none(), ticks, "{told:?}");
        let answers = shop.deliver(&events);
        assert_eq!(answers.iter().all(|s| *s == 200), ticks, "{answers:?}");
        let months = client.checkout_status(&order.checkout_id, &claim);
        assert_eq!(
            matches!(months, Ok(CheckoutStatus::Renewal(..))),
            ticks,
            "{months:?}"
        );
        let drive = client.checkout_status(&paid, &claim);
        assert_eq!(
            matches!(drive, Ok(CheckoutStatus::Approved(..))),
            ticks,
            "{drive:?}"
        );
    }
}

/// Another text in the place of the sealed sign-up reaches no app: not even one sealed to the app's own
/// key, which anybody who knows the key can make.
#[test]
fn a_sign_up_somebody_else_sealed_is_not_handed_out() {
    let shop = shop();
    let (claim, id, _) = buy(&shop);
    let order = json!({"claim_kem": claim.public_base64()});
    let public = crate::claim_key::ClaimKey::of_order(&order).expect("the app's key");
    let forged = public.seal(&id, b"{}").expect("sealed");
    assert!(
        claim.open(&id, &forged).is_ok(),
        "the app alone would take it"
    );
    for text in [forged.clone(), format!("{forged} g0:00")] {
        shop.server
            .db
            .exec(&format!("update signup_handoff set sealed = '{text}'"));
        let status = shop.client().checkout_status(&id, &claim);
        assert!(status.is_err(), "asked again later: {status:?}");
    }
}

/// The same order sent again is the first one; with another key under the same idempotency key it is
/// refused, and nobody gets the other's drive.
#[test]
fn another_key_under_one_idempotency_key_is_refused() {
    let shop = shop();
    let order = |claim: &ClaimKey| {
        let body = json!({"tier": "1TB", "method": "sepa", "months": 12, "claim_kem": claim.public_base64(),
                          "shown": shown().shown(CheckoutFor::NewDrive)});
        let req = crate::grant_tests::keyed(
            crate::tests::post("/v1/checkout", &body.to_string()),
            crate::grant_tests::KEY,
        );
        ready(shop.server.svc.handle(req, T0)).status
    };
    let [first, second] = [(); 2].map(|()| ClaimKey::generate().expect("a key"));
    assert_eq!(
        [order(&first), order(&first), order(&second)],
        [201, 201, 422]
    );
    assert_eq!(
        shop.server
            .db
            .count("from checkouts where id != 'ck_earlier'"),
        1
    );
}

/// The orders of the fixture, each by the client's own code: `(what, which key)`.
const ORDERS: [(&str, &str); 6] = [
    ("a new drive, by a payment page", "new_claim"),
    ("a new drive, by an app of 9 December 2026", "old_claim"),
    ("a new drive, by a provider", "new_claim"),
    ("a new drive, by cash", "new_claim"),
    ("the next months under the price lock", "new_claim"),
    ("period tokens for a drive", "new_claim"),
];

fn order(client: &TokenServer<'_>, what: &str, claim: &ClaimKey) {
    let earlier = lock("ck_earlier", EARLIER_KEY);
    let (new, via) = (CheckoutFor::NewDrive, by_card());
    let sent = match what {
        "a new drive, by a provider" => {
            client.checkout_via(&shown(), &via, claim, new).map(|_| ())
        }
        "a new drive, by cash" => client
            .checkout_cash(&shown(), "DE", None, true, claim, new)
            .map(|_| ()),
        "the next months under the price lock" => client
            .checkout_via(&shown(), &via, claim, CheckoutFor::Renewal(&earlier))
            .map(|_| ()),
        "period tokens for a drive" => {
            let tokens = CheckoutFor::PeriodTokens { upgrade: false };
            client
                .checkout_via(&shown(), &via, claim, tokens)
                .map(|_| ())
        }
        _ => client.checkout(&shown(), "sepa", claim, new).map(|_| ()),
    };
    sent.unwrap_or_else(|e| panic!("{what}: {e}"));
}

/// The names an answer has, each with the kind of its value.
fn shape(v: &Value) -> Value {
    match v {
        Value::Object(o) => o.iter().map(|(k, v)| (k.clone(), shape(v))).collect(),
        Value::Array(a) => a.first().map_or(json!([]), |v| json!([shape(v)])),
        Value::String(_) => json!("text"),
        Value::Number(_) => json!("number"),
        Value::Bool(_) => json!("yes or no"),
        Value::Null => Value::Null,
    }
}

/// This server takes every order of the contract's fixture as it stands there, and its answers have
/// the fixture's fields. What it seals opens with the fixture's key, and so does the fixture's text.
#[test]
fn the_contracts_purchase_is_this_servers() {
    let claim = |which: &str| {
        let text = if which == "new_claim" {
            NEW_CLAIM
        } else {
            OLD_CLAIM
        };
        ClaimKey::from_base64(text).expect("a key")
    };
    let mut orders = Vec::new();
    let mut answers = Vec::new();
    for (what, which) in ORDERS {
        let shop = shop();
        order(&shop.client(), what, &claim(which));
        let (sent, answer) = shop.last();
        orders.push(json!({"what": what, "claim": which, "request": sent}));
        answers.push((shop, answer));
    }
    // the first order by a provider, paid
    let (shop, checkout) = &answers[2];
    let id = checkout["checkout_id"].as_str().expect("an id");
    shop.pay();
    shop.later(60);
    let client = shop.client();
    assert!(matches!(
        client.checkout_status(id, &claim("new_claim")),
        Ok(CheckoutStatus::Approved(..))
    ));
    let (_, approved) = shop.last();
    let sealed = approved["sealed_signup"].as_str().expect("sealed");
    let signup = claim("new_claim").open(id, sealed).expect("opens");
    let signup: Value = serde_json::from_str(&signup).expect("JSON");
    let made = json!({
        "new_claim": NEW_CLAIM,
        "old_claim": OLD_CLAIM,
        "orders": orders,
        "checkout": checkout,
        "approved": approved,
        "signup": signup,
    });
    if std::env::var("AZ_BLESS").is_ok_and(|v| v == "1") {
        let file = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../libs/contract/fixtures/purchase.json"
        );
        let text = serde_json::to_string_pretty(&made).expect("JSON") + "\n";
        std::fs::write(file, text).expect("the azul checkout beside this one");
        return;
    }
    let fixture = azlin_contract::fixture("purchase.json").expect("the fixture");
    let fixture: Value = serde_json::from_str(fixture).expect("JSON");
    assert_eq!(made["orders"], fixture["orders"], "the client's orders");
    for part in ["checkout", "approved", "signup"] {
        assert_eq!(shape(&made[part]), shape(&fixture[part]), "{part}");
    }
    // the text sealed when the fixture was written opens still, for its checkout
    let id = fixture["checkout"]["checkout_id"].as_str().expect("an id");
    let sealed = fixture["approved"]["sealed_signup"]
        .as_str()
        .expect("sealed");
    let opened = claim("new_claim").open(id, sealed).expect("opens");
    assert_eq!(
        serde_json::from_str::<Value>(&opened).expect("JSON"),
        fixture["signup"]
    );
}
