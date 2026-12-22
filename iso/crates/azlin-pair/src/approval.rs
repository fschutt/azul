//! What a phone signs so that an image of a server may go live, and the list of the phones that may.
//!
//! * [`Activation`], `azlin-activate-v1`: one image (its name, version, architecture, the hash of its
//!   manifest), one request (its nonce and its times), one phone, and how that phone checked its
//!   owner. The computer writes every line up to [`PHONE_KEYS`], the phone the last three, and the
//!   phone signs all of it.
//! * [`ApproverSet`], `azlin-approvers-v1`: the phones that count, numbered, each list on top of the
//!   one before by its hash. A server walks these lists by rules of its own; this crate reads and
//!   writes them.
//!
//! Both are text, one `key=value` per line in a fixed order, so that a person can read what was
//! signed and one statement has one form. The signature is ECDSA P-256 over SHA-256 ([`SCHEME`]), in
//! DER, as the secure hardware of a phone gives it.

use azul_crypto::compat;

use crate::bytes::{b64, b64_decode, hex, is_sha256_hex, sha256};

/// The one signature scheme a list names and a server checks.
pub const SCHEME: &str = "p256-ecdsa";
/// The first line of an activation.
pub const ACTIVATE_FORMAT: &str = "azlin-activate-v1";
/// The first line of a list of approvers.
pub const APPROVERS_FORMAT: &str = "azlin-approvers-v1";
/// The first line of what every signature over a list covers.
pub const APPROVERS_SIG_DOMAIN: &str = "azlin-approvers-sig-v1";
/// The most phones a list holds.
pub const MAX_APPROVERS: usize = 64;
/// The longest list that is read, in bytes.
pub const MAX_LIST_BYTES: usize = 64 * 1024;
/// The longest activation that is read, in bytes.
pub const MAX_ACTIVATION_BYTES: usize = 16 * 1024;

/// The keys of an activation, in the order they are written.
pub const KEYS: [&str; 17] = [
    "image_slug",
    "version",
    "arch",
    "channel",
    "floor",
    "manifest_sha256",
    "image_sig_key_id",
    "not_after",
    "nonce",
    "created",
    "expires",
    "requester",
    "approver",
    "approver_set",
    "method",
    "tier",
    "approved_at",
];

/// The keys the phone adds, in this order.
pub const PHONE_KEYS: [&str; 3] = ["method", "tier", "approved_at"];

/// The keys the computer writes: [`KEYS`] without [`PHONE_KEYS`].
#[must_use]
pub fn request_keys() -> &'static [&'static str] {
    let [keys @ .., _, _, _] = &KEYS;
    keys
}

fn value_of<'a>(fields: &'a [(&str, String)], key: &str) -> &'a str {
    fields
        .iter()
        .find(|(k, _)| *k == key)
        .map_or("", |(_, v)| v.as_str())
}

fn lines_of(keys: &[&str], fields: &[(&str, String)]) -> String {
    keys.iter()
        .fold(format!("{ACTIVATE_FORMAT}\n"), |mut text, key| {
            text.push_str(&format!("{key}={}\n", value_of(fields, key)));
            text
        })
}

/// The part the computer writes: the first line and every key of [`request_keys`] from `fields`. It is
/// what the phone gets and shows.
#[must_use]
pub fn request_text(fields: &[(&str, String)]) -> String {
    lines_of(request_keys(), fields)
}

/// The whole statement from `fields`, not signed.
#[must_use]
pub fn statement(fields: &[(&str, String)]) -> String {
    lines_of(&KEYS, fields)
}

/// `request` ([`request_text`]) completed by the phone: how it checked its owner, how much that check
/// is worth, and when. These are the bytes it signs.
#[must_use]
pub fn complete(request: &str, method: &str, tier: &str, approved_at: i64) -> String {
    format!("{request}method={method}\ntier={tier}\napproved_at={approved_at}\n")
}

/// Whether the id of a release key is that of a key made for tests. Servers of people take no image of
/// such a key, so a stand-in for a phone may approve one.
#[must_use]
pub fn is_test_key_id(id: &str) -> bool {
    id.starts_with("test-")
}

/// The file of an approval: the signed statement, then `sig=<the DER signature in base64>`.
#[must_use]
pub fn activation_file(signed: &str, der: &[u8]) -> String {
    format!("{signed}sig={}\n", b64(der))
}

/// Splits a signed text at its last line, `sig=<base64>\n`: the signed part and the signature.
#[must_use]
pub fn split_signature(text: &str) -> Option<(&str, Vec<u8>)> {
    let at = text.rfind("sig=")?;
    let (signed, line) = text.split_at_checked(at)?;
    if !signed.is_empty() && !signed.ends_with('\n') {
        return None;
    }
    let sig = line.strip_prefix("sig=")?.strip_suffix('\n')?;
    Some((signed, b64_decode(sig)?))
}

