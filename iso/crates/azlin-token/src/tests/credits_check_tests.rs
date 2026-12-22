//! Somebody who can write the database gets no credit from it, and the nightly check finds what does
//! not add up. A server whose token master changes goes on, and the old one can be taken away.

use azlin_contract::credits::TopupOrder;
use azlin_credits::testlist::{Net, Payment};

use crate::credits_races_tests::{adds_up, world};
use crate::credits_world::Server;

const DAY: u64 = 86_400;

fn refused(net: &mut Net) -> (u16, String) {
    let (status, r) = net.hold('o', "after", 100).expect_err("refused");
    (status, r.code)
}

fn checks(server: &Server, now: u64) -> Vec<String> {
    server
        .credits_tick(now)
        .into_iter()
        .filter(|p| p.contains("do not add up"))
        .collect()
}

#[test]
fn a_balance_written_into_the_database_is_no_credit() {
    let raise = "update credit_accounts set balance_micros = 900000000";
    let state = "update credit_accounts set balance_micros = 900000000, state = replace(state, '\"balance\":5000000', '\"balance\":900000000')";
    for sql in [
        raise,
        state,
        "update credit_accounts set owed_micros = 1",
        "update credit_accounts set mac = ''",
    ] {
        let (mut net, server) = world(5);
        assert!(net.hold('o', "before", 100).is_ok());
        server.db.exec(sql);
        assert_eq!(refused(&mut net), (500, "account_check".into()), "{sql}");
        assert_eq!(
            checks(&server, net.now).len(),
            1,
            "{sql}: the check says so"
        );
        assert!(
            checks(&server, net.now + 300).is_empty(),
            "{sql}: once a day"
        );
        assert_eq!(
            checks(&server, net.now + DAY).len(),
            1,
            "{sql}: and again tomorrow"
        );
    }
}

#[test]
fn an_earlier_state_of_an_account_put_back_is_no_credit() {
    let (mut net, server) = world(5);
    server
        .db
        .exec("create table before as select * from credit_accounts");
    let h = net.hold('o', "job", 4000).expect("a hold");
    net.run(&h.hold, 4000);
    server.db.exec("delete from credit_accounts; insert into credit_accounts select * from before; drop table before");
    assert_eq!(
        refused(&mut net),
        (500, "account_check".into()),
        "its journal goes on behind it"
    );
}

#[test]
fn the_journal_takes_no_change_and_the_check_finds_one_made_around_it() {
    let (mut net, server) = world(5);
    let h = net.hold('o', "job", 4000).expect("a hold");
    net.run(&h.hold, 4000);
    assert!(server
        .db
        .try_exec("update credit_journal set amount_micros = 1")
        .is_err());
    assert!(server.db.try_exec("delete from credit_journal").is_err());
    assert!(checks(&server, net.now).is_empty(), "a good account");
    // around the triggers, below where the last check stopped: the check of a month's first day
    // starts at the first row
    server.db.exec("drop trigger credit_journal_no_update; update credit_journal set subject = 'another' where seq = 2");
    assert!(
        checks(&server, net.now + DAY).is_empty(),
        "behind the checkpoint"
    );
    let january = 1_798_761_600; // 1 January 2027
    let found = checks(&server, january + 600);
    assert!(
        found.len() == 1 && found[0].contains("row 2 is not the one that was written"),
        "{found:?}"
    );
}

#[test]
fn a_hold_that_leaked_is_found() {
    let (mut net, server) = world(5);
    net.hold('o', "job", 100).expect("a hold");
    server.db.exec("delete from credit_holds");
    let found = checks(&server, net.now);
    assert!(
        found.len() == 1 && found[0].contains("open holds"),
        "{found:?}"
    );
}

#[test]
fn the_check_goes_on_where_it_stopped() {
    let (mut net, server) = world(5);
    let seq = |s: &Server| {
        s.db.column("select seq || ' ' || day from credit_checks")
            .concat_or_empty()
    };
    for i in 0..3u64 {
        let h = net.hold('o', &format!("job-{i}"), 100).expect("a hold");
        net.run(&h.hold, 60);
        assert!(checks(&server, net.now).is_empty());
        assert_eq!(seq(&server), format!("{} {}", 3 + 2 * i, net.now / DAY));
        net.now += DAY;
    }
    // a checkpoint somebody wrote counts for nothing: the journal is added up from its first row
    server
        .db
        .exec("update credit_checks set balance_micros = 1");
    assert!(checks(&server, net.now).is_empty());
    adds_up(&server.db).expect("adds up");
}

