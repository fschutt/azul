//! The schema files of the database set (planning/architecture.md 4.1).
//!
//! The operator has eight databases, and each has a file in `iso/schema`: `ctl` (its file is `control.sql`), `rel`, `ops`, `accounts`,
//! `biz`, `fleet`, `tele` and `bulk`. `common.sql` has the two tables that every one of them has, `schema_meta` and `leases`. No table
//! is in two files, and no constraint goes from one database to another.
//!
//! Not every environment has eight addresses. There are three scripts for that:
//!
//! - [`alone`]: the tables of one database that has an address of its own;
//! - [`at_address`]: what lies at the address of a database today. `rel`, `fleet`, `tele` and `bulk` lie beside `ctl` until `azctl db move`
//!   gives them an address, so for `ctl` these are the tables of five databases;
//! - [`all`]: every table, for one database that holds the whole set, as on the local stack.

use crate::q::Db;

/// `schema/common.sql`: the tables that every database of the set has.
pub const COMMON: &str = include_str!("../../../schema/common.sql");
/// `schema/control.sql`: the tables of `ctl`.
pub const CTL: &str = include_str!("../../../schema/control.sql");
/// `schema/rel.sql`: the releases.
pub const REL: &str = include_str!("../../../schema/rel.sql");
/// `schema/ops.sql`.
pub const OPS: &str = include_str!("../../../schema/ops.sql");
/// `schema/accounts.sql`.
pub const ACCOUNTS: &str = include_str!("../../../schema/accounts.sql");
/// `schema/biz.sql`.
pub const BIZ: &str = include_str!("../../../schema/biz.sql");
/// `schema/fleet.sql`: disks, hardware and space in use, as the servers say it.
pub const FLEET: &str = include_str!("../../../schema/fleet.sql");
/// `schema/tele.sql`: how the servers are.
pub const TELE: &str = include_str!("../../../schema/tele.sql");
/// `schema/bulk.sql`: the logs.
pub const BULK: &str = include_str!("../../../schema/bulk.sql");

/// `common.sql` and the files after it, as one script.
macro_rules! script {
    ($($path:literal),+) => {
        concat!(
            include_str!("../../../schema/common.sql"),
            $("\n", include_str!($path)),+
        )
    };
}

/// What lies at the address of `ctl`: its own tables and those of the four databases beside it ([`beside_ctl`]).
pub const CTL_SET: &str = script!(
    "../../../schema/control.sql",
    "../../../schema/rel.sql",
    "../../../schema/fleet.sql",
    "../../../schema/tele.sql",
    "../../../schema/bulk.sql"
);

const EVERY: &str = script!(
    "../../../schema/control.sql",
    "../../../schema/rel.sql",
    "../../../schema/ops.sql",
    "../../../schema/accounts.sql",
    "../../../schema/biz.sql",
    "../../../schema/fleet.sql",
    "../../../schema/tele.sql",
    "../../../schema/bulk.sql"
);

/// All files in one script, each table once: the schema of one database that holds the whole set (the local stack), and what every
/// reader of "every table" reads.
#[must_use]
pub const fn all() -> &'static str {
    EVERY
}

/// Whether `db` lies at the address of `ctl` as long as `azctl db move` has not given it one of its own. The operator's own three
/// (`ops`, `accounts`, `biz`) never do outside the local stack.
#[must_use]
pub const fn beside_ctl(db: Db) -> bool {
    match db {
        Db::Rel | Db::Fleet | Db::Tele | Db::Bulk => true,
        Db::Ctl | Db::Ops | Db::Accounts | Db::Biz => false,
    }
}

/// The schema of `db` at an address of its own: `common.sql`, then its own file.
#[must_use]
pub const fn alone(db: Db) -> &'static str {
    match db {
        Db::Ctl => script!("../../../schema/control.sql"),
        Db::Rel => script!("../../../schema/rel.sql"),
        Db::Ops => script!("../../../schema/ops.sql"),
        Db::Accounts => script!("../../../schema/accounts.sql"),
        Db::Biz => script!("../../../schema/biz.sql"),
        Db::Fleet => script!("../../../schema/fleet.sql"),
        Db::Tele => script!("../../../schema/tele.sql"),
        Db::Bulk => script!("../../../schema/bulk.sql"),
    }
}

/// What `schema apply` runs at the address of `db` in an environment where nobody has moved a database yet: [`CTL_SET`] for `ctl`, and
/// [`alone`] for every other.
#[must_use]
pub const fn at_address(db: Db) -> &'static str {
    match db {
        Db::Ctl => CTL_SET,
        Db::Rel | Db::Ops | Db::Accounts | Db::Biz | Db::Fleet | Db::Tele | Db::Bulk => alone(db),
    }
}

/// `common.sql` and the files of `databases`, as one script: what lies at an address that these databases share.
#[must_use]
pub fn of_databases(databases: impl IntoIterator<Item = Db>) -> String {
    let mut script = COMMON.to_string();
    for db in databases {
        script.push('\n');
        script.push_str(own_sql(db));
    }
    script
}

/// The name of `db`'s own file.
#[must_use]
pub const fn file_name(db: Db) -> &'static str {
    match db {
        Db::Ctl => "control.sql",
        Db::Rel => "rel.sql",
        Db::Ops => "ops.sql",
        Db::Accounts => "accounts.sql",
        Db::Biz => "biz.sql",
        Db::Fleet => "fleet.sql",
        Db::Tele => "tele.sql",
        Db::Bulk => "bulk.sql",
    }
}

/// `db`'s own file, without `common.sql`.
#[must_use]
pub const fn own_sql(db: Db) -> &'static str {
    match db {
        Db::Ctl => CTL,
        Db::Rel => REL,
        Db::Ops => OPS,
        Db::Accounts => ACCOUNTS,
        Db::Biz => BIZ,
        Db::Fleet => FLEET,
        Db::Tele => TELE,
        Db::Bulk => BULK,
    }
}

/// The names of every table of the set: those that an export holds and a restore fills.
#[must_use]
pub fn tables() -> std::collections::BTreeSet<String> {
    tables_in(all())
}

/// The names of the tables that `sql` makes.
#[must_use]
pub fn tables_in(sql: &str) -> std::collections::BTreeSet<String> {
    crate::hrana::split_sql(sql)
        .iter()
        .filter_map(|s| crate::hrana::table_of(s))
        .collect()
}

#[cfg(test)]
#[path = "tests/schema_files_tests.rs"]
mod tests;
