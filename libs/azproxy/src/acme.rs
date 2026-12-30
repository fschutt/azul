//! A certificate from a certificate authority over ACME (RFC 8555): the client, and what the owner's computer keeps.
//!
//! **What is asked, in this order.** The directory of the authority (GET). A nonce (HEAD). The account (newAccount; the same key gets
//! the same account again, so nothing but the key file is kept). The order for the names of the certificate (newOrder). The authorization
//! of each name, and in it the challenge: `http-01` (a server of the host answers `/.well-known/acme-challenge/TOKEN` with `TOKEN.THUMBPRINT`; see
//! `acme_site.rs`) or `dns-01` (the person's own command puts the text record `_acme-challenge.HOST` in the zone, [`CommandHook`]). The
//! authority is told to look, and the authorization is read until it is valid. Then the certificate request is sent (finalize), the order
//! is read until it is valid, and the chain is downloaded as PEM text. Every request after the first is signed as a JWS with the account
//! key, with a fresh nonce; an answer `badNonce` is asked again with the nonce it brings. Renewal information (RFC 9773) is asked with
//! [`Client::renewal_window`] when the authority offers it.
//!
//! **The keys.** The account key is an ES256 key (ECDSA on P-256 with SHA-256): the authority fixes it, RFC 8555 names no other
//! algorithm that every authority takes, and nothing else of the page path depends on it. The key of the certificate is another key,
//! also ES256 (a certificate for browsers is a classical one, whatever the proxy's own keys are). Both come from `azlin-crypto`
//! (suite `compat-acme-es256`); this file names no primitive. The files that hold them have the mode 0600, are never printed and never
//! logged. The owner's computer keeps one account key for each network (by its id) and authority in `<home>/acme/`; every server of the network has
//! the same key in a file of the same name in `<state>/acme/` ([`AccountName`]), because the authority may ask any of them.
//!
//! **What it does not do.** No wildcard over `http-01` (no authority offers it), no revocation, no account change, no `tls-alpn-01`: the
//! handshake of that challenge names the host and not the token, so only the server that ordered can answer it, and the authority may
//! ask any server of a network. It would need a look at the ALPN list of the first message in `tls.rs` (`first_message`, where the config
//! is chosen by the groups) and a certificate of the challenge in a table beside [`crate::tls::Certificates`].
//!
//! **Where the answers are bounded.** Every answer is a document of at most 1 MiB (the chain: 256 KiB). A URL of the authority is
//! `https`, at most 2048 bytes of printable ASCII. The authorization is read at most [`MAX_POLLS`] times, [`POLL_SECONDS`] apart (a
//! `Retry-After` of the authority counts up to [`RETRY_AFTER_MAX`] seconds). What the authority writes in an error is shown as words
//! (control characters made into spaces, at most 200 bytes) and never acted upon.

use std::{
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use azlin_sdt::text::base64url;
use azul_crypto::{
    compat::{es256_signature_to_der, sha256, Es256Key, ES256_PUBLIC_LEN, ES256_SECRET_LEN},
    Rng,
};
use azul_storage::{CallLimits, HttpCall, HttpReply, Method, RequestTimeout, Transport};
use serde_json::Value;
use zeroize::Zeroizing;

use crate::{
    certs,
    home::Home,
    limits::Limits,
    tls::Policy,
};

/// The directory of the production service of Let's Encrypt (the word `letsencrypt` for `--acme-directory`).
pub static LETS_ENCRYPT: &str = "https://acme-v02.api.letsencrypt.org/directory";
/// The directory of the staging service of Let's Encrypt (the word `letsencrypt-staging`): same steps, certificates no browser trusts.
pub static LETS_ENCRYPT_STAGING: &str = "https://acme-staging-v02.api.letsencrypt.org/directory";

/// The longest URL of an authority that is followed.
pub const URL_MAX: usize = 2048;
/// The seconds between two looks at an authorization or an order.
pub const POLL_SECONDS: u64 = 2;
/// How many times an authorization or an order is read before it is given up (about three minutes).
pub const MAX_POLLS: u32 = 90;
/// How many times a request is asked again because the nonce was not taken.
pub const BAD_NONCE_RETRIES: u32 = 3;
/// The most seconds a `Retry-After` of the authority makes a look wait.
pub const RETRY_AFTER_MAX: u64 = 10;
/// The most bytes of a chain.
pub const CHAIN_MAX: u64 = 256 * 1024;
/// The days a saved certificate must have left to be put in place again without asking the authority (the certificate that the
/// owner's computer asked for with a hook and has not put on every server yet).
pub const RENEW_DAYS: u64 = 30;
/// The least and the most seconds between two questions for the renewal information of one certificate.
pub const RECHECK_MIN: u64 = 3600;
pub const RECHECK_MAX: u64 = 6 * 3600;
/// The longest token of an `http-01` challenge that is taken, and that a server answers for.
pub const TOKEN_MAX: usize = 128;
/// The seconds the person's command may take.
pub const HOOK_SECONDS: u64 = 120;
/// The seconds one request to the authority may take, all of it (the connection has ten of them). A request that has no answer by then is
/// a failure that names the authority and what was waited for, and the try is made again after the wait of a failed try.
pub const REQUEST_SECONDS: u64 = 30;
/// The seconds the proxy waits after the record is published (`--dns-wait`): the default and the most.
pub const DNS_WAIT_DEFAULT: u64 = 30;
pub const DNS_WAIT_MAX: u64 = 900;
/// The longest account key file or certificate key file that is read.
const KEY_FILE_MAX: u64 = 4096;
/// The most bytes of the words of an authority that are shown.
const SAID_MAX: usize = 200;

/// The record name for a host: `_acme-challenge.HOST`.
#[must_use]
pub fn record_name(host: &str) -> String {
    format!("_acme-challenge.{host}")
}

/// Whether `host` can be the name in a certificate that is asked for: a name of the kind a site has (lower case letters, digits, `-`
/// and `.`), with a dot, labels of at most 63 bytes, at most 253 bytes in all, and not an address (a name whose labels are all digits).
#[must_use]
pub fn valid_name(host: &str) -> bool {
    crate::store::valid_site_name(host)
        && host.len() <= 253
        && host.contains('.')
        && host.split('.').all(|label| label.len() <= 63)
        && !host.split('.').all(|label| label.bytes().all(|byte| byte.is_ascii_digit()))
}

/// The most names of one certificate. An authority takes more; the names are one line of a settings file and one certificate for a hundred
/// hosts ends for all of them at once.
pub const NAMES_MAX: usize = 16;

/// A name of a certificate without the `*.` of a wildcard: the name whose zone proves it.
#[must_use]
pub fn base_name(name: &str) -> &str {
    name.strip_prefix("*.").unwrap_or(name)
}

pub(crate) fn wildcard_needs_dns(name: &str) -> Failure {
    Failure::usage(format!("cert: {name} is a wildcard name, and an authority gives one only for the proof over DNS: add --dns-01 cloudflare --token - (or --dns-hook COMMAND)"))
}

/// Whether `names` can be the names of one certificate: 1 to [`NAMES_MAX`], each a name as [`valid_name`] says, or `*.` and such a name.
fn check_names(names: &[String]) -> Result<(), Failure> {
    if names.is_empty() || names.len() > NAMES_MAX {
        return Err(Failure::usage(format!("cert: a certificate has 1 to {NAMES_MAX} names here, and {} were given", names.len())));
    }
    match names.iter().find(|name| !valid_name(base_name(name))) {
        Some(name) => Err(Failure::usage(format!("{:?} is not a host name for a certificate: lower case letters, digits, - and . with at least one dot", words(name)))),
        None => Ok(()),
    }
}

/// The names of the certificate of `host` with the further names `more`: each once, and none that a wildcard among them covers already (an
/// authority refuses an order that names a host twice in that way).
///
/// # Errors
///
/// A usage failure (64) for a name that cannot be in a certificate, or more than [`NAMES_MAX`].
pub fn names_of(host: &str, more: &[String]) -> Result<Vec<String>, Failure> {
    let mut all: Vec<String> = Vec::new();
    for name in std::iter::once(host).chain(more.iter().map(String::as_str)) {
        if !all.iter().any(|have| have == name) {
            all.push(name.to_string());
        }
    }
    check_names(&all)?;
    let wildcards: Vec<String> = all.iter().filter(|name| name.starts_with("*.")).cloned().collect();
    all.retain(|name| name.starts_with("*.") || !crate::tls::names_host(&wildcards, name));
    Ok(all)
}

fn url_ok(text: &str) -> bool {
    text.starts_with("https://") && text.len() <= URL_MAX && text.bytes().all(|byte| (0x21..=0x7e).contains(&byte))
}

/// The host part of an `https` URL, for a sentence.
fn host_of(url: &str) -> &str {
    let rest = url.strip_prefix("https://").unwrap_or(url);
    rest.split(['/', '?', '#']).next().unwrap_or(rest)
}

/// The host part of an `https` URL, for a sentence.
#[must_use]
pub fn host_name(url: &str) -> &str {
    host_of(url)
}

/// What an authority wrote, as words: control characters and the marks that turn text around made into spaces, spaces in a row one, at most
/// [`SAID_MAX`] bytes.
fn words(text: &str) -> String {
    azlin_sdt::text::plain_words(text, SAID_MAX)
}

fn fail(exit_code: i32, code: &str, message: impl Into<String>) -> Failure {
    Failure::new(exit_code, code, message)
}

fn say(err: &mut dyn Write, line: &str) {
    let _ = writeln!(err, "{line}");
}

// ---------------------------------------------------------------------------------------------------------------------------
// base64, PEM, DER: the little that a key file, a certificate request and a JWS need.
// ---------------------------------------------------------------------------------------------------------------------------

const STANDARD: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Base64 with padding (the alphabet of PEM).
fn base64(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for group in bytes.chunks(3) {
        let word = (u32::from(group[0]) << 16) | (u32::from(group.get(1).copied().unwrap_or(0)) << 8) | u32::from(group.get(2).copied().unwrap_or(0));
        for index in 0..4 {
            if index <= group.len() {
                text.push(char::from(STANDARD[((word >> (18 - 6 * index)) & 63) as usize]));
            } else {
                text.push('=');
            }
        }
    }
    text
}

/// The bytes of base64 text: the alphabet of PEM with padding (white space allowed, and padding that is left out is taken) or, with `url`,
/// the alphabet of JWS without padding. `None` for any other character, padding that does not complete a group of four, or a length that
/// no bytes have.
#[must_use]
pub fn unbase64(text: &str, url: bool) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3 + 3);
    let (mut accumulated, mut bits, mut padding, mut digits) = (0u32, 0u32, 0u32, 0u32);
    for byte in text.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' if !url => 62,
            b'/' if !url => 63,
            b'-' if url => 62,
            b'_' if url => 63,
            b'=' if !url => {
                padding += 1;
                continue;
            }
            b' ' | b'\n' | b'\r' | b'\t' if !url => continue,
            _ => return None,
        };
        if padding > 0 {
            return None;
        }
        accumulated = ((accumulated << 6) | u32::from(value)) & 0x00ff_ffff;
        digits += 1;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((accumulated >> bits) & 0xff) as u8);
        }
    }
    // Padding, when there is any, completes the last group of four; text without padding is taken too.
    (bits < 6 && padding <= 2 && (padding == 0 || (digits + padding) % 4 == 0)).then_some(out)
}

