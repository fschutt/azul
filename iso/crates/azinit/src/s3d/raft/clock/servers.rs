//! The time servers of a cluster.
//!
//! The program has a list ([`DEFAULT`]). A cluster can have another one in its settings: `azctl node-config time_servers '[…]'` writes it,
//! signed like every setting:
//!
//! ```json
//! [
//!   {"operator": "one", "address": "time.one.example:5319", "key": "0GD7c3yP8xEc4Zl2zeuN2SlLvDVVocjsPSL8/Rl/7zg="},
//!   {"operator": "two", "address": "time.two.example:5319", "key": "S3AzfZJ5CjSdkJ21ZJGbxqdYP/SoE8fXKY0+aicsehI="},
//!   {"operator": "three", "address": "203.0.113.7:5319", "key": "AW5uAoTSTDfG5NfY1bTh08GUnOqlRb+HVhbJ3ODJvsE="}
//! ]
//! ```
//!
//! `key` is the long-term public key of the server in Base64, as its operator publishes it. The servers have to speak version 1 of
//! Roughtime (RFC 10049) at its own port, the only one that this program may send such packets to. Three different operators are the least:
//! one that lies is then outvoted by the other two.
//!
//! A list that does not read is not replaced by that of the program. The time is then not certain, and the status says what is wrong.

use azlin_proto::units::Millis;
use azlin_regbase::SmallText;
use azlin_timeguard::roughtime::servers::MIN_OPERATORS;
use azlin_timeguard::roughtime::{ServerEntry, ServerKey, ServerList};
use azlin_timeguard::sources::{SourceId, SourceKind};
use azlin_timeguard::{OperatorId, SourceReading, WallTime};
use base64::Engine;
use futures::future::BoxFuture;
use serde::Deserialize;

use super::{program_millis, Asked, Clocks, NoServers, Reply, Round, Rounds};
use crate::s3d::BuildKind;

/// The name of the setting.
pub const KEY: &str = "time_servers";

/// The port of Roughtime (RFC 10049 section 12.1). The locks and the firewall of the server let its questions out to this one alone.
pub const PORT: u16 = 5319;

/// A time server of the program's own list.
#[derive(Clone, Copy, Debug)]
struct Known {
    operator: &'static str,
    address: &'static str,
    key: &'static str,
}

/// The time servers that a cluster asks when its settings name no others. Each operator shows the key and "RFC 10049" on a page of its own,
/// and the key is in the DNS as well. On 30 December 2026 each of them answered a question of version 1, with both signatures right.
///
/// - STUPI AB, <https://roughtime.se/>, read on 2026-12-30.
/// - SIDN Labs (`TimeNL`), <https://rough.time.nl/>, read on 2026-12-30. The page calls the service experimental.
/// - Tanner Ryan, <https://time.txryan.com/>, read on 2026-12-30.
///
/// Three operators are the least that a round needs, so while one of these is away no mass deletion begins. Cloudflare publishes a key too
/// and did not answer version 1 on that day.
const DEFAULT: [Known; 3] = [
    Known {
        operator: "stupi",
        address: "roughtime.se:5319",
        key: "S3AzfZJ5CjSdkJ21ZJGbxqdYP/SoE8fXKY0+aicsehI=",
    },
    Known {
        operator: "sidn labs",
        address: "rough.time.nl:5319",
        key: "v2CievhgKsxzlWPwIkYFUXeA51Akhkv5uhJCj1/kbiY=",
    },
    Known {
        operator: "tanner ryan",
        address: "time.txryan.com:5319",
        key: "iBVjxg/1j7y1+kQUTBYdTabxCppesU/07D4PMDJk2WA=",
    },
];

/// One line of the setting.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Row {
    pub(super) operator: String,
    pub(super) address: String,
    pub(super) key: String,
}

/// Where a time server is, and who runs it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    /// Who runs it.
    pub operator: String,
    /// Its name or address.
    pub host: String,
    /// Its port.
    pub port: u16,
}

/// The time servers of the cluster: at least three different operators.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimeServers {
    list: ServerList,
    places: Vec<Place>,
}

impl TimeServers {
    /// The list with the keys.
    #[must_use]
    pub const fn list(&self) -> &ServerList {
        &self.list
    }

    /// Where the server with this number is.
    #[must_use]
    pub fn place(&self, source: SourceId) -> Option<&Place> {
        self.places.get(usize::from(source.get()))
    }
}

/// Whom a server asks for the time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Listed {
    /// These time servers.
    Servers(TimeServers),
    /// The clock of the machine ([`OwnMachine`]).
    OwnMachine,
    /// Nobody: the time is not certain.
    Nobody(NoServers),
}

