//! The schema files of the database set (planning/architecture.md 4.1 and D67; ARCH29 9.12.3, lane ARCH31-4P).
//!
//! The control database was ONE schema file with four writers. Since version 5 it is five files: `common.sql`
//! (the two tables every database has, `schema_meta` and `leases`), `control.sql` (the `ctl` database: the 60
//! tables the nodes read or write and the ones that stay with them), `ops.sql` (written by AzCtl alone),
//! `accounts.sql` (the drive side) and `biz.sql` (the payer side and the books, the five tables of the former
//! `tax.sql` among them). `schema apply` runs [`sql`] of a database: `common.sql` first, then its own file.
//!
//! [`all`] is the five in one script: the schema of ONE physical database that holds the whole set, which the
//! dev stack and the expand phase use (every database descriptor may name one physical database until the
//! physical split, ARCH29 9.12.4). The readers of "every table" (the matrix gate, the clock gate, the registry's
//! newest schema) read [`all`]; the readers of one database's tables read [`sql`] of it.

use crate::q::Db;

/// `schema/common.sql`: the tables every database of the set has.
pub const COMMON: &str = include_str!("../../../schema/common.sql");
/// `schema/control.sql`: the tables of `ctl`, without the two of [`COMMON`].
pub const CTL: &str = include_str!("../../../schema/control.sql");
/// `schema/ops.sql`.
pub const OPS: &str = include_str!("../../../schema/ops.sql");
/// `schema/accounts.sql`.
pub const ACCOUNTS: &str = include_str!("../../../schema/accounts.sql");
/// `schema/biz.sql`.
pub const BIZ: &str = include_str!("../../../schema/biz.sql");

/// What `schema apply` runs against `ctl`.
pub const CTL_SET: &str = concat!(
    include_str!("../../../schema/common.sql"),
    "\n",
    include_str!("../../../schema/control.sql")
);
/// What `schema apply` runs against `ops`.
pub const OPS_SET: &str = concat!(
    include_str!("../../../schema/common.sql"),
    "\n",
    include_str!("../../../schema/ops.sql")
);
/// What `schema apply` runs against `accounts`.
pub const ACCOUNTS_SET: &str = concat!(
    include_str!("../../../schema/common.sql"),
    "\n",
    include_str!("../../../schema/accounts.sql")
);
/// What `schema apply` runs against `biz`.
pub const BIZ_SET: &str = concat!(
    include_str!("../../../schema/common.sql"),
    "\n",
    include_str!("../../../schema/biz.sql")
);

const EVERY: &str = concat!(
    include_str!("../../../schema/common.sql"),
    "\n",
    include_str!("../../../schema/control.sql"),
    "\n",
    include_str!("../../../schema/ops.sql"),
    "\n",
    include_str!("../../../schema/accounts.sql"),
    "\n",
    include_str!("../../../schema/biz.sql")
);

/// The five files in one script, each table once: the schema of one database that holds the whole set (what `schema apply` makes
/// until the physical split, and what every reader of "every table" reads).
#[must_use]
pub const fn all() -> &'static str {
    EVERY
}

/// The databases a schema file exists for, in the order `schema apply` runs them (any order works: no
/// constraint crosses a database). The others of [`Db::ALL`] have no file before 4b and 4c.
pub const BUILT: [Db; 4] = [Db::Ctl, Db::Ops, Db::Accounts, Db::Biz];

/// The schema of `db` as `schema apply` runs it: `common.sql`, then its own file; none for a database
/// no file exists for yet (`rel`, `fleet`, `tele`, `bulk`).
#[must_use]
pub const fn sql(db: Db) -> Option<&'static str> {
    match db {
        Db::Ctl => Some(CTL_SET),
        Db::Ops => Some(OPS_SET),
        Db::Accounts => Some(ACCOUNTS_SET),
        Db::Biz => Some(BIZ_SET),
        Db::Rel | Db::Fleet | Db::Tele | Db::Bulk => None,
    }
}

/// The name of the file that is `db`'s own (`control.sql` for `ctl`: its name is kept so no include, comment
/// or runbook changes), without `common.sql`.
#[must_use]
pub const fn file_name(db: Db) -> Option<&'static str> {
    match db {
        Db::Ctl => Some("control.sql"),
        Db::Ops => Some("ops.sql"),
        Db::Accounts => Some("accounts.sql"),
        Db::Biz => Some("biz.sql"),
        Db::Rel | Db::Fleet | Db::Tele | Db::Bulk => None,
    }
}

/// `db`'s own file, without `common.sql`.
#[must_use]
pub const fn own_sql(db: Db) -> Option<&'static str> {
    match db {
        Db::Ctl => Some(CTL),
        Db::Ops => Some(OPS),
        Db::Accounts => Some(ACCOUNTS),
        Db::Biz => Some(BIZ),
        Db::Rel | Db::Fleet | Db::Tele | Db::Bulk => None,
    }
}

/// The names of every table of the set: those an export holds and a restore fills.
#[must_use]
pub fn tables() -> std::collections::BTreeSet<String> {
    crate::hrana::split_sql(all())
        .iter()
        .filter_map(|s| crate::hrana::table_of(s))
        .collect()
}

/// The `create table` statement of `table` in `db`'s schema: the one definition of the token server's tables
/// for the calls that make one in a database `schema apply` has not reached yet. None when `db`'s schema has
/// no such table (a name another database's file has is a refusal for the caller, not a statement).
#[must_use]
pub fn create_sql(db: Db, table: &str) -> Option<String> {
    crate::hrana::split_sql(sql(db)?)
        .into_iter()
        .find(|s| crate::hrana::table_of(s).as_deref() == Some(table))
}
