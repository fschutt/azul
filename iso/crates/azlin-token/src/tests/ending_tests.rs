//! Ending an order on a real SQLite, its months handed out and put on accounts through the server's own code. The question of
//! every test: does somebody who buys, uses and asks for his money back get an hour that he did not pay for?
//!
//! What the days of an account come to is in `ending_months_test.rs`.

use std::sync::{Arc, Mutex};

use azlin_proto::acme::{AcmeHttp, BoxFut, HttpRequest, Reply};
use azlin_regbase::{RegionId, RegionSet};
use serde_json::{json, Value};

use super::*;
use crate::blind::{client_blind, client_finalize, Issuer};
use crate::payments::{restore_reversal, Dated, Fx, Restored};
use crate::providers::{Mode, Providers, Secrets};
use crate::sqlite_db::{master_of_these_tests, Sqlite};
use crate::tests::{post, ready};
use crate::Request;

/// 2026-10-06, a day's start: the day of the orders.
const T: i64 = 1_791_244_800;
const DAY: i64 = 86_400;
const HOUR: i64 = 3_600;
/// 7.20 for 720 hours: a cent an hour.
const PRICE: i64 = 720;
const ANNA: &str = "0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a";

struct World {
    svc: Service<Sqlite>,
    db: Sqlite,
    pem: String,
}

fn world() -> World {
    static ISSUER: std::sync::OnceLock<Issuer> = std::sync::OnceLock::new();
    let issuer = ISSUER.get_or_init(|| Issuer::generate_dev().expect("an issuer key"));
    let pem = issuer.public_pem().expect("a pem");
    let (svc, db) = crate::sqlite_db::sqlite_service();
    svc.cfg.lock().unwrap().year = 2026;
    for id in ["100GB/2026", "1TB/2026"] {
        let key = Issuer::from_pem(&issuer.to_pem().expect("a pem")).expect("the key again");
        svc.state.lock().unwrap().issuer_keys.insert(id.into(), key);
    }
    World { svc, db, pem }
}

/// A paid order, as its buyer has it.
struct Bought {
    id: String,
    key: String,
    tier: &'static str,
}

impl World {
    /// An order of `months` months of `tier`, paid at `at`.
    fn buy_of(&self, tier: &'static str, id: &str, months: i64, at: i64) -> Bought {
        let (key, hash) = crate::payments::new_issue_key();
        let price = PRICE * months;
        self.db.exec(&format!(
            "insert into checkouts(id, tier, method, months, amount_cents, status, created_at, approved_at, currency, issue_key_hash) \
             values('{id}', '{tier}', 'card', {months}, {price}, 'approved', {at}, {at}, 'EUR', '{hash}'); \
             insert into payment_events(at, checkout_id, kind, amount_cents, vat_country) values({at}, '{id}', 'paid', {price}, 'DE')"
        ));
        let id = id.into();
        Bought { id, key, tier }
    }

    fn buy(&self, id: &str, months: i64, at: i64) -> Bought {
        self.buy_of("100GB", id, months, at)
    }

    /// The next month of `order`, as the app asks for it: the token, or the word of the refusal.
    fn month(&self, order: &Bought, now: i64) -> Result<Value, String> {
        let tier = order.tier;
        let (tok, blinded) = client_blind(&self.pem, tier, 2026).expect("blinded");
        let body = json!({"checkout_id": order.id, "issue_key": order.key, "key_id": format!("{tier}/2026"), "blinded": [blinded]});
        let asked = post("/v1/tokens/issue", &body.to_string());
        let r = ready(self.svc.handle(asked, now));
        let said: Value = serde_json::from_slice(&r.body).unwrap_or_default();
        if r.status != 200 {
            return Err(said["error"].as_str().unwrap_or("?").to_string());
        }
        let blind = said["blind_signatures"][0].as_str().expect("a signature");
        let (sig, randomizer) =
            client_finalize(&self.pem, tier, 2026, &tok, blind).expect("finalized");
        Ok(
            json!({"tier": tier, "year": 2026, "nonce": tok.nonce_hex, "signature": sig, "randomizer": randomizer}),
        )
    }

    /// Puts the month `token` on Anna's account, which gets the plan of it. The number that her app keeps.
    fn redeem(&self, token: &Value, now: i64) -> MonthNumber {
        let mut body = token.clone();
        body["account"] = json!(ANNA);
        body["change_tier"] = json!(true);
        let plans = paid::Plans {
            regions: RegionSet::new(vec![RegionId::new(1)]).unwrap(),
        };
        let answer = ready(paid::redeem(&self.svc, &plans, &body, Now::new(now)));
        let answer = answer.unwrap_or_else(|refused| refused);
        let said = String::from_utf8_lossy(&answer.body).into_owned();
        assert_eq!(answer.status, 200, "{said}");
        token["nonce"].as_str().unwrap().parse().unwrap()
    }

