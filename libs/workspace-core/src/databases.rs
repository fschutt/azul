//! The databases of a workspace: what each is called and where it is. A database provider hosts them and Azlin hosts
//! none, so an entry is a connection: a name and an address. No password is kept: an address that holds one is
//! refused, and the password belongs in a secret.
//!
//! Every input has a cap (`limits`): the name, the address, the length of the list. What is over a cap is refused
//! with words, and a saved file that holds more is cut on load ([`Workspace::heal_databases`]).

use serde::{Deserialize, Serialize};

use crate::{
    admin_model::{Action, Added, Id, Workspace},
    limits::Limits,
    pages::PagesCtx,
    words::{Outcome, Words},
};

/// The longest name of a database, in characters.
pub const DATABASE_NAME_MAX: usize = 40;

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
}

/// One database: a connection to it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Database {
    pub id: Id,
    pub name: String,
    pub engine: Engine,
    /// Where it is: the scheme, the host and what follows. Never a password.
    pub address: String,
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
        let person = self.person(c.actor).ok_or_else(|| Words::new("azworkspace-model-unknown").arg("what", c.actor))?;
        if person.role.allows(Action::ManageServers) {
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
        self.may_change_databases(c)?;
        let name = read_name(name)?;
        let (engine, address) = read_address(address, c.limits.database_address_chars)?;
        if self.databases.list.iter().any(|d| d.name.eq_ignore_ascii_case(&name)) {
            return Err(Words::new("azworkspace-databases-exists").arg("name", name));
        }
        if self.databases.list.len() >= c.limits.databases {
            return Err(Words::new("azworkspace-databases-limit").arg("max", c.limits.databases));
        }
        let id = format!("db-{}", self.databases.counter);
        self.databases.counter += 1;
        self.databases.list.push(Database { id: id.clone(), name, engine, address });
        Ok(Added { id, notes: Vec::new() })
    }

    /// Takes a database out of the list. Nothing is deleted at its provider.
    ///
    /// # Errors
    ///
    /// The actor may not, or no database has the id.
    pub fn remove_database(&mut self, c: &PagesCtx<'_>, id: &str) -> Outcome<Database> {
        self.may_change_databases(c)?;
        let at = self.databases.list.iter().position(|d| d.id == id).ok_or_else(|| Words::new("azworkspace-model-unknown").arg("what", id))?;
        Ok(self.databases.list.remove(at))
    }

    /// Repairs the databases after a load: a repeat of an id, a name or an address this file would refuse, what is
    /// over the cap. Returns how many were dropped. Nothing here fails.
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
        before - self.databases.list.len()
    }
}

#[cfg(test)]
#[path = "databases_test.rs"]
mod databases_test;
