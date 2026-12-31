//! Monthly plans whose months nobody fetches, on a real SQLite with the schema files.

use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

use super::*;
use crate::ending::tests::{with_stripe, Calls};
use crate::sqlite_db::{sqlite_service, Sqlite};
use crate::tests::{post, ready};

const DAY: i64 = 86_400;
/// The day on which the plans of these tests begin.
const START: i64 = 20_000 * DAY;
/// What a month costs, in cents.
const PRICE: i64 = 720;

struct World {
    svc: Service<Sqlite>,
    db: Sqlite,
    /// What the payment company was asked, and the status that it answers with.
    calls: Calls,
    status: Arc<Mutex<u16>>,
}

impl World {
    fn new() -> World {
        let (svc, db) = sqlite_service();
        let (svc, calls, status) = with_stripe(svc);
        *status.lock().unwrap() = 200;
        World {
            svc,
            db,
            calls,
            status,
        }
    }

    /// Somebody pays every month from [`START`] on. An app has fetched the free first month.
    fn plan(&self, id: &str) {
        self.db.exec(&format!(
            "insert into checkouts(id, tier, method, months, amount_cents, status, created_at, approved_at, currency, tokens_only, tokens_issued, recurring, provider, provider_ref, provider_method) \
             values('{id}', '100GB', 'card', 1, {PRICE}, 'approved', {START}, {START}, 'EUR', 1, 1, 1, 'stripe', 'pr_{id}', 'card'); \
             insert into provider_objects(provider, object_id, checkout_id, day) values('stripe', 'sub_{id}', '{id}', 0)"
        ));
    }

    /// The payment company takes the money for one more month on `day`.
    fn charges(&self, id: &str, day: i64) {
        let at = START + day * DAY;
        self.db.exec(&format!(
            "insert into payment_events(at, checkout_id, kind, amount_cents, vat_country) values({at}, '{id}', 'paid', {PRICE}, 'DE'); \
             update checkouts set months = months + 1 where id = '{id}'"
        ));
    }

    /// An app fetches a month.
    fn fetches(&self, id: &str) {
        self.db.exec(&format!(
            "update checkouts set tokens_issued = tokens_issued + 1 where id = '{id}'"
        ));
    }

    /// The part of the tick on `day` that is about the plans.
    fn tick(&self, day: i64) -> Vec<String> {
        let now = UnixSecs::new(START + day * DAY + 3_600);
        let mut told = ready(end(&self.svc, now));
        told.extend(ready(ending::finish(&self.svc, now)));
        told
    }

    /// How many plans still run.
    fn running(&self) -> i64 {
        self.db
            .count("from checkouts where recurring_ended is null and status = 'approved'")
    }

    /// What the operator has to send back for each order.
    fn owed(&self) -> Vec<(String, i64)> {
        let open = ready(ending::open(&self.svc.dbs.biz)).expect("the list");
        assert!(open.iter().all(|one| !one.cut), "{open:?}");
        open.into_iter()
            .map(|one| (one.order, one.agreed_cents))
            .collect()
    }
}

/// Anna deletes her account, and the page cannot end the payments because she closes the laptop. She is charged once more, gets that money
/// back, and is not charged again.
#[test]
fn a_deleted_account_is_not_charged_again() {
    let w = World::new();
    w.plan("ck_1");
    w.charges("ck_1", 30);
    w.fetches("ck_1");
    // she deletes her account on day 40
    w.charges("ck_1", 60);
    for day in [60, 70, 84] {
        assert_eq!(w.tick(day), Vec::<String>::new());
        assert_eq!(w.running(), 1, "day {day}");
    }
    assert_eq!(w.tick(85), Vec::<String>::new());
    assert_eq!(w.running(), 0);
    let calls = w.calls.lock().unwrap().clone();
    assert!(calls.iter().any(|c| c.contains("sub_ck_1")), "{calls:?}");
    // the month that she used stays paid
    assert_eq!(w.owed(), [("ck_1".to_string(), PRICE)]);
    // `azctl payments refund` reads the same sum
    let books = Books {
        biz: &w.svc.dbs.biz,
        accounts: &w.svc.dbs.accounts,
        ctl: &w.svc.dbs.ctl,
    };
    let (macs, fill) = (DriveMacs::new(&[], false), Fill::default());
    let now = UnixSecs::new(START + 90 * DAY);
    let shown = ready(ending::plan(books, macs, "ck_1", On::Nobody, &fill, now)).unwrap();
    assert_eq!((shown.value_cents, shown.due_cents), (PRICE, PRICE));
    assert_eq!(w.tick(86), Vec::<String>::new());
    assert_eq!(w.calls.lock().unwrap().len(), calls.len(), "once");
}

