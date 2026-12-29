//! The result cache of keyed reads (DESIGN 4.10): the client keeps the answer of an approved read by its handle and its values,
//! and a write of the same client drops every answer that read a table the write touches.
//!
//! - A key is the handle of the statement and the encoded values, under the scope of the visitor's token: a new token (another
//!   visitor, a login, a logout) empties the cache, so an answer bound to one visitor's claims is never shown to another.
//! - The tables are opaque tags (`table_tag`, keyed with the site key), so the client learns no table names. A write whose tables
//!   are unknown (a trigger, a procedure, a text the lint could not read) drops everything.
//! - Writes of other visitors are not seen here: the TTL bounds how old an answer can be.
//! - Caps: entries, bytes in all, bytes of one answer, the length of a key, tags per entry. An answer over a cap is not kept; the
//!   oldest entries go first when the cache is full. Nothing here grows without a limit and nothing panics.
//! - No clock and no I/O: the caller passes the time in milliseconds. The client runtime (PHP-wasm) and the tests use the same code.

use std::collections::{BTreeMap, HashMap};

use azlin_sdt::text::hex;
use azul_crypto::{
    hash::{hash_parts, HashRole},
    kdf,
};

use super::tokens::{tokens, verb, Token};

/// The settings of the cache of one site.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    /// On by default for the reads of handle mode.
    pub enabled: bool,
    pub ttl_ms: u64,
    pub max_entries: usize,
    pub max_bytes: usize,
    pub max_entry_bytes: usize,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings { enabled: true, ttl_ms: 10_000, max_entries: 2_000, max_bytes: 8 << 20, max_entry_bytes: 256 << 10 }
    }
}

impl Settings {
    /// The hard caps: a setting above one is lowered to it.
    pub const HARD: Settings = Settings { enabled: true, ttl_ms: 3_600_000, max_entries: 50_000, max_bytes: 256 << 20, max_entry_bytes: 16 << 20 };

    /// The settings with every number inside its hard cap.
    #[must_use]
    pub fn capped(self) -> Settings {
        let hard = Settings::HARD;
        Settings {
            enabled: self.enabled,
            ttl_ms: self.ttl_ms.min(hard.ttl_ms),
            max_entries: self.max_entries.min(hard.max_entries),
            max_bytes: self.max_bytes.min(hard.max_bytes),
            max_entry_bytes: self.max_entry_bytes.min(hard.max_entry_bytes).min(self.max_bytes.min(hard.max_bytes)),
        }
    }
}

/// The longest key and the most table tags of one entry.
pub const MAX_KEY_BYTES: usize = 64 << 10;
pub const MAX_TAGS: usize = 64;

/// The most tables whose writes are counted one by one.
const MAX_WRITTEN: usize = 10_000;

/// The tables a statement touches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tables {
    Known(Vec<String>),
    /// Not known: a write of this kind drops every answer, a read of this kind is not kept.
    Unknown,
}

/// The opaque tag of a table: the client compares tags and never sees the name.
///
/// # Errors
///
/// The text of the crypto crate when the key cannot be used.
pub fn table_tag(site_key: &[u8], table: &str) -> Result<String, String> {
    let lower = table.trim_matches('`').to_ascii_lowercase();
    let mac = kdf::mac(site_key, &[b"azl-sql-table-v1\0".as_slice(), lower.as_bytes()].concat()).map_err(|error| format!("the tag of a table cannot be made: {error:?}"))?;
    Ok(hex(&mac[..8]))
}

/// The key of one read: the handle, then each value with its length in front, so two lists of values never give one key.
#[must_use]
pub fn key_of(handle: &str, values: &[&[u8]]) -> Option<Vec<u8>> {
    let mut key = Vec::with_capacity(handle.len() + 1 + values.iter().map(|value| value.len() + 4).sum::<usize>());
    key.extend_from_slice(handle.as_bytes());
    key.push(0);
    for value in values {
        let len = u32::try_from(value.len()).ok()?;
        key.extend_from_slice(&len.to_le_bytes());
        key.extend_from_slice(value);
        if key.len() > MAX_KEY_BYTES {
            return None;
        }
    }
    Some(key)
}

