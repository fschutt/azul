//! The databases of a workspace: what each is called, where it is, which secret name holds its
//! credential, and which page sites bind to it through the SQL relay. A database provider hosts
//! them and Azlin hosts none, so an entry is a connection: a name, an address, an optional secret
//! name, and site bindings. No password is kept: an address that holds one is refused, and the
//! password belongs in a secret.
//!
//! Every input has a cap (`limits`): the name, the address, the length of the list, the secret
//! name, the alias, and the bindings. What is over a cap is refused with words, and a saved file
//! that holds more is cut on load ([`Workspace::heal_databases`]).

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::{
    admin_model::{Action, Added, Id, Workspace},
    limits::Limits,
    pages::PagesCtx,
    words::{Outcome, Words},
};

/// The longest name of a database, in characters.
pub const DATABASE_NAME_MAX: usize = 40;

/// The longest name of a database secret, in ASCII bytes.
pub const SECRET_NAME_MAX: usize = 64;

/// The longest alias of a site binding, in ASCII bytes.
pub const ALIAS_MAX: usize = 40;

/// The longest host name of a bound site, in ASCII bytes.
pub const SITE_HOST_MAX: usize = 253;

/// The name that the password of a database has on the servers of a site, when nobody typed another one. A site has one database.
pub static PASSWORD_NAME: &str = "DB_PASSWORD";

/// The most site bindings one database may keep.
pub const DATABASE_BINDINGS_MAX: usize = 32;

/// What speaks at the address of a database: read from the scheme of the address.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Engine {
    /// azproxy does not speak it, so none is offered and no address of one is taken.
    Postgres,
    MySql,
    LibSql,
}

impl Engine {
    /// The kinds that a website can use, in the order of the form.
    pub const OFFERED: [Engine; 2] = [Engine::MySql, Engine::LibSql];

    #[must_use]
    pub fn is_offered(self) -> bool {
        Engine::OFFERED.contains(&self)
    }

    /// The port when the address has none.
    #[must_use]
    pub const fn usual_port(self) -> u16 {
        match self {
            Engine::Postgres => 5432,
            Engine::MySql => 3306,
            Engine::LibSql => 443,
        }
    }

    /// The engine a scheme names (`postgres`, `postgresql`, `mysql`, `mariadb`, `libsql`), in any case.
    #[must_use]
    pub fn of_scheme(scheme: &str) -> Option<Engine> {
        match scheme.to_ascii_lowercase().as_str() {
            "postgres" | "postgresql" => Some(Engine::Postgres),
            "mysql" | "mariadb" => Some(Engine::MySql),
            "libsql" => Some(Engine::LibSql),
            _ => None,
        }
    }

    /// Its name as its makers write it: a product name, the same in every language.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Engine::Postgres => "PostgreSQL",
            Engine::MySql => "MySQL / MariaDB",
            Engine::LibSql => "Turso",
        }
    }

    /// Its canonical name for `azproxy relay bind --engine`.
    #[must_use]
    pub const fn cli_name(self) -> &'static str {
        match self {
            Engine::Postgres => "postgres",
            Engine::MySql => "mysql",
            Engine::LibSql => "libsql",
        }
    }
}

/// What a bound site may do against a database through the SQL relay.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DbAccess {
    /// Read-only access (`ro`).
    #[default]
    ReadOnly,
    /// Read-write access (`rw`).
    ReadWrite,
}

impl DbAccess {
    /// Its value for `azproxy relay bind --access`.
    #[must_use]
    pub const fn cli_name(self) -> &'static str {
        match self {
            DbAccess::ReadOnly => "ro",
            DbAccess::ReadWrite => "rw",
        }
    }

    /// Parses `ro` or `rw` (in any case).
    #[must_use]
    pub fn parse_cli(text: &str) -> Option<DbAccess> {
        match text.trim().to_ascii_lowercase().as_str() {
            "ro" => Some(DbAccess::ReadOnly),
            "rw" => Some(DbAccess::ReadWrite),
            _ => None,
        }
    }

    /// The localization key of its label.
    #[must_use]
    pub const fn label_key(self) -> &'static str {
        match self {
            DbAccess::ReadOnly => "azworkspace-databases-access-ro",
            DbAccess::ReadWrite => "azworkspace-databases-access-rw",
        }
    }
}

/// A binding from a page site (e.g. `wp.azlin.io`) to a database alias.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SiteBinding {
    pub host: String,
    pub alias: String,
    pub access: DbAccess,
}

/// One database: a connection to it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Database {
    pub id: Id,
    pub name: String,
    pub engine: Engine,
    /// Where it is: the scheme, the host and what follows. Never a password.
    pub address: String,
    /// Name of the secret that holds the credential. Never the password or token itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret_name: Option<String>,
    /// Page sites bound to this database through the SQL relay.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bindings: Vec<SiteBinding>,
}

