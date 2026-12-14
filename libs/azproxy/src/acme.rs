//! A certificate from a certificate authority over ACME (RFC 8555), asked for from the owner's computer: `azproxy cert --acme`.
//!
//! **What is asked, in this order.** The directory of the authority (GET). A nonce (HEAD). The account (newAccount; the same key
//! gets the same account again, so nothing but the key file is kept). The order for one host name (newOrder). The authorization,
//! and in it the challenge `dns-01`: the person's own command puts the text record `_acme-challenge.HOST` in the zone of the
//! host ([`CommandHook`]), the authority is told to look, and the authorization is read until it is valid. Then the certificate
//! request is sent (finalize), the order is read until it is valid, and the chain is downloaded as PEM text. Every request after the
//! first is signed as a JWS with the account key, with a fresh nonce; an answer `badNonce` is asked again with the nonce it brings.
//!
//! **The keys.** The account key is an ES256 key (ECDSA on P-256 with SHA-256): the authority fixes it, RFC 8555 names no other
//! algorithm that every authority takes, and nothing else of the page path depends on it. The key of the certificate is another key,
//! also ES256 (a certificate for browsers is a classical one, whatever the proxy's own keys are). Both come from `azlin-crypto`
//! (suite `compat-acme-es256`); this file names no primitive. The files that hold them are in `<home>/acme/` with the mode 0600,
//! are never printed and never logged, and the account key is written once and then read.
//!
//! **What it does not do.** No other challenge (a host that cannot publish a text record is not served by this), no wildcard, no
//! renewal without a person (a person runs the command again; a certificate with at least [`RENEW_DAYS`] days left is not asked
//! for again unless `--renew` says so), no revocation, no account change.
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
use azul_storage::{CallLimits, HttpCall, HttpReply, Method, Transport};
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
/// The days a saved certificate must have left to be put in place again without asking the authority.
pub const RENEW_DAYS: u64 = 30;
/// The seconds the person's command may take.
pub const HOOK_SECONDS: u64 = 120;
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

fn url_ok(text: &str) -> bool {
    text.starts_with("https://") && text.len() <= URL_MAX && text.bytes().all(|byte| (0x21..=0x7e).contains(&byte))
}

/// The host part of an `https` URL, for a sentence.
fn host_of(url: &str) -> &str {
    let rest = url.strip_prefix("https://").unwrap_or(url);
    rest.split(['/', '?', '#']).next().unwrap_or(rest)
}

