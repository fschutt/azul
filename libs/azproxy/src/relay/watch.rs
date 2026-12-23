//! Writes to the database of a site that go past every proxy of its network: a console, another program, a copy that was put back. What the apps write
//! is known at once ([`crate::answers::written`]), so nothing that is kept has to be asked again because it got old; this is for the rest.
//!
//! Every kept answer is asked again in turn within ten minutes while the site has visitors ([`Answers::take_old`]): one that is another one, though
//! nobody wrote its tables, was changed by somebody else. MySQL and MariaDB also say for each table when it was written last. A time that moved without
//! a write that came through a proxy says the same after half a minute; a table that an app wrote in between hides it, and then the turn finds it. TiDB
//! has no such question for the user of one database.

use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use super::{
    backend::RelayError,
    dialect::{self, Server},
    front::Target,
    mysql::MySqlConn,
};
use crate::answers::{Answers, Watched};

/// The time between two looks.
pub(super) const LOOK_EVERY: Duration = Duration::from_secs(30);
static TIMES: &str = "SELECT CONCAT(COALESCE(update_time, '-'), '|', table_name) FROM information_schema.tables WHERE table_schema = DATABASE() AND table_type = 'BASE TABLE'";
/// MySQL 8 keeps the times for a day unless a connection says otherwise; MariaDB does not know the word, and does not keep them.
static FRESH: &str = "SET SESSION information_schema_stats_expiry = 0";
/// The most tables that are looked at.
const MOST_TABLES: usize = 5_000;

/// The times of the tables at one moment.
struct Seen {
    /// The moment before the question, on the clock of the writes.
    tick: u64,
    times: HashMap<String, String>,
}

/// What was seen of one database.
#[derive(Default)]
pub(super) struct Watch {
    next: Option<Instant>,
    seen: Option<Seen>,
}

/// The tables whose time moved since `before` without a write that `is_known`.
fn foreign(before: &Seen, now: &HashMap<String, String>, is_known: impl Fn(&str) -> bool) -> Vec<String> {
    let mut found: Vec<String> = now.iter().filter(|(name, time)| before.times.get(*name) != Some(time) && !is_known(name)).map(|(name, _)| name.clone()).collect();
    found.extend(before.times.keys().filter(|name| !now.contains_key(*name) && !is_known(name)).cloned());
    found.sort();
    found
}

fn times(lines: Vec<String>) -> HashMap<String, String> {
    lines.into_iter().filter_map(|line| line.split_once('|').map(|(time, name)| (name.to_ascii_lowercase(), time.to_string()))).collect()
}

/// A statement that says of `tables` that they were written, for everybody who listens to what the apps write.
fn word_of(tables: &[String]) -> Vec<String> {
    tables.iter().filter(|name| !name.contains('`')).map(|name| format!("UPDATE `{name}` SET written_past_the_proxy = 1")).collect()
}

impl Watch {
    /// Looks when it is time, and only while the site has visitors: what was written in a quiet time is found at the first look after it.
    pub(super) fn look(&mut self, target: &Arc<Target>, answers: &Answers) {
        if answers.is_only_ours() || !answers.is_visited() || self.next.is_some_and(|next| Instant::now() < next) {
            return;
        }
        self.next = Some(Instant::now() + LOOK_EVERY);
        let tick = answers.written.now();
        let asked = if target.is_tidb() { Ok(None) } else { target.ask_plain(&mut |conn: &mut MySqlConn| {
            if Server::of(conn.version()) == Server::TiDb {
                return Ok((None, true));
            }
            let is_clean = conn.version().to_ascii_lowercase().contains("mariadb");
            if !is_clean {
                let _ = conn.com_query(FRESH, 1);
            }
            let all = conn.com_query(TIMES, MOST_TABLES)?;
            if all.truncated {
                // Which ones are missing may be others the next time, and the connection still has them.
                return Err(RelayError::BadConfig("more tables than are looked at".to_string()));
            }
            Ok((Some(times(dialect::lines(&all.rows)?)), is_clean))
        }) };
        match asked {
            Err(RelayError::Busy { .. } | RelayError::Io(_) | RelayError::Timeout(_)) => {}
            Ok(Some(now)) if now.values().any(|time| time != "-") => {
                if let Some(before) = &self.seen {
                    let found = foreign(before, &now, |name| answers.written.last(&[Arc::from(name)]) > before.tick);
                    target.wrote_past(&word_of(&found));
                }
                self.seen = Some(Seen { tick, times: now });
                answers.set_watched(Watched::Told);
            }
            Ok(None) => answers.set_watched(Watched::InTurn),
            Ok(Some(_)) | Err(_) => {
                self.seen = None;
                answers.set_watched(Watched::No);
            }
        }
    }
}

#[cfg(test)]
#[path = "watch_test.rs"]
mod tests;
