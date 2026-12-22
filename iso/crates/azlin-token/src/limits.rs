//! Rate limits (S1, M03): which routes are limited, how hard, and per which client.
//!
//! Two layers, both per client and route scope:
//! - **In memory** ([`Service::limited`](crate::Service)): [`Class::per_window`] requests per
//!   [`WINDOW_SECS`]. Natively that is the whole server; in the Worker it is one isolate's.
//! - **Across isolates** ([`Limiter`]): the Worker's Cloudflare rate-limiting bindings
//!   ([`Class::binding`], `[[ratelimits]]` in its wrangler.toml), counted by Cloudflare per
//!   location. A binding that fails lets the request through: the memory layer still counts.
//!
//! A client is its address, an IPv6 address by its /64 ([`client_key`]): one subscriber gets a
//! whole /64 and could otherwise step through it. Nothing of this is written to the database (D37:
//! no address next to a checkout or a drive). A development server does not limit loopback
//! clients: the local stack's suites run everything from 127.0.0.1.

use std::net::IpAddr;

use azlin_proto::acme::BoxFut;

/// How long one in-memory window lasts.
pub const WINDOW_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(600);

/// How hard a route is limited.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    /// Anyone may call it, and it makes something, moves money or probes a secret: signups,
    /// recovery, pick-ups, vouchers, checkouts and their payment steps, archive proofs and
    /// lockdowns (card testing, provider-session spam, guessing).
    Strict,
    /// Behind a drive token or a checkout, and it costs the server work: credentials, period
    /// tokens and their redemption, diagnostics.
    Grant,
}

impl Class {
    /// Requests per [`WINDOW_SECS`] and client in memory, for each scope on its own.
    #[must_use]
    pub fn per_window(self) -> u32 {
        match self {
            Class::Strict => 20,
            Class::Grant => 120,
        }
    }

    /// The Worker's rate-limiting binding of this class (wrangler.toml `[[ratelimits]]`).
    #[must_use]
    pub fn binding(self) -> &'static str {
        match self {
            Class::Strict => "RATE_STRICT",
            Class::Grant => "RATE_GRANT",
        }
    }
}

/// Every class, for the hosts that look up their bindings.
pub const CLASSES: [Class; 2] = [Class::Strict, Class::Grant];

/// The scope (a counter of its own) and the class of a request; none for a route without a
/// limit (reads, webhooks, the pages, the owner's own changes behind its drive token). Two reads
/// are limited: the list of issuer keys, which anyone may ask and which reads and writes
/// the control database (REVIEW28 T1-2), and what a link opens, which reads it.
#[must_use]
pub fn of(method: &str, segs: &[&str]) -> Option<(&'static str, Class)> {
    use Class::{Grant, Strict};
    if method == "GET" {
        return match segs {
            ["v1", "tokens", "keys"] => Some(("keys", Grant)),
            ["l", ..] => Some(("link", Grant)),
            _ => None,
        };
    }
    if method != "POST" {
        return None;
    }
    Some(match segs {
        ["v1", "drives"] => ("signup", Strict),
        ["v1", "recovery", "challenge" | "lookup"] => ("recovery", Strict),
        ["v1", "vouchers", "redeem"] => ("voucher", Strict),
        ["v1", "checkout"] => ("checkout", Strict),
        ["v1", "checkout", _, "pay" | "surface" | "cancel" | "abandon" | "action"] => {
            ("pay", Strict)
        }
        ["v1", "credits", "devices" | "topup" | "refund"] => ("credits-pay", Strict),
        // a code is 128 random bits; guessing one is slow all the same
        ["v1", "credits", "redeem"] => ("credits-redeem", Strict),
        ["v1", "credits", "limit" | "auto"] => ("credits", Grant),
        ["v1", "checkout", _, "withdrawal" | "withdraw"] | ["withdraw", ..] => ("withdraw", Strict),
        ["l", ..] => ("link", Grant),
        ["v1", "drives", _, "claim"] => ("claim", Strict),
        ["v1", "drives", _, "lockdown", ..] => ("lockdown", Strict),
        ["v1", "drives", _, "close", ..] => ("close", Strict),
        ["v1", "drives", _, "archive", "challenge" | "proof"] => ("archive", Strict),
        ["v1", "drives", _, "credentials"] => ("credentials", Grant),
        ["v1", "drives", _, "shares", _, "credentials"] => ("credentials", Grant),
        ["v1", "tokens", "issue"] => ("issue", Grant),
        ["v1", "drives", _, "redeem"] => ("redeem", Grant),
        ["v1", "drives", _, "diagnostics"] => ("diagnostics", Grant),
        _ => return None,
    })
}

/// The one client every request without an address counts as (the Worker's `cf-connecting-ip`
/// or the native server's peer missing): limited together, never unlimited.
pub const NO_ADDRESS: &str = "no-address";

/// The client a limit counts: an IPv4 address as it is (also inside an IPv4-mapped IPv6
/// address), an IPv6 address by its /64, anything else as given (at most 64 characters).
#[must_use]
pub fn client_key(ip: &str) -> String {
    match ip.trim().parse::<IpAddr>() {
        Ok(IpAddr::V4(v4)) => v4.to_string(),
        Ok(IpAddr::V6(v6)) => match v6.to_ipv4_mapped() {
            Some(v4) => v4.to_string(),
            None => {
                let s = v6.segments();
                format!("{:x}:{:x}:{:x}:{:x}::/64", s[0], s[1], s[2], s[3])
            }
        },
        Err(_) => ip.chars().take(64).collect(),
    }
}

/// Whether `ip` is a loopback address (the local stack's own clients).
#[must_use]
pub fn is_loopback(ip: &str) -> bool {
    ip.trim().parse::<IpAddr>().is_ok_and(|a| match a {
        IpAddr::V6(v6) => {
            v6.is_loopback() || v6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
        }
        IpAddr::V4(v4) => v4.is_loopback(),
    })
}

/// The 429 a limited request gets: the contract's [`azlin_contract::RATE_LIMITED`], a sentence
/// per scope, `"spent": false` (it was refused before its route ran, so a refresh's drive token
/// is not spent), and `retry-after`.
#[must_use]
pub fn refused(scope: &str) -> crate::Response {
    let why = match scope {
        "signup" => "too many signups from this address",
        "recovery" => "too many recovery requests from this address",
        "claim" => "too many pick-ups from this address",
        _ => "too many requests from this address; try again in a minute",
    };
    let body = serde_json::json!({
        "error": azlin_contract::RATE_LIMITED,
        "message": why,
        "spent": false,
    });
    let mut r = crate::Response::json(429, body);
    r.headers.push(("retry-after".into(), "60".into()));
    r
}

/// The limit across isolates (the Worker's bindings): whether one more request of `class` under
/// `key` may pass. `Err` is a limiter that did not answer.
#[cfg(not(target_family = "wasm"))]
pub trait Limiter: Send + Sync {
    fn allow<'a>(&'a self, class: Class, key: &'a str) -> BoxFut<'a, Result<bool, String>>;
}
#[cfg(target_family = "wasm")]
pub trait Limiter {
    fn allow<'a>(&'a self, class: Class, key: &'a str) -> BoxFut<'a, Result<bool, String>>;
}

#[cfg(test)]
#[path = "tests/limits_tests.rs"]
mod limits_tests;
