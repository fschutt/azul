//! The certificate of a site goes from a server that has it to the others of the network, so that a new server shows the lock at once, and a
//! renewal on one server is one on all. The way between the servers is a link of the network ([`crate::peers`]).
//!
//! * Only for a site that the owner put on the network by a signed text ([`crate::netsite`]), and only to servers of its signed list. These
//!   servers all serve the site, so each of them needs the key of the certificate.
//! * A server says in its list of live versions which certificate it shows and when that one ends. The others ask for it when they have none,
//!   or one that ends within [`SOON`] and earlier. A certificate that was exchanged before its time, because its key got out, is not put back by a
//!   server that was off meanwhile. One whose key a server has that was taken out of the network gives way at once ([`crate::cert_out`]), and never takes the place
//!   of another one, however soon that one ends.
//! * A server that a stranger took over could hand out a certificate that no browser trusts and that ends in ten years. So where browsers trust
//!   the one that is here, they must trust the other one too; one of a company's own authority gives way only to one of the same authority; and
//!   one that is its own issuer never takes the place of any.
//! * The answer comes over a link on which the other server has proved the key that the owner's list names for it. So somebody on the way between two servers
//!   can neither read it nor give a certificate or an account of his own.
//! * A site that is kept by ACME brings its settings and the thumbprint of the account of the network, so that a new server answers the authority as the others
//!   do. It takes the certificate of the server that orders ([`crate::orderer`]) and asks the authority by itself only when that one fails. For that it needs the key
//!   of the account, and this one comes from the computer of the owner alone ([`crate::acme_change`]): a server with an old list still takes one that was taken out
//!   for a member, and would hand it the key. The token of a DNS company never travels either: a new server then takes the certificate and orders none.

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use azlin_sdt::text::{hex, unhex};
use rustls::RootCertStore;
use serde_json::{json, Value};
use zeroize::Zeroizing;

use crate::{
    acme::AccountName,
    acme_site::{self, Origin, Settings, Way},
    cert_out,
    certs::{self, CertStatus, State},
    limits::Limits,
    netsite,
    serverlist::{Member, ServerList},
    store::Store,
    tls::{self, Loaded, Policy},
};

/// The seconds before its end in which a certificate gives way to one that ends later.
pub const SOON: u64 = 30 * 86_400;

/// The most bytes that a server hands over or takes: a bundle and the settings, with room for the way JSON writes line breaks.
#[must_use]
pub fn most_bytes(limits: &Limits) -> u64 {
    (certs::bundle_cap(limits) as u64).saturating_mul(2).saturating_add(64 * 1024)
}

/// Whether the certificate of `host` is one of the network of `list`: the owner put the site on it.
fn of_network(proxy: &Store, host: &str, list: &ServerList) -> bool {
    matches!(netsite::held_in(proxy, list, host), Ok(Some(text)) if !text.gone)
}

/// The certificate that this server shows for a site: its digest, and when it ends. `None` for the self-signed one of this server, for one
/// that comes from another site here which is kept by ACME (the other servers have that site too, and share it out themselves), and while the
/// file holds another one than the one in use.
fn shown(site: &Store, limits: &Limits) -> Option<(String, u64)> {
    let status = CertStatus::load(site).ok()??;
    if status.state != State::Serving || acme_site::provider_of(site, limits).is_some_and(|(_, provider)| Settings::load(&provider).is_ok_and(|settings| settings.way == Way::Http)) {
        return None;
    }
    Some((hex(&status.sha256?), status.not_after))
}

/// The line `cert HOST DIGEST END` for the list of what this server has live, when it hands out the certificate of `host`. A server that does
/// not know it reads no version in such a line and goes on.
#[must_use]
pub fn line(proxy: &Store, host: &str, list: &ServerList, limits: &Limits) -> Option<String> {
    if !of_network(proxy, host, list) {
        return None;
    }
    let (digest, end) = shown(&proxy.site(host).ok()?, limits)?;
    Some(format!("cert {host} {digest} {end}\n"))
}