    /// The next month of `order` on Anna's account.
    fn put(&self, order: &Bought, now: i64) -> MonthNumber {
        self.redeem(&self.month(order, now).expect("a month"), now)
    }

    /// The days that Anna has from the day of the orders on.
    fn days(&self) -> i64 {
        let until = self.db.column("select period_until from paid_accounts")[0].clone();
        until.unwrap().parse::<i64>().unwrap() - T / DAY
    }

    fn books(&self) -> Books<'_, Sqlite> {
        let dbs = &self.svc.dbs;
        Books {
            biz: &dbs.biz,
            accounts: &dbs.accounts,
            ctl: &dbs.ctl,
        }
    }

    fn end(&self, order: &str, on: On<'_>, now: i64) -> Result<Settled, Refused> {
        let held = [master_of_these_tests()];
        ready(end(self.books(), &held, order, on, None, Now::new(now)))
    }

    fn ended(&self, order: &str, on: On<'_>, now: i64) -> Settled {
        self.end(order, on, now).expect("ended")
    }

    fn order_status(&self, id: &str) -> String {
        self.db
            .column(&format!("select status from checkouts where id = '{id}'"))[0]
            .clone()
            .unwrap()
    }
}

/// Money back in the middle of a payment: a month that is under way is given or taken, never both.
#[test]
fn an_order_that_ends_while_its_month_is_under_way_gives_no_free_month() {
    let w = world();
    let order = w.buy("ck_1", 12, T);
    // the end comes between the server's look at the order and its count of the month
    w.db.interleave(
        "update checkouts set tokens_issued",
        "update checkouts set status = 'reversed' where id = 'ck_1'",
    );
    assert_eq!(w.month(&order, T), Err("try_again".into()));
    assert_eq!(w.db.count("from token_issues"), 0, "nothing was handed out");
    assert_eq!(w.month(&order, T), Err("not_paid".into()));

    // the month was handed out and is on no account yet: it counts as used, and may still be put on one
    let w = world();
    let order = w.buy("ck_1", 12, T);
    let token = w.month(&order, T).unwrap();
    let s = w.ended("ck_1", On::Nobody, T + HOUR);
    assert_eq!((s.used_hours, s.due_cents), (720, 11 * PRICE));
    w.redeem(&token, T + HOUR);
    // the months that were not handed out come no more
    assert_eq!(w.month(&order, T + 31 * DAY), Err("not_paid".into()));

    // a month is counted while the end begins: the end stops the months first and sees it
    let w = world();
    w.buy("ck_1", 12, T);
    w.db.interleave(
        "insert into issued_months(ticket, issued, stopped)",
        "update checkouts set tokens_issued = 1 where id = 'ck_1'",
    );
    assert_eq!(w.ended("ck_1", On::Nobody, T).used_hours, 720);

    // and the other way round: the months were stopped before the server counts this one
    let w = world();
    let order = w.buy("ck_1", 12, T);
    let stop = format!(
        "insert into issued_months(ticket, issued, stopped) values('{}', 0, 1)",
        money_seal::ticket("ck_1")
    );
    w.db.interleave(
        "insert into issued_months(ticket, issued, last_request",
        &stop,
    );
    assert_eq!(w.month(&order, T), Err("try_again".into()));
    assert_eq!(w.month(&order, T), Err("not_paid".into()));
}

/// The clock of whoever types the command is behind: what was used stays used.
#[test]
fn a_clock_that_was_set_back_gives_nothing_back() {
    let w = world();
    let order = w.buy("ck_1", 1, T);
    let month = [w.put(&order, T)];
    let s = w.ended("ck_1", On::Months(&month), T - 20 * DAY);
    // the day on which it was paid is used
    assert_eq!((s.used_hours, s.due_cents), (24, PRICE - 24));
}

