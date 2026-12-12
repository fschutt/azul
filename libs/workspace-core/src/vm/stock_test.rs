//! The reader of the shop's page and the watcher: small pages in the layout of the shop, the
//! politeness rules (one request in five minutes, the User-Agent, the backoff), and the one
//! notification per restock. The whole real page of 2026-12-09 is read in the testbeds
//! (`buyvm_stock_tests.rs`), with the simulator of the shop.

use std::sync::Mutex;

use azul_storage::transport::{HttpCall, HttpReply, Transport};

use super::*;
use crate::limits::Limits;

/// One card as the shop writes it: the number comes after the button.
fn card(pid: u32, name: &str, price: &str, qty: &str) -> String {
    format!(
        r#"<div class="col-lg-4 col-sm-6"><div class="package " id="product{pid}">
<h3 class="package-name">{name}</h3>
<div class="package-price"><div class="package-starting-from ">Starting from</div>
<div class="price"><span class="price-prefix">$</span>{price} USD<span class="price-cycle">/mo</span></div></div>
<div class="package-content"><p><ul class="package-features"><li><b>1GB</b> DDR4 RAM</li><li><b>DDOS Protection</b> Available</li><li><b>BGP Sessions</b> Available</li></ul><br /></p></div>
<div class="package-footer"><a href="cart.php?a=add&pid={pid}" class="btn btn-lg btn-primary" id="product-order-button">
Order Now
</a>
<div class="package-qty">
{qty}
</div></div></div></div>"#
    )
}

fn page(cards: &[String]) -> String {
    format!("<!DOCTYPE html><html><head><title>Shopping Cart - FranTech</title></head><body><div class=\"products\" id=\"products\">{}</div></body></html>", cards.concat())
}

fn read(cards: &[String]) -> Vec<StockItem> {
    let read = parse_cart_page(&page(cards), &Limits::default());
    assert_eq!(read.kind, PageKind::Plans);
    read.items
}

#[test]
fn a_card_in_the_layout_of_the_shop_is_read_whole() {
    let items = read(&[card(1413, "NY RYZEN KVM 1GB", "5.00", "0 Available")]);
    assert_eq!(items.len(), 1);
    let item = &items[0];
    assert_eq!((item.pid, item.name.as_str()), (1413, "NY RYZEN KVM 1GB"));
    assert_eq!(item.price.unwrap().to_string(), "5.00");
    assert_eq!((item.available, item.status, item.memory_mb), (Some(0), StockStatus::OutOfStock, Some(1024)));
}

#[test]
fn the_number_in_front_of_available_is_the_stock_and_zero_and_below_is_none() {
    let items = read(&[
        card(1, "A KVM 1GB", "5.00", "3 Available"),
        card(2, "B KVM 2GB", "10.00", "0 Available"),
        card(3, "C KVM 4GB", "20.00", "-1 Available"),
        card(4, "D KVM 8GB", "38.00", "120 Available"),
    ]);
    let seen: Vec<(u32, Option<i64>, StockStatus)> = items.iter().map(|i| (i.pid, i.available, i.status)).collect();
    assert_eq!(
        seen,
        vec![(1, Some(3), StockStatus::InStock), (2, Some(0), StockStatus::OutOfStock), (3, Some(-1), StockStatus::OutOfStock), (4, Some(120), StockStatus::InStock)]
    );
}

#[test]
fn the_number_of_one_card_is_never_taken_for_the_number_of_the_next() {
    // the number sits after the button: the card before it must not lend its number to the card after it
    let items = read(&[card(1, "A KVM 1GB", "5.00", "7 Available"), card(2, "B KVM 2GB", "10.00", "0 Available"), card(3, "C KVM 4GB", "20.00", "2 Available")]);
    let seen: Vec<(u32, Option<i64>)> = items.iter().map(|i| (i.pid, i.available)).collect();
    assert_eq!(seen, vec![(1, Some(7)), (2, Some(0)), (3, Some(2))]);
    assert_eq!(items[1].name, "B KVM 2GB");
    assert_eq!(items[2].price.unwrap().to_string(), "20.00");
}