/// The lines `out HOST DIGEST`, one for each certificate of the site whose key a server has that was taken out of the network, until that certificate ends. The others
/// may show it, and some of them may not have heard of it: the new certificate that one with an old list handed to the server that went.
///
/// Example: this server has another certificate since yesterday. One that was off since the day before still shows the old one, and hears here that it is out.
#[must_use]
pub fn out_lines(proxy: &Store, host: &str, list: &ServerList, now: u64) -> Vec<String> {
    if !of_network(proxy, host, list) {
        return Vec::new();
    }
    let Ok(site) = proxy.site(host) else { return Vec::new() };
    cert_out::told_out(&site, now).iter().map(|leaf| format!("out {host} {}\n", hex(leaf))).collect()
}

/// Reads such a line.
#[must_use]
pub fn read_out_line(line: &str) -> Option<(&str, [u8; 32])> {
    let (host, digest) = line.strip_prefix("out ")?.split_once(' ')?;
    Some((host, unhex::<32>(digest)?))
}

/// Reads the line of [`line`].
#[must_use]
pub fn read_line(line: &str) -> Option<(&str, &str, u64)> {
    let mut words = line.strip_prefix("cert ")?.split(' ');
    let (host, digest, end) = (words.next()?, words.next()?, words.next()?.parse().ok()?);
    words.next().is_none().then_some((host, digest, end))
}

/// Whether this server asks for a certificate of that digest and end: it serves HTTPS, and has none that a person or an authority gave, or one
/// that ends soon and earlier. In place of one that is here it asks for none whose key a server has that went.
#[must_use]
pub fn wants(proxy: &Store, host: &str, list: &ServerList, digest: &str, end: u64, now: u64) -> bool {
    if end <= now || !of_network(proxy, host, list) {
        return false;
    }
    let Ok(site) = proxy.site(host) else { return false };
    // No such file: HTTPS is off here, or the site is so new that its first look is still to come.
    let Ok(Some(status)) = CertStatus::load(&site) else { return false };
    match (status.state, status.sha256) {
        (State::None | State::SelfSigned, _) | (_, None) => true,
        (State::Serving | State::Kept, Some(ours)) => {
            let theirs = unhex::<32>(digest);
            let is_later = end > status.not_after && status.not_after <= now.saturating_add(SOON) && !theirs.is_some_and(|theirs| cert_out::is_out(&site, &theirs));
            hex(&ours) != digest && (is_later || is_better(&site, &ours, theirs))
        }
    }
}

/// Whether a server that went has the key of `ours`, and not of `theirs` as far as this server knows ([`crate::cert_out`]).
fn is_better(site: &Store, ours: &[u8; 32], theirs: Option<[u8; 32]>) -> bool {
    theirs.is_some_and(|theirs| theirs != *ours && cert_out::is_out(site, ours) && !cert_out::is_out(site, &theirs))
}

/// The certificate of `host` with its key, and what a server needs to answer the authority. `None` when this server hands none out. `own` is
/// this server in the list of the network: it orders the certificate when no other one does.
#[must_use]
pub fn export(proxy: &Store, host: &str, list: &ServerList, own: Option<&Member>, limits: &Limits, now: u64) -> Option<Zeroizing<Vec<u8>>> {
    if !of_network(proxy, host, list) {
        return None;
    }
    let site = proxy.site(host).ok()?;
    shown(&site, limits)?;
    let bundle = Zeroizing::new(perm::read_capped(&site.bundle_file(), certs::bundle_cap(limits) as u64).ok()?);
    certs::check(&bundle, limits, Policy::Hybrid, now, Some(host)).ok()?;
    let authority = Settings::load(&site).ok().filter(|settings| settings.way == Way::Http).and_then(|settings| {
        let orderer = acme_site::orderer_of_site(&site).or_else(|| own.map(|member| member.name.clone()))?;
        // The account of this network and no other one: the servers of another one prove other websites with it.
        let account = AccountName::of(&list.id(), &settings.directory).ok().filter(|own| acme_site::account_of_site(&site).is_ok_and(|kept| kept == *own))?;
        Some(json!({"settings": settings.to_text(), "orderer": orderer, "thumbprint": Store::read_text(&proxy.acme_thumbprint_file(&account)).ok()?.trim()}))
    });
    Some(Zeroizing::new(json!({"v": 1, "bundle": std::str::from_utf8(&bundle).ok()?, "acme": authority}).to_string().into_bytes()))
}