/// His laptop was in a drawer for two months. RED when the app can only say that the payment went back: that looks like a fault of his bank.
#[test]
fn who_comes_back_reads_why_his_plan_ended() {
    let w = World::new();
    let asks = |id: &str| {
        let body = json!({"checkout_id": id, "issue_key": "ik", "key_id": "100GB/2026", "blinded": ["AA=="]});
        let request = post("/v1/tokens/issue", &body.to_string());
        let answer = ready(crate::blind::issue(&w.svc, &request, START + 90 * DAY));
        let refusal = answer.err().expect("a refusal");
        let said: Value = serde_json::from_slice(&refusal.body).expect("a body");
        (refusal.status, said["error"].as_str().map(String::from))
    };
    for id in ["ck_1", "ck_2"] {
        w.plan(id);
        w.charges(id, 30);
    }
    assert_eq!(w.tick(56), Vec::<String>::new());
    assert_eq!(asks("ck_1"), (409, Some("nobody_fetched".to_string())));
    // the bank took the money of this one back
    w.plan("ck_3");
    w.db.exec("update checkouts set status = 'reversed' where id = 'ck_3'");
    assert_eq!(asks("ck_3"), (409, Some("not_paid".to_string())));
}

/// RED when the plan of somebody ends who still uses his account.
#[test]
fn who_fetches_his_months_pays_on() {
    let w = World::new();
    w.plan("ck_1");
    for month in 1..6 {
        let day = month * 30;
        // the bank of the payer was slow this time, and the app fetches twelve days later
        let paid = if month == 3 { day + 20 } else { day };
        w.charges("ck_1", paid);
        assert_eq!(w.tick(paid + 12), Vec::<String>::new());
        w.fetches("ck_1");
        assert_eq!(w.tick(day + 29), Vec::<String>::new());
        assert_eq!(w.running(), 1, "month {month}");
    }
    assert!(w.calls.lock().unwrap().is_empty());
}

/// He gave his card and never opened the account. RED when he is charged after the free month.
#[test]
fn who_never_opened_his_account_is_not_charged() {
    let w = World::new();
    w.plan("ck_1");
    w.db.exec("update checkouts set tokens_issued = 0");
    assert_eq!(w.tick(24), Vec::<String>::new());
    assert_eq!(w.running(), 1);
    assert_eq!(w.tick(26), Vec::<String>::new());
    assert_eq!(w.running(), 0);
    assert!(w.owed().is_empty());
}

/// The apps cannot fetch their months because of a fault of ours. RED when it ends the plans of people who are there.
#[test]
fn when_nobody_can_fetch_no_plan_is_ended() {
    let w = World::new();
    for n in 0..4 {
        let id = format!("ck_{n}");
        w.plan(&id);
        w.charges(&id, 30);
    }
    let told = w.tick(56);
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].starts_with("4 of 4 "), "{told:?}");
    assert!(!told[0].contains("ck_"), "{told:?}");
    assert_eq!(w.running(), 4);
    // three of them can fetch again, and the fourth has left
    for n in 0..3 {
        w.fetches(&format!("ck_{n}"));
    }
    assert_eq!(w.tick(56), Vec::<String>::new());
    assert_eq!(w.running(), 3);
    assert_eq!(w.owed(), [("ck_3".to_string(), PRICE)]);
}

/// A database or the payment company does not answer. RED when the plan goes on after the next tick, or when more goes back than was paid.
#[test]
fn an_end_that_was_cut_goes_on_with_the_next_tick() {
    let steps = [
        "into issued_months",
        "into ended_orders",
        "into entitlement_marks",
        "update ended_orders",
    ];
    for step in steps {
        for lost in [false, true] {
            let w = World::new();
            w.plan("ck_1");
            w.charges("ck_1", 30);
            if lost {
                w.db.lose_answer_once(step);
            } else {
                w.db.drop_request_once(step);
            }
            let told = w.tick(56);
            assert_eq!(told.len(), 1, "{step}, lost: {lost}: {told:?}");
            w.db.assert_spent();
            assert_eq!(w.tick(56), Vec::<String>::new(), "{step}, lost: {lost}");
            assert_eq!(w.running(), 0, "{step}, lost: {lost}");
            assert_eq!(
                w.owed(),
                [("ck_1".to_string(), PRICE)],
                "{step}, lost: {lost}"
            );
        }
    }

    let w = World::new();
    w.plan("ck_1");
    w.charges("ck_1", 30);
    *w.status.lock().unwrap() = 500;
    assert_eq!(w.tick(56).len(), 1);
    *w.status.lock().unwrap() = 200;
    assert_eq!(w.tick(56), Vec::<String>::new());
    let ended = "from checkouts where recurring_ended is not null";
    assert_eq!(w.db.count(ended), 1);
}
