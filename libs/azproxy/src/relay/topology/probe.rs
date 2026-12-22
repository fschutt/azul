//! One look at one server: does it answer, does it take writes, how far is it, is it in a cluster.
//!
//! No right beyond a normal user of the database is needed: `@@read_only` and the GTID variables can be read by everybody, and how
//! far a replica is behind comes from the positions of the primary that this proxy saw ([`History`]), not from `SHOW REPLICA STATUS`.

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use super::{config::Kind, position::Position};
use crate::relay::{
    backend::{BackendKind, BindValue, QueryResult, RelayError, SqlBackend},
    dialect::Server,
};

/// How long one look waits for a server.
pub const TIMEOUT: Duration = Duration::from_secs(3);
/// The time between two looks.
pub const EVERY: Duration = Duration::from_secs(1);
/// The most positions of a primary that are kept: ten minutes, one a second.
const MOST_SAMPLES: usize = 600;

/// Which database a server is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flavor {
    MariaDb,
    MySql,
    /// One address, or several of one cluster; it replicates by itself, and its answer to the questions about replicas is an error.
    TiDb,
    LibSql,
}

/// What a look found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Look {
    pub flavor: Flavor,
    pub writable: bool,
    pub member: bool,
    pub position: Option<Position>,
    pub latency_ms: u64,
}

fn cell(result: &QueryResult, row: usize, column: usize) -> Option<String> {
    match result.rows.get(row)?.get(column)? {
        BindValue::Text(text) | BindValue::Decimal(text) => Some(text.clone()),
        BindValue::Int(number) => Some(number.to_string()),
        BindValue::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
        BindValue::Null | BindValue::Float(_) => None,
    }
}

fn ask(server: &dyn SqlBackend, sql: &str) -> Result<QueryResult, RelayError> {
    server.execute(sql, &[], 64)
}

/// Where a server is, and whether it takes writes, in one question: the two belong together.
///
/// # Errors
///
/// The error of the server.
pub fn state(server: &dyn SqlBackend, flavor: Flavor) -> Result<(Option<Position>, bool), RelayError> {
    let text = |rows: &QueryResult, column: usize| cell(rows, 0, column).unwrap_or_default();
    Ok(match flavor {
        Flavor::MariaDb => {
            let rows = ask(server, "SELECT @@global.gtid_current_pos, @@global.gtid_binlog_state, @@global.gtid_slave_pos, @@global.read_only")?;
            (Position::mariadb(&text(&rows, 0), &text(&rows, 1), &text(&rows, 2)), is_open(cell(&rows, 0, 3)))
        }
        Flavor::MySql => {
            let rows = ask(server, "SELECT @@global.gtid_executed, @@global.read_only")?;
            (Position::mysql(&text(&rows, 0)), is_open(cell(&rows, 0, 1)))
        }
        // Closed for all, or for all but the administrators. The servers of the cloud hide the two.
        Flavor::TiDb => match ask(server, "SELECT @@global.tidb_restricted_read_only, @@global.tidb_super_read_only") {
            Ok(rows) => (None, is_open(cell(&rows, 0, 0)) && is_open(cell(&rows, 0, 1))),
            Err(error) if error.is_connection_error() => return Err(error),
            Err(_) => (None, true),
        },
        Flavor::LibSql => (None, true),
    })
}

/// Only a plain no of `read_only` counts as open: MariaDB 12 has words here (NO_LOCK and more) where the others have 0 and 1.
fn is_open(read_only: Option<String>) -> bool {
    read_only.is_some_and(|text| matches!(text.to_ascii_uppercase().as_str(), "0" | "OFF"))
}

/// Whether the server is in a Galera cluster that has its majority and is ready, or an online member of a MySQL group.
fn is_member(server: &dyn SqlBackend, flavor: Flavor) -> Result<bool, RelayError> {
    match flavor {
        Flavor::LibSql => Ok(false),
        // Each of its servers takes writes and shows them to the others at once.
        Flavor::TiDb => Ok(true),
        Flavor::MariaDb | Flavor::MySql => {
            let status = ask(server, "SHOW GLOBAL STATUS WHERE Variable_name IN ('wsrep_ready', 'wsrep_cluster_status')")?;
            let value = |name: &str| (0..status.rows.len()).find(|row| cell(&status, *row, 0).is_some_and(|found| found.eq_ignore_ascii_case(name))).and_then(|row| cell(&status, row, 1));
            if value("wsrep_cluster_status").is_some_and(|text| text.eq_ignore_ascii_case("Primary")) && value("wsrep_ready").is_some_and(|text| text.eq_ignore_ascii_case("ON")) {
                return Ok(true);
            }
            if flavor == Flavor::MariaDb {
                return Ok(false);
            }
            // A member on the small side of a cut calls itself ONLINE; the ones it does not reach are UNREACHABLE in its list. Without a
            // majority it is no member of anything.
            let group = ask(server, "SELECT MEMBER_STATE, MEMBER_ID = @@global.server_uuid FROM performance_schema.replication_group_members");
            Ok(group.is_ok_and(|rows| {
                let online = |row: &usize| cell(&rows, *row, 0).is_some_and(|state| state.eq_ignore_ascii_case("ONLINE"));
                let count = (0..rows.rows.len()).filter(online).count();
                count * 2 > rows.rows.len() && (0..rows.rows.len()).any(|row| online(&row) && cell(&rows, row, 1).as_deref() == Some("1"))
            }))
        }
    }
}

