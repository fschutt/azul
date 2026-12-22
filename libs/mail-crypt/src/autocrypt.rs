//! Keys that travel with mail: the `Autocrypt` field of a message and the `Autocrypt-Gossip` fields inside
//! an encrypted one (Autocrypt level 1, version 1.1).
//!
//! These fields are not signed: whoever can write a mail in somebody's name can write a key into it.
//! So a key from here is used when nothing is known of a contact (first use), and a second, different one
//! is only ever shown ([`crate::keybook`]).

use base64::{engine::general_purpose::STANDARD, Engine as _};

use crate::{
    address,
    engine::Cert,
    error::Error,
    limits::Limits,
    mime::{from_base64, Entity},
};

/// What an `Autocrypt` field says.
#[derive(Clone, PartialEq, Eq)]
pub struct Header {
    /// The address, normalised.
    pub address: String,
    /// `prefer-encrypt=mutual`: the sender wishes encrypted answers.
    pub prefers_encryption: bool,
    /// The public key, binary, not looked at yet.
    pub key: Vec<u8>,
}

impl core::fmt::Debug for Header {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Header")
            .field("address", &self.address)
            .field("prefers_encryption", &self.prefers_encryption)
            .field("key", &self.key.len())
            .finish()
    }
}

/// Reads the value of an `Autocrypt` or `Autocrypt-Gossip` field.
///
/// # Errors
///
/// `Malformed` for a field level 1 calls invalid: no `addr` or `keydata`, an attribute twice, one it
/// does not know and that does not start with `_`. `TooLarge` above the cap.
pub fn parse(value: &str, limits: &Limits) -> Result<Header, Error> {
    const BAD: Error = Error::Malformed("autocrypt");
    crate::error::cap("autocrypt", value.len(), limits.autocrypt_header)?;
    let (mut addr, mut prefers, mut key) = (None, None, None);
    for attribute in value.split(';') {
        if attribute.trim().is_empty() {
            continue;
        }
        let (name, content) = attribute.split_once('=').ok_or(BAD)?;
        let (name, content) = (name.trim(), content.trim());
        let twice = match name {
            "addr" => addr.replace(address::normal(content).ok_or(BAD)?).is_some(),
            "prefer-encrypt" => prefers.replace(content == "mutual").is_some(),
            "keydata" => key.replace(from_base64(content.as_bytes())?).is_some(),
            other if other.starts_with('_') => false,
            _ => return Err(BAD),
        };
        if twice {
            return Err(BAD);
        }
    }
    match (addr, key) {
        (Some(address), Some(key)) if !key.is_empty() => Ok(Header { address, prefers_encryption: prefers.unwrap_or(false), key }),
        _ => Err(BAD),
    }
}

/// The `Autocrypt` field of a received message that counts: the only valid one whose address is the
/// sender's. `None` when there is none, when two are valid, when the sender is not one address, and for
/// a report of a mail server (`multipart/report`).
#[must_use]
pub fn of_message(message: &Entity<'_>, limits: &Limits) -> Option<Header> {
    let from = message.one("from").ok().flatten().and_then(|f| address::single(&f.value()))?;
    if message.content_type().is_ok_and(|ct| ct.kind == "multipart/report") {
        return None;
    }
    let mut valid =
        message.all("autocrypt").take(limits.gossip).filter_map(|field| parse(&field.value(), limits).ok()).filter(|header| header.address == from);
    let first = valid.next();
    if valid.next().is_some() {
        return None;
    }
    first
}

/// The keys of the other recipients inside an encrypted message. Only for an address in the To or Cc of
/// the message (`addresses`), only the only valid one for an address, and never the sender's own.
#[must_use]
pub fn gossip(payload: &Entity<'_>, addresses: &[String], from: &str, limits: &Limits) -> Vec<Header> {
    let found: Vec<Header> = payload
        .all("autocrypt-gossip")
        .take(limits.gossip)
        .filter_map(|field| parse(&field.value(), limits).ok())
        .filter(|header| !address::same(&header.address, from) && addresses.iter().any(|a| address::same(a, &header.address)))
        .collect();
    found.iter().filter(|h| found.iter().filter(|o| o.address == h.address).count() == 1).cloned().collect()
}

/// The value of an `Autocrypt` field, folded: `cert` is the key reduced to `address`
/// ([`crate::engine::Engine::only_address`]).
///
/// # Errors
///
/// `Refused` for an address that is none, `TooLarge` for a key that no reader would take.
pub fn field(address: &str, cert: &Cert, prefers_encryption: bool, limits: &Limits) -> Result<String, Error> {
    let address = address::normal(address).ok_or(Error::Refused("address"))?;
    let key = STANDARD.encode(&cert.data);
    crate::error::cap("autocrypt", key.len() + address.len() + 64, limits.autocrypt_header)?;
    let mut out = format!("addr={address}; {}keydata=", if prefers_encryption { "prefer-encrypt=mutual; " } else { "" });
    for (at, c) in key.char_indices() {
        if at % 72 == 0 {
            out.push_str("\r\n ");
        }
        out.push(c);
    }
    Ok(out)
}

/// The `Autocrypt-Gossip` line for one recipient, for the inside of an encrypted message. It is one line:
/// nobody but the recipients' programs reads it, and it never meets a mail server unencrypted.
///
/// # Errors
///
/// As [`field`].
pub fn gossip_line(address: &str, cert: &Cert, limits: &Limits) -> Result<String, Error> {
    Ok(format!("Autocrypt-Gossip: {}", field(address, cert, false, limits)?.replace("\r\n ", "")))
}

/// What the state machine keeps of a contact (level 1, section 2.3).
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Peer {
    /// The date of the newest message with a valid field.
    pub stamp: i64,
    /// The date of the newest message at all.
    pub last_seen: i64,
    pub prefers_encryption: bool,
}

/// How long after the last `Autocrypt` field a contact counts as someone who still uses it: 35 days.
const STALE_AFTER: i64 = 35 * 24 * 3600;

impl Peer {
    /// Takes note of a message dated `sent` (its `Date`, a date in the future counts as `now`), with
    /// or without a field. `true` when the field is the newest seen and its key counts.
    pub fn saw(&mut self, sent: i64, now: i64, header: Option<&Header>) -> bool {
        let date = sent.min(now);
        if date < self.stamp {
            return false;
        }
        self.last_seen = self.last_seen.max(date);
        let Some(header) = header else {
            return false;
        };
        self.stamp = date;
        self.prefers_encryption = header.prefers_encryption;
        true
    }

    /// Whether the key may be out of use: the contact wrote without the field for a long time.
    #[must_use]
    pub fn is_stale(&self) -> bool {
        self.last_seen.saturating_sub(self.stamp) > STALE_AFTER
    }
}

#[cfg(test)]
#[path = "autocrypt_test.rs"]
mod autocrypt_test;