/// Cut, repeated, or its answer lost: the order ends once, and it is told the same again.
#[test]
fn an_order_ends_once_and_says_the_same_again() {
    let w = world();
    let order = w.buy("ck_1", 1, T);
    let month = [w.put(&order, T)];
    let other = w.buy("ck_2", 1, T);
    w.put(&other, T);
    assert_eq!(w.days(), 61);
    let on = On::Months(&month);
    let now = T + 40 * DAY;
    // cut before and after each of its steps, and run again: the days leave the account once
    for step in [
        "or ignore into ended_orders",
        "insert into issued_months",
        "insert into entitlement_marks",
        "update ended_orders set done",
    ] {
        w.db.drop_request_once(step);
        assert!(w.end("ck_1", on, now).is_err(), "{step}");
        w.db.lose_answer_once(step);
        assert!(w.end("ck_1", on, now).is_err(), "{step}");
        if !step.starts_with("or ignore") {
            assert_eq!(w.month(&order, now), Err("not_paid".into()), "{step}");
        }
    }
    w.db.assert_spent();
    let first = w.ended("ck_1", on, now);
    assert_eq!((first.used_hours, first.back_hours), (11 * 24, 19 * 24));
    assert_eq!(w.days(), 42);
    let later = w.ended("ck_1", On::Nobody, now + 9 * DAY);
    assert_eq!(
        (first.value_cents, first.due_cents),
        (later.value_cents, later.due_cents)
    );
    assert_eq!(w.days(), 42, "nothing more goes off");
    // what was asked of the provider is not due a second time while its answer is on the way
    w.db.exec(&format!(
        "insert into refund_requests(checkout_id, payment, cents, day) values('ck_1', 'pi_1', {}, 0)",
        first.due_cents
    ));
    assert_eq!(w.ended("ck_1", On::Nobody, now).due_cents, 0);
    // a refund that arrived is not due again, one that failed is, and the order stays ended
    let refund = |cents| {
        ready(crate::payments::record_reversal(
            &w.svc,
            "ck_1",
            "refund",
            cents,
            Some("re_1".into()),
            Fx {
                currency: "EUR",
                eur_cents: None,
            },
            now,
            None,
        ))
        .is_ok()
    };
    assert!(refund(first.due_cents));
    assert_eq!(w.ended("ck_1", On::Nobody, now).due_cents, 0);
    let event = w.db.column("select max(id) from payment_events")[0]
        .clone()
        .unwrap();
    let restored = ready(restore_reversal(
        &w.svc.dbs.biz,
        event.parse().unwrap(),
        Dated::Worker(Now::new(now)),
        None,
    ));
    assert!(matches!(restored, Ok(Restored::Booked { approved: false })));
    assert_eq!(w.order_status("ck_1"), "reversed");
    assert_eq!(w.ended("ck_1", On::Nobody, now).due_cents, first.due_cents);
    // an order that does not run has nothing to end
    w.db.exec("update checkouts set status = 'reversed' where id = 'ck_2'");
    assert!(matches!(
        w.end("ck_2", On::Nobody, now),
        Err(Refused::NotRunning(_))
    ));
    assert!(matches!(
        w.end("ck_0", On::Nobody, now),
        Err(Refused::NoOrder)
    ));
}

/// Anna has a month of 100 GB and buys one of 1 TB: her thirty small days become three big ones. RED when the small order pays
/// money for days that have become days of another plan.
#[test]
fn a_change_of_size_makes_no_money() {
    let w = world();
    let small = w.buy("ck_1", 1, T);
    let small = [w.put(&small, T)];
    let big = w.buy_of("1TB", "ck_2", 1, T);
    let big = [w.put(&big, T)];
    assert_eq!(w.days(), 33);
    let s = w.ended("ck_1", On::Months(&small), T);
    assert_eq!((s.back_hours, s.due_cents), (0, 0));
    assert_eq!(w.days(), 33);
    // the month of the bigger size goes back whole, and the three days stay
    let s = w.ended("ck_2", On::Months(&big), T);
    assert_eq!((s.back_hours, s.due_cents), (720, PRICE));
    assert_eq!(w.days(), 3);
}

/// Nobody ends an order from outside: the server has no address for it.
#[test]
fn no_route_ends_an_order() {
    let w = world();
    let order = w.buy("ck_1", 1, T);
    let body = json!({"issue_key": order.key, "name": "Ada", "code": "AZW1-ABCD"}).to_string();
    for path in [
        "/v1/checkout/ck_1/withdrawal",
        "/v1/checkout/ck_1/withdraw",
        "/withdraw",
    ] {
        for req in [
            post(path, &body),
            Request {
                method: "GET".into(),
                ..post(path, "")
            },
        ] {
            assert_eq!(ready(w.svc.handle(req, T)).status, 404, "{path}");
        }
    }
    assert_eq!(w.order_status("ck_1"), "approved");
}

pub(crate) type Calls = Arc<Mutex<Vec<String>>>;

/// The provider: every call noted, each answered with `status`.
struct Api {
    calls: Calls,
    status: Arc<Mutex<u16>>,
}

