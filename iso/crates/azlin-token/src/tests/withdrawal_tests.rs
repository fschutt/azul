//! Withdrawing from an order on a real SQLite, its provider answered by a script: the days, the money, what repeats, what
//! arrives late, and who may declare. No provider is called.

use std::sync::{Arc, Mutex};

use azlin_contract::{DaysUsed, WithdrawalView};
use azlin_proto::acme::{AcmeHttp, BoxFut, HttpRequest, Reply};
use azlin_proto::units::UnixSecs;
use serde_json::{json, Value};

use super::*;
use crate::payments::{approve_paid, new_issue_key, restore_reversal, Dated, Fx, Restored};
use crate::providers::{Mode, Providers, Secrets};
use crate::sqlite_db::Sqlite;
use crate::tests::{post, ready};

/// 2026-12-22 10:00 UTC, a Tuesday: the day of the orders.
const ORDERED: i64 = 1_797_933_600;
const ORDER: &str = "ck_abcdefghijklmnopqrstuvwxy4";
const SUB: &str = "sub_1";

type Calls = Arc<Mutex<Vec<String>>>;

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
                body: json!({"id": SUB, "status": "expired"})
                    .to_string()
                    .into_bytes(),
            })
        })
    }
}

struct World {
    svc: Service<Sqlite>,
    db: Sqlite,
    calls: Calls,
    provider: Arc<Mutex<u16>>,
    key: String,
    hash: String,
}

fn world() -> World {
    let (svc, db) = crate::sqlite_db::sqlite_service();
    let (calls, provider) = (Calls::default(), Arc::new(Mutex::new(200)));
    let http = Api {
        calls: calls.clone(),
        status: provider.clone(),
    };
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
    let list =
        Providers::build(vec![stripe], false, "http://127.0.0.1:8081").expect("the providers");
    let (key, hash) = new_issue_key();
    World {
        svc: svc.with_providers(list, Some(Box::new(http))),
        db,
        calls,
        provider,
        key,
        hash,
    }
}

/// How an order is laid down.
struct Laid<'a> {
    status: &'a str,
    months: i64,
    cents: i64,
    currency: &'a str,
    recurring: bool,
    /// It adds months to a drive that is there: no free month.
    renews: bool,
    paid: bool,
}

const YEAR: Laid<'static> = Laid {
    status: "approved",
    months: 12,
    cents: 4_990,
    currency: "EUR",
    recurring: false,
    renews: false,
    paid: true,
};

impl World {
    fn lay(&self, o: &Laid<'_>) {
        let day = azlin_proto::time::day_start(ORDERED);
        let approved = o.status == "approved";
        let quoted = |yes: bool, text: &str| {
            if yes {
                format!("'{text}'")
            } else {
                "null".into()
            }
        };
        self.db.exec(&format!(
            "insert into checkouts(id, tier, method, months, amount_cents, vat_country, vat_rate_permille, status, created_at, currency, provider, provider_ref, provider_method, provider_session, recurring, renews, approved_at, issue_key_hash) \
             values('{ORDER}', '1TB', 'card', {}, {}, 'DE', 190, '{}', {day}, '{}', 'stripe', 'pr_x', 'card', 'cs_1', {}, {}, {}, {})",
            o.months,
            o.cents,
            o.status,
            o.currency,
            i64::from(o.recurring),
            quoted(o.renews, "ck_before"),
            if approved { day.to_string() } else { "null".into() },
            quoted(approved, &self.hash),
        ));
        if o.recurring {
            self.db.exec(&format!(
                "insert into provider_objects(provider, object_id, checkout_id, day) values('stripe', '{SUB}', '{ORDER}', 0)"
            ));
        }
        if o.paid {
            self.event("paid", o.cents, None);
        }
    }