impl Database {
    /// The host of its address, with the port when the address has one: what a list shows next to the name.
    #[must_use]
    pub fn host(&self) -> &str {
        host_of(&self.address)
    }
}

/// The saved databases.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Databases {
    pub list: Vec<Database>,
    /// The next number for an id.
    pub counter: u64,
}

impl Databases {
    /// Whether nothing is saved: the file of a workspace that never had a database has no section for them.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.list.is_empty() && self.counter == 0
    }
}

/// The part of an address between `://` and the path: the user (if any) and the host.
fn authority_of(address: &str) -> &str {
    let rest = address.split_once("://").map_or(address, |(_, rest)| rest);
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    &rest[..end]
}

/// The host of an address, with its port.
fn host_of(address: &str) -> &str {
    let authority = authority_of(address);
    authority.rsplit_once('@').map_or(authority, |(_, host)| host)
}

/// Whether the name of a query's entry is one that carries a secret.
fn names_a_secret(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    ["password", "passwd", "token", "secret"].iter().any(|word| key.contains(word))
}

/// Reads a typed address: its engine, and the address as it is kept.
///
/// # Errors
///
/// Nothing was typed (`-address-empty`); it is longer than `max`, holds a space or a letter outside ASCII, has no
/// scheme this file knows or no host (`-address-invalid`); it is one that no website can use (`-no-postgres`); it holds a password or a
/// token (`-address-secret`).
pub fn read_address(text: &str, max: usize) -> Outcome<(Engine, String)> {
    let text = text.trim();
    if text.is_empty() {
        return Err(Words::new("azworkspace-databases-address-empty"));
    }
    let invalid = || Words::new("azworkspace-databases-address-invalid");
    if text.len() > max || !text.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(invalid());
    }
    let (scheme, _) = text.split_once("://").ok_or_else(invalid)?;
    let engine = Engine::of_scheme(scheme).ok_or_else(invalid)?;
    let authority = authority_of(text);
    if host_of(text).is_empty() {
        return Err(invalid());
    }
    let secret = || Words::new("azworkspace-databases-address-secret");
    if authority.rsplit_once('@').is_some_and(|(user, _)| user.contains(':')) {
        return Err(secret());
    }
    let query = text.split_once('?').map_or("", |(_, query)| query);
    if query.split(['&', ';', '#']).any(|entry| names_a_secret(entry.split('=').next().unwrap_or(""))) {
        return Err(secret());
    }
    if !engine.is_offered() {
        return Err(Words::new("azworkspace-databases-no-postgres"));
    }
    // the relay takes no options of a MySQL address: TLS and the rest are its own business (a provider's page adds `?sslaccept=strict`)
    let kept = if engine == Engine::MySql { text.split('?').next().unwrap_or(text) } else { text };
    Ok((engine, kept.to_string()))
}

/// Whether `name` is a safe secret name: 1..=64 ASCII bytes, starting with a letter, digit or `_`,
/// followed by letters, digits, `_`, `-` or `.`. Never starts with `-`, so it cannot look like a flag.
#[must_use]
pub fn valid_secret_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > SECRET_NAME_MAX {
        return false;
    }
    let first = bytes[0];
    if !(first.is_ascii_alphanumeric() || first == b'_') {
        return false;
    }
    bytes[1..].iter().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

/// Reads an optional secret name: trimmed empty becomes `None`.
///
/// # Errors
///
/// The text is not a valid secret name ([`valid_secret_name`], `-secret-name-invalid`).
pub fn read_secret_name(text: &str) -> Outcome<Option<String>> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if !valid_secret_name(trimmed) {
        return Err(Words::new("azworkspace-databases-secret-name-invalid"));
    }
    Ok(Some(trimmed.to_string()))
}

/// Whether `alias` is a safe relay alias: 1..=40 ASCII bytes, starting with a letter, digit or `_`,
/// followed by letters, digits, `_` or `-`. Never starts with `-`.
#[must_use]
pub fn valid_alias(alias: &str) -> bool {
    let bytes = alias.as_bytes();
    if bytes.is_empty() || bytes.len() > ALIAS_MAX {
        return false;
    }
    let first = bytes[0];
    if !(first.is_ascii_alphanumeric() || first == b'_') {
        return false;
    }
    bytes[1..].iter().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

/// Whether `host` is a safe page site host name (e.g. `wp.azlin.io`): ASCII DNS labels separated by
/// dots, 1..=253 bytes, at least one dot, no empty or hyphen-bounded labels.
#[must_use]
pub fn valid_site_host(host: &str) -> bool {
    if host.is_empty() || host.len() > SITE_HOST_MAX || !host.contains('.') {
        return false;
    }
    host.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    })
}

