//! The self-signed pair of a site that has no certificate yet: HTTPS answers from the first minute, before the name of the site exists in
//! DNS and before an authority can be asked. A CDN in front of the server that takes any certificate of the origin (Cloudflare in the
//! mode Full) works with it at once; a browser that comes directly warns, because nobody but this server vouches for the pair.
//!
//! The pair is `sites/HOST/tls/self-signed.pem` (mode 0600), made by the first look at the certificate of the site
//! ([`crate::certs::Keeper::look`]) and beside `bundle.pem`, never in its place: `bundle.pem` is there when the site has a certificate
//! that a person or an authority gave it, and every question "has this site a certificate?" stays a question about that file. The first
//! look that finds a `bundle.pem` that serves takes it, without a restart. The key is an ES256 key of its own, new for each pair; the
//! pair lasts [`LIFETIME_DAYS`] and a new one is made [`RENEW_DAYS`] before the end.

use std::path::PathBuf;

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use azul_crypto::{
    compat::{es256_signature_to_der, Es256Key},
    Rng,
};

use crate::{
    acme::{self, der, sequence, spki, OID_COMMON_NAME, OID_ECDSA_SHA256, OID_SUBJECT_ALT_NAME},
    certs,
    der::utc_time,
    limits::Limits,
    store::Store,
    tls::{Loaded, Policy},
};

/// The days a pair is good for: the most that browsers take from any certificate.
pub const LIFETIME_DAYS: u64 = 397;
/// The days before the end at which a new pair is made.
pub const RENEW_DAYS: u64 = 30;
/// How long before now a pair begins, for a visitor whose clock is behind.
const BEGIN_BEFORE: u64 = 86_400;
const DAY: u64 = 86_400;

/// basicConstraints (2.5.29.19).
static OID_BASIC_CONSTRAINTS: [u8; 3] = [0x55, 0x1D, 0x13];
/// keyUsage (2.5.29.15).
static OID_KEY_USAGE: [u8; 3] = [0x55, 0x1D, 0x0F];
/// extKeyUsage (2.5.29.37).
static OID_EXTENDED_KEY_USAGE: [u8; 3] = [0x55, 0x1D, 0x25];
/// id-kp-serverAuth (1.3.6.1.5.5.7.3.1).
static OID_SERVER_AUTH: [u8; 8] = [0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x01];

/// The file of the pair of a site: the certificate, then the key, PEM text.
#[must_use]
pub fn file(site: &Store) -> PathBuf {
    site.tls_dir().join("self-signed.pem")
}

fn extension(oid: &[u8], critical: bool, value: &[u8]) -> Vec<u8> {
    let mut parts = vec![der(0x06, oid)];
    if critical {
        parts.push(der(0x01, &[0xFF]));
    }
    parts.push(der(0x04, value));
    sequence(&parts)
}

/// A certificate (X.509 v3, DER) for `host`, signed with its own key: a server certificate that may sign nothing, good from a day before
/// `now` for [`LIFETIME_DAYS`].
///
/// # Errors
///
/// A failure (1) when the key does not sign, which a valid key does not do, or for a clock past the year 2049.
fn certificate(key: &Es256Key, host: &str, serial: &[u8], now: u64) -> Result<Vec<u8>, Failure> {
    let failed = |what: &str| Failure::new(exit::FAILED, "self-signed", format!("the self-signed pair was not made: {what}"));
    let begin = now.saturating_sub(BEGIN_BEFORE);
    let date = |seconds: u64| utc_time(seconds).map(|text| der(0x17, text.as_bytes())).ok_or_else(|| failed("the clock of this computer is outside the years 1970 to 2049"));
    // A common name has 64 characters at most; the name that counts is the one in the extension.
    let common = if host.len() <= 64 { host } else { "azproxy self-signed" };
    let name = sequence(&[der(0x31, &sequence(&[der(0x06, &OID_COMMON_NAME), der(0x0C, common.as_bytes())]))]);
    let algorithm = sequence(&[der(0x06, &OID_ECDSA_SHA256)]);
    let extensions = sequence(&[
        extension(&OID_BASIC_CONSTRAINTS, true, &sequence(&[])),
        // digitalSignature, the first bit: seven bits are unused.
        extension(&OID_KEY_USAGE, true, &der(0x03, &[0x07, 0x80])),
        extension(&OID_EXTENDED_KEY_USAGE, false, &sequence(&[der(0x06, &OID_SERVER_AUTH)])),
        extension(&OID_SUBJECT_ALT_NAME, false, &sequence(&[der(0x82, host.as_bytes())])),
    ]);
    let body = sequence(&[
        der(0xA0, &der(0x02, &[2])),
        der(0x02, serial),
        algorithm.clone(),
        name.clone(),
        sequence(&[date(begin)?, date(begin.saturating_add(LIFETIME_DAYS * DAY))?]),
        name,
        spki(key),
        der(0xA3, &extensions),
    ]);
    let raw = key.sign(&body).map_err(|_| failed("the key did not sign"))?;
    let signature = es256_signature_to_der(&raw).ok_or_else(|| failed("the signature is not 64 bytes"))?;
    Ok(sequence(&[body, algorithm, der(0x03, &[&[0u8][..], &signature[..]].concat())]))
}

/// A new pair for `host` as one PEM text, the certificate and then its key.
///
/// # Errors
///
/// A usage failure (64) for a host that is no name of a site; a failure (1) when the random source does not answer.
pub fn make(host: &str, now: u64, rng: &mut dyn Rng) -> Result<Vec<u8>, Failure> {
    if !crate::store::valid_site_name(host) {
        return Err(Failure::usage(format!("{host:?} is not a host name: use lower case letters, digits, - and . (for example pages.example.org)")));
    }
    let entropy = || Failure::new(exit::FAILED, "entropy", "the random source of this computer did not answer");
    let mut serial = [0u8; 16];
    rng.fill(&mut serial).map_err(|_| entropy())?;
    // A serial number is positive and has no zero byte in front.
    serial[0] = (serial[0] & 0x7f) | 0x40;
    let key = Es256Key::generate(rng).map_err(|_| entropy())?;
    let certificate = certificate(&key, host, &serial, now)?;
    Ok(certs::join_bundle(acme::pem("CERTIFICATE", &certificate).as_bytes(), acme::key_pem(&key).as_bytes()))
}

/// The pair of the site: the one in its file when it serves `host` and has more than [`RENEW_DAYS`] left, else a new one that is written
/// there.
///
/// # Errors
///
/// The failures of [`make`], and an IO failure (74).
pub fn ensure(site: &Store, host: &str, limits: &Limits, policy: Policy, now: u64, rng: &mut dyn Rng) -> Result<Loaded, Failure> {
    let path = file(site);
    if let Ok(bytes) = perm::read_capped(&path, certs::bundle_cap(limits) as u64) {
        if let Ok(loaded) = certs::check(&bytes, limits, policy, now, Some(host)) {
            if loaded.days_left(now) > RENEW_DAYS {
                return Ok(loaded);
            }
        }
    }
    let bundle = make(host, now, rng)?;
    let loaded = certs::check(&bundle, limits, policy, now, Some(host))?;
    perm::make_private_dir(&site.tls_dir())?;
    perm::write_file(&path, &bundle, 0o600, true)?;
    Ok(loaded)
}

#[cfg(test)]
#[path = "selfsigned_test.rs"]
mod tests;
