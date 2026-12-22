//! Many requests at once, each on a thread of its own against one database: the credit of one
//! account is never spent twice, a hold is charged once, a payment is credited once and a refund
//! goes out once, whichever of them comes first. The threads meet between the database's requests,
//! as isolates do; every answer that says "busy" is asked again, as a client does. Where the order
//! decides, [`every_meeting`] runs the one whole between any two requests of the other.

use std::sync::{Arc, Barrier, Mutex};

use azlin_contract::credits::{
    AutoRequest, HoldAnswer, RefundRequest, ReleaseRequest, SettleAnswer, SettleRequest,
    StartAnswer, StartRequest, StorageReport, TopupAnswer, TopupOrder,
};
use azlin_credits::audit::{Line, Sum};
use azlin_credits::testlist::{keep_method, read, set_auto, Answer, Net};

use crate::credits_world::Server;
use crate::sqlite_db::Sqlite;

/// A server, and a network with `units` on it.
pub(crate) fn world(units: u64) -> (Net, Server) {
    let kept: Mutex<Option<Server>> = Mutex::new(None);
    let make = |config: &azlin_credits::server::Config| {
        let s = Server::new(config);
        *kept.lock().unwrap() = Some(s.clone());
        Box::new(s) as Box<dyn azlin_credits::testlist::World>
    };
    let net = if units == 0 {
        Net::new(&make)
    } else {
        Net::funded(&make, units)
    };
    let server = kept.lock().unwrap().take().expect("a server");
    (net, server)
}

/// The journal of the one account adds up to its row, and its open holds are its ledger's.
pub(crate) fn adds_up(db: &Sqlite) -> Result<(), String> {
    let sql = "select seq || '|' || kind || '|' || amount_micros || '|' || extra_micros || '|' || balance_micros || '|' || held_micros || '|' || owed_micros from credit_journal order by seq";
    let mut sum = Sum::default();
    for row in db.column(sql).into_iter().flatten() {
        let f: Vec<&str> = row.split('|').collect();
        let n = |i: usize| f[i].parse::<u64>().map_err(|e| format!("{row}: {e}"));
        let line = Line {
            seq: n(0)?,
            kind: f[1],
            amount: n(2)?,
            extra: n(3)?,
            balance: n(4)?,
            held: n(5)?,
            owed: n(6)?,
        };
        sum = sum.add(&line).map_err(|w| w.to_string())?;
    }
    let one = |sql: &str| {
        db.column(sql)
            .first()
            .cloned()
            .flatten()
            .unwrap_or_default()
    };
    let row = one(
        "select balance_micros || ' ' || held_micros || ' ' || owed_micros from credit_accounts",
    );
    if row != format!("{} {} {}", sum.balance, sum.held, sum.owed) {
        return Err(format!("the account says {row}, its journal {sum:?}"));
    }
    let caps = one("select coalesce(sum(cap_micros), 0) from credit_holds where state = 'open'");
    if caps != sum.held.to_string() {
        return Err(format!("{caps} in open holds, {} held", sum.held));
    }
    Ok(())
}

/// Runs `work` on `n` threads that start together.
fn at_once<T: Send + 'static>(
    n: usize,
    work: impl Fn(usize) -> T + Send + Sync + 'static,
) -> Vec<T> {
    let (work, gate) = (Arc::new(work), Arc::new(Barrier::new(n)));
    let threads: Vec<_> = (0..n)
        .map(|i| {
            let (work, gate) = (Arc::clone(&work), Arc::clone(&gate));
            std::thread::spawn(move || {
                gate.wait();
                work(i)
            })
        })
        .collect();
    threads
        .into_iter()
        .map(|t| t.join().expect("a thread"))
        .collect()
}

/// An operation of an isolate.
pub(crate) type Act = Arc<dyn Fn(&Server) + Send + Sync>;

/// Runs `one` with the whole of `other` right before its first request, then before its second, and
/// so on, each time in a new world, and looks at what they left. Every order in which `other` can
/// come between the steps of `one` is there; the number of them is returned.
pub(crate) fn every_meeting(
    world: impl Fn() -> (Net, Server, Act, Act),
    left: impl Fn(&mut Net, &Server, &str),
) -> usize {
    for at in 1.. {
        let (mut net, server, one, other) = world();
        let s = server.clone();
        server.db.before_request(at, move || other(&s));
        one(&server);
        if !server.db.met() {
            assert!(at > 2, "an operation of {} requests meets nobody", at - 1);
            return at - 1;
        }
        let place = format!("before request {at}");
        adds_up(&server.db).unwrap_or_else(|e| panic!("{place}: {e}"));
        left(&mut net, &server, &place);
    }
    unreachable!("an operation has an end")
}

