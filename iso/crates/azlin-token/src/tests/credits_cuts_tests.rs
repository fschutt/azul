//! Every request of a credits operation cut in every way (`cuts::every_cut`): the database fails it,
//! its answer is lost, it never arrives. Whatever stops between two steps - the payer's side and
//! the ledger are two databases - the operation asked again, or the tick alone, ends where the
//! clean run ends: nothing is credited twice, charged twice or lost.

use azlin_contract::credits::{RefundRequest, TopupAnswer, TopupOrder};
use azlin_credits::testlist::{keep_method, set_auto, Net, Payment};

use crate::credits_races_tests::{adds_up, refundable, world};
use crate::credits_world::{Charges, Refunds, Server};
use crate::cuts::{every_cut, every_death};
use crate::sqlite_db::Sqlite;

struct W {
    net: std::cell::RefCell<Net>,
    server: Server,
    id: String,
    events: Vec<Vec<u8>>,
}

fn w(net: Net, server: Server, id: String, events: Vec<Vec<u8>>) -> (Sqlite, W) {
    (
        server.db.clone(),
        W {
            net: net.into(),
            server,
            id,
            events,
        },
    )
}

/// The journal, the top-up, the holds and the refunds, without the random names.
fn state(db: &Sqlite, s: &Server) -> String {
    let rows = |sql: &str| {
        db.column(sql)
            .into_iter()
            .map(Option::unwrap_or_default)
            .collect::<Vec<_>>()
            .join(",")
    };
    format!(
        "journal {} | topups {} | holds {} | refunds {} | at the provider {} refunds, {} charges",
        rows("select kind || ' ' || amount_micros || ' ' || balance_micros || ' ' || held_micros || ' ' || owed_micros from credit_journal order by seq"),
        rows("select c.status || ' ' || t.moves || ' ' || t.credited_micros || ' ' || coalesce(t.intent_micros, '-') from credit_topups t join checkouts c on c.id = t.checkout_id order by t.rowid"),
        rows("select state || ' ' || coalesce(cost_micros, '-') from credit_holds order by rowid"),
        rows("select state || ' ' || amount_micros from credit_refunds"),
        s.refunds().len(),
        s.charges(),
    )
}

fn holds(db: &Sqlite, s: &Server) -> Result<(), String> {
    adds_up(db)?;
    if s.refunds().len() > 1 || s.charges() > 1 {
        return Err("the provider was asked twice".into());
    }
    Ok(())
}

fn ok(status: u16) -> Result<(), String> {
    if (200..300).contains(&status) {
        Ok(())
    } else {
        Err(format!("HTTP {status}"))
    }
}

fn post(w: &W, by: char, path: &str, body: &impl serde::Serialize) -> Result<(), String> {
    let body = serde_json::to_vec(body).expect("a body");
    ok(w.net.borrow_mut().send(by, "POST", path, &body).0)
}

fn get(w: &W, path: &str) -> Result<(), String> {
    ok(w.net.borrow_mut().send('o', "GET", path, b"").0)
}

/// A paid top-up: Stripe sends its two events, the app asks once.
#[test]
fn a_payment_cut_anywhere_is_credited_once() {
    let ran = every_cut(
        "credits_topup_paid",
        || {
            let (mut net, server) = world(0);
            let t = net.open_topup(20);
            let (_, _, cents, currency, _) = server.session(&t);
            let events = server.paid_events(&t, cents, &currency, net.now);
            w(net, server, t.id, events)
        },
        |_, w| {
            let now = w.net.borrow().now;
            for e in &w.events {
                ok(w.server.deliver(e, now))?;
            }
            get(w, &format!("/v1/credits/topup/{}", w.id))
        },
        |_, w| {
            let now = w.net.borrow().now;
            for e in &w.events {
                ok(w.server.deliver(e, now))?;
            }
            // nobody asks again: the tick alone brings it in
            w.server.credits_tick(now + 600);
            Ok(())
        },
        |db, w| holds(db, &w.server),
        |db, w| state(db, &w.server),
    );
    assert!(ran.requests >= 8, "{ran:?}");
}