#[test]
fn a_page_that_puts_the_number_before_the_button_is_read_too() {
    let html = r#"<div class="products"><div class="package"><h3>NY RYZEN KVM 2GB</h3><div class="price"><span>$</span>10.00 USD<span>/mo</span></div>
<ul><li>2GB RAM</li></ul><div class="qty">4 Available</div><a href="/cart.php?a=add&amp;pid=1414" class="btn">Order Now</a></div></div>"#;
    let read = parse_cart_page(html, &Limits::default());
    assert_eq!(read.kind, PageKind::Plans);
    assert_eq!((read.items[0].pid, read.items[0].available, read.items[0].status), (1414, Some(4), StockStatus::InStock));
    assert_eq!(read.items[0].name, "NY RYZEN KVM 2GB");
}

#[test]
fn a_card_with_the_words_out_of_stock_and_no_number_is_out_and_a_card_with_neither_is_unknown() {
    let html = r#"<div class="package"><h3>X KVM 1GB</h3><div class="price"><span>$</span>5.00 USD</div><a href="cart.php?a=add&pid=9" class="btn disabled">Out of Stock</a></div>
<div class="package"><h3>Y KVM 2GB</h3><div class="price"><span>$</span>10.00 USD</div><a href="cart.php?a=add&pid=10" class="btn">Order Now</a></div>"#;
    let read = parse_cart_page(html, &Limits::default());
    let seen: Vec<(u32, StockStatus)> = read.items.iter().map(|i| (i.pid, i.status)).collect();
    assert_eq!(seen, vec![(9, StockStatus::OutOfStock), (10, StockStatus::Unknown)]);
}

#[test]
fn the_memory_is_read_from_the_name() {
    let items = read(&[
        card(1, "NY RYZEN KVM 512MB", "3.00", "0 Available"),
        card(2, "NY RYZEN KVM 12GB", "56.00", "0 Available"),
        card(3, "Slice 2048", "7.00", "0 Available"),
        card(4, "LV RYZEN KVM 1GB", "5.00", "0 Available"),
    ]);
    let memory: Vec<Option<u32>> = items.iter().map(|i| i.memory_mb).collect();
    assert_eq!(memory, vec![Some(512), Some(12 * 1024), None, Some(1024)]);
}

#[test]
fn entities_comments_scripts_and_styles_are_not_text() {
    let html = format!(
        "<html><head><style>.x > .y {{ content: \"9 Available\" }}</style><script>if (a < b) {{ document.write('<p>1 Available</p>') }}</script></head><body>\
         <!-- <p>5 Available</p> -->{}</body></html>",
        card(5, "Fish &amp; Chips KVM 1GB", "5.00", "2 Available")
    );
    let read = parse_cart_page(&html, &Limits::default());
    assert_eq!(read.kind, PageKind::Plans);
    assert_eq!(read.items.len(), 1);
    assert_eq!((read.items[0].available, read.items[0].name.as_str()), (Some(2), "Fish & Chips KVM 1GB"));
}

#[test]
fn a_challenge_page_is_not_the_shop_and_a_page_with_no_plan_is_a_changed_layout() {
    let challenge = "<html><head><title>Just a moment...</title></head><body><div id=\"cf-chl-widget\">Checking your browser</div></body></html>";
    assert_eq!(parse_cart_page(challenge, &Limits::default()).kind, PageKind::Challenge);
    let empty = "<html><body><h1>Shopping Cart</h1><p>Nothing to see</p></body></html>";
    let read = parse_cart_page(empty, &Limits::default());
    assert_eq!((read.kind, read.items.len()), (PageKind::NoPlans, 0));
    assert_eq!(parse_cart_page("", &Limits::default()).kind, PageKind::NoPlans);
    assert_eq!(parse_cart_page("<<<<>>>> <a href=\"cart.php?a=add&pid=", &Limits::default()).kind, PageKind::NoPlans);
}

#[test]
fn a_huge_page_is_cut_and_a_plan_list_is_capped_and_nothing_panics_on_odd_bytes() {
    let cards: Vec<String> = (1..=200).map(|pid| card(pid, &format!("P{pid} KVM 1GB"), "5.00", "0 Available")).collect();
    let read = parse_cart_page(&page(&cards), &Limits { web_answer_bytes: 10 * 1024 * 1024, ..Limits::default() });
    assert_eq!(read.items.len(), MAX_PLANS);
    // a page over the cap is cut on a character, not in the middle of one
    let wide = format!("{}{}", "é".repeat(600_000), page(&[card(1, "A KVM 1GB", "5.00", "1 Available")]));
    let read = parse_cart_page(&wide, &Limits::default());
    assert!(read.items.is_empty());
    for odd in ["\u{0}\u{1}\u{ffff}", "<a href=\"a=addpid=1\">", "a=add&pid=99999999999999999999", "<a a=add pid=7>", "$$$$ Available -- --"] {
        let _ = parse_cart_page(odd, &Limits::default());
    }
}

