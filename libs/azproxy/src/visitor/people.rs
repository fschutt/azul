//! The mode "the site's own users": the row of a visitor in the user table of the site's database, and the check of the password. The hash
//! is read here, compared here and goes nowhere else: no answer, no log and no token holds it.
//!
//! The statements are built from the names in the access file, which are plain names ([`super::access`]), and the values are bound. An
//! account that is not there costs the statements and the work of one that is: the password is checked against the hash of another row and
//! the result is thrown away, and every wrong answer takes the time of the slowest ([`People::pace`]).

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use azul_crypto::compat_password::{password_hash_kind, password_verify, PasswordHashKind};
use serde_json::{Map, Value};
use zeroize::Zeroizing;

use super::access::UserTable;
use crate::{
    relay::{
        backend::{BackendConfig, BackendKind, BindValue, RelayError, SqlBackend},
        mysql::SessionRules,
        store as relay_store, topology,
    },
    store::Store,
};

/// The seconds a connection pool is kept before the settings of the database are read again.
const POOL_SECONDS: u64 = 60;
/// The connections of a pool: a sign-in is one statement.
const POOL_SIZE: usize = 2;
/// The longest time that a wrong password waits for its answer.
const MOST_PACE: Duration = Duration::from_secs(2);
/// The longest value of a claim, in bytes. A longer one is left out.
pub const MAX_CLAIM_BYTES: usize = 300;

/// Where the connection to the database of the site comes from: the settings and the secret of its relay, or a test.
pub type Connect = Arc<dyn Fn() -> Result<Arc<dyn SqlBackend>, RelayError> + Send + Sync>;

/// The connection of the relay of the site whose folder is `site`: `relay/config.toml` and the secret that it names.
#[must_use]
pub fn of_relay(site: Store) -> Connect {
    // A sign-in reads one row and writes nothing.
    Arc::new(move || Ok(crate::relay::build_pool_with(&database_of(&site)?, POOL_SIZE, SessionRules { read_only: true, visitors: false, row_limit: 2 })? as Arc<dyn SqlBackend>))
}

/// The server that knows the passwords: the one of the site, or with several of them the one that its app writes to. A replica may be
/// behind, and a password that was changed because somebody else knew it would still be good there.
fn database_of(site: &Store) -> Result<BackendConfig, RelayError> {
    let (relay, secrets, host) = (site.relay_dir(), site.proxy_root().join("secrets"), site.site_name().unwrap_or_default());
    if !relay.join("config.toml").exists() {
        return Err(RelayError::BadConfig("the site has no database: bind one first (azproxy relay bind)".to_string()));
    }
    let config = relay_store::load_config(&relay).map_err(|why| RelayError::BadConfig(format!("the settings of the database cannot be read: {why}")))?;
    match topology::app_database(&relay, &secrets, &host, Duration::from_secs(config.backend_timeout_s.clamp(1, 120)))? {
        Some(address) => Ok(address),
        None => relay_store::backend_of(&config, &secrets, &host).map_err(RelayError::BadConfig),
    }
}

/// The row of a person.
#[derive(Clone)]
pub struct Row {
    pub id: BindValue,
    pub hash: Zeroizing<String>,
    pub email: Option<String>,
    pub claims: Map<String, Value>,
}

/// The user table of a site.
pub struct People {
    table: UserTable,
    connect: Connect,
    pool: Mutex<Option<(u64, Arc<dyn SqlBackend>)>>,
    /// A hash of the table, for the work of an account that is not there.
    sample: Mutex<Option<Zeroizing<String>>>,
    /// The longest time of the last wrong answers ([`People::pace`]).
    longest: Mutex<Duration>,
}

impl std::fmt::Debug for People {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "People({})", self.table.table)
    }
}

/// The text of an id.
#[must_use]
pub fn id_text(id: &BindValue) -> Option<String> {
    match id {
        BindValue::Int(number) => Some(number.to_string()),
        BindValue::Text(text) if !text.is_empty() && text.len() <= MAX_CLAIM_BYTES => Some(text.clone()),
        BindValue::Blob(bytes) if !bytes.is_empty() && bytes.len() <= MAX_CLAIM_BYTES => String::from_utf8(bytes.clone()).ok(),
        _ => None,
    }
}

/// The value of a claim: a number or a text. `None` for NULL and for one that is too long.
fn claim_of(value: &BindValue) -> Option<Value> {
    match value {
        BindValue::Int(number) => Some(Value::from(*number)),
        BindValue::Float(number) => Some(Value::from(number.to_string())),
        other => id_text(other).map(Value::from),
    }
}

/// How a row is looked up.
#[derive(Clone, Copy)]
enum By<'a> {
    Column(&'a str),
    Any,
}

impl People {
    #[must_use]
    pub fn new(table: UserTable, connect: Connect) -> People {
        People { table, connect, pool: Mutex::new(None), sample: Mutex::new(None), longest: Mutex::default() }
    }