/// Whether browsers trust `theirs` for `host`, or nobody but its own issuer vouches for the one that is here and the same issuer signed `theirs`:
/// a company's own authority stays one.
fn as_good(ours: &Loaded, theirs: &Loaded, host: &str, now: u64) -> bool {
    let by = |loaded: &Loaded, roots| crate::certlook::trusted(&loaded.key.cert, host, roots, now);
    if by(theirs, crate::certlook::browser_roots()) {
        return true;
    }
    let mut own = RootCertStore::empty();
    for issuer in ours.key.cert.iter().skip(1) {
        // drop: a certificate that cannot be an issuer signs no other one, so leaving it out makes `theirs` trusted less, never more
        let _ = own.add(issuer.clone());
    }
    !own.is_empty() && !by(ours, crate::certlook::browser_roots()) && by(theirs, own)
}

/// What became of a certificate that a server of the network handed over.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Shared {
    /// It is the one of the site now, with the line for the log.
    Taken(String),
    /// The one that is here is the same, ends as late, or does not end soon, or a server that went has the key of the other one.
    OursIsAsGood,
}

/// What became of the settings of the authority that came with a certificate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
enum Joined {
    /// The site is under the authority here too, with a hold on the first order.
    Now,
    /// The other server has the site under no authority.
    NothingToJoin,
}

/// Takes what a server of the network handed over for `host`.
///
/// # Errors
///
/// A failure when the certificate that is here cannot be read: what it is worth is not known then. A refusal (2) for bytes that are not from [`export`], a certificate that does not name the host or has run out, one that is its own issuer
/// where the site has another, and one that browsers do not trust where they trust ours; an IO failure (74).
pub fn take(proxy: &Store, host: &str, list: &ServerList, bytes: &[u8], limits: &Limits, now: u64) -> Result<Shared, Failure> {
    let refused = |why: &str| Failure::new(exit::REFUSED, "certificate-share", why.to_string());
    if !of_network(proxy, host, list) {
        return Err(refused("the owner did not put this site on the network"));
    }
    let value: Value = serde_json::from_slice(bytes).map_err(|_| refused("the answer cannot be read"))?;
    let bundle = value.get("bundle").and_then(Value::as_str).filter(|_| value.get("v").and_then(Value::as_u64) == Some(1)).ok_or_else(|| refused("the answer cannot be read"))?.as_bytes();
    let theirs = certs::check(bundle, limits, Policy::Hybrid, now, Some(host))?;
    let site = proxy.site(host)?;
    let ours = held(&site, host, limits, now)?;
    if let Some(ours) = &ours {
        let is_later = ours.facts.not_after < theirs.facts.not_after && ours.facts.not_after <= now.saturating_add(SOON) && !cert_out::is_out(&site, &theirs.leaf_sha256);
        if ours.leaf_sha256 == theirs.leaf_sha256 || !(is_later || is_better(&site, &ours.leaf_sha256, Some(theirs.leaf_sha256))) {
            return Ok(Shared::OursIsAsGood);
        }
        if theirs.facts.self_issued || !as_good(ours, &theirs, host, now) {
            return Err(refused("browsers do not trust it as they trust the one that is here"));
        }
    }
    if theirs.facts.self_issued && (site.acme_file().is_file() || value["acme"].is_object()) {
        return Err(certs::on_acme(host));
    }
    // Only with the first certificate: a site that was taken off the authority does not come back to it by a server that did not hear of that.
    let joined = if ours.is_none() && !site.acme_file().is_file() { join_authority(&site, &theirs, &list.id(), &value["acme"], now)? } else { Joined::NothingToJoin };
    let (chain, key) = certs::split_bundle(bundle, limits)?;
    perm::make_private_dir(&site.tls_dir())?;
    remove_if_there(&Origin::file(&site))?;
    perm::write_file(&site.bundle_file(), &certs::join_bundle(&chain, &key), 0o600, true)?;
    match joined {
        // The certificate is here, so the hold on the first order ends.
        Joined::Now => remove_if_there(&site.acme_hold_file())?,
        Joined::NothingToJoin => {}
    }
    Ok(Shared::Taken(format!("{host}: certificate {} taken ({} days left)", &hex(&theirs.leaf_sha256)[..16], theirs.days_left(now))))
}