pub(crate) fn pem(label: &str, der: &[u8]) -> Zeroizing<String> {
    let text = Zeroizing::new(base64(der));
    let mut out = Zeroizing::new(format!("-----BEGIN {label}-----\n"));
    for line in text.as_bytes().chunks(64) {
        out.push_str(std::str::from_utf8(line).unwrap_or_default());
        out.push('\n');
    }
    out.push_str(&format!("-----END {label}-----\n"));
    out
}

fn pem_der(text: &str, label: &str) -> Option<Zeroizing<Vec<u8>>> {
    let begin = format!("-----BEGIN {label}-----");
    let end = format!("-----END {label}-----");
    let start = text.find(&begin)? + begin.len();
    let stop = start + text[start..].find(&end)?;
    unbase64(&text[start..stop], false).map(Zeroizing::new)
}

/// The length of a DER element, in the short form or the long form (up to 65535 bytes).
fn der_length(len: usize) -> Vec<u8> {
    if len < 0x80 {
        vec![len as u8]
    } else if len < 0x100 {
        vec![0x81, len as u8]
    } else {
        vec![0x82, (len >> 8) as u8, len as u8]
    }
}

pub(crate) fn der(tag: u8, content: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    out.extend(der_length(content.len()));
    out.extend_from_slice(content);
    out
}

pub(crate) fn sequence(parts: &[Vec<u8>]) -> Vec<u8> {
    der(0x30, &parts.concat())
}

/// id-ecPublicKey (1.2.840.10045.2.1).
static OID_EC_PUBLIC_KEY: [u8; 7] = [0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x02, 0x01];
/// prime256v1 (1.2.840.10045.3.1.7).
static OID_P256: [u8; 8] = [0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x01, 0x07];
/// ecdsa-with-SHA256 (1.2.840.10045.4.3.2).
pub(crate) static OID_ECDSA_SHA256: [u8; 8] = [0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x02];
/// extensionRequest (1.2.840.113549.1.9.14).
static OID_EXTENSION_REQUEST: [u8; 9] = [0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x0E];
/// subjectAltName (2.5.29.17).
pub(crate) static OID_SUBJECT_ALT_NAME: [u8; 3] = [0x55, 0x1D, 0x11];
/// commonName (2.5.4.3).
pub(crate) static OID_COMMON_NAME: [u8; 3] = [0x55, 0x04, 0x03];

/// The start of a PKCS#8 private key of P-256 with its public key (the form `openssl ecparam -genkey | openssl pkcs8 -topk8` writes):
/// everything up to the 32 bytes of the secret.
static PKCS8_START: [u8; 36] = [
    0x30, 0x81, 0x87, 0x02, 0x01, 0x00, 0x30, 0x13, 0x06, 0x07, 0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x02, 0x01, 0x06, 0x08, 0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x01, 0x07,
    0x04, 0x6D, 0x30, 0x6B, 0x02, 0x01, 0x01, 0x04, 0x20,
];
/// What follows the secret: the public key's tag, length and the bit string header (the key itself follows, 65 bytes).
static PKCS8_MIDDLE: [u8; 5] = [0xA1, 0x44, 0x03, 0x42, 0x00];
const PKCS8_LEN: usize = 36 + ES256_SECRET_LEN + 5 + ES256_PUBLIC_LEN;

/// The key as PKCS#8 (the PEM label `PRIVATE KEY`): what a TLS server loads, and what the key files of this program hold.
fn pkcs8(key: &Es256Key) -> Zeroizing<Vec<u8>> {
    let secret = key.secret();
    let mut bytes = Zeroizing::new(Vec::with_capacity(PKCS8_LEN));
    bytes.extend_from_slice(&PKCS8_START);
    bytes.extend_from_slice(secret.expose());
    bytes.extend_from_slice(&PKCS8_MIDDLE);
    bytes.extend_from_slice(key.public_sec1());
    bytes
}

/// The key as PEM text.
#[must_use]
pub fn key_pem(key: &Es256Key) -> Zeroizing<String> {
    pem("PRIVATE KEY", &pkcs8(key))
}

/// The key of PEM text that [`key_pem`] wrote: the layout is checked byte by byte, and the public key that is in the file must be the
/// one the secret makes.
///
/// # Errors
///
/// A failure (65, `acme-key`) that names `what` for text that is not a key of this program.
pub fn key_from_pem(text: &str, what: &str) -> Result<Es256Key, Failure> {
    let bad = || fail(exit::INTEGRITY, "acme-key", format!("{what} is not a key that azproxy wrote (an ES256 key as PKCS#8 PEM text): it is not read"));
    let bytes = pem_der(text, "PRIVATE KEY").ok_or_else(bad)?;
    if bytes.len() != PKCS8_LEN || bytes[..36] != PKCS8_START || bytes[36 + ES256_SECRET_LEN..36 + ES256_SECRET_LEN + 5] != PKCS8_MIDDLE {
        return Err(bad());
    }
    let key = Es256Key::from_secret(&bytes[36..36 + ES256_SECRET_LEN]).map_err(|_| bad())?;
    if key.public_sec1()[..] != bytes[PKCS8_LEN - ES256_PUBLIC_LEN..] {
        return Err(bad());
    }
    Ok(key)
}

pub(crate) fn spki(key: &Es256Key) -> Vec<u8> {
    sequence(&[sequence(&[der(0x06, &OID_EC_PUBLIC_KEY), der(0x06, &OID_P256)]), der(0x03, &[&[0u8][..], &key.public_sec1()[..]].concat())])
}