    fn event(&self, kind: &str, cents: i64, reference: Option<&str>) -> i64 {
        let reference = reference.map_or("null".into(), |r| format!("'{r}'"));
        self.db.exec(&format!(
            "insert into payment_events(at, checkout_id, kind, amount_cents, vat_country, provider_ref) values({ORDERED}, '{ORDER}', '{kind}', {cents}, 'DE', {reference})"
        ));
        self.db.count("from payment_events")
    }

    fn call(&self, what: &str, body: &Value, now: i64) -> (u16, Value) {
        let r = ready(self.svc.handle(
            post(&format!("/v1/checkout/{ORDER}/{what}"), &body.to_string()),
            now,
        ));
        (
            r.status,
            serde_json::from_slice(&r.body).unwrap_or(Value::Null),
        )
    }

    fn withdraw(&self, now: i64) -> (u16, Value) {
        self.call(
            "withdraw",
            &json!({"issue_key": self.key, "name": "Ada Lovelace"}),
            now,
        )
    }

    fn view(&self, now: i64) -> WithdrawalView {
        let (status, body) = self.call("withdrawal", &json!({"issue_key": self.key}), now);
        assert_eq!(status, 200, "{body}");
        serde_json::from_value(body).expect("a view")
    }

    fn status(&self) -> String {
        self.db.column("select status from checkouts")[0]
            .clone()
            .unwrap()
    }

    fn cases(&self, open: bool) -> Vec<Case> {
        ready(cases(&self.svc.dbs.biz, open, 100)).expect("the cases")
    }

    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }

    /// The provider's refund of `cents` arrives.
    fn refunded(&self, cents: i64) {
        let r = ready(crate::payments::record_reversal(
            &self.svc,
            ORDER,
            "refund",
            cents,
            Some(format!("re_{}", self.db.count("from payment_events"))),
            Fx {
                currency: "EUR",
                eur_cents: None,
            },
            ORDERED + DAY,
            None,
        ));
        assert!(r.is_ok(), "{r:?}");
    }
}

fn at(days: i64, clock: i64) -> i64 {
    azlin_proto::time::day_start(ORDERED) + days * DAY + clock
}

#[test]
fn an_order_is_withdrawn_on_day_0_and_through_day_14_in_every_time_zone_and_not_once_the_holidays_are_over(
) {
    // 14 days after Tuesday the 22nd is Tuesday the 5th of January
    for (when, taken) in [
        (ORDERED, true),
        (at(14, DAY - 1), true),
        // 14:00 in Berlin on the 6th is still the 5th nowhere, and a holiday (Epiphany) in some states only: taken
        (at(15, 13 * 3_600), true),
        (at(19, DAY - 1), true),
        (at(20, 0), false),
        (at(400, 0), false),
    ] {
        let w = world();
        w.lay(&YEAR);
        assert_eq!(w.view(when).open, taken, "{when}");
        assert_eq!(w.view(when).last_day.as_str(), "2027-01-05T00:00:00Z");
        let (status, body) = w.withdraw(when);
        if taken {
            assert_eq!(status, 200, "{body}");
            assert_eq!(
                body["withdrawn"]["received_at"],
                azlin_proto::time::rfc3339(when),
                "to the second"
            );
            assert_eq!(w.status(), "reversed");
        } else {
            assert_eq!(
                (status, body["error"].as_str()),
                (409, Some("withdrawal_over")),
                "{body}"
            );
            assert_eq!(body["last_day"], "2027-01-05T00:00:00Z");
            assert_eq!(w.status(), "approved", "nothing changed");
            assert_eq!(w.db.count("from withdrawals"), 0);
        }
    }
}

