//! The steps of the payments, on a real SQLite with the schema files, and an inbox in another one.

use std::cell::Cell;

use azlin_proto::hrana::Client;
use azlin_proto::{b64_decode, units::Days};
use azlin_regbase::{RegionId, RegionSet};
use serde_json::json;

use super::*;
use crate::guards_sqlite_tests::period_token;
use crate::paid::{redeem, Delivered};
use crate::pay_asks::For;
use crate::payments::{webhook_signature, SIGNATURE_HEADER};
use crate::sqlite_db::{sqlite_service, Sqlite};
use crate::tests::ready;

const T: i64 = crate::drives::pending_tests::T;
const SECRET: &str = "whsec_test";
const ANNA: &str = "0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a";

struct World {
    svc: Service<Sqlite>,
    db: Sqlite,
    inbox: Inbox<Sqlite>,
    heard: Sqlite,
    plans: Plans,
    owed: SharedKey,
    now: Cell<i64>,
    /// So many seconds pass each time somebody looks at the clock.
    slow: Cell<i64>,
}

fn world() -> World {
    let (svc, db) = sqlite_service();
    svc.cfg.lock().unwrap().webhook_secret = Some(SECRET.into());
    let heard = Sqlite::new();
    World {
        svc,
        db,
        inbox: Inbox::new(Client::new(heard.clone(), "http://127.0.0.1:1", None)),
        heard,
        plans: Plans {
            regions: RegionSet::new(vec![RegionId::new(1)]).unwrap(),
        },
        owed: owed_key(),
        now: Cell::new(T),
        slow: Cell::new(0),
    }
}

fn owed_key() -> SharedKey {
    SharedKey::parse(&b64(&[9; 32]), For::Owed).unwrap()
}

impl World {
    fn work(&self, work: &Work) -> Result<Did, Response> {
        let clock = || {
            self.now.set(self.now.get() + self.slow.get());
            UnixSecs::new(self.now.get())
        };
        let desk = Desk {
            svc: &self.svc,
            inbox: &self.inbox,
            plans: &self.plans,
            owed: &self.owed,
            clock: &clock,
        };
        ready(desk.work(work))
    }

    /// An order of the month that Anna pays for, and the delivery that says she did.
    fn order(&self, id: &str) -> Delivery {
        let (_, public) = azlin_proto::claim::generate();
        self.db.exec(&format!(
            "insert into checkouts(id, tier, method, months, amount_cents, vat_country, vat_rate_permille, status, created_at, currency, claim_key, tokens_only) values('{id}', '1TB', 'sepa', 1, 499, 'DE', 190, 'pending', {T}, 'EUR', '{}', 1)",
            crate::claim_key_tests::row(id, &public)
        ));
        let body = json!({"event": "paid", "event_id": format!("evt-{id}"), "created_at": T,
                          "checkout_id": id, "amount_cents": 499, "provider_ref": "ref"});
        self.delivery(&body.to_string(), SECRET)
    }

    fn delivery(&self, body: &str, secret: &str) -> Delivery {
        let signature = webhook_signature(secret, body.as_bytes());
        Delivery::new(
            "provider",
            vec![(SIGNATURE_HEADER.to_string(), signature)],
            body.as_bytes().to_vec(),
            UnixSecs::new(self.now.get()),
        )
    }

    fn brings(&self, delivery: &Delivery) {
        ready(self.inbox.take(delivery)).unwrap();
    }

    fn status(&self, id: &str) -> Option<String> {
        self.db
            .column(&format!("select status from checkouts where id = '{id}'"))
            .remove(0)
    }

    fn waiting(&self) -> i64 {
        self.heard.count("from deliveries")
    }
}

fn heard(booked: u32, junk: u32, wait: u32) -> Did {
    Did::Heard {
        booked,
        junk,
        wait,
        more: false,
    }
}

#[test]
fn what_a_payment_company_sent_is_booked_and_what_a_stranger_sent_is_not() {
    let w = world();
    let (real, unpaid) = (w.order("ck_1"), w.order("ck_2"));
    w.brings(&real);
    w.brings(&w.delivery(std::str::from_utf8(&unpaid.body).unwrap(), "a guess"));
    assert_eq!(w.work(&Work::Heard).unwrap(), heard(1, 1, 0));
    assert_eq!(w.status("ck_1").as_deref(), Some("approved"));
    assert_eq!(w.status("ck_2").as_deref(), Some("pending"));
    assert_eq!(w.waiting(), 0);
}

