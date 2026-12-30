//! The databases that got an address of their own, beside the one of a [`Client`].
//!
//! Example: `rel` moved to a database of its own. azctl still has one client, and "which images are active" goes to the new address,
//! while "which servers are there" goes to the one of `ctl`. Whoever writes a statement does not have to know that anything moved.
//!
//! One statement, and one transaction, is one database's: what would need two is refused before anything is sent.
//!
//! [`Client`]: crate::hrana::Client

use std::collections::BTreeMap;

use crate::authority::{home_of, table, Home};
use crate::hrana::{normalize_url, tables_of, HranaError};
use crate::q::Db;
use crate::secret::Secret;

/// Where a database lies that has moved.
pub struct Place {
    /// As the operator wrote it.
    url: String,
    base: String,
    token: Secret<String>,
}

impl Place {
    #[must_use]
    pub fn new(url: &str, token: Secret<String>) -> Place {
        Place {
            url: url.to_string(),
            base: normalize_url(url),
            token,
        }
    }

    #[must_use]
    pub fn url(&self) -> &str {
        &self.url
    }

    pub(crate) fn base(&self) -> &str {
        &self.base
    }

    pub(crate) fn token(&self) -> &str {
        self.token.expose()
    }
}

/// The databases with an address of their own. Every other table is at the address of the client.
#[derive(Default)]
pub struct Moved(BTreeMap<Db, Place>);

impl Moved {
    #[must_use]
    pub fn new(places: BTreeMap<Db, Place>) -> Moved {
        Moved(places)
    }

    #[must_use]
    pub fn get(&self, db: Db) -> Option<&Place> {
        self.0.get(&db)
    }

    pub fn iter(&self) -> impl Iterator<Item = (Db, &Place)> {
        self.0.iter().map(|(db, place)| (*db, place))
    }

    /// The database at whose address the table `name` is read and written; none: the address of the client. A table that every database
    /// has (`schema_meta`, `leases`) is the one at the address of the client.
    #[must_use]
    pub fn of_table(&self, name: &str) -> Option<Db> {
        let home = home(name);
        self.0.contains_key(&home).then_some(home)
    }

    /// The database whose address all of `sqls` go to; none: the address of the client. A statement without a table goes with the others.
    /// A table that every database has (`schema_meta`, `leases`) is the one at the address of the client.
    ///
    /// # Errors
    /// They would need two databases.
    pub fn one_place<'a>(
        &self,
        sqls: impl IntoIterator<Item = &'a str>,
    ) -> Result<Option<Db>, HranaError> {
        let mut found: Option<Option<Db>> = None;
        for sql in sqls {
            for name in tables_of(sql) {
                if table(&name).is_none() {
                    continue;
                }
                let here = self.of_table(&name);
                match found {
                    None => found = Some(here),
                    Some(before) if before == here => {}
                    Some(before) => {
                        return Err(HranaError::WrongDatabase {
                            home: home(&name).name(),
                            table: name,
                            handle: before.unwrap_or(Db::Ctl).name(),
                        })
                    }
                }
            }
        }
        Ok(found.flatten())
    }

    /// `sqls` cut into runs that go to one address each: how many statements each run has.
    ///
    /// # Errors
    /// One of them would need two databases by itself.
    pub fn runs(&self, sqls: &[&str]) -> Result<Vec<usize>, HranaError> {
        let mut runs: Vec<(Option<Db>, usize)> = Vec::new();
        for sql in sqls {
            let here = self.one_place([*sql])?;
            match runs.last_mut() {
                Some((before, count)) if *before == here => *count += 1,
                Some(_) | None => runs.push((here, 1)),
            }
        }
        Ok(runs.into_iter().map(|(_, count)| count).collect())
    }
}

/// The database of the table `name`. One that every database has is read at `ctl`.
fn home(name: &str) -> Db {
    match home_of(name) {
        Home::One(home) => home,
        Home::Every => Db::Ctl,
    }
}

/// The names and addresses, and no token.
impl std::fmt::Debug for Moved {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let places = self.0.iter().map(|(db, place)| (db.name(), &place.url));
        f.debug_map().entries(places).finish()
    }
}

#[cfg(test)]
#[path = "moved_test.rs"]
mod tests;