#[test]
fn what_the_user_wants_is_a_plan_big_enough_and_cheap_enough_that_the_page_showed() {
    let wants = Wants::default();
    let item = |memory: Option<u32>, price: Option<&str>| StockItem { pid: 1, name: "x".to_string(), price: price.map(|p| Money::parse(p).unwrap()), available: Some(1), status: StockStatus::InStock, memory_mb: memory };
    assert!(wants.fits(&item(Some(1024), Some("5.00"))));
    assert!(wants.fits(&item(Some(2048), Some("12.00"))));
    assert!(!wants.fits(&item(Some(512), Some("3.00"))), "512 MB is too small for the mail server");
    assert!(!wants.fits(&item(Some(2048), Some("12.01"))));
    assert!(!wants.fits(&item(None, Some("5.00"))), "a plan whose size the page did not show is not judged");
    assert!(!wants.fits(&item(Some(1024), None)));
}

struct Shop {
    calls: Mutex<Vec<HttpCall>>,
    answers: Mutex<Vec<Result<HttpReply, String>>>,
}

impl Shop {
    fn new(answers: Vec<Result<HttpReply, String>>) -> Shop {
        Shop { calls: Mutex::new(Vec::new()), answers: Mutex::new(answers) }
    }

    fn calls(&self) -> Vec<HttpCall> {
        self.calls.lock().unwrap().clone()
    }
}

impl Transport for Shop {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        self.calls.lock().unwrap().push(call.clone());
        let mut answers = self.answers.lock().unwrap();
        if answers.len() > 1 {
            answers.remove(0)
        } else {
            answers.first().cloned().unwrap_or_else(|| Err("no answer".to_string()))
        }
    }
}

fn html(status: u16, body: &str) -> Result<HttpReply, String> {
    Ok(HttpReply { status, headers: Vec::new(), body: body.as_bytes().to_vec() })
}

fn html_with(status: u16, headers: &[(&str, &str)], body: &str) -> Result<HttpReply, String> {
    Ok(HttpReply { status, headers: headers.iter().map(|(k, v)| ((*k).to_string(), (*v).to_string())).collect(), body: body.as_bytes().to_vec() })
}

fn watcher(regions: &[&str]) -> Watcher {
    Watcher::new(regions, Wants::default(), 300, Limits::default())
}

fn shop_page(qty: &str) -> String {
    page(&[card(1411, "LV RYZEN KVM 1GB", "5.00", qty), card(1439, "LV RYZEN KVM 512MB", "3.00", "5 Available")])
}

#[test]
fn one_request_in_five_minutes_in_all_however_often_the_window_ticks() {
    let shop = Shop::new(vec![html(200, &shop_page("0 Available"))]);
    let mut watcher = watcher(&["las-vegas", "new-york", "miami"]);
    let start = 1_796_000_000;
    // the window ticks every 30 seconds for an hour
    for step in 0..=120 {
        let _ = watcher.tick(start + step * 30, &shop);
    }
    let calls = shop.calls();
    assert_eq!(calls.len(), 13, "one at the start and one every 300 seconds of the hour");
    // the three places are asked in turn
    let urls: Vec<&str> = calls.iter().take(4).map(|c| c.url.as_str()).collect();
    assert_eq!(
        urls,
        vec![
            "https://my.frantech.ca/cart.php?gid=37",
            "https://my.frantech.ca/cart.php?gid=38",
            "https://my.frantech.ca/cart.php?gid=48",
            "https://my.frantech.ca/cart.php?gid=37"
        ]
    );
}

#[test]
fn a_tick_before_the_time_sends_nothing_and_an_interval_under_five_minutes_is_raised() {
    let (interval, words) = clamped_interval(60);
    assert_eq!(interval, MIN_INTERVAL_SECS);
    assert_eq!(words.unwrap().key, "azworkspace-vm-watch-interval");
    assert_eq!(clamped_interval(600), (600, None));
    assert_eq!(clamped_interval(1_000_000).0, MAX_BACKOFF_SECS);
    let shop = Shop::new(vec![html(200, &shop_page("0 Available"))]);
    let mut watcher = Watcher::new(&["las-vegas"], Wants::default(), 1, Limits::default());
    assert_eq!(watcher.interval(), 300);
    assert_eq!(watcher.tick(1000, &shop).len(), 1);
    assert!(watcher.tick(1001, &shop).is_empty());
    assert!(watcher.tick(1299, &shop).is_empty());
    assert_eq!(shop.calls().len(), 1);
    assert!(!watcher.tick(1300, &shop).is_empty());
    assert_eq!(shop.calls().len(), 2);
}

