//! How often a path may be asked for: the `limits` of `azproxy.json`. A request over one of them gets a 429 that says when to come back, and
//! neither the app nor a file is asked.
//!
//! A limit without a scope counts every request at the door ([`At::Door`]), also one for a page or a file that is in memory: such a path leaves
//! the fast way ([`Rules::is_counted`]), so that one function decides for both. One with the scope `app` counts what the app has to answer
//! ([`At::App`]): a page from memory costs nothing, and whoever is over his limit still gets it. The paths of the proxy itself (`/_azl/`) and the
//! sign-in have limits of their own.
//!
//! An address counts by [`address_key`]: an IPv6 address by its /64. Behind a balancer it is the one that the balancer names, and a request that
//! another server passes on was counted there. Each server counts for itself, so on three servers a visitor may ask three times as often.
//!
//! **Memory.** [`MOST_ADDRESSES`] counts of a site stand one by one, and none of them goes before its time is over, however many addresses ask:
//! nobody gets rid of his own count or pushes out another one. An address that comes when all places are taken counts in one of [`SHARED_PLACES`]
//! places together with others. That is less than a megabyte for each site.

use std::{
    collections::{hash_map::RandomState, HashMap},
    fmt::Write as _,
    hash::BuildHasher,
    net::IpAddr,
    sync::{Mutex, PoisonError},
};

use azlin_sdt::sitemeta_run::Rate;

use crate::{
    edge::{Limit, Rules},
    http,
    server::{address_key, address_text, Shared},
    site::Site,
};

/// The addresses that are counted one by one, for all limits of a site together.
pub const MOST_ADDRESSES: usize = 28_672;
/// The places for the ones that come after them.
pub const SHARED_PLACES: usize = 4_096;
/// The lines for the log in a minute. An address is named once a minute, and thousands of them would fill the disk.
const MOST_LINES: u32 = 60;
const MINUTE: u32 = 60;

/// Where a request is counted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum At {
    /// Every request, before anything is looked for.
    Door,
    /// One that the app is to answer, before it is asked.
    App,
}

/// What the limits say of a request.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum May {
    /// It goes on, and is counted.
    Pass(Counted),
    /// A limit is full for so many seconds. The request is not counted.
    Wait(u64),
}

/// The counts in which a request stands, to take it out again ([`Asked::give_back`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Counted(Vec<(Place, u32)>);

/// Where a count stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    Address(u64),
    Shared(usize),
    Site(u64),
}

/// The requests since the first one, until the time of the limit is over. The times are seconds since 1970.
#[derive(Clone, Copy, Debug, Default)]
struct Count {
    until: u32,
    asked: u32,
    /// When the log said last that it is full.
    said: u32,
}

impl Count {
    /// `false` also for one from before the clock was set back.
    fn runs(&self, rate: Rate, now: u32) -> bool {
        now < self.until && u64::from(self.until - now) <= rate.per_seconds
    }

    fn wait(&self, rate: Rate, now: u32) -> u32 {
        if self.runs(rate, now) && u64::from(self.asked) >= rate.count { self.until - now } else { 0 }
    }

    fn add(&mut self, rate: Rate, now: u32) {
        if !self.runs(rate, now) {
            (self.until, self.asked) = (now.saturating_add(u32::try_from(rate.per_seconds).unwrap_or(u32::MAX)), 0);
        }
        self.asked = self.asked.saturating_add(1);
    }
}

#[derive(Debug, Default)]
struct Counts {
    addresses: HashMap<u64, Count>,
    shared: Vec<Count>,
    sites: HashMap<u64, Count>,
    /// When the places were last looked through for ones whose time is over.
    swept: u32,
    /// The minute of the last lines for the log, and how many there were.
    lines: (u32, u32),
}

impl Counts {
    /// The place of an address. One whose place is taken by nobody gets one of his own while there are any.
    fn place(&mut self, key: u64, now: u32) -> Place {
        if self.addresses.len() < MOST_ADDRESSES || self.addresses.contains_key(&key) {
            return Place::Address(key);
        }
        // Once a second: many new addresses must not make each request look through all of them.
        if self.swept != now {
            self.swept = now;
            self.addresses.retain(|_, count| now < count.until && count.until - now <= 3_600);
        }
        if self.addresses.len() < MOST_ADDRESSES {
            return Place::Address(key);
        }
        self.shared.resize(SHARED_PLACES, Count::default());
        Place::Shared(usize::try_from(key % SHARED_PLACES as u64).unwrap_or(0))
    }

    fn at(&mut self, place: Place) -> Option<&mut Count> {
        match place {
            Place::Address(key) => Some(self.addresses.entry(key).or_default()),
            Place::Shared(at) => self.shared.get_mut(at),
            Place::Site(key) => Some(self.sites.entry(key).or_default()),
        }
    }