trait Joined {
    fn concat_or_empty(self) -> String;
}

impl Joined for Vec<Option<String>> {
    fn concat_or_empty(self) -> String {
        self.into_iter().flatten().collect()
    }
}

#[test]
fn a_machine_written_into_the_database_is_a_stranger() {
    let (mut net, server) = world(5);
    // the member's own row, made an owner's
    server.db.exec(&format!(
        "update credit_devices set owner = 1 where device = '{}'",
        "b".repeat(64)
    ));
    let (status, r) = net.limit('m', None, None, 50).expect_err("refused");
    assert_eq!((status, r.code.as_str()), (401, "unknown_device"));
    assert!(net.limit('o', None, None, 50).is_ok());
}

#[test]
fn neither_side_names_the_other() {
    let (mut net, server) = world(0);
    let t = net.top_up(20);
    let account = net.account.clone();
    let payer = [
        "checkouts",
        "credit_topups",
        "credit_refunds",
        "credit_methods",
        "payment_events",
        "provider_objects",
        "tax_evidence",
        "webhook_events",
    ];
    let holding = server.db.tables_holding(&account);
    assert!(
        !holding.is_empty() && holding.iter().all(|table| !payer.contains(&table.as_str())),
        "{holding:?}"
    );
    let own = [
        "credit_accounts",
        "credit_journal",
        "credit_holds",
        "credit_devices",
        "credit_storage",
        "credit_checks",
    ];
    for name in [t.id.as_str(), &server.checkout(&t.id)] {
        let holding = server.db.tables_holding(name);
        assert!(
            holding.iter().all(|table| !own.contains(&table.as_str())),
            "{name}: {holding:?}"
        );
    }
}

#[test]
fn a_new_token_master_goes_on_and_the_old_one_can_go() {
    let (mut net, server) = world(5);
    let order = TopupOrder {
        key: Some("k".into()),
        ..net.order(20)
    };
    let t: azlin_contract::credits::TopupAnswer = net
        .post('o', "/v1/credits/topup", &order)
        .expect("a top-up");
    server.masters(&[(1, 9), (0, 7)]);
    // the order's key and the payment find the row of the old generation
    net.now += 1;
    let again: azlin_contract::credits::TopupAnswer = net
        .post('o', "/v1/credits/topup", &order)
        .expect("the same");
    assert_eq!(again, t);
    net.world.payment(&t, Payment::Paid, net.now);
    assert_eq!(net.topup_state(&t.id).state, "paid");
    assert_eq!(net.balance().0, 25_000_000);
    // at the check of that day everything is under the new one, also the machines of an account
    // that moved by itself
    server.credits_tick(net.now);
    server.masters(&[(1, 9)]);
    net.now += 60;
    assert_eq!(net.topup_state(&t.id).state, "paid");
    assert!(net.hold('m', "job", 100).is_ok());
    net.world.payment(&t, Payment::TakenBack, net.now);
    server.tick(net.now + 600);
    assert_eq!(
        net.balance().0,
        5_000_000,
        "a chargeback of the old generation's top-up is followed"
    );
    adds_up(&server.db).expect("adds up");
}

/// The old master went before the check came: the same member list, sent again as a client does at
/// `unknown_device`, opens the account.
#[test]
fn a_member_list_sent_again_heals_rows_that_no_master_holds() {
    let (mut net, server) = world(5);
    server.db.exec("update credit_devices set mac = 'g0:00'");
    assert_eq!(
        net.hold('o', "job", 100).expect_err("refused").1.code,
        "unknown_device"
    );
    net.now += 1;
    net.register_again().expect("taken");
    assert!(net.hold('o', "job", 100).is_ok() && net.hold('m', "job-2", 100).is_ok());
    assert_eq!(server.db.count("from credit_devices"), 2);
}