/// A certificate request (PKCS#10, RFC 2986) for `names`, signed with `key`: the subject is the first name when it fits in a common name
/// (64 bytes), and all names are in the extension `subjectAltName`, which is what an authority reads.
///
/// # Errors
///
/// A failure (1, `acme-sign`) when the key does not sign, which a valid key does not do.
pub fn certificate_request(key: &Es256Key, names: &[String]) -> Result<Vec<u8>, Failure> {
    let subject = match names.first() {
        Some(first) if first.len() <= 64 => sequence(&[der(0x31, &sequence(&[der(0x06, &OID_COMMON_NAME), der(0x0C, first.as_bytes())]))]),
        _ => sequence(&[]),
    };
    let names = sequence(&names.iter().map(|name| der(0x82, name.as_bytes())).collect::<Vec<_>>());
    let extensions = sequence(&[sequence(&[der(0x06, &OID_SUBJECT_ALT_NAME), der(0x04, &names)])]);
    let attributes = der(0xA0, &sequence(&[der(0x06, &OID_EXTENSION_REQUEST), der(0x31, &extensions)]));
    let info = sequence(&[der(0x02, &[0]), subject, spki(key), attributes]);
    let raw = key.sign(&info).map_err(|_| fail(exit::FAILED, "acme-sign", "the key of the certificate did not sign the request"))?;
    let signature = es256_signature_to_der(&raw).ok_or_else(|| fail(exit::FAILED, "acme-sign", "the signature of the request is not 64 bytes"))?;
    Ok(sequence(&[info, sequence(&[der(0x06, &OID_ECDSA_SHA256)]), der(0x03, &[&[0u8][..], &signature[..]].concat())]))
}

/// The JWK of an ES256 public key, in the form whose hash is the thumbprint (RFC 7638): the members in the order `crv`, `kty`, `x`, `y`, no
/// white space.
fn jwk(key: &Es256Key) -> String {
    let public = key.public_sec1();
    format!("{{\"crv\":\"P-256\",\"kty\":\"EC\",\"x\":\"{}\",\"y\":\"{}\"}}", base64url(&public[1..33]), base64url(&public[33..65]))
}

/// The thumbprint of the account key: base64url of the SHA-256 of its JWK.
#[must_use]
pub fn thumbprint(key: &Es256Key) -> String {
    base64url(&sha256(jwk(key).as_bytes()))
}

/// The identifier of a certificate for the renewal information (RFC 9773): the key identifier of its authority and its serial number,
/// each in base64url without padding, with a dot between them.
#[must_use]
pub fn certificate_id(authority_key: &[u8], serial: &[u8]) -> String {
    format!("{}.{}", base64url(authority_key), base64url(serial))
}

/// The text of the record for a token: base64url of the SHA-256 of `TOKEN.THUMBPRINT` (RFC 8555, section 8.4).
#[must_use]
pub fn record_value(token: &str, key: &Es256Key) -> String {
    base64url(&sha256(format!("{token}.{}", thumbprint(key)).as_bytes()))
}

// ---------------------------------------------------------------------------------------------------------------------------
// The command that puts the record in the zone.
// ---------------------------------------------------------------------------------------------------------------------------

/// What puts the text record in the zone of the host, and takes it away again.
pub trait DnsHook {
    /// Puts the record `_acme-challenge.HOST` with the text `value` in the zone, and returns when it is there.
    ///
    /// # Errors
    ///
    /// A failure that says why it is not.
    fn present(&mut self, host: &str, value: &str) -> Result<(), Failure>;

    /// Takes it away again.
    ///
    /// # Errors
    ///
    /// A failure that says why it is not.
    fn cleanup(&mut self, host: &str, value: &str) -> Result<(), Failure>;
}

/// The command the person gave with `--dns-hook`: `COMMAND present HOST VALUE` and `COMMAND cleanup HOST VALUE`. The command is a path
/// (a name without a slash is never looked up in `PATH`), started as it is, without a shell; HOST and VALUE are two words of its
/// argument list (HOST was checked to be a host name, VALUE is base64url text that this program made). It gets the variables that
/// `--dns-hook-env` names and a short `PATH`, and no other variable of the environment of this program. It runs in a group of its own
/// and has `timeout` to end; when it does not, the whole group is stopped, so that a program that the script started goes with it.
#[derive(Debug, Clone)]
pub struct CommandHook {
    pub program: PathBuf,
    pub timeout: Duration,
    /// The variables the command gets besides `PATH`: name and value.
    pub vars: Vec<(String, String)>,
}

/// The `PATH` of a command that `--dns-hook-env PATH` does not give another.
pub static HOOK_PATH: &str = "/usr/local/bin:/usr/bin:/bin";
/// What ends the group of a command: the shell that every system has, and its words. The number of the group is the word after them.
static SHELL: &str = "/bin/sh";
static END_GROUP: &str = "kill -9 -$0";
/// The most variables `--dns-hook-env` names, and the longest name.
pub const HOOK_VARS_MAX: usize = 32;
pub const HOOK_VAR_NAME_MAX: usize = 64;

impl CommandHook {
    /// A command at `program`, which has a folder (a slash), with no variable of the environment.
    #[must_use]
    pub fn new(program: impl Into<PathBuf>) -> CommandHook {
        CommandHook { program: program.into(), timeout: Duration::from_secs(HOOK_SECONDS), vars: Vec::new() }
    }

    /// The command of `--dns-hook PROGRAM` and `--dns-hook-env NAME` (`names`, the values are read from `lookup`).
    ///
    /// # Errors
    ///
    /// A usage failure (64) for a program that is a bare name, for a name that no variable has, and for more names than [`HOOK_VARS_MAX`].
    pub fn from_flags(program: &str, names: &[&str], lookup: &dyn Fn(&str) -> Option<String>) -> Result<CommandHook, Failure> {
        if !has_folder(Path::new(program)) {
            return Err(Failure::usage(format!(
                "cert: --dns-hook takes the path of a program: ./{program} or /full/path/{program}. A name without a slash is not looked up in PATH, so that the program that runs is the one you can see"
            )));
        }
        let absolute = std::path::absolute(program).map_err(|error| Failure::io(program, &error))?;
        if names.len() > HOOK_VARS_MAX {
            return Err(Failure::usage(format!("cert: --dns-hook-env names {} variables; the most is {HOOK_VARS_MAX}", names.len())));
        }
        let mut hook = CommandHook::new(absolute);
        for name in names {
            let plain = !name.is_empty() && name.len() <= HOOK_VAR_NAME_MAX && !name.starts_with(|c: char| c.is_ascii_digit()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
            if !plain {
                return Err(Failure::usage(format!("cert: --dns-hook-env {name:?} is no name of a variable (letters, digits and _, at most {HOOK_VAR_NAME_MAX} bytes)")));
            }
            let value = lookup(name).ok_or_else(|| Failure::usage(format!("cert: --dns-hook-env {name}: this computer has no variable {name} (the command gets only the variables that are named and set)")))?;
            hook.vars.retain(|(have, _)| have != name);
            hook.vars.push(((*name).to_string(), value));
        }
        Ok(hook)
    }

    fn run(&self, action: &str, host: &str, value: &str) -> Result<(), Failure> {
        if !valid_name(host) {
            return Err(Failure::usage(format!("{host:?} is not a host name for a certificate: lower case letters, digits, - and . with at least one dot")));
        }
        let shown = self.program.display();
        if !has_folder(&self.program) {
            return Err(fail(exit::FAILED, "dns-hook-start", format!("the command {shown} is a bare name and is not looked up in PATH: give the path of the program with --dns-hook")));
        }
        let mut command = Command::new(&self.program);
        command.arg(action).arg(host).arg(value).env_clear().env("PATH", HOOK_PATH).stdin(Stdio::null()).stdout(Stdio::from(std::io::stderr())).stderr(Stdio::inherit());
        for (name, text) in &self.vars {
            command.env(name, text);
        }
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        let mut child = command
            .spawn()
            .map_err(|error| fail(exit::FAILED, "dns-hook-start", format!("the command {shown} did not start: {error}. It is the one given with --dns-hook; it is run as: {shown} {action} {host} VALUE")))?;
        let start = Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(status)) if status.success() => return Ok(()),
                Ok(Some(status)) => {
                    let how = status.code().map_or_else(|| "was ended by a signal".to_string(), |code| format!("ended with status {code}"));
                    return Err(fail(exit::FAILED, "dns-hook-failed", format!("the command {shown} {action} {host} VALUE {how}: the record {} was not {}", record_name(host), if action == "present" { "put in the zone" } else { "taken away" })));
                }
                Ok(None) if start.elapsed() >= self.timeout => {
                    stop_group(&mut child);
                    return Err(fail(
                        exit::TRY_LATER,
                        "dns-hook-timeout",
                        format!("the command {shown} {action} {host} VALUE did not end in {} seconds and was stopped with the programs it started. It must return when the record is in the zone", self.timeout.as_secs()),
                    ));
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(50)),
                Err(error) => return Err(fail(exit::FAILED, "dns-hook-failed", format!("the command {shown} could not be waited for: {error}"))),
            }
        }
    }
}

