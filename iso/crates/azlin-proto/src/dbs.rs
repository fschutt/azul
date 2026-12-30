//! One database, one handle (ARCH29 9.12.3, lane ARCH31-4P; planning/architecture.md 4.1 one writer each, D37).
//!
//! The control database was one place and `hrana::Client` its one door. Now its tables live in eight databases ([`crate::authority::HOMES`]) and a
//! process holds one door for each it may open. A [`Handle`] is a [`Client`] tagged with its [`Db`] and a GUARD: every statement that goes through it is read with [`crate::hrana::tables_of`], the one reading of a statement's tables, and a
//! table that lives in another database is a statement for another handle (`Home::Every` tables, `schema_meta` and `leases`, are any handle's; a name
//! the matrix does not list is neutral). [`Dbs`] holds the handles a process has: the token server's are `ctl`, `accounts` and `biz`; AzCtl's are all four
//! (`ops`, `accounts` and `biz` on first use, so a command that needs only `ctl` needs no other token). The guard sits in the [`Client`] itself
//! ([`Client::guarded`]), so a handle goes wherever a `&Client` is asked for (the helpers of `rowsig`, the modules of the token server) and stays guarded.
//!
//! The guard has two modes ([`Mode`]). `Count` lets the statement through and counts it (and keeps the first few, to say which): the mode of the
//! logical split, while a statement that joins two databases is still being replaced (`private_gates_tests::CROSS_ALLOWED`, 9.12.2 A1..A11). `Refuse`
//! answers [`HranaError::WrongDatabase`] BEFORE anything is sent, in production too (13): it is what unit U5 turns on, when the allowlist is empty.
//!
//! The probe at the end is the one question every check of a token asks (`azctl db check-scope`, the Worker's start): one harmless `select 1`, and the
//! answer sorted into opens, refused and unreachable.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crate::authority::{home_of, table, Home};
use crate::hrana::{tables_of, Client, HranaError, HttpPost};
use crate::outcome::{Classified, Failure};
use crate::q::Db;
use crate::secret::Secret;

mod moved;

pub use moved::{Moved, Place};

/// What the guard does with a statement that names a table of another database.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Count it and send it (the logical split: all four handles may be one physical database).
    Count,
    /// Answer [`HranaError::WrongDatabase`] and send nothing.
    Refuse,
}

/// Which tables the handle of a database takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    /// Every table at the address of the database: for `ctl`, `rel`, `fleet`, `tele` and `bulk` these are the tables of all five ([`physical`]).
    Address,
    /// The tables of the database alone, because `azctl db move` gave it an address of its own.
    Own,
}

/// The first table of `sql` that does not lie at the address of `db`, with the database it lives in. A table of every database, and a name no schema file
/// has (a node's own SQLite tables), is none.
#[must_use]
pub fn foreign_table(db: Db, sql: &str) -> Option<(String, Db)> {
    foreign_to(db, Reach::Address, sql)
}

/// The first table of `sql` that a handle of `db` with this `reach` does not take, with the database it lives in.
#[must_use]
pub fn foreign_to(db: Db, reach: Reach, sql: &str) -> Option<(String, Db)> {
    let place = |one: Db| match reach {
        Reach::Address => physical(one),
        Reach::Own => one,
    };
    tables_of(sql).into_iter().find_map(|t| {
        table(&t)?;
        match home_of(&t) {
            Home::One(home) if place(home) != place(db) => Some((t, home)),
            Home::One(_) | Home::Every => None,
        }
    })
}

/// The databases whose tables stand in `sql`. A statement without a table (`select unixepoch()`), and one about a table that every
/// database has, names none.
#[must_use]
pub fn databases_of(sql: &str) -> BTreeSet<Db> {
    let homes = tables_of(sql).into_iter().filter(|t| table(t).is_some());
    homes
        .filter_map(|t| match home_of(&t) {
            Home::One(home) => Some(home),
            Home::Every => None,
        })
        .collect()
}

/// The database at whose address the tables of `db` lie as long as nobody has moved it ([`crate::schema::beside_ctl`]).
#[must_use]
pub const fn physical(db: Db) -> Db {
    if crate::schema::beside_ctl(db) {
        Db::Ctl
    } else {
        db
    }
}

/// What a guard has seen, for the tests that say "the token server's foreign statements go to zero" and for a check that says which.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Counts {
    /// The statements that went through the guard.
    pub seen: u64,
    /// Those that named a table of another database.
    pub foreign: u64,
    /// The first of them, `(the table, the database it lives in, the statement)`, at most [`LOG_MAX`].
    pub first: Vec<(String, Db, String)>,
    /// The foreign tables that went through, each with the database it lives in and how many statements named it: what a gate asks ("no statement names a table but the
    /// listed ones"), where `first` keeps only a few statements.
    pub tables: Vec<(String, Db, u64)>,
}

