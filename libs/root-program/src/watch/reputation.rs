//! What others make of the mail of this server.
//!
//! The question goes out from the server and not from the computer of the app: a block list answers the resolver of a server and refuses the large
//! public ones, and only the server can say whether its own way out is open.

use std::net::{IpAddr, Ipv4Addr};

use serde::{Deserialize, Serialize};

use crate::Seen;

/// The most names that one order looks up.
pub const NAMES_MOST: usize = 16;
/// The most mail servers that one order calls.
pub const HOSTS_MOST: usize = 8;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reputation {
    /// For each name of the order, in the same order: its IPv4 addresses. The list is empty when the DNS says that the name has none.
    pub names: Vec<Seen<Vec<Ipv4Addr>>>,
    pub deliveries: Seen<Deliveries>,
    pub reports: Seen<Reports>,
}

/// What became of the mail that left the server in the last 24 hours, counted in the log of the mail server.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Deliveries {
    /// The next server took it.
    pub delivered: u32,
    /// Of them, without encryption. The mail server writes most of these down only when its log is set to show everything.
    pub plain: u32,
    /// The next server asked to try again later.
    pub deferred: u32,
    /// The next server refused it for good.
    pub bounced: u32,
}

/// The reports about one domain that other mail servers sent (DMARC, RFC 7489), added up. The mail server reads them by itself and keeps them for a month.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reports {
    pub reports: usize,
    /// Reports that were there and could not be read. They are in none of the numbers.
    pub unreadable: usize,
    pub messages: u64,
    /// Of them, the ones that proved that they are from the domain (DKIM or SPF).
    pub passed: u64,
    /// The computers that sent the most, at most [`Reports::SENDERS_MOST`].
    pub senders: Vec<Sender>,
}

impl Reports {
    pub const SENDERS_MOST: usize = 200;
}

/// A computer that sent mail in the name of the domain.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sender {
    pub address: IpAddr,
    pub messages: u64,
    pub passed: u64,
}

/// What a mail server elsewhere did when this server called it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Knock {
    /// It said who it is, with this number in front, for example 220.
    Greeted {
        code: u16,
    },
    Refused,
    /// No answer in the time.
    TimedOut,
    /// The connection opened, and nothing was said.
    Silent,
    /// The name has no address here.
    NoName,
    /// Something else: there is no way to that address, or what came was no greeting of a mail server.
    Failed,
}
