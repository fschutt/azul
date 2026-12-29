//! Money that goes back: refunds the provider is slow or silent about, refunds of the operator
//! beside the owner's, disputes and the bank's questions, and payments that come late.

use azlin_contract::credits::{RefundAnswer, RefundRequest, TopupAnswer, TopupOrder};
use azlin_credits::testlist::{keep_method, set_auto, Net, Payment};
use azlin_proto::payment_events::Late;

use crate::credits_races_tests::{adds_up, refundable, world};
use crate::credits_world::{Charges, Refunds, Server};

const DAY: u64 = 86_400;

fn later(net: &mut Net, server: &Server) {
    net.now += 600;
    server.tick(net.now);
    adds_up(&server.db).expect("adds up");
}

fn ask(net: &mut Net, topup: &str, units: u64) -> Result<RefundAnswer, (u16, String)> {
    net.now += 1;
    let r = RefundRequest {
        account: net.account.clone(),
        topup: topup.into(),
        amount_micros: units * 1_000_000,
    };
    net.post('o', "/v1/credits/refund", &r)
        .map_err(|(status, r)| (status, r.code))
}

#[test]
fn a_refund_waits_for_a_provider_that_does_not_answer_and_then_goes_out_once() {
    let (mut net, server, topup, _) = refundable();
    server.refunds_are(Refunds::Unreachable);
    assert_eq!(ask(&mut net, &topup, 10).expect("noted").state, "waiting");
    for _ in 0..3 {
        later(&mut net, &server);
        assert_eq!(
            net.balance(),
            (10_000_000, 0, 0),
            "nobody spends it meanwhile"
        );
    }
    assert!(server.refunds().is_empty());
    server.refunds_are(Refunds::Go);
    for _ in 0..3 {
        later(&mut net, &server);
    }
    assert_eq!(server.refunds(), [(955, true)]);
    assert_eq!(net.balance(), (10_000_000, 0, 0));
    // once for a top-up: another wish hears that, whatever its amount
    for units in [10, 5] {
        let no = ask(&mut net, &topup, units).expect_err("once");
        assert_eq!(no, (409, "refunded".into()));
    }
    assert_eq!((server.refunds().len(), net.balance().0), (1, 10_000_000));
}

#[test]
fn a_refund_whose_answer_was_lost_is_found_by_its_name() {
    let (mut net, server, topup, _) = refundable();
    server.refunds_are(Refunds::Lost);
    assert_eq!(ask(&mut net, &topup, 10).expect("noted").state, "waiting");
    // its event does not come either
    server.stripe.0.lock().unwrap().queue.clear();
    // the key of the request is forgotten by then: asked again it would be a second refund
    server.stripe.forget_keys();
    net.now += 2 * DAY;
    server.credits_tick(net.now);
    assert_eq!(server.refunds(), [(955, true)]);
    assert_eq!(
        server
            .db
            .count("from credit_refunds where state = 'sent' and provider_refund is not null"),
        1
    );
    assert_eq!(net.balance(), (10_000_000, 0, 0));
}

#[test]
fn a_refund_of_the_operator_with_the_same_cents_is_not_the_owners() {
    let (mut net, server, topup, _) = refundable();
    let t = net.topup_state(&topup);
    net.world.payment(&t, Payment::QuarterBack, net.now);
    later(&mut net, &server);
    assert_eq!(net.balance(), (15_000_000, 0, 0));
    // 5.36 less 2 % and 0.25 is 5.00 (5.0028 rounded down)
    net.now += 1;
    let r = RefundRequest {
        account: net.account.clone(),
        topup: topup.clone(),
        amount_micros: 5_360_000,
    };
    let a: RefundAnswer = net.post('o', "/v1/credits/refund", &r).expect("refunded");
    assert_eq!((a.paid_micros, a.state.as_str()), (5_000_000, "sent"));
    for _ in 0..3 {
        later(&mut net, &server);
        assert_eq!(net.balance(), (15_000_000 - 5_360_000, 0, 0));
    }
    assert_eq!(server.refunds(), [(500, false), (500, true)]);
}

