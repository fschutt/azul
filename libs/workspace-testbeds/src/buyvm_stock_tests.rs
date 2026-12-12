//! The stock watcher of the app against the shop simulator: the real page of New York as it was
//! read on 2026-12-09, a restock and a sell-out, the politeness rules over a whole day, and every
//! way the shop can refuse. The watcher only reads. Nothing here puts a plan into a cart.

use azworkspace_core::{
    limits::Limits,
    vm::{
        guided::{order_url, BUYVM_HOST, BUYVM_SHOP},
        stock::{parse_cart_page, PageKind, StockStatus, WatchEvent, Watcher, Wants, MAX_BACKOFF_SECS, MIN_INTERVAL_SECS},
    },
};
use azul_storage::transport::Method;

use crate::{
    buyvm_sim::{BuyVmSim, Mood, HOST, REAL_NEW_YORK},
    net::VirtualNet,
};

const START: i64 = 1_796_000_000;

fn shop() -> (VirtualNet, BuyVmSim) {
    let net = VirtualNet::new();
    let sim = BuyVmSim::new();
    net.add(HOST, std::sync::Arc::new(sim.clone()));
    (net, sim)
}

fn watcher(regions: &[&str]) -> Watcher {
    Watcher::new(regions, Wants::default(), MIN_INTERVAL_SECS, Limits::default())
}

fn notices(events: &[WatchEvent]) -> Vec<String> {
    events.iter().filter_map(|e| if let WatchEvent::InStock(n) = e { Some(format!("{}@{}", n.name, n.price)) } else { None }).collect()
}

#[test]
fn the_host_of_the_simulator_is_the_host_the_app_opens() {
    assert_eq!(HOST, BUYVM_HOST);
    assert!(BUYVM_SHOP.ends_with(HOST));
}

#[test]
fn the_real_page_of_new_york_is_read_whole_and_no_plan_is_in_stock() {
    let page = parse_cart_page(REAL_NEW_YORK, &Limits::default());
    assert_eq!(page.kind, PageKind::Plans);
    assert_eq!(page.items.len(), 11);
    let in_stock: Vec<(u32, &str)> = page.items.iter().filter(|i| i.status == StockStatus::InStock).map(|i| (i.pid, i.name.as_str())).collect();
    assert!(in_stock.is_empty(), "{in_stock:?}");
    // the 2 GB plan said "-1 Available": a count below zero is sold out, not stock
    let two = page.items.iter().find(|i| i.pid == 1414).unwrap();
    assert_eq!((two.name.as_str(), two.available, two.status), ("NY RYZEN KVM 2GB", Some(-1), StockStatus::OutOfStock));
    let small = page.items.iter().find(|i| i.pid == 1440).unwrap();
    assert_eq!((small.memory_mb, small.available, small.status), (Some(512), Some(0), StockStatus::OutOfStock));
    assert_eq!(small.price.unwrap().to_string(), "3.00");
}

#[test]
fn the_watcher_tells_of_nothing_on_the_real_page_where_every_plan_is_at_zero_or_below() {
    let (net, sim) = shop();
    sim.serve_real_page();
    let mut watcher = watcher(&["new-york"]);
    let events = watcher.tick(START, &net);
    assert!(matches!(&events[0], WatchEvent::Looked { region, plans: 11, .. } if region == "new-york"), "{events:?}");
    assert!(notices(&events).is_empty(), "{events:?}");
    // the same page five minutes later: still nothing to say
    let again = watcher.tick(START + 300, &net);
    assert!(notices(&again).is_empty());
    assert_eq!(sim.cart_adds(), 0);
}

#[test]
fn the_notice_of_a_restock_has_the_order_link_of_the_plan_and_the_words_for_the_window() {
    let (net, sim) = shop();
    sim.set_available(1413, 3);
    let mut watcher = watcher(&["new-york"]);
    let events = watcher.tick(START, &net);
    let WatchEvent::InStock(notice) = &events[1] else { panic!("{events:?}") };
    assert_eq!(notice.order_url, order_url(1413));
    assert!(notice.order_url.starts_with(&format!("{BUYVM_SHOP}/cart.php?a=add&pid=")));
    assert_eq!(notice.words().key, "azworkspace-vm-watch-in-stock");
    assert_eq!((notice.words().get("city"), notice.words().get("name")), (Some("New York"), Some("NY RYZEN KVM 1GB")));
    assert_eq!(sim.cart_adds(), 0, "the watcher never puts a plan into a cart");
}

