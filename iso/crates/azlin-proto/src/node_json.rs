//! `node.json`: the only thing that a storage server is given from outside, before its first start.
//!
//! ```json
//! {
//!   "v": 1,
//!   "join_code": "azlin-join-v1:...",
//!   "net": [
//!     { "card": "96:00:03:a1:b2:c3", "dhcp": true, "fixed": [{ "addr": "2001:db8:7::1/64", "gw": "fe80::1" }] },
//!     { "card": "86:00:00:0d:11:22", "fixed": [{ "addr": "10.0.0.3/16" }] }
//!   ],
//!   "dns": ["9.9.9.9", "1.1.1.1"]
//! }
//! ```
//!
//! A network card is named by the number that is built into it (its MAC address), because its other name is not the same everywhere: the rescue system
//! of a provider says `nic0` or `enp1s0` where the kernel of the node says `eth0`.
//!
//! Without `net` the server asks the network for its address (DHCP) on each card, and without `dns` it takes the usual servers.
//!
//! On the disk of a server the file is always [`MOST`] bytes long. The image brings it full of spaces, which is no settings yet ([`Given::NotYet`]), and
//! the set-up program writes over them. A file that keeps its length is changed without touching anything else of the file system.

use std::{
    collections::BTreeSet,
    fmt,
    net::{AddrParseError, IpAddr},
    num::ParseIntError,
};

use serde::{Deserialize, Deserializer, Serialize};
use zeroize::Zeroizing;

use crate::{secret::Expose, Secret};

/// Where the file lies on the boot partition. The set-up program writes it there, and the node looks for it there.
pub const FILE: &str = "azlin/node.json";
/// The length of the file on a disk, and the most that any `node.json` may have.
pub const MOST: usize = 4096;

/// What the server is told. A field that this type does not have is refused.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NodeJson {
    pub v: Version,
    /// Lets the server ask to join, once. Whoever has it can ask too, so it is in no log and in no answer.
    #[serde(serialize_with = "crate::secret::exposed")]
    pub join_code: JoinCode,
    /// Each card once.
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "each_once"
    )]
    pub net: Vec<Card>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dns: Vec<IpAddr>,
    #[serde(default, skip_serializing_if = "PortMap::is_off")]
    pub port_map: PortMap,
}

/// `azlin-join-v1:` and letters, digits, `-` or `_` behind it. A text of another form is refused while the file is read, and that is before anything is
/// written to a disk: a server with a wrong code would start, ask, and never be let in.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub struct JoinCode(Secret<String>);

/// The number of this form of the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u32", into = "u32")]
pub enum Version {
    One,
}

/// How one network card gets its addresses: from the network, fixed, or both. A card with neither is refused.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "CardFile")]
pub struct Card {
    pub card: Mac,
    #[serde(skip_serializing_if = "Dhcp::is_off")]
    pub dhcp: Dhcp,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub fixed: Vec<Fixed>,
}

/// The same as it stands in the file, before anything was compared.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CardFile {
    card: Mac,
    #[serde(default)]
    dhcp: Dhcp,
    #[serde(default)]
    fixed: Vec<Fixed>,
}

/// A fixed address. Many servers have a second card for a network without a router, and then there is no `gw`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "FixedFile")]
pub struct Fixed {
    pub addr: Address,
    /// The router. It can lie outside of the network of the address, as many providers have it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gw: Option<IpAddr>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FixedFile {
    addr: Address,
    #[serde(default)]
    gw: Option<IpAddr>,
}

/// The number of a network card: `96:00:03:a1:b2:c3`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Mac([u8; 6]);

/// Whether the card asks the network for an IPv4 address. In the file it is `true` or `false`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "bool", into = "bool")]
pub enum Dhcp {
    #[default]
    Off,
    On,
}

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
    JoinCode,
    Mac,
    Address,
    /// The address and its router are of two kinds, one IPv4 and one IPv6.
    Router,
    /// The card asks for no address and has none.
    NoAddress,
    /// The card has two routers of one kind.
    TwoRouters,
    /// The same card stands there twice.
    Twice,
}

