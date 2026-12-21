//! The databases of a workspace: what each is called, where it is, and which websites use it through the SQL relay of their
//! servers. A database provider hosts them and Azlin hosts none, so an entry is a connection: a name, an address, how its
//! certificate is checked, and the websites. No password is kept: it goes from the form to the servers of the website and nowhere
//! else ([`read_form`] takes it out of an address that holds one).
//!
//! A website has one database, under the name [`MAIN`].
//!
//! Every input has a cap (`limits`): the name, the address, the length of the list, the names, the certificate, and the websites.
//! What is over a cap is refused with words, and a saved file that holds more is cut on load ([`Workspace::heal_databases`]).

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::{
    admin_model::{Action, Id, Workspace},
    connect::Serve,
    installs::Program,
    limits::Limits,
    pages::{PageMode, PagesCtx},
    secret_stores::Zeroizing,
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

/// The most site bindings one database may keep.
pub const DATABASE_BINDINGS_MAX: usize = 32;

/// The name a website knows its database by. A site has one database.
pub const MAIN: &str = "main";

/// The name of the secret that holds the password on the servers: the one that `relay unbind` takes away also when the settings of
/// the website never arrived.
pub const PASSWORD_SECRET: &str = "DB_URL";

/// The longest certificate of an authority, in bytes of PEM text.
pub const CA_MAX: usize = 64 * 1024;

/// The longest name of a user or of a database at the provider, in characters.
const PART_MAX: usize = 64;

/// What speaks at the address of a database: read from the scheme of the address.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Engine {
    Postgres,
    MySql,
    LibSql,
}

impl Engine {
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
            Engine::MySql => "MySQL",
            Engine::LibSql => "libSQL",
        }
    }

    /// Whether the relay of the servers speaks with it. A saved entry of another engine is kept and shown.
    #[must_use]
    pub const fn served(self) -> bool {
        matches!(self, Engine::MySql | Engine::LibSql)
    }
}

/// How a server of a website checks that it speaks with the right database server.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DbTls {
    /// By the authorities that the server trusts.
    #[default]
    System,
    /// By this authority of the provider (PEM; a certificate is no secret).
    Ca(String),
    /// Not at all: the password and every row cross the network unprotected.
    Plain,
}

impl DbTls {
    #[must_use]
    pub const fn is_system(&self) -> bool {
        matches!(self, DbTls::System)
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
    /// The localization key of its label.
    #[must_use]
    pub const fn label_key(self) -> &'static str {
        match self {
            DbAccess::ReadOnly => "azworkspace-databases-access-ro",
            DbAccess::ReadWrite => "azworkspace-databases-access-rw",
        }
    }
}

/// A website (e.g. `wp.azlin.io`) that uses a database.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SiteBinding {
    pub host: String,
    pub alias: String,
    pub access: DbAccess,
    /// The servers that got it: they are asked to forget it, also when the page is served elsewhere by then.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub on: Vec<Serve>,
    /// The servers that did not take the last change, by name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missed: Vec<String>,
}

/// A website and the servers that serve it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SiteOn {
    pub host: String,
    pub to: Vec<Serve>,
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
    #[serde(default, skip_serializing_if = "DbTls::is_system")]
    pub tls: DbTls,
    /// The websites that use it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bindings: Vec<SiteBinding>,
}

impl Database {
    /// The host of its address, with the port when the address has one: what a list shows next to the name.
    #[must_use]
    pub fn host(&self) -> &str {
        host_of(&self.address)
    }