/// How many foreign statements a guard keeps for the report.
pub const LOG_MAX: usize = 50;

#[derive(Default)]
struct Seen {
    seen: AtomicU64,
    foreign: AtomicU64,
    first: Mutex<Vec<(String, Db, String)>>,
    tables: Mutex<std::collections::BTreeMap<(String, Db), u64>>,
}

/// The guard of one database's [`Client`] (ARCH29 9.12.3): it reads every statement the client sends, counts it, and in [`Mode::Refuse`] refuses the first
/// that is not its database's before anything is sent. It sits IN the client ([`Client::guarded`]), not in a wrapper around it: a client handed to a helper
/// that takes a `&Client` is as guarded as the handle it came from, and the clones of a client share the counts.
pub struct Guard {
    db: Db,
    mode: Mode,
    reach: Reach,
    seen: Seen,
}

impl Guard {
    /// The guard of `db`, in `mode`.
    #[must_use]
    pub fn new(db: Db, mode: Mode, reach: Reach) -> Guard {
        Guard {
            db,
            mode,
            reach,
            seen: Seen::default(),
        }
    }

    /// What the guard has seen so far.
    #[must_use]
    pub fn counts(&self) -> Counts {
        Counts {
            seen: self.seen.seen.load(Ordering::Relaxed),
            foreign: self.seen.foreign.load(Ordering::Relaxed),
            first: self
                .seen
                .first
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone(),
            tables: self
                .seen
                .tables
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .iter()
                .map(|((table, home), n)| (table.clone(), *home, *n))
                .collect(),
        }
    }

    /// Reads each statement: counts it, and in [`Mode::Refuse`] refuses the first that is not this database's.
    ///
    /// # Errors
    /// [`HranaError::WrongDatabase`] (nothing was sent).
    pub fn check<'a>(&self, sqls: impl IntoIterator<Item = &'a str>) -> Result<(), HranaError> {
        for sql in sqls {
            self.seen.seen.fetch_add(1, Ordering::Relaxed);
            let Some((table, home)) = foreign_to(self.db, self.reach, sql) else {
                continue;
            };
            self.seen.foreign.fetch_add(1, Ordering::Relaxed);
            *self
                .seen
                .tables
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .entry((table.clone(), home))
                .or_default() += 1;
            {
                let mut first = self
                    .seen
                    .first
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if first.len() < LOG_MAX {
                    first.push((table.clone(), home, sql.to_string()));
                }
            }
            if self.mode == Mode::Refuse {
                return Err(HranaError::WrongDatabase {
                    table,
                    home: home.name(),
                    handle: self.db.name(),
                });
            }
        }
        Ok(())
    }
}

/// A [`Client`] of one database, with its guard: what a process holds for each database it may open. It derefs to its guarded client, so it goes wherever a
/// `&Client<H>` is asked for (the helpers of `rowsig`, the modules of the token server) and every statement they send is read.
pub struct Handle<H> {
    guard: Arc<Guard>,
    client: Client<H>,
}

impl<H> Clone for Handle<H> {
    fn clone(&self) -> Self {
        Handle {
            guard: Arc::clone(&self.guard),
            client: self.client.clone(),
        }
    }
}

impl<H: HttpPost> Handle<H> {
    /// The handle of `db` over `client`, in `mode`: a clone of `client` under a new guard (`client` itself stays as it was, unguarded). It takes every
    /// table at that address.
    pub fn new(db: Db, client: Client<H>, mode: Mode) -> Handle<H> {
        Handle::with_reach(db, client, mode, Reach::Address)
    }

    /// The handle of a database that has an address of its own. A statement for any other database is refused before it is sent.
    pub fn apart(db: Db, client: Client<H>) -> Handle<H> {
        Handle::with_reach(db, client, Mode::Refuse, Reach::Own)
    }

    fn with_reach(db: Db, client: Client<H>, mode: Mode, reach: Reach) -> Handle<H> {
        let guard = Arc::new(Guard::new(db, mode, reach));
        Handle {
            client: client.guarded(Arc::clone(&guard)),
            guard,
        }
    }

    #[must_use]
    pub fn db(&self) -> Db {
        self.guard.db
    }

    #[must_use]
    pub fn mode(&self) -> Mode {
        self.guard.mode
    }

