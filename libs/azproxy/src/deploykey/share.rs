//! How the servers of a site keep the same deploy keys and the same versions of them. A server gives what it holds to the servers that the
//! signed list names, and to no other one: the list, and the tickets of the versions that are here. The way between them is the one of
//! [`crate::catchup`], sealed to the server that asked.
//!
//! The list is signed by the owner and a ticket by its key, and the package names the ticket's build, so a server that was taken over can hold
//! something back and never make something up. What it hands over is checked here as at the door, except for the age of the ticket.

use azdrive_cli::tools::exit::{self, Failure};
use azlin_sdt::text::hex;
use azul_crypto::hash::blake3_256;
use serde_json::{json, Value};

use super::{
    list,
    take::{self, Done},
    ticket::{self, Do, Signed},
};
use crate::{limits::Limits, records::MAX_SKEW_SECONDS, site::Live, store::Store};

/// The most tickets that a server hands over or takes: the open previews, what waits and what is live.
pub const MOST_TICKETS: usize = 16;
/// How far the number of a version from another server may be above the next one here: a server that was off for weeks has many to catch up on.
const SHARED_ROOM: u64 = 100_000;
/// How long after the end of a key its versions are still taken from another server: a week, for one that was off.
const LATE_SECONDS: u64 = 7 * 86_400;
/// The most bytes of what a server hands over.
pub const MOST_BYTES: u64 = (list::MAX_BYTES + MOST_TICKETS * (ticket::MAX_BYTES + 64)) as u64 * 2;

/// What this server holds for the server with the fingerprint `asker`: the list and the tickets. `None` when there is no list that names it.
#[must_use]
pub fn export(site: &Store, asker: &str, now: u64) -> Option<Vec<u8>> {
    let keys = list::held(site, now).ok()??;
    if !keys.servers.iter().any(|server| server == asker) {
        return None;
    }
    let text = list::held_text(site).ok()??;
    let here = take::tickets(site).into_iter().filter(|signed| site.version_dir(&signed.ticket.build).is_some()).take(MOST_TICKETS);
    let tickets: Vec<String> = here.map(|signed| signed.text).collect();
    Some(json!({"v": 1, "keys": text, "tickets": tickets}).to_string().into_bytes())
}

/// A short digest of what [`export`] gives, so that a server asks only when there is something new. The signature of the list is left out: two
/// of the same list differ.
#[must_use]
pub fn digest(bytes: &[u8]) -> String {
    let Some((text, mut tickets)) = parts(bytes) else { return String::new() };
    tickets.sort();
    let mut all = list::unsigned(&text).as_bytes().to_vec();
    for ticket in tickets {
        all.extend_from_slice(&blake3_256(ticket.as_bytes()));
    }
    hex(&blake3_256(&all)[..16])
}

fn parts(bytes: &[u8]) -> Option<(String, Vec<String>)> {
    if bytes.len() as u64 > MOST_BYTES {
        return None;
    }
    let value: Value = serde_json::from_slice(bytes).ok()?;
    let tickets = value.get("tickets")?.as_array().filter(|list| list.len() <= MOST_TICKETS)?.iter().filter_map(|text| text.as_str().map(str::to_string)).collect();
    (value.get("v")?.as_u64() == Some(1)).then_some(())?;
    Some((value.get("keys")?.as_str()?.to_string(), tickets))
}

/// Takes the list of another server when it is newer, and gives the tickets that came with it: whether this server wants one is asked before its
/// package is fetched ([`wants`]). The lines are for the log.
///
/// # Errors
///
/// A failure for bytes that are not from [`export`], and a list that is refused and not only older.
pub fn take(proxy: &Store, host: &str, bytes: &[u8], limits: &Limits, now: u64) -> Result<(Vec<String>, Vec<Signed>), Failure> {
    let bad = || Failure::config("deploy-share", "what the other server handed over is not readable");
    let (text, tickets) = parts(bytes).ok_or_else(bad)?;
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
        Do::Look => false,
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

/// The package of the build `root`, when a ticket for it is here.
#[must_use]
pub fn package(site: &Store, asker: &str, root: &[u8; 32], now: u64) -> Option<Vec<u8>> {
    let keys = list::held(site, now).ok()??;
    if !keys.servers.iter().any(|server| server == asker) || !take::tickets(site).iter().any(|signed| signed.ticket.build == *root) {
        return None;
    }
    let path = site.version_dir(root)?.join(crate::catchup::SIGNED_FILE);
    if std::fs::metadata(&path).ok()?.len() > crate::catchup::MOST_FILE_BYTES {
        return None;
    }
    std::fs::read(path).ok()
}

/// Takes the package that another server gave for `signed` ([`take`] said that it is wanted).
///
/// # Errors
///
/// As [`take::take_in`].
pub fn take_package(site: &Store, bytes: &[u8], signed: &Signed, limits: &Limits, now: u64) -> Result<String, Failure> {
    if !site.root().is_dir() {
        return Err(Failure::new(exit::REFUSED, "site-gone", "the site was taken away while the file was on its way"));
    }
    site.ensure()?;
    take::deal_with(site, signed, now)?;
    let path = site.incoming_dir().join(format!("shared-{}.sdt", hex(&signed.ticket.nonce)));
    azdrive_cli::tools::perm::write_file(&path, bytes, 0o600, true)?;
    let done = take::take_in(site, limits, now, &path, signed);
    let _ = std::fs::remove_file(&path);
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
