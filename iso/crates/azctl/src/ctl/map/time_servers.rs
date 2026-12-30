//! `azctl map time-servers`: whom the servers of the cluster ask for the time.
//!
//! ```text
//! azctl map time-servers program                    the list that comes with the release (this is how a cluster begins)
//! azctl map time-servers these --file time.json     these, from at least three different operators
//! ```
//!
//! The file is a list:
//!
//! ```json
//! [
//!   {"operator": "one", "host": "time.one.example", "key": "11qYAYKxCrfVS/7TyWQHOg7hcvPapiMlrwIaaPcHURo="},
//!   {"operator": "two", "host": "time.two.example", "key": "PUAXw+hDiVqStwqnTRt+vJyYLM8uxJaMwM1V8Sr0Zgw="},
//!   {"operator": "three", "host": "2001:db8::7", "key": "/FHNjmIYoaONpH7QAjDwWAgW7RO6MwOsXeuRFUiQgCU="}
//! ]
//! ```
//!
//! `key` is the long-term key as its operator publishes it, in base64. The servers ask at the port of Roughtime (RFC 10049), so the host
//! has none.

use std::path::{Path, PathBuf};

use anyhow::Context as _;
use azlin_proto::placement::map::ClusterMap;
use azlin_proto::placement::time_servers::{TimeServer, TimeServers};

use super::super::out;

/// The two choices, as a person writes them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Whose {
    /// The list that comes with the release.
    Program,
    /// The ones in the file.
    These,
}

/// What follows `azctl map time-servers`.
#[derive(clap::Args, Debug, Clone)]
pub struct TimeServersArgs {
    /// Whom the servers ask.
    #[arg(value_enum)]
    whose: Whose,
    /// With `these`: a file with the operator, the host and the key of each
    #[arg(long)]
    file: Option<PathBuf>,
}

impl TimeServersArgs {
    /// # Errors
    /// `these` without a file, `program` with one, or a file that is no such list.
    pub fn read(&self) -> anyhow::Result<TimeServers> {
        match (self.whose, &self.file) {
            (Whose::Program, None) => Ok(TimeServers::OfTheProgram),
            (Whose::Program, Some(_)) => Err(out::err(out::REFUSED, "--file belongs to `these`")),
            (Whose::These, None) => Err(out::err(
                out::REFUSED,
                "say which, e.g. `azctl map time-servers these --file time.json`",
            )),
            (Whose::These, Some(file)) => in_the_file(file).map(TimeServers::These),
        }
    }
}

fn in_the_file(file: &Path) -> anyhow::Result<Vec<TimeServer>> {
    let shown = file.display();
    let text = std::fs::read_to_string(file).with_context(|| format!("{shown} cannot be read"))?;
    serde_json::from_str(&text).map_err(|e| {
        out::err(
            out::REFUSED,
            format!("{shown} is no list of time servers: {e}"),
        )
    })
}

/// Sets them in the draft.
///
/// # Errors
/// A list that no server could work with, such as one of two operators.
pub fn set_time_servers(map: &mut ClusterMap, servers: TimeServers) -> anyhow::Result<()> {
    servers
        .check()
        .map_err(|e| out::err(out::REFUSED, e.to_string()))?;
    map.time_servers = servers;
    Ok(())
}

/// As the operator reads them; `program` is the word of the command.
#[must_use]
pub fn time_servers_words(servers: &TimeServers) -> String {
    match servers {
        TimeServers::OfTheProgram => "program".to_string(),
        TimeServers::These(servers) => {
            let each: Vec<String> = servers.iter().map(words_of).collect();
            each.join(", ")
        }
    }
}

/// The whole key stands there: the operator compares it with the one that its owner publishes.
fn words_of(server: &TimeServer) -> String {
    let TimeServer {
        operator,
        host,
        key,
    } = server;
    format!("{host} of {operator} (key {key})")
}

/// What the list of the changes shows for `servers`, when the other map has `other`: of two lists only what the other one lacks. A list of
/// thirty servers with one new key is one server before and one after.
pub(super) fn words_beside(servers: &TimeServers, other: &TimeServers) -> Option<String> {
    let own: Vec<TimeServer> = match (servers, other) {
        (TimeServers::These(here), TimeServers::These(there)) => here
            .iter()
            .filter(|server| !there.contains(server))
            .cloned()
            .collect(),
        (TimeServers::OfTheProgram, TimeServers::OfTheProgram | TimeServers::These(_))
        | (TimeServers::These(_), TimeServers::OfTheProgram) => {
            return Some(time_servers_words(servers))
        }
    };
    (!own.is_empty()).then(|| time_servers_words(&TimeServers::These(own)))
}

#[cfg(test)]
#[path = "time_servers_tests.rs"]
mod tests;
