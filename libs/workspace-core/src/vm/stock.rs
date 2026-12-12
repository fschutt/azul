//! The stock watcher of the guided path: it reads the public order pages of the shop politely and
//! tells the user when a plan that fits a small mail server is in stock. BuyVM's small plans sell
//! out the same day they are restocked, so a person who has to look by hand misses them.
//!
//! **Politeness (they are tests):**
//!
//! - At most one request every [`MIN_INTERVAL_SECS`] seconds in all, however many places are
//!   watched: the places are asked in turn.
//! - The app says what it is in the `User-Agent` ([`USER_AGENT`]).
//! - A refusal (`429`, `403`, `503`), a challenge page, a lost call or a page the reader cannot
//!   read makes the next look later: the wait doubles up to [`MAX_BACKOFF_SECS`], and a
//!   `Retry-After` of the shop is kept when it is longer.
//! - Only the group pages of the shop on the host [`super::guided::BUYVM_HOST`] are asked, over
//!   https: the places come from [`super::guided::BUYVM_REGIONS`] and never from the user.
//!
//! It runs while the app is open and says so. All its state is in the [`Watcher`] value the caller
//! owns; there is no global state. The caller calls [`Watcher::tick`] from a worker thread about
//! every half minute: a tick before the time is a no-op and sends nothing.
//!
//! The reader of the page is tolerant: it finds the order links of the plans and reads the text
//! around each one. It does not depend on a class name. A page it cannot read is "the page looks
//! different", never "out of stock".

use std::collections::BTreeSet;
use std::time::Duration;

use azul_storage::transport::{CallLimits, ExpectedBody, HttpCall, HttpReply, Method, RequestTimeout, Transport};

use super::guided::{self, GuidedRegion};
use crate::{
    limits::{cap_text, Limits},
    registrar::Money,
    words::Words,
};

/// The time between two requests, in seconds: never shorter.
pub const MIN_INTERVAL_SECS: u64 = 300;
/// The longest the wait grows to after failures, in seconds (one hour).
pub const MAX_BACKOFF_SECS: u64 = 3600;
/// The most plans the reader takes from one page.
pub const MAX_PLANS: usize = 64;
/// The most of a page the reader looks at, in bytes.
pub const MAX_PAGE_BYTES: usize = 1024 * 1024;
/// What the app tells the shop it is.
pub static USER_AGENT: &str = concat!("AzWorkspace/", env!("CARGO_PKG_VERSION"), " (stock watcher for one customer; one request per five minutes)");

/// Whether a plan can be ordered now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StockStatus {
    InStock,
    OutOfStock,
    /// The page does not say.
    Unknown,
}

/// One plan as the page showed it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StockItem {
    /// The number of the plan in the shop.
    pub pid: u32,
    pub name: String,
    /// US dollars per month.
    pub price: Option<Money>,
    /// The number the page printed before "Available". Zero or below is out of stock.
    pub available: Option<i64>,
    pub status: StockStatus,
    /// The memory read from the name (`1GB`, `512MB`), in MB.
    pub memory_mb: Option<u32>,
}

/// What kind of page was read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageKind {
    /// At least one plan was found.
    Plans,
    /// A page, but no plan in it: the layout changed, or the shop is closed.
    NoPlans,
    /// A page of a service that asks for a check before it shows the shop: not for a program.
    Challenge,
}

/// What reading one page found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageRead {
    pub kind: PageKind,
    pub items: Vec<StockItem>,
}

fn decode_entities(text: &str) -> String {
    text.replace("&amp;", "&").replace("&nbsp;", " ").replace("&#38;", "&").replace("&#36;", "$").replace("&#x24;", "$").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'")
}

/// One piece of a page: a line of text, or the order link of a plan.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Tok {
    Line(String),
    Link(u32),
}

/// The tags that start a new line of text. A tag that is not here (`span`, `b`) runs on in the
/// same line: the price `<span>$</span>3.00 USD<span>/mo</span>` is one line `$3.00 USD/mo`.
static BLOCK_TAGS: [&str; 32] = [
    "div", "p", "li", "ul", "ol", "h1", "h2", "h3", "h4", "h5", "h6", "br", "a", "header", "footer", "section", "article", "tr", "td", "th", "table", "button", "form", "nav", "main",
    "aside", "dl", "dt", "dd", "option", "select", "pre",
];