/// Reads a typed name: trimmed, without control characters.
///
/// # Errors
///
/// Nothing is left (`-name-empty`), or it is longer than [`DATABASE_NAME_MAX`] characters (`-name-long`).
fn read_name(text: &str) -> Outcome<String> {
    let kept: String = text.chars().filter(|c| !c.is_control()).collect();
    let name = kept.trim();
    if name.is_empty() {
        return Err(Words::new("azworkspace-databases-name-empty"));
    }
    if name.chars().count() > DATABASE_NAME_MAX {
        return Err(Words::new("azworkspace-databases-name-long").arg("max", DATABASE_NAME_MAX));
    }
    Ok(name.to_string())
}

impl Workspace {
    /// The database with this id.
    #[must_use]
    pub fn database(&self, id: &str) -> Option<&Database> {
        self.databases.list.iter().find(|d| d.id == id)
    }

    /// A name for a database that has none in the list yet: `name`, with a number behind it when another one has it.
    #[must_use]
    pub fn free_database_name(&self, name: &str) -> String {
        let is_free = |name: &str| !self.databases.list.iter().any(|database| database.name.eq_ignore_ascii_case(name));
        let short: String = name.chars().filter(|c| !c.is_control()).take(DATABASE_NAME_MAX - 4).collect();
        let (mut free, mut number) = (short.clone(), 1_usize);
        while !is_free(&free) {
            number += 1;
            free = format!("{short} {number}");
        }
        free
    }

    /// Whether the person who acts may change the databases: who may look after the servers may.
    ///
    /// # Errors
    ///
    /// The actor is no person of the workspace, or may not (`-databases-not-allowed`).
    pub fn may_change_databases(&self, c: &PagesCtx<'_>) -> Outcome<()> {
        let role = self.acting_role(c.actor).ok_or_else(|| Words::new("azworkspace-model-unknown").arg("what", c.actor))?;
        if role.allows(Action::ManageServers) {
            Ok(())
        } else {
            Err(Words::new("azworkspace-databases-not-allowed"))
        }
    }

    /// Adds a database: a name and the address it is at.
    ///
    /// # Errors
    ///
    /// The actor may not; the name or the address is refused ([`read_address`]); a database has the name already
    /// (`-exists`); the list is full (`-limit`).
    pub fn add_database(&mut self, c: &PagesCtx<'_>, name: &str, address: &str) -> Outcome<Added> {
        self.add_database_with_secret(c, name, address, None)
    }

    /// Adds a database with an optional secret name (never the secret value itself).
    ///
    /// # Errors
    ///
    /// The actor may not; the name, address ([`read_address`]) or secret name ([`read_secret_name`]) is
    /// refused; a database has the name already (`-exists`); the list is full (`-limit`).
    pub fn add_database_with_secret(&mut self, c: &PagesCtx<'_>, name: &str, address: &str, secret_name: Option<&str>) -> Outcome<Added> {
        self.may_change_databases(c)?;
        let name = read_name(name)?;
        let (engine, address) = read_address(address, c.limits.database_address_chars)?;
        let secret_name = secret_name.map(read_secret_name).transpose()?.flatten();
        if self.databases.list.iter().any(|d| d.name.eq_ignore_ascii_case(&name)) {
            return Err(Words::new("azworkspace-databases-exists").arg("name", name));
        }
        if self.databases.list.len() >= c.limits.databases {
            return Err(Words::new("azworkspace-databases-limit").arg("max", c.limits.databases));
        }
        let id = format!("db-{}", self.databases.counter);
        self.databases.counter += 1;
        self.databases.list.push(Database { id: id.clone(), name, engine, address, secret_name, bindings: Vec::new() });
        Ok(Added { id, notes: Vec::new() })
    }

    /// Updates the secret name associated with a database (never the secret value).
    ///
    /// # Errors
    ///
    /// The actor may not, no database has `id`, or `secret_name` is invalid.
    pub fn set_database_secret_name(&mut self, c: &PagesCtx<'_>, id: &str, secret_name: Option<&str>) -> Outcome<()> {
        self.may_change_databases(c)?;
        let parsed = secret_name.map(read_secret_name).transpose()?.flatten();
        let db = self.databases.list.iter_mut().find(|d| d.id == id).ok_or_else(|| Words::new("azworkspace-model-unknown").arg("what", id))?;
        db.secret_name = parsed;
        Ok(())
    }

