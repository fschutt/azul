//! How the servers of a site keep the same settings, keys, sign-outs and passkeys. Two texts go from one server to another: the access
//! file, which is taken when it is newer and the owner signed it ([`super::access::accept`]), and the journal, whose facts are joined
//! ([`super::journal::Journal::merge`]). A server that was off has everything after one round.
//!
//! The way between the servers is not here: [`export`] gives the bytes and [`take`] takes them. [`crate::peers::shares`]
//! hands them to a server that has proved on its link who it is. The bytes hold the keys of the site and the passwords of its provider and its mail server, so only the servers that
//! the owner named in the signed file get them: to be in a network with a server of the site is not enough.
//!
//! The link says which server hands the bytes over, and any server of the network may say something wrong. The owner signs the settings, and nobody
//! signs the journal, so it comes with a proof under the keys of the site, which its servers have and nobody on the way has. Without the
//! proof somebody between two servers could add a passkey of his own to any person.

use azdrive_cli::tools::exit::Failure;
use azlin_sdt::text::hex;
use azul_crypto::hash::blake3_256;
use serde_json::{json, Value};

use super::{
    access,
    journal::{self, Journal},
    token::{Purpose, Ring},
};
use crate::{records::ForServer, store::Store};

/// The most bytes that a server hands over or takes.
pub const MOST_BYTES: u64 = journal::MOST_BYTES + 512 * 1024;

/// How old a proof may be, and how far two clocks may differ: far less than a removed passkey is remembered, so an old answer that somebody
/// kept brings none back.
const PROOF_SECONDS: u64 = 86_400;

/// What this server holds for the site whose folder is `site`, for the server with the fingerprint `asker` in the network of this one. `None` when it holds
/// nothing or something it cannot read, and when the site is not one of that server there.
#[must_use]
pub fn export(site: &Store, asker: &str, now: u64) -> Option<Vec<u8>> {
    let access = access::held(site, now).ok()??;
    let asker = ForServer { id: asker.to_string(), ..crate::serverlist::here(&site.proxy()).ok()? };
    access.servers.contains(&asker).then(|| given(site, &access, now))?
}

/// As [`export`], for a server that `access`, the settings that this server holds, names: [`crate::mayhave`] has looked.
#[must_use]
pub fn given(site: &Store, access: &access::Access, now: u64) -> Option<Vec<u8>> {
    let text = access::held_text(site).ok()??;
    let visitors = journal::load(site).ok()?.to_text();
    let proof = Ring::new(access).ok()?.seal(Purpose::Share, &json!({"h": hex(&blake3_256(visitors.as_bytes())), "t": now}), now).ok()?;
    Some(json!({"v": 1, "access": text.as_str(), "visitors": visitors, "proof": proof}).to_string().into_bytes())
}

/// The signed text without its signature. Two signatures of the same settings differ, and neither is newer.
fn unsigned(text: &str) -> &str {
    text.rfind("\nsig ").map_or(text, |at| &text[..=at])
}

/// A short digest of what [`export`] gives, so that a peer asks only when there is something new. The signature and the proof are left out:
/// two servers that hold the same would ask each other in every round.
#[must_use]
pub fn digest(bytes: &[u8]) -> String {
    let value: Value = serde_json::from_slice(bytes).unwrap_or_default();
    let part = |name: &str| value.get(name).and_then(Value::as_str).unwrap_or_default();
    hex(&blake3_256(&[blake3_256(unsigned(part("access")).as_bytes()), blake3_256(part("visitors").as_bytes())].concat())[..16])
}

/// Takes what a peer handed over. Returns the lines for the log: nothing when nothing was new. The sign-outs and the passkeys are joined
/// whatever becomes of the settings: a server that cannot take them (the owner has a new control key) still hears who is signed out.
///
/// # Errors
///
/// A failure for bytes that are not from [`export`], settings that are refused, a journal without a good proof, or a disk that does not take
/// them.
pub fn take(proxy: &Store, host: &str, bytes: &[u8], now: u64) -> Result<Vec<String>, Failure> {
    let bad = || Failure::config("access-share", "what the peer handed over is not readable");
    if bytes.len() as u64 > MOST_BYTES {
        return Err(bad());
    }
    let value: Value = serde_json::from_slice(bytes).map_err(|_| bad())?;
    let part = |name: &str| value.get(name).and_then(Value::as_str);
    let (Some(1), Some(text), Some(visitors), Some(proof)) = (value.get("v").and_then(Value::as_u64), part("access"), part("visitors"), part("proof")) else { return Err(bad()) };
    let site = proxy.site(host)?;
    let mut lines = Vec::new();
    // Which site the file says it is for; whether that is true is checked with its signature.
    let named = text.lines().nth(1).and_then(|line| serde_json::from_str::<Value>(line).ok()).and_then(|line| line.get("site").and_then(Value::as_str).map(str::to_string));
    if named.as_deref() != Some(host) {
        return Err(bad());
    }
    let (mut refused, mut behind) = (None, false);
    if access::held_text(&site).ok().flatten().as_ref().is_none_or(|ours| unsigned(ours) != unsigned(text)) {
        match access::accept(proxy, text, access::From::Peer, now) {
            Ok(taken) if taken.new => lines.push(taken.line()),
            Ok(_) => {}
            // The peer is the one that is behind: it takes ours in its own round.
            Err(failure) if failure.code == "access-older" => behind = true,
            Err(failure) => refused = Some(failure),
        }
    }
    // By the keys of the settings that are held here now: the ones of before, or the ones that have just come.
    let proven = access::held(&site, now).ok().flatten().and_then(|held| Ring::new(&held).ok()).and_then(|ring| ring.open(Purpose::Share, proof, now)).is_some_and(|value| {
        value.get("h").and_then(Value::as_str) == Some(hex(&blake3_256(visitors.as_bytes())).as_str()) && value.get("t").and_then(Value::as_u64).is_some_and(|made| made.abs_diff(now) <= PROOF_SECONDS)
    });
    if !proven && behind {
        // Everybody was signed out since, and the keys of before with it.
        return Ok(lines);
    }
    if !proven {
        return Err(refused.unwrap_or_else(|| Failure::config("access-proof", "the sign-outs and passkeys are not from a server of this site, or a clock is wrong by more than a day")));
    }
    if journal::join(&site, &Journal::parse(visitors).map_err(|_| bad())?, now)? {
        lines.push(format!("access of {host}: sign-outs and passkeys of a peer taken"));
    }
    refused.map_or(Ok(lines), Err)
}

#[cfg(test)]
#[path = "share_test.rs"]
mod tests;
