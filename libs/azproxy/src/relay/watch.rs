//! Writes to the database of a site that go past every proxy of its network: a console, another program, a copy that was put back. What the apps write
//! is known at once ([`crate::answers::written`]), so nothing that is kept has to be asked again because it got old; this is for the rest.
//!
//! Every kept answer is asked again in turn within ten minutes while the site has visitors ([`Answers::old`]): one that is another one, though
//! nobody wrote its tables, was changed by somebody else. MySQL and MariaDB also say for each table when it was written last. A time that moved without
//! a write that came through a proxy says the same within a minute; a table that an app wrote in between hides it, and then the turn finds it. TiDB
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
/// How long after a time that moved the word of another server may come, that it was an app that wrote.
const WORD_TIME: Duration = Duration::from_secs(5);
/// The most tables that are looked at.
const MOST_TABLES: usize = 5_000;

/// What a look at the times of the tables gave.
#[must_use]
#[derive(Debug, PartialEq, Eq)]
enum Looked {
    /// When each table was written last, by its name.
    Times(HashMap<String, String>),
    /// This server has no times for the user of one database.
    NoTimes,
    /// It keeps the times for a day and does not give newer ones to this user.
    OldTimes,
    /// Too many tables. Which ones are missing may be others the next time.
    TooMany,
}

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
    doubt: Option<Doubt>,
}

/// Tables whose time moved, and nobody has said yet that he wrote them.
struct Doubt {
    since: Instant,
    /// The moment after which a write of them is known to be the one.
    tick: u64,
    tables: Vec<String>,
}

/// The tables whose time moved since `before` without a write that `is_known`.
fn foreign(before: &Seen, now: &HashMap<String, String>, is_known: impl Fn(&str) -> bool) -> Vec<String> {
    // A server that was started again, or that let a table go from its memory, has no time for it any more: nobody wrote it.
    let mut found: Vec<String> = now.iter().filter(|(name, time)| before.times.get(*name) != Some(time) && !(*time == "-" && before.times.contains_key(*name)) && !is_known(name)).map(|(name, _)| name.clone()).collect();
    found.extend(before.times.keys().filter(|name| !now.contains_key(*name) && !is_known(name)).cloned());
    found.sort();
    found
}

fn times(lines: Vec<String>) -> HashMap<String, String> {
    lines.into_iter().filter_map(|line| line.split_once('|').map(|(time, name)| (name.to_ascii_lowercase(), time.to_string()))).collect()
}

/// A statement that says of `tables` that they were written, for everybody who listens to what the apps write.
pub(super) fn word_of(tables: &[String]) -> Vec<String> {
    tables.iter().filter(|name| !name.contains('`')).map(|name| format!("UPDATE `{name}` SET written_past_the_proxy = 1")).collect()
}

/// Whether a server of this version keeps the times: MySQL from 8 on. MariaDB, whose versions are higher, does not.
fn keeps_times(version: &str) -> bool {
    !version.to_ascii_lowercase().contains("mariadb") && version.split('.').next().and_then(|first| first.parse::<u32>().ok()).is_none_or(|first| first >= 8)
}

/// Asks for the times. The second part of the answer: the connection is as it was.
fn times_of(conn: &mut MySqlConn) -> Result<(Looked, bool), RelayError> {
    if Server::of(conn.version()) == Server::TiDb {
        return Ok((Looked::NoTimes, true));
    }
    let keeps = keeps_times(conn.version());
    if keeps {
        match conn.com_query(FRESH, 1) {
            Ok(_) => {}
            Err(RelayError::Backend(_)) => return Ok((Looked::OldTimes, true)),
            Err(why) => return Err(why),
        }
    }
    let all = conn.com_query(TIMES, MOST_TABLES)?;
    if all.truncated {
        // The rest of them is still on the connection, which goes.
        return Ok((Looked::TooMany, false));
    }
    let times = times(dialect::lines(&all.rows)?);
    // A server that was started a moment ago knows of no write yet.
    Ok((if times.values().any(|time| time != "-") { Looked::Times(times) } else { Looked::NoTimes }, !keeps))
}

impl Watch {
    /// Looks when it is time, and only while the site has visitors: what was written in a quiet time is found at the first look after it.
    pub(super) fn look(&mut self, target: &Arc<Target>, answers: &Answers) {
        if answers.is_only_ours() || !answers.is_visited() {
            return;
        }
        if let Some(doubt) = self.doubt.take_if(|doubt| doubt.since.elapsed() >= WORD_TIME) {
            let found: Vec<String> = doubt.tables.into_iter().filter(|name| answers.written.last(&[Arc::from(name.as_str())]) <= doubt.tick).collect();
            target.wrote_past(&word_of(&found));
        }
        if self.next.is_some_and(|next| Instant::now() < next) {
            return;
        }
        self.next = Some(Instant::now() + LOOK_EVERY);
        let tick = answers.written.now();
        let looked = if target.is_tidb() { Ok(Looked::NoTimes) } else { target.ask_plain(&mut times_of) };
        match looked {
            Ok(Looked::Times(now)) => {
                if let Some(before) = &self.seen {
                    let tables = foreign(before, &now, |name| answers.written.last(&[Arc::from(name)]) > before.tick);
                    if !tables.is_empty() {
                        self.doubt = Some(Doubt { since: Instant::now(), tick: before.tick, tables });
                    }
                }
                self.seen = Some(Seen { tick, times: now });
                answers.set_watched(Watched::Told);
            }
            Ok(Looked::NoTimes | Looked::OldTimes | Looked::TooMany) => self.goes_in_turn(answers),
            // No answer this time: what was seen before stays, and the next look finds what was written since.
            Err(RelayError::Busy { .. } | RelayError::Full(_) | RelayError::Io(_) | RelayError::Timeout(_)) => {}
            // This user may not ask, or the server says it in another way.
            Err(RelayError::BadConfig(_) | RelayError::BadRequest(_) | RelayError::Denied { .. } | RelayError::RateLimited { .. } | RelayError::Auth(_) | RelayError::Tls(_) | RelayError::Protocol(_) | RelayError::Backend(_)) => self.goes_in_turn(answers),
        }
    }

    /// The database does not say when a table was written: each answer is asked again in turn.
    fn goes_in_turn(&mut self, answers: &Answers) {
        self.seen = None;
        answers.set_watched(Watched::InTurn);
    }
}

#[cfg(test)]
#[path = "watch_test.rs"]
mod tests;