/// Looks at a server.
///
/// # Errors
///
/// The error of the server; its text holds no address and no secret.
pub fn look(server: &dyn SqlBackend, kind: Kind) -> Result<Look, RelayError> {
    let started = Instant::now();
    if server.kind() == BackendKind::LibSql {
        server.check()?;
        return Ok(Look { flavor: Flavor::LibSql, writable: true, member: false, position: None, latency_ms: millis(started) });
    }
    let head = ask(server, "SELECT VERSION()")?;
    let latency_ms = millis(started);
    let name = cell(&head, 0, 0).unwrap_or_default();
    let flavor = match Server::of(&name) {
        Server::TiDb => Flavor::TiDb,
        Server::MySql if name.to_ascii_lowercase().contains("mariadb") => Flavor::MariaDb,
        Server::MySql => Flavor::MySql,
    };
    let member = kind == Kind::MultiPrimary && is_member(server, flavor)?;
    // Asked last, so that "open" is as new as it can be.
    let (position, writable) = state(server, flavor)?;
    Ok(Look { flavor, writable, member, position, latency_ms })
}

/// Whether `read_only` stops this user. On MariaDB the right to close a server is also the right to write to a closed one.
///
/// # Errors
///
/// The error of the server. The answer holds a hash of the password and is not passed on.
pub fn is_bound(server: &dyn SqlBackend) -> Result<bool, RelayError> {
    let rows = ask(server, "SHOW GRANTS")?;
    // A list that was cut may hide the right: such a user is taken for one that has it.
    Ok(!rows.truncated && !(0..rows.rows.len()).filter_map(|row| cell(&rows, row, 0)).any(|line| {
        let line = line.to_ascii_uppercase();
        line.contains(" ON *.* ") && ["ALL PRIVILEGES", "SUPER", "READ_ONLY ADMIN", "READ ONLY ADMIN", "CONNECTION_ADMIN"].iter().any(|right| line.contains(right))
    }))
}

/// How the replication of a server stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Applied {
    /// It follows nobody.
    NoSource,
    /// Everything that it received is applied.
    All,
    /// Some of what it received is not applied yet.
    NotYet,
    /// It says that it has read everything, and without GTIDs nobody can tell whether the threads that apply are done. With the place it has reached.
    Unknown(String),
    /// The part that applies has stopped, and something is left.
    Stopped,
}

/// The connections of a server to its sources, each with its name. MariaDB can have several, and a plain `SHOW SLAVE STATUS` or
/// `STOP SLAVE` means the one without a name only.
fn sources(server: &dyn SqlBackend, flavor: Flavor) -> Result<QueryResult, RelayError> {
    if flavor == Flavor::MySql {
        ask(server, "SHOW REPLICA STATUS").or_else(|error| ask(server, "SHOW SLAVE STATUS").map_err(|_| error))
    } else {
        ask(server, "SHOW ALL SLAVES STATUS")
    }
}

/// The names of the connections of a MariaDB server to its sources; the usual one has an empty name.
///
/// # Errors
///
/// The error of the server.
pub fn source_names(server: &dyn SqlBackend) -> Result<Vec<String>, RelayError> {
    let rows = sources(server, Flavor::MariaDb)?;
    let at = rows.columns.iter().position(|column| column.name.eq_ignore_ascii_case("Connection_name"));
    Ok((0..rows.rows.len()).map(|row| at.and_then(|at| cell(&rows, row, at)).unwrap_or_default()).collect())
}