impl fmt::Display for NoField {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            NoField::Version => "this is not version 1",
            NoField::JoinCode => "this is no join code",
            NoField::Mac => "this is no number of a network card",
            NoField::Address => "this is no address with the length of its network",
            NoField::Router => "one of the address and its router is IPv4 and the other IPv6",
            NoField::NoAddress => "this card asks for no address and has none",
            NoField::TwoRouters => "this card has two routers of one kind",
            NoField::Twice => "this card stands there twice",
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

impl TryFrom<String> for JoinCode {
    type Error = NoField;

    fn try_from(text: String) -> Result<JoinCode, NoField> {
        // wiped also when it is refused
        let text = Secret::new(text);
        let is_code = text
            .expose()
            .strip_prefix(JoinCode::BEGINS)
            .is_some_and(|code| {
                !code.is_empty()
                    && code
                        .bytes()
                        .all(|letter| letter.is_ascii_alphanumeric() || b"-_".contains(&letter))
            });
        if is_code {
            Ok(JoinCode(text))
        } else {
            Err(NoField::JoinCode)
        }
    }
}

impl JoinCode {
    /// What every code of this form begins with.
    pub const BEGINS: &'static str = "azlin-join-v1:";

    /// The whole code, for the one place that asks to join with it.
    #[must_use]
    pub fn expose(&self) -> &str {
        self.0.expose()
    }
}

impl Expose for JoinCode {
    fn serialize_exposed<S: serde::Serializer>(&self, into: S) -> Result<S::Ok, S::Error> {
        self.0.serialize_exposed(into)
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

impl From<bool> for Dhcp {
    fn from(on: bool) -> Dhcp {
        if on {
            Dhcp::On
        } else {
            Dhcp::Off
        }
    }
}

impl From<Dhcp> for bool {
    fn from(dhcp: Dhcp) -> bool {
        match dhcp {
            Dhcp::On => true,
            Dhcp::Off => false,
        }
    }
}

impl Dhcp {
    fn is_off(&self) -> bool {
        !bool::from(*self)
    }
}

impl TryFrom<String> for Mac {
    type Error = NoField;

    /// Six numbers of two letters. One for a group of cards, or six times zero, belongs to no card.
    fn try_from(text: String) -> Result<Mac, NoField> {
        let mut parts = text.split(':');
        let mut mac = [0; 6];
        for byte in &mut mac {
            let part = parts.next().filter(|part| {
                part.len() == 2 && part.bytes().all(|letter| letter.is_ascii_hexdigit())
            });
            *byte = part
                .and_then(|part| u8::from_str_radix(part, 16).ok())
                .ok_or(NoField::Mac)?;
        }
        if parts.next().is_some() || mac[0] & 1 == 1 || mac == [0; 6] {
            return Err(NoField::Mac);
        }
        Ok(Mac(mac))
    }
}

impl From<Mac> for String {
    fn from(mac: Mac) -> String {
        mac.to_string()
    }
}

impl fmt::Display for Mac {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [a, b, c, d, e, g] = self.0;
        write!(f, "{a:02x}:{b:02x}:{c:02x}:{d:02x}:{e:02x}:{g:02x}")
    }
}

impl TryFrom<FixedFile> for Fixed {
    type Error = NoField;

    fn try_from(FixedFile { addr, gw }: FixedFile) -> Result<Fixed, NoField> {
        match gw {
            Some(gw) if gw.is_ipv4() != addr.ip.is_ipv4() => Err(NoField::Router),
            Some(_) | None => Ok(Fixed { addr, gw }),
        }
    }
}

impl TryFrom<CardFile> for Card {
    type Error = NoField;

    fn try_from(CardFile { card, dhcp, fixed }: CardFile) -> Result<Card, NoField> {
        if dhcp == Dhcp::Off && fixed.is_empty() {
            return Err(NoField::NoAddress);
        }
        let routers = |is_v4: bool| {
            let routers = fixed.iter().filter_map(|fixed| fixed.gw);
            routers.filter(|gw| gw.is_ipv4() == is_v4).count()
        };
        if routers(true) > 1 || routers(false) > 1 {
            return Err(NoField::TwoRouters);
        }
        Ok(Card { card, dhcp, fixed })
    }
}

fn each_once<'de, D: Deserializer<'de>>(from: D) -> Result<Vec<Card>, D::Error> {
    let cards = Vec::<Card>::deserialize(from)?;
    let different: BTreeSet<Mac> = cards.iter().map(|card| card.card).collect();
    if different.len() == cards.len() {
        Ok(cards)
    } else {
        Err(serde::de::Error::custom(NoField::Twice))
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