/// An activation as it was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Activation {
    /// Every `key=value`, in the order of [`KEYS`].
    pub fields: Vec<(String, String)>,
    /// The bytes the phone signed: everything before the `sig=` line.
    pub signed: Vec<u8>,
    /// The signature, in DER.
    pub sig: Vec<u8>,
}

impl Activation {
    /// The value of `key`, empty for a key it does not have.
    #[must_use]
    pub fn get(&self, key: &str) -> &str {
        self.fields
            .iter()
            .find(|(k, _)| k == key)
            .map_or("", |(_, v)| v.as_str())
    }

    /// The value of `key` as a number.
    ///
    /// # Errors
    ///
    /// Which key is no number.
    pub fn number(&self, key: &str) -> Result<i64, String> {
        self.get(key)
            .parse()
            .map_err(|_| format!("approval: {key} is not a number"))
    }

    /// Reads the file of an approval: the first line, every key of [`KEYS`] once and in order, the
    /// `sig=` line, each line ended by a newline, and nothing else.
    ///
    /// # Errors
    ///
    /// What is wrong with it.
    pub fn parse(text: &str) -> Result<Activation, String> {
        if text.len() > MAX_ACTIVATION_BYTES {
            return Err("approval: too long".into());
        }
        let (signed, sig) =
            split_signature(text).ok_or("approval: it ends with the line sig=<base64>")?;
        let mut lines = signed.split_terminator('\n');
        if lines.next() != Some(ACTIVATE_FORMAT) {
            return Err(format!("approval: not {ACTIVATE_FORMAT}"));
        }
        let mut fields = Vec::with_capacity(KEYS.len());
        for key in KEYS {
            let line = lines
                .next()
                .ok_or_else(|| format!("approval: {key}= is missing"))?;
            let value = line
                .strip_prefix(key)
                .and_then(|rest| rest.strip_prefix('='))
                .ok_or_else(|| format!("approval: {key}= expected, found {line:?}"))?;
            fields.push((key.to_string(), value.to_string()));
        }
        if lines.next().is_some() {
            return Err("approval: lines after approved_at".into());
        }
        Ok(Activation {
            fields,
            signed: signed.as_bytes().to_vec(),
            sig,
        })
    }
}

/// The approvals of a file that holds several, one after the other: each starts with the first line of
/// an activation.
#[must_use]
pub fn split_approvals(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in text.split_inclusive('\n') {
        if line.trim_end() == ACTIVATE_FORMAT || out.is_empty() {
            out.push(String::new());
        }
        if let Some(current) = out.last_mut() {
            current.push_str(line);
        }
    }
    out.retain(|approval| !approval.trim().is_empty());
    out
}

/// One phone of a list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Approver {
    /// The id of the phone.
    pub device_id: String,
    /// Its approval key: a P-256 point, uncompressed (65 bytes).
    pub public_key: Vec<u8>,
    /// When it was added, seconds since 1970.
    pub added: i64,
    /// A name for people.
    pub name: String,
}

impl Approver {
    /// Its line in a list.
    #[must_use]
    pub fn line(&self) -> String {
        format!(
            "approver={} {SCHEME} {} {} {}\n",
            self.device_id,
            b64(&self.public_key),
            self.added,
            self.name
        )
    }
}

/// The text of list `seq` on top of the list with the hash `prev_sha256` (none for the first one),
/// naming `approvers` in this order.
#[must_use]
pub fn approvers_document(seq: u64, prev_sha256: Option<&str>, approvers: &[Approver]) -> String {
    let head = format!(
        "{APPROVERS_FORMAT}\nseq={seq}\nprev_sha256={}\n",
        prev_sha256.unwrap_or("none")
    );
    approvers.iter().fold(head, |mut doc, approver| {
        doc.push_str(&approver.line());
        doc
    })
}

/// A list of approvers as it was read. Reading it says nothing about who signed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApproverSet {
    pub seq: u64,
    /// The hash of the text of the list before; `None` for the first one.
    pub prev_sha256: Option<String>,
    pub approvers: Vec<Approver>,
    /// The text, which `prev_sha256` of the next list names by its hash.
    pub doc: String,
}

impl ApproverSet {
    /// The SHA-256 of the text, in hexadecimal.
    #[must_use]
    pub fn sha256(&self) -> String {
        hex(&sha256(self.doc.as_bytes()))
    }