#[test]
fn the_free_month_costs_nothing_and_a_renewal_pays_for_its_days_rounded_for_the_customer() {
    let w = world();
    w.lay(&YEAR);
    assert_eq!(
        w.view(at(10, 0)).refund.amount,
        4_990,
        "a new drive: its first month is free"
    );
    // 4990 * 10 / 365 = 136.7: 136 are kept
    let w = world();
    w.lay(&Laid {
        renews: true,
        ..YEAR
    });
    let view = w.view(at(10, 0));
    assert_eq!(
        (view.refund.amount, view.days),
        (4_990 - 136, DaysUsed { used: 10, of: 365 })
    );
    let (_, body) = w.withdraw(at(10, 5));
    assert_eq!(body["refund"], json!({"amount": 4_854, "currency": "EUR"}));
    assert_eq!(w.cases(true)[0].due_cents, 4_854);
    // the yen has no smaller unit: 8100 * 10 / 365 = 221.9
    let w = world();
    w.lay(&Laid {
        renews: true,
        cents: 8_100,
        currency: "JPY",
        ..YEAR
    });
    let (_, body) = w.withdraw(at(10, 0));
    assert_eq!(
        body["refund"],
        json!({"amount": 8_100 - 221, "currency": "JPY"})
    );
}

#[test]
fn declared_twice_it_is_the_first_declaration_with_its_time_and_its_refund() {
    let w = world();
    w.lay(&Laid {
        renews: true,
        ..YEAR
    });
    let (_, first) = w.withdraw(at(2, 60));
    let (status, second) = w.call(
        "withdraw",
        &json!({"issue_key": w.key, "name": "Somebody Else"}),
        at(9, 0),
    );
    assert_eq!((status, &second), (200, &first), "the same confirmation");
    // also long after the time is over: the app that lost its answer gets it
    assert_eq!(w.withdraw(at(100, 0)).0, 200);
    assert_eq!(w.db.count("from withdrawals"), 1);
    // two at the same moment: the other one was written between this one's read and its write
    let w = world();
    w.lay(&YEAR);
    w.db.interleave(
        "insert into withdrawals",
        &format!("insert into withdrawals(checkout_id, at, name, way, value_cents, used_days, paid_days) values('{ORDER}', {}, 'Ada', 'web', 0, 0, 365); update checkouts set status = 'reversed'", at(1, 7)),
    );
    let (status, body) = w.withdraw(at(1, 9));
    assert_eq!(
        (status, body["withdrawn"]["name"].as_str()),
        (200, Some("Ada")),
        "{body}"
    );
}

#[test]
fn a_declaration_whose_answer_was_lost_stands_and_is_answered_when_it_is_asked_again() {
    let w = world();
    w.lay(&YEAR);
    w.db.lose_answer_once("insert into withdrawals");
    let (status, _) = w.withdraw(at(1, 0));
    assert!(status >= 500);
    assert_eq!(w.db.count("from withdrawals"), 1);
    let (status, body) = w.withdraw(at(1, 30));
    assert_eq!(
        (status, body["withdrawn"]["received_at"].as_str()),
        (200, Some(azlin_proto::time::rfc3339(at(1, 0)).as_str()))
    );
    // one that failed whole wrote nothing
    let w = world();
    w.lay(&YEAR);
    w.db.fail_once("update checkouts set status = 'reversed'");
    assert!(w.withdraw(at(1, 0)).0 >= 500);
    assert_eq!(
        (w.db.count("from withdrawals"), w.status().as_str()),
        (0, "approved")
    );
}

#[test]
fn no_month_is_issued_any_more_and_the_drive_side_hears_nothing() {
    let w = world();
    w.lay(&YEAR);
    w.withdraw(at(1, 0));
    let body = json!({"checkout_id": ORDER, "issue_key": w.key, "key_id": "1TB/2026", "blinded": ["AAAA"]});
    let r = ready(
        w.svc
            .handle(post("/v1/tokens/issue", &body.to_string()), at(1, 60)),
    );
    let said: Value = serde_json::from_slice(&r.body).unwrap();
    assert_eq!(
        (r.status, said["error"].as_str()),
        (409, Some("not_paid")),
        "{said}"
    );
    // D37: the order's id and the name stand in tables of the payment side only
    assert_eq!(w.db.tables_holding("Ada Lovelace"), ["withdrawals"]);
    for table in w.db.tables_holding(ORDER) {
        assert_eq!(
            azlin_proto::authority::home_of(&table),
            azlin_proto::authority::Home::One(azlin_proto::q::Db::Biz),
            "{table}"
        );
    }
}