/// The plan number of an order link (`a=add&pid=1440`, also with `&amp;`), or `None`.
fn pid_of_tag(tag: &str) -> Option<u32> {
    let at = tag.find("a=add")?;
    let rest = &tag[at..];
    let p = rest.find("pid=")?;
    let digits: String = rest[p + 4..].chars().take_while(char::is_ascii_digit).collect();
    digits.parse::<u32>().ok()
}

/// `html` as pieces: lines of text and order links, in the order of the page. Scripts and styles
/// are skipped.
fn tokens_of(html: &str) -> Vec<Tok> {
    let mut out = Vec::new();
    let mut line = String::new();
    let flush = |line: &mut String, out: &mut Vec<Tok>| {
        let text = decode_entities(line).split_whitespace().collect::<Vec<_>>().join(" ");
        if !text.is_empty() {
            out.push(Tok::Line(text));
        }
        line.clear();
    };
    let mut rest = html;
    while let Some(open) = rest.find('<') {
        line.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        if after.starts_with("!--") {
            // a comment ends at `-->`, whatever is inside it
            match after.find("-->") {
                Some(end) => {
                    rest = &after[end + 3..];
                    continue;
                }
                None => {
                    rest = "";
                    break;
                }
            }
        }
        let Some(close) = after.find('>') else {
            rest = "";
            break;
        };
        let tag = &after[..close];
        rest = &after[close + 1..];
        let name: String = tag.trim_start_matches('/').chars().take_while(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
        if name == "script" || name == "style" {
            if !tag.starts_with('/') {
                let end_marker = format!("</{name}");
                let lower = rest.to_ascii_lowercase();
                rest = match lower.find(&end_marker) {
                    Some(at) => &rest[at..],
                    None => "",
                };
            }
            continue;
        }
        if name == "a" {
            if let Some(pid) = pid_of_tag(tag) {
                flush(&mut line, &mut out);
                out.push(Tok::Link(pid));
                continue;
            }
        }
        if BLOCK_TAGS.contains(&name.as_str()) {
            flush(&mut line, &mut out);
        }
    }
    line.push_str(rest);
    flush(&mut line, &mut out);
    out
}

/// The number in front of the word "Available" on a line: `0 Available`, `-1 Available`, `12 Available`.
fn available_on(line: &str) -> Option<i64> {
    let lower = line.to_ascii_lowercase();
    let at = lower.find("available")?;
    let before = lower[..at].trim_end();
    let head = before.trim_end_matches(|c: char| c.is_ascii_digit() || c == '-');
    let number = &before[head.len()..];
    if number.is_empty() || number == "-" {
        return None;
    }
    number.parse::<i64>().ok().filter(|n| n.abs() < 1_000_000)
}

/// The amount after a `$` on a line: `$3.00 USD/mo`.
fn price_on(line: &str) -> Option<Money> {
    let at = line.find('$')?;
    let rest = line[at + 1..].trim_start();
    let end = rest.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(rest.len());
    Money::parse(&rest[..end])
}

/// The memory a plan name states: `... KVM 2GB` is 2048, `... 512MB` is 512.
fn memory_in(name: &str) -> Option<u32> {
    let upper = name.to_ascii_uppercase();
    for (unit, factor) in [("GB", 1024u32), ("MB", 1)] {
        let mut from = 0;
        while let Some(at) = upper[from..].find(unit) {
            let end = from + at;
            let before = &upper[..end];
            let digits = &before[before.trim_end_matches(|c: char| c.is_ascii_digit()).len()..];
            if !digits.is_empty() {
                if let Ok(n) = digits.parse::<u32>() {
                    if (1..=4096).contains(&n) {
                        return n.checked_mul(factor);
                    }
                }
            }
            from = end + unit.len();
        }
    }
    None
}

/// The text of a line as a plan name: not a price, not "Starting from", short.
fn is_name_line(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    !lower.contains("starting from") && !lower.contains('$') && line.chars().count() <= 80
}

/// One page of the shop, read. `limits` caps the answer.
///
/// A plan is its order link. The price is the last price line before the link, the name the line
/// before that price. The stock is the first "N Available" between the price and the link, else
/// the first one after the link and before the next plan's price. A card in this shop has the
/// number after the button.
#[must_use]
pub fn parse_cart_page(html: &str, limits: &Limits) -> PageRead {
    let cap = MAX_PAGE_BYTES.min(limits.web_answer_bytes);
    let html = if html.len() > cap {
        let mut end = cap;
        while end > 0 && !html.is_char_boundary(end) {
            end -= 1;
        }
        &html[..end]
    } else {
        html
    };
    let head = html.get(..html.len().min(4096)).unwrap_or_default().to_ascii_lowercase();
    let challenge = ["just a moment", "cf-browser-verification", "challenge-platform", "attention required", "checking your browser", "enable javascript and cookies"].iter().any(|m| head.contains(m));
    let tokens = tokens_of(html);
    let link_at: Vec<usize> = tokens.iter().enumerate().filter(|(_, t)| matches!(t, Tok::Link(_))).map(|(i, _)| i).collect();
    let is_price = |i: usize| matches!(&tokens[i], Tok::Line(l) if price_on(l).is_some());
    let mut items: Vec<StockItem> = Vec::new();
    for (n, &at) in link_at.iter().enumerate() {
        let Tok::Link(pid) = tokens[at] else { continue };
        let floor = if n == 0 { 0 } else { link_at[n - 1] + 1 };
        let next_link = link_at.get(n + 1).copied().unwrap_or(tokens.len());
        let price_at = (floor..at).rev().find(|&i| is_price(i));
        let price = price_at.and_then(|i| match &tokens[i] {
            Tok::Line(l) => price_on(l),
            Tok::Link(_) => None,
        });
        let name = price_at
            .and_then(|p| {
                (floor..p).rev().find_map(|i| match &tokens[i] {
                    Tok::Line(l) if is_name_line(l) => Some(l.clone()),
                    _ => None,
                })
            })
            .map(|n| cap_text(&n, 80, "azworkspace-limit-name").0)
            .unwrap_or_default();
        // the number of the card: between the price and the link first, then after the link
        // and before the next plan begins (its name line ends at its price line)
        let between = (price_at.map_or(floor, |p| p + 1)..at).rev();
        let after_end = (at + 1..next_link).find(|&i| is_price(i)).unwrap_or(next_link);
        let after = at + 1..after_end;
        let number = between.chain(after).find_map(|i| match &tokens[i] {
            Tok::Line(l) => available_on(l),
            Tok::Link(_) => None,
        });
        let said_out = (price_at.map_or(floor, |p| p + 1)..after_end).any(|i| matches!(&tokens[i], Tok::Line(l) if l.to_ascii_lowercase().contains("out of stock")));
        let status = match number {
            Some(n) if n > 0 => StockStatus::InStock,
            Some(_) => StockStatus::OutOfStock,
            None if said_out => StockStatus::OutOfStock,
            None => StockStatus::Unknown,
        };
        let memory_mb = memory_in(&name);
        let item = StockItem { pid, name, price, available: number, status, memory_mb };
        match items.iter_mut().find(|i| i.pid == pid) {
            Some(known) => {
                // a second link of the same plan (a title and a button): keep what is known
                if known.name.is_empty() {
                    known.name = item.name.clone();
                    known.memory_mb = item.memory_mb;
                }
                if known.price.is_none() {
                    known.price = item.price;
                }
                if known.available.is_none() {
                    known.available = item.available;
                }
                if known.status == StockStatus::Unknown {
                    known.status = item.status;
                }
            }
            None => items.push(item),
        }
        if items.len() >= MAX_PLANS {
            break;
        }
    }
    if items.is_empty() {
        let kind = if challenge { PageKind::Challenge } else { PageKind::NoPlans };
        return PageRead { kind, items };
    }
    PageRead { kind: PageKind::Plans, items }
}

/// What the user wants to be told about: a plan big enough for the mail server and cheap enough.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wants {
    /// The smallest memory, in MB.
    pub min_memory_mb: u32,
    /// The highest price per month, in US dollars.
    pub max_price: Money,
}