/// What an authority wrote, as words: control characters made into spaces, spaces in a row one, at most [`SAID_MAX`] bytes.
fn words(text: &str) -> String {
    let mut line = String::new();
    for word in text.split(|c: char| c.is_control() || c.is_whitespace()).filter(|word| !word.is_empty()) {
        if line.len() + word.len() + 1 > SAID_MAX {
            break;
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    line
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

fn pem(label: &str, der: &[u8]) -> Zeroizing<String> {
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

fn der(tag: u8, content: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    out.extend(der_length(content.len()));
    out.extend_from_slice(content);
    out
}

fn sequence(parts: &[Vec<u8>]) -> Vec<u8> {
    der(0x30, &parts.concat())
}

/// id-ecPublicKey (1.2.840.10045.2.1).
static OID_EC_PUBLIC_KEY: [u8; 7] = [0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x02, 0x01];
/// prime256v1 (1.2.840.10045.3.1.7).
static OID_P256: [u8; 8] = [0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x01, 0x07];
/// ecdsa-with-SHA256 (1.2.840.10045.4.3.2).
static OID_ECDSA_SHA256: [u8; 8] = [0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x02];
/// extensionRequest (1.2.840.113549.1.9.14).
static OID_EXTENSION_REQUEST: [u8; 9] = [0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x0E];
/// subjectAltName (2.5.29.17).
static OID_SUBJECT_ALT_NAME: [u8; 3] = [0x55, 0x1D, 0x11];
/// commonName (2.5.4.3).
static OID_COMMON_NAME: [u8; 3] = [0x55, 0x04, 0x03];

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

fn spki(key: &Es256Key) -> Vec<u8> {
    sequence(&[sequence(&[der(0x06, &OID_EC_PUBLIC_KEY), der(0x06, &OID_P256)]), der(0x03, &[&[0u8][..], &key.public_sec1()[..]].concat())])
}

/// A certificate request (PKCS#10, RFC 2986) for `host`, signed with `key`: the subject is the common name when the host fits in one (64
/// bytes), and the host is the one name in the extension `subjectAltName`, which is what an authority reads.
///
/// # Errors
///
/// A failure (1, `acme-sign`) when the key does not sign, which a valid key does not do.
pub fn certificate_request(key: &Es256Key, host: &str) -> Result<Vec<u8>, Failure> {
    let subject = if host.len() <= 64 { sequence(&[der(0x31, &sequence(&[der(0x06, &OID_COMMON_NAME), der(0x0C, host.as_bytes())]))]) } else { sequence(&[]) };
    let names = sequence(&[der(0x82, host.as_bytes())]);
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

/// The command the person gave with `--dns-hook`: `COMMAND present HOST VALUE` and `COMMAND cleanup HOST VALUE`. The command is started
/// as it is, without a shell; HOST and VALUE are two words of its argument list (HOST was checked to be a host name, VALUE is base64url
/// text that this program made). It has `timeout` to end, and is stopped when it does not.
#[derive(Debug, Clone)]
pub struct CommandHook {
    pub program: PathBuf,
    pub timeout: Duration,
}

impl CommandHook {
    #[must_use]
    pub fn new(program: impl Into<PathBuf>) -> CommandHook {
        CommandHook { program: program.into(), timeout: Duration::from_secs(HOOK_SECONDS) }
    }

    fn run(&self, action: &str, host: &str, value: &str) -> Result<(), Failure> {
        if !valid_name(host) {
            return Err(Failure::usage(format!("{host:?} is not a host name for a certificate: lower case letters, digits, - and . with at least one dot")));
        }
        let shown = self.program.display();
        let mut child = Command::new(&self.program)
            .arg(action)
            .arg(host)
            .arg(value)
            .stdin(Stdio::null())
            .stdout(Stdio::from(std::io::stderr()))
            .stderr(Stdio::inherit())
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
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(fail(
                        exit::TRY_LATER,
                        "dns-hook-timeout",
                        format!("the command {shown} {action} {host} VALUE did not end in {} seconds and was stopped. It must return when the record is in the zone", self.timeout.as_secs()),
                    ));
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(50)),
                Err(error) => return Err(fail(exit::FAILED, "dns-hook-failed", format!("the command {shown} could not be waited for: {error}"))),
            }
        }
    }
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
    terms: Option<String>,
}

/// What a person says about the account.
#[derive(Clone, Debug)]
pub struct Settings {
    /// The URL of the directory of the authority.
    pub directory: String,
    /// The address the authority may write to about the certificate (the account's contact), when given.
    pub email: Option<String>,
    /// Whether the person has read the terms of the authority and agrees (`--agree-terms`).
    pub agree_terms: bool,
    /// The seconds to wait after the record is published, before the authority is told to look.
    pub dns_wait: u64,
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
        Ok(Client { transport, account, settings, sleep, directory: None, nonce: None, kid: None })
    }

    fn http(&self, method: Method, url: &str, body: Vec<u8>, content_type: &str, limits: CallLimits, accept: &str) -> Result<HttpReply, Failure> {
        let call = HttpCall {
            method,
            url: url.to_string(),
            headers: vec![("Accept".to_string(), accept.to_string()), ("User-Agent".to_string(), format!("azproxy/{}", env!("CARGO_PKG_VERSION")))],
            body,
            content_type: content_type.to_string(),
            limits,
        };
        self.transport.send(&call).map_err(|why| fail(exit::TRY_LATER, "acme-unreachable", format!("{} cannot be reached: {}", host_of(url), words(&why))))
    }

    /// The failure for an answer that is not the one wanted: the problem document of the authority, as words.
    fn problem(reply: &HttpReply, what: &str) -> Failure {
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
        let reply = self.http(Method::Get, &url, Vec::new(), "", CallLimits::json(), "application/json")?;
        if reply.status != 200 {
            return Err(Self::problem(&reply, "the question for its directory"));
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
            terms: value.get("meta").and_then(|meta| meta.get("termsOfService")).and_then(Value::as_str).map(words),
        };
        self.directory = Some(directory.clone());
        Ok(directory)
    }

    fn fresh_nonce(&mut self) -> Result<String, Failure> {
        if let Some(nonce) = self.nonce.take() {
            return Ok(nonce);
        }
        let url = self.directory()?.new_nonce;
        let reply = self.http(Method::Head, &url, Vec::new(), "", CallLimits::json(), "*/*")?;
        if !matches!(reply.status, 200 | 204) {
            return Err(Self::problem(&reply, "the question for a nonce"));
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
    fn post(&mut self, url: &str, payload: Option<&str>, limits: CallLimits, accept: &str) -> Result<HttpReply, Failure> {
        let mut tries = 0;
        loop {
            let nonce = self.fresh_nonce()?;
            let body = self.jws(url, &nonce, payload)?;
            let reply = self.http(Method::Post, url, body.into_bytes(), "application/jose+json", limits, accept)?;
            self.keep_nonce(&reply);
            if reply.status == 400 && tries < BAD_NONCE_RETRIES && Self::problem_name(&reply).ends_with(":badNonce") {
                tries += 1;
                continue;
            }
            return Ok(reply);
        }
    }

    fn post_json(&mut self, url: &str, payload: Option<&str>, wanted: &[u16], what: &str) -> Result<(Value, HttpReply), Failure> {
        let reply = self.post(url, payload, CallLimits::json(), "application/json")?;
        if !wanted.contains(&reply.status) {
            return Err(Self::problem(&reply, what));
        }
        let value = serde_json::from_slice(&reply.body).map_err(|_| fail(exit::FAILED, "acme-answer", format!("the answer to {what} is not a JSON document")))?;
        Ok((value, reply))
    }

    /// Makes the account, or finds the one of this key. Returns its URL.
    fn account_url(&mut self) -> Result<String, Failure> {
        if let Some(kid) = &self.kid {
            return Ok(kid.clone());
        }
        let directory = self.directory()?;
        if let Some(terms) = &directory.terms {
            if !self.settings.agree_terms {
                return Err(Failure::usage(format!("the certificate authority has terms of service ({terms}). Read them, and if you agree add --agree-terms")));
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

    /// Asks for a certificate for `host` with the key `key` and returns the chain as PEM text (the certificate of the host first).
    ///
    /// `dns` puts the record in the zone; it is asked to take it away again whether the proof worked or not. Progress goes to `err`, a
    /// line for each step.
    ///
    /// # Errors
    ///
    /// A failure for each step that is refused (2) or cannot be reached or must be tried later (75), with the words of the authority.
    pub fn issue(&mut self, host: &str, key: &Es256Key, dns: &mut dyn DnsHook, err: &mut dyn Write) -> Result<Vec<u8>, Failure> {
        if !valid_name(host) {
            return Err(Failure::usage(format!("{:?} is not a host name for a certificate: lower case letters, digits, - and . with at least one dot", words(host))));
        }
        let directory = self.directory()?;
        say(err, &format!("[1/5] asking {} for the account of this computer's key", host_of(&self.settings.directory)));
        self.account_url()?;
        say(err, &format!("[2/5] ordering a certificate for {host}"));
        let (order, reply) = self.post_json(&directory.new_order, Some(format!("{{\"identifiers\":[{{\"type\":\"dns\",\"value\":{}}}]}}", Value::String(host.to_string())).as_str()), &[201], "the order")?;
        let order_url = reply.header("location").map(str::trim).filter(|url| url_ok(url)).ok_or_else(|| fail(exit::FAILED, "acme-answer", "the order has no Location that is an https address"))?.to_string();
        let finalize = order.get("finalize").and_then(Value::as_str).filter(|url| url_ok(url)).ok_or_else(|| fail(exit::FAILED, "acme-answer", "the order has no finalize that is an https address"))?.to_string();
        let authorizations: Vec<String> = order.get("authorizations").and_then(Value::as_array).map(|list| list.iter().filter_map(Value::as_str).filter(|url| url_ok(url)).map(str::to_string).collect()).unwrap_or_default();
        if authorizations.is_empty() {
            return Err(fail(exit::FAILED, "acme-answer", "the order names no authorization that is an https address"));
        }
        for (index, authorization) in authorizations.iter().enumerate() {
            say(err, &format!("[3/5] proving that {host} is yours ({} of {}): the record {} is put in the zone by your command", index + 1, authorizations.len(), record_name(host)));
            self.prove(host, authorization, dns, err)?;
        }
        say(err, "[4/5] sending the certificate request");
        self.poll(&order_url, "the order", &["ready", "valid"], &["pending", "processing"])?;
        let request = certificate_request(key, host)?;
        let (finished, _) = self.post_json(&finalize, Some(format!("{{\"csr\":\"{}\"}}", base64url(&request)).as_str()), &[200], "the certificate request")?;
        let order = if finished.get("status").and_then(Value::as_str) == Some("valid") { finished } else { self.poll(&order_url, "the order", &["valid"], &["processing", "ready"])? };
        say(err, "[5/5] fetching the certificate");
        let certificate = order.get("certificate").and_then(Value::as_str).filter(|url| url_ok(url)).ok_or_else(|| fail(exit::FAILED, "acme-answer", "the finished order has no certificate that is an https address"))?.to_string();
        let reply = self.post(&certificate, None, CallLimits::object(CHAIN_MAX), "application/pem-certificate-chain")?;
        if reply.status != 200 {
            return Err(Self::problem(&reply, "the question for the certificate"));
        }
        let text = String::from_utf8(reply.body).map_err(|_| fail(exit::FAILED, "acme-answer", "the certificate is not text"))?;
        if !text.contains("-----BEGIN CERTIFICATE-----") {
            return Err(fail(exit::FAILED, "acme-answer", "the answer for the certificate holds no PEM certificate"));
        }
        Ok(text.into_bytes())
    }

    /// One authorization: the challenge `dns-01`, the record, the authority's look, the wait for `valid`. The record is taken away
    /// again in every case.
    fn prove(&mut self, host: &str, authorization: &str, dns: &mut dyn DnsHook, err: &mut dyn Write) -> Result<(), Failure> {
        let (value, _) = self.post_json(authorization, None, &[200], "the authorization")?;
        let status = value.get("status").and_then(Value::as_str).unwrap_or("");
        if status == "valid" {
            return Ok(());
        }
        if status != "pending" {
            return Err(Self::why_not(&value, "the authorization", status));
        }
        let challenges = value.get("challenges").and_then(Value::as_array).cloned().unwrap_or_default();
        let challenge = challenges.iter().find(|challenge| challenge.get("type").and_then(Value::as_str) == Some("dns-01")).ok_or_else(|| {
            let offered: Vec<String> = challenges.iter().filter_map(|challenge| challenge.get("type").and_then(Value::as_str)).map(words).collect();
            fail(exit::REFUSED, "acme-no-dns-challenge", format!("the authority offers no dns-01 challenge for {host} (it offers: {}). This program proves a host by a text record only", if offered.is_empty() { "nothing".to_string() } else { offered.join(", ") }))
        })?;
        let url = challenge.get("url").and_then(Value::as_str).filter(|url| url_ok(url)).ok_or_else(|| fail(exit::FAILED, "acme-answer", "the challenge has no url that is an https address"))?.to_string();
        let token = challenge.get("token").and_then(Value::as_str).filter(|token| !token.is_empty() && token.len() <= 256 && token.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')).ok_or_else(|| fail(exit::FAILED, "acme-answer", "the challenge has no token of base64url characters"))?;
        let record = record_value(token, self.account);
        dns.present(host, &record).inspect_err(|_| {
            let _ = dns.cleanup(host, &record);
        })?;
        let outcome = self.look(host, &url, authorization);
        if let Err(failure) = dns.cleanup(host, &record) {
            say(err, &format!("azproxy: the record {} may still be in the zone: {}", record_name(host), failure.message));
        }
        outcome
    }

    fn look(&mut self, host: &str, challenge: &str, authorization: &str) -> Result<(), Failure> {
        let waited = self.settings.dns_wait.min(DNS_WAIT_MAX);
        if waited > 0 {
            (self.sleep)(waited);
        }
        self.post_json(challenge, Some("{}"), &[200], &format!("the proof for {host}"))?;
        self.poll(authorization, &format!("the authorization of {host}"), &["valid"], &["pending", "processing"]).map(|_| ())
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

/// The folder of the files of this program's dealings with authorities.
#[must_use]
pub fn acme_dir(home: &Home) -> PathBuf {
    home.dir().join("acme")
}

/// The file of the account key for an authority.
///
/// # Errors
///
/// A usage failure (64) for a directory URL whose host is not a name.
pub fn account_file(home: &Home, directory: &str) -> Result<PathBuf, Failure> {
    Ok(acme_dir(home).join(format!("account-{}.key", directory_stem(directory)?)))
}

/// The file that keeps the last certificate and its key for a host (the chain, then the key, mode 0600): what is put on the servers, and
/// what a second run puts there again when the first did not reach them all.
#[must_use]
pub fn bundle_file(home: &Home, host: &str) -> PathBuf {
    acme_dir(home).join(format!("certificate-{host}.pem"))
}

fn read_key(path: &Path, what: &str) -> Result<Es256Key, Failure> {
    perm::check_private(path, what)?;
    let bytes = Zeroizing::new(perm::read_capped(path, KEY_FILE_MAX)?);
    let text = std::str::from_utf8(&bytes).map_err(|_| fail(exit::INTEGRITY, "acme-key", format!("{} is not text", path.display())))?;
    key_from_pem(text, &path.display().to_string())
}

/// The account key for an authority: the one in the file, or a new one that is written (once, under the lock of the folder) when there
/// is none. The second value is true for a new key.
///
/// # Errors
///
/// A failure for a file that is not a key of this program, one that other users can read (the mode is the check), or the disk.
pub fn account_key(home: &Home, directory: &str, rng: &mut dyn Rng) -> Result<(Es256Key, bool), Failure> {
    let path = account_file(home, directory)?;
    let what = format!("the account key for {}", host_of(directory));
    if path.exists() {
        return Ok((read_key(&path, &what)?, false));
    }
    let _lock = home.lock()?;
    if path.exists() {
        return Ok((read_key(&path, &what)?, false));
    }
    let key = Es256Key::generate(rng).map_err(|_| fail(exit::FAILED, "entropy", "the random source of this computer did not answer"))?;
    perm::make_private_dir(&acme_dir(home))?;
    perm::write_file(&path, key_pem(&key).as_bytes(), 0o600, false)?;
    Ok((key, true))
}

/// What a request for a certificate needs besides the home and the transport.
pub struct Request<'a> {
    pub host: &'a str,
    pub settings: Settings,
    /// Ask again even when the saved certificate has [`RENEW_DAYS`] days left or more.
    pub renew: bool,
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

/// The certificate for `request.host`: the saved one when it names the host and has at least [`RENEW_DAYS`] days left (and `renew` is not
/// set), else a new one from the authority, which is checked as any pair is checked before it is saved (mode 0600) in
/// [`bundle_file`].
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
            if loaded.days_left(request.now) >= RENEW_DAYS {
                say(err, &format!("the certificate for {host} that was asked for before has {} days left: it is used again (--renew asks the authority for a new one)", loaded.days_left(request.now)));
                return Ok(Obtained { bundle: bytes, fresh: false });
            }
        }
    }
    let dns = dns.ok_or_else(|| Failure::usage("cert --acme: say how the text record is put in the zone of the host: --dns-hook COMMAND. It is run as COMMAND present HOST VALUE, and afterwards as COMMAND cleanup HOST VALUE"))?;
    let (account, created) = account_key(home, &request.settings.directory, rng)?;
    if created {
        say(err, &format!("a new account key for {} is in {}", host_of(&request.settings.directory), account_file(home, &request.settings.directory)?.display()));
    }
    let certificate_key = Es256Key::generate(rng).map_err(|_| fail(exit::FAILED, "entropy", "the random source of this computer did not answer"))?;
    let mut client = Client::new(transport, &account, request.settings.clone(), sleep)?;
    let chain = client.issue(host, &certificate_key, dns, err)?;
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