    fn backend(&self, now: u64) -> Result<Arc<dyn SqlBackend>, RelayError> {
        let mut pool = self.pool.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, backend)) = pool.as_ref().filter(|(made, _)| now < made.saturating_add(POOL_SECONDS)) {
            return Ok(Arc::clone(backend));
        }
        let backend = (self.connect)()?;
        *pool = Some((now, Arc::clone(&backend)));
        Ok(backend)
    }

    fn statement(&self, kind: BackendKind, by: By<'_>) -> String {
        let quote = if kind == BackendKind::MySql { '`' } else { '"' };
        let name = |name: &str| format!("{quote}{name}{quote}");
        let table = &self.table;
        let mut columns = vec![name(&table.id), name(&table.hash)];
        if let Some(email) = &table.email_link {
            columns.push(name(email));
        }
        columns.extend(table.claims.values().map(|column| name(column)));
        let wanted = match by {
            By::Column(column) => format!(" WHERE {} = ? LIMIT 2", name(column)),
            By::Any => " LIMIT 1".to_string(),
        };
        format!("SELECT {} FROM {}{wanted}", columns.join(", "), name(&table.table))
    }

    fn row(&self, by: By<'_>, value: Option<BindValue>, now: u64) -> Result<Option<Row>, RelayError> {
        let backend = self.backend(now)?;
        let args: Vec<BindValue> = value.into_iter().collect();
        let found = backend.execute(&self.statement(backend.kind(), by), &args, 2);
        if found.is_err() {
            // The next try reads the settings of the database again.
            *self.pool.lock().unwrap_or_else(PoisonError::into_inner) = None;
        }
        let mut rows = found?.rows;
        // Two rows for one login are two people: neither is signed in.
        if rows.len() != 1 {
            return Ok(None);
        }
        let row = rows.remove(0);
        let mut cells = row.iter();
        let (Some(id), Some(hash)) = (cells.next(), cells.next()) else { return Ok(None) };
        let Some(hash) = id_text(hash).or_else(|| match hash {
            BindValue::Text(text) if text.len() <= 512 => Some(text.clone()),
            _ => None,
        }) else {
            return Ok(None);
        };
        let email = if self.table.email_link.is_some() { cells.next().and_then(id_text) } else { None };
        let claims: BTreeMap<&String, &BindValue> = self.table.claims.keys().zip(cells).collect();
        let claims = claims.into_iter().filter_map(|(name, value)| claim_of(value).map(|value| (name.clone(), value))).collect();
        if id_text(id).is_none() {
            return Ok(None);
        }
        Ok(Some(Row { id: id.clone(), hash: Zeroizing::new(hash), email, claims }))
    }

    /// The row of what a visitor typed: the one of the login column, else the one of the second column. Both are asked for every time, so
    /// the number of statements does not say which names there are.
    ///
    /// # Errors
    ///
    /// The failure of the database.
    pub fn find(&self, login: &str, now: u64) -> Result<Option<Row>, RelayError> {
        let value = || Some(BindValue::Text(login.to_string()));
        let first = self.row(By::Column(&self.table.login), value(), now)?;
        let second = match &self.table.login2 {
            Some(column) => self.row(By::Column(column), value(), now)?,
            None => None,
        };
        Ok(first.or(second))
    }

    /// The row with this id, for a session that goes on.
    ///
    /// # Errors
    ///
    /// The failure of the database.
    pub fn by_id(&self, id: &BindValue, now: u64) -> Result<Option<Row>, RelayError> {
        self.row(By::Column(&self.table.id), Some(id.clone()), now)
    }

    /// The row with this mail address, when the table has a column for it.
    ///
    /// # Errors
    ///
    /// The failure of the database.
    pub fn by_email(&self, email: &str, now: u64) -> Result<Option<Row>, RelayError> {
        match &self.table.email_link {
            Some(column) => self.row(By::Column(column), Some(BindValue::Text(email.to_string())), now),
            None => Ok(None),
        }
    }

    /// Whether the table and its columns are there.
    ///
    /// # Errors
    ///
    /// What the database said, or that the first row holds a hash of a kind that the settings do not name.
    pub fn probe(&self, now: u64) -> Result<(), String> {
        match self.row(By::Any, None, now).map_err(|error| error.to_string())? {
            Some(row) if !self.allowed(&row.hash) => Err(format!("the column {} holds hashes of another kind", self.table.hash)),
            _ => Ok(()),
        }
    }

    fn allowed(&self, hash: &str) -> bool {
        let word = match password_hash_kind(hash) {
            Some(PasswordHashKind::Bcrypt) => "bcrypt",
            Some(PasswordHashKind::Argon2) => "argon2id",
            Some(PasswordHashKind::Phpass) => "phpass",
            None => return false,
        };
        self.table.kinds.iter().any(|kind| kind == word)
    }

    /// Whether `password` is the one of `row`. Without a row, or with one whose hash is not one of the kinds, the answer is no, and the
    /// password is checked against the hash of another row all the same.
    ///
    /// # Errors
    ///
    /// The failure of the database.
    pub fn matches(&self, row: Option<&Row>, password: &str, now: u64) -> Result<bool, RelayError> {
        if let Some(row) = row.filter(|row| self.allowed(&row.hash)) {
            *self.sample.lock().unwrap_or_else(PoisonError::into_inner) = Some(row.hash.clone());
            return Ok(password_verify(&row.hash, password.as_bytes()).unwrap_or(false));
        }
        let held = self.sample.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let sample = match held {
            Some(hash) => Some(hash),
            None => self.row(By::Any, None, now)?.filter(|row| self.allowed(&row.hash)).map(|row| row.hash),
        };
        if let Some(hash) = sample {
            let _ = password_verify(&hash, password.as_bytes());
            *self.sample.lock().unwrap_or_else(PoisonError::into_inner) = Some(hash);
        }
        Ok(false)
    }

    /// How long a wrong answer that took `took` waits still, so that it takes as long as the longest of the last ones: a table with fast and
    /// slow hashes would else say which accounts have which. The longest is forgotten slowly, and nobody waits more than [`MOST_PACE`].
    pub fn pace(&self, took: Duration) -> Duration {
        let mut longest = self.longest.lock().unwrap_or_else(PoisonError::into_inner);
        *longest = took.max(*longest - *longest / 64).min(MOST_PACE);
        longest.saturating_sub(took)
    }
}

#[cfg(test)]
#[path = "people_test.rs"]
mod tests;