struct Kept {
    answer: Vec<u8>,
    tags: Vec<String>,
    until_ms: u64,
    order: u64,
}

/// What [`Cache::get`] found.
#[derive(Debug, PartialEq, Eq)]
pub enum Lookup<'a> {
    Hit(&'a [u8]),
    Miss,
}

/// The counts of a cache, for the measurements.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub hits: u64,
    pub misses: u64,
    pub kept: u64,
    pub not_kept: u64,
    pub dropped_by_writes: u64,
    pub evicted: u64,
    pub expired: u64,
}

/// The cache of one site in one client.
pub struct Cache {
    settings: Settings,
    scope: Vec<u8>,
    entries: HashMap<Vec<u8>, Kept>,
    by_order: BTreeMap<u64, Vec<u8>>,
    bytes: usize,
    next: u64,
    /// How often a write touched each table, and how often one touched tables that are not known. A read that began before such a write
    /// may hold rows from before it and is not kept.
    written: HashMap<String, u64>,
    written_unknown: u64,
    pub counts: Counts,
}

impl Cache {
    #[must_use]
    pub fn new(settings: Settings) -> Cache {
        Cache { settings: settings.capped(), scope: Vec::new(), entries: HashMap::new(), by_order: BTreeMap::new(), bytes: 0, next: 0, written: HashMap::new(), written_unknown: 0, counts: Counts::default() }
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    #[must_use]
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// Names the visitor (a digest of the token, not the token): another scope empties the cache.
    pub fn set_scope(&mut self, scope: &[u8]) {
        if self.scope != scope {
            self.clear();
            self.scope = scope.to_vec();
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.by_order.clear();
        self.bytes = 0;
    }

    fn remove(&mut self, key: &[u8]) -> bool {
        match self.entries.remove(key) {
            Some(kept) => {
                self.by_order.remove(&kept.order);
                self.bytes -= kept.answer.len() + key.len();
                true
            }
            None => false,
        }
    }

    /// The kept answer of a read, if it is younger than its TTL.
    pub fn get(&mut self, key: &[u8], now_ms: u64) -> Lookup<'_> {
        if !self.settings.enabled {
            return Lookup::Miss;
        }
        let expired = self.entries.get(key).is_some_and(|kept| kept.until_ms <= now_ms);
        if expired {
            self.remove(key);
            self.counts.expired += 1;
        }
        match self.entries.get(key) {
            Some(kept) => {
                self.counts.hits += 1;
                Lookup::Hit(&kept.answer)
            }
            None => {
                self.counts.misses += 1;
                Lookup::Miss
            }
        }
    }

    /// Keeps the answer of a read. Returns whether it was kept: an answer over a cap, a key over [`MAX_KEY_BYTES`], more than
    /// [`MAX_TAGS`] tables or unknown tables are not kept.
    pub fn put(&mut self, key: &[u8], answer: &[u8], tables: &Tables, now_ms: u64) -> bool {
        let settings = self.settings;
        let tags = match tables {
            Tables::Known(tags) if tags.len() <= MAX_TAGS => tags,
            _ => {
                self.counts.not_kept += 1;
                return false;
            }
        };
        let size = answer.len() + key.len();
        if !settings.enabled || settings.max_entries == 0 || key.len() > MAX_KEY_BYTES || answer.len() > settings.max_entry_bytes || size > settings.max_bytes {
            self.counts.not_kept += 1;
            return false;
        }
        self.remove(key);
        while self.entries.len() >= settings.max_entries || self.bytes + size > settings.max_bytes {
            let Some((_, oldest)) = self.by_order.pop_first() else { break };
            if let Some(kept) = self.entries.remove(&oldest) {
                self.bytes -= kept.answer.len() + oldest.len();
                self.counts.evicted += 1;
            }
        }
        let order = self.next;
        self.next += 1;
        self.by_order.insert(order, key.to_vec());
        self.entries.insert(key.to_vec(), Kept { answer: answer.to_vec(), tags: tags.clone(), until_ms: now_ms.saturating_add(settings.ttl_ms), order });
        self.bytes += size;
        self.counts.kept += 1;
        true
    }

    /// The state of the writes on `tables`: taken before a read runs and compared after it ([`Cache::put_since`]).
    #[must_use]
    pub fn mark(&self, tables: &Tables) -> u64 {
        match tables {
            Tables::Unknown => 0,
            Tables::Known(tags) => tags.iter().fold(self.written_unknown, |sum, tag| sum.wrapping_add(self.written.get(tag).copied().unwrap_or(0))),
        }
    }

    /// [`Cache::put`], unless a write touched one of the tables since `mark` was taken.
    pub fn put_since(&mut self, key: &[u8], answer: &[u8], tables: &Tables, mark: u64, now_ms: u64) -> bool {
        if self.mark(tables) != mark {
            self.counts.not_kept += 1;
            return false;
        }
        self.put(key, answer, tables, now_ms)
    }

    /// A write of this client: every answer that read one of its tables goes; unknown tables empty the cache. Returns the count.
    pub fn write(&mut self, tables: &Tables) -> usize {
        match tables {
            Tables::Known(tags) if self.written.len() + tags.len() <= MAX_WRITTEN => {
                for tag in tags {
                    *self.written.entry(tag.clone()).or_insert(0) += 1;
                }
            }
            // Too many tables to count each: the one count for all of them.
            _ => self.written_unknown += 1,
        }
        let gone: Vec<Vec<u8>> = match tables {
            Tables::Unknown => self.entries.keys().cloned().collect(),
            Tables::Known(tags) => self.entries.iter().filter(|(_, kept)| kept.tags.iter().any(|tag| tags.contains(tag))).map(|(key, _)| key.clone()).collect(),
        };
        for key in &gone {
            self.remove(key);
        }
        self.counts.dropped_by_writes += gone.len() as u64;
        gone.len()
    }
}

/// One level of parentheses while [`tables_of`] reads.
#[derive(Clone, Copy, Default)]
struct Level {
    /// Between `FROM` (or `UPDATE`) and the next clause: a comma there is followed by another table.
    list: bool,
    /// The next token is a table.
    table: bool,
}

/// The tables a template names: after `FROM`, `JOIN`, `INSERT`, `REPLACE`, `UPDATE`, `USING`, and after each comma of such a list. A
/// text with something else in the place of a table is [`Tables::Unknown`], and so is a statement that is none of `SELECT`, `INSERT`,
/// `REPLACE`, `UPDATE` and `DELETE`: an answer with unknown tables is not kept, and a write to unknown tables empties the cache.
///
/// What stands behind a name is not seen: a view, a trigger, a cascade. An answer over one of them can be as old as the time an answer
/// is kept, and so can one that another proxy wrote to.
#[must_use]
pub fn tables_of(template: &str) -> Tables {
    tables_in(&tokens(template))
}

/// [`tables_of`] for a text that is read already.
#[must_use]
pub fn tables_in(tokens: &[Token]) -> Tables {
    let mut found: Vec<String> = Vec::new();
    for place in places(tokens).unwrap_or_default() {
        if !found.contains(&place.name) {
            found.push(place.name);
        }
    }
    if found.is_empty() || found.len() > MAX_TAGS {
        Tables::Unknown
    } else {
        Tables::Known(found)
    }
}

/// A place where a statement names a table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    /// The token with the name.
    pub at: usize,
    /// The name in lower case.
    pub name: String,
    /// The name of a database is before it.
    pub is_qualified: bool,
}