    /// Whether a line is to be written about the count at `place`.
    fn says(&mut self, place: Place, now: u32) -> bool {
        let minute = now / MINUTE;
        if self.lines.0 != minute {
            self.lines = (minute, 0);
        }
        let is_room = self.lines.1 < MOST_LINES;
        let Some(count) = self.at(place).filter(|count| is_room && (now >= count.said.saturating_add(MINUTE) || count.said > now)) else { return false };
        count.said = now;
        self.lines.1 += 1;
        true
    }
}

/// How often the paths of a site were asked for.
#[derive(Debug, Default)]
pub struct Asked {
    counts: Mutex<Counts>,
    /// A key of this start: nobody can choose addresses that fall into one place.
    keys: RandomState,
}

impl Asked {
    /// Counts a request in each limit of `rules` that is about it, or in none when one of them is full. `log` gets a line about an address that is over a
    /// limit, once a minute.
    pub fn may(&self, rules: &Rules, at: At, method: &str, path: &str, address: Option<IpAddr>, now: u64, log: &mut dyn FnMut(String)) -> May {
        let limits = rules.limits(at, method, path);
        if limits.is_empty() {
            return May::Pass(Counted::default());
        }
        let now = u32::try_from(now).unwrap_or(u32::MAX);
        let mut counts = self.counts.lock().unwrap_or_else(PoisonError::into_inner);
        let mut places: Vec<(Place, Rate, &Limit)> = Vec::new();
        for limit in limits {
            if let Some(rate) = limit.per_address {
                // Visitors whose address nobody knows stand in one place together.
                let key = self.keys.hash_one((limit.name(), rate.count, rate.per_seconds, address.map(address_key)));
                places.push((counts.place(key, now), rate, limit));
            }
            if let Some(rate) = limit.per_site {
                places.push((Place::Site(self.keys.hash_one((limit.name(), rate.count, rate.per_seconds))), rate, limit));
            }
        }
        let full: Vec<(u32, Place, Rate, &Limit)> = places.iter().filter_map(|(place, rate, limit)| Some((counts.at(*place)?.wait(*rate, now), *place, *rate, *limit))).filter(|(wait, ..)| *wait > 0).collect();
        // Which limits are full is said once a minute, and the longest wait is the answer.
        let Some(wait) = full.iter().map(|(wait, ..)| *wait).max() else {
            for (place, rate, _) in &places {
                if let Some(count) = counts.at(*place) {
                    count.add(*rate, now);
                }
            }
            return May::Pass(Counted(places.iter().filter_map(|(place, ..)| Some((*place, counts.at(*place)?.until))).collect()));
        };
        for (_, place, rate, limit) in full {
            if counts.says(place, now) {
                let who = match place {
                    Place::Address(_) | Place::Shared(_) => address.map_or_else(|| "a visitor without an address".to_string(), address_text),
                    Place::Site(_) => "all visitors together".to_string(),
                };
                log(line(&who, rate, limit));
            }
        }
        May::Wait(u64::from(wait))
    }

    /// Takes a request out of the counts again: it cost nothing.
    pub fn give_back(&self, counted: &Counted) {
        let mut counts = self.counts.lock().unwrap_or_else(PoisonError::into_inner);
        for (place, until) in &counted.0 {
            if let Some(count) = counts.at(*place).filter(|count| count.until == *until) {
                count.asked = count.asked.saturating_sub(1);
            }
        }
    }
}

/// Asks the limits of `site`, one of the versions of `shared`, about a request for `path` (decoded), and counts it.
pub(crate) fn ask(shared: &Shared, site: &Site, at: At, method: &str, path: &str, address: Option<IpAddr>, now: u64) -> May {
    match site.rules() {
        Some(rules) => shared.rates().may(rules, at, method, path, address, now, &mut |line| shared.kept.note(line)),
        None => May::Pass(Counted::default()),
    }
}

/// The line for the log.
fn line(who: &str, rate: Rate, limit: &Limit) -> String {
    let unit = match rate.per_seconds {
        1 => "a second".to_string(),
        60 => "a minute".to_string(),
        3_600 => "an hour".to_string(),
        seconds => format!("in {seconds} seconds"),
    };
    let mut out = format!("limits: {who} asked for {}", limit.name());
    let _ = write!(out, " more than {} times {unit}: 429 until that time is over", rate.count);
    out
}

/// The answer to a request over a limit.
#[must_use]
pub fn refusal(wait: u64, accept_language: Option<&str>, head_only: bool, now: u64) -> http::Response {
    let first = accept_language.unwrap_or("").split([',', ';', '-']).next().unwrap_or("").trim();
    let (language, title, text) = if first.eq_ignore_ascii_case("de") {
        ("de", "Zu viele Anfragen", format!("Bitte versuchen Sie es in {wait} Sekunden noch einmal."))
    } else {
        ("en", "Too many requests", format!("Please try again in {wait} seconds."))
    };
    let page = format!("<!doctype html><html lang=\"{language}\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>{title}</title></head><body><h1>{title}</h1><p>{text}</p></body></html>");
    let mut response = http::html(429, page.into_bytes(), now);
    response.headers.push(("Retry-After", wait.to_string()));
    response.send_body = !head_only;
    response
}

#[cfg(test)]
#[path = "rates_test.rs"]
mod tests;