#[test]
fn a_restock_is_told_a_sell_out_is_told_and_the_next_restock_is_told_again() {
    let (net, sim) = shop();
    let mut watcher = watcher(&["new-york"]);
    let mut now = START;
    let mut step = |sim: &BuyVmSim, available: i64| {
        sim.set_available(1413, available);
        let events = watcher.tick(now, &net);
        now += MIN_INTERVAL_SECS as i64;
        events
    };
    assert!(notices(&step(&sim, 0)).is_empty());
    assert_eq!(notices(&step(&sim, 3)), vec!["NY RYZEN KVM 1GB@5.00"]);
    assert!(notices(&step(&sim, 2)).is_empty(), "still in stock: no second notification");
    let events = step(&sim, 0);
    assert!(events.iter().any(|e| matches!(e, WatchEvent::WentOut { name } if name == "NY RYZEN KVM 1GB")), "{events:?}");
    assert_eq!(notices(&step(&sim, 1)), vec!["NY RYZEN KVM 1GB@5.00"], "a new restock is told again");
}

#[test]
fn a_plan_that_is_too_small_or_too_dear_is_not_told() {
    let (net, sim) = shop();
    sim.set_available(1440, 9); // 512 MB: too small for the mail server
    sim.set_available(1416, 4); // 8 GB at 38 dollars: more than the user wants to pay
    let mut watcher = watcher(&["new-york"]);
    let events = watcher.tick(START, &net);
    assert!(notices(&events).is_empty(), "{events:?}");
    // but the window can still show what the page said
    let seen = watcher.status().plans;
    assert!(seen.iter().any(|(_, item)| item.pid == 1416 && item.status == StockStatus::InStock));
    // a higher wish tells of the dear one
    let mut generous = Watcher::new(&["new-york"], Wants { min_memory_mb: 1024, max_price: azworkspace_core::registrar::Money::from_units(40) }, 300, Limits::default());
    assert_eq!(notices(&generous.tick(START, &net)), vec!["NY RYZEN KVM 8GB@38.00"]);
}

#[test]
fn one_request_in_five_minutes_over_a_whole_day_however_often_the_window_ticks() {
    let (net, sim) = shop();
    let mut watcher = Watcher::new(&["las-vegas", "new-york", "miami", "switzerland"], Wants::default(), 10, Limits::default());
    assert_eq!(watcher.interval(), MIN_INTERVAL_SECS, "an interval under five minutes is raised");
    // the window ticks every 15 seconds for 24 hours
    for step in 0..(24 * 60 * 4) {
        let _ = watcher.tick(START + step * 15, &net);
    }
    let requests = sim.requests();
    assert_eq!(requests.len(), 24 * 12, "one at the start and one every 300 seconds");
    for pair in [(37, 72), (38, 72), (48, 72), (39, 72)] {
        assert_eq!(sim.group_requests(pair.0), pair.1, "the four places are asked in turn");
    }
    // the identity is stated on every request, and nothing but GET of the group page is asked
    for request in &requests {
        assert_eq!((request.method, request.path.as_str()), (Method::Get, "/cart.php"));
        assert!(request.user_agent.starts_with("AzWorkspace/") && request.user_agent.contains("one request per five minutes"), "{}", request.user_agent);
    }
    assert_eq!(sim.cart_adds(), 0);
}

#[test]
fn a_place_the_user_cannot_name_is_never_asked() {
    let (net, sim) = shop();
    let mut watcher = watcher(&["evil.example", "https://127.0.0.1/", "atlantis"]);
    assert!(watcher.tick(START, &net).is_empty());
    assert!(sim.requests().is_empty());
    assert!(net.seen().is_empty());
}

#[test]
fn a_challenge_page_a_refusal_and_a_server_error_each_wait_and_say_nothing_about_stock() {
    let cases = [
        (Mood::Challenge403, "azworkspace-vm-watch-blocked"),
        (Mood::Challenge200, "azworkspace-vm-watch-challenge"),
        (Mood::TooMany(None), "azworkspace-vm-watch-blocked"),
        (Mood::Unavailable(None), "azworkspace-vm-watch-blocked"),
        (Mood::Status(500), "azworkspace-vm-watch-status"),
        (Mood::Status(404), "azworkspace-vm-watch-status"),
    ];
    for (mood, key) in cases {
        let (net, sim) = shop();
        sim.set_available(1413, 5);
        sim.set_mood(mood.clone());
        let mut watcher = watcher(&["new-york"]);
        let events = watcher.tick(START, &net);
        assert!(notices(&events).is_empty(), "{mood:?}: {events:?}");
        let Some(WatchEvent::Waiting { why, until }) = events.last() else { panic!("{mood:?}: {events:?}") };
        assert_eq!(why.key, key, "{mood:?}");
        assert_eq!(*until, START + 600, "{mood:?}: the first failure waits twice the interval");
        // nothing is asked before then
        assert!(watcher.tick(START + 599, &net).is_empty());
        assert_eq!(sim.requests().len(), 1, "{mood:?}");
    }
}