/// Whether these are the words of a process that runs the command at `program`: `/opt/hook present HOST VALUE`, and for a script
/// `/bin/sh /opt/hook present HOST VALUE`.
#[must_use]
pub fn runs_hook(words: &str, program: &Path) -> bool {
    let is_start = |before: &str| before.is_empty() || before.ends_with(' ');
    ["present", "cleanup"].iter().any(|action| words.split_once(&format!("{} {action} ", program.display())).is_some_and(|(before, _)| is_start(before)))
}

/// Whether these are the words of the shell that ends a command which took too long ([`stop_group`]).
#[must_use]
pub fn ends_hook(words: &str) -> bool {
    let mut rest = Some(words);
    for word in [SHELL, "-c", END_GROUP] {
        rest = rest.and_then(|rest| rest.strip_prefix(word)?.strip_prefix(' '));
    }
    rest.is_some_and(|id| !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit()))
}

/// Whether a path has a folder part: `./hook`, `bin/hook` and `/opt/hook` do, `hook` does not.
fn has_folder(path: &Path) -> bool {
    path.parent().is_some_and(|parent| !parent.as_os_str().is_empty())
}

/// Ends the child and the group of programs that it started (it was made the leader of a group): `kill -9 -PGID` of the shell that
/// every system has, and the child itself when that did not work.
fn stop_group(child: &mut std::process::Child) {
    #[cfg(unix)]
    {
        // drop: the command itself is ended below; without a shell only the programs that it started may stay
        let _ = Command::new(SHELL).arg("-c").arg(END_GROUP).arg(child.id().to_string()).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

impl DnsHook for CommandHook {
    fn present(&mut self, host: &str, value: &str) -> Result<(), Failure> {
        self.run("present", host, value)
    }

    fn cleanup(&mut self, host: &str, value: &str) -> Result<(), Failure> {
        self.run("cleanup", host, value)
    }
}

// ---------------------------------------------------------------------------------------------------------------------------
// The client.
// ---------------------------------------------------------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct Directory {
    new_nonce: String,
    new_account: String,
    new_order: String,
    revoke: Option<String>,
    terms: Option<String>,
    renewal_info: Option<String>,
}

/// The time the authority suggests for a renewal (RFC 9773): from `start` to `end`, seconds since 1970, and the seconds after which it is
/// asked again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Window {
    pub start: u64,
    pub end: u64,
    pub recheck: u64,
}

/// What the authority is shown to prove that the host is the person's.
pub enum Proof<'a> {
    /// `http-01`: the servers of the host answer the authority's request themselves; nothing is put anywhere.
    Http01,
    /// `dns-01`: the hook puts the record `_acme-challenge.HOST` in the zone.
    Dns01(&'a mut dyn DnsHook),
}

impl Proof<'_> {
    fn challenge(&self) -> &'static str {
        match self {
            Proof::Http01 => "http-01",
            Proof::Dns01(_) => "dns-01",
        }
    }
}

/// What a person says about the account.
#[derive(Clone, Debug)]
pub struct Settings {
    /// The URL of the directory of the authority.
    pub directory: String,
    /// The address the authority may write to about the certificate (the account's contact), when given.
    pub email: Option<String>,
    /// Whether the person has read the terms of the authority and agrees (`--accept-terms`).
    pub agree_terms: bool,
    /// The seconds to wait after the record is published, before the authority is told to look.
    pub dns_wait: u64,
}

/// A name that the authority has not seen proven yet.
struct Pending {
    host: String,
    /// The address of the challenge, and of the authorization it belongs to.
    challenge: String,
    authorization: String,
    /// The text of the record for `dns-01`.
    record: String,
}

/// How an account came to its end.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    Now,
    /// It was ended before.
    Before,
    /// The authority has no account with this key. It never had one, or somebody gave the account another key (RFC 8555, section 7.3.5).
    NeverThere,
}

/// How a certificate was taken back.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Revoked {
    Now,
    /// It was taken back before, for example by another server.
    Before,
}

/// One session with an authority: its directory, the nonce it gave last, the account.
pub struct Client<'a> {
    transport: &'a dyn Transport,
    account: &'a Es256Key,
    settings: Settings,
    sleep: &'a dyn Fn(u64),
    directory: Option<Directory>,
    nonce: Option<String>,
    kid: Option<String>,
    retry_after: Option<u64>,
    request_time: Duration,
}

impl Settings {
    /// Whether the settings can be used, before anything is made or sent.
    ///
    /// # Errors
    ///
    /// A usage failure (64) for a directory URL that is not `https` (or not printable, or too long), or an address that cannot be one.
    pub fn check(&self) -> Result<(), Failure> {
        if !url_ok(&self.directory) {
            return Err(Failure::usage(format!("the directory of the certificate authority must be an https address of printable characters, at most {URL_MAX} bytes: {}", words(&self.directory))));
        }
        if let Some(email) = &self.email {
            if email.len() > 254 || !email.contains('@') || email.bytes().any(|byte| byte <= b' ' || byte == 0x7f || byte == b',' || byte == b'"' || byte == b'?') {
                return Err(Failure::usage(format!("{} is not an address for --email", words(email))));
            }
        }
        Ok(())
    }
}

impl<'a> Client<'a> {
    /// A client for the authority of `settings`, with the account key `account`. `sleep` waits that many seconds (the tests count them).
    ///
    /// # Errors
    ///
    /// The usage failures of [`Settings::check`].
    pub fn new(transport: &'a dyn Transport, account: &'a Es256Key, settings: Settings, sleep: &'a dyn Fn(u64)) -> Result<Client<'a>, Failure> {
        settings.check()?;
        Ok(Client { transport, account, settings, sleep, directory: None, nonce: None, kid: None, retry_after: None, request_time: Duration::from_secs(REQUEST_SECONDS) })
    }

    /// The same client with `time` for one request in place of [`REQUEST_SECONDS`] (the tests give a stand-in that never answers a second).
    #[must_use]
    pub fn with_request_time(mut self, time: Duration) -> Client<'a> {
        self.request_time = time;
        self
    }

    /// The limits of a request whose answer is a document: the time of one request of this client.
    fn json_limits(&self) -> CallLimits {
        CallLimits { timeout: RequestTimeout::Overall(self.request_time), ..CallLimits::json() }
    }

    #[allow(clippy::too_many_arguments)]
    fn http(&self, method: Method, url: &str, body: Vec<u8>, content_type: &str, limits: CallLimits, accept: &str, phase: &str) -> Result<HttpReply, Failure> {
        let call = HttpCall {
            method,
            url: url.to_string(),
            headers: vec![("Accept".to_string(), accept.to_string()), ("User-Agent".to_string(), format!("azproxy/{}", env!("CARGO_PKG_VERSION")))],
            body,
            content_type: content_type.to_string(),
            limits,
        };
        self.transport.send(&call).map_err(|why| {
            if why.contains("timeout") || why.contains("timed out") {
                fail(exit::TRY_LATER, "acme-timeout", format!("{}: waiting for {phase}: no answer in {} s", host_of(url), self.request_time.as_secs()))
            } else {
                fail(exit::TRY_LATER, "acme-unreachable", format!("{} cannot be reached: {}", host_of(url), words(&why)))
            }
        })
    }

    /// The failure for an answer that is not the one wanted: the problem document of the authority, as words.
    fn problem(&mut self, reply: &HttpReply, what: &str) -> Failure {
        self.retry_after = reply.header("retry-after").and_then(|text| text.trim().parse::<u64>().ok());
        let value = serde_json::from_slice::<Value>(&reply.body).unwrap_or(Value::Null);
        let kind = value.get("type").and_then(Value::as_str).unwrap_or("");
        let name = kind.rsplit(':').next().unwrap_or("");
        let detail = value.get("detail").and_then(Value::as_str).map_or_else(|| words(&String::from_utf8_lossy(&reply.body[..reply.body.len().min(4 * SAID_MAX)])), words);
        let later = reply.status == 429 || reply.status >= 500 || matches!(name, "rateLimited" | "serverInternal");
        let code = if name == "rateLimited" { "acme-rate-limited" } else { "acme-refused" };
        let kind_said = if name.is_empty() { String::new() } else { format!(" ({})", words(name)) };
        let detail_said = if detail.is_empty() { String::new() } else { format!(": \"{detail}\"") };
        let advice = if later { ". Try later" } else { "" };
        fail(if later { exit::TRY_LATER } else { exit::REFUSED }, code, format!("the certificate authority did not take {what}: it answered {}{kind_said}{detail_said}{advice}", reply.status))
    }

    /// The seconds that the authority named in its last refusal (`Retry-After`), when it did: what a server waits after `acme-rate-limited`.
    #[must_use]
    pub fn retry_after(&self) -> Option<u64> {
        self.retry_after
    }