#[test]
fn the_app_says_what_it_is_and_asks_only_the_shop_over_https() {
    let shop = Shop::new(vec![html(200, &shop_page("0 Available"))]);
    let mut watcher = watcher(&["las-vegas", "new-york", "miami", "switzerland"]);
    for step in 0..4 {
        let _ = watcher.tick(1_796_000_000 + step * 300, &shop);
    }
    for call in shop.calls() {
        assert!(call.url.starts_with("https://my.frantech.ca/cart.php?gid="), "{}", call.url);
        let agent = call.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("user-agent")).map(|(_, v)| v.clone()).unwrap();
        assert!(agent.starts_with("AzWorkspace/") && agent.contains("one request per five minutes"), "{agent}");
        assert!(call.headers.iter().all(|(k, _)| !k.eq_ignore_ascii_case("cookie") && !k.eq_ignore_ascii_case("authorization")));
        assert!(call.body.is_empty());
    }
    // unknown places are left out: the user cannot make the watcher ask another address
    let mut odd = Watcher::new(&["evil.example", "http://127.0.0.1/", "new-york"], Wants::default(), 300, Limits::default());
    let shop = Shop::new(vec![html(200, &shop_page("0 Available"))]);
    let _ = odd.tick(5, &shop);
    assert_eq!(shop.calls()[0].url, "https://my.frantech.ca/cart.php?gid=38");
    let mut none = Watcher::new(&["evil.example"], Wants::default(), 300, Limits::default());
    assert!(none.tick(5, &shop).is_empty());
    assert_eq!(shop.calls().len(), 1);
}

#[test]
fn a_refusal_doubles_the_wait_up_to_an_hour_and_one_good_answer_starts_over() {
    let shop = Shop::new(vec![html(503, "busy")]);
    let mut watcher = watcher(&["las-vegas"]);
    let mut now = 1_796_000_000;
    let mut waits = Vec::new();
    for _ in 0..6 {
        let events = watcher.tick(now, &shop);
        let Some(WatchEvent::Waiting { until, why }) = events.last().cloned() else { panic!("{events:?}") };
        assert_eq!(why.key, "azworkspace-vm-watch-blocked");
        waits.push(until - now);
        now = until;
    }
    assert_eq!(waits, vec![600, 1200, 2400, 3600, 3600, 3600]);
    assert_eq!(watcher.status().failures, 6);
    let good = Shop::new(vec![html(200, &shop_page("0 Available"))]);
    let events = watcher.tick(now, &good);
    assert!(matches!(events[0], WatchEvent::Looked { plans: 2, .. }));
    assert_eq!(watcher.status().failures, 0);
    assert_eq!(watcher.status().next_look, now + 300);
}

#[test]
fn a_retry_after_that_is_longer_than_the_wait_is_kept_and_one_over_an_hour_is_cut() {
    let mut watcher = watcher(&["las-vegas"]);
    let shop = Shop::new(vec![html_with(429, &[("Retry-After", "1800")], "slow down")]);
    let events = watcher.tick(1000, &shop);
    assert!(matches!(events.last(), Some(WatchEvent::Waiting { until: 2800, .. })));
    let mut watcher = self::watcher(&["las-vegas"]);
    let shop = Shop::new(vec![html_with(429, &[("retry-after", "999999")], "slow down")]);
    let events = watcher.tick(1000, &shop);
    assert!(matches!(events.last(), Some(WatchEvent::Waiting { until: 4600, .. })));
}

#[test]
fn a_lost_call_a_forbidden_a_server_error_and_a_challenge_all_wait_and_say_nothing_about_stock() {
    for (answer, key) in [
        (Err("connection reset".to_string()), "azworkspace-vm-watch-unreachable"),
        (html(403, "no"), "azworkspace-vm-watch-blocked"),
        (html(429, "no"), "azworkspace-vm-watch-blocked"),
        (html(500, "no"), "azworkspace-vm-watch-status"),
        (html(404, "no"), "azworkspace-vm-watch-status"),
        (html(200, "<html><title>Just a moment...</title><body>Checking your browser</body></html>"), "azworkspace-vm-watch-challenge"),
    ] {
        let mut watcher = watcher(&["las-vegas"]);
        let events = watcher.tick(100, &Shop::new(vec![answer]));
        assert_eq!(events.len(), 1, "{events:?}");
        let WatchEvent::Waiting { why, until } = &events[0] else { panic!("{events:?}") };
        assert_eq!((why.key.as_str(), *until), (key, 700));
        assert!(watcher.status().plans.is_empty());
    }
}