    /// The phone with the id `device_id`.
    #[must_use]
    pub fn approver(&self, device_id: &str) -> Option<&Approver> {
        self.approvers.iter().find(|a| a.device_id == device_id)
    }

    /// Whether this list is the one right after `previous`.
    #[must_use]
    pub fn follows(&self, previous: &ApproverSet) -> bool {
        previous.seq.checked_add(1) == Some(self.seq)
            && self.prev_sha256.as_deref() == Some(previous.sha256().as_str())
    }

    /// Reads a list: `seq=<n>` from 1, `prev_sha256=<hash or none>`, then one line per phone,
    /// `approver=<id> p256-ecdsa <key in base64> <added> <name>`.
    ///
    /// # Errors
    ///
    /// What is wrong with it.
    pub fn parse(doc: &str) -> Result<ApproverSet, String> {
        if doc.len() > MAX_LIST_BYTES {
            return Err("approver list: too long".into());
        }
        let mut lines = doc.split_terminator('\n');
        if lines.next() != Some(APPROVERS_FORMAT) || !doc.ends_with('\n') {
            return Err(format!("approver list: not {APPROVERS_FORMAT}"));
        }
        let seq: u64 = lines
            .next()
            .and_then(|line| line.strip_prefix("seq="))
            .and_then(|n| n.parse().ok())
            .filter(|seq| *seq >= 1)
            .ok_or("approver list: seq=<n> from 1")?;
        let prev = lines
            .next()
            .and_then(|line| line.strip_prefix("prev_sha256="))
            .ok_or("approver list: prev_sha256= is missing")?;
        let prev_sha256 = match (seq, prev) {
            (1, "none") => None,
            (2.., hash) if is_sha256_hex(hash) => Some(hash.to_ascii_lowercase()),
            _ => {
                return Err("approver list: the first one has prev_sha256=none, every later one the hash of the one before".into())
            }
        };
        let mut approvers: Vec<Approver> = Vec::new();
        for line in lines {
            let approver = parse_approver(line)?;
            if approvers.iter().any(|a| a.device_id == approver.device_id) {
                return Err(format!(
                    "approver list: device {:?} twice",
                    approver.device_id
                ));
            }
            if approvers.len() == MAX_APPROVERS {
                return Err(format!("approver list: more than {MAX_APPROVERS} phones"));
            }
            approvers.push(approver);
        }
        Ok(ApproverSet {
            seq,
            prev_sha256,
            approvers,
            doc: doc.to_string(),
        })
    }
}

fn parse_approver(line: &str) -> Result<Approver, String> {
    let rest = line
        .strip_prefix("approver=")
        .ok_or_else(|| format!("approver list: {line:?} is not an approver= line"))?;
    let mut parts = rest.splitn(5, ' ');
    let (Some(id), Some(scheme), Some(key), Some(added)) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(format!("approver list: {line:?}"));
    };
    if id.is_empty() {
        return Err("approver list: a device without an id".into());
    }
    if scheme != SCHEME {
        return Err(format!(
            "approver list: {id}: scheme {scheme}, not {SCHEME}"
        ));
    }
    let public_key = b64_decode(key)
        .filter(|key| is_public_key(key))
        .ok_or_else(|| format!("approver list: {id}: not a P-256 public key"))?;
    let added = added
        .parse()
        .map_err(|_| format!("approver list: {id}: added"))?;
    let name = parts.next().unwrap_or("").to_string();
    Ok(Approver {
        device_id: id.to_string(),
        public_key,
        added,
        name,
    })
}

/// What a signature over a list covers: its own first line, so that no signature over a list is one
/// over anything else, then the text of the list.
#[must_use]
pub fn approvers_message(doc: &str) -> Vec<u8> {
    let mut message = format!("{APPROVERS_SIG_DOMAIN}\n").into_bytes();
    message.extend_from_slice(doc.as_bytes());
    message
}

/// The signature line of a phone under a list: `approver <id> <the DER signature in base64>`.
#[must_use]
pub fn approver_sig_line(device_id: &str, der: &[u8]) -> String {
    format!("approver {device_id} {}\n", b64(der))
}

/// Whether `key` is a P-256 public key: the 65 bytes of an uncompressed point on the curve.
#[must_use]
pub fn is_public_key(key: &[u8]) -> bool {
    compat::es256_public_check(key)
}

/// Whether `der` is a signature of `message` by the approval key `public_key`. Anything malformed is not.
#[must_use]
pub fn verify(public_key: &[u8], message: &[u8], der: &[u8]) -> bool {
    compat::es256_verify_der(public_key, message, der)
}

#[cfg(test)]
#[path = "approval_test.rs"]
mod approval_test;