    fn problem_name(reply: &HttpReply) -> String {
        serde_json::from_slice::<Value>(&reply.body).ok().and_then(|value| value.get("type").and_then(Value::as_str).map(str::to_string)).unwrap_or_default()
    }

    fn keep_nonce(&mut self, reply: &HttpReply) {
        if let Some(nonce) = reply.header("replay-nonce").map(str::trim).filter(|nonce| !nonce.is_empty() && nonce.len() <= 256) {
            self.nonce = Some(nonce.to_string());
        }
    }

    fn directory(&mut self) -> Result<Directory, Failure> {
        if let Some(directory) = &self.directory {
            return Ok(directory.clone());
        }
        let url = self.settings.directory.clone();
        let reply = self.http(Method::Get, &url, Vec::new(), "", self.json_limits(), "application/json", "the directory of the authority")?;
        if reply.status != 200 {
            return Err(self.problem(&reply, "the question for its directory"));
        }
        let value: Value = serde_json::from_slice(&reply.body).map_err(|_| fail(exit::FAILED, "acme-directory", format!("{} did not answer with a directory (a JSON document)", host_of(&url))))?;
        let member = |name: &str| -> Result<String, Failure> {
            value
                .get(name)
                .and_then(Value::as_str)
                .filter(|text| url_ok(text))
                .map(str::to_string)
                .ok_or_else(|| fail(exit::FAILED, "acme-directory", format!("the directory of {} has no {name} that is an https address: it is not an ACME directory", host_of(&url))))
        };
        let directory = Directory {
            new_nonce: member("newNonce")?,
            new_account: member("newAccount")?,
            new_order: member("newOrder")?,
            revoke: value.get("revokeCert").and_then(Value::as_str).filter(|text| url_ok(text)).map(str::to_string),
            terms: value.get("meta").and_then(|meta| meta.get("termsOfService")).and_then(Value::as_str).map(words),
            renewal_info: value.get("renewalInfo").and_then(Value::as_str).filter(|text| url_ok(text)).map(str::to_string),
        };
        self.directory = Some(directory.clone());
        Ok(directory)
    }

    fn fresh_nonce(&mut self) -> Result<String, Failure> {
        if let Some(nonce) = self.nonce.take() {
            return Ok(nonce);
        }
        let url = self.directory()?.new_nonce;
        let reply = self.http(Method::Head, &url, Vec::new(), "", self.json_limits(), "*/*", "a nonce")?;
        if !matches!(reply.status, 200 | 204) {
            return Err(self.problem(&reply, "the question for a nonce"));
        }
        reply
            .header("replay-nonce")
            .map(str::trim)
            .filter(|nonce| !nonce.is_empty() && nonce.len() <= 256)
            .map(str::to_string)
            .ok_or_else(|| fail(exit::FAILED, "acme-nonce", format!("{} gave no Replay-Nonce: it cannot be asked for anything that is signed", host_of(&url))))
    }

    /// The JWS (flattened JSON form) of `payload` for `url`; `None` is the empty payload of a POST-as-GET.
    fn jws(&self, url: &str, nonce: &str, payload: Option<&str>) -> Result<String, Failure> {
        let quote = |text: &str| Value::String(text.to_string()).to_string();
        let key_member = match &self.kid {
            Some(kid) => format!("\"kid\":{}", quote(kid)),
            None => format!("\"jwk\":{}", jwk(self.account)),
        };
        let protected = base64url(format!("{{\"alg\":\"ES256\",\"nonce\":{},\"url\":{},{key_member}}}", quote(nonce), quote(url)).as_bytes());
        let body = payload.map_or_else(String::new, |text| base64url(text.as_bytes()));
        let signature = self.account.sign(format!("{protected}.{body}").as_bytes()).map_err(|_| fail(exit::FAILED, "acme-sign", "the account key did not sign"))?;
        Ok(format!("{{\"protected\":\"{protected}\",\"payload\":\"{body}\",\"signature\":\"{}\"}}", base64url(&signature)))
    }

    /// A signed request. An answer `badNonce` is asked again, with the nonce that came with it, up to [`BAD_NONCE_RETRIES`] times.
    fn post(&mut self, url: &str, payload: Option<&str>, limits: CallLimits, accept: &str, phase: &str) -> Result<HttpReply, Failure> {
        let mut tries = 0;
        loop {
            let nonce = self.fresh_nonce()?;
            let body = self.jws(url, &nonce, payload)?;
            let reply = self.http(Method::Post, url, body.into_bytes(), "application/jose+json", limits, accept, phase)?;
            self.keep_nonce(&reply);
            if reply.status == 400 && tries < BAD_NONCE_RETRIES && Self::problem_name(&reply).ends_with(":badNonce") {
                tries += 1;
                continue;
            }
            return Ok(reply);
        }
    }

    fn post_json(&mut self, url: &str, payload: Option<&str>, wanted: &[u16], what: &str) -> Result<(Value, HttpReply), Failure> {
        let reply = self.post(url, payload, self.json_limits(), "application/json", what)?;
        if !wanted.contains(&reply.status) {
            return Err(self.problem(&reply, what));
        }
        let value = serde_json::from_slice(&reply.body).map_err(|_| fail(exit::FAILED, "acme-answer", format!("the answer to {what} is not a JSON document")))?;
        Ok((value, reply))
    }

    /// Makes the account, or finds the one of this key. Returns its URL.
    fn account_kid(&mut self) -> Result<String, Failure> {
        if let Some(kid) = &self.kid {
            return Ok(kid.clone());
        }
        let directory = self.directory()?;
        if let Some(terms) = &directory.terms {
            if !self.settings.agree_terms {
                return Err(Failure::usage(format!("the certificate authority has terms of service ({terms}). Read them, and if you agree add --accept-terms")));
            }
        }
        let mut payload = serde_json::Map::new();
        if self.settings.agree_terms {
            payload.insert("termsOfServiceAgreed".to_string(), Value::Bool(true));
        }
        if let Some(email) = &self.settings.email {
            payload.insert("contact".to_string(), Value::Array(vec![Value::String(format!("mailto:{email}"))]));
        }
        let (_, reply) = self.post_json(&directory.new_account, Some(Value::Object(payload).to_string().as_str()), &[200, 201], "the account")?;
        let kid = reply.header("location").map(str::trim).filter(|url| url_ok(url)).ok_or_else(|| fail(exit::FAILED, "acme-answer", "the account has no Location that is an https address"))?;
        self.kid = Some(kid.to_string());
        Ok(kid.to_string())
    }

    /// Ends the account of this key at the authority for good (RFC 8555, section 7.3.6). Its key signs nothing more, and what it has proven is forgotten.
    ///
    /// # Errors
    ///
    /// The failures of a request; (1, `acme-answer`) for an answer that does not say that the account is ended.
    pub fn deactivate(&mut self) -> Result<Ended, Failure> {
        let url = self.directory()?.new_account;
        let reply = self.post(&url, Some("{\"onlyReturnExisting\":true}"), self.json_limits(), "application/json", "the account")?;
        // Let's Encrypt answers `unauthorized` for a key whose account is ended.
        match Self::problem_name(&reply).rsplit(':').next() {
            Some("accountDoesNotExist") => return Ok(Ended::NeverThere),
            Some("unauthorized") => return Ok(Ended::Before),
            Some(_) | None => {}
        }
        if !matches!(reply.status, 200 | 201) {
            return Err(self.problem(&reply, "the question for the account"));
        }
        let kid = reply.header("location").map(str::trim).filter(|url| url_ok(url)).ok_or_else(|| fail(exit::FAILED, "acme-answer", "the account has no Location that is an https address"))?.to_string();
        self.kid = Some(kid.clone());
        let (value, _) = self.post_json(&kid, Some("{\"status\":\"deactivated\"}"), &[200], "the end of the account")?;
        match value.get("status").and_then(Value::as_str) {
            Some("deactivated") => Ok(Ended::Now),
            other => Err(fail(exit::FAILED, "acme-answer", format!("the authority was asked to end the account and says that it is {:?}", words(other.unwrap_or(""))))),
        }
    }

    /// Has the authority take back the first certificate of `chain`, PEM text, because somebody else has its key. The key of this client is the one of the certificate and
    /// not of an account (RFC 8555, section 7.6): who has the key may always say that it is out.
    ///
    /// # Errors
    ///
    /// The failures of a request; (1) for a chain without a certificate and an authority that takes none back.
    pub fn revoke(&mut self, chain: &[u8]) -> Result<Revoked, Failure> {
        let certificate = std::str::from_utf8(chain).ok().and_then(|text| pem_der(text, "CERTIFICATE")).ok_or_else(|| fail(exit::FAILED, "acme-certificate", "there is no certificate in the text"))?;
        let url = self.directory()?.revoke.ok_or_else(|| fail(exit::FAILED, "acme-directory", format!("{} takes no certificate back", host_of(&self.settings.directory))))?;
        // 1 is keyCompromise (RFC 5280, section 5.3.1).
        let payload = format!("{{\"certificate\":\"{}\",\"reason\":1}}", base64url(&certificate));
        let reply = self.post(&url, Some(&payload), self.json_limits(), "application/json", "the end of the certificate")?;
        if reply.status == 200 {
            return Ok(Revoked::Now);
        }
        match Self::problem_name(&reply).rsplit(':').next() {
            Some("alreadyRevoked") => Ok(Revoked::Before),
            Some(_) | None => Err(self.problem(&reply, "the request to take the certificate back")),
        }
    }