#[test]
fn a_page_with_no_plan_says_the_layout_changed_and_changes_no_stock() {
    let mut watcher = watcher(&["las-vegas"]);
    let shop = Shop::new(vec![html(200, &shop_page("2 Available")), html(200, "<html><body><h1>Maintenance</h1></body></html>")]);
    let first = watcher.tick(0, &shop);
    assert!(first.iter().any(|e| matches!(e, WatchEvent::InStock(_))));
    let seen_before = watcher.status().plans;
    let second = watcher.tick(300, &shop);
    assert!(matches!(second[0], WatchEvent::LayoutChanged(_)));
    assert!(matches!(second[1], WatchEvent::Waiting { until: 900, .. }));
    assert!(!second.iter().any(|e| matches!(e, WatchEvent::WentOut { .. } | WatchEvent::InStock(_))));
    assert_eq!(watcher.status().plans, seen_before, "what was seen stays");
}

#[test]
fn a_restock_is_told_once_a_sellout_is_told_and_the_next_restock_is_told_again() {
    let shop = Shop::new(vec![
        html(200, &shop_page("0 Available")),
        html(200, &shop_page("2 Available")),
        html(200, &shop_page("2 Available")),
        html(200, &shop_page("0 Available")),
        html(200, &shop_page("1 Available")),
    ]);
    let mut watcher = watcher(&["las-vegas"]);
    let mut told = Vec::new();
    for step in 0..5 {
        let events = watcher.tick(step * 300, &shop);
        told.push(events.iter().filter_map(|e| match e {
            WatchEvent::InStock(notice) => Some(format!("in {} {} {}", notice.name, notice.price, notice.order_url)),
            WatchEvent::WentOut { name } => Some(format!("out {name}")),
            _ => None,
        }).collect::<Vec<_>>());
    }
    assert_eq!(told[0], Vec::<String>::new());
    assert_eq!(told[1], vec!["in LV RYZEN KVM 1GB 5.00 https://my.frantech.ca/cart.php?a=add&pid=1411".to_string()]);
    assert_eq!(told[2], Vec::<String>::new(), "told once");
    assert_eq!(told[3], vec!["out LV RYZEN KVM 1GB".to_string()]);
    assert_eq!(told[4], vec!["in LV RYZEN KVM 1GB 5.00 https://my.frantech.ca/cart.php?a=add&pid=1411".to_string()]);
}

#[test]
fn a_plan_in_stock_at_the_first_look_is_told_and_a_plan_that_does_not_fit_is_not() {
    let shop = Shop::new(vec![html(200, &shop_page("4 Available"))]);
    let mut watcher = watcher(&["las-vegas"]);
    let events = watcher.tick(0, &shop);
    let notices: Vec<&Notice> = events.iter().filter_map(|e| if let WatchEvent::InStock(n) = e { Some(n) } else { None }).collect();
    assert_eq!(notices.len(), 1, "the 512 MB card is in stock too, and too small");
    assert_eq!((notices[0].region.as_str(), notices[0].city.as_str(), notices[0].available), ("las-vegas", "Las Vegas", Some(4)));
    assert_eq!(notices[0].words().key, "azworkspace-vm-watch-in-stock");
    assert_eq!(notices[0].words().get("price"), Some("5.00"));
    let dear = Wants { min_memory_mb: 1024, max_price: Money::from_units(4) };
    let mut picky = Watcher::new(&["las-vegas"], dear, 300, Limits::default());
    assert!(!picky.tick(0, &shop).iter().any(|e| matches!(e, WatchEvent::InStock(_))));
}

#[test]
fn the_status_says_when_the_last_look_was_and_what_was_seen() {
    let shop = Shop::new(vec![html(200, &shop_page("0 Available"))]);
    let mut watcher = watcher(&["las-vegas"]);
    assert_eq!(watcher.status().last_look, 0);
    let _ = watcher.tick(777, &shop);
    let status = watcher.status();
    assert_eq!((status.last_look, status.next_look, status.failures), (777, 1077, 0));
    assert_eq!(status.plans.len(), 2);
    assert!(status.plans.iter().all(|(region, _)| region == "las-vegas"));
}