    /// The guarded client (what [`std::ops::Deref`] gives too).
    #[must_use]
    pub fn client(&self) -> &Client<H> {
        &self.client
    }

    /// What the guard has seen so far (clones of a handle, and of its client, share it).
    #[must_use]
    pub fn counts(&self) -> Counts {
        self.guard.counts()
    }
}

impl<H> std::ops::Deref for Handle<H> {
    type Target = Client<H>;

    fn deref(&self) -> &Client<H> {
        &self.client
    }
}

/// The handles a process holds, by database. A process that may not open a database has no handle for it: a server has none for `ops`, `accounts` and
/// `biz`.
pub struct Dbs<H> {
    handles: Vec<Handle<H>>,
}

impl<H> Clone for Dbs<H> {
    fn clone(&self) -> Self {
        Dbs {
            handles: self.handles.clone(),
        }
    }
}

impl<H: HttpPost> Dbs<H> {
    /// No handle yet.
    #[must_use]
    pub fn new() -> Dbs<H> {
        Dbs {
            handles: Vec::new(),
        }
    }

    /// Adds `handle` (a second handle of one database replaces the first).
    #[must_use]
    pub fn with(mut self, handle: Handle<H>) -> Dbs<H> {
        self.handles.retain(|h| h.db() != handle.db());
        self.handles.push(handle);
        self
    }

    /// All eight databases in one, as on the local stack: a handle of each over `client`, in `mode`.
    #[must_use]
    pub fn one_physical(client: &Client<H>, mode: Mode) -> Dbs<H> {
        Db::ALL.into_iter().fold(Dbs::new(), |dbs, db| {
            dbs.with(Handle::new(db, client.clone(), mode))
        })
    }

    /// The handle that takes the statements of `db`: its own, else the one of `ctl` for a database that still lies beside it. A program asks for the
    /// database it means, so it does not change when `azctl db move` gives that database an address.
    #[must_use]
    pub fn at(&self, db: Db) -> Option<&Handle<H>> {
        self.get(db).or_else(|| match physical(db) {
            beside if beside == db => None,
            beside => self.get(beside),
        })
    }

    /// The handle of `db`, if this process has one.
    #[must_use]
    pub fn get(&self, db: Db) -> Option<&Handle<H>> {
        self.handles.iter().find(|h| h.db() == db)
    }

    /// The databases this process holds a handle for.
    #[must_use]
    pub fn held(&self) -> Vec<Db> {
        self.handles.iter().map(|h| h.db()).collect()
    }
}

impl<H: HttpPost> Default for Dbs<H> {
    fn default() -> Dbs<H> {
        Dbs::new()
    }
}

/// What one probe of a token on a database found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Probe {
    /// The database answered the `select 1`: the token opens it.
    Opens,
    /// The database refused the token (the one classifier of `HranaError`: `Failure::Denied`, a 401 or a 403 among others): it does not open it. The error's words.
    Refused(String),
    /// No answer that says either: the database could not be reached, or answered something else (the report says what). A check that gets this does not
    /// know, and says so; it never reads it as `Refused`.
    Unreachable(String),
}

/// One `select 1` on the database at `url` with `token`: the one question of every check of a token (`azctl db check-scope`; the Worker's start). It
/// writes nothing and creates nothing, so it cannot leave a table in a database it should not reach; authentication is per database, so a write would
/// prove no more.
pub async fn probe<H: HttpPost>(http: H, url: &str, token: &str) -> Probe {
    let client = Client::new(http, url, Some(token.to_string()));
    match client.query("select 1", Vec::new()).await {
        Ok(_) => Probe::Opens,
        // the classifier of the error type is the one place that says what an answer means (ARCH28 AR3-1): a refused token is `Denied`, no answer is not
        Err(e) => match Classified::failure(&e) {
            Failure::Denied => Probe::Refused(e.to_string()),
            _ => Probe::Unreachable(e.to_string()),
        },
    }
}

/// A database of the set and where it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub db: Db,
    pub url: String,
}

/// A token under test: whose it is (`azctl operator ops`, `token server accounts`, `watcher ctl`, `node-shaped`, `export-shaped`), the database it is FOR,
/// and the token itself (never printed: the report names the label).
pub struct Subject {
    pub label: String,
    pub own: Db,
    pub token: Secret<String>,
}

impl std::fmt::Debug for Subject {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Subject")
            .field("label", &self.label)
            .field("own", &self.own)
            .finish_non_exhaustive()
    }
}

/// What a probe of one token on one database must find: its own database opens, every other refuses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Expect {
    Opens,
    Refused,
}

