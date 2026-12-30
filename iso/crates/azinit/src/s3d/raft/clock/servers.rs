//! The time servers of a cluster.
//!
//! The program has a list ([`DEFAULT`]). A cluster can name others in its map (`azctl map time-servers`), which the operator signs with the
//! map key. They do not stand in the settings: the payments service may sign those too, and whoever breaks into it could then name three
//! servers of his own and say what time it is.
//!
//! The servers have to speak version 1 of Roughtime (RFC 10049) at its own port, the only one that this program may send such packets to.
//! Three different operators are the least: one that lies is then outvoted by the other two.
//!
//! A map with a fault in this list is refused as a whole, already when the operator signs it. A list that this program cannot use after all
//! is not replaced by that of the program: the time is then not certain, and the status says what is wrong.

use azlin_proto::placement::time_servers::{TimeKey, TimeServer, TimeServers};
use azlin_proto::units::Millis;
use azlin_regbase::SmallText;
use azlin_timeguard::roughtime::servers::MIN_OPERATORS;
use azlin_timeguard::roughtime::{ServerEntry, ServerKey, ServerList};
use azlin_timeguard::sources::{SourceId, SourceKind};
use azlin_timeguard::{OperatorId, SourceReading, WallTime};
use futures::future::BoxFuture;

use super::{program_millis, Asked, Clocks, NoServers, Reply, Round, Rounds};
use crate::s3d::map::Held;
use crate::s3d::BuildKind;

/// The port of Roughtime (RFC 10049 section 12.1). The locks and the firewall of the server let its questions out to this one alone.
pub const PORT: u16 = 5319;

/// A time server of the program's own list.
#[derive(Clone, Copy, Debug)]
struct Known {
    operator: &'static str,
    host: &'static str,
    key: &'static str,
}

/// The time servers that a cluster asks when its map names no others. Each operator shows the key and "RFC 10049" on a page of its own,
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
        host: "roughtime.se",
        key: "S3AzfZJ5CjSdkJ21ZJGbxqdYP/SoE8fXKY0+aicsehI=",
    },
    Known {
        operator: "sidn labs",
        host: "rough.time.nl",
        key: "v2CievhgKsxzlWPwIkYFUXeA51Akhkv5uhJCj1/kbiY=",
    },
    Known {
        operator: "tanner ryan",
        host: "time.txryan.com",
        key: "iBVjxg/1j7y1+kQUTBYdTabxCppesU/07D4PMDJk2WA=",
    },
];

/// One line of a list.
pub(super) struct Row {
    pub(super) operator: String,
    pub(super) host: String,
    pub(super) port: u16,
    pub(super) key: [u8; 32],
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
pub struct Servers {
    list: ServerList,
    places: Vec<Place>,
}

impl Servers {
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
    Servers(Servers),
    /// The clock of the machine ([`OwnMachine`]).
    OwnMachine,
    /// Nobody: the time is not certain.
    Nobody(NoServers),
}

/// Whom a build of this `kind` asks, by what it has of the map of its cluster.
///
/// A server whose copy of the map was damaged asks nobody until it has the map again. Example: the operator took a time server out of the
/// list because its key was stolen. This server took that map and cannot read it any more, so it must not go back to the list of the
/// program.
#[must_use]
pub fn by_the_map(held: &Held, kind: BuildKind) -> Listed {
    match held {
        Held::NoMap => listed(None, kind),
        Held::Map(current) => listed(Some(&current.map.time_servers), kind),
        Held::OnlyMemory { why, .. } => Listed::Nobody(NoServers(format!(
            "the copy of the map of the cluster does not count: {why}"
        ))),
    }
}

/// Whom a build of this `kind` asks when the map of its cluster says `named`. `None`: this server has no map yet.
#[must_use]
pub fn listed(named: Option<&TimeServers>, kind: BuildKind) -> Listed {
    let rows = match (named, kind) {
        (None | Some(TimeServers::OfTheProgram), BuildKind::Dev) => return Listed::OwnMachine,
        (None | Some(TimeServers::OfTheProgram), BuildKind::Release) => {
            DEFAULT.iter().map(Row::of_the_program).collect()
        }
        (Some(TimeServers::These(servers)), BuildKind::Dev | BuildKind::Release) => {
            Ok(servers.iter().map(Row::of_the_map).collect())
        }
    };
    match rows.and_then(checked) {
        Ok(servers) => Listed::Servers(servers),
        Err(why) => Listed::Nobody(NoServers(why)),
    }
}

impl Row {
    fn of_the_program(known: &Known) -> Result<Row, String> {
        let key = TimeKey::parse(known.key).map_err(|why| format!("{}: {why}", known.host))?;
        Ok(Row {
            operator: known.operator.to_owned(),
            host: known.host.to_owned(),
            port: PORT,
            key: *key.as_bytes(),
        })
    }

    fn of_the_map(server: &TimeServer) -> Row {
        Row {
            operator: server.operator.clone(),
            host: server.host.clone(),
            port: PORT,
            key: *server.key.as_bytes(),
        }
    }
}

impl Place {
    /// As it stands in the status: `time.example.com:5319` or `[2001:db8::7]:5319`.
    pub(super) fn address(&self) -> String {
        if self.host.contains(':') {
            format!("[{}]:{}", self.host, self.port)
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }
}

/// Reads each row, and looks whether there are enough operators.
pub(super) fn checked(rows: Vec<Row>) -> Result<Servers, String> {
    let mut operators: Vec<String> = Vec::new();
    let mut entries = Vec::with_capacity(rows.len());
    let mut places = Vec::with_capacity(rows.len());
    for (at, row) in rows.into_iter().enumerate() {
        let number = u16::try_from(at).map_err(|_| "the list is too long".to_owned())?;
        // "One" and "one" are the same operator, and have one voice
        let operator = row.operator.trim().to_lowercase();
        let place = Place {
            operator: operator.clone(),
            host: row.host,
            port: row.port,
        };
        let address = place.address();
        if operator.is_empty() {
            return Err(format!("{address} has no operator"));
        }
        let known = operators.iter().position(|other| *other == operator);
        let voice = known.unwrap_or(operators.len());
        if known.is_none() {
            operators.push(operator);
        }
        let voice = u16::try_from(voice).map_err(|_| "the list is too long".to_owned())?;
        entries.push(ServerEntry {
            source: SourceId::new(number),
            operator: OperatorId::new(voice),
            key: ServerKey::new(row.key).map_err(|why| format!("the key of {address}: {why}"))?,
            address: SmallText::new(&address).map_err(|why| why.to_string())?,
        });
        places.push(place);
    }
    let list = ServerList::new(entries).map_err(|why| why.to_string())?;
    Ok(Servers { list, places })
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