impl Default for Wants {
    fn default() -> Wants {
        Wants { min_memory_mb: 1024, max_price: Money::from_units(12) }
    }
}

impl Wants {
    /// Whether `item` is what the user wants. A plan whose size or price the page did not show is
    /// not: the user is not woken for a plan the app cannot judge.
    #[must_use]
    pub fn fits(&self, item: &StockItem) -> bool {
        item.memory_mb.is_some_and(|m| m >= self.min_memory_mb) && item.price.is_some_and(|p| p <= self.max_price)
    }
}

/// A plan that came into stock and fits: what the notification says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub region: String,
    pub city: String,
    pub name: String,
    pub price: Money,
    pub available: Option<i64>,
    /// The link that puts the plan into the cart.
    pub order_url: String,
}

impl Notice {
    /// The words of the notification.
    #[must_use]
    pub fn words(&self) -> Words {
        Words::new("azworkspace-vm-watch-in-stock").arg("name", &self.name).arg("city", &self.city).arg("price", self.price)
    }
}

/// What a tick found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WatchEvent {
    /// A plan that fits came into stock: tell the user (the notification path of the app).
    InStock(Notice),
    /// A plan that was in stock is gone again. The next restock is told again.
    WentOut { name: String },
    /// One look was made: how many plans were on the page.
    Looked { region: String, plans: usize, at: i64 },
    /// The page was read and no plan was in it: it looks different. Nothing is said about stock.
    LayoutChanged(Words),
    /// The shop did not answer as hoped. The next look is at `until`.
    Waiting { why: Words, until: i64 },
}

