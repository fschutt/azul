//! The certificate of a site goes from a server that has it to the others of the network, so that a new server shows the lock at once, and a
//! renewal on one server is one on all. The way between the servers is the one of [`crate::catchup`]: the answer is sealed to the key of the
//! server that asked.
//!
//! * Only for a site that the owner put on the network by a signed text ([`crate::netsite`]), and only to servers of its signed list. These
//!   servers all serve the site, so each of them needs the key of the certificate.
//! * A server says in its list of live versions which certificate it shows and when that one ends. The others ask for it when they have none,
//!   or one that ends within [`SOON`] and earlier. A certificate that was exchanged before its time, because its key got out, is not put back by a
//!   server that was off meanwhile.
//! * A server that a stranger took over could hand out a certificate that no browser trusts and that ends in ten years. So where browsers trust
//!   the one that is here, they must trust the other one too; one of a company's own authority gives way only to one of the same authority; and
//!   one that is its own issuer never takes the place of any.
//! * The seal says who may read an answer, not who made it. So the server that answers signs it, for this question, with the key that the owner's
//!   list names for it ([`signed`], [`opened`]): somebody on the way between two servers can give neither a certificate nor an account.
//! * A site that is kept by ACME brings its settings and the account of the network, so that a new server answers the authority as the others
//!   do. It takes the certificate of the server that orders ([`crate::orderer`]) and asks the authority by itself only when that one fails. The
//!   token of a DNS company never travels: a new server then takes the certificate and orders none.

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use azlin_sdt::text::{hex, unhex_vec};
use azul_crypto::{
    hash::blake3_256,
    sig::{self, SigSet, VerifyKeys},
    Rng,
};
use rustls::RootCertStore;
use serde_json::{json, Value};
use zeroize::Zeroizing;

use crate::{
    acme::AccountName,
    acme_site::{self, Origin, Settings, Way},
    certs::{self, CertStatus, State},
    limits::Limits,
    netsite,
    proxylist::Member,
    store::Store,
    tls::{self, Loaded, Policy},
};

/// The seconds before its end in which a certificate gives way to one that ends later.
pub const SOON: u64 = 30 * 86_400;

/// The most bytes that a server hands over or takes: a bundle and the settings, with room for the way JSON writes line breaks, and the signature.
#[must_use]
pub fn most_bytes(limits: &Limits) -> u64 {
    (certs::bundle_cap(limits) as u64).saturating_mul(2).saturating_add(64 * 1024 + MOST_HEAD as u64)
}

/// The domain of the signature of an answer.
const DOMAIN: &str = "azproxy-certificate-share-1";
/// The most bytes of the first line of an answer: a public key, a time and a signature.
const MOST_HEAD: usize = 64 * 1024;
/// How old an answer may be, and how far two clocks may differ.
const ANSWER_SECONDS: u64 = 86_400;

/// What a server signs: the question, who asked it, when it was answered, and the answer.
fn message(network: &str, host: &str, asker: &[u8], at: u64, answer: &[u8]) -> Vec<u8> {
    format!("{network}\n{host}\n{}\n{at}\n{}\n", hex(&blake3_256(asker)), hex(&blake3_256(answer))).into_bytes()
}

/// The answer with a first line that proves who made it. `asker` is the public key of the server that asked.
///
/// # Errors
///
/// The failures of the key for the links, and of the signature.
pub fn signed(proxy: &Store, network: &str, host: &str, asker: &[u8], answer: &[u8], rng: &mut dyn Rng, now: u64) -> Result<Zeroizing<Vec<u8>>, Failure> {
    let keys = proxy.link_key()?;
    let set = sig::sign(&azul_crypto::Policy::strongest().at(now), &keys, DOMAIN, &message(network, host, asker, now, answer), rng).map_err(|error| Failure::new(exit::FAILED, "certificate-share", format!("the answer could not be signed: {error:?}")))?;
    let head = json!({"by": hex(&keys.verify_keys().to_bytes()), "at": now, "sig": hex(&set.to_bytes())}).to_string();
    Ok(Zeroizing::new([head.as_bytes(), b"\n", answer].concat()))
}

