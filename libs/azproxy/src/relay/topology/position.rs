//! How far a server has applied the writes: the GTIDs of MariaDB and of MySQL, and whether one position covers another.
//!
//! A number alone does not name a write: after a primary was given up, the old one and the new one both have a write 5000 of the same
//! domain, and they are two different writes. So the server that made a write is a part of its name here.

use std::collections::BTreeMap;

/// The longest position that is read. A database server that sends more tells no position.
const MAX_TEXT: usize = 16 * 1024;
/// The most entries of a position. A real one has a few: one for each server that was a primary once.
const MAX_ENTRIES: usize = 512;

/// A position in the stream of writes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Position {
    MariaDb(MariaDb),
    /// MySQL: for each server id, the ranges of the writes that were applied (`UUID:1-77:80`).
    MySql(BTreeMap<String, Vec<(u64, u64)>>),
}

/// The position of a MariaDB server.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MariaDb {
    /// For each replication domain, the server and the number of the last write (`0-1-4711`).
    last: BTreeMap<u32, (u32, u64)>,
    /// For each domain and server, the number of the last write of that server that is here.
    have: BTreeMap<(u32, u32), u64>,
}

fn entries(text: &str) -> Option<Vec<(u32, u32, u64)>> {
    let text = text.trim();
    if text.len() > MAX_TEXT {
        return None;
    }
    let mut out = Vec::new();
    for part in text.split(',').map(str::trim).filter(|part| !part.is_empty()) {
        let mut fields = part.split('-');
        let entry = (fields.next()?.parse().ok()?, fields.next()?.parse().ok()?, fields.next()?.parse().ok()?);
        if fields.next().is_some() || out.len() >= MAX_ENTRIES {
            return None;
        }
        out.push(entry);
    }
    Some(out)
}

impl Position {
    /// Reads `@@gtid_current_pos`, `@@gtid_binlog_state` and `@@gtid_slave_pos` of MariaDB. A replica that writes no log of what it
    /// applies has the last one only. `None` when there is no position (the server writes no binary log), and for anything else.
    #[must_use]
    pub fn mariadb(current: &str, binlog_state: &str, slave_pos: &str) -> Option<Position> {
        let last = entries(current)?;
        if last.is_empty() {
            return None;
        }
        let mut out = MariaDb::default();
        for (domain, server, number) in last.iter().copied().chain(entries(binlog_state)?).chain(entries(slave_pos)?) {
            let have = out.have.entry((domain, server)).or_insert(number);
            *have = (*have).max(number);
        }
        out.last = last.into_iter().map(|(domain, server, number)| (domain, (server, number))).collect();
        Some(Position::MariaDb(out))
    }

    /// Reads `@@global.gtid_executed` of MySQL. `None` for an empty text and for anything else.
    #[must_use]
    pub fn mysql(text: &str) -> Option<Position> {
        let text = text.trim();
        if text.is_empty() || text.len() > MAX_TEXT {
            return None;
        }
        let mut servers: BTreeMap<String, Vec<(u64, u64)>> = BTreeMap::new();
        let mut count = 0usize;
        for part in text.split(',') {
            let mut fields = part.trim().split(':');
            let id = fields.next().filter(|id| id.len() == 36)?.to_ascii_lowercase();
            // MySQL 8.3 puts a tag between the id and its ranges; the ranges after it belong to `ID:TAG`.
            let mut key = id.clone();
            for field in fields {
                if field.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
                    key = format!("{id}:{field}");
                    continue;
                }
                let (from, to) = field.split_once('-').unwrap_or((field, field));
                let range = (from.trim().parse().ok()?, to.trim().parse().ok()?);
                count += 1;
                if range.1 < range.0 || count > MAX_ENTRIES {
                    return None;
                }
                servers.entry(key.clone()).or_default().push(range);
            }
        }
        for ranges in servers.values_mut() {
            ranges.sort_unstable();
        }
        Some(Position::MySql(servers))
    }

    /// Whether everything up to `floor` was applied here. Positions of two kinds of server cannot be compared: `false`.
    #[must_use]
    pub fn covers(&self, floor: &Position) -> bool {
        match (self, floor) {
            (Position::MariaDb(have), Position::MariaDb(need)) => need.last.iter().all(|(domain, (server, number))| have.have.get(&(*domain, *server)).is_some_and(|have| have >= number)),
            (Position::MySql(have), Position::MySql(need)) => {
                need.iter().all(|(id, ranges)| ranges.iter().all(|(from, to)| have.get(id).is_some_and(|have| have.iter().any(|(first, last)| first <= from && to <= last))))
            }
            _ => false,
        }
    }

    /// How many of the writes of `other` are here.
    #[must_use]
    pub fn shared_with(&self, other: &Position) -> u64 {
        match (self, other) {
            (Position::MariaDb(mine), Position::MariaDb(theirs)) => theirs.have.iter().map(|(key, number)| mine.have.get(key).map_or(0, |have| *have.min(number))).fold(0, u64::saturating_add),
            (Position::MySql(mine), Position::MySql(theirs)) => {
                let both = |a: &(u64, u64), b: &(u64, u64)| a.1.min(b.1).saturating_add(1).saturating_sub(a.0.max(b.0));
                theirs.iter().flat_map(|(id, ranges)| ranges.iter().map(move |range| (id, range))).map(|(id, range)| mine.get(id).map_or(0, |have| have.iter().map(|one| both(one, range)).fold(0, u64::saturating_add))).fold(0, u64::saturating_add)
            }
            _ => 0,
        }
    }

    /// Whether this server has a write that `other` does not have: the two have gone different ways, or `other` is behind.
    #[must_use]
    pub fn has_more_than(&self, other: &Position) -> bool {
        match (self, other) {
            (Position::MariaDb(mine), Position::MariaDb(theirs)) => mine.have.iter().any(|(key, number)| theirs.have.get(key).is_none_or(|have| have < number)),
            _ => !other.covers(self),
        }
    }
}

#[cfg(test)]
#[path = "position_test.rs"]
mod tests;