#[test]
fn a_refusal_doubles_the_wait_up_to_an_hour_and_one_good_answer_starts_over() {
    let (net, sim) = shop();
    sim.set_mood(Mood::TooMany(None));
    let mut watcher = watcher(&["new-york"]);
    let mut now = START;
    let mut waits = Vec::new();
    for _ in 0..6 {
        let events = watcher.tick(now, &net);
        let Some(WatchEvent::Waiting { until, .. }) = events.last().cloned() else { panic!("{events:?}") };
        waits.push(until - now);
        now = until;
    }
    assert_eq!(waits, vec![600, 1200, 2400, 3600, 3600, 3600]);
    assert_eq!(*waits.last().unwrap(), MAX_BACKOFF_SECS as i64);
    assert_eq!(sim.requests().len(), 6, "six failures cost six requests in about four hours, not more");
    sim.set_mood(Mood::Normal);
    sim.set_available(1414, 1);
    let events = watcher.tick(now, &net);
    assert_eq!(notices(&events), vec!["NY RYZEN KVM 2GB@10.00"]);
    assert_eq!(watcher.status().failures, 0);
    assert_eq!(watcher.status().next_look, now + 300);
}

#[test]
fn a_retry_after_of_the_shop_is_kept_when_it_is_longer_and_cut_at_an_hour() {
    let (net, sim) = shop();
    sim.set_mood(Mood::Unavailable(Some(1800)));
    let mut first = watcher(&["new-york"]);
    assert!(matches!(first.tick(START, &net).last(), Some(WatchEvent::Waiting { until, .. }) if *until == START + 1800));
    sim.set_mood(Mood::TooMany(Some(999_999)));
    let mut second = watcher(&["new-york"]);
    assert!(matches!(second.tick(START, &net).last(), Some(WatchEvent::Waiting { until, .. }) if *until == START + MAX_BACKOFF_SECS as i64));
}

#[test]
fn a_page_without_plans_is_a_changed_layout_and_says_nothing_about_stock() {
    let (net, sim) = shop();
    sim.set_mood(Mood::NoCards);
    let mut watcher = watcher(&["new-york"]);
    let events = watcher.tick(START, &net);
    assert!(matches!(&events[0], WatchEvent::LayoutChanged(w) if w.key == "azworkspace-vm-watch-layout"), "{events:?}");
    assert!(matches!(events.last(), Some(WatchEvent::Waiting { .. })));
    assert!(notices(&events).is_empty());
    assert!(watcher.status().plans.is_empty());
}

#[test]
fn a_shop_that_cannot_be_reached_waits_and_the_notification_comes_when_it_is_back() {
    let (net, sim) = shop();
    sim.set_available(1415, 2); // 4 GB at 20 dollars: dearer than the default wish
    sim.set_available(1414, 2);
    net.break_host(HOST, "timed out");
    let mut watcher = watcher(&["new-york"]);
    let events = watcher.tick(START, &net);
    assert!(matches!(events.last(), Some(WatchEvent::Waiting { why, .. }) if why.key == "azworkspace-vm-watch-unreachable"), "{events:?}");
    assert!(sim.requests().is_empty(), "the call never arrived");
    net.mend_host(HOST);
    assert!(watcher.tick(START + 100, &net).is_empty(), "the wait is kept");
    let events = watcher.tick(START + 600, &net);
    assert_eq!(notices(&events), vec!["NY RYZEN KVM 2GB@10.00"]);
}

#[test]
fn the_watcher_never_orders_and_sends_no_cookie_no_login_and_no_body() {
    let (net, sim) = shop();
    sim.set_available(1414, 7);
    let mut watcher = watcher(&["las-vegas", "new-york"]);
    for step in 0..10 {
        let _ = watcher.tick(START + step * 300, &net);
    }
    assert_eq!(sim.cart_adds(), 0);
    assert!(sim.requests().iter().all(|r| r.method == Method::Get && !r.query.contains("a=")));
    // the virtual network lists every call: all of them to the one host
    assert!(net.seen().iter().all(|s| s.host == HOST));
}