#[test]
fn a_running_plan_is_ended_at_its_provider_and_the_declaration_stands_when_the_provider_is_down() {
    let w = world();
    let plan = Laid {
        months: 1,
        cents: 599,
        recurring: true,
        paid: false,
        ..YEAR
    };
    w.lay(&plan);
    *w.provider.lock().unwrap() = 503;
    let (status, body) = w.withdraw(at(3, 0));
    assert_eq!(status, 200, "received whatever the provider says: {body}");
    assert_eq!(
        body["refund"]["amount"], 0,
        "the free month: nothing was paid"
    );
    assert!(w.cases(true).is_empty(), "and nothing is due");
    assert_eq!(
        w.db.count("from checkouts where recurring_ended is null"),
        1,
        "it still runs there"
    );
    // the tick asks again until it is ended, and says so meanwhile
    assert_eq!(ready(finish(&w.svc, Now::new(at(3, 300)))).len(), 1);
    *w.provider.lock().unwrap() = 200;
    assert!(ready(finish(&w.svc, Now::new(at(3, 600)))).is_empty());
    assert_eq!(
        w.db.count("from checkouts where recurring_ended is not null"),
        1
    );
    let ended = w
        .calls()
        .iter()
        .filter(|c| *c == "DELETE subscriptions/sub_1")
        .count();
    assert_eq!(ended, 3);
    assert!(ready(finish(&w.svc, Now::new(at(4, 0)))).is_empty());
    assert_eq!(w.calls().len(), 3, "ended once, it is not asked again");
}

#[test]
fn a_plan_that_was_cancelled_can_be_withdrawn_from_and_one_in_its_second_month_cannot() {
    let plan = Laid {
        months: 1,
        cents: 599,
        recurring: true,
        paid: false,
        ..YEAR
    };
    let w = world();
    w.lay(&plan);
    w.db.exec(&format!("update checkouts set recurring_ended = {ORDERED}"));
    assert_eq!(w.withdraw(at(5, 0)).0, 200);
    assert!(w.calls().is_empty(), "the plan had ended");
    let w = world();
    w.lay(&plan);
    w.event("paid", 599, Some("in_1"));
    let (status, body) = w.withdraw(at(40, 0));
    assert_eq!(
        (status, body["error"].as_str()),
        (409, Some("withdrawal_over"))
    );
    assert_eq!(w.status(), "approved");
    assert!(w.calls().is_empty());
}

#[test]
fn a_debit_that_is_still_open_comes_back_whole_when_it_arrives() {
    let w = world();
    w.lay(&Laid {
        status: "pending",
        paid: false,
        ..YEAR
    });
    // no key before the approval: the app holds the order's id
    let (status, body) = w.call(
        "withdraw",
        &json!({"issue_key": null, "name": "Ada Lovelace"}),
        at(2, 0),
    );
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        w.calls(),
        ["POST checkout/sessions/cs_1/expire"],
        "nobody shall pay it any more"
    );
    assert_eq!(
        (w.status().as_str(), body["code"].is_null()),
        ("reversed", true)
    );
    assert!(w.cases(true).is_empty(), "nothing arrived yet");
    // the bank's money arrives all the same
    ready(approve_paid(&w.svc, ORDER, Some(4_990), at(4, 0))).expect("booked");
    assert_eq!(w.status(), "reversed");
    assert_eq!(
        w.db.count("from signup_handoff"),
        0,
        "no drive is handed out"
    );
    let open = w.cases(true);
    assert_eq!((open.len(), open[0].due_cents), (1, 4_990));
}

