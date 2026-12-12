//! The SQLite schema of a vault, and its versions.
//!
//! One database holds one vault. The tables (schema version 1):
//!
//! | table | what |
//! |---|---|
//! | `meta` | key / value: `schema_version`, `min_reader_schema`, `vault_id`, `vault_name`, `created`, `modified`, `application` |
//! | `folders` | the folders: an id (derived from the path, so two devices that make the same folder agree), the parent (`""` = top level), the name |
//! | `entries` | one row per item: kind, title, user name, password, one-time-code secret, notes, favourite, the card's fields, the dates, the group (`""` = none) and the `digest` (SHA-256 of the item's JSON: what changed since the last save) |
//! | `entry_urls`, `entry_tags`, `entry_fields`, `entry_history` | the lists of an item, in order: websites, tags, custom fields (name, value, hidden), earlier passwords |
//! | `entry_versions` | earlier copies of an item that a merge replaced by a newer one, so that no edit is lost |
//! | `attachments` | files attached to an item: name, media type, size, SHA-256, the bytes |
//! | `settings` | the vault's own settings, each with the time it changed (the generator's defaults, say) |
//! | `deleted` | tombstones: the id and the time of every deleted item, so that a merge can tell "deleted here" from "not there yet" |
//!
//! Every table holds secrets in the clear: the whole database image is sealed in the vault file
//! (`container.rs`), nothing else is. Schema changes follow one rule: an older build refuses a
//! database whose `min_reader_schema` is newer than its own version (it says so and writes
//! nothing); a newer build upgrades an older database step by step, inside one transaction, when
//! the vault is next saved ([`upgrade`]).

use crate::crypto::VaultError;
use crate::engine::{Cell, SqlEngine};

/// The schema version this build writes.
pub const SCHEMA_VERSION: u32 = 1;

/// The statements that make a version 1 database, in order.
pub static SCHEMA_V1: [&str; 16] = [
    "CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL)",
    "CREATE TABLE folders (id TEXT PRIMARY KEY, parent_id TEXT NOT NULL, name TEXT NOT NULL, \
     created INTEGER NOT NULL, modified INTEGER NOT NULL)",
    "CREATE TABLE entries (id TEXT PRIMARY KEY, folder_id TEXT NOT NULL, kind TEXT NOT NULL, \
     title TEXT NOT NULL, username TEXT NOT NULL, password TEXT NOT NULL, totp TEXT NOT NULL, \
     notes TEXT NOT NULL, favorite INTEGER NOT NULL, card_holder TEXT NOT NULL, \
     card_brand TEXT NOT NULL, card_number TEXT NOT NULL, card_expiry TEXT NOT NULL, \
     card_code TEXT NOT NULL, created INTEGER NOT NULL, modified INTEGER NOT NULL, \
     password_changed INTEGER NOT NULL, digest TEXT NOT NULL)",
    "CREATE TABLE entry_urls (entry_id TEXT NOT NULL, position INTEGER NOT NULL, url TEXT NOT NULL)",
    "CREATE TABLE entry_tags (entry_id TEXT NOT NULL, position INTEGER NOT NULL, tag TEXT NOT NULL)",
    "CREATE TABLE entry_fields (entry_id TEXT NOT NULL, position INTEGER NOT NULL, \
     name TEXT NOT NULL, value TEXT NOT NULL, hidden INTEGER NOT NULL)",
    "CREATE TABLE entry_history (entry_id TEXT NOT NULL, position INTEGER NOT NULL, \
     password TEXT NOT NULL, until INTEGER NOT NULL)",
    "CREATE TABLE entry_versions (version_key TEXT PRIMARY KEY, entry_id TEXT NOT NULL, \
     modified INTEGER NOT NULL, body TEXT NOT NULL)",
    "CREATE TABLE attachments (id TEXT PRIMARY KEY, entry_id TEXT NOT NULL, name TEXT NOT NULL, \
     media_type TEXT NOT NULL, size INTEGER NOT NULL, sha256 TEXT NOT NULL, \
     created INTEGER NOT NULL, data BLOB NOT NULL)",
    "CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL, modified INTEGER NOT NULL)",
    "CREATE TABLE deleted (id TEXT PRIMARY KEY, kind TEXT NOT NULL, deleted INTEGER NOT NULL)",
    "CREATE INDEX entries_group ON entries (folder_id)",
    "CREATE INDEX entry_urls_entry ON entry_urls (entry_id)",
    "CREATE INDEX entry_tags_entry ON entry_tags (entry_id)",
    "CREATE INDEX entry_fields_entry ON entry_fields (entry_id)",
    "CREATE INDEX entry_history_entry ON entry_history (entry_id)",
];

