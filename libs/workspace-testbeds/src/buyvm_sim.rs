//! The public order pages of BuyVM (FranTech) at `my.frantech.ca`, as the stock watcher reads
//! them. BuyVM has no programming interface for ordering, so the app only opens the shop in the
//! browser and reads the public page of a group of plans (`cart.php?gid=...`) to see what is in
//! stock. The simulator serves that page, with the stock of each plan under the test's control.
//!
//! Written from the one page the author read on 2026-12-09 (a public page, one request): the
//! New York group (`gid=38`). The trimmed copy of that page is
//! `fixtures/buyvm/cart_gid38_new-york_2026-12-09.html`; [`BuyVmSim::serve_real_page`] serves it
//! as it is, so a test can run the parser against the real layout. The other groups are
//! generated in the same card layout. What the simulator does NOT know:
//!
//! - The stock numbers of the other places (the page was read for New York only).
//! - How the shop behaves when it is asked often. It sits behind a service that can ask for a
//!   check before it shows a page. The simulator plays that as a 403 with a challenge page, or as
//!   a 200 with the challenge text, because both are plausible; which one the real shop sends is
//!   not known.
//! - Whether it sends `Retry-After`. The simulator can, to prove the app honours it.
//! - Prices and plan numbers outside New York are the ones the app's table holds, not ones the
//!   simulator read.
//!
//! The simulator counts every request and keeps the `User-Agent` of each: the app promises to
//! identify itself and to ask at most once in five minutes, and the test checks both.

use std::sync::{Arc, Mutex};

use azul_storage::transport::{HttpCall, HttpReply, Method};
use azworkspace_core::vm::guided::{BUYVM_PLANS, BUYVM_REGIONS};

use crate::net::{query_value, Site};

/// The host of the shop.
pub const HOST: &str = "my.frantech.ca";

/// The trimmed copy of the real page of New York.
pub static REAL_NEW_YORK: &str = include_str!("../fixtures/buyvm/cart_gid38_new-york_2026-12-09.html");

/// One plan on a page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SimPlan {
    pub pid: u32,
    pub name: String,
    /// The price as the page prints it (`5.00`).
    pub price: String,
    pub memory: String,
    pub available: i64,
}

/// What the shop answers instead of its page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mood {
    /// The page.
    Normal,
    /// The real New York page, as it was read; other groups answer as in `Normal`.
    RealPage,
    /// 403 with a challenge page (`Just a moment...`).
    Challenge403,
    /// 200 with the challenge text: a page that is not the shop.
    Challenge200,
    /// 429, with `Retry-After` seconds when given.
    TooMany(Option<u64>),
    /// 503, with `Retry-After` seconds when given.
    Unavailable(Option<u64>),
    /// A different status (a 500, a 404).
    Status(u16),
    /// 200 and a page with no plan cards: the layout changed, or the shop is closed.
    NoCards,
}

/// One request the shop saw.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub method: Method,
    pub path: String,
    pub query: String,
    pub user_agent: String,
}

struct State {
    groups: Vec<(u32, String, Vec<SimPlan>)>,
    mood: Mood,
    requests: Vec<Request>,
}

/// The shop. Clones share the same state.
#[derive(Clone)]
pub struct BuyVmSim {
    state: Arc<Mutex<State>>,
}

fn plan(pid: u32, prefix: &str, memory: &str, price: &str, available: i64) -> SimPlan {
    SimPlan { pid, name: format!("{prefix} RYZEN KVM {memory}"), price: price.to_string(), memory: memory.to_string(), available }
}

fn memory_text(mb: u32) -> String {
    if mb >= 1024 {
        format!("{}GB", mb / 1024)
    } else {
        format!("{mb}MB")
    }
}

impl Default for BuyVmSim {
    fn default() -> BuyVmSim {
        BuyVmSim::new()
    }
}

impl BuyVmSim {
    /// A shop with the four groups, everything out of stock (`0 Available`).
    #[must_use]
    pub fn new() -> BuyVmSim {
        let mut groups = Vec::new();
        for region in &BUYVM_REGIONS {
            let prefix: String = match region.id {
                "las-vegas" => "LV".to_string(),
                "new-york" => "NY".to_string(),
                "miami" => "MIA".to_string(),
                _ => "CH".to_string(),
            };
            let plans = if region.id == "new-york" {
                // the plans of the page that was read
                [(1440, "512MB", "3.00"), (1413, "1GB", "5.00"), (1414, "2GB", "10.00"), (1415, "4GB", "20.00"), (1416, "8GB", "38.00"), (1417, "12GB", "56.00"), (1418, "16GB", "75.00")]
                    .iter()
                    .map(|(pid, memory, price)| plan(*pid, &prefix, memory, price, 0))
                    .collect()
            } else {
                BUYVM_PLANS.iter().filter(|p| p.region == region.id).map(|p| plan(p.pid, &prefix, &memory_text(p.memory_mb), p.price_usd, 0)).collect()
            };
            groups.push((region.gid, region.city.to_string(), plans));
        }
        BuyVmSim { state: Arc::new(Mutex::new(State { groups, mood: Mood::Normal, requests: Vec::new() })) }
    }

    fn with<T>(&self, f: impl FnOnce(&mut State) -> T) -> T {
        let mut guard = self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        f(&mut guard)
    }

    /// How many of plan `pid` the page says are available.
    pub fn set_available(&self, pid: u32, available: i64) {
        self.with(|s| {
            for (_, _, plans) in &mut s.groups {
                for p in plans.iter_mut().filter(|p| p.pid == pid) {
                    p.available = available;
                }
            }
        });
    }