/// The answer, when the server `by` of the signed list made it for this question of this server.
///
/// # Errors
///
/// A refusal (2) for one that another made, one for another question, and one that is older than a day.
pub fn opened<'a>(bytes: &'a [u8], by: &azlin_mesh::Id, network: &str, host: &str, asker: &[u8], now: u64) -> Result<&'a [u8], Failure> {
    let refused = |why: &str| Failure::new(exit::REFUSED, "certificate-share", why.to_string());
    let bad = || refused("the answer cannot be read");
    let at = bytes.iter().take(MOST_HEAD).position(|byte| *byte == b'\n').ok_or_else(bad)?;
    let (head, answer) = (&bytes[..at], &bytes[at + 1..]);
    let head: Value = serde_json::from_slice(head).map_err(|_| bad())?;
    let part = |name: &str| head.get(name).and_then(Value::as_str).and_then(unhex_vec).ok_or_else(bad);
    let (key, signature, made) = (part("by")?, part("sig")?, head.get("at").and_then(Value::as_u64).ok_or_else(bad)?);
    let policy = azul_crypto::Policy::strongest().at(now);
    let key = VerifyKeys::from_bytes(azlin_mesh::SUITE, &key).map_err(|_| bad())?;
    let set = SigSet::from_bytes(&signature, &policy.limits).map_err(|_| bad())?;
    if azlin_mesh::Id::of(&key) != *by || set.suite != key.suite || !sig::verify(&policy, &key, DOMAIN, &message(network, host, asker, made, answer), &set).is_verified() {
        return Err(refused("the server that the list names did not make this answer"));
    }
    if made.abs_diff(now) > ANSWER_SECONDS {
        return Err(refused("the answer is older than a day, or a clock is wrong by more than that"));
    }
    Ok(answer)
}

