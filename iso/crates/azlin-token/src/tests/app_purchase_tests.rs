//! The app buys from this server: the client of `libs/cloud-kit`, as the apps ship it, against this server's router, in
//! process, on a real SQLite, with a Stripe that signs its webhooks. No request and no answer is written down here by hand,
//! so a field that only one side renamed fails.

use std::sync::Mutex;

use azcloud_kit::token::{
    CheckoutFor, CheckoutStatus, CheckoutVia, IssueAnswer, OptionsQuery, Paid, Quote, TokenError,
    TokenServer,
};
use azcloud_kit::vault::RenewalLock;
use azcloud_kit::{period, ClaimKey};
use azlin_contract::credits::TopupAnswer;
use azlin_contract::RenewalSignup;
use azlin_proto::units::UnixSecs;
use azlin_regbase::{RegionId, RegionSet};
use azul_storage::{HttpCall, HttpReply, Transport};
use serde_json::{json, Value};

use crate::credits_world::Server;
use crate::paid::{redeem, Plans};
use crate::price_tests::{decided, T0};
use crate::sqlite_db::priced_sqlite;
use crate::tests::ready;
use crate::Request;

const BASE: &str = "https://token.azlin.io";
const YEAR: i64 = 2026;
const EARLIER_KEY: &str = "ik_earlier";

/// The order of somebody who has nothing yet: it takes room in the cluster, so it is only sold while there is some.
const FIRST: CheckoutFor<'static> = CheckoutFor::PeriodTokens { upgrade: true };
/// More months for somebody who has files here.
const MORE: CheckoutFor<'static> = CheckoutFor::PeriodTokens { upgrade: false };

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