    /// Changes what the shop answers.
    pub fn set_mood(&self, mood: Mood) {
        self.with(|s| s.mood = mood);
    }

    /// Serves the real page of New York as it was read.
    pub fn serve_real_page(&self) {
        self.set_mood(Mood::RealPage);
    }

    /// Every request so far.
    #[must_use]
    pub fn requests(&self) -> Vec<Request> {
        self.with(|s| s.requests.clone())
    }

    /// How many requests asked for a page of a group.
    #[must_use]
    pub fn group_requests(&self, gid: u32) -> usize {
        self.with(|s| s.requests.iter().filter(|r| r.path == "/cart.php" && query_value(&r.query, "gid").as_deref() == Some(&gid.to_string())).count())
    }

    /// How many requests asked to put a plan into the cart (`a=add`): the app never does.
    #[must_use]
    pub fn cart_adds(&self) -> usize {
        self.with(|s| s.requests.iter().filter(|r| query_value(&r.query, "a").as_deref() == Some("add")).count())
    }
}

fn html(status: u16, body: &str) -> HttpReply {
    HttpReply { status, headers: vec![("Content-Type".to_string(), "text/html; charset=utf-8".to_string())], body: body.as_bytes().to_vec() }
}

fn card(index: usize, plan: &SimPlan) -> String {
    let n = index + 1;
    format!(
        "<div class=\"col-lg-4 col-sm-6\">\n<div class=\"package \" id=\"product{n}\">\n<h3 class=\"package-name\">{name}</h3>\n<div class=\"package-price\">\n<div class=\"price\"><span class=\"price-prefix\">$</span>{price} USD<span class=\"price-cycle\">/mo</span></div>\n</div>\n<div class=\"package-content\">\n<p><ul class=\"package-features\"><li><b>{memory}</b> DDR4 RAM</li><li><b>1 CPU Core</b> @ 3.9Ghz+</li><li><b>1 IPv4 + /48 IPv6</b></li></ul></p>\n</div>\n<div class=\"package-footer\">\n<a href=\"cart.php?a=add&pid={pid}\" class=\"btn btn-lg btn-primary\" id=\"product{n}-order-button\">\nOrder Now\n</a>\n<div class=\"package-qty\">\n{available} Available\n</div>\n</div>\n</div>\n</div>\n",
        name = plan.name,
        price = plan.price,
        memory = plan.memory,
        pid = plan.pid,
        available = plan.available,
    )
}

impl Site for BuyVmSim {
    fn handle(&self, call: &HttpCall, path: &str, query: &str) -> HttpReply {
        self.with(|s| {
            let user_agent = call.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("user-agent")).map(|(_, v)| v.clone()).unwrap_or_default();
            s.requests.push(Request { method: call.method, path: path.to_string(), query: query.to_string(), user_agent });
            if path == "/cart.php" && query_value(query, "a").as_deref() == Some("add") {
                // the cart: the app never gets here, the user's browser does
                return html(200, "<html><body><h1>Shopping Cart</h1></body></html>");
            }
            let with_after = |status: u16, after: Option<u64>, body: &str| {
                let mut reply = html(status, body);
                if let Some(secs) = after {
                    reply.headers.push(("Retry-After".to_string(), secs.to_string()));
                }
                reply
            };
            let gid = query_value(query, "gid").and_then(|g| g.parse::<u32>().ok());
            match s.mood.clone() {
                Mood::Challenge403 => return html(403, "<html><head><title>Just a moment...</title></head><body><div id=\"cf-chl-widget\">Checking your browser before accessing the shop.</div></body></html>"),
                Mood::Challenge200 => return html(200, "<html><head><title>Just a moment...</title></head><body><div id=\"cf-chl-widget\">Checking your browser</div></body></html>"),
                Mood::TooMany(after) => return with_after(429, after, "<html><body>Too many requests</body></html>"),
                Mood::Unavailable(after) => return with_after(503, after, "<html><body>Service unavailable</body></html>"),
                Mood::Status(status) => return html(status, "<html><body>error</body></html>"),
                Mood::NoCards => return html(200, "<html><head><title>Shopping Cart - FranTech</title></head><body><div class=\"main-content\"><h2 class=\"cart-title\">Store</h2><p>Nothing is for sale here right now.</p></div></body></html>"),
                Mood::RealPage if gid == Some(38) => return html(200, REAL_NEW_YORK),
                Mood::Normal | Mood::RealPage => {}
            }
            if path != "/cart.php" {
                return html(404, "<html><body>Not found</body></html>");
            }
            let Some((_, city, plans)) = s.groups.iter().find(|(g, _, _)| Some(*g) == gid) else {
                return html(200, "<html><head><title>Shopping Cart - FranTech</title></head><body><div class=\"main-content\"><h2 class=\"cart-title\">Store</h2></div></body></html>");
            };
            let cards: String = plans.iter().enumerate().map(|(i, p)| card(i, p)).collect();
            html(
                200,
                &format!(
                    "<!DOCTYPE html>\n<html lang=\"en\">\n<head><meta charset=\"utf-8\" /><title>Shopping Cart - FranTech</title></head>\n<body>\n<div class=\"main-content\"><div class=\"container\">\n<h2 class=\"cart-title\">{city} - AMD RYZEN KVM</h2>\n<div class=\"products\" id=\"products\">\n<div class=\"row row-eq-height row-eq-height-sm\">\n{cards}</div>\n</div>\n</div></div>\n</body>\n</html>\n"
                ),
            )
        })
    }
}
