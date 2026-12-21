//! A small certificate chain for the tests of TLS, made at run time and never kept in a file: one authority and one
//! server certificate, both with Ed25519 keys, so that no primitive crate is named here (the keys and the signatures
//! are azlin-crypto's `compat::ed25519_*`). The authority is self-signed and may sign; the server certificate names its
//! hosts (a host that is an IP address as an address) and may be used for a TLS server.
//!
//! Known deviations from a certificate of a real authority: Ed25519 (a public authority issues ECDSA or RSA), no key
//! identifiers, no revocation address, and a serial that is a counter. A client that trusts the authority accepts the
//! server certificate; a client that does not refuses it.

use std::{net::IpAddr, sync::Arc};

use azul_crypto::compat::{ed25519_from_seed, Ed25519Pair};
use rustls::{pki_types::CertificateDer, ClientConfig, RootCertStore};

fn length(len: usize) -> Vec<u8> {
    if len < 0x80 {
        vec![len as u8]
    } else if len < 0x100 {
        vec![0x81, len as u8]
    } else {
        vec![0x82, (len >> 8) as u8, len as u8]
    }
}

pub fn element(tag: u8, content: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    out.extend(length(content.len()));
    out.extend_from_slice(content);
    out
}

pub fn sequence(parts: &[Vec<u8>]) -> Vec<u8> {
    element(0x30, &parts.concat())
}

fn ed25519_algorithm() -> Vec<u8> {
    sequence(&[element(0x06, &[0x2B, 0x65, 0x70])])
}

fn name(common: &str) -> Vec<u8> {
    let attribute = sequence(&[element(0x06, &[0x55, 0x04, 0x03]), element(0x0C, common.as_bytes())]);
    sequence(&[element(0x31, &attribute)])
}

fn extension(oid: &[u8], critical: bool, value: &[u8]) -> Vec<u8> {
    let mut parts = vec![element(0x06, oid)];
    if critical {
        parts.push(element(0x01, &[0xFF]));
    }
    parts.push(element(0x04, value));
    sequence(&parts)
}

/// Seconds since 1970 as a `UTCTime` (the years 1950 to 2049).
pub fn utc_time(seconds: u64) -> Vec<u8> {
    let days = (seconds / 86_400) as i64;
    let of_day = seconds % 86_400;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted + 2) / 5 + 1;
    let month = if shifted < 10 { shifted + 3 } else { shifted - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    let text = format!("{:02}{month:02}{day:02}{:02}{:02}{:02}Z", year % 100, of_day / 3600, of_day % 3600 / 60, of_day % 60);
    element(0x17, text.as_bytes())
}

fn pem(label: &str, der: &[u8]) -> String {
    const SET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::new();
    for group in der.chunks(3) {
        let n = (u32::from(group[0]) << 16) | (u32::from(*group.get(1).unwrap_or(&0)) << 8) | u32::from(*group.get(2).unwrap_or(&0));
        for index in 0..4 {
            if index <= group.len() {
                text.push(char::from(SET[((n >> (18 - 6 * index)) & 63) as usize]));
            } else {
                text.push('=');
            }
        }
    }
    let lines: Vec<&str> = text.as_bytes().chunks(64).map(|line| std::str::from_utf8(line).unwrap()).collect();
    format!("-----BEGIN {label}-----\n{}\n-----END {label}-----\n", lines.join("\n"))
}

/// A certificate of `subject` for the key `public`, signed by `issuer_key` (the issuer's name is `issuer`).
fn certificate(issuer_key: &Ed25519Pair, issuer: &str, subject: &str, public: &[u8; 32], serial: u8, valid: (u64, u64), extensions: &[Vec<u8>]) -> Vec<u8> {
    let key_info = sequence(&[ed25519_algorithm(), element(0x03, &[&[0u8][..], &public[..]].concat())]);
    certificate_with(issuer_key, issuer, subject, key_info, serial, valid, extensions)
}

/// As [`certificate`], for a subject public key info that is given whole (the key of the server need not be an Ed25519 key).
fn certificate_with(issuer_key: &Ed25519Pair, issuer: &str, subject: &str, key_info: Vec<u8>, serial: u8, valid: (u64, u64), extensions: &[Vec<u8>]) -> Vec<u8> {
    let tbs = sequence(&[
        element(0xA0, &element(0x02, &[2])),
        element(0x02, &[serial]),
        ed25519_algorithm(),
        name(issuer),
        sequence(&[utc_time(valid.0), utc_time(valid.1)]),
        name(subject),
        key_info,
        element(0xA3, &sequence(extensions)),
    ]);
    let signature = issuer_key.sign(&tbs);
    sequence(&[tbs, ed25519_algorithm(), element(0x03, &[&[0u8][..], &signature[..]].concat())])
}

/// The `keyIdentifier` of the authority of the seed `ca_seed`, as the certificates of [`make_with`] and [`chain_for_es256`] carry it in their
/// extension `authorityKeyIdentifier`.
pub fn authority_key_of(ca_seed: u8) -> Vec<u8> {
    vec![ca_seed; 20]
}

/// The entries of the `subjectAltName` for `hosts`.
fn alternative_names(hosts: &[&str]) -> Vec<Vec<u8>> {
    hosts
        .iter()
        .map(|host| match host.parse::<IpAddr>() {
            Ok(IpAddr::V4(address)) => element(0x87, &address.octets()),
            Ok(IpAddr::V6(address)) => element(0x87, &address.octets()),
            Err(_) => element(0x82, host.as_bytes()),
        })
        .collect()
}

