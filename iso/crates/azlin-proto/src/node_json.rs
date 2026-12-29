//! `node.json`: the only thing that a storage server is given from outside, before its first start.
//!
//! ```json
//! {
//!   "v": 1,
//!   "join_code": "azlin-join-v1:...",
//!   "net": [{ "iface": "eth0", "addr": "203.0.113.7/24", "gw": "203.0.113.1" }],
//!   "dns": ["9.9.9.9", "1.1.1.1"]
//! }
//! ```
//!
//! Without `net` the server asks the network for its address (DHCP), and without `dns` it takes the usual servers.
//!
//! On the disk of a server the file is always [`MOST`] bytes long. The image brings it full of spaces, which is no settings yet ([`Given::NotYet`]), and
//! the set-up program writes over them. A file that keeps its length is changed without touching anything else of the file system.

use std::{
    fmt,
    net::{AddrParseError, IpAddr},
    num::ParseIntError,
};

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::Secret;

/// The length of the file on a disk, and the most that any `node.json` may have.
pub const MOST: usize = 4096;

/// What the server is told. A field that this type does not have is refused.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NodeJson {
    pub v: Version,
    /// Lets the server ask to join, once. Whoever has it can ask too, so it is in no log and in no answer.
    #[serde(serialize_with = "crate::secret::exposed")]
    pub join_code: Secret<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub net: Vec<Net>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dns: Vec<IpAddr>,
    #[serde(default, skip_serializing_if = "PortMap::is_off")]
    pub port_map: PortMap,
}

/// The number of this form of the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u32", into = "u32")]
pub enum Version {
    One,
}

/// A fixed address of one network card.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Net {
    pub iface: Iface,
    pub addr: Address,
    /// The router.
    pub gw: IpAddr,
}

/// The name of a network card, for example `eth0`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Iface(String);

/// An address with the length of its network: `203.0.113.7/24`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Address {
    ip: IpAddr,
    network: u8,
}

/// Whether the server asks a home router to pass its port on. In the file it is `true` or `false`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "bool", into = "bool")]
pub enum PortMap {
    #[default]
    Off,
    On,
}

/// What stands in the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Given {
    /// Only spaces, as the image brings it.
    NotYet,
    Here(NodeJson),
}

/// Why a `node.json` was refused. No part of the file is in it: the file holds a secret.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// It has more than [`MOST`] bytes.
    TooLong,
    /// It is not this file, or has a field that nobody knows.
    NotThis,
}

/// Why a single field was refused. serde shows it beside the name of the field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoField {
    Version,
    Iface,
    Address,
}

impl fmt::Display for NoField {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            NoField::Version => "this is not version 1",
            NoField::Iface => "this is no name of a network card",
            NoField::Address => "this is no address with the length of its network",
        })
    }
}

impl From<AddrParseError> for NoField {
    fn from(_: AddrParseError) -> NoField {
        NoField::Address
    }
}

impl From<ParseIntError> for NoField {
    fn from(_: ParseIntError) -> NoField {
        NoField::Address
    }
}

impl TryFrom<u32> for Version {
    type Error = NoField;

    fn try_from(number: u32) -> Result<Version, NoField> {
        match number {
            1 => Ok(Version::One),
            _ => Err(NoField::Version),
        }
    }
}

impl From<Version> for u32 {
    fn from(version: Version) -> u32 {
        match version {
            Version::One => 1,
        }
    }
}

impl From<bool> for PortMap {
    fn from(on: bool) -> PortMap {
        if on {
            PortMap::On
        } else {
            PortMap::Off
        }
    }
}

impl From<PortMap> for bool {
    fn from(map: PortMap) -> bool {
        match map {
            PortMap::On => true,
            PortMap::Off => false,
        }
    }
}

impl PortMap {
    #[must_use]
    pub fn is_off(&self) -> bool {
        !bool::from(*self)
    }
}

impl Iface {
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for Iface {
    type Error = NoField;

    /// The kernel takes no longer name than 15 letters.
    fn try_from(name: String) -> Result<Iface, NoField> {
        let is_usual = |letter: u8| letter.is_ascii_alphanumeric() || b"._-".contains(&letter);
        let is_dots = name.bytes().all(|letter| letter == b'.');
        if name.len() <= 15 && name.bytes().all(is_usual) && !is_dots {
            Ok(Iface(name))
        } else {
            Err(NoField::Iface)
        }
    }
}

impl From<Iface> for String {
    fn from(iface: Iface) -> String {
        iface.0
    }
}

impl Address {
    #[must_use]
    pub fn ip(&self) -> IpAddr {
        self.ip
    }

    /// How many bits of the address belong to the network.
    #[must_use]
    pub fn network(&self) -> u8 {
        self.network
    }
}

impl TryFrom<String> for Address {
    type Error = NoField;

    fn try_from(text: String) -> Result<Address, NoField> {
        let (ip, network) = text.split_once('/').ok_or(NoField::Address)?;
        let (ip, network) = (ip.parse::<IpAddr>()?, network.parse::<u8>()?);
        let most = if ip.is_ipv4() { 32 } else { 128 };
        if network <= most {
            Ok(Address { ip, network })
        } else {
            Err(NoField::Address)
        }
    }
}

impl From<Address> for String {
    fn from(address: Address) -> String {
        format!("{}/{}", address.ip, address.network)
    }
}

/// Reads the file, with or without the spaces behind it.
///
/// # Errors
///
/// [`Refused`].
pub fn read(file: &[u8]) -> Result<Given, Refused> {
    if file.len() > MOST {
        return Err(Refused::TooLong);
    }
    if file.iter().all(u8::is_ascii_whitespace) {
        return Ok(Given::NotYet);
    }
    // the words of serde would repeat a part of the file
    serde_json::from_slice(file)
        .map(Given::Here)
        .map_err(|_| Refused::NotThis)
}

impl NodeJson {
    /// The file as it lies on the disk of a server: [`MOST`] bytes, with spaces at its end.
    ///
    /// # Errors
    ///
    /// [`Refused::TooLong`].
    pub fn to_file(&self) -> Result<Zeroizing<Vec<u8>>, Refused> {
        let mut file = Zeroizing::new(Vec::with_capacity(MOST));
        serde_json::to_writer(&mut *file, self).map_err(|_| Refused::NotThis)?;
        if file.len() > MOST {
            return Err(Refused::TooLong);
        }
        file.resize(MOST, b' ');
        Ok(file)
    }
}

#[cfg(test)]
#[path = "node_json_test.rs"]
mod node_json_test;
