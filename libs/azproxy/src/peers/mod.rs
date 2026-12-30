//! The servers of a network among themselves: they know how each other stands and pass the requests of apps to the one that can run them.
//!
//! - [`azlin_mesh`]: the link between two servers, proved by the keys that the signed list names, and when one counts as down.
//! - [`health`]: what a server says about itself.
//! - [`choose`]: which server runs a request, a pure function.
//! - [`joined`]: the network of this server, with its links and its door. [`roster`]: who is in it.
//! - [`peer`]: one other server and its load.
//! - [`hub`]: all of them, and the apps that run here.
//! - [`pass`]: a request on its way to a server that can run it. [`answer`] is the other side.
//!
//! - [`changes`]: what was written on any of them, for the pages and answers that are kept. [`numbers`]: that nobody misses a change. [`told`]:
//!   how they tell each other. [`neighbour`]: a page that another server has already.
//! - [`takes`]: what a server that was off takes from the others: sites, settings, releases, certificates and versions. [`shares`] is the other side.
//! - [`files`]: the uploads of an app, which every server has. [`seat`]: the one server that runs an app that keeps other files. [`secrets`]: what an app needs to be the same on every server.
//!
//! **Trust.** The servers of one network trust each other with the visitors of every app and the secrets that azproxy made for it. A server
//! that is taken over can say that a visitor has signed in with it and read what an app shows him, can say it is ready and idle and get
//! visitors of the others, and can say that an app with files runs on it, so that the others stop theirs. It has the certificates of the sites
//! of the network with their keys, as each server that shows them has. It cannot get secrets that a person set, or the password of a database, cannot read or
//! change the files an app stores on another server but the ones of a folder that every server has (it can add, replace and take away uploads
//! there, never one that runs as code, and what it takes away is kept for thirty days), and cannot bring a version that the publisher did not
//! sign. That is why a server is in
//! one network at most, and why the owner's list is the only way in.
//!
//! A request goes over a link once: the server that takes it runs it or refuses it, and never passes it on, so there is no loop to break.

#[cfg(feature = "server")]
use azdrive_cli::tools::exit::Failure;
use azdrive_cli::tools::perm;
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
pub mod joined;
#[cfg(feature = "server")]
pub mod neighbour;
#[cfg(feature = "server")]
pub mod numbers;
#[cfg(feature = "server")]
pub mod pass;
#[cfg(feature = "server")]
pub mod peer;
#[cfg(feature = "server")]
pub mod roster;
pub mod seat;
pub mod secrets;
#[cfg(feature = "server")]
pub mod shares;
#[cfg(feature = "server")]
pub mod stay;
#[cfg(feature = "server")]
pub mod tables;
#[cfg(feature = "server")]
pub mod takes;
#[cfg(feature = "server")]
pub mod told;

/// The network of the list `kept`, with the key that this server has for its links. `rule` says who may have which file.
///
/// The provider of the TLS is not asked which certificate authorities a person has blocked: a link has no certificate, and the signed list of the owner says who
/// may be at the other end.
///
/// # Errors
///
/// A failure (78, `link-key`) for a key that is not there or that this list does not name.
#[cfg(feature = "server")]
pub(crate) fn net_of(store: &Store, kept: std::sync::Arc<azlin_mesh::kept::Kept>, rule: azlin_mesh::files::Rule) -> Result<azlin_mesh::net::Net, Failure> {
    let provider = std::sync::Arc::new(azlin_tls::strict_provider());
    azlin_mesh::net::Net::new(store.link_key()?, provider, kept, rule).map_err(|why| Failure::config("link-key", why.to_string()))
}

/// Whether the server of `store` is in a network with others: they run the apps it has no runner for. A list that cannot be read names nobody.
#[must_use]
pub fn has_others(store: &Store) -> bool {
    let proxy = store.proxy();
    let Ok(own) = crate::control::proxy_fingerprint(&proxy) else { return false };
    crate::serverlist::mine(&proxy).is_ok_and(|list| list.is_some_and(|list| list.member(&own).is_some() && list.members.len() > 1))
}

/// The file in the folder of the proxy that says how the servers stand, written every five seconds by `azproxy serve`.
pub static STATUS_FILE: &str = "peers.json";
/// The most bytes of it that are read, and the seconds it counts as now.
const MOST_STATUS_BYTES: u64 = 4 * 1024 * 1024;
const FRESH_SECONDS: u64 = 30;

/// How the servers stand, as the proxy of `store` wrote it last; `None` when it does not run, or is alone and has nothing to say.
#[must_use]
pub fn status(store: &Store, now: u64) -> Option<Value> {
    let bytes = perm::read_capped(&store.room_root().join(STATUS_FILE), MOST_STATUS_BYTES).ok()?;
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
#[cfg(test)]
#[path = "joined_test.rs"]
mod joined_tests;