#[test]
fn a_question_of_the_bank_takes_nothing_and_a_dispute_takes_it_once() {
    let (mut net, server, topup, _) = refundable();
    let say = |net: &mut Net, kind: &str, status: &str, want: u64| {
        let body = server.dispute_event(&topup, kind, status, net.now);
        assert_eq!(server.deliver(&body, net.now), 200);
        later(net, &server);
        assert_eq!(net.balance(), (want, 0, 0), "{kind} {status}");
    };
    say(
        &mut net,
        "charge.dispute.created",
        "warning_needs_response",
        20_000_000,
    );
    say(
        &mut net,
        "charge.dispute.closed",
        "warning_closed",
        20_000_000,
    );
    // the bank makes a dispute of it
    say(
        &mut net,
        "charge.dispute.funds_withdrawn",
        "needs_response",
        0,
    );
    say(&mut net, "charge.dispute.created", "needs_response", 0);
    say(&mut net, "charge.dispute.closed", "won", 20_000_000);
    // the event about the money that left comes once more, late
    say(
        &mut net,
        "charge.dispute.funds_withdrawn",
        "won",
        20_000_000,
    );
    say(
        &mut net,
        "charge.dispute.funds_reinstated",
        "won",
        20_000_000,
    );
}

#[test]
fn a_dispute_that_is_read_back_means_what_its_status_says() {
    let (_net, server, topup, _) = refundable();
    let p = &server.svc.providers.list[0];
    let http = server.svc.provider_http.as_deref().expect("a provider");
    for (status, kind) in [
        ("needs_response", "charge.dispute.created"),
        ("warning_under_review", "charge.dispute.inquiry"),
        ("won", "charge.dispute.won"),
        ("lost", "charge.dispute.withdrawn"),
    ] {
        let id = server.dispute_stands(&topup, status);
        let ev = crate::tests::ready(p.adapter.fetch(http, &p.keys, &id, 0)).expect("a dispute");
        assert_eq!(ev.kind, kind, "{status}");
    }
}

#[test]
fn a_dispute_of_which_only_the_end_arrives_takes_the_credit() {
    let (mut net, server, topup, _) = refundable();
    let body = server.dispute_event(&topup, "charge.dispute.closed", "lost", net.now);
    for _ in 0..2 {
        assert_eq!(server.deliver(&body, net.now), 200);
        later(&mut net, &server);
        assert_eq!(net.balance(), (0, 0, 0));
    }
}

/// The bank takes the payment back while the owner's refund of it waits, and the refund is then
/// refused: what comes back into the ledger goes to the chargeback.
#[test]
fn a_chargeback_while_a_refund_waits_leaves_nothing_behind() {
    let (mut net, server, topup, _) = refundable();
    server.refunds_are(Refunds::Unreachable);
    assert_eq!(ask(&mut net, &topup, 10).expect("noted").state, "waiting");
    let body = server.dispute(&topup, net.now);
    assert_eq!(server.deliver(&body, net.now), 200);
    later(&mut net, &server);
    server.refunds_are(Refunds::Refused);
    for _ in 0..3 {
        later(&mut net, &server);
    }
    assert!(server.refunds().is_empty());
    assert_eq!(net.balance(), (0, 0, 0));
}

#[test]
fn late_money_in_another_currency_than_the_accounts_is_the_operators_to_send_back() {
    let (mut net, server) = world(0);
    let euros = net.open_topup(20);
    let order = TopupOrder {
        currency: Some("USD".into()),
        ..net.order(10)
    };
    let r = net
        .post::<TopupAnswer>('o', "/v1/credits/topup", &order)
        .expect_err("the euros may still come");
    assert_eq!((r.0, r.1.code.as_str()), (409, "other_currency"));
    // the page ran out, and the bank transfer the payer made on it is on its way
    net.now += 1;
    net.world.payment(&euros, Payment::Expired, net.now);
    let dollars: TopupAnswer = net
        .post('o', "/v1/credits/topup", &order)
        .expect("a top-up");
    net.now += 1;
    net.world.payment(&dollars, Payment::Paid, net.now);
    assert_eq!(net.topup_state(&dollars.id).state, "paid");
    net.world.payment(&euros, Payment::Paid, net.now);
    later(&mut net, &server);
    let noted = format!(
        "from payment_events where kind = 'paid' and amount_cents = 2000 and action = '{}'",
        Late::Payment.as_str()
    );
    assert_eq!(server.db.count(&noted), 1, "the operator sends it back");
    let dollars_only = |net: &mut Net| {
        let s = net.status();
        assert_eq!(
            (s.currency.as_str(), s.balance_micros, s.owed_micros),
            ("USD", 10_000_000, 0)
        );
    };
    dollars_only(&mut net);
    // and when he does, it takes nothing from the account
    net.world.payment(&euros, Payment::QuarterBack, net.now);
    later(&mut net, &server);
    dollars_only(&mut net);
}