impl AcmeHttp for Api {
    fn send<'a>(&'a self, req: HttpRequest<'a>) -> BoxFut<'a, Result<Reply, String>> {
        let path = req.url.split("/v1/").nth(1).unwrap_or(req.url).to_string();
        self.calls
            .lock()
            .unwrap()
            .push(format!("{} {path}", req.method));
        let status = *self.status.lock().unwrap();
        Box::pin(async move {
            Ok(Reply {
                status,
                headers: vec![],
                body: br#"{"id": "sub_1", "status": "canceled"}"#.to_vec(),
            })
        })
    }
}

/// `svc` with a payment company that notes what it is asked and answers with the status in the last value.
pub(crate) fn with_stripe(svc: Service<Sqlite>) -> (Service<Sqlite>, Calls, Arc<Mutex<u16>>) {
    let (calls, status) = (Calls::default(), Arc::new(Mutex::new(500)));
    let stripe = Secrets {
        id: "stripe".into(),
        mode: Mode::Test,
        secret_key: "sk_test_secret".into(),
        webhook_secrets: vec!["whsec_x".into()],
        public: Some("pk_test_public".into()),
        api_base: None,
        fields_page: Some("http://127.0.0.1:8081/fields/stripe/v1".into()),
        test_clocks: false,
        login: None,
        trans_key: None,
        timeout_secs: None,
        page_hosts: Vec::new(),
        jws_key: None,
        jws_kid: None,
        notify_key: None,
        notify_fingerprint: None,
        methods: vec![],
    };
    let list = Providers::build(vec![stripe], false, "http://127.0.0.1:8081").expect("providers");
    let http = Api {
        calls: calls.clone(),
        status: status.clone(),
    };
    let svc = svc.with_providers(list, Some(Box::new(http)));
    (svc, calls, status)
}

/// The plan of an ended order charges nobody again: the tick ends it at its provider, and asks until it is done.
#[test]
fn a_plan_that_was_ended_is_ended_at_its_provider_too() {
    let mut w = world();
    let (svc, calls, status) = with_stripe(w.svc);
    w.svc = svc;
    w.buy("ck_1", 1, T);
    w.db.exec(
        "update checkouts set recurring = 1, provider = 'stripe', provider_ref = 'pr_x', provider_method = 'card'; \
         insert into provider_objects(provider, object_id, checkout_id, day) values('stripe', 'sub_1', 'ck_1', 0)",
    );
    assert!(ready(finish(&w.svc, Now::new(T))).is_empty());
    assert!(
        calls.lock().unwrap().is_empty(),
        "a plan that runs is left alone"
    );
    w.ended("ck_1", On::Nobody, T + HOUR);
    assert_eq!(
        ready(finish(&w.svc, Now::new(T + HOUR))).len(),
        1,
        "the provider is down"
    );
    *status.lock().unwrap() = 200;
    assert!(ready(finish(&w.svc, Now::new(T + HOUR))).is_empty());
    let asked = calls.lock().unwrap().len();
    assert!(asked >= 2 && calls.lock().unwrap()[0].contains("sub_1"));
    assert!(ready(finish(&w.svc, Now::new(T + 2 * HOUR))).is_empty());
    assert_eq!(calls.lock().unwrap().len(), asked, "once");
}

/// An end that was cut, and money that is not back, stay on the operator's page until they are through.
#[test]
fn an_end_that_was_cut_or_not_paid_out_is_not_forgotten() {
    let w = world();
    let order = w.buy("ck_1", 1, T);
    let month = [w.put(&order, T)];
    let open = || ready(super::open(&w.svc.dbs.biz)).expect("the list");
    assert!(open().is_empty());
    w.db.drop_request_once("insert into issued_months");
    assert!(w.end("ck_1", On::Months(&month), T).is_err());
    assert!(open()[0].cut, "{:?}", open());
    let s = w.ended("ck_1", On::Months(&month), T);
    let rest = open();
    assert_eq!(
        (rest[0].cut, rest[0].agreed_cents, rest[0].back_cents),
        (false, s.due_cents, 0)
    );
    let said = ready(waiting(&w.svc.dbs.biz)).unwrap().expect("a line");
    assert!(
        said.starts_with("1 order") && !said.contains("ck_1"),
        "{said}"
    );
    w.db.exec(&format!(
        "insert into payment_events(at, checkout_id, kind, amount_cents, provider_ref) values({T}, 'ck_1', 'refund', {}, 're_1')",
        s.due_cents
    ));
    assert!(open().is_empty() && ready(waiting(&w.svc.dbs.biz)).unwrap().is_none());
}