/// Whether the certificate of `host` is one of the network `network`: the owner put the site on it.
fn of_network(proxy: &Store, host: &str, network: &str) -> bool {
    matches!(netsite::held(proxy.root(), network, host), Ok(Some(text)) if !text.gone)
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
pub fn line(proxy: &Store, host: &str, network: &str, limits: &Limits) -> Option<String> {
    if !of_network(proxy, host, network) {
        return None;
    }
    let (digest, end) = shown(&proxy.site(host).ok()?, limits)?;
    Some(format!("cert {host} {digest} {end}\n"))
}

/// Reads such a line.
#[must_use]
pub fn read_line(line: &str) -> Option<(&str, &str, u64)> {
    let mut words = line.strip_prefix("cert ")?.split(' ');
    let (host, digest, end) = (words.next()?, words.next()?, words.next()?.parse().ok()?);
    words.next().is_none().then_some((host, digest, end))
}

/// Whether this server asks for a certificate of that digest and end: it serves HTTPS, and has none that a person or an authority gave, or one
/// that ends soon and earlier.
#[must_use]
pub fn wants(proxy: &Store, host: &str, network: &str, digest: &str, end: u64, now: u64) -> bool {
    if end <= now || !of_network(proxy, host, network) {
        return false;
    }
    let Ok(site) = proxy.site(host) else { return false };
    // No such file: HTTPS is off here, or the site is so new that its first look is still to come.
    let Ok(Some(status)) = CertStatus::load(&site) else { return false };
    match (status.state, status.sha256) {
        (State::None | State::SelfSigned, _) | (_, None) => true,
        (State::Serving | State::Kept, Some(ours)) => hex(&ours) != digest && end > status.not_after && status.not_after <= now.saturating_add(SOON),
    }
}

/// The certificate of `host` with its key, and what a server needs to answer the authority. `None` when this server hands none out. `own` is
/// this server in the list of the network: it orders the certificate when no other one does.
#[must_use]
pub fn export(proxy: &Store, host: &str, network: &str, own: Option<&Member>, limits: &Limits, now: u64) -> Option<Zeroizing<Vec<u8>>> {
    if !of_network(proxy, host, network) {
        return None;
    }
    let site = proxy.site(host).ok()?;
    shown(&site, limits)?;
    let bundle = Zeroizing::new(perm::read_capped(&site.bundle_file(), certs::bundle_cap(limits) as u64).ok()?);
    certs::check(&bundle, limits, Policy::Hybrid, now, Some(host)).ok()?;
    let text = |path: &std::path::Path| Store::read_text(path).ok().map(Zeroizing::new);
    let authority = Settings::load(&site).ok().filter(|settings| settings.way == Way::Http).and_then(|settings| {
        let orderer = acme_site::orderer_of_site(&site).or_else(|| own.map(|member| member.name.clone()))?;
        // The account of this network and no other one: with the key of another one, its servers would get certificates for websites that are
        // not theirs.
        let account = AccountName::of(network, &settings.directory).ok().filter(|own| acme_site::account_of_site(&site).is_ok_and(|kept| kept == *own))?;
        Some(json!({"settings": settings.to_text(), "orderer": orderer, "account": text(&proxy.acme_account_file(&account))?.as_str(), "thumbprint": text(&proxy.acme_thumbprint_file(&account))?.as_str()}))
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
    /// The one that is here is the same, ends as late, or does not end soon.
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
    /// This server has another account of this network at the authority: only the certificate is taken.
    OtherAccount,
}

/// Takes what a server of the network handed over for `host`; who made it was checked by [`opened`].
///
/// # Errors
///
/// A failure when the certificate that is here cannot be read: what it is worth is not known then. A refusal (2) for bytes that are not from [`export`], a certificate that does not name the host or has run out, one that is its own issuer
/// where the site has another, and one that browsers do not trust where they trust ours; an IO failure (74).
pub fn take(proxy: &Store, host: &str, network: &str, bytes: &[u8], limits: &Limits, now: u64) -> Result<Shared, Failure> {
    let refused = |why: &str| Failure::new(exit::REFUSED, "certificate-share", why.to_string());
    if !of_network(proxy, host, network) {
        return Err(refused("the owner did not put this site on the network"));
    }
    let value: Value = serde_json::from_slice(bytes).map_err(|_| refused("the answer cannot be read"))?;
    let bundle = value.get("bundle").and_then(Value::as_str).filter(|_| value.get("v").and_then(Value::as_u64) == Some(1)).ok_or_else(|| refused("the answer cannot be read"))?.as_bytes();
    let theirs = certs::check(bundle, limits, Policy::Hybrid, now, Some(host))?;
    let site = proxy.site(host)?;
    let ours = held(&site, host, limits, now)?;
    if let Some(ours) = &ours {
        if ours.leaf_sha256 == theirs.leaf_sha256 || ours.facts.not_after >= theirs.facts.not_after || ours.facts.not_after > now.saturating_add(SOON) {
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
    let joined = if ours.is_none() && !site.acme_file().is_file() { join_authority(&site, &theirs, network, &value["acme"], now)? } else { Joined::NothingToJoin };
    let (chain, key) = certs::split_bundle(bundle, limits)?;
    perm::make_private_dir(&site.tls_dir())?;
    remove_if_there(&Origin::file(&site))?;
    perm::write_file(&site.bundle_file(), &certs::join_bundle(&chain, &key), 0o600, true)?;
    match joined {
        // The certificate is here, so the hold on the first order ends.
        Joined::Now => remove_if_there(&site.acme_hold_file())?,
        Joined::NothingToJoin | Joined::OtherAccount => {}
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

/// Puts the site under the authority as it is on the server that answered, when this server has no other account. The certificate must name the
/// names of the settings, so that this server never orders a certificate for a name that the settings do not have.
///
/// The settings are written before the certificate, with a hold on the first order, so that a server that ends in between does not have one
/// without the other for good: it has no certificate then, and asks again.
fn join_authority(site: &Store, theirs: &Loaded, network: &str, acme: &Value, now: u64) -> Result<Joined, Failure> {
    let part = |name: &str| acme.get(name).and_then(Value::as_str);
    let (Some(settings), Some(orderer), Some(account), Some(thumbprint)) = (part("settings"), part("orderer"), part("account"), part("thumbprint")) else { return Ok(Joined::NothingToJoin) };
    let bad = |what: &str| Failure::new(exit::REFUSED, "certificate-share", format!("the settings of the authority that came with it are not right: {what}"));
    let settings = Settings::parse(settings).map_err(|failure| bad(&failure.message))?;
    let key = crate::acme::key_from_pem(account, "the account")?;
    if settings.way != Way::Http || crate::acme::thumbprint(&key) != thumbprint.trim() || !settings.names.iter().all(|name| tls::names_host(&theirs.facts.names, name)) {
        return Err(bad("they do not go together"));
    }
    if orderer.is_empty() || orderer.len() > 64 || !orderer.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')) {
        return Err(bad("the name of the server that orders"));
    }
    // One account for each network, under the name that this server gives it: the one that answered cannot put its key in the place of the one
    // of another network. With another one here the certificate serves, and is taken again when the others renew it.
    let name = AccountName::of(network, &settings.directory)?;
    match Store::read_text(&site.acme_thumbprint_file(&name)) {
        Ok(have) if have.trim() != thumbprint.trim() => return Ok(Joined::OtherAccount),
        Ok(_) => {}
        Err(failure) if failure.code == "file-missing" => acme_site::keep_account(site, &name, account, thumbprint.trim())?,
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