/// The chain.
pub struct Pki {
    /// The authority's certificate.
    pub ca_der: Vec<u8>,
    /// The server certificate.
    pub leaf_der: Vec<u8>,
    /// The chain as a file: the server certificate, then the authority.
    pub chain_pem: Vec<u8>,
    /// The key of the server certificate as a file (PKCS#8).
    pub key_pem: Vec<u8>,
}

/// An authority and a server certificate for `hosts`, valid from `valid.0` to `valid.1` (seconds since 1970; years 1950 to
/// 2049). `seed` says which keys: the same seed makes the same keys, another seed other keys. The authority's key is
/// of `seed`, the server key of `seed + 1`.
pub fn make(hosts: &[&str], valid: (u64, u64), seed: u8) -> Pki {
    make_with(hosts, valid, seed, seed.wrapping_add(1))
}

/// As [`make`], with the seed of the authority and the seed of the server key told apart: two certificates of the
/// same authority for two keys.
pub fn make_with(hosts: &[&str], valid: (u64, u64), ca_seed: u8, leaf_seed: u8) -> Pki {
    let ca = ed25519_from_seed(&[ca_seed; 32]);
    let leaf = ed25519_from_seed(&[leaf_seed; 32]);
    let ca_der = certificate(&ca, "azproxy test authority", "azproxy test authority", &ca.public(), 1, valid, &[extension(&[0x55, 0x1D, 0x13], true, &sequence(&[element(0x01, &[0xFF])]))]);
    let names = alternative_names(hosts);
    let leaf_der = certificate(
        &ca,
        "azproxy test authority",
        hosts.first().copied().unwrap_or("localhost"),
        &leaf.public(),
        2,
        valid,
        &[
            extension(&[0x55, 0x1D, 0x13], true, &sequence(&[])),
            extension(&[0x55, 0x1D, 0x25], false, &sequence(&[element(0x06, &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x01])])),
            extension(&[0x55, 0x1D, 0x11], false, &sequence(&names)),
            extension(&[0x55, 0x1D, 0x23], false, &sequence(&[element(0x80, &[ca_seed; 20])])),
        ],
    );
    let seed_bytes = leaf.seed();
    let key_der = [&[0x30, 0x2E, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2B, 0x65, 0x70, 0x04, 0x22, 0x04, 0x20][..], &seed_bytes[..]].concat();
    let chain_pem = [pem("CERTIFICATE", &leaf_der), pem("CERTIFICATE", &ca_der)].concat().into_bytes();
    let key_pem = pem("PRIVATE KEY", &key_der).into_bytes();
    Pki { ca_der, leaf_der, chain_pem, key_pem }
}

/// The chain of a server whose key is an ES256 key, given by its public key (`0x04 || x || y`, 65 bytes): the authority of `ca_seed`
/// signs a certificate for `hosts`, valid `valid`. The chain as a file: the server certificate, then the authority. The authority is
/// the one of [`make`] for the same seed.
pub fn chain_for_es256(hosts: &[&str], valid: (u64, u64), ca_seed: u8, public_sec1: &[u8]) -> Vec<u8> {
    let ca = ed25519_from_seed(&[ca_seed; 32]);
    let ca_der = certificate(&ca, "azproxy test authority", "azproxy test authority", &ca.public(), 1, valid, &[extension(&[0x55, 0x1D, 0x13], true, &sequence(&[element(0x01, &[0xFF])]))]);
    let names = alternative_names(hosts);
    let id_ec_public_key = element(0x06, &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x02, 0x01]);
    let prime256v1 = element(0x06, &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x01, 0x07]);
    let key_info = sequence(&[sequence(&[id_ec_public_key, prime256v1]), element(0x03, &[&[0u8][..], public_sec1].concat())]);
    let leaf_der = certificate_with(
        &ca,
        "azproxy test authority",
        hosts.first().copied().unwrap_or("localhost"),
        key_info,
        3,
        valid,
        &[
            extension(&[0x55, 0x1D, 0x13], true, &sequence(&[])),
            extension(&[0x55, 0x1D, 0x25], false, &sequence(&[element(0x06, &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x01])])),
            extension(&[0x55, 0x1D, 0x11], false, &sequence(&names)),
            extension(&[0x55, 0x1D, 0x23], false, &sequence(&[element(0x80, &[ca_seed; 20])])),
        ],
    );
    [pem("CERTIFICATE", &leaf_der), pem("CERTIFICATE", &ca_der)].concat().into_bytes()
}

/// A client that trusts the authority of `pki` and nothing else, over `provider`.
pub fn client_config(pki: &Pki, provider: rustls::crypto::CryptoProvider, versions: &[&'static rustls::SupportedProtocolVersion]) -> Arc<ClientConfig> {
    let mut roots = RootCertStore::empty();
    roots.add(CertificateDer::from(pki.ca_der.clone())).unwrap();
    let mut config = ClientConfig::builder_with_provider(Arc::new(provider)).with_protocol_versions(versions).unwrap().with_root_certificates(roots).with_no_client_auth();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Arc::new(config)
}

/// 2020-01-01 and 2049-12-31, in seconds since 1970: the dates of a certificate that is valid for the whole of the tests.
pub const LONG: (u64, u64) = (1_577_836_800, 2_524_521_600);