    /// The name of the secret that holds its password on the servers.
    #[must_use]
    pub fn secret(&self) -> &str {
        self.secret_name.as_deref().unwrap_or(PASSWORD_SECRET)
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
/// scheme this file knows or no host (`-address-invalid`); it holds a password or a token (`-address-secret`).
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
    Ok((engine, text.to_string()))
}

fn percent_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// The text behind the `%XX` of a part of an address; `None` for a wrong one.
fn percent_decode(text: &str) -> Option<Zeroizing<String>> {
    let mut out: Zeroizing<Vec<u8>> = Zeroizing::new(Vec::with_capacity(text.len()));
    let mut bytes = text.bytes();
    while let Some(byte) = bytes.next() {
        if byte == b'%' {
            let digit = |byte: Option<u8>| byte.and_then(|byte| char::from(byte).to_digit(16));
            let (high, low) = (digit(bytes.next())?, digit(bytes.next())?);
            out.push(u8::try_from(high * 16 + low).ok()?);
        } else {
            out.push(byte);
        }
    }
    std::str::from_utf8(&out).ok().map(|text| Zeroizing::new(text.to_string()))
}

/// What a person typed into the form of a database.
#[derive(Clone, Copy, Debug)]
pub struct DbTyped<'a> {
    /// The kind that is picked; a scheme in the address wins.
    pub engine: Engine,
    /// `db.example.com`, `db.example.com:3306`, or the whole URL that the provider shows.
    pub address: &'a str,
    pub database: &'a str,
    pub user: &'a str,
}

/// The form of a database, read.
pub struct DbRead {
    pub engine: Engine,
    /// `mysql://USER@HOST[:PORT]/DATABASE` or `libsql://HOST[:PORT]`: never a password.
    pub address: String,
    /// The password or the token that was in the typed URL.
    pub password: Option<Zeroizing<String>>,
}

/// Reads the form: the host alone, or a URL as providers show it (with the user, the password and the database in it). What the URL
/// says wins over the other fields, and its password is given back apart from the address.
///
/// # Errors
///
/// Nothing was typed (`-address-empty`); no address of an engine that the relay speaks (`-address-invalid`); the user (`-user-empty`)
/// or the database (`-database-empty`) of a MySQL address is missing.
pub fn read_form(typed: &DbTyped<'_>, max: usize) -> Outcome<DbRead> {
    let invalid = || Words::new("azworkspace-databases-address-invalid");
    let text = typed.address.trim();
    if text.is_empty() {
        return Err(Words::new("azworkspace-databases-address-empty"));
    }
    if text.len() > max || !text.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(invalid());
    }
    let (engine, rest) = match text.split_once("://") {
        // Turso shows both forms
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("https") && typed.engine == Engine::LibSql => (Engine::LibSql, rest),
        Some((scheme, rest)) => (Engine::of_scheme(scheme).filter(|engine| engine.served()).ok_or_else(invalid)?, rest),
        None => (typed.engine, text),
    };
    let (rest, query) = rest.split_once(['?', '#']).unwrap_or((rest, ""));
    let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
    let (login, place) = authority.rsplit_once('@').map_or((None, authority), |(login, place)| (Some(login), place));
    let (user, password) = login.map_or((None, None), |login| login.split_once(':').map_or((Some(login), None), |(user, password)| (Some(user), Some(password))));
    let token = query.split('&').find_map(|entry| entry.split_once('=').filter(|(name, _)| names_a_secret(name)).map(|(_, value)| value));
    let password = password.or(token).filter(|text| !text.is_empty()).map(|text| percent_decode(text).ok_or_else(invalid)).transpose()?;
    if place.is_empty() {
        return Err(invalid());
    }
    let address = if engine == Engine::LibSql {
        format!("libsql://{place}")
    } else {
        let part = |of_url: Option<&str>, typed: &str, missing: &str| -> Outcome<String> {
            let text = match of_url.filter(|text| !text.is_empty()) {
                Some(text) => percent_decode(text).ok_or_else(invalid)?,
                None => Zeroizing::new(typed.trim().to_string()),
            };
            if text.is_empty() {
                return Err(Words::new(missing));
            }
            if text.chars().count() > PART_MAX || text.chars().any(char::is_control) {
                return Err(invalid());
            }
            Ok(percent_encode(&text))
        };
        let database = part(Some(path), typed.database, "azworkspace-databases-database-empty")?;
        let user = part(user, typed.user, "azworkspace-databases-user-empty")?;
        format!("mysql://{user}@{place}/{database}")
    };
    let (engine, address) = read_address(&address, max)?;
    Ok(DbRead { engine, address, password })
}

