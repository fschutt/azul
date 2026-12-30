//! How the servers of a site keep the same deploy keys and the same versions of them. A server gives what it holds to the servers that the
//! signed list names, and to no other one: the list, the keys on it that it saw stopped, and the tickets of the versions that are here. The way
//! between them is a link between two servers of one network ([`crate::peers`]).
//!
//! The list is signed by the owner and a ticket by its key, and the package names the ticket's build. So a server that was taken over can hold
//! something back or say that a key is over, and never bring a key or a version. What it hands over is checked here as at the door, except for the age of the ticket.

use std::path::{Path, PathBuf};

use azdrive_cli::tools::exit::{self, Failure};
use azlin_sdt::text::{hex, unhex};
use azul_crypto::hash::blake3_256;
use serde_json::{json, Value};

use super::{
    list,
    take::{self, Done},
    ticket::{self, Do, Signed},
};
use crate::{limits::Limits, records::{ForServer, MAX_SKEW_SECONDS}, site::Live, store::{Store, SIGNED_FILE}};

/// The most tickets that a server hands over or takes: the open previews, what waits and what is live.
pub const MOST_TICKETS: usize = 16;
/// How far the number of a version from another server may be above the next one here: a server that was off for weeks has many to catch up on.
const SHARED_ROOM: u64 = 100_000;
/// How long after the end of a key its versions are still taken from another server: a week, for one that was off.
const LATE_SECONDS: u64 = 7 * 86_400;
/// The most bytes of what a server hands over.
pub const MOST_BYTES: u64 = (list::MAX_BYTES + list::MAX_KEYS * 80 + MOST_TICKETS * (ticket::MAX_BYTES + 64)) as u64 * 2;

/// Whether the list names the server with the fingerprint `asker` as one of the network that this server is in.
fn is_for(keys: &list::Keys, site: &Store, asker: &str) -> bool {
    crate::serverlist::here(&site.proxy()).is_ok_and(|here| keys.servers.contains(&ForServer { id: asker.to_string(), ..here }))
}

/// What this server holds for the server with the fingerprint `asker`: the list and the tickets. `None` when there is no list that names it.
#[must_use]
pub fn export(site: &Store, asker: &str, now: u64) -> Option<Vec<u8>> {
    let keys = list::held(site, now).ok()??;
    if !is_for(&keys, site, asker) {
        return None;
    }
    let text = list::held_text(site).ok()??;
    let here = take::tickets(site).into_iter().filter(|signed| site.version_dir(&signed.ticket.build).is_some()).take(MOST_TICKETS);
    let tickets: Vec<String> = here.map(|signed| signed.text).collect();
    let over: Vec<String> = list::over(site, now).ok()?.iter().map(|id| hex(id)).collect();
    Some(json!({"v": 1, "keys": text, "over": over, "tickets": tickets}).to_string().into_bytes())
}

/// A short digest of what [`export`] gives, so that a server asks only when there is something new. The signature of the list is left out: two
/// of the same list differ.
#[must_use]
pub fn digest(bytes: &[u8]) -> String {
    let Some(Parts { text, over, mut tickets }) = parts(bytes) else { return String::new() };
    tickets.sort();
    let mut all = list::unsigned(&text).as_bytes().to_vec();
    all.extend(over.iter().flatten());
    for ticket in tickets {
        all.extend_from_slice(&blake3_256(ticket.as_bytes()));
    }
    hex(&blake3_256(&all)[..16])
}

/// What a server hands over.
struct Parts {
    /// The signed list.
    text: String,
    /// The keys of the list that the server saw stopped, in the order of the list.
    over: Vec<[u8; 32]>,
    tickets: Vec<String>,
}

fn parts(bytes: &[u8]) -> Option<Parts> {
    if bytes.len() as u64 > MOST_BYTES {
        return None;
    }
    let value: Value = serde_json::from_slice(bytes).ok()?;
    let tickets = value.get("tickets")?.as_array().filter(|list| list.len() <= MOST_TICKETS)?.iter().filter_map(|text| text.as_str().map(str::to_string)).collect();
    let over = value.get("over")?.as_array().filter(|list| list.len() <= list::MAX_KEYS)?.iter().map(|id| unhex::<32>(id.as_str()?)).collect::<Option<Vec<_>>>()?;
    (value.get("v")?.as_u64() == Some(1)).then_some(())?;
    Some(Parts { text: value.get("keys")?.as_str()?.to_string(), over, tickets })
}

