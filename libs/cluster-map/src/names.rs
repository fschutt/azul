//! The hashes that name something: the key of a server, the root key, one state of the map. Each is SHA-384 and has a type of its
//! own, so the hash of a map is never taken for the name of a server. All are written as 96 hexadecimal digits in lower case, and
//! nothing else reads: a name has one spelling. The name of a cluster is the one here that the operator chooses ([`ClusterName`]).

use std::fmt;

use azul_crypto::hash::sha384_parts;
use azul_crypto::kem::KemPublic;
use serde::{Deserialize, Serialize};

/// The bytes of a name: SHA-384, whole and not cut.
pub const NAME_BYTES: usize = 48;

/// A text that is no name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("{what} is written as 96 hexadecimal digits in lower case")]
pub struct NotAName {
    pub what: &'static str,
}

/// The hash of `data` for one use; no two uses have the same `label`.
pub(crate) fn digest(label: &str, data: &[u8]) -> [u8; NAME_BYTES] {
    sha384_parts(&[label.as_bytes(), &[0], data])
}

fn hex(bytes: &[u8]) -> String {
    let digit = |nibble: u8| char::from_digit(u32::from(nibble), 16).unwrap_or('0');
    bytes
        .iter()
        .flat_map(|b| [digit(b >> 4), digit(b & 15)])
        .collect()
}

fn unhex(text: &str) -> Option<[u8; NAME_BYTES]> {
    let digit = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    };
    if text.len() != NAME_BYTES * 2 {
        return None;
    }
    let mut out = [0u8; NAME_BYTES];
    for (to, pair) in out.iter_mut().zip(text.as_bytes().chunks_exact(2)) {
        let [high, low] = pair else { return None };
        *to = (digit(*high)? << 4) | digit(*low)?;
    }
    Some(out)
}

macro_rules! name {
    ($(#[$doc:meta])* $name:ident, $what:literal) => {
        $(#[$doc])*
        #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(try_from = "String", into = "String")]
        pub struct $name([u8; NAME_BYTES]);

        impl $name {
            #[must_use]
            pub const fn from_bytes(bytes: [u8; NAME_BYTES]) -> $name {
                $name(bytes)
            }

            #[must_use]
            pub const fn bytes(&self) -> &[u8; NAME_BYTES] {
                &self.0
            }

            /// Reads 96 hexadecimal digits in lower case, the one way it is written.
            ///
            /// # Errors
            /// Any other text.
            pub fn parse(text: &str) -> Result<$name, NotAName> {
                unhex(text).map($name).ok_or(NotAName { what: $what })
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
                out.write_str(&hex(&self.0))
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(out, concat!(stringify!($name), "({})"), self)
            }
        }

        impl TryFrom<String> for $name {
            type Error = NotAName;

            fn try_from(text: String) -> Result<$name, NotAName> {
                $name::parse(&text)
            }
        }

        impl From<$name> for String {
            fn from(name: $name) -> String {
                name.to_string()
            }
        }
    };
}

name!(
    /// Which key a server proves itself with, on the links between the servers and to an app that dials it: the same 48 bytes as
    /// `azlin_mesh::Id`.
    LinkId,
    "the name of a server's key"
);

name!(
    /// To which key a server's secrets are sealed: the hash of its public key of suite 3 (P-384 and ML-KEM-1024), which has 1,665
    /// bytes. Whoever seals something for a server has the whole key from the server itself or from a row, and uses it only when its
    /// hash is the one here: whoever can write that row would else choose who reads the secret.
    BoxId,
    "the name of the key that a server's secrets are sealed to"
);

name!(
    /// Which root key vouches for the map keys. It stands in `node.toml`, in every `azlin://` text and in the map itself.
    RootId,
    "the name of a root key"
);

name!(
    /// Which map key: the hash of its public half, which is 2,624 bytes long and fits into no line that a person reads.
    MapKeyId,
    "the name of a map key"
);

name!(
    /// Which key signs documents: an identity key or a payments key. The same 48 bytes as `SignerId` of libs/regbase, so the operator
    /// finds the key of a map again in a certificate and in the registry.
    SignerId,
    "the name of a signing key"
);

name!(
    /// One state of the map: the hash of the text that was signed. The next map names it, so nobody can tell two histories.
    MapHash,
    "the hash of a map"
);

/// The most characters of a cluster's name.
const CLUSTER_NAME_MAX: usize = 32;

/// A text that is no name of a cluster.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the name of a cluster is 1 to {CLUSTER_NAME_MAX} of a-z, 0-9 and -")]
pub struct NotAClusterName;

/// The name of a cluster, such as `eu1`: 1 to 32 of `a-z`, `0-9` and `-`. The operator chooses it. An operator can have several
/// clusters under one root key, and this name is what tells them apart.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ClusterName {
    /// The name, and zeros behind it.
    text: [u8; CLUSTER_NAME_MAX],
    len: usize,
}

impl ClusterName {
    /// # Errors
    /// Any other text.
    pub fn parse(name: &str) -> Result<ClusterName, NotAClusterName> {
        let of_a_name = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-';
        if name.is_empty() || !name.bytes().all(of_a_name) {
            return Err(NotAClusterName);
        }
        let mut text = [0; CLUSTER_NAME_MAX];
        text.get_mut(..name.len())
            .ok_or(NotAClusterName)?
            .copy_from_slice(name.as_bytes());
        Ok(ClusterName {
            text,
            len: name.len(),
        })
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        let text = self.text.get(..self.len).unwrap_or_default();
        std::str::from_utf8(text).unwrap_or_default()
    }
}

impl fmt::Display for ClusterName {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(self.as_str())
    }
}