/// The timer did not run for an hour. The signature was good for minutes when it came, and the payment counts.
#[test]
fn a_delivery_that_waited_an_hour_still_counts() {
    let w = world();
    w.brings(&w.order("ck_1"));
    w.now.set(T + 3_600);
    assert_eq!(w.work(&Work::Heard).unwrap(), heard(1, 0, 0));
    assert_eq!(w.status("ck_1").as_deref(), Some("approved"));
}

#[test]
fn a_delivery_waits_while_the_books_do_not_answer_and_is_booked_once() {
    let w = world();
    let real = w.order("ck_1");
    w.brings(&real);
    w.db.fail_once("update checkouts");
    assert_eq!(w.work(&Work::Heard).unwrap(), heard(0, 0, 1));
    assert_eq!(w.status("ck_1").as_deref(), Some("pending"));
    assert_eq!(w.work(&Work::Heard).unwrap(), heard(1, 0, 0));
    let events = w.db.count("from payment_events where checkout_id = 'ck_1'");
    // The company sends it again, as they do.
    w.brings(&real);
    assert_eq!(w.work(&Work::Heard).unwrap(), heard(1, 0, 0));
    assert_eq!(
        w.db.count("from payment_events where checkout_id = 'ck_1'"),
        events
    );
}

/// The books have it, and then the inbox does not answer. It is read again, and booked no second time.
#[test]
fn a_delivery_that_could_not_be_forgotten_is_booked_once() {
    let w = world();
    w.brings(&w.order("ck_1"));
    w.heard.fail_once("delete from deliveries");
    assert!(w.work(&Work::Heard).is_err());
    assert_eq!(w.status("ck_1").as_deref(), Some("approved"));
    let events = w.db.count("from payment_events where checkout_id = 'ck_1'");
    assert_eq!(w.work(&Work::Heard).unwrap(), heard(1, 0, 0));
    assert_eq!(
        w.db.count("from payment_events where checkout_id = 'ck_1'"),
        events
    );
}

/// A company whose function is there and whose keys are not in the settings: its deliveries wait for a person. After a week
/// they go.
#[test]
fn a_company_that_the_settings_do_not_name_waits_for_a_week() {
    let w = world();
    let one = Delivery::new("newpay", vec![], b"{}".to_vec(), UnixSecs::new(T));
    w.brings(&one);
    assert_eq!(w.work(&Work::Heard).unwrap(), heard(0, 0, 1));
    w.now.set(T + KEPT.secs().to_i64());
    assert_eq!(w.work(&Work::Heard).unwrap(), heard(0, 0, 1));
    w.now.set(T + Days::new(8).secs().to_i64());
    assert_eq!(w.work(&Work::Heard).unwrap(), heard(0, 0, 0));
    assert_eq!(w.waiting(), 0);
}

/// A step ends before the runner ends it, and says that there is more.
#[test]
fn a_slow_company_does_not_cost_the_whole_step() {
    let w = world();
    for id in ["ck_1", "ck_2", "ck_3"] {
        w.brings(&w.order(id));
    }
    w.slow.set(10);
    let Did::Heard { booked, more, .. } = w.work(&Work::Heard).unwrap() else {
        panic!("another answer");
    };
    assert!(booked >= 1 && more, "{booked}");
    assert_eq!(w.waiting(), 3 - i64::from(booked), "none is lost");
    w.slow.set(0);
    while w.waiting() > 0 {
        w.work(&Work::Heard).unwrap();
    }
    for id in ["ck_1", "ck_2", "ck_3"] {
        assert_eq!(w.status(id).as_deref(), Some("approved"), "{id}");
    }
}

fn papers(did: Did) -> Vec<Paper> {
    match did {
        Did::Owed {
            papers,
            not_noted: 0,
            next: None,
        } => papers,
        other => panic!("{other:?}"),
    }
}

/// Anna shows the token that she bought. The entitlement is owed until the storage has it, and it is the same one each time.
#[test]
fn an_entitlement_is_owed_until_the_storage_has_it() {
    let w = world();
    let mut token = period_token(&w.db);
    token["account"] = json!(ANNA);
    let shown = ready(redeem(&w.svc, &w.plans, &token, UnixSecs::new(T)));
    assert_eq!(shown.unwrap_or_else(|r| r).status, 200);
    let ask = |told: Vec<Told>| papers(w.work(&Work::Owed { told, after: None }).unwrap());
    let first = ask(vec![]);
    assert_eq!(first.len(), 1);
    assert_eq!(
        (first[0].account.as_str(), first[0].version),
        (ANNA, 1),
        "the number is that of the account"
    );
    assert!(owed_key().fits(&first[0].claims, &first[0].seal));
    assert_eq!(ask(vec![]), first, "the storage was not asked yet");
    let said = Told {
        account: ANNA.to_string(),
        said: Delivered::Has { version: 1 },
    };
    assert_eq!(ask(vec![said]), []);
}