/// A chargeback of a top-up of which a part was spent.
#[test]
fn a_chargeback_cut_anywhere_is_taken_back_once() {
    every_cut(
        "credits_taken_back",
        || {
            let (mut net, server) = world(0);
            let t = net.top_up(20);
            let h = net.hold('o', "job", 1000).expect("a hold");
            net.run(&h.hold, 1000);
            let event = server.dispute(&t.id, net.now);
            w(net, server, t.id, vec![event])
        },
        |_, w| {
            let now = w.net.borrow().now;
            ok(w.server.deliver(&w.events[0], now))?;
            get(w, &format!("/v1/credits/topup/{}", w.id))
        },
        |_, w| {
            let now = w.net.borrow().now;
            ok(w.server.deliver(&w.events[0], now))?;
            w.server.credits_tick(now + 600);
            Ok(())
        },
        |db, w| holds(db, &w.server),
        |db, w| state(db, &w.server),
    );
}

#[test]
fn a_new_top_up_cut_anywhere_is_one_checkout_with_one_page() {
    let order = |w: &W| TopupOrder {
        key: Some("k".into()),
        ..w.net.borrow().order(20)
    };
    every_cut(
        "credits_topup",
        || {
            let (net, server) = world(0);
            w(net, server, String::new(), vec![])
        },
        move |_, w| post(w, 'o', "/v1/credits/topup", &order(w)),
        move |_, w| {
            // a few seconds later: the page it asks for would end later too
            w.net.borrow_mut().now += 5;
            let order = order(w);
            let a: TopupAnswer = w
                .net
                .borrow_mut()
                .post('o', "/v1/credits/topup", &order)
                .map_err(|(s, r)| format!("{s} {}", r.code))?;
            // a page that could not be made ended its checkout: the order says so, and a new one pays
            if a.state == "open" && a.url.is_empty() {
                Err("an open top-up without a page".into())
            } else {
                Ok(())
            }
        },
        |db, w| {
            if db.count("from credit_topups") > 1 || w.server.sessions() > 1 {
                return Err("two top-ups for one order".into());
            }
            holds(db, &w.server)
        },
        |db, _| {
            let n = |t: &str| db.count(t);
            format!(
                "{} top-up, {} checkout, {} evidence",
                n("from credit_topups"),
                n("from checkouts where vat_rate_permille is not null"),
                n("from tax_evidence")
            )
        },
    );
}

#[test]
fn a_hold_cut_anywhere_is_one_hold() {
    let ask = |w: &W| w.net.borrow().hold_request("job", 100);
    every_cut(
        "credits_hold",
        || {
            let (net, server) = world(5);
            w(net, server, String::new(), vec![])
        },
        move |_, w| post(w, 'm', "/v1/credits/hold", &ask(w)),
        move |_, w| post(w, 'm', "/v1/credits/hold", &ask(w)),
        |db, w| holds(db, &w.server),
        |db, w| state(db, &w.server),
    );
}

#[test]
fn a_start_cut_anywhere_is_the_same_nodes_afterwards() {
    let start = |w: &W| {
        w.net
            .borrow_mut()
            .start('n', &w.id)
            .map(|_| ())
            .map_err(|(s, r)| format!("{s} {}", r.code))
    };
    every_cut(
        "credits_start",
        || {
            let (mut net, server) = world(5);
            let h = net.hold('o', "job", 100).expect("a hold");
            w(net, server, h.hold, vec![])
        },
        move |_, w| start(w),
        move |_, w| start(w),
        |db, w| holds(db, &w.server),
        |db, w| {
            format!(
                "{} | {}",
                state(db, &w.server),
                db.count("from credit_holds where node is not null")
            )
        },
    );
}