    /// Reads `url` (POST-as-GET) until its status is one of `done` (the document is returned). `wait` statuses are read again after a
    /// pause; `invalid` is a failure with the reason the authority gives; anything else is a failure too.
    fn poll(&mut self, url: &str, what: &str, done: &[&str], wait: &[&str]) -> Result<Value, Failure> {
        for look in 0..MAX_POLLS {
            let (value, reply) = self.post_json(url, None, &[200], what)?;
            let status = value.get("status").and_then(Value::as_str).unwrap_or("");
            if done.contains(&status) {
                return Ok(value);
            }
            if wait.contains(&status) {
                if look + 1 < MAX_POLLS {
                    let pause = reply.header("retry-after").and_then(|text| text.trim().parse::<u64>().ok()).map_or(POLL_SECONDS, |seconds| seconds.clamp(1, RETRY_AFTER_MAX));
                    (self.sleep)(pause);
                }
                continue;
            }
            return Err(Self::why_not(&value, what, status));
        }
        Err(fail(exit::TRY_LATER, "acme-timeout", format!("{what} was still not ready after {MAX_POLLS} looks, {POLL_SECONDS} seconds apart: look again later with the same command")))
    }

    /// The words for a document that is `invalid` (or in a status this program does not know): the error of the document, or of its
    /// challenge.
    fn why_not(value: &Value, what: &str, status: &str) -> Failure {
        let error = value.get("error").or_else(|| value.get("challenges").and_then(Value::as_array).and_then(|list| list.iter().find_map(|challenge| challenge.get("error"))));
        let detail = error.and_then(|error| error.get("detail")).and_then(Value::as_str).map(words).unwrap_or_default();
        let kind = error.and_then(|error| error.get("type")).and_then(Value::as_str).map(words).unwrap_or_default();
        let said = match (detail.is_empty(), kind.is_empty()) {
            (true, true) => String::new(),
            (false, true) => format!(": \"{detail}\""),
            (true, false) => format!(" ({kind})"),
            (false, false) => format!(" ({kind}): \"{detail}\""),
        };
        fail(exit::REFUSED, "acme-invalid", format!("{what} is {}{said}", if status.is_empty() { "in no status that this program knows".to_string() } else { format!("{:?}", words(status)) }))
    }

    /// Asks for one certificate for `names` (see [`names_of`]) with the key `key` and returns the chain as PEM text (the certificate of the
    /// names first).
    ///
    /// `proof` says how each name is shown to be the person's: `http-01` needs nothing here (the servers of the names answer), `dns-01`
    /// has the hook put the records in the zone, all of them before the authority is told to look at the first, and it is asked to take
    /// them away again whether the proof worked or not. Progress goes to `err`, a line for each step.
    ///
    /// # Errors
    ///
    /// A failure for each step that is refused (2) or cannot be reached or must be tried later (75), with the words of the authority.
    pub fn issue(&mut self, names: &[String], key: &Es256Key, mut proof: Proof<'_>, err: &mut dyn Write) -> Result<Vec<u8>, Failure> {
        check_names(names)?;
        if matches!(proof, Proof::Http01) {
            if let Some(name) = names.iter().find(|name| name.starts_with("*.")) {
                return Err(wildcard_needs_dns(name));
            }
        }
        let directory = self.directory()?;
        say(err, &format!("[1/5] asking {} for the account of the key", host_of(&self.settings.directory)));
        self.account_kid()?;
        say(err, &format!("[2/5] ordering a certificate for {}", names.join(", ")));
        let identifiers: Vec<Value> = names.iter().map(|name| serde_json::json!({ "type": "dns", "value": name })).collect();
        let (order, reply) = self.post_json(&directory.new_order, Some(serde_json::json!({ "identifiers": identifiers }).to_string().as_str()), &[201], "the order")?;
        let order_url = reply.header("location").map(str::trim).filter(|url| url_ok(url)).ok_or_else(|| fail(exit::FAILED, "acme-answer", "the order has no Location that is an https address"))?.to_string();
        let finalize = order.get("finalize").and_then(Value::as_str).filter(|url| url_ok(url)).ok_or_else(|| fail(exit::FAILED, "acme-answer", "the order has no finalize that is an https address"))?.to_string();
        let authorizations: Vec<String> = order.get("authorizations").and_then(Value::as_array).map(|list| list.iter().filter_map(Value::as_str).filter(|url| url_ok(url)).map(str::to_string).collect()).unwrap_or_default();
        if authorizations.is_empty() {
            return Err(fail(exit::FAILED, "acme-answer", "the order names no authorization that is an https address"));
        }
        if authorizations.len() > names.len() {
            return Err(fail(exit::FAILED, "acme-answer", format!("the order asks for {} proofs and the certificate has {} names", authorizations.len(), names.len())));
        }
        let mut pending = Vec::new();
        for (index, authorization) in authorizations.iter().enumerate() {
            let Some(one) = self.challenge_of(names, authorization, proof.challenge())? else { continue };
            let host = &one.host;
            let how = match &proof {
                Proof::Http01 => format!("the authority asks {host} for its answer at /.well-known/acme-challenge/"),
                Proof::Dns01(_) => format!("the record {} is put in the zone", record_name(host)),
            };
            say(err, &format!("[3/5] proving that {host} is yours ({} of {}): {how}", index + 1, authorizations.len()));
            pending.push(one);
        }
        self.prove(&pending, &mut proof, err)?;
        say(err, "[4/5] sending the certificate request");
        self.poll(&order_url, "the order", &["ready", "valid"], &["pending", "processing"])?;
        let request = certificate_request(key, names)?;
        let (finished, _) = self.post_json(&finalize, Some(format!("{{\"csr\":\"{}\"}}", base64url(&request)).as_str()), &[200], "the certificate request")?;
        let order = if finished.get("status").and_then(Value::as_str) == Some("valid") { finished } else { self.poll(&order_url, "the order", &["valid"], &["processing", "ready"])? };
        say(err, "[5/5] fetching the certificate");
        let certificate = order.get("certificate").and_then(Value::as_str).filter(|url| url_ok(url)).ok_or_else(|| fail(exit::FAILED, "acme-answer", "the finished order has no certificate that is an https address"))?.to_string();
        let limits = CallLimits { timeout: RequestTimeout::Overall(self.request_time), ..CallLimits::object(CHAIN_MAX) };
        let reply = self.post(&certificate, None, limits, "application/pem-certificate-chain", "the certificate")?;
        if reply.status != 200 {
            return Err(self.problem(&reply, "the question for the certificate"));
        }
        let text = String::from_utf8(reply.body).map_err(|_| fail(exit::FAILED, "acme-answer", "the certificate is not text"))?;
        if !text.contains("-----BEGIN CERTIFICATE-----") {
            return Err(fail(exit::FAILED, "acme-answer", "the answer for the certificate holds no PEM certificate"));
        }
        Ok(text.into_bytes())
    }