/// A shop that sells 1TB: a signed price list, an issuer key, cash by post, and
/// an earlier checkout whose price lock is free.
fn shop() -> Wire {
    let (svc, db) = priced_sqlite(&[(decided(1, 0), true)]);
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

/// What the paid order `id` brought, opened with the key of the app.
fn brought(client: &TokenServer<'_>, id: &str, claim: &ClaimKey) -> (RenewalSignup, Paid) {
    match client.checkout_status(id, claim).expect("a status") {
        CheckoutStatus::Renewal(months, paid) => (*months, paid),
        other => panic!("paid, and no months: {other:?}"),
    }
}

/// Orders 1TB for a year by card, pays, and opens what comes back.
fn buy(shop: &Wire) -> (ClaimKey, String, RenewalSignup, Paid) {
    let client = shop.client();
    let claim = ClaimKey::generate().expect("a key");
    let (order, _) = client
        .checkout_via(&shown(), &by_card(), &claim, FIRST)
        .expect("an order");
    let id = order.checkout_id;
    let waiting = client.checkout_status(&id, &claim).expect("a status");
    assert_eq!(waiting, CheckoutStatus::Pending);
    // the order's own answer is the one with the page
    shop.calls.lock().unwrap().pop();
    shop.pay();
    shop.later(60);
    let (months, paid) = brought(&client, &id, &claim);
    assert_eq!((paid.months, paid.tier.as_str()), (12, "1TB"));
    (claim, id, months, paid)
}

/// The whole of it: the ways to pay, the order, the payment, the months opened with the key that the app made, and the first
/// of them on an account.
#[test]
fn the_app_buys_months_and_puts_one_on_its_account() {
    let shop = shop();
    let client = shop.client();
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

    let (claim, id, months, _) = buy(&shop);
    let months = months.period_tokens;
    assert_eq!(
        (months.checkout_id.as_str(), months.months),
        (id.as_str(), 12)
    );
    // the row keeps no key once it is paid, and the sealed text opens for thirty days
    let kept = "from checkouts where claim_key is not null and id != 'ck_earlier'";
    assert_eq!(shop.server.db.count(kept), 0);
    let stranger = ClaimKey::generate().expect("a key");
    assert!(matches!(
        client.checkout_status(&id, &stranger),
        Ok(CheckoutStatus::Unopenable(_))
    ));

    // a month's token: hidden, signed, and shown for an account
    let keys = client.issuer_keys().expect("the issuer's keys");
    let key = keys
        .iter()
        .find(|k| k.tier == "1TB")
        .expect("a key for 1TB");
    let issuer = period::Issuer::new(&key.tier, key.year, &key.public_key_pem).expect("a key");
    let hidden = issuer.blind().expect("blinded");
    let ask = [hidden.message().to_string()];
    let signed = client
        .issue_period_tokens(&id, &months.issue_key, &key.key_id, &ask)
        .expect("signed");
    let IssueAnswer::Signed(signed) = signed else {
        panic!("not signed: {signed:?}");
    };
    let month = issuer
        .finalize(&hidden, &signed.signatures[0])
        .expect("a token");
    let mut shows = serde_json::to_value(&month).expect("JSON");
    shows["account"] = json!("0a".repeat(16));
    let plans = Plans {
        regions: RegionSet::new(vec![RegionId::new(1)]).unwrap(),
    };
    let now = UnixSecs::new(shop.now());
    let r = ready(redeem(&shop.server.svc, &plans, &shows, now)).unwrap_or_else(|refused| refused);
    assert_eq!(r.status, 200, "{}", String::from_utf8_lossy(&r.body));
    let db = &shop.server.db;
    assert_eq!(db.count("from paid_accounts where tier = '1TB'"), 1);

    shop.later(29 * 86_400);
    assert_eq!(brought(&client, &id, &claim).0.period_tokens.months, 12);
    shop.all_understood();
}

/// The calls around a purchase that the tests above do not make: each is answered, or refused with the
/// word the client's contract has for it, never for a route or a field this server does not know.
#[test]
fn the_apps_other_calls_are_understood() {
    let shop = shop();
    let (claim, id, months, _) = buy(&shop);
    let client = shop.client();
    // the receipt, once the sale is in the books
    shop.later(600);
    shop.server.svc_tick(shop.now() as u64);
    let (_, paid) = brought(&client, &id, &claim);
    let receipt = paid.receipt.expect("a receipt");
    assert_eq!(
        (receipt.gross_cents, receipt.country.as_str()),
        (5999, "DE")
    );
    assert_eq!(receipt.checkout_id.as_str(), id);
    // a year that was paid at once has no plan to end or to confirm
    let code = |e: TokenError| match e {
        TokenError::Refused { code, .. } => code,
        other => panic!("{other:?}"),
    };
    let issue_key = &months.period_tokens.issue_key;
    assert_eq!(
        client.cancel_plan(&id, issue_key).map_err(code),
        Err("not_recurring".into())
    );
    assert_eq!(
        client.plan_action(&id, issue_key).map_err(code),
        Err("not_recurring".into())
    );
    // an order that goes on in the browser
    let (order, _) = client
        .checkout_via(&shown(), &by_card(), &claim, MORE)
        .expect("an order");
    let surface = client
        .checkout_surface(&order.checkout_id, "browser")
        .expect("a page");
    assert!(surface.pointer("/surface/url").is_some(), "{surface}");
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

/// The next year, at the price of the first one: the renewal names the earlier order.
#[test]
fn the_app_renews_and_reads_its_months() {
    let shop = shop();
    let (_, first, months, _) = buy(&shop);
    let lock = lock(&first, &months.period_tokens.issue_key);
    let client = shop.client();
    for kind in [CheckoutFor::Renewal(&lock), MORE] {
        let claim = ClaimKey::generate().expect("a key");
        let (order, _) = client
            .checkout_via(&shown(), &by_card(), &claim, kind)
            .expect("an order");
        shop.pay();
        shop.later(60);
        let (months, _) = brought(&client, &order.checkout_id, &claim);
        assert_eq!(months.period_tokens.months, 12, "{kind:?}");
        assert_eq!(months.period_tokens.checkout_id, order.checkout_id);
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
        .checkout_via(&shown(), &by_card(), &claim, FIRST)
        .expect("an order");
    let ended = client.abandon_checkout(&order.checkout_id).expect("ended");
    assert!(ended.is_over(), "{ended:?}");
    assert!(matches!(
        client.checkout_status(&order.checkout_id, &claim),
        Ok(CheckoutStatus::Gone(_))
    ));
    let claim = ClaimKey::generate().expect("a key");
    let (order, answer) = client
        .checkout_cash(&shown(), "DE", None, true, &claim, FIRST)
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

/// The letter with the cash is opened seven weeks later: the key still waits, and the months are there.
#[test]
fn an_order_paid_by_cash_weeks_later_opens() {
    let shop = shop();
    shop.server.svc.cfg.lock().unwrap().webhook_secret = Some("whsec_cash".into());
    let client = shop.client();
    let claim = ClaimKey::generate().expect("a key");
    let (order, _) = client
        .checkout_cash(&shown(), "DE", None, true, &claim, FIRST)
        .expect("an order by cash");
    let id = order.checkout_id;
    shop.later(49 * 86_400);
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
    assert_eq!(brought(&client, &id, &claim).0.period_tokens.months, 12);
}

/// A key in the row that does not prove itself or does not read - another one put there, a text from
/// nowhere - stops the approval: nothing is booked, the provider asks again, and the operator hears it before anybody
/// pays. Repaired, the order brings its months.
#[test]
fn an_order_whose_key_does_not_read_is_never_sold() {
    let stranger = ClaimKey::generate().expect("a key").public_base64();
    let elsewhere = crate::claim_key_tests::row("ck_other", &[9; 32]);
    for bad in [stranger, elsewhere, "nonsense".into(), String::new()] {
        let shop = shop();
        let client = shop.client();
        let claim = ClaimKey::generate().expect("a key");
        let (order, _) = client
            .checkout_via(&shown(), &by_card(), &claim, FIRST)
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
        assert_eq!(
            client.checkout_status(&id, &claim),
            Ok(CheckoutStatus::Pending)
        );
        db.exec(&format!(
            "update checkouts set claim_key = '{good}' where id = '{id}'"
        ));
        assert!(shop.deliver(&events).iter().all(|s| *s == 200));
        assert_eq!(brought(&client, &id, &claim).0.period_tokens.months, 12);
    }
}

/// The token master is replaced while one order waits for its money and a paid one for its app. Both
/// go on under the new one; without the tick's step both would end thirteen hours later.
#[test]
fn a_new_token_master_ends_no_order_that_waits_or_is_paid() {
    for ticks in [true, false] {
        let shop = shop();
        let client = shop.client();
        let (claim, paid, ..) = buy(&shop);
        let (order, _) = client
            .checkout_via(&shown(), &by_card(), &claim, MORE)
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
        for order in [&order.checkout_id, &paid] {
            let stands = client.checkout_status(order, &claim);
            assert_eq!(
                matches!(stands, Ok(CheckoutStatus::Renewal(..))),
                ticks,
                "{stands:?}"
            );
        }
    }
}

/// Another text in the place of the sealed sign-up reaches no app: not even one sealed to the app's own
/// key, which anybody who knows the key can make.
#[test]
fn a_sign_up_somebody_else_sealed_is_not_handed_out() {
    let shop = shop();
    let (claim, id, ..) = buy(&shop);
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
/// refused, and nobody gets the other's months.
#[test]
fn another_key_under_one_idempotency_key_is_refused() {
    let shop = shop();
    let order = |claim: &ClaimKey| {
        let body = json!({"tier": "1TB", "method": "sepa", "months": 12, "claim_kem": claim.public_base64(),
                          "grant": "period_tokens", "upgrade": true, "shown": shown().shown(FIRST)});
        let req = crate::asks::keyed(
            crate::tests::post("/v1/checkout", &body.to_string()),
            crate::asks::KEY,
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