/// Every place where a statement names a table, in their order; `None` when a table cannot be told ([`tables_of`]).
#[must_use]
pub fn places(tokens: &[Token]) -> Option<Vec<Place>> {
    let verb = verb(tokens);
    if !["SELECT", "INSERT", "REPLACE", "UPDATE", "DELETE"].contains(&verb) {
        return None;
    }
    let mut found: Vec<Place> = Vec::new();
    let mut levels = vec![Level::default()];
    let mut at = 0;
    while at < tokens.len() {
        let token = &tokens[at];
        let next = tokens.get(at + 1);
        at += 1;
        let Some(level) = levels.last_mut() else { return None };
        if level.table {
            // Words between the verb and its table.
            if token.is(&["LOW_PRIORITY", "HIGH_PRIORITY", "DELAYED", "QUICK", "IGNORE", "INTO", "OR", "ROLLBACK", "ABORT", "FAIL", "REPLACE", "LATERAL"]) {
                continue;
            }
            level.table = false;
            match token {
                Token::Word { text, .. } => {
                    let (mut name, first) = (text, at - 1);
                    while tokens.get(at) == Some(&Token::Dot) {
                        let Some(Token::Word { text, .. }) = tokens.get(at + 1) else { return None };
                        name = text;
                        at += 2;
                    }
                    // `JSON_TABLE(...)`; `INSERT INTO a (b)` is no list.
                    if name.is_empty() || (level.list && tokens.get(at) == Some(&Token::Open)) || token.is(&["ONLY", "TABLE", "SELECT", "SET", "WHERE"]) {
                        return None;
                    }
                    found.push(Place { at: at - 1, name: name.to_ascii_lowercase(), is_qualified: at - 1 > first });
                }
                // A subquery reads its own tables; `(a, b)` and `(a JOIN b)` go on with the list.
                Token::Open => {
                    let query = next.is_some_and(|next| next.is(&["SELECT", "WITH", "VALUES"]));
                    levels.push(Level { list: !query, table: !query });
                }
                _ => return None,
            }
            continue;
        }
        match token {
            Token::Open => levels.push(Level::default()),
            Token::Close => {
                if levels.len() > 1 {
                    levels.pop();
                }
            }
            Token::Comma => level.table = level.list,
            Token::Word { text, quoted: false } => {
                let called = next == Some(&Token::Open);
                match text.as_str() {
                    "FROM" => *level = Level { list: true, table: true },
                    "JOIN" => level.table = true,
                    "STRAIGHT_JOIN" => level.table = level.list,
                    // Not the one of `FOR UPDATE`.
                    "UPDATE" if verb == "UPDATE" && !tokens.get(at.wrapping_sub(2)).is_some_and(|before| before.is(&["FOR", "ON"])) => *level = Level { list: true, table: true },
                    "INSERT" | "REPLACE" if !called && verb == text => *level = Level { list: false, table: true },
                    "USING" if !called => *level = Level { list: true, table: true },
                    "WHERE" | "GROUP" | "HAVING" | "ORDER" | "LIMIT" | "UNION" | "EXCEPT" | "INTERSECT" | "WINDOW" | "SET" | "VALUES" | "RETURNING" | "SELECT" => level.list = false,
                    _ => {}
                }
            }
            _ => {}
        }
    }
    (!levels.last().is_some_and(|level| level.table)).then_some(found)
}

/// [`tables_of`] with each name as its [`table_tag`].
///
/// # Errors
///
/// The text of the crypto crate when the key cannot be used.
pub fn tags_of(site_key: &[u8], template: &str) -> Result<Tables, String> {
    match tables_of(template) {
        Tables::Unknown => Ok(Tables::Unknown),
        Tables::Known(names) => names.iter().map(|name| table_tag(site_key, name)).collect::<Result<Vec<_>, _>>().map(Tables::Known),
    }
}

/// The digest of a token, for [`Cache::set_scope`]: the cache never holds the token itself.
#[must_use]
pub fn scope_of(token: &[u8]) -> Vec<u8> {
    hash_parts(HashRole::Id.alg(), &[b"azl-sql-scope-v1\0".as_slice(), token]).bytes.to_vec()
}

#[cfg(test)]
#[path = "resultcache_test.rs"]
mod tests;