#[test]
fn a_withdrawal_between_an_approvals_read_and_its_write_loses_no_money() {
    let w = world();
    w.lay(&Laid {
        status: "pending",
        renews: true,
        paid: false,
        ..YEAR
    });
    let (_, public) = azlin_proto::claim::generate();
    let named = json!({"claim_key": azlin_proto::b64(&public)});
    let kept = crate::claim_key::ClaimKey::of_order(&named)
        .unwrap_or_else(|e| panic!("a claim key: {}", e.status))
        .to_row(&ready(w.svc.current_master()).expect("the master"), ORDER);
    w.db.exec(&format!("update checkouts set claim_key = '{kept}'"));
    w.db.interleave(
        "insert into signup_handoff",
        &format!("insert into withdrawals(checkout_id, at, way, value_cents, used_days, paid_days) values('{ORDER}', {}, 'app', 0, 0, 365); update checkouts set status = 'reversed'", at(1, 0)),
    );
    ready(approve_paid(&w.svc, ORDER, Some(4_990), at(1, 1))).expect("booked");
    assert_eq!(
        w.db.count("from payment_events where kind = 'paid'"),
        1,
        "the money is in the books"
    );
    assert_eq!(w.cases(true)[0].due_cents, 4_990);
    // the other way round: the approval came first, and the id alone withdraws nothing from a paid order
    let w = world();
    w.lay(&Laid {
        status: "pending",
        paid: false,
        ..YEAR
    });
    w.db.interleave(
        "insert into withdrawals",
        &format!("update checkouts set status = 'approved', approved_at = {ORDERED}, issue_key_hash = '{}'", w.hash),
    );
    let (status, body) = w.call("withdraw", &json!({"name": "Ada"}), at(1, 0));
    assert_eq!(
        (status, body["error"].as_str()),
        (403, Some("issue_key_wrong")),
        "{body}"
    );
    assert_eq!(
        (w.status().as_str(), w.db.count("from withdrawals")),
        ("approved", 0)
    );
}

#[test]
fn during_a_chargeback_nothing_goes_back_twice_and_a_dispute_that_is_won_makes_it_due_again() {
    let w = world();
    w.lay(&YEAR);
    let r = ready(crate::payments::record_reversal(
        &w.svc,
        ORDER,
        "chargeback",
        4_990,
        Some("dp_1".into()),
        Fx {
            currency: "EUR",
            eur_cents: None,
        },
        at(1, 0),
        None,
    ));
    assert!(r.is_ok());
    let (status, body) = w.withdraw(at(2, 0));
    assert_eq!(status, 200, "a declaration is taken in any case: {body}");
    assert!(w.cases(true).is_empty(), "the bank took all of it back");
    let event = w.db.count("from payment_events");
    let restored = ready(restore_reversal(
        &w.svc.dbs.biz,
        event,
        Dated::Worker(UnixSecs::new(at(5, 0))),
        None,
    ));
    assert_eq!(
        restored.unwrap(),
        Restored::Booked { approved: false },
        "a withdrawn order is not approved again"
    );
    assert_eq!(w.status(), "reversed");
    assert_eq!(w.cases(true)[0].due_cents, 4_990);
}