/// A signed request that a thread sends.
#[derive(Clone)]
pub(crate) struct Signed {
    path: &'static str,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    now: u64,
}

impl Signed {
    /// Sends it once, whatever the answer is.
    pub(crate) fn act(&self) -> Act {
        let r = self.clone();
        Arc::new(move |s| {
            s.handle("POST", r.path, &r.headers, &r.body, r.now);
        })
    }
}

/// The credits' part of the tick at `now`.
pub(crate) fn tick_at(now: u64) -> Act {
    Arc::new(move |s| {
        s.credits_tick(now);
    })
}

pub(crate) fn signed(
    net: &Net,
    by: char,
    path: &'static str,
    body: &impl serde::Serialize,
) -> Signed {
    let body = serde_json::to_vec(body).expect("a body");
    Signed {
        path,
        headers: net.headers(by, "POST", path, &body),
        body,
        now: net.now,
    }
}

/// Sends until the server has an answer.
fn send<T: serde::de::DeserializeOwned>(s: &Server, r: &Signed) -> Answer<T> {
    loop {
        let a = s.handle("POST", r.path, &r.headers, &r.body, r.now);
        if !matches!(a.status, 502 | 503) {
            return read((a.status, a.body));
        }
        std::thread::yield_now();
    }
}

#[test]
fn a_hundred_spends_at_once_never_pass_the_balance() {
    let (mut net, server) = world(5);
    net.raise_all(50);
    // 0.15 each: 33 of them fit into 5.00, and what is left is less than the smallest hold
    let asks: Vec<Signed> = (0..100)
        .map(|i| {
            signed(
                &net,
                'o',
                "/v1/credits/hold",
                &net.hold_request(&format!("job-{i}"), 100),
            )
        })
        .collect();
    let s = server.clone();
    let answers = at_once(100, move |i| send::<HoldAnswer>(&s, &asks[i]));
    let held: Vec<HoldAnswer> = answers
        .iter()
        .filter_map(|a| a.as_ref().ok().cloned())
        .collect();
    let refused = answers
        .iter()
        .filter(|a| matches!(a, Err((402, r)) if r.code == "spend_limit"))
        .count();
    assert_eq!((held.len(), refused), (33, 67));
    assert_eq!(held.iter().map(|h| h.cap_micros).sum::<u64>(), 33 * 150_000);
    assert_eq!(net.balance(), (5_000_000, 33 * 150_000, 0));
    adds_up(&server.db).expect("adds up");
    let starts: Vec<Signed> = held
        .iter()
        .map(|h| {
            signed(
                &net,
                'n',
                "/v1/credits/start",
                &StartRequest {
                    hold: h.hold.clone(),
                },
            )
        })
        .collect();
    let s = server.clone();
    let started = at_once(33, move |i| send::<StartAnswer>(&s, &starts[i]));
    assert!(started.iter().all(Result::is_ok), "{started:?}");
    // each settled by three copies of the same receipt at once
    let receipts: Vec<Signed> = held
        .iter()
        .map(|h| {
            signed(
                &net,
                'n',
                "/v1/credits/settle",
                &SettleRequest {
                    hold: h.hold.clone(),
                    cpu_s: 100,
                    egress_bytes: 0,
                },
            )
        })
        .collect();
    let s = server.clone();
    let settled = at_once(99, move |i| send::<SettleAnswer>(&s, &receipts[i % 33]));
    for a in settled {
        let a = a.expect("settled");
        assert_eq!((a.cost_micros, a.released_micros), (100_000, 50_000));
    }
    assert_eq!(net.balance(), (5_000_000 - 3_300_000, 0, 0));
    assert_eq!(
        server.db.count("from credit_journal where kind = 'settle'"),
        33
    );
    adds_up(&server.db).expect("adds up");
}

