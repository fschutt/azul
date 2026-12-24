//! What a statement does to the tables: whether it reads or writes, which ones, whether it ends a transaction, and whether a page can show
//! the difference.

use std::time::Duration;

use super::resultcache::{tables_of, Tables};

/// The time in which a transaction ends that wrote a table: a `COMMIT` makes the writes of this long visible, and which ones is not known.
pub(crate) const TRANSACTION_MS: u64 = 60_000;
/// Tables that every page touches and no page shows: sessions, caches, queues. A name that ends in `_NAME` is one of them too.
static HOUSEKEEPING: [&str; 8] = ["sessions", "session", "cache", "cache_locks", "jobs", "failed_jobs", "job_batches", "actionscheduler_actions"];
/// What the texts hold with which WordPress keeps its short-lived values and its clock in the table of the options.
static OPTIONS_HOUSEKEEPING: [&str; 3] = ["_transient_", "'cron'", "'doing_cron'"];

/// What a statement does to the tables.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Effect {
    Reads(Tables),
    Writes(Tables),
    /// What a transaction wrote is seen by others from now on.
    Commits,
    Nothing,
}

/// The first word of a statement, in capital letters, after spaces, comments and brackets.
fn first_word(sql: &str) -> String {
    let mut rest = sql;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '(' || c == ';');
        if let Some(comment) = rest.strip_prefix("/*").filter(|comment| !comment.starts_with(['!', 'M'])) {
            let Some((_, after)) = comment.split_once("*/") else { return String::new() };
            rest = after;
        } else if let Some(comment) = rest.strip_prefix("--").or_else(|| rest.strip_prefix('#')) {
            let Some((_, after)) = comment.split_once('\n') else { return String::new() };
            rest = after;
        } else {
            return rest.chars().take_while(|c| c.is_ascii_alphabetic()).take(16).collect::<String>().to_ascii_uppercase();
        }
    }
}

pub(crate) fn effect(sql: &str) -> Effect {
    match first_word(sql).as_str() {
        // `WITH a AS (...) DELETE ...`, `ANALYZE DELETE ...`, `BEGIN NOT ATOMIC UPDATE ...`
        "WITH" | "ANALYZE" | "EXPLAIN" | "DESCRIBE" | "DESC" | "BEGIN" if [&b"update"[..], b"delete", b"insert", b"replace"].iter().any(|word| sql.as_bytes().windows(word.len()).any(|part| part.eq_ignore_ascii_case(word))) => Effect::Writes(Tables::Unknown),
        "SELECT" | "WITH" | "TABLE" | "VALUES" => {
            let from = sql.as_bytes().windows(4).any(|word| word.eq_ignore_ascii_case(b"from"));
            match tables_of(sql) {
                // `SELECT FOUND_ROWS()`, `SELECT @@sql_mode`.
                Tables::Unknown if !from => Effect::Nothing,
                tables => Effect::Reads(tables),
            }
        }
        "INSERT" | "UPDATE" | "DELETE" | "REPLACE" => Effect::Writes(tables_of(sql)),
        "COMMIT" => Effect::Commits,
        "SET" | "USE" | "SHOW" | "DESCRIBE" | "DESC" | "EXPLAIN" | "START" | "BEGIN" | "ROLLBACK" | "SAVEPOINT" | "RELEASE" | "PREPARE" | "DEALLOCATE" | "CHECK" | "ANALYZE" | "OPTIMIZE" | "KILL" => Effect::Nothing,
        // A change of the tables themselves, a call of a procedure, something new.
        _ => Effect::Writes(Tables::Unknown),
    }
}

/// What a statement means for what its connection wrote before.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Before {
    /// Others see it from now on: a `COMMIT`, a transaction that begins, a statement that cannot run inside one, or the switch that makes
    /// each statement one of its own.
    Ends,
    /// This one writes as well.
    Grows,
    /// It is as it was.
    Stays,
}

pub(crate) fn before(sql: &str) -> Before {
    match effect(sql) {
        Effect::Commits => Before::Ends,
        Effect::Writes(_) => Before::Grows,
        Effect::Nothing if ["START", "BEGIN", "CHECK", "ANALYZE", "OPTIMIZE"].contains(&first_word(sql).as_str()) || crate::answers::ends_silently(sql) => Before::Ends,
        Effect::Nothing | Effect::Reads(_) => Before::Stays,
    }
}

/// The text to tell when a transaction ends whose first write was `age` ago: after a long one nobody knows which tables it wrote to, so it is a write that
/// may be to any.
pub(crate) fn end_of(age: Duration) -> &'static str {
    if age.as_millis() < u128::from(TRANSACTION_MS / 2) { "COMMIT" } else { "" }
}

/// Whether a statement may have changed what a page shows: a write, or the end of a transaction that may hold one.
#[must_use]
pub fn shows(sql: &str) -> bool {
    match effect(sql) {
        Effect::Writes(tables) => !housekeeping(sql, &tables),
        Effect::Commits => true,
        Effect::Reads(_) | Effect::Nothing => false,
    }
}

/// Whether a write is one that no page shows.
pub(crate) fn housekeeping(sql: &str, tables: &Tables) -> bool {
    let Tables::Known(names) = tables else { return false };
    let own = |name: &String| HOUSEKEEPING.iter().any(|known| name == known || name.strip_suffix(known).is_some_and(|before| before.ends_with('_')));
    let options = |name: &String| (name == "options" || name.ends_with("_options")) && OPTIONS_HOUSEKEEPING.iter().any(|word| sql.contains(word));
    names.iter().all(|name| own(name) || options(name))
}

#[cfg(test)]
#[path = "effect_test.rs"]
mod tests;
