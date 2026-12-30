//! Whom the servers of a cluster ask for the time.
//!
//! A server never trusts its own clock alone: before the bytes of a deleted file go, it asks time servers that sign their answers
//! (Roughtime, RFC 10049). A release comes with a list of them, and the operator can name others here.
//!
//! The list stands in the signed map, and not in a setting of the database. An example of why: the payments service can write settings
//! that count, because it holds one of their keys. Somebody who breaks into it could name three time servers of his own, say that
//! ninety days have passed, and every deleted file would be gone at once. The map is signed by the operator alone, every server has
//! the same one, and none goes back to an older one.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::net::IpAddr;

use azul_crypto::compat::{ed25519_public_check, Ed25519Public};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde::{Deserialize, Serialize};

/// The longest list.
pub const MAX_SERVERS: usize = 32;
/// A list has servers of so many operators at least: when one of three lies, the other two agree against it.
pub const MIN_OPERATORS: usize = 3;
/// The most characters of an operator's name.
const OPERATOR_MAX: usize = 64;
/// The most characters of the name of a host (RFC 1035).
const HOST_MAX: usize = 253;
/// The most characters of one part of it.
const LABEL_MAX: usize = 63;

/// Whom the servers ask.
///
/// Written `"of_the_program"`, or `{"these":[{"operator":"one","host":"time.one.example","key":"…"}, …]}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimeServers {
    /// The list that comes with the release. This is how every cluster begins.
    OfTheProgram,
    /// These and no others.
    These(Vec<TimeServer>),
}

/// One time server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TimeServer {
    /// Who runs it, in small letters: "One" beside "one" would count as two operators.
    pub operator: String,
    /// Its name or its address, `time.one.example` or `2001:db8::7`. There is no port: the servers send such questions to the port of
    /// Roughtime and to no other.
    pub host: String,
    /// Its long-term key, as its operator publishes it.
    pub key: TimeKey,
}

/// The long-term key of a time server: 32 bytes of Ed25519, written in base64.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct TimeKey([u8; 32]);

/// A text that is no such key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the key of a time server is 32 bytes in base64")]
pub struct NotATimeKey;

/// Why a list is refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ListFault {
    #[error("{0} time servers are too many, a map has {MAX_SERVERS} at most")]
    TooMany(usize),
    #[error("the time servers have {0} different operators, and {MIN_OPERATORS} are the least")]
    TooFewOperators(usize),
    #[error("{0:?} does not name who runs a time server: 1 to {OPERATOR_MAX} characters in small letters, without a space at an end")]
    Operator(String),
    #[error("{0:?} is no time server: it is a name such as time.example.com or an address, without a port")]
    Host(String),
    #[error("the key of the time server {0} is no public key")]
    NoKey(String),
    #[error("anybody can sign for the key of the time server {0}")]
    WeakKey(String),
    #[error("the time servers {0} and {1} have the same key")]
    SameKey(String, String),
}

impl TimeServers {
    /// Whether a server can work with this list. A map with another one is refused whole, already when the operator signs it: a server
    /// that found out alone would stand without a time.
    ///
    /// # Errors
    /// The first rule that it breaks.
    pub fn check(&self) -> Result<(), ListFault> {
        let servers = match self {
            TimeServers::OfTheProgram => return Ok(()),
            TimeServers::These(servers) => servers,
        };
        if servers.len() > MAX_SERVERS {
            return Err(ListFault::TooMany(servers.len()));
        }
        let mut operators = BTreeSet::new();
        let mut keys = BTreeMap::new();
        for server in servers {
            server.check()?;
            operators.insert(server.operator.as_str());
            if let Some(other) = keys.insert(server.key, &server.host) {
                return Err(ListFault::SameKey(other.clone(), server.host.clone()));
            }
        }
        if operators.len() < MIN_OPERATORS {
            return Err(ListFault::TooFewOperators(operators.len()));
        }
        Ok(())
    }
}

impl TimeServer {
    fn check(&self) -> Result<(), ListFault> {
        if !operator_ok(&self.operator) {
            return Err(ListFault::Operator(self.operator.clone()));
        }
        if !host_ok(&self.host) {
            return Err(ListFault::Host(self.host.clone()));
        }
        match ed25519_public_check(&self.key.0) {
            Ed25519Public::Usable => Ok(()),
            Ed25519Public::SmallOrder => Err(ListFault::WeakKey(self.host.clone())),
            Ed25519Public::NotAPoint => Err(ListFault::NoKey(self.host.clone())),
        }
    }
}

fn operator_ok(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= OPERATOR_MAX
        && name.trim() == name
        && name.to_lowercase() == name
        && !name.chars().any(char::is_control)
}

fn host_ok(host: &str) -> bool {
    if let Ok(ip) = host.parse::<IpAddr>() {
        return !ip.is_unspecified() && !ip.is_multicast();
    }
    let of_a_label = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-';
    let label_ok = |label: &str| {
        (1..=LABEL_MAX).contains(&label.len())
            && label.bytes().all(of_a_label)
            && !label.starts_with('-')
            && !label.ends_with('-')
    };
    // the last part of a name has a letter, so `192.0.2` is a slip and no name
    let last = host.rsplit('.').next().unwrap_or_default();
    host.len() <= HOST_MAX
        && host.split('.').all(label_ok)
        && last.bytes().any(|b| b.is_ascii_lowercase())
}

impl TimeKey {
    #[must_use]
    pub const fn from_bytes(bytes: [u8; 32]) -> TimeKey {
        TimeKey(bytes)
    }

    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// # Errors
    /// Any other text than 32 bytes in base64.
    pub fn parse(text: &str) -> Result<TimeKey, NotATimeKey> {
        let bytes = STANDARD.decode(text).map_err(|_| NotATimeKey)?;
        let bytes = <[u8; 32]>::try_from(bytes.as_slice()).map_err(|_| NotATimeKey)?;
        Ok(TimeKey(bytes))
    }
}

impl fmt::Display for TimeKey {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(&STANDARD.encode(self.0))
    }
}

impl fmt::Debug for TimeKey {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "TimeKey({self})")
    }
}

impl TryFrom<String> for TimeKey {
    type Error = NotATimeKey;

    fn try_from(text: String) -> Result<TimeKey, NotATimeKey> {
        TimeKey::parse(&text)
    }
}

impl From<TimeKey> for String {
    fn from(key: TimeKey) -> String {
        key.to_string()
    }
}

#[cfg(test)]
#[path = "time_servers_test.rs"]
mod tests;