#[test]
fn two_nodes_at_once_start_a_job_on_one_of_them() {
    let made = || {
        let (mut net, server) = world(5);
        let h = net.hold('o', "job", 100).expect("a hold");
        let start = |by| {
            signed(
                &net,
                by,
                "/v1/credits/start",
                &StartRequest {
                    hold: h.hold.clone(),
                },
            )
        };
        let (one, other) = (start('n').act(), start('x').act());
        (net, server, one, other)
    };
    every_meeting(made, |net, server, place| {
        let hold = server
            .db
            .column("select hold from credit_holds")
            .into_iter()
            .flatten()
            .collect::<String>();
        let settled: Vec<bool> = ['n', 'x']
            .into_iter()
            .map(|by| net.settle(by, &hold, 40).is_ok())
            .collect();
        assert_eq!(
            settled.iter().filter(|s| **s).count(),
            1,
            "{place}: {settled:?}"
        );
        assert_eq!(net.balance(), (4_960_000, 0, 0), "{place}");
    });
}

#[test]
fn a_receipt_and_the_end_of_its_hold_at_once_close_it_once() {
    let made = |receipt_first: bool| {
        move || {
            let (mut net, server) = world(5);
            let h = net.hold('o', "job", 100).expect("a hold");
            net.start('n', &h.hold).expect("started");
            net.now = h.expires_at + 3601;
            let receipt = signed(
                &net,
                'n',
                "/v1/credits/settle",
                &SettleRequest {
                    hold: h.hold,
                    cpu_s: 100,
                    egress_bytes: 0,
                },
            )
            .act();
            let end = tick_at(net.now);
            let (one, other) = if receipt_first {
                (receipt, end)
            } else {
                (end, receipt)
            };
            (net, server, one, other)
        }
    };
    let ends = Mutex::new(std::collections::BTreeSet::new());
    for receipt_first in [true, false] {
        every_meeting(made(receipt_first), |net, server, place| {
            let (balance, held, _) = net.balance();
            assert_eq!(held, 0, "{place}");
            assert!(
                balance == 5_000_000 || balance == 4_900_000,
                "{place}: {balance}"
            );
            assert_eq!(
                server
                    .db
                    .count("from credit_journal where kind in ('settle', 'release')"),
                1,
                "{place}"
            );
            ends.lock().unwrap().insert(balance);
        });
    }
    assert_eq!(
        ends.into_inner().unwrap().len(),
        2,
        "each of them comes first somewhere"
    );
}

#[test]
fn a_payment_announced_by_twenty_deliveries_at_once_is_credited_once() {
    let (mut net, server) = world(0);
    let t = net.open_topup(20);
    let (_, _, cents, currency, _) = server.session(&t);
    let events = server.paid_events(&t, cents, &currency, net.now);
    let path = format!("/v1/credits/topup/{}", t.id);
    let headers = net.headers('o', "GET", &path, b"");
    let (s, now) = (server.clone(), net.now);
    at_once(30, move |i| match i % 3 {
        0 => {
            // Stripe sends again what was not answered with 200
            while s.deliver(&events[i % 2], now) != 200 {
                std::thread::yield_now();
            }
        }
        1 => {
            s.handle("GET", &path, &headers, b"", now);
        }
        _ => s.svc_tick(now),
    });
    assert_eq!(net.topup_state(&t.id).state, "paid");
    assert_eq!(net.balance(), (20_000_000, 0, 0));
    assert_eq!(
        server
            .db
            .count("from credit_journal where kind = 'deposit'"),
        1
    );
    assert_eq!(
        server.db.count("from payment_events where kind = 'paid'"),
        1,
        "one sale in the books"
    );
    adds_up(&server.db).expect("adds up");
}

#[test]
fn one_order_sent_twenty_times_at_once_is_one_top_up_and_one_page() {
    let (net, server) = world(0);
    let order = signed(
        &net,
        'o',
        "/v1/credits/topup",
        &TopupOrder {
            key: Some("k".into()),
            ..net.order(20)
        },
    );
    let s = server.clone();
    let answers = at_once(20, move |_| send::<TopupAnswer>(&s, &order));
    let ids: std::collections::BTreeSet<String> = answers
        .into_iter()
        .map(|a| a.expect("a top-up").id)
        .collect();
    assert_eq!(ids.len(), 1);
    assert_eq!(
        (
            server.db.count("from credit_topups"),
            server.db.count("from checkouts")
        ),
        (1, 1)
    );
    let mut net = net;
    let page = net.topup_state(ids.first().expect("one"));
    assert!(
        page.url.starts_with("https://checkout.stripe.com/"),
        "{}",
        page.url
    );
    assert_eq!(server.sessions(), 1);
}