/// The retention deletes declined attempts, and their numbers are given out again.
#[test]
fn a_payment_whose_number_was_a_deleted_attempts_is_credited() {
    let (mut net, server) = world(0);
    let t = net.open_topup(20);
    net.world.payment(&t, Payment::Failed, net.now);
    server.credits_tick(net.now);
    server
        .db
        .exec("delete from payment_events where kind = 'declined'");
    net.world.payment(&t, Payment::Paid, net.now);
    // the app does not ask: the tick alone
    server.credits_tick(net.now + 300);
    assert_eq!(net.balance().0, 20_000_000);
}

#[test]
fn a_new_token_master_during_an_automatic_charge_charges_nothing_twice() {
    let (mut net, server) = world(0);
    net.raise_all(50);
    keep_method(&mut net);
    let h = net.hold('o', "job", 1000).expect("a hold");
    net.run(&h.hold, 1000);
    set_auto(&mut net, 'o', true, 50).expect("on");
    net.now += 600;
    // charged, and the webhook waits
    server.credits_tick(net.now);
    assert_eq!((server.charges(), net.balance().0), (1, 4_000_000));
    let midnight = (net.now / DAY + 1) * DAY;
    server.rotate(midnight - 60);
    // past the first tick of a day everything is under the new one, and the old one goes
    net.now = midnight + 10;
    server.credits_tick(net.now);
    server.masters(&[(1, 9)]);
    for _ in 0..3 {
        net.now += 600;
        server.credits_tick(net.now);
    }
    assert_eq!(server.charges(), 1);
    server.deliver_queue(net.now);
    later(&mut net, &server);
    assert_eq!((server.charges(), net.balance().0), (1, 14_000_000));
    // and the way to pay is still there for the next one
    let h = net.hold('o', "next", 7000).expect("a hold");
    net.start('n', &h.hold).expect("started");
    net.settle('n', &h.hold, 10_000).expect("settled");
    later(&mut net, &server);
    assert_eq!((server.charges(), net.balance().0), (2, 14_000_000));
}

/// The bank sends the money back weeks later, and no event says so.
#[test]
fn a_refund_that_came_back_is_found_without_an_event() {
    let (mut net, server, topup, _) = refundable();
    assert_eq!(ask(&mut net, &topup, 10).expect("refunded").state, "sent");
    later(&mut net, &server);
    let asked = |s: &Server| {
        let st = s.stripe.0.lock().unwrap();
        st.calls
            .iter()
            .filter(|c| c.0 == "GET" && c.1.starts_with("/v1/refunds?"))
            .count()
    };
    let before = asked(&server);
    for _ in 0..5 {
        later(&mut net, &server);
    }
    assert_eq!(asked(&server), before, "not on the day it went out");
    net.now += 20 * DAY;
    server.stripe.fail_refund();
    for _ in 0..5 {
        later(&mut net, &server);
    }
    assert_eq!(
        net.balance(),
        (20_000_000, 0, 0),
        "the credit is back, once"
    );
    assert_eq!(asked(&server), before + 1, "asked once on that day");
}