/// Whom a build of this `kind` asks when this is the setting of its cluster.
#[must_use]
pub fn listed(setting: Option<&str>, kind: BuildKind) -> Listed {
    let rows = match (setting.map(str::trim), kind) {
        (None, BuildKind::Dev) => return Listed::OwnMachine,
        (None, BuildKind::Release) => Ok(DEFAULT.iter().map(Row::from).collect()),
        (Some(""), BuildKind::Dev | BuildKind::Release) => {
            return Listed::Nobody(NoServers::NotNamed)
        }
        (Some(text), BuildKind::Dev | BuildKind::Release) => {
            serde_json::from_str::<Vec<Row>>(text).map_err(|why| why.to_string())
        }
    };
    match rows.and_then(checked).and_then(at_the_port) {
        Ok(servers) => Listed::Servers(servers),
        Err(why) => Listed::Nobody(NoServers::NotReadable(why)),
    }
}

impl From<&Known> for Row {
    fn from(known: &Known) -> Row {
        Row {
            operator: known.operator.to_owned(),
            address: known.address.to_owned(),
            key: known.key.to_owned(),
        }
    }
}

/// A question to another port would not leave the server, and the status would say "no answer came".
fn at_the_port(servers: TimeServers) -> Result<TimeServers, String> {
    match servers.places.iter().find(|place| place.port != PORT) {
        None => Ok(servers),
        Some(place) => Err(format!(
            "{} is at port {}, and time servers are asked at port {PORT} only",
            place.host, place.port
        )),
    }
}

/// Reads each row, and looks whether there are enough operators.
pub(super) fn checked(rows: Vec<Row>) -> Result<TimeServers, String> {
    let mut operators: Vec<String> = Vec::new();
    let mut entries = Vec::with_capacity(rows.len());
    let mut places = Vec::with_capacity(rows.len());
    for (at, row) in rows.into_iter().enumerate() {
        let number = u16::try_from(at).map_err(|_| "the list is too long".to_owned())?;
        // "One" and "one" are the same operator, and have one voice
        let operator = row.operator.trim().to_lowercase();
        if operator.is_empty() {
            return Err(format!("{} has no operator", row.address));
        }
        let known = operators.iter().position(|other| *other == operator);
        let voice = known.unwrap_or(operators.len());
        if known.is_none() {
            operators.push(operator.clone());
        }
        let voice = u16::try_from(voice).map_err(|_| "the list is too long".to_owned())?;
        let (host, port) = host_and_port(&row.address)?;
        entries.push(ServerEntry {
            source: SourceId::new(number),
            operator: OperatorId::new(voice),
            key: key(&row.key).map_err(|why| format!("the key of {}: {why}", row.address))?,
            address: SmallText::new(&row.address).map_err(|why| why.to_string())?,
        });
        places.push(Place {
            operator,
            host,
            port,
        });
    }
    let list = ServerList::new(entries).map_err(|why| why.to_string())?;
    Ok(TimeServers { list, places })
}

/// `time.example.com:5319` or `[2001:db8::7]:5319`. The port has to be there.
fn host_and_port(address: &str) -> Result<(String, u16), String> {
    let wrong = || format!("{address:?} is no address with a port, such as time.example.com:5319");
    let (host, port) = address.rsplit_once(':').ok_or_else(wrong)?;
    let host = match host.strip_prefix('[') {
        Some(inner) => inner.strip_suffix(']').ok_or_else(wrong)?,
        // an IPv6 address without its brackets: its last part would be taken for the port
        None if host.contains(':') => return Err(wrong()),
        None => host,
    };
    match port.parse::<u16>() {
        Ok(port) if port != 0 && !host.is_empty() => Ok((host.to_owned(), port)),
        Ok(_) | Err(_) => Err(wrong()),
    }
}

fn key(text: &str) -> Result<ServerKey, String> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(text.trim())
        .map_err(|why| why.to_string())?;
    let bytes = <[u8; 32]>::try_from(bytes.as_slice())
        .map_err(|_| format!("{} bytes and not 32", bytes.len()))?;
    ServerKey::new(bytes).map_err(|why| why.to_string())
}

/// The clock of the machine in place of the time servers, for a cluster of a developer on one machine that often has no way to the
/// internet. When a test moves the clock of this program ([`TimeKeeper::moved_by_a_test`](super::TimeKeeper::moved_by_a_test)), this one
/// moves along: so much time has passed. A release build never uses it.
#[derive(Clone, Copy, Debug)]
pub struct OwnMachine;

impl Rounds for OwnMachine {
    fn round<'a>(&'a self, clocks: &'a dyn Clocks) -> BoxFuture<'a, Round> {
        let read_at = clocks.moment().steady;
        let time = WallTime::from_millis(program_millis());
        let numbers = 0..u16::try_from(MIN_OPERATORS).unwrap_or(u16::MAX);
        let answers = numbers.clone().map(|number| SourceReading {
            source: SourceId::new(number),
            kind: SourceKind::Roughtime,
            operator: OperatorId::new(number),
            time,
            radius: Millis::new(1),
            read_at,
        });
        let servers = numbers.map(|number| Asked {
            source: SourceId::new(number),
            address: "the clock of this machine".to_owned(),
            operator: "a developer".to_owned(),
            reply: Reply::Came,
        });
        let round = Round::Asked {
            answers: answers.collect(),
            servers: servers.collect(),
        };
        Box::pin(std::future::ready(round))
    }
}

#[cfg(test)]
#[path = "servers_test.rs"]
mod tests;