    /// Reads one authorization: the name it is for (one of `names`; a wildcard is named without its `*.`) and its challenge of the kind
    /// `wanted`. `None` for a name that the authority holds as proven already.
    fn challenge_of(&mut self, names: &[String], authorization: &str, wanted: &str) -> Result<Option<Pending>, Failure> {
        let (value, _) = self.post_json(authorization, None, &[200], "the authorization")?;
        let host = value
            .get("identifier")
            .and_then(|identifier| identifier.get("value"))
            .and_then(Value::as_str)
            .and_then(|host| names.iter().map(|name| base_name(name)).find(|name| *name == host))
            .ok_or_else(|| fail(exit::FAILED, "acme-answer", "an authorization of the order is for a name that was not asked for"))?
            .to_string();
        let status = value.get("status").and_then(Value::as_str).unwrap_or("");
        if status == "valid" {
            return Ok(None);
        }
        if status != "pending" {
            return Err(Self::why_not(&value, "the authorization", status));
        }
        let challenges = value.get("challenges").and_then(Value::as_array).cloned().unwrap_or_default();
        let challenge = challenges.iter().find(|challenge| challenge.get("type").and_then(Value::as_str) == Some(wanted)).ok_or_else(|| {
            let offered: Vec<String> = challenges.iter().filter_map(|challenge| challenge.get("type").and_then(Value::as_str)).map(words).collect();
            fail(exit::REFUSED, "acme-no-challenge", format!("the authority offers no {wanted} challenge for {host} (it offers: {})", if offered.is_empty() { "nothing".to_string() } else { offered.join(", ") }))
        })?;
        let url = challenge.get("url").and_then(Value::as_str).filter(|url| url_ok(url)).ok_or_else(|| fail(exit::FAILED, "acme-answer", "the challenge has no url that is an https address"))?.to_string();
        let most = if wanted == "http-01" { TOKEN_MAX } else { 256 };
        let token = challenge.get("token").and_then(Value::as_str).filter(|token| !token.is_empty() && token.len() <= most && token.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')).ok_or_else(|| fail(exit::FAILED, "acme-answer", "the challenge has no token of base64url characters"))?;
        Ok(Some(Pending { host, challenge: url, authorization: authorization.to_string(), record: record_value(token, self.account) }))
    }

    /// Proves every name of `pending`. With `dns-01` all records are put in the zone first (the two of `HOST` and `*.HOST` stand at one
    /// name, and a resolver that saw the first alone would keep it), then the wait, then the authority looks at each; the records are
    /// taken away again in every case.
    fn prove(&mut self, pending: &[Pending], proof: &mut Proof<'_>, err: &mut dyn Write) -> Result<(), Failure> {
        let Proof::Dns01(dns) = proof else {
            return pending.iter().try_for_each(|one| self.look(one));
        };
        if pending.is_empty() {
            return Ok(());
        }
        let mut tried = 0;
        let mut outcome = Ok(());
        for one in pending {
            tried += 1;
            outcome = dns.present(&one.host, &one.record);
            if outcome.is_err() {
                break;
            }
        }
        if outcome.is_ok() {
            let waited = self.settings.dns_wait.min(DNS_WAIT_MAX);
            if waited > 0 {
                (self.sleep)(waited);
            }
            outcome = pending.iter().try_for_each(|one| self.look(one));
        }
        for one in &pending[..tried] {
            if let Err(failure) = dns.cleanup(&one.host, &one.record) {
                say(err, &format!("azproxy: the record {} may still be in the zone: {}", record_name(&one.host), failure.message));
            }
        }
        outcome
    }

    fn look(&mut self, one: &Pending) -> Result<(), Failure> {
        self.post_json(&one.challenge, Some("{}"), &[200], &format!("the proof for {}", one.host))?;
        self.poll(&one.authorization, &format!("the authorization of {}", one.host), &["valid"], &["pending", "processing"]).map(|_| ())
    }

    /// The terms of service that the authority names, when it does: the address the person has to read before `--accept-terms`.
    ///
    /// # Errors
    ///
    /// The failures of the question for the directory.
    pub fn terms(&mut self) -> Result<Option<String>, Failure> {
        Ok(self.directory()?.terms)
    }

    /// The time the authority suggests to renew the certificate `id` (RFC 9773; `id` is [`certificate_id`]). `None` when the authority
    /// offers no renewal information, or does not know the certificate.
    ///
    /// # Errors
    ///
    /// A failure for an answer that is not a window.
    pub fn renewal_window(&mut self, id: &str) -> Result<Option<Window>, Failure> {
        let Some(base) = self.directory()?.renewal_info else { return Ok(None) };
        let url = format!("{}/{id}", base.trim_end_matches('/'));
        if !url_ok(&url) {
            return Ok(None);
        }
        let reply = self.http(Method::Get, &url, Vec::new(), "", self.json_limits(), "application/json", "the renewal information")?;
        if reply.status == 404 {
            return Ok(None);
        }
        if reply.status != 200 {
            return Err(self.problem(&reply, "the question for the renewal information"));
        }
        let value: Value = serde_json::from_slice(&reply.body).map_err(|_| fail(exit::FAILED, "acme-answer", "the renewal information is not a JSON document"))?;
        let time = |name: &str| value.get("suggestedWindow").and_then(|window| window.get(name)).and_then(Value::as_str).and_then(crate::der::rfc3339);
        let (Some(start), Some(end)) = (time("start"), time("end")) else {
            return Err(fail(exit::FAILED, "acme-answer", "the renewal information has no window with a start and an end"));
        };
        if end < start {
            return Err(fail(exit::FAILED, "acme-answer", "the window of the renewal information ends before it begins"));
        }
        let recheck = reply.header("retry-after").and_then(|text| text.trim().parse::<u64>().ok()).map_or(RECHECK_MAX, |seconds| seconds.clamp(RECHECK_MIN, RECHECK_MAX));
        Ok(Some(Window { start, end, recheck }))
    }
}

// ---------------------------------------------------------------------------------------------------------------------------
// The files in the folder of azproxy, and the whole of a request.
// ---------------------------------------------------------------------------------------------------------------------------

/// The part of an authority's address that names its account key file: the host and the port, in lower case, letters, digits, `.` and
/// `-` only.
fn directory_stem(directory: &str) -> Result<String, Failure> {
    let stem: String = host_of(directory).to_ascii_lowercase().replace(':', "-");
    if stem.is_empty() || stem.len() > 120 || !stem.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'.' || byte == b'-') {
        return Err(Failure::usage(format!("the directory {} has a host that is not a name or an address with a port", words(directory))));
    }
    Ok(stem)
}

/// The folder of the files of this program's dealings with authorities, on the owner's computer.
#[must_use]
pub fn acme_dir(home: &Home) -> PathBuf {
    home.dir().join("acme")
}

/// Whether `scope` can be part of the name of a file of the account key: the id of a network or the name of a proxy.
fn scope_ok(scope: &str) -> bool {
    !scope.is_empty() && scope.len() <= 64 && scope.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

/// Whom an account at an authority is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Holder {
    /// The name of the network or of the proxy, for a person.
    pub name: String,
    /// The word for it in the names of the files ([`AccountName::of`]).
    pub scope: String,
}

impl Holder {
    /// One proxy, by its name.
    #[must_use]
    pub fn proxy(name: &str) -> Holder {
        Holder { name: name.to_string(), scope: name.to_string() }
    }

    /// A network, by its id. A network that was founded again with the name of an old one gets an account of its own: the servers that were in the old one still
    /// have the key of that account.
    #[must_use]
    pub fn network(name: &str, origin: &crate::serverlist::Origin) -> Holder {
        Holder { name: name.to_string(), scope: azlin_sdt::text::hex(origin) }
    }
}

/// The name of an account at an authority, `account-SCOPE-AUTHORITY`: whom it is for (the id of a network, or the name of one proxy) and the authority. Its files
/// have this name on the owner's computer and on the servers, so a server that moves to another network keeps the accounts of the two apart: with one
/// for both, a server of the one network gets certificates for the websites of the other.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountName(String);

impl AccountName {
    const PREFIX: &'static str = "account-";
    /// A scope of 64 bytes, a `-` and an authority of 120.
    const REST_MAX: usize = 185;

    /// # Errors
    ///
    /// A usage failure (64) for a scope that is no name, or a directory URL whose host is not a name.
    pub fn of(scope: &str, directory: &str) -> Result<AccountName, Failure> {
        if !scope_ok(scope) {
            return Err(Failure::usage(format!("{:?} is not a name for an account key: letters, digits, - _ . and at most 64 bytes", words(scope))));
        }
        Ok(AccountName(format!("{}{scope}-{}", AccountName::PREFIX, directory_stem(directory)?)))
    }

    /// Reads the text of a site's `acme-account`. It becomes the name of a file, so a text with anything but a name in it is refused.
    ///
    /// # Errors
    ///
    /// A config failure (78) for a text that is no such name.
    pub fn parse(text: &str) -> Result<AccountName, Failure> {
        let is_name = |rest: &str| !rest.is_empty() && rest.len() <= AccountName::REST_MAX && rest.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'));
        match text.strip_prefix(AccountName::PREFIX) {
            Some(rest) if is_name(rest) => Ok(AccountName(text.to_string())),
            Some(_) | None => Err(Failure::config("acme-account", format!("{:?} is not the name of an account at an authority", words(text)))),
        }
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The id of the network that the account is of; `None` for the account of one proxy.
    #[must_use]
    pub fn network(&self) -> Option<&str> {
        let (id, rest) = self.0.strip_prefix(AccountName::PREFIX)?.split_at_checked(32)?;
        (rest.starts_with('-') && id.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))).then_some(id)
    }
}

/// How the name of a file with the key of an account ends, on this computer and on a server.
pub(crate) static KEY_ENDING: &str = ".key";