/// `refund.failed` arrives before the `refund.created` it corrects.
#[test]
fn a_failed_refund_whose_events_come_in_the_wrong_order_is_credited_once() {
    let (mut net, server, topup, _) = refundable();
    assert_eq!(ask(&mut net, &topup, 10).expect("refunded").state, "sent");
    let (kind, made) = server
        .stripe
        .0
        .lock()
        .unwrap()
        .queue
        .pop_front()
        .expect("an event");
    let failed = server.stripe.fail_refund();
    assert_eq!(
        server.deliver(&server.event("refund.failed", &failed, net.now), net.now),
        200
    );
    later(&mut net, &server);
    assert_eq!(
        server.deliver(&server.event(&kind, &made, net.now), net.now),
        200
    );
    for _ in 0..3 {
        net.now += DAY;
        later(&mut net, &server);
    }
    assert_eq!(net.balance(), (20_000_000, 0, 0));
}

/// The run that took the refund died, so its event is read while nobody may carry it.
#[test]
fn a_failed_refund_whose_run_died_is_credited_by_the_tick_alone() {
    let (mut net, server, topup, _) = refundable();
    assert_eq!(ask(&mut net, &topup, 10).expect("refunded").state, "sent");
    later(&mut net, &server);
    let failed = server.stripe.fail_refund();
    assert_eq!(
        server.deliver(&server.event("refund.failed", &failed, net.now), net.now),
        200
    );
    server.db.exec(&format!(
        "update credit_refunds set busy_until = {}",
        net.now + 590
    ));
    for _ in 0..3 {
        net.now += 300;
        server.credits_tick(net.now);
    }
    assert_eq!(net.balance(), (20_000_000, 0, 0));
    adds_up(&server.db).expect("adds up");
}

/// The operator gives the same cents back by hand while the owner's refund waits, and the owner's
/// is refused then.
#[test]
fn a_refund_by_hand_of_the_same_cents_beside_a_refused_one_is_counted() {
    let (mut net, server, topup, _) = refundable();
    server.refunds_are(Refunds::Unreachable);
    assert_eq!(ask(&mut net, &topup, 10).expect("noted").state, "waiting");
    server.stripe.refund_by_hand(955);
    server.deliver_queue(net.now);
    later(&mut net, &server);
    server.refunds_are(Refunds::Refused);
    for _ in 0..4 {
        later(&mut net, &server);
    }
    assert_eq!(server.refunds(), [(955, false)]);
    assert_eq!(net.balance(), (20_000_000 - 9_550_000, 0, 0));
}

/// A clock that was a year ahead once holds nothing up for a year.
#[test]
fn a_clock_that_was_ahead_holds_up_no_refund_and_no_charge() {
    let (mut net, server, topup, _) = refundable();
    server.refunds_are(Refunds::Unreachable);
    assert_eq!(ask(&mut net, &topup, 10).expect("noted").state, "waiting");
    let ahead = net.now + 365 * DAY;
    server
        .db
        .exec(&format!("update credit_refunds set busy_until = {ahead}"));
    server.db.exec(&format!(
        "update credit_accounts set auto_day = {}",
        ahead / DAY
    ));
    server.refunds_are(Refunds::Go);
    later(&mut net, &server);
    assert_eq!(server.refunds(), [(955, true)]);
    assert_eq!(
        server.db.count("from credit_refunds where state = 'sent'"),
        1
    );
}

#[test]
fn a_late_payment_the_operator_keeps_is_no_credit() {
    let (mut net, server) = world(0);
    let euros = net.open_topup(20);
    net.world.payment(&euros, Payment::Expired, net.now);
    let order = TopupOrder {
        currency: Some("USD".into()),
        ..net.order(10)
    };
    let dollars: TopupAnswer = net
        .post('o', "/v1/credits/topup", &order)
        .expect("a top-up");
    net.world.payment(&dollars, Payment::Paid, net.now);
    assert_eq!(net.topup_state(&dollars.id).state, "paid");
    net.world.payment(&euros, Payment::Paid, net.now);
    let event = server
        .db
        .column("select max(id) from payment_events where amount_cents = 2000");
    let event = event
        .into_iter()
        .flatten()
        .next()
        .and_then(|e| e.parse().ok())
        .expect("an event");
    server.db.stmt(&azlin_proto::payment_events::keep_stmt(
        event,
        Some("sent a voucher"),
    ));
    for _ in 0..2 {
        net.now += DAY;
        assert!(server.credits_tick(net.now).is_empty());
    }
    assert_eq!(
        server
            .db
            .count("from credit_topups where intent_micros is not null"),
        0
    );
    assert_eq!(net.balance().0, 10_000_000);
}