/// The database of the payments came back from an older copy, and the storage has a newer entitlement. The next one stands above.
#[test]
fn an_account_that_the_storage_knows_better_gets_a_higher_number() {
    let w = world();
    let mut token = period_token(&w.db);
    token["account"] = json!(ANNA);
    ready(redeem(&w.svc, &w.plans, &token, UnixSecs::new(T))).unwrap_or_else(|r| r);
    let said = Told {
        account: ANNA.to_string(),
        said: Delivered::HasAnother { newest: 7 },
    };
    let next = papers(
        w.work(&Work::Owed {
            told: vec![said],
            after: None,
        })
        .unwrap(),
    );
    assert_eq!(next.len(), 1);
    assert_eq!(next[0].version, 8);
    assert!(b64_decode(&next[0].claims).is_some());
}

/// The storage refuses the entitlement of one account every time. The others get theirs all the same.
#[test]
fn an_account_that_cannot_be_served_does_not_stand_in_the_way() {
    let w = world();
    let accounts: Vec<String> = (1..=MOST_PAPERS + 1).map(|n| format!("{n:032x}")).collect();
    for account in &accounts {
        let mut token = period_token(&w.db);
        token["account"] = json!(account);
        let shown = ready(redeem(&w.svc, &w.plans, &token, UnixSecs::new(T)));
        assert_eq!(shown.unwrap_or_else(|r| r).status, 200);
    }
    let (mut after, mut seen) = (None, Vec::new());
    loop {
        let told = vec![];
        let Did::Owed { papers, next, .. } = w.work(&Work::Owed { told, after }).unwrap() else {
            panic!("another answer");
        };
        assert!(papers.len() <= MOST_PAPERS as usize);
        seen.extend(papers.into_iter().map(|paper| paper.account));
        match next {
            Some(_) => after = next,
            None => break,
        }
    }
    assert_eq!(seen, accounts);
}

/// Somebody stole the payments key. The storage had the entitlement of every account, and all of them are owed again, above
/// the number that the storage knows from us.
#[test]
fn after_a_theft_of_the_key_every_account_gets_a_new_entitlement() {
    let w = world();
    let accounts: Vec<String> = (1..=3).map(|n| format!("{n:032x}")).collect();
    for account in &accounts {
        let mut token = period_token(&w.db);
        token["account"] = json!(account);
        let shown = ready(redeem(&w.svc, &w.plans, &token, UnixSecs::new(T)));
        assert_eq!(shown.unwrap_or_else(|r| r).status, 200);
    }
    let told: Vec<Told> = accounts
        .iter()
        .map(|account| Told {
            account: account.clone(),
            said: Delivered::Has { version: 1 },
        })
        .collect();
    let owed = |told: Vec<Told>| papers(w.work(&Work::Owed { told, after: None }).unwrap());
    assert_eq!(owed(told), []);
    let all = Did::Again {
        accounts: 3,
        next: None,
    };
    assert_eq!(w.work(&Work::Again { after: None }).unwrap(), all);
    let next: Vec<(String, u64)> = owed(vec![])
        .into_iter()
        .map(|paper| (paper.account, paper.version))
        .collect();
    let want: Vec<(String, u64)> = accounts.iter().map(|a| (a.clone(), 2)).collect();
    assert_eq!(next, want);
    let last = Work::Again {
        after: Some(accounts[2].clone()),
    };
    assert!(matches!(w.work(&last), Ok(Did::Again { accounts: 0, .. })));
    let nobody = Work::Again {
        after: Some("no number".to_string()),
    };
    assert!(w.work(&nobody).is_err());
}

#[test]
fn what_the_storage_said_about_nobody_is_counted() {
    let w = world();
    let told = ["no number", ANNA]
        .map(|account| Told {
            account: account.to_string(),
            said: Delivered::Has { version: 1 },
        })
        .to_vec();
    let did = w.work(&Work::Owed { told, after: None }).unwrap();
    assert!(matches!(did, Did::Owed { not_noted: 2, .. }), "{did:?}");
    assert!(ANNA.parse::<AccountId>().is_ok());
}

#[test]
fn the_periodic_work_is_done_or_left_to_the_other_one() {
    let w = world();
    assert!(matches!(w.work(&Work::Tick).unwrap(), Did::Tick { .. }));
    w.db.fail_once("leases");
    assert_eq!(w.work(&Work::Tick).unwrap(), Did::LeftOut);
}