fn corrupt(e: impl std::fmt::Display) -> VaultError {
    VaultError::Corrupt(e.to_string())
}

/// Makes the tables of a new vault database.
pub fn create(db: &dyn SqlEngine) -> Result<(), VaultError> {
    for statement in SCHEMA_V1.iter() {
        db.execute(statement, &[]).map_err(corrupt)?;
    }
    set_meta(db, "schema_version", &SCHEMA_VERSION.to_string())?;
    set_meta(db, "min_reader_schema", "1")?;
    Ok(())
}

/// The value of a `meta` key.
pub fn meta(db: &dyn SqlEngine, key: &str) -> Result<Option<String>, VaultError> {
    let rows = db
        .rows("SELECT value FROM meta WHERE key = ?", &[Cell::from(key)])
        .map_err(corrupt)?;
    Ok(rows.first().and_then(|r| r.first()).map(Cell::text))
}

/// Sets a `meta` key.
pub fn set_meta(db: &dyn SqlEngine, key: &str, value: &str) -> Result<(), VaultError> {
    db.execute("DELETE FROM meta WHERE key = ?", &[Cell::from(key)])
        .map_err(corrupt)?;
    db.execute(
        "INSERT INTO meta (key, value) VALUES (?, ?)",
        &[Cell::from(key), Cell::from(value)],
    )
    .map_err(corrupt)?;
    Ok(())
}

/// The schema version a database says it has. `Corrupt` when it has no `meta` table or no version
/// (it is no vault database); `Unsupported` when a newer build needs it.
pub fn version(db: &dyn SqlEngine) -> Result<u32, VaultError> {
    let found = meta(db, "schema_version")
        .map_err(|_| VaultError::Corrupt("the database is no vault (no meta table)".to_string()))?;
    let Some(text) = found else {
        return Err(VaultError::Corrupt(
            "the database says no schema version".to_string(),
        ));
    };
    let version: u32 = text
        .trim()
        .parse()
        .map_err(|_| VaultError::Corrupt("the schema version is not a number".to_string()))?;
    let min_reader: u32 = meta(db, "min_reader_schema")?
        .and_then(|t| t.trim().parse().ok())
        .unwrap_or(1);
    if min_reader > SCHEMA_VERSION {
        return Err(VaultError::Unsupported(format!(
            "the vault's database has schema version {version}, which needs a newer AzPasswordManager \
             (this one reads up to {SCHEMA_VERSION})"
        )));
    }
    Ok(version)
}

/// Brings a database of schema version `from` to [`SCHEMA_VERSION`], one step per version. Version 1
/// is the first: nothing to do yet. The steps go inside the caller's transaction.
pub fn upgrade(db: &dyn SqlEngine, from: u32) -> Result<(), VaultError> {
    if from == SCHEMA_VERSION {
        return Ok(());
    }
    if from == 0 || from > SCHEMA_VERSION {
        return Err(VaultError::Unsupported(format!(
            "no upgrade from schema version {from}"
        )));
    }
    // A step per version goes here: `match step { 1 => ..., 2 => ... }`; each ends with
    // `set_meta(db, "schema_version", ...)`.
    set_meta(db, "schema_version", &SCHEMA_VERSION.to_string())
}