#[test]
fn a_refund_and_a_hold_at_once_never_give_the_same_credit_twice() {
    for round in 0..8 {
        let (mut net, server) = world(0);
        net.raise_all(50);
        let t = net.top_up(20);
        let refund = signed(
            &net,
            'o',
            "/v1/credits/refund",
            &RefundRequest {
                account: net.account.clone(),
                topup: t.id.clone(),
                amount_micros: 15_000_000,
            },
        );
        let hold = signed(
            &net,
            'o',
            "/v1/credits/hold",
            &net.hold_request("job", 10_000),
        );
        let s = server.clone();
        at_once(12, move |i| {
            let r = if i % 2 == 0 { &refund } else { &hold };
            s.handle("POST", r.path, &r.headers, &r.body, r.now);
        });
        net.now += 600;
        server.tick(net.now);
        let (balance, held, owed) = net.balance();
        assert_eq!(owed, 0, "round {round}");
        assert!(held <= balance, "round {round}");
        let refunds = server.refunds();
        match balance {
            // the hold came first and the refund found too little, or found it in time
            20_000_000 => assert_eq!((held, refunds.len()), (15_000_000, 0), "round {round}"),
            5_000_000 => assert_eq!(refunds.len(), 1, "round {round}"),
            other => panic!("round {round}: {other}"),
        }
        adds_up(&server.db).expect("adds up");
    }
}

/// A paid top-up of twenty, and the signed wish to have ten of it back.
pub(crate) fn refundable() -> (Net, Server, String, Signed) {
    let (mut net, server) = world(0);
    let t = net.top_up(20);
    let r = signed(
        &net,
        'o',
        "/v1/credits/refund",
        &RefundRequest {
            account: net.account.clone(),
            topup: t.id.clone(),
            amount_micros: 10_000_000,
        },
    );
    (net, server, t.id, r)
}

/// The refund came to its end: ten out, once, and gone from the balance.
fn refunded_once(net: &mut Net, server: &Server, place: &str) {
    for _ in 0..3 {
        net.now += 600;
        server.tick(net.now);
    }
    assert_eq!(server.refunds(), [(955, true)], "{place}");
    assert_eq!(net.balance(), (10_000_000, 0, 0), "{place}");
    adds_up(&server.db).unwrap_or_else(|e| panic!("{place}: {e}"));
}

#[test]
fn one_refund_asked_for_by_many_at_once_goes_out_once() {
    for round in 0..4 {
        let (mut net, server, _, refund) = refundable();
        // the same wish signed again is another request
        net.now += 1;
        let again = signed(
            &net,
            'o',
            refund.path,
            &serde_json::from_slice::<RefundRequest>(&refund.body).expect("a wish"),
        );
        let (s, now) = (server.clone(), net.now);
        at_once(12, move |i| match i % 3 {
            0 => refund.act()(&s),
            1 => again.act()(&s),
            _ => tick_at(now)(&s),
        });
        refunded_once(&mut net, &server, &format!("round {round}"));
    }
}

#[test]
fn a_refund_met_anywhere_by_itself_or_by_the_tick_goes_out_once() {
    for by_the_tick in [false, true] {
        let made = || {
            let (net, server, _, refund) = refundable();
            let other = if by_the_tick {
                tick_at(net.now + 1)
            } else {
                refund.act()
            };
            (net, server, refund.act(), other)
        };
        every_meeting(made, refunded_once);
    }
}

#[test]
fn a_refund_met_anywhere_by_a_chargeback_never_gives_more_than_was_paid() {
    let made = || {
        let (net, server, topup, refund) = refundable();
        let (event, now) = (server.dispute(&topup, net.now), net.now);
        let chargeback: Act = Arc::new(move |s| {
            s.deliver(&event, now);
            s.credits_tick(now);
        });
        (net, server, refund.act(), chargeback)
    };
    every_meeting(made, |net, server, place| {
        for _ in 0..3 {
            net.now += 600;
            server.tick(net.now);
        }
        // the bank took all of it: no credit is left, and a refund that was out by then is owed
        let out = server.refunds().len() as u64 * 10_000_000;
        assert_eq!(net.balance(), (0, 0, out), "{place}");
        adds_up(&server.db).unwrap_or_else(|e| panic!("{place}: {e}"));
    });
}

