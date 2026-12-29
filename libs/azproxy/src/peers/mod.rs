//! The servers of a network among themselves: they know how each other stands and pass the requests of apps to the one that can run them.
//!
//! - [`azlin_mesh`]: the link between two servers, proved by the keys that the signed list names, and when one counts as down.
//! - [`health`]: what a server says about itself.
//! - [`choose`]: which server runs a request, a pure function.
//! - [`roster`]: who is in the networks of this server.
//! - [`peer`]: one other server and its load.
//! - [`hub`]: all of them, and the apps that run here.
//! - [`pass`]: a request on its way to a server that can run it. [`answer`] is the other side.
//!
//! - [`changes`]: what was written on any of them, for the pages and answers that are kept. [`numbers`]: that nobody misses a change. [`told`]:
//!   how they tell each other. [`neighbour`]: a page that another server has already.
//! - [`files`]: the uploads of an app, which every server has. [`seat`]: the one server that runs an app that keeps other files. [`secrets`]: what an app needs to be the same on every server.
//!
//! **Trust.** The servers of one network trust each other with the visitors of every app and the secrets that azproxy made for it. A server
//! that is taken over can say that a visitor has signed in with it and read what an app shows him, can say it is ready and idle and get
//! visitors of the others, and can say that an app with files runs on it, so that the others stop theirs. It has the certificates of the sites
//! of the network with their keys, as each server that shows them has. It cannot get secrets that a person set, or the password of a database, cannot read or
//! change the files an app stores on another server but the ones of a folder that every server has (it can add, replace and take away uploads
//! there, never one that runs as code, and what it takes away is kept for thirty days), and cannot bring a version that the publisher did not
//! sign. That is why a server in
//! two networks shares no apps ([`roster::Roster::shares_apps`]), and why the owner's list is the only way in.
//!
//! A request goes over a link once: the server that takes it runs it or refuses it, and never passes it on, so there is no loop to break.

#[cfg(feature = "server")]
use std::sync::Arc;

#[cfg(feature = "server")]
use azdrive_cli::tools::exit::Failure;
use azdrive_cli::tools::perm;
#[cfg(feature = "server")]
use azlin_mesh::{Me, Members};
use serde_json::Value;

use crate::store::Store;

#[cfg(feature = "server")]
pub mod ahead;
#[cfg(feature = "server")]
pub mod answer;
#[cfg(feature = "server")]
pub mod changes;
#[cfg(feature = "server")]
pub mod choose;
#[cfg(feature = "server")]
pub mod files;
#[cfg(feature = "server")]
pub mod health;
#[cfg(feature = "server")]
pub mod hub;
#[cfg(feature = "server")]
pub mod neighbour;
#[cfg(feature = "server")]
pub mod numbers;
#[cfg(feature = "server")]
pub mod pass;
#[cfg(feature = "server")]
pub mod peer;
pub mod roster;
pub mod seat;
#[cfg(feature = "server")]
pub mod secrets;
#[cfg(feature = "server")]
pub mod stay;
#[cfg(feature = "server")]
pub mod tables;
#[cfg(feature = "server")]
pub mod told;

/// This server, ready to make links to the others of its networks: with the link key of `store` and the TLS that every link has. `members` says who is in a
/// network now. A link has no certificate, so the authorities that a person has blocked have no part in it: the signed list of the owner says who may be at the
/// other end.
///
/// # Errors
///
/// The failure of the link key.
#[cfg(feature = "server")]
pub fn me_of(store: &Store, members: Members) -> Result<Me, Failure> {
    Me::new(store.link_key()?, Arc::new(azlin_tls::strict_provider()), members).map_err(|why| Failure::config("link-key", why.to_string()))
}

/// The file in the folder of the proxy that says how the servers stand, written every five seconds by `azproxy serve`.
pub static STATUS_FILE: &str = "peers.json";
/// The most bytes of it that are read, and the seconds it counts as now.
const MOST_STATUS_BYTES: u64 = 4 * 1024 * 1024;
const FRESH_SECONDS: u64 = 30;

/// How the servers stand, as the proxy of `store` wrote it last; `None` when it does not run, or is alone and has nothing to say.
#[must_use]
pub fn status(store: &Store, now: u64) -> Option<Value> {
    let bytes = perm::read_capped(&store.proxy_root().join(STATUS_FILE), MOST_STATUS_BYTES).ok()?;
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    let fresh = value["checked"].as_u64().is_some_and(|checked| checked.abs_diff(now) <= FRESH_SECONDS);
    // A server that is alone has something to say when an app must not run on it.
    let says = |key: &str| value[key].as_array().is_some_and(|list| !list.is_empty());
    (fresh && (says("peers") || says("problems"))).then_some(value)
}

/// The lines of `azproxy status --network` for what the server `name` sees: its programs, what runs there, and each other server with what
/// was passed to it. Empty for a value that is none.
#[must_use]
pub fn lines(name: &str, seen: &Value) -> String {
    let text = |value: &Value| value.as_str().unwrap_or("-").to_string();
    let number = |value: &Value| value.as_u64().unwrap_or(0);
    let mut out = format!("  {name}: azproxy {}, azrun {}, {} running, {} taken\n", text(&seen["azproxy"]), text(&seen["azrun"]), number(&seen["running"]), number(&seen["taken"]));
    for peer in seen["peers"].as_array().into_iter().flatten() {
        let problem = peer["problem"].as_str().filter(|why| !why.is_empty()).map_or_else(String::new, |why| format!(": {why}"));
        out.push_str(&format!("    {} {}, {:.1} ms, {} passed, {} failed{problem}\n", text(&peer["name"]), text(&peer["state"]), peer["answer_ms"].as_f64().unwrap_or(0.0), number(&peer["passed"]), number(&peer["failed"])));
    }
    for site in seen["sites"].as_array().into_iter().flatten() {
        if let (Some(host), Some(server)) = (site["host"].as_str(), site["runs_on"].as_str()) {
            out.push_str(&format!("    {host} runs on {server}\n"));
        }
    }
    for problem in seen["problems"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        out.push_str(&format!("    {problem}\n"));
    }
    out
}

#[cfg(test)]
#[path = "hub_test.rs"]
mod hub_tests;