    /// Binds a page site (`host`) to database `id` under `alias` with `access`. A site has one database: what it was bound to before goes, as on its
    /// servers (`azproxy relay bind`).
    ///
    /// # Errors
    ///
    /// The actor may not; `host` or `alias` is invalid; no database has `id`; or the database already has [`DATABASE_BINDINGS_MAX`] bindings (`-bind-limit`).
    pub fn bind_site(&mut self, c: &PagesCtx<'_>, id: &str, host: &str, alias: &str, access: DbAccess) -> Outcome<SiteBinding> {
        self.may_change_databases(c)?;
        let host = host.trim().to_ascii_lowercase();
        if !valid_site_host(&host) {
            return Err(Words::new("azworkspace-databases-bind-host-invalid"));
        }
        let alias = alias.trim();
        if !valid_alias(alias) {
            return Err(Words::new("azworkspace-databases-alias-invalid"));
        }
        if !self.databases.list.iter().any(|d| d.id == id) {
            return Err(Words::new("azworkspace-model-unknown").arg("what", id));
        }
        let is_other = |b: &SiteBinding| !b.host.eq_ignore_ascii_case(&host);
        if self.database(id).is_some_and(|db| db.bindings.iter().filter(|b| is_other(b)).count() >= DATABASE_BINDINGS_MAX) {
            return Err(Words::new("azworkspace-databases-bind-limit").arg("max", DATABASE_BINDINGS_MAX));
        }
        self.databases.list.iter_mut().for_each(|db| db.bindings.retain(is_other));
        let db = self.databases.list.iter_mut().find(|d| d.id == id).ok_or_else(|| Words::new("azworkspace-model-unknown").arg("what", id))?;
        let binding = SiteBinding { host, alias: alias.to_string(), access };
        db.bindings.push(binding.clone());
        Ok(binding)
    }

    /// Removes the `(host, alias)` binding from database `id`.
    ///
    /// # Errors
    ///
    /// The actor may not, no database has `id`, or no binding matches `(host, alias)`.
    pub fn unbind_site(&mut self, c: &PagesCtx<'_>, id: &str, host: &str, alias: &str) -> Outcome<SiteBinding> {
        self.may_change_databases(c)?;
        let db = self.databases.list.iter_mut().find(|d| d.id == id).ok_or_else(|| Words::new("azworkspace-model-unknown").arg("what", id))?;
        let at = db
            .bindings
            .iter()
            .position(|b| b.host.eq_ignore_ascii_case(host.trim()) && b.alias.eq_ignore_ascii_case(alias.trim()))
            .ok_or_else(|| Words::new("azworkspace-model-unknown").arg("what", alias))?;
        Ok(db.bindings.remove(at))
    }

    /// Whether the site at `host` keeps its data in a database outside its servers.
    #[must_use]
    pub fn has_database(&self, host: &str) -> bool {
        self.databases.list.iter().any(|db| db.bindings.iter().any(|binding| binding.host.eq_ignore_ascii_case(host)))
    }

    /// Takes a database out of the list, together with all of its site bindings. Nothing is deleted at its provider.
    ///
    /// # Errors
    ///
    /// The actor may not, or no database has the id.
    pub fn remove_database(&mut self, c: &PagesCtx<'_>, id: &str) -> Outcome<Database> {
        self.may_change_databases(c)?;
        let at = self.databases.list.iter().position(|d| d.id == id).ok_or_else(|| Words::new("azworkspace-model-unknown").arg("what", id))?;
        Ok(self.databases.list.remove(at))
    }

    /// Repairs the databases after a load: a repeat of an id, a name or an address this file would refuse,
    /// invalid secret names, invalid or duplicate site bindings, and what is over the cap. Returns how many
    /// database entries were dropped. Nothing here fails.
    pub fn heal_databases(&mut self, limits: &Limits) -> usize {
        let before = self.databases.list.len();
        let mut ids: Vec<Id> = Vec::new();
        self.databases.list.retain(|d| {
            let sound = !ids.contains(&d.id)
                && read_name(&d.name).is_ok_and(|name| name == d.name)
                && read_address(&d.address, limits.database_address_chars).is_ok_and(|(engine, address)| engine == d.engine && address == d.address);
            if sound {
                ids.push(d.id.clone());
            }
            sound
        });
        self.databases.list.truncate(limits.databases);
        let mut seen_bindings: BTreeSet<(String, String)> = BTreeSet::new();
        for db in &mut self.databases.list {
            if db.secret_name.as_deref().is_some_and(|s| !valid_secret_name(s)) {
                db.secret_name = None;
            }
            db.bindings.retain(|b| {
                let valid = valid_site_host(&b.host) && valid_alias(&b.alias);
                if !valid {
                    return false;
                }
                seen_bindings.insert((b.host.to_ascii_lowercase(), b.alias.to_ascii_lowercase()))
            });
            db.bindings.truncate(DATABASE_BINDINGS_MAX);
        }
        before - self.databases.list.len()
    }
}

#[cfg(test)]
#[path = "databases_test.rs"]
mod databases_test;