#[test]
fn a_refund_that_fails_is_due_again_and_one_that_stands_closes_the_case() {
    let w = world();
    w.lay(&Laid {
        renews: true,
        ..YEAR
    });
    w.withdraw(at(10, 0));
    assert_eq!(
        ready(waiting(&w.svc.dbs.biz))
            .unwrap()
            .as_deref()
            .map(|s| s.contains("2027-01-15")),
        Some(true)
    );
    w.refunded(4_854);
    assert!(w.cases(true).is_empty());
    assert_eq!(ready(waiting(&w.svc.dbs.biz)).unwrap(), None);
    let failed = w.db.count("from payment_events");
    let approval = ready(crate::payments::restore_approval(&w.svc.dbs.biz, failed)).unwrap();
    assert_eq!(approval, Some(crate::payments::Approval::Withdrawn));
    ready(restore_reversal(
        &w.svc.dbs.biz,
        failed,
        Dated::Worker(UnixSecs::new(at(12, 0))),
        None,
    ))
    .unwrap();
    assert_eq!(
        (w.status().as_str(), w.cases(true)[0].due_cents),
        ("reversed", 4_854)
    );
    // the request of the refund that failed stands: azctl asks once per payment, so the list sends the operator to the
    // provider's page, and does not say that a refund is under way
    let day = (ORDERED + DAY).div_euclid(DAY);
    w.db.exec(&format!("insert into refund_requests(checkout_id, payment, cents, day) values('{ORDER}', 'pi_1', 4854, {day})"));
    let case = &w.cases(true)[0];
    assert_eq!(
        (case.asked, case.by_hand, case.due_cents),
        (false, true, 4_854)
    );
    w.db.exec(&format!("update refund_requests set day = {}", day + 400));
    let case = &w.cases(true)[0];
    assert_eq!(
        (case.asked, case.by_hand),
        (true, false),
        "nothing is booked since a request of today"
    );
    // in two parts
    w.refunded(4_000);
    assert_eq!(w.cases(true)[0].due_cents, 854);
    w.refunded(854);
    assert!(w.cases(true).is_empty());
    let all = w.cases(false);
    assert_eq!(
        (all.len(), all[0].due_cents, all[0].back_cents),
        (1, 0, 4_854)
    );
    assert_eq!(
        w.view(at(20, 0)).refund.amount,
        4_854,
        "the confirmation says the same sum before and after"
    );
}

#[test]
fn only_the_orders_key_or_its_code_withdraws_and_a_stranger_learns_nothing() {
    let w = world();
    w.lay(&YEAR);
    let other = new_issue_key().0;
    for body in [
        json!({}),
        json!({"issue_key": ""}),
        json!({"issue_key": other}),
        json!({"issue_key": 7}),
    ] {
        for what in ["withdrawal", "withdraw"] {
            let (status, said) = w.call(what, &body, at(1, 0));
            assert_eq!(
                (status, said["error"].as_str()),
                (403, Some("issue_key_wrong")),
                "{what} {body}"
            );
            assert!(said.get("tier").is_none());
        }
    }
    let r = ready(
        w.svc
            .handle(post("/v1/checkout/ck_nobody/withdraw", "{}"), at(1, 0)),
    );
    assert_eq!(r.status, 404);
    // the code: typed as people type, one letter wrong, another order's check
    let code = w.view(at(1, 0)).code.expect("a paid order has one");
    assert!(code.starts_with("AZW1-") && !code.contains(&w.hash));
    let found = |code: &str| ready(order_of_code(&w.svc, code)).ok();
    assert_eq!(found(&code).as_deref(), Some(ORDER));
    assert_eq!(
        found(&format!("  {} ", code.to_lowercase().replace('-', " "))).as_deref(),
        Some(ORDER)
    );
    let mut wrong = code.clone();
    let last = if wrong.pop() == Some('A') { 'E' } else { 'A' };
    wrong.push(last);
    for bad in [
        wrong.as_str(),
        "",
        "AZW1-",
        "AZW1-AAAA",
        "AZC1-AAAA",
        ORDER,
        &"A".repeat(5_000),
    ] {
        assert_eq!(found(bad), None, "{bad}");
    }
}

/// The example of azul's azlin-cloud-kit (`the_code_on_the_receipt_is_the_one_the_token_server_takes`): the app prints the
/// code from its issue key, this server knows the key's hash only.
#[test]
fn the_apps_and_the_servers_code_are_one() {
    let hash = "fad80d8aa0cbc7a5cdf31411a4812e824ec955654d396def55809a90bb026dea";
    assert!(crate::payments::issue_key_ok(
        Some(hash),
        Some(&"A".repeat(43))
    ));
    assert_eq!(
        code_for(ORDER, hash).as_deref(),
        Some("AZW1-ABCD-EFGH-IJKL-MNOP-QRST-UVWX-Y6GJ-H3L3-PMRO-LISH-RQ")
    );
}