/// One probe of the check: `who` on `on`, what was expected and what was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pair {
    pub who: String,
    pub on: Db,
    pub expected: Expect,
    pub found: Probe,
}

impl Pair {
    /// What is wrong with the pair, as the sentence after `STOP: `, none when it is as expected.
    #[must_use]
    pub fn stop(&self) -> Option<String> {
        match (self.expected, &self.found) {
            (Expect::Opens, Probe::Opens) | (Expect::Refused, Probe::Refused(_)) => None,
            (Expect::Opens, Probe::Refused(said)) => Some(format!(
                "{} does not open its own database {} (refused: {said}; mistyped, expired or revoked?)",
                self.who,
                self.on.name()
            )),
            (Expect::Refused, Probe::Opens) => {
                Some(format!("{} opened {}", self.who, self.on.name()))
            }
            (_, Probe::Unreachable(why)) => Some(format!(
                "{} could not be tried on {}: {why}",
                self.who,
                self.on.name()
            )),
        }
    }
}

/// The databases of the set that share a URL, as `(the first, the second)`: a set that is not split, whose check cannot tell anything (a token of one is
/// the token of both).
#[must_use]
pub fn shared_urls(targets: &[Target]) -> Vec<(Db, Db)> {
    let mut out = Vec::new();
    for (i, a) in targets.iter().enumerate() {
        for b in &targets[i + 1..] {
            if crate::hrana::normalize_url(&a.url) == crate::hrana::normalize_url(&b.url) {
                out.push((a.db, b.db));
            }
        }
    }
    out
}

/// The verdict of a check of the tokens of a set: every pair that was probed, and the one line that says it (ARCH29 9.12.3, 4PD-6; the owner's check of 9.12.6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    pub pairs: Vec<Pair>,
    /// Databases that share a URL: nothing was probed across them.
    pub not_split: Vec<(Db, Db)>,
    /// The first thing that is wrong, as the sentence after `STOP: `.
    pub stop: Option<String>,
}

impl Verdict {
    /// The ONE verdict line: `ALL GOOD`, `STOP: <token> opened <database>` (or the other sentences of a STOP), or `NOT SPLIT: ...` for a set whose databases
    /// are one. Never `ALL GOOD` for a set with a shared URL, nor with a pair that could not be tried.
    #[must_use]
    pub fn line(&self) -> String {
        if let Some(why) = &self.stop {
            return format!("STOP: {why}");
        }
        if !self.not_split.is_empty() {
            let names: Vec<String> = self
                .not_split
                .iter()
                .map(|(a, b)| format!("{} and {}", a.name(), b.name()))
                .collect();
            return format!(
                "NOT SPLIT: {} are the same database: a token cannot be tried across them",
                names.join(", ")
            );
        }
        "ALL GOOD".to_string()
    }

    /// Whether the check passed: no STOP and a split set.
    #[must_use]
    pub fn good(&self) -> bool {
        self.stop.is_none() && self.not_split.is_empty()
    }
}

/// The check of the tokens of a set (`azctl db check-scope`; the Worker's start with its own three): every token on EVERY database. A token is first tried on its
/// OWN database and must open it (the positive control: without it a `refused` is also what a mistyped, expired or revoked token prints); then on every other,
/// where it must be refused. A set whose databases share a URL is not tried across them. The pairs are in order; the first thing wrong is the verdict.
pub async fn check_scope<H: HttpPost + Clone>(
    http: &H,
    targets: &[Target],
    subjects: &[Subject],
) -> Verdict {
    let not_split = shared_urls(targets);
    let mut pairs = Vec::new();
    for s in subjects {
        // its own database first
        let mut order: Vec<&Target> = targets.iter().filter(|t| t.db == s.own).collect();
        order.extend(targets.iter().filter(|t| t.db != s.own));
        for t in order {
            let own = t.db == s.own;
            // a database that shares its URL with the token's own opens for the token whatever it is: not a probe of anything
            if !own
                && not_split
                    .iter()
                    .any(|(a, b)| (*a == s.own && *b == t.db) || (*b == s.own && *a == t.db))
            {
                continue;
            }
            let found = probe(http.clone(), &t.url, s.token.expose()).await;
            pairs.push(Pair {
                who: s.label.clone(),
                on: t.db,
                expected: if own { Expect::Opens } else { Expect::Refused },
                found,
            });
        }
    }
    let stop = pairs.iter().find_map(Pair::stop);
    Verdict {
        pairs,
        not_split,
        stop,
    }
}

#[cfg(test)]
#[path = "tests/dbs_tests.rs"]
mod tests;
