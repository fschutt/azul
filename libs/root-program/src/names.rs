//! Names of computers and domains in an order.

use std::net::IpAddr;

use serde::{Deserialize, Serialize};

/// A name of the DNS in small letters, for example `example.org`: at least two parts of letters, digits and `-`.
///
/// It can stand between quotes, in the name of a file and in an expression of the mail server, because no character of it ends any of them.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct DnsName(String);

/// A text that is no name of the DNS.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NoDnsName;

impl std::fmt::Display for NoDnsName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("no name of the DNS")
    }
}

impl std::error::Error for NoDnsName {}

impl TryFrom<String> for DnsName {
    type Error = NoDnsName;

    fn try_from(text: String) -> Result<DnsName, NoDnsName> {
        let part = |part: &str| {
            (1..=63).contains(&part.len())
                && part.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
                && !part.starts_with('-')
                && !part.ends_with('-')
        };
        // the last part of a name is never a number: `10.1` and `127.0.0.1` are addresses
        let last_is_a_name = text.rsplit('.').next().is_some_and(|last| last.bytes().any(|byte| byte.is_ascii_alphabetic()));
        if text.len() > 253 || !text.contains('.') || !text.split('.').all(part) || !last_is_a_name {
            return Err(NoDnsName);
        }
        Ok(DnsName(text.to_ascii_lowercase()))
    }
}

impl From<DnsName> for String {
    fn from(name: DnsName) -> String {
        name.0
    }
}

impl std::fmt::Display for DnsName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl DnsName {
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Where another computer is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Host {
    Name(DnsName),
    Address(IpAddr),
}

impl TryFrom<&str> for Host {
    type Error = NoDnsName;

    fn try_from(text: &str) -> Result<Host, NoDnsName> {
        match text.parse() {
            Ok(address) => Ok(Host::Address(address)),
            Err(_) => DnsName::try_from(text.to_string()).map(Host::Name),
        }
    }
}

impl std::fmt::Display for Host {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Host::Name(name) => name.fmt(f),
            Host::Address(address) => address.fmt(f),
        }
    }
}

#[cfg(test)]
#[path = "names_test.rs"]
mod names_test;