#[test]
fn ticks_at_once_charge_the_kept_card_once() {
    let (mut net, server) = world(0);
    net.raise_all(50);
    keep_method(&mut net);
    let h = net.hold('o', "job", 1000).expect("a hold");
    net.run(&h.hold, 1000);
    set_auto(&mut net, 'o', true, 50).expect("on");
    net.now += 600;
    let (s, now) = (server.clone(), net.now);
    // the tick has a lease of its own; without it (a database before the leases) this must hold too
    at_once(10, move |_| s.credits_tick(now));
    server.tick(net.now);
    assert_eq!(server.charges(), 1);
    assert_eq!(net.balance(), (14_000_000, 0, 0));
    adds_up(&server.db).expect("adds up");
}

#[test]
fn an_automatic_charge_met_anywhere_by_its_owner_switching_it_off_is_made_or_not_made() {
    let made = || {
        let (mut net, server) = world(0);
        net.raise_all(50);
        keep_method(&mut net);
        let h = net.hold('o', "job", 1000).expect("a hold");
        net.run(&h.hold, 1000);
        set_auto(&mut net, 'o', true, 50).expect("on");
        let off = AutoRequest {
            account: net.account.clone(),
            on: false,
            below_micros: 0,
            amount_micros: 0,
            month_max_micros: 0,
        };
        let off = signed(&net, 'o', "/v1/credits/auto", &off).act();
        let tick = tick_at(net.now + 600);
        (net, server, tick, off)
    };
    let seen = Mutex::new(std::collections::BTreeSet::new());
    every_meeting(made, |net, server, place| {
        let charged = server.charges();
        for _ in 0..3 {
            net.now += 600;
            server.tick(net.now);
        }
        assert_eq!(
            server.charges(),
            charged,
            "{place}: nothing is charged after it was off"
        );
        let s = net.status();
        assert_eq!(
            s.balance_micros,
            4_000_000 + 10_000_000 * charged as u64,
            "{place}"
        );
        assert!(!s.auto.is_some_and(|a| a.on), "{place}");
        seen.lock().unwrap().insert(charged);
    });
    assert_eq!(
        seen.into_inner().unwrap().into_iter().collect::<Vec<_>>(),
        [0, 1],
        "each of them comes first somewhere"
    );
}

/// The lease keeps two runs of a refund apart; the steps hold without it.
#[test]
fn a_refund_met_anywhere_by_a_run_without_its_lease_goes_out_once() {
    let made = || {
        let (net, server, _, refund) = refundable();
        let again = refund.act();
        let other: Act = Arc::new(move |s| {
            s.db.exec("update credit_refunds set busy_until = null");
            again(s);
        });
        (net, server, refund.act(), other)
    };
    every_meeting(made, refunded_once);
}

/// The tick finds too little credit for a refund, because a job holds some of it, while the owner
/// asks again and the job ends.
#[test]
fn a_refund_refused_by_one_run_and_made_by_another_is_not_lost() {
    let made = || {
        let (mut net, server) = world(0);
        net.raise_all(50);
        let t = net.top_up(20);
        let wish = RefundRequest {
            account: net.account.clone(),
            topup: t.id,
            amount_micros: 20_000_000,
        };
        let refund = signed(&net, 'o', "/v1/credits/refund", &wish);
        // the first try got no further than its row
        server.db.fail_once("insert into credit_journal");
        refund.act()(&server);
        assert_eq!(
            server.db.count("from credit_refunds where state = 'asked'"),
            1
        );
        let h = net.hold('o', "job", 600).expect("a hold");
        let hold = ReleaseRequest { hold: h.hold };
        let release = signed(&net, 'n', "/v1/credits/release", &hold).act();
        let other: Act = Arc::new(move |s| {
            release(s);
            s.db.exec("update credit_refunds set busy_until = null");
            refund.act()(s);
        });
        let tick = tick_at(net.now + 700);
        (net, server, tick, other)
    };
    every_meeting(made, |net, server, place| {
        for _ in 0..3 {
            net.now += 700;
            server.tick(net.now);
        }
        let out: i64 = server.refunds().iter().map(|r| r.0).sum();
        let (balance, held, owed) = net.balance();
        assert_eq!((held, owed), (0, 0), "{place}");
        // all of it went out, or all of it is there
        assert!(
            (out, balance) == (1935, 0) || (out, balance) == (0, 20_000_000),
            "{place}: {out} cents out, {balance} left"
        );
    });
}