/// Takes the list of another server when it is newer, and the keys that it saw stopped, and gives the tickets that came with it: whether this server wants one is asked before its
/// package is fetched ([`wants`]). The lines are for the log.
///
/// # Errors
///
/// A failure for bytes that are not from [`export`], and a list that is refused and not only older.
pub fn take(proxy: &Store, host: &str, bytes: &[u8], limits: &Limits, now: u64) -> Result<(Vec<String>, Vec<Signed>), Failure> {
    let bad = || Failure::config("deploy-share", "what the other server handed over is not readable");
    let Parts { text, over, tickets } = parts(bytes).ok_or_else(bad)?;
    let site = proxy.site(host)?;
    let mut lines = Vec::new();
    if list::held_text(&site)?.is_none_or(|ours| list::unsigned(&ours) != list::unsigned(&text)) {
        // Which site the list is for is checked before it is kept: this server may have the other one too.
        let named = list::Keys::parse_body(list::unsigned(&text)).map_err(|_| bad())?.site;
        if named != host {
            return Err(bad());
        }
        match list::accept(proxy, &text, now) {
            Ok(taken) if taken.new => {
                lines.push(taken.line());
                lines.extend(take::settle(&site, limits, now));
            }
            Ok(_) => {}
            // The other one is behind: it takes ours in its own round.
            Err(failure) if failure.code == "deploy-older" => {}
            Err(failure) => return Err(failure),
        }
    }
    // A list that was signed on a computer that did not know of a stop has the key again: the server that knows of it says so.
    let stopped = list::stop_too(&site, &over, now)?;
    if !stopped.is_empty() {
        lines.push(format!("deploy keys of {host}: {} stopped, the other server says", stopped.join(", ")));
        lines.extend(take::settle(&site, limits, now));
    }
    let mut tickets: Vec<Signed> = tickets.iter().filter_map(|text| ticket::read(text).ok()).filter(|signed| signed.ticket.site == host).collect();
    // The oldest first, as they came to the other server.
    tickets.sort_by_key(|signed| signed.ticket.issued);
    Ok((lines, tickets))
}

/// Whether this server wants the version of `signed` from another server now.
///
/// # Errors
///
/// A damaged file of the site (78), an IO failure (74).
pub fn wants(site: &Store, signed: &Signed, now: u64) -> Result<bool, Failure> {
    let Some(keys) = list::held(site, now)? else { return Ok(false) };
    let ticket = &signed.ticket;
    let Ok(key) = take::key_of(&keys, signed) else { return Ok(false) };
    // A version that was live here once does not come back from another server, and one server does not use up the numbers of the others.
    let top = site.floor()?.max(site.current()?.and_then(|dir| Live::read(&dir).ok()).map_or(0, |live| live.version));
    let of_now = match ticket.what {
        Do::Look | Do::Setup => false,
        Do::Preview => ticket.link.as_ref().is_some_and(|link| link.until > now),
        Do::Ask | Do::Live => ticket.version > top,
    };
    let in_time = ticket.issued <= now.saturating_add(MAX_SKEW_SECONDS) && now <= key.until.saturating_add(LATE_SECONDS);
    let in_reach = ticket.version <= take::next_version(site)?.saturating_add(SHARED_ROOM);
    let have = take::tickets(site).iter().any(|other| other.text == signed.text) || take::dealt_with(site, now).contains(&signed.file_name());
    Ok(of_now && in_time && in_reach && !have && signed.holds())
}

/// Whether the package of `signed`, which [`wants`] wants, fits on the disk. One that does not is asked for again in an hour.
///
/// # Errors
///
/// [`super::room::NO_ROOM`], an IO failure (74).
pub fn fits(site: &Store, signed: &Signed, limits: &Limits, now: u64) -> Result<(), Failure> {
    super::room::check(site, signed.ticket.bytes, limits).or_else(|refused| {
        take::deal_with(site, signed, now)?;
        Err(refused)
    })
}

/// The file with the package of the build `root`, when a ticket for it is here.
#[must_use]
pub fn package(site: &Store, asker: &str, root: &[u8; 32], now: u64) -> Option<PathBuf> {
    let keys = list::held(site, now).ok()??;
    if !is_for(&keys, site, asker) || !take::tickets(site).iter().any(|signed| signed.ticket.build == *root) {
        return None;
    }
    Some(site.version_dir(root)?.join(SIGNED_FILE)).filter(|path| path.is_file())
}

/// Takes the package in `file` that another server gave for `signed` ([`take`] said that it is wanted). The file is gone after it.
///
/// # Errors
///
/// As [`take::take_in`].
pub fn take_package(site: &Store, file: &Path, signed: &Signed, limits: &Limits, now: u64) -> Result<String, Failure> {
    if !site.root().is_dir() {
        return Err(Failure::new(exit::REFUSED, "site-gone", "the site was taken away while the file was on its way"));
    }
    let done = site.ensure().and_then(|()| take::deal_with(site, signed, now)).and_then(|_| take::take_in(site, limits, now, file, signed));
    // drop: what stays there is taken away with the packages of uploads that did not end
    let _ = std::fs::remove_file(file);
    let version = signed.ticket.version;
    done.map(|done| match done {
        Done::Live => format!("version {version} is live"),
        Done::Preview => format!("version {version} is a preview"),
        Done::Waits => format!("version {version} waits for a person"),
        Done::Same => format!("version {version} is live already"),
    })
}

#[cfg(all(test, unix))]
#[path = "share_test.rs"]
mod tests;