/// The state the window shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WatchStatus {
    /// When the last request was made (`0`: none yet).
    pub last_look: i64,
    /// When the next may be made.
    pub next_look: i64,
    /// Failures in a row.
    pub failures: u32,
    /// The plans of the places watched, as last seen.
    pub plans: Vec<(String, StockItem)>,
}

/// The watcher: the places, the wishes, the pace and what it has seen. One value, owned by the
/// caller. It is cloned to a worker with each tick and comes back changed.
#[derive(Clone, Debug)]
pub struct Watcher {
    regions: Vec<&'static GuidedRegion>,
    wants: Wants,
    interval: u64,
    limits: Limits,
    next_at: i64,
    last_at: i64,
    failures: u32,
    cursor: usize,
    seen: Vec<(String, StockItem)>,
    /// The plans that were in stock at the last look and fit: they are told once.
    told: BTreeSet<u32>,
}

/// The interval as the watcher keeps it: never below [`MIN_INTERVAL_SECS`].
#[must_use]
pub fn clamped_interval(secs: u64) -> (u64, Option<Words>) {
    if secs < MIN_INTERVAL_SECS {
        (MIN_INTERVAL_SECS, Some(Words::new("azworkspace-vm-watch-interval").arg("min", MIN_INTERVAL_SECS / 60)))
    } else {
        (secs.min(MAX_BACKOFF_SECS), None)
    }
}

impl Watcher {
    /// A watcher for the places named by their ids (unknown ids are left out; at most four),
    /// asking every `interval_secs` seconds, but never more often than every five minutes.
    #[must_use]
    pub fn new(region_ids: &[&str], wants: Wants, interval_secs: u64, limits: Limits) -> Watcher {
        let regions: Vec<&'static GuidedRegion> = guided::BUYVM_REGIONS.iter().filter(|r| region_ids.contains(&r.id)).collect();
        Watcher {
            regions,
            wants,
            interval: clamped_interval(interval_secs).0,
            limits,
            next_at: 0,
            last_at: 0,
            failures: 0,
            cursor: 0,
            seen: Vec::new(),
            told: BTreeSet::new(),
        }
    }

    /// What the window shows.
    #[must_use]
    pub fn status(&self) -> WatchStatus {
        WatchStatus { last_look: self.last_at, next_look: self.next_at, failures: self.failures, plans: self.seen.clone() }
    }

    /// The seconds the interval holds.
    #[must_use]
    pub fn interval(&self) -> u64 {
        self.interval
    }