/// The certificate that is here; `None` when there is none, or one that has ended.
fn held(site: &Store, host: &str, limits: &Limits, now: u64) -> Result<Option<Loaded>, Failure> {
    let path = site.bundle_file();
    if matches!(std::fs::symlink_metadata(&path), Err(error) if error.kind() == std::io::ErrorKind::NotFound) {
        return Ok(None);
    }
    let bytes = Zeroizing::new(perm::read_capped(&path, certs::bundle_cap(limits) as u64)?);
    match certs::check(&bytes, limits, Policy::Hybrid, now, Some(host)) {
        Ok(ours) => Ok(Some(ours)),
        Err(failure) if failure.code == "certificate-expired" => Ok(None),
        Err(failure) => Err(failure),
    }
}

fn remove_if_there(path: &std::path::Path) -> Result<(), Failure> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(Failure::io(&path.display().to_string(), &error)),
        Ok(()) | Err(_) => Ok(()),
    }
}

/// Puts the site under the authority as it is on the server that answered. The certificate must name the names of the settings, so that this server never orders a
/// certificate for a name that the settings do not have.
///
/// The settings are written before the certificate, with a hold on the first order, so that a server that ends in between does not have one
/// without the other for good: it has no certificate then, and asks again.
fn join_authority(site: &Store, theirs: &Loaded, network_id: &str, acme: &Value, now: u64) -> Result<Joined, Failure> {
    let part = |name: &str| acme.get(name).and_then(Value::as_str);
    let (Some(settings), Some(orderer), Some(thumbprint)) = (part("settings"), part("orderer"), part("thumbprint")) else { return Ok(Joined::NothingToJoin) };
    let bad = |what: &str| Failure::new(exit::REFUSED, "certificate-share", format!("the settings of the authority that came with it are not right: {what}"));
    let settings = Settings::parse(settings).map_err(|failure| bad(&failure.message))?;
    if settings.way != Way::Http || !crate::acme_change::is_thumbprint(thumbprint) || !settings.names.iter().all(|name| tls::names_host(&theirs.facts.names, name)) {
        return Err(bad("they do not go together"));
    }
    if orderer.is_empty() || orderer.len() > 64 || !orderer.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')) {
        return Err(bad("the name of the server that orders"));
    }
    // One account for each network, under the name that this server gives it. A thumbprint that is here came with the key from the owner, and stays: the server
    // that answered may have the one of before.
    let name = AccountName::of(network_id, &settings.directory)?;
    match Store::read_text(&site.acme_thumbprint_file(&name)) {
        Ok(_) => {}
        Err(failure) if failure.code == "file-missing" => acme_site::keep_thumbprint(site, &name, thumbprint)?,
        // Which account is here is not known then, and its key is never written over.
        Err(failure) => return Err(failure),
    }
    acme_site::use_account(site, &name)?;
    // The settings last: with them alone this server would order by itself.
    perm::make_private_dir(&site.state_dir())?;
    perm::write_file(&site.acme_hold_file(), format!("{now}\n").as_bytes(), 0o600, true)?;
    perm::write_file(&site.acme_orderer_file(), format!("{orderer}\n").as_bytes(), 0o600, true)?;
    perm::write_file(&site.acme_file(), settings.to_text().as_bytes(), 0o600, true)?;
    Ok(Joined::Now)
}

#[cfg(test)]
#[path = "certshare_test.rs"]
mod tests;