#[test]
fn a_client_over_the_limit_reads_why() {
    let (_net, server) = world(0);
    let ask = || {
        let req = crate::Request {
            client_ip: Some("192.0.2.1".into()),
            ..crate::tests::post("/v1/credits/refund", "{}")
        };
        crate::tests::ready(server.svc.handle(req, 1_797_681_600))
    };
    for path in ["redeem", "refund"] {
        let asked = crate::limits::of("POST", &["v1", "credits", path]);
        assert!(
            matches!(asked, Some((_, crate::limits::Class::Strict))),
            "{path}"
        );
    }
    let last = (0..30)
        .map(|_| ask())
        .find(|r| r.status == 429)
        .expect("a limit");
    let r: azlin_contract::credits::CreditsRefusal =
        serde_json::from_slice(&last.body).expect("a refusal");
    assert_eq!(r.code, "rate_limited");
    assert!(last
        .headers
        .iter()
        .any(|(k, _)| k.eq_ignore_ascii_case("retry-after")));
}

#[test]
fn a_debit_that_was_only_submitted_credits_nothing() {
    let (mut net, server) = world(0);
    let order = TopupOrder {
        method: Some("sepa".into()),
        ..net.order(20)
    };
    let t: azlin_contract::credits::TopupAnswer = net
        .post('o', "/v1/credits/topup", &order)
        .expect("a top-up");
    let (id, r, cents, currency, pi) = server.session(&t);
    let meta = serde_json::json!({"provider_ref": r});
    let session = serde_json::json!({"id": id, "object": "checkout.session", "payment_intent": pi, "amount_total": cents, "currency": currency, "payment_status": "unpaid", "status": "complete", "metadata": meta});
    let intent = serde_json::json!({"id": pi, "object": "payment_intent", "amount": cents, "amount_received": 0, "currency": currency, "metadata": meta});
    for (kind, object) in [
        ("checkout.session.completed", &session),
        ("payment_intent.processing", &intent),
    ] {
        assert_eq!(
            server.deliver(&server.event(kind, object, net.now), net.now),
            200
        );
        assert_eq!(net.topup_state(&t.id).state, "open", "{kind}");
        assert_eq!(net.balance().0, 0);
    }
    assert_eq!(
        server.db.count("from payment_events where kind = 'paid'"),
        0,
        "nothing is booked either"
    );
    assert_eq!(
        server.deliver(
            &server.event("payment_intent.succeeded", &intent, net.now),
            net.now
        ),
        200
    );
    assert_eq!(net.topup_state(&t.id).state, "paid");
    assert_eq!(net.balance().0, 20_000_000);
}

/// GoCardless says "fulfilled" when the payer's bank agreed: for a drive that is the approval, for
/// credits only the confirmed payment is.
#[test]
fn a_payment_that_was_only_agreed_to_credits_nothing() {
    use crate::providers::{Mode, ProviderEvent, Providers};
    let (mut net, server) = world(0);
    let t = net.open_topup(20);
    server
        .db
        .exec("update checkouts set provider = 'gocardless', provider_method = 'pay_by_bank'");
    let mut keys = crate::credits_world::secrets();
    (keys.id, keys.mode, keys.secret_key) =
        ("gocardless".into(), Mode::Test, "sandbox_token".into());
    keys.public = None;
    let list = Providers::build(vec![keys], false, "http://127.0.0.1:8081").expect("the providers");
    let p = &list.list[0];
    let reference = server
        .db
        .column("select provider_ref from checkouts")
        .concat_or_empty();
    let now = net.now as i64;
    let event = |kind: &str| ProviderEvent {
        id: format!("EV-{kind}"),
        created_at: now,
        kind: kind.into(),
        object_id: Some("BRQ1".into()),
        provider_ref: Some(reference.clone()),
        objects: vec!["BRQ1".into()],
        payment: Some("PM1".into()),
        mandate: None,
        amount_cents: Some(2000),
        currency: Some("EUR".into()),
        settled_eur: None,
        reason: None,
        reason_text: None,
        country: None,
        unpaid: false,
    };
    for (kind, state) in [
        ("billing_requests.fulfilled", "open"),
        ("payments.confirmed", "paid"),
    ] {
        let ev = event(kind);
        let outcome = p.adapter.map(&ev).expect("an outcome");
        let note = crate::payments::webhook_note(&ev.id, now);
        crate::tests::ready(crate::providers::routes::apply(
            &server.svc,
            p,
            &outcome,
            now,
            &note,
        ))
        .expect("applied");
        assert_eq!(net.topup_state(&t.id).state, state, "{kind}");
    }
    assert_eq!(net.balance().0, 20_000_000);
}