#[test]
fn a_receipt_cut_anywhere_is_charged_once() {
    let settle = |w: &W| {
        w.net
            .borrow_mut()
            .settle('n', &w.id, 100)
            .map(|_| ())
            .map_err(|(s, r)| format!("{s} {}", r.code))
    };
    every_cut(
        "credits_settle",
        || {
            let (mut net, server) = world(5);
            let h = net.hold('o', "job", 100).expect("a hold");
            net.start('n', &h.hold).expect("started");
            w(net, server, h.hold, vec![])
        },
        move |_, w| settle(w),
        move |_, w| settle(w),
        |db, w| holds(db, &w.server),
        |db, w| state(db, &w.server),
    );
}

/// The refund, with a provider that takes it, one that refuses it, and one whose answer is lost.
#[test]
fn a_refund_cut_anywhere_goes_out_once_and_leaves_the_balance_once() {
    for how in [Refunds::Go, Refunds::Refused, Refunds::Lost] {
        let ask = |w: &W| RefundRequest {
            account: w.net.borrow().account.clone(),
            topup: w.id.clone(),
            amount_micros: 10_000_000,
        };
        // the provider's own event, if it made one, and ticks behind the time a cut run has the
        // refund for itself
        let later = |w: &W| {
            let now = w.net.borrow().now;
            w.server.deliver_queue(now);
            w.server.credits_tick(now + 400);
            w.server.credits_tick(now + 800);
        };
        every_cut(
            "credits_refund",
            || {
                let (mut net, server) = world(0);
                let t = net.top_up(20);
                server.refunds_are(how);
                w(net, server, t.id, vec![])
            },
            move |_, w| post(w, 'o', "/v1/credits/refund", &ask(w)),
            move |_, w| {
                let r = post(w, 'o', "/v1/credits/refund", &ask(w));
                later(w);
                r
            },
            |db, w| holds(db, &w.server),
            move |db, w| {
                later(w);
                state(db, &w.server)
            },
        );
    }
}

/// A refund the provider took and that did not arrive: the credit comes back once.
#[test]
fn a_refund_that_came_back_cut_anywhere_is_credited_once() {
    every_cut(
        "credits_refund_failed",
        || {
            let (mut net, server, topup, refund) = refundable();
            refund.act()(&server);
            server.deliver_queue(net.now);
            net.now += 600;
            server.credits_tick(net.now);
            let t = net.topup_state(&topup);
            net.world.payment(&t, Payment::RefundFailed, net.now);
            w(net, server, topup, vec![])
        },
        |_, w| {
            w.server.credits_tick(w.net.borrow().now + 300);
            Ok(())
        },
        |_, w| {
            // nobody asks: the tick alone, once the time the cut run took is over
            w.server.credits_tick(w.net.borrow().now + 1000);
            Ok(())
        },
        |db, w| holds(db, &w.server),
        |db, w| state(db, &w.server),
    );
}

#[test]
fn an_automatic_charge_cut_anywhere_is_made_once() {
    for fails in [false, true] {
        every_cut(
            "credits_auto",
            move || {
                let (mut net, server) = world(0);
                net.raise_all(50);
                keep_method(&mut net);
                let h = net.hold('o', "job", 1000).expect("a hold");
                net.run(&h.hold, 1000);
                set_auto(&mut net, 'o', true, 50).expect("on");
                net.world.charges_succeed(!fails);
                w(net, server, String::new(), vec![])
            },
            |_, w| {
                w.server.credits_tick(w.net.borrow().now + 600);
                Ok(())
            },
            |_, w| {
                w.server.credits_tick(w.net.borrow().now + 900);
                Ok(())
            },
            |db, w| holds(db, &w.server),
            |db, w| {
                w.server.deliver_queue(w.net.borrow().now + 900);
                w.server.credits_tick(w.net.borrow().now + 1200);
                state(db, &w.server)
            },
        );
    }
}

#[test]
fn a_storage_day_cut_anywhere_is_charged_once() {
    every_cut(
        "credits_storage_day",
        || {
            let (mut net, server) = world(5);
            net.report('s', 3 << 30).expect("taken");
            net.now += 86_400;
            w(net, server, String::new(), vec![])
        },
        |_, w| {
            w.server.credits_tick(w.net.borrow().now);
            Ok(())
        },
        |_, w| {
            w.server.credits_tick(w.net.borrow().now + 300);
            Ok(())
        },
        |db, w| holds(db, &w.server),
        |db, w| state(db, &w.server),
    );
}