/// Whether a replica has applied everything that it received, on every connection to a source.
///
/// "Has read all relay log" does not say so: with several threads that apply, it is what the thread says that hands out the work, while
/// the others still wait for a lock (tried on MariaDB 11.4 with `slave_parallel_threads = 4`). The place in the log does not say so either:
/// it is the furthest that any thread has finished, and two domains are not in order with each other. The GTIDs of what was received,
/// against the position of the server, do say it.
///
/// # Errors
///
/// The error of the server; the user needs the right to see the replication.
pub fn applied(server: &dyn SqlBackend, flavor: Flavor) -> Result<Applied, RelayError> {
    if flavor == Flavor::TiDb {
        return Ok(Applied::NoSource);
    }
    let rows = sources(server, flavor)?;
    if rows.rows.is_empty() {
        return Ok(Applied::NoSource);
    }
    let value = |row: usize, names: [&str; 2]| names.iter().find_map(|name| rows.columns.iter().position(|column| column.name.eq_ignore_ascii_case(name))).and_then(|at| cell(&rows, row, at)).unwrap_or_default();
    // Asked after the rows: what they name as received has to be here now.
    let (here, _) = state(server, flavor)?;
    let mut unknown: Vec<String> = Vec::new();
    for row in 0..rows.rows.len() {
        let received = if flavor == Flavor::MySql {
            Position::mysql(&value(row, ["Retrieved_Gtid_Set"; 2]))
        } else {
            // Without GTIDs, the column may hold an old one.
            Some(value(row, ["Using_Gtid"; 2])).filter(|using| !using.eq_ignore_ascii_case("no")).and_then(|_| Position::mariadb(&value(row, ["Gtid_IO_Pos"; 2]), "", ""))
        };
        let is_done = match (&received, &here) {
            // A primary that died in the middle of sending a write: what did not arrive whole is no write and has no GTID here.
            (Some(received), Some(here)) => here.covers(received),
            _ => {
                let place = |names: [[&str; 2]; 2]| (value(row, names[0]), value(row, names[1]));
                let reached = place([["Relay_Master_Log_File", "Relay_Source_Log_File"], ["Exec_Master_Log_Pos", "Exec_Source_Log_Pos"]]);
                let is_there = place([["Master_Log_File", "Source_Log_File"], ["Read_Master_Log_Pos", "Read_Source_Log_Pos"]]) == reached;
                let says_so = value(row, ["Slave_SQL_Running_State", "Replica_SQL_Running_State"]).to_ascii_lowercase().contains("has read all relay log");
                if !is_there && says_so {
                    unknown.push(format!("{}:{}", reached.0, reached.1));
                }
                is_there || says_so
            }
        };
        if !is_done {
            return Ok(if value(row, ["Slave_SQL_Running", "Replica_SQL_Running"]).eq_ignore_ascii_case("yes") { Applied::NotYet } else { Applied::Stopped });
        }
    }
    Ok(if unknown.is_empty() { Applied::All } else { Applied::Unknown(unknown.join(" ")) })
}

fn millis(since: Instant) -> u64 {
    u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// The positions of one primary, each with the time this proxy saw it. A replica is as far behind as the oldest position it does not have.
#[derive(Clone, Debug, Default)]
pub struct History {
    samples: VecDeque<(u64, Position)>,
    /// When the primary answered last.
    alive_ms: u64,
}

impl History {
    /// Keeps a position of the primary, from a look or from a write. Within one second the newer position takes the place of the last
    /// one and the older time stays, so a replica is never called fresher than it is, and at most a second staler.
    pub fn add(&mut self, now_ms: u64, position: &Position) {
        self.alive_ms = self.alive_ms.max(now_ms);
        if let Some((seen, last)) = self.samples.back_mut() {
            if last.covers(position) {
                return;
            }
            if now_ms.saturating_sub(*seen) < 1_000 && position.covers(last) {
                *last = position.clone();
                return;
            }
        }
        self.samples.push_back((now_ms, position.clone()));
        while self.samples.len() > MOST_SAMPLES {
            self.samples.pop_front();
        }
    }

    /// The last position that is known.
    #[must_use]
    pub fn last(&self) -> Option<Position> {
        self.samples.back().map(|(_, position)| position.clone())
    }

    /// When the primary answered last. Its writes ended there, so the clock of its replicas stands still too.
    #[must_use]
    pub fn alive_ms(&self) -> u64 {
        self.alive_ms
    }

    /// How far a server at `position` is behind, or was when the primary answered last, in milliseconds. A replica that was fresh when
    /// the primary died stays readable, though the last writes of the primary may never have reached it. `None` when nothing is known of the primary, or when the server is behind everything that is kept.
    #[must_use]
    pub fn lag_ms(&self, now_ms: u64, position: &Position) -> Option<u64> {
        // The samples grow, so the first one that the server does not have is found from the end.
        let missing = self.samples.iter().rev().take_while(|(_, one)| !position.covers(one)).count();
        if missing == 0 {
            return if self.samples.is_empty() { None } else { Some(0) };
        }
        if missing == self.samples.len() {
            // The server has nothing that was seen here. It may be only one write behind the first look, or hours.
            return None;
        }
        self.samples.get(self.samples.len() - missing).map(|(seen, _)| now_ms.min(self.alive_ms).saturating_sub(*seen))
    }
}

#[cfg(test)]
#[path = "probe_test.rs"]
mod tests;
