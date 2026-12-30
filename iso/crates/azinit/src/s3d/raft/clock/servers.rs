//! The time servers of a cluster, as they stand in its settings.
//!
//! `azctl node-config time_servers '[…]'` writes a list, and the operator's key signs it like every setting:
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
//! Roughtime (RFC 10049). Three different operators are the least: one that lies is then outvoted by the other two.
//!
//! There is no list in the program. Without a setting the time is never certain, and what goes by time is not deleted. The status and the
//! log say so.

use azlin_proto::units::Millis;
use azlin_regbase::SmallText;
use azlin_timeguard::roughtime::servers::MIN_OPERATORS;
use azlin_timeguard::roughtime::{ServerEntry, ServerKey, ServerList};
use azlin_timeguard::sources::{SourceId, SourceKind};
use azlin_timeguard::{OperatorId, SourceReading, WallTime};
use base64::Engine;
use futures::future::BoxFuture;
use serde::Deserialize;

use super::{machine_millis, Asked, Clocks, NoServers, Reply, Round, Rounds};

/// The name of the setting.
pub const KEY: &str = "time_servers";

/// One line of the setting.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    operator: String,
    address: String,
    key: String,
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

/// What the settings say.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Listed {
    /// These servers.
    Servers(TimeServers),
    /// None that could be asked.
    Nobody(NoServers),
}

/// Reads the setting.
#[must_use]
pub fn listed(setting: Option<&str>) -> Listed {
    match setting.map(str::trim) {
        None | Some("") => Listed::Nobody(NoServers::NotNamed),
        Some(text) => match read(text) {
            Ok(servers) => Listed::Servers(servers),
            Err(why) => Listed::Nobody(NoServers::NotReadable(why)),
        },
    }
}

fn read(text: &str) -> Result<TimeServers, String> {
    let rows: Vec<Row> = serde_json::from_str(text).map_err(|why| why.to_string())?;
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

/// The clock of the machine in place of the time servers, for a cluster of a developer on one machine that has no list and often no way to
/// the internet. A server whose clock a test has moved is found out by it, because the machine's own clock was not moved. A release build
/// never uses it.
#[derive(Clone, Copy, Debug)]
pub struct OwnMachine;

impl Rounds for OwnMachine {
    fn round<'a>(&'a self, clocks: &'a dyn Clocks) -> BoxFuture<'a, Round> {
        let read_at = clocks.moment().steady;
        let time = WallTime::from_millis(machine_millis());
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