#[test]
fn a_server_without_the_settings_has_no_credits_and_does_no_credits_work() {
    let (mut net, server) = world(0);
    let (svc, db) = crate::sqlite_db::sqlite_service();
    let r = crate::tests::ready(svc.handle(crate::tests::post("/v1/credits/hold", "{}"), 1));
    assert_eq!(r.status, 404);
    assert!(String::from_utf8_lossy(&r.body).contains("no_credits"));
    let before = db.requests();
    let now = azlin_proto::units::UnixSecs::new(1_797_681_600);
    assert!(crate::tests::ready(crate::credits_tick::run(&svc, now)).is_empty());
    assert_eq!(db.requests(), before);
    // and one with settings that do not read says so and runs without them
    server.svc.cfg.lock().unwrap().credits = Some("{}".into());
    assert!(crate::credits::Settings::of(&server.svc.config()).is_none());
    assert_eq!(net.balance().0, 0);
}

/// A refund's row and the ledger say different things: the day's look says so.
#[test]
fn a_refund_that_does_not_fit_the_ledger_is_said() {
    let (mut net, server, _, refund) = crate::credits_races_tests::refundable();
    refund.act()(&server);
    server.tick(net.now + 600);
    net.now += DAY;
    assert!(server.credits_tick(net.now).is_empty(), "a good one");
    server
        .db
        .exec("update credit_refunds set state = 'returned'");
    net.now += DAY;
    let said = server.credits_tick(net.now);
    assert!(said.iter().any(|p| p.contains("do not fit")), "{said:?}");
}

/// The day's checks run once a day, whenever its first tick comes.
#[test]
fn a_day_without_its_first_tick_is_checked_by_the_next_one() {
    let (mut net, server) = world(5);
    server.credits_tick(net.now);
    server
        .db
        .exec("update credit_topups set credited_micros = 1");
    let found = |s: &Server, now: u64| {
        let said = s.credits_tick(now);
        said.iter().filter(|p| p.contains("another amount")).count()
    };
    assert_eq!(found(&server, net.now + 300), 0, "checked today");
    // a quarter past seven, and not the first five minutes of the day
    net.now = (net.now / DAY + 1) * DAY + 26_100;
    assert_eq!(found(&server, net.now), 1);
    assert_eq!(found(&server, net.now + 300), 0);
}

/// One row that does not open holds back no other, and no generation of the token master.
#[test]
fn rows_go_on_to_a_new_token_master_behind_one_that_does_not_open() {
    let (mut net, server) = world(5);
    let bad = net.open_topup(20);
    let good = net.open_topup(20);
    server.db.exec(&format!(
        "update credit_topups set link = 'broken' where topup = '{}'",
        bad.id
    ));
    server.masters(&[(1, 9), (0, 7)]);
    server.credits_tick(net.now);
    let gen = |id: &str| {
        server.db.column(&format!(
            "select gen from credit_topups where topup = '{id}'"
        ))
    };
    assert_eq!(gen(&good.id), [Some("1".into())]);
    assert_eq!(gen(&bad.id), [Some("0".into())]);
}

/// An account that rests while the token master is replaced keeps its credit: it is MAC'd again within
/// the hours the earlier master still counts, and not only at the check of the next day.
#[test]
fn an_account_that_rests_through_a_rotation_keeps_its_credit() {
    let (mut net, server) = world(5);
    // checked today already
    server.credits_tick(net.now);
    server.rotate(net.now + 60);
    server.credits_tick(net.now + 300);
    net.now += 14 * 3600;
    assert_eq!(net.balance().0, 5_000_000);
    assert!(net.hold('o', "job", 100).is_ok() && net.hold('m', "job-2", 100).is_ok());
    net.now += DAY;
    assert!(server.credits_tick(net.now).is_empty());
}

/// A refund marked `refused` whose credit left the ledger all the same goes out at the day's look.
#[test]
fn a_refused_refund_whose_credit_left_goes_out() {
    let (mut net, server, _, refund) = crate::credits_races_tests::refundable();
    server.refunds_are(crate::credits_world::Refunds::Unreachable);
    refund.act()(&server);
    assert_eq!(net.balance().0, 10_000_000, "the credit has left");
    server
        .db
        .exec("update credit_refunds set state = 'refused', tried = 0, busy_until = null");
    server.refunds_are(crate::credits_world::Refunds::Go);
    net.now += DAY;
    for _ in 0..3 {
        server.tick(net.now);
        net.now += 600;
    }
    assert_eq!(server.refunds(), [(955, true)]);
    assert_eq!(net.balance(), (10_000_000, 0, 0));
}