/// The fields of the form for a saved address: the host with its port, the database, the user.
#[must_use]
pub fn form_of(address: &str) -> (String, String, String) {
    let decoded = |text: &str| percent_decode(text).map(|text| text.to_string()).unwrap_or_default();
    let authority = authority_of(address);
    let rest = address.split_once("://").map_or(address, |(_, rest)| rest);
    let path = rest.get(authority.len()..).unwrap_or("").trim_start_matches('/').split(['?', '#']).next().unwrap_or("");
    let user = authority.rsplit_once('@').map_or("", |(user, _)| user);
    (host_of(address).to_string(), decoded(path), decoded(user))
}

/// Reads the certificate of an authority from the bytes of a file.
///
/// # Errors
///
/// It is over [`CA_MAX`], no text, or holds no certificate (`-ca-invalid`).
pub fn read_ca(bytes: &[u8]) -> Outcome<String> {
    let invalid = || Words::new("azworkspace-databases-ca-invalid");
    let text = std::str::from_utf8(bytes).map_err(|_| invalid())?;
    if text.len() > CA_MAX || !text.contains("-----BEGIN CERTIFICATE-----") || !text.contains("-----END CERTIFICATE-----") || text.contains("PRIVATE KEY") {
        return Err(invalid());
    }
    Ok(text.trim().to_string())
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

    /// Whether `name` and `address` may be saved, as a new database or as the one with `id`: the name as it is kept, and the engine.
    ///
    /// # Errors
    ///
    /// The actor may not; the name or the address is refused ([`read_address`]), or its engine is none the relay speaks; another
    /// database has the name (`-exists`); the list is full (`-limit`).
    pub fn check_database(&self, c: &PagesCtx<'_>, id: Option<&str>, name: &str, address: &str) -> Outcome<(String, Engine)> {
        self.may_change_databases(c)?;
        let name = read_name(name)?;
        let (engine, _) = read_address(address, c.limits.database_address_chars)?;
        if !engine.served() {
            return Err(Words::new("azworkspace-databases-address-invalid"));
        }
        if self.databases.list.iter().any(|d| Some(d.id.as_str()) != id && d.name.eq_ignore_ascii_case(&name)) {
            return Err(Words::new("azworkspace-databases-exists").arg("name", name));
        }
        if id.is_none() && self.databases.list.len() >= c.limits.databases {
            return Err(Words::new("azworkspace-databases-limit").arg("max", c.limits.databases));
        }
        Ok((name, engine))
    }

    /// Saves a database: a new one, or the one with `id`. Answers its id.
    ///
    /// # Errors
    ///
    /// The ones of [`Workspace::check_database`], or no database has `id`.
    pub fn put_database(&mut self, c: &PagesCtx<'_>, id: Option<&str>, name: &str, address: &str, tls: DbTls) -> Outcome<Id> {
        let (name, engine) = self.check_database(c, id, name, address)?;
        let address = address.trim().to_string();
        if let Some(id) = id {
            let found = self.databases.list.iter_mut().find(|d| d.id == id).ok_or_else(|| Words::new("azworkspace-model-unknown").arg("what", id))?;
            (found.name, found.engine, found.address, found.tls) = (name, engine, address, tls);
            return Ok(id.to_string());
        }
        let id = format!("db-{}", self.databases.counter);
        self.databases.counter += 1;
        self.databases.list.push(Database { id: id.clone(), name, engine, address, secret_name: Some(PASSWORD_SECRET.to_string()), tls, bindings: Vec::new() });
        Ok(id)
    }

    /// The servers of the website at `host`: the networks of its page, else its own servers. `None` when no page is served there.
    #[must_use]
    pub fn site_on(&self, host: &str) -> Option<SiteOn> {
        let page = self.pages.list.iter().find(|page| page.mode == PageMode::Proxy && page.address.eq_ignore_ascii_case(host))?;
        let mut to: Vec<Serve> = page.networks.iter().filter_map(|id| self.network(id)).map(|network| Serve::Network(network.name.clone())).collect();
        if to.is_empty() {
            to = page.vms.iter().map(|id| Serve::Proxy(self.program_name(id, Program::Azproxy))).collect();
        }
        (!to.is_empty()).then(|| SiteOn { host: page.address.to_ascii_lowercase(), to })
    }

    /// The websites that can use a database: the pages that servers serve at an address.
    #[must_use]
    pub fn sites_for_databases(&self) -> Vec<String> {
        self.pages.list.iter().filter(|page| valid_site_host(&page.address)).filter_map(|page| self.site_on(&page.address)).map(|site| site.host).collect()
    }

    /// Whether the website at `host` may use the database `id` (`None`: one that is not saved yet).
    ///
    /// # Errors
    ///
    /// The actor may not; `host` is no host name; the website uses another database (`-bind-exists`); the database has
    /// [`DATABASE_BINDINGS_MAX`] websites (`-bind-limit`).
    pub fn check_binding(&self, c: &PagesCtx<'_>, id: Option<&str>, host: &str) -> Outcome<()> {
        self.may_change_databases(c)?;
        if !valid_site_host(host) {
            return Err(Words::new("azworkspace-databases-bind-host-invalid"));
        }
        let other = self.databases.list.iter().find(|d| Some(d.id.as_str()) != id && d.bindings.iter().any(|b| b.host.eq_ignore_ascii_case(host)));
        if let Some(other) = other {
            return Err(Words::new("azworkspace-databases-bind-exists").arg("host", host).arg("name", &other.name));
        }
        let own = id.and_then(|id| self.database(id));
        if own.is_some_and(|d| d.bindings.len() >= DATABASE_BINDINGS_MAX && !d.bindings.iter().any(|b| b.host.eq_ignore_ascii_case(host))) {
            return Err(Words::new("azworkspace-databases-bind-limit").arg("max", DATABASE_BINDINGS_MAX));
        }
        Ok(())
    }

    /// Notes that the servers of `site` have the database `id`, all but `missed`. A website that is there already is changed.
    ///
    /// # Errors
    ///
    /// The ones of [`Workspace::check_binding`], or no database has `id`.
    pub fn bind_site(&mut self, c: &PagesCtx<'_>, id: &str, site: &SiteOn, access: DbAccess, missed: Vec<String>) -> Outcome<()> {
        let host = site.host.trim().to_ascii_lowercase();
        self.check_binding(c, Some(id), &host)?;
        let db = self.databases.list.iter_mut().find(|d| d.id == id).ok_or_else(|| Words::new("azworkspace-model-unknown").arg("what", id))?;
        let binding = SiteBinding { host, alias: MAIN.to_string(), access, on: site.to.clone(), missed };
        match db.bindings.iter_mut().find(|b| b.host == binding.host) {
            Some(there) => *there = binding,
            None => db.bindings.push(binding),
        }
        Ok(())
    }

    /// The servers did (or did not) forget the database of the website at `host`: it leaves the list when `missed` is empty, else it
    /// stays with the names of the servers that still have it.
    ///
    /// # Errors
    ///
    /// The actor may not, no database has `id`, or the website does not use it.
    pub fn unbind_site(&mut self, c: &PagesCtx<'_>, id: &str, host: &str, missed: Vec<String>) -> Outcome<()> {
        self.may_change_databases(c)?;
        let db = self.databases.list.iter_mut().find(|d| d.id == id).ok_or_else(|| Words::new("azworkspace-model-unknown").arg("what", id))?;
        let at = db.bindings.iter().position(|b| b.host.eq_ignore_ascii_case(host.trim())).ok_or_else(|| Words::new("azworkspace-model-unknown").arg("what", host))?;
        if missed.is_empty() {
            db.bindings.remove(at);
        } else {
            db.bindings[at].missed = missed;
        }
        Ok(())
    }

    /// Takes a database out of the list. Nothing is deleted at its provider; the servers of its websites are asked before this.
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
            if matches!(&db.tls, DbTls::Ca(pem) if read_ca(pem.as_bytes()).is_err()) {
                db.tls = DbTls::System;
            }
            db.bindings.retain(|b| {
                let valid = valid_site_host(&b.host) && valid_alias(&b.alias);
                if !valid {
                    return false;
                }
                seen_bindings.insert((b.host.to_ascii_lowercase(), b.alias.to_ascii_lowercase()))
            });
            for binding in &mut db.bindings {
                binding.on.truncate(DATABASE_BINDINGS_MAX);
                binding.missed.truncate(DATABASE_BINDINGS_MAX);
            }
            db.bindings.truncate(DATABASE_BINDINGS_MAX);
        }
        before - self.databases.list.len()
    }
}

#[cfg(test)]
#[path = "databases_test.rs"]
mod databases_test;
