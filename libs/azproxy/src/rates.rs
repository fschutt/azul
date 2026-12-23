//! How often a path may be asked for: the `limits` of `azproxy.json`. A request over one of them gets a 429 that says when to come back, and
//! neither the app nor a file is asked.
//!
//! A limit without a scope counts every request at the door ([`At::Door`]), also one for a page or a file that is in memory: such a path leaves
//! the fast way ([`Rules::is_counted`]), so that one function decides for both. One with the scope `app` counts what the app has to answer
//! ([`At::App`]): a page from memory and a file that the runner took from a folder cost nothing, and whoever is over his limit still gets such a
//! page. The paths of the proxy itself (`/_azl/`) and the sign-in have limits of their own.
//!
//! The counting is that of the line ([`Counts`]): a window that slides, places that nobody is pushed out of, and one count for all who come
//! when these are taken ([`REST`]). An IPv6 address counts by its /64, and its /48 gets what four addresses get. Behind a balancer the address is the one that the
//! balancer names, and a request that another server passes on was counted there. Each server counts for itself, so on three servers a
//! visitor may ask three times as often.

use std::{net::IpAddr, time::Instant};

use crate::{
    edge::{Most, Rules},
    http,
    line::{
        counts::{network_of, Charged, Counts, Rate, Who},
        NETWORK,
    },
    server::{address_key, address_text, Shared},
    site::Site,
};

/// The lines for the log in a minute. An address is named once a minute, and thousands of them would fill the disk.
const MOST_LINES: u64 = 20;
const MINUTE_S: u64 = 60;
/// What all visitors who find no place of their own may do together, in times of what one may. With the rate of one, whoever fills the places
/// would lock out everybody who comes after him.
const REST: u64 = 100;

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
pub struct Counted(Charged);

/// What is counted of a request.
#[derive(Clone, Copy, Debug)]
pub struct Call<'a> {
    pub method: &'a str,
    /// Decoded, as [`http::parse`] reads it.
    pub path: &'a str,
    pub address: Option<IpAddr>,
}

/// How often the paths of a site were asked for.
#[derive(Debug)]
pub struct Asked {
    counts: Counts,
    /// Who was named in the log.
    named: Counts,
    /// The time counts from here and not from 1970: a clock that is set back, or a request whose head took its time, ends no count.
    begin: Instant,
}

impl Default for Asked {
    fn default() -> Asked {
        Asked { counts: Counts::with_rest(REST), named: Counts::default(), begin: Instant::now() }
    }
}

impl Asked {
    fn now_ms(&self) -> u64 {
        u64::try_from(self.begin.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    /// Counts a request in each limit of `rules` that is about it, or in none when one of them is full. `log` gets a line about an address that is over a
    /// limit, once a minute.
    pub fn may(&self, rules: &Rules, at: At, call: &Call<'_>, now_ms: u64, log: &mut dyn FnMut(String)) -> May {
        let mut things: Vec<(&str, u64, Who, Rate)> = Vec::new();
        for limit in rules.limits(at, call.method, call.path) {
            if let Some(Most { rate, name }) = &limit.per_address {
                // Visitors whose address nobody knows count together.
                things.push((name.as_str(), 1, call.address.map_or(Who::Rest, |ip| Who::Address(address_key(ip))), *rate));
                if let Some(network) = call.address.and_then(network_of) {
                    things.push((name.as_str(), 1, network, Rate::new(rate.most.saturating_mul(NETWORK as u64), rate.per_s)));
                }
            }
            if let Some(Most { rate, name }) = &limit.per_site {
                things.push((name.as_str(), 1, Who::Site, *rate));
            }
        }
        if things.is_empty() {
            return May::Pass(Counted::default());
        }
        match self.counts.spend_or_full(&things, now_ms) {
            Ok(charged) => May::Pass(Counted(charged)),
            Err(full) => {
                if let Some((name, ..)) = things.get(full.at) {
                    self.name(name, &full.who, now_ms, log);
                }
                May::Wait(full.wait_s)
            }
        }
    }

    /// Writes who is over a limit into the log, if that is not said already.
    fn name(&self, limit: &str, who: &Who, now_ms: u64, log: &mut dyn FnMut(String)) {
        let is_new = |what: &str, who: &Who, most: u64| self.named.spend(what, 1, &[(who.clone(), Rate::new(most, MINUTE_S))], now_ms).is_ok();
        if !is_new(limit, who, 1) {
            return;
        }
        if is_new("lines", &Who::Site, MOST_LINES) {
            let who = match who {
                Who::Address(ip) => address_text(*ip),
                Who::Network(ip) => format!("{ip}/48"),
                Who::Site => "the site".to_string(),
                Who::Rest | Who::Visitor(_) | Who::Receiver(_) => "everybody without a count of his own".to_string(),
            };
            log(format!("limits: {who} is over {limit}: 429"));
        } else if is_new("more", &Who::Site, 1) {
            log("limits: more addresses are over a limit, and they are not named one by one".to_string());
        }
    }

    /// Takes a request out of the counts again: it cost nothing.
    pub fn give_back(&self, counted: &Counted) {
        self.counts.give_back(&counted.0);
    }
}

/// Asks the limits of `site`, one of the versions of `shared`, about a request, and counts it.
pub(crate) fn ask(shared: &Shared, site: &Site, at: At, call: &Call<'_>) -> May {
    let Some(rules) = site.rules().filter(|rules| rules.has_limits()) else { return May::Pass(Counted::default()) };
    let rates = shared.rates();
    rates.may(rules, at, call, rates.now_ms(), &mut |line| shared.kept.note(line))
}

/// Refuses a request over a limit of the site of `shared`, and counts that for its status.
pub(crate) fn refuse(shared: &Shared, wait: u64, accept_language: Option<&str>, head_only: bool, now: u64) -> http::Response {
    shared.traffic.limited();
    refusal(wait, accept_language, head_only, now)
}

/// The answer to a request over a limit.
#[must_use]
fn refusal(wait: u64, accept_language: Option<&str>, head_only: bool, now: u64) -> http::Response {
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