impl fmt::Debug for ClusterName {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "ClusterName({self})")
    }
}

impl TryFrom<String> for ClusterName {
    type Error = NotAClusterName;

    fn try_from(text: String) -> Result<ClusterName, NotAClusterName> {
        ClusterName::parse(&text)
    }
}

impl From<ClusterName> for String {
    fn from(name: ClusterName) -> String {
        name.to_string()
    }
}

/// The most characters of the name of a host, and of one part of it (RFC 1035).
const HOST_MAX: usize = 253;
const LABEL_MAX: usize = 63;

/// A text that is no name of a host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the name of a host is like time.example.com, in small letters and without https://, port or path")]
pub struct NotAHostName;

/// The full name of a host, such as `time.example.com`: two parts or more of `a-z`, `0-9` and `-`. It is written in one way, so there are
/// no capital letters and no dot at the end. A name with other letters stands there in its form for the DNS, `xn--…`, and two names that
/// look alike are two texts.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct HostName(String);

impl HostName {
    /// # Errors
    /// Any other text, an address like `192.0.2.7` as well.
    pub fn parse(name: &str) -> Result<HostName, NotAHostName> {
        let of_a_label = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-';
        let label_ok = |label: &str| {
            (1..=LABEL_MAX).contains(&label.len())
                && label.bytes().all(of_a_label)
                && !label.starts_with('-')
                && !label.ends_with('-')
        };
        let (_, last) = name.rsplit_once('.').ok_or(NotAHostName)?;
        // the last part has a letter, so `192.0.2` is a slip and no name
        let named = last.bytes().any(|b| b.is_ascii_lowercase());
        if name.len() > HOST_MAX || !named || !name.split('.').all(label_ok) {
            return Err(NotAHostName);
        }
        Ok(HostName(name.to_string()))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for HostName {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(&self.0)
    }
}

impl TryFrom<String> for HostName {
    type Error = NotAHostName;

    fn try_from(text: String) -> Result<HostName, NotAHostName> {
        HostName::parse(&text)
    }
}

impl From<HostName> for String {
    fn from(name: HostName) -> String {
        name.0
    }
}

impl BoxId {
    /// The name of `key`: the hash of the number of its suite, two bytes with the high one first, and of the key's own bytes.
    #[must_use]
    pub fn of(key: &KemPublic) -> BoxId {
        let suite = key.suite.0.to_be_bytes();
        BoxId(digest(
            "azlin-box-id-v1",
            &[suite.as_slice(), &key.bytes].concat(),
        ))
    }
}

impl MapHash {
    /// What the first map names, which has none before it.
    pub const NONE: MapHash = MapHash([0; NAME_BYTES]);

    /// The hash of a signed text.
    #[must_use]
    pub fn of(body: &str) -> MapHash {
        MapHash(digest("azlin-map-1", body.as_bytes()))
    }
}

#[cfg(test)]
#[path = "names_test.rs"]
mod tests;