/// A part of a payment is taken back by a dispute: what is left of it is in the balance, and the
/// top-up says that it was paid.
#[test]
fn a_dispute_about_a_part_leaves_the_rest() {
    let (mut net, server, topup, _) = refundable();
    server.dispute_stands(&topup, "needs_response");
    let mut o = server
        .stripe
        .0
        .lock()
        .unwrap()
        .disputes
        .values()
        .next()
        .expect("a dispute")
        .clone();
    o["amount"] = 500.into();
    let body = server.event("charge.dispute.created", &o, net.now);
    assert_eq!(server.deliver(&body, net.now), 200);
    later(&mut net, &server);
    assert_eq!(net.balance(), (15_000_000, 0, 0));
    assert_eq!(net.topup_state(&topup).state, "paid");
}

// ---- the automatic top-up -----------------------------------------------------------------------

/// An account with 4.00 left whose automatic top-up of 10.00 is due.
fn due() -> (Net, Server) {
    let (mut net, server) = world(0);
    net.raise_all(50);
    keep_method(&mut net);
    let h = net.hold('o', "job", 1000).expect("a hold");
    net.run(&h.hold, 1000);
    set_auto(&mut net, 'o', true, 50).expect("on");
    (net, server)
}

#[test]
fn an_automatic_charge_goes_on_when_the_provider_is_there_again() {
    for how in [Charges::Down, Charges::Unauthorized, Charges::Lost] {
        let (mut net, server) = due();
        server.charges_are(how);
        for _ in 0..3 {
            net.now += 600;
            server.credits_tick(net.now);
        }
        assert!(
            net.status().auto.expect("set").on,
            "{how:?}: nobody was refused"
        );
        let made = usize::from(how == Charges::Lost);
        assert_eq!(server.charges(), made, "{how:?}");
        // the day after, when the provider has forgotten the key of the request
        server.stripe.forget_keys();
        server.charges_are(Charges::Go);
        net.now += DAY;
        for _ in 0..4 {
            later(&mut net, &server);
        }
        assert_eq!(
            (server.charges(), net.balance().0),
            (1, 14_000_000),
            "{how:?}: once"
        );
        assert!(net.status().notices.is_empty(), "{how:?}");
    }
}

#[test]
fn an_automatic_charge_nobody_can_ask_about_ends_after_three_days() {
    let (mut net, server) = due();
    server.charges_are(Charges::Down);
    for _ in 0..5 {
        net.now += DAY;
        server.credits_tick(net.now);
    }
    let s = net.status();
    assert!(!s.auto.expect("set").on);
    assert_eq!(s.notices[0].kind, "auto_off");
    server.charges_are(Charges::Go);
    later(&mut net, &server);
    assert_eq!((server.charges(), net.balance().0), (0, 4_000_000));
}

/// The card that was kept last is the one that is charged, whatever was written again since.
#[test]
fn the_card_of_the_latest_payment_is_charged() {
    let (mut net, server) = due();
    server.rotate(net.now);
    // another card, kept under the new master while the old one's row is there
    keep_method(&mut net);
    net.now += 1;
    let customer = |s: &Server| {
        s.db.column("select max(id) from payment_events where kind = 'paid'")
    };
    let latest = customer(&server);
    server.credits_tick(net.now);
    // the first top-up asks once more, as after a provider that did not answer
    server
        .db
        .exec("update credit_topups set keep_method = 1 where keep_method = 2");
    server.credits_tick(net.now + 300);
    assert_eq!(
        server.db.column("select paid_event from credit_methods"),
        latest
    );
    server.masters(&[(1, 9)]);
    let h = net.hold('o', "job-2", 5000).expect("a hold");
    net.run(&h.hold, 5000);
    later(&mut net, &server);
    later(&mut net, &server);
    let st = server.stripe.0.lock().unwrap();
    let customers: Vec<&String> = st.charged.iter().map(|c| &c.0).collect();
    assert_eq!(customers, [st.kept.last().expect("a card")]);
}