/// The provider's event about the owner's refund comes at any moment of it: it is never taken for
/// money the provider took back.
#[test]
fn the_event_of_an_own_refund_met_anywhere_takes_nothing() {
    let made = || {
        let (net, server, _, refund) = refundable();
        let now = net.now;
        let event: Act = Arc::new(move |s| s.deliver_queue(now));
        (net, server, refund.act(), event)
    };
    every_meeting(made, |net, server, place| {
        let taken = "from credit_journal where kind = 'reversal'";
        assert_eq!(server.db.count(taken), 0, "{place}");
        refunded_once(net, server, place);
        assert_eq!(server.db.count(taken), 0, "{place}");
    });
}

/// One node could not prepare the job and gives the hold back while another one starts it.
#[test]
fn a_release_met_anywhere_by_a_start_leaves_no_job_without_a_hold() {
    let made = |release_first: bool| {
        move || {
            let (mut net, server) = world(5);
            let h = net.hold('o', "job", 100).expect("a hold");
            let release = ReleaseRequest {
                hold: h.hold.clone(),
            };
            let release = signed(&net, 'x', "/v1/credits/release", &release).act();
            let start = signed(
                &net,
                'n',
                "/v1/credits/start",
                &StartRequest { hold: h.hold },
            )
            .act();
            let (one, other) = if release_first {
                (release, start)
            } else {
                (start, release)
            };
            (net, server, one, other)
        }
    };
    let ends = Mutex::new(std::collections::BTreeSet::new());
    for release_first in [true, false] {
        every_meeting(made(release_first), |net, server, place| {
            let hold = server.db.column("select hold from credit_holds");
            let hold = hold.into_iter().flatten().collect::<String>();
            // whether the node was told to run the job is what its next `start` says
            let runs = net.start('n', &hold).is_ok();
            assert_eq!(net.settle('n', &hold, 100).is_ok(), runs, "{place}");
            let left = if runs { 4_900_000 } else { 5_000_000 };
            assert_eq!(net.balance(), (left, 0, 0), "{place}");
            ends.lock().unwrap().insert(runs);
        });
    }
    assert_eq!(
        ends.into_inner().unwrap().len(),
        2,
        "each of them comes first somewhere"
    );
}

/// The storage service counts more bytes while the day is being charged.
#[test]
fn a_storage_day_met_anywhere_by_a_higher_count_is_charged_whole() {
    let made = || {
        let (mut net, server) = world(5);
        net.report('s', 1 << 30).expect("taken");
        // sent in the day's last second, on its way when the day is charged
        net.now = (net.now / 86_400 + 1) * 86_400 - 1;
        let more = StorageReport {
            account: net.account.clone(),
            project: "azul".into(),
            namespace: "other".into(),
            bytes: 3 << 30,
        };
        let more = signed(&net, 's', "/v1/credits/storage", &more).act();
        net.now += 2;
        let tick = tick_at(net.now);
        (net, server, tick, more)
    };
    every_meeting(made, |net, server, place| {
        for _ in 0..3 {
            net.now += 300;
            server.credits_tick(net.now);
        }
        assert_eq!(net.balance(), (5_000_000 - 400_000, 0, 0), "{place}");
        assert_eq!(
            server.db.count("from credit_storage where booked = 0"),
            0,
            "{place}"
        );
    });
}

/// The account's first top-up fixes its currency while a job asks for a hold.
#[test]
fn a_hold_met_anywhere_by_the_first_payment_is_in_the_accounts_currency() {
    let made = || {
        let (mut net, server) = world(0);
        let order = TopupOrder {
            currency: Some("USD".into()),
            ..net.order(20)
        };
        let t: TopupAnswer = net
            .post('o', "/v1/credits/topup", &order)
            .expect("a top-up");
        let (_, _, cents, currency, _) = server.session(&t);
        let events = server.paid_events(&t, cents, &currency, net.now);
        let hold = signed(&net, 'o', "/v1/credits/hold", &net.hold_request("job", 100)).act();
        let now = net.now;
        let paid: Act = Arc::new(move |s| {
            for e in &events {
                s.deliver(e, now);
            }
            s.credits_tick(now);
        });
        (net, server, hold, paid)
    };
    every_meeting(made, |net, server, place| {
        assert_eq!(net.status().currency, "USD", "{place}");
        assert_eq!(
            server.db.count("from credit_holds where currency != 'USD'"),
            0,
            "{place}"
        );
    });
}