    /// How long to wait after `failures` failures in a row: the interval doubled for each, at most
    /// [`MAX_BACKOFF_SECS`], and at least `retry_after` when the shop said so.
    #[must_use]
    pub fn backoff_for(&self, failures: u32, retry_after: Option<u64>) -> u64 {
        let doubled = self.interval.saturating_mul(1u64 << failures.min(10));
        doubled.min(MAX_BACKOFF_SECS).max(retry_after.unwrap_or(0).min(MAX_BACKOFF_SECS))
    }

    fn fail(&mut self, now: i64, why: Words, retry_after: Option<u64>) -> Vec<WatchEvent> {
        self.failures = self.failures.saturating_add(1);
        let wait = self.backoff_for(self.failures, retry_after);
        self.next_at = now.saturating_add(i64::try_from(wait).unwrap_or(i64::MAX));
        vec![WatchEvent::Waiting { why, until: self.next_at }]
    }

    /// One tick. Before the next look is due it does nothing and sends nothing. When it is due, it
    /// asks the next place's page once, reads it, and says what changed.
    pub fn tick(&mut self, now: i64, transport: &dyn Transport) -> Vec<WatchEvent> {
        if self.regions.is_empty() || now < self.next_at {
            return Vec::new();
        }
        let region = self.regions[self.cursor % self.regions.len()];
        self.cursor = self.cursor.wrapping_add(1);
        self.last_at = now;
        let call = HttpCall {
            method: Method::Get,
            url: guided::group_url(region.gid),
            headers: vec![("User-Agent".to_string(), USER_AGENT.to_string()), ("Accept".to_string(), "text/html".to_string())],
            body: Vec::new(),
            content_type: String::new(),
            limits: CallLimits { timeout: RequestTimeout::Overall(Duration::from_secs(30)), answer: ExpectedBody::Json { max: MAX_PAGE_BYTES as u64 } },
        };
        let reply = match transport.send(&call) {
            Ok(reply) => reply,
            Err(_) => return self.fail(now, Words::new("azworkspace-vm-watch-unreachable"), None),
        };
        self.after_reply(now, region, &reply)
    }

    fn after_reply(&mut self, now: i64, region: &'static GuidedRegion, reply: &HttpReply) -> Vec<WatchEvent> {
        let retry_after = reply.header("retry-after").and_then(|v| v.trim().parse::<u64>().ok());
        if matches!(reply.status, 403 | 429 | 503) {
            return self.fail(now, Words::new("azworkspace-vm-watch-blocked").arg("status", reply.status), retry_after);
        }
        if !reply.is_success() {
            return self.fail(now, Words::new("azworkspace-vm-watch-status").arg("status", reply.status), retry_after);
        }
        let page = parse_cart_page(&String::from_utf8_lossy(&reply.body), &self.limits);
        match page.kind {
            PageKind::Challenge => return self.fail(now, Words::new("azworkspace-vm-watch-challenge"), retry_after),
            PageKind::NoPlans => {
                let mut events = self.fail(now, Words::new("azworkspace-vm-watch-layout"), retry_after);
                events.insert(0, WatchEvent::LayoutChanged(Words::new("azworkspace-vm-watch-layout")));
                return events;
            }
            PageKind::Plans => {}
        }
        self.failures = 0;
        self.next_at = now.saturating_add(i64::try_from(self.interval).unwrap_or(i64::MAX));
        let mut events = vec![WatchEvent::Looked { region: region.id.to_string(), plans: page.items.len(), at: now }];
        self.seen.retain(|(r, _)| r != region.id);
        for item in &page.items {
            let in_stock = item.status == StockStatus::InStock;
            if in_stock && self.wants.fits(item) {
                if self.told.insert(item.pid) {
                    if let Some(price) = item.price {
                        events.push(WatchEvent::InStock(Notice {
                            region: region.id.to_string(),
                            city: region.city.to_string(),
                            name: item.name.clone(),
                            price,
                            available: item.available,
                            order_url: guided::order_url(item.pid),
                        }));
                    }
                }
            } else if self.told.remove(&item.pid) {
                events.push(WatchEvent::WentOut { name: item.name.clone() });
            }
            self.seen.push((region.id.to_string(), item.clone()));
        }
        events
    }
}

#[cfg(test)]
#[path = "stock_test.rs"]
mod stock_test;