/// The file with the key `stem` in `folder`: `stem` is the name of an account ([`AccountName`]), or that name with the thumbprint of an earlier key behind it.
#[must_use]
pub(crate) fn key_in(folder: &Path, stem: &str) -> PathBuf {
    folder.join(format!("{stem}{KEY_ENDING}"))
}

/// The file of the account key for a scope ([`Holder::scope`]) and an authority:
/// `<home>/acme/account-SCOPE-AUTHORITY.key`.
///
/// # Errors
///
/// A usage failure (64) for a scope that is no name, or a directory URL whose host is not a name.
pub fn account_file(home: &Home, scope: &str, directory: &str) -> Result<PathBuf, Failure> {
    Ok(key_in(&acme_dir(home), AccountName::of(scope, directory)?.as_str()))
}

/// The file that keeps the last certificate and its key for a host (the chain, then the key, mode 0600): what is put on the servers, and
/// what a second run puts there again when the first did not reach them all. Only the `dns-01` way has one: with `http-01` every server
/// asks for its own certificate and keeps its own key.
#[must_use]
pub fn bundle_file(home: &Home, host: &str) -> PathBuf {
    acme_dir(home).join(format!("certificate-{host}.pem"))
}

/// The key of a key file of this program: its mode is checked (0600, owned by this user), its size is capped, its layout is read byte
/// by byte.
///
/// # Errors
///
/// A failure for a file that is not a key of this program, one that other users can read, or the disk.
pub fn read_key(path: &Path, what: &str) -> Result<Es256Key, Failure> {
    perm::check_private(path, what)?;
    let bytes = Zeroizing::new(perm::read_capped(path, KEY_FILE_MAX)?);
    let text = std::str::from_utf8(&bytes).map_err(|_| fail(exit::INTEGRITY, "acme-key", format!("{} is not text", path.display())))?;
    key_from_pem(text, &path.display().to_string())
}

/// A new account key.
///
/// # Errors
///
/// (1, `entropy`) when the random source does not answer.
pub(crate) fn new_key(rng: &mut dyn Rng) -> Result<Es256Key, Failure> {
    Es256Key::generate(rng).map_err(|_| fail(exit::FAILED, "entropy", "the random source of this computer did not answer"))
}

/// The file with the address of the authority of an account. The name of the account has the host of the authority alone.
pub(crate) fn directory_file(home: &Home, account: &AccountName) -> PathBuf {
    acme_dir(home).join(format!("{}.directory", account.as_str()))
}

/// The address of the authority of an account; `None` when nobody noted it and it is not one of Let's Encrypt.
pub(crate) fn directory_of_account(home: &Home, account: &AccountName) -> Option<String> {
    let noted = perm::read_capped(&directory_file(home, account), URL_MAX as u64 + 1).ok().and_then(|bytes| String::from_utf8(bytes).ok()).map(|text| text.trim().to_string());
    let is_of_it = |directory: &str| url_ok(directory) && directory_stem(directory).is_ok_and(|stem| account.as_str().ends_with(&format!("-{stem}")));
    noted.into_iter().chain([LETS_ENCRYPT.to_string(), LETS_ENCRYPT_STAGING.to_string()]).find(|directory| is_of_it(directory))
}

/// The account key of a scope for an authority: the one in the file, or a new one that is written (once, under the lock of the folder)
/// when there is none, or when `replace` is set (`--new-account`). The second value is true for a new key.
///
/// # Errors
///
/// A failure for a file that is not a key of this program, one that other users can read (the mode is the check), or the disk.
pub fn account_key(home: &Home, scope: &str, directory: &str, rng: &mut dyn Rng, replace: bool) -> Result<(Es256Key, bool), Failure> {
    let path = account_file(home, scope, directory)?;
    let account = AccountName::of(scope, directory)?;
    let what = format!("the account key for {}", host_of(directory));
    if path.exists() && !replace {
        return Ok((read_key(&path, &what)?, false));
    }
    let _lock = home.lock()?;
    if path.exists() {
        if !replace {
            return Ok((read_key(&path, &what)?, false));
        }
        // A file that is damaged holds no key that could be ended.
        if let Ok(old) = read_key(&path, &what) {
            crate::acme_change::keep_old(home, &account, &old)?;
        }
    }
    let key = new_key(rng)?;
    perm::make_private_dir(&acme_dir(home))?;
    // First the address: the old account of a key is ended there.
    perm::write_file(&directory_file(home, &account), format!("{directory}\n").as_bytes(), 0o600, true)?;
    perm::write_file(&path, key_pem(&key).as_bytes(), 0o600, replace)?;
    Ok((key, true))
}

/// What a request for a certificate over `dns-01` needs besides the home and the transport.
pub struct Request<'a> {
    pub host: &'a str,
    /// The names of the certificate, as [`names_of`] gives them for the host.
    pub names: &'a [String],
    /// The network or proxy the certificate is for: it names the account key.
    pub scope: &'a str,
    pub settings: Settings,
    /// Ask again even when the saved certificate has [`RENEW_DAYS`] days left or more.
    pub renew: bool,
    /// Make a new account key (the old file is replaced).
    pub new_account: bool,
    pub limits: &'a Limits,
    pub now: u64,
}

/// The certificate to put on the servers.
#[derive(Debug)]
pub struct Obtained {
    /// The chain and the key as one PEM text (what `azproxy cert` puts on a server).
    pub bundle: Vec<u8>,
    /// False when the saved one was good enough and the authority was not asked.
    pub fresh: bool,
}

/// The certificate for `request.host` by the `dns-01` challenge: the saved one when it names the host and has at least [`RENEW_DAYS`]
/// days left (and `renew` is not set), else a new one from the authority, which is checked as any pair is checked before it is saved
/// (mode 0600) in [`bundle_file`]. A certificate that is asked for this way is put on the servers by the owner's computer and is not
/// renewed by itself: a server renews over `http-01`, and over `dns-01` when it writes the record itself ([`crate::acme_dns`]).
///
/// # Errors
///
/// A usage failure (64) for a host or settings that are wrong or a missing hook; the failures of [`Client`]; a failure (65) for a
/// certificate that would not serve (it is not saved).
pub fn obtain(home: &Home, request: &Request<'_>, transport: &dyn Transport, dns: Option<&mut dyn DnsHook>, rng: &mut dyn Rng, sleep: &dyn Fn(u64), err: &mut dyn Write) -> Result<Obtained, Failure> {
    let host = request.host;
    if !valid_name(host) {
        return Err(Failure::usage(format!("{:?} is not a host name for a certificate: lower case letters, digits, - and . with at least one dot", words(host))));
    }
    request.settings.check()?;
    let saved = bundle_file(home, host);
    if !request.renew && saved.is_file() {
        perm::check_private(&saved, "it holds the private key of the certificate")?;
        let bytes = perm::read_capped(&saved, certs::bundle_cap(request.limits) as u64)?;
        if let Ok(loaded) = certs::check(&bytes, request.limits, Policy::Hybrid, request.now, Some(host)) {
            // The very same names: a certificate with more of them carries a key that is good for more than was asked for here.
            if request.names.len() == loaded.facts.names.len() && request.names.iter().all(|name| loaded.facts.names.contains(name)) && loaded.days_left(request.now) >= RENEW_DAYS {
                say(err, &format!("the certificate for {host} that was asked for before has {} days left: it is used again (--renew asks the authority for a new one)", loaded.days_left(request.now)));
                return Ok(Obtained { bundle: bytes, fresh: false });
            }
        }
    }
    let dns = dns.ok_or_else(|| Failure::usage("cert --acme --dns-hook: say how the text record is put in the zone of the host: --dns-hook COMMAND. It is run as COMMAND present HOST VALUE, and afterwards as COMMAND cleanup HOST VALUE"))?;
    let (account, created) = account_key(home, request.scope, &request.settings.directory, rng, request.new_account)?;
    if created {
        say(err, &format!("a new account key for {} is in {}", host_of(&request.settings.directory), account_file(home, request.scope, &request.settings.directory)?.display()));
    }
    let certificate_key = Es256Key::generate(rng).map_err(|_| fail(exit::FAILED, "entropy", "the random source of this computer did not answer"))?;
    let mut client = Client::new(transport, &account, request.settings.clone(), sleep)?;
    let chain = client.issue(request.names, &certificate_key, Proof::Dns01(dns), err)?;
    let bundle = certs::join_bundle(&chain, key_pem(&certificate_key).as_bytes());
    certs::check(&bundle, request.limits, Policy::Hybrid, request.now, Some(host))?;
    {
        let _lock = home.lock()?;
        perm::make_private_dir(&acme_dir(home))?;
        perm::write_file(&saved, &bundle, 0o600, true)?;
    }
    Ok(Obtained { bundle, fresh: true })
}

#[cfg(test)]
#[path = "acme_test.rs"]
mod tests;