// ---- runs that die: nothing of them is cleaned up, and the tick alone ends what they began ------

/// Ticks for a quarter of an hour, with the provider's events in between.
fn a_while(w: &W) {
    let now = w.net.borrow().now;
    for i in 1..=4 {
        w.server.deliver_queue(now + i * 300);
        w.server.credits_tick(now + i * 300);
    }
}

#[test]
fn a_refund_whose_run_dies_anywhere_is_ended_by_the_tick() {
    for how in [Refunds::Go, Refunds::Refused, Refunds::Lost] {
        every_death(
            "credits_refund",
            || {
                let (net, server, topup, _) = refundable();
                server.refunds_are(how);
                w(net, server, topup, vec![])
            },
            |w| {
                let wish = RefundRequest {
                    account: w.net.borrow().account.clone(),
                    topup: w.id.clone(),
                    amount_micros: 10_000_000,
                };
                let _ = post(w, 'o', "/v1/credits/refund", &wish);
            },
            a_while,
            |db, w| {
                adds_up(db).expect("adds up");
                state(db, &w.server)
            },
        );
    }
}

#[test]
fn a_refund_that_came_back_and_whose_run_dies_anywhere_is_credited_by_the_tick() {
    every_death(
        "credits_refund_failed",
        || {
            let (mut net, server, topup, refund) = refundable();
            refund.act()(&server);
            server.deliver_queue(net.now);
            net.now += 600;
            server.credits_tick(net.now);
            let failed = server.stripe.fail_refund();
            let event = server.event("refund.failed", &failed, net.now);
            assert_eq!(server.deliver(&event, net.now), 200);
            w(net, server, topup, vec![])
        },
        |w| {
            let _ = get(w, &format!("/v1/credits/topup/{}", w.id));
        },
        a_while,
        |db, w| state(db, &w.server),
    );
}

#[test]
fn an_automatic_charge_whose_run_dies_anywhere_is_made_once() {
    for how in [Charges::Go, Charges::Declined, Charges::Lost] {
        every_death(
            "credits_auto",
            || {
                let (mut net, server) = world(0);
                net.raise_all(50);
                keep_method(&mut net);
                let h = net.hold('o', "job", 1000).expect("a hold");
                net.run(&h.hold, 1000);
                set_auto(&mut net, 'o', true, 50).expect("on");
                server.charges_are(how);
                w(net, server, String::new(), vec![])
            },
            |w| {
                w.server.credits_tick(w.net.borrow().now + 60);
            },
            a_while,
            |db, w| {
                adds_up(db).expect("adds up");
                state(db, &w.server)
            },
        );
    }
}

#[test]
fn a_payment_and_a_storage_day_whose_run_dies_anywhere_are_booked_once() {
    every_death(
        "credits_tick",
        || {
            let (mut net, server) = world(5);
            net.report('s', 3 << 30).expect("taken");
            net.now += 86_400;
            let t = net.open_topup(20);
            let (_, _, cents, currency, _) = server.session(&t);
            for e in server.paid_events(&t, cents, &currency, net.now) {
                assert_eq!(server.deliver(&e, net.now), 200);
            }
            w(net, server, t.id, vec![])
        },
        |w| {
            w.server.credits_tick(w.net.borrow().now + 60);
        },
        a_while,
        |db, w| {
            adds_up(db).expect("adds up");
            let booked = db.count("from credit_storage where booked = 1");
            // in whatever order the two came
            let sum = "select kind || ' ' || sum(amount_micros) from credit_journal group by kind order by kind";
            let sums: Vec<String> = db.column(sum).into_iter().flatten().collect();
            format!("{sums:?} {booked} {:?}", w.net.borrow_mut().balance())
        },
    );
}