#[test]
fn a_letter_with_cash_withdraws_with_its_own_code() {
    let w = world();
    let mail_to = cash::MailTo {
        name: "Azlin".into(),
        lines: vec!["Weg 1".into()],
    };
    let own = cash::CashConfig {
        key: "cash key".to_string().into(),
        mail_to,
    };
    w.svc.cfg.lock().unwrap().cash = Some(own.clone());
    w.lay(&Laid {
        status: cash::AWAITING,
        paid: false,
        ..YEAR
    });
    w.db.exec("update checkouts set method = 'cash', provider = null, provider_session = null");
    let code = own.code_for(ORDER, 4_990).expect("a code");
    assert_eq!(
        ready(order_of_code(&w.svc, &code)).ok().as_deref(),
        Some(ORDER)
    );
    let forged = cash::activation_code(b"another key", ORDER, 4_990, "EUR").unwrap();
    assert!(ready(order_of_code(&w.svc, &forged)).is_err());
    ready(declare(
        &w.svc,
        ORDER,
        Proof::Code,
        Some("Ada"),
        Now::new(at(3, 0)),
    ))
    .expect("declared");
    assert!(w.calls().is_empty());
    // the letter arrives and is counted: the money is booked, no drive comes, all of it is due
    ready(approve_paid(&w.svc, ORDER, Some(4_990), at(6, 0))).expect("booked");
    let open = w.cases(true);
    assert_eq!(
        (
            open[0].due_cents,
            open[0].paid_through.as_str(),
            open[0].way.as_str()
        ),
        (4_990, "cash", "web")
    );
}

#[test]
fn the_name_is_asked_for_unless_the_operator_turns_it_off_and_is_erased_after_its_time() {
    let w = world();
    w.lay(&YEAR);
    for name in [json!(null), json!(""), json!(" \n "), json!(7)] {
        let (status, body) = w.call(
            "withdraw",
            &json!({"issue_key": w.key, "name": name}),
            at(1, 0),
        );
        assert_eq!(
            (status, body["error"].as_str()),
            (400, Some("name_required")),
            "{name}"
        );
    }
    assert_eq!(w.db.count("from withdrawals"), 0);
    w.withdraw(at(1, 0));
    ready(finish(&w.svc, Now::new(at(90, 0))));
    assert_eq!(w.db.count("from withdrawals where name is not null"), 1);
    ready(finish(&w.svc, Now::new(at(92, 0))));
    assert_eq!(
        w.db.count("from withdrawals where name is null"),
        1,
        "the row stays, the name does not"
    );
    // turned off: none is asked for, and one that comes is not kept
    let w = world();
    w.lay(&YEAR);
    w.db.exec("insert into tax_settings(key, value, day) values('withdrawal_name', 'off', 1)");
    assert!(!w.view(at(1, 0)).name_asked);
    let (status, body) = w.withdraw(at(1, 0));
    assert_eq!((status, body["withdrawn"].get("name")), (200, None));
    assert!(w.db.tables_holding("Ada Lovelace").is_empty());
}

#[test]
fn an_order_that_was_withdrawn_before_it_was_paid_goes_with_the_unpaid_ones() {
    let w = world();
    w.lay(&Laid {
        status: "pending",
        paid: false,
        ..YEAR
    });
    assert_eq!(w.call("withdraw", &json!({"name": "Ada"}), at(1, 0)).0, 200);
    let sweep = |now| ready(w.svc.dbs.execute_routed(&crate::retention(now))).expect("the sweep");
    sweep(at(2, 0));
    assert_eq!(w.db.count("from checkouts"), 1);
    sweep(at(900, 0));
    assert_eq!(
        (w.db.count("from checkouts"), w.db.count("from withdrawals")),
        (0, 0)
    );
    // a paid one stays: it is in the books
    let w = world();
    w.lay(&YEAR);
    w.withdraw(at(1, 0));
    ready(w.svc.dbs.execute_routed(&crate::retention(at(900, 0)))).expect("the sweep");
    assert_eq!(
        (w.db.count("from checkouts"), w.db.count("from withdrawals")),
        (1, 1)
    );
}
