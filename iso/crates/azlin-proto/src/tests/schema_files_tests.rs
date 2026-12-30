//! The nine schema files (`schema.rs`): every table is made in one place, a database can be made alone, and what lies at the address of
//! `ctl` is the sum of its five files. What SQLite says of them is `ctl/schema_tests.rs` of azctl, which has a database to ask.

use std::collections::{BTreeMap, BTreeSet};

use azlin_contract::dbtokens::{self, Database, Principal, TokenScope};

use super::*;
use crate::authority::{home_of, Access, Home};

/// A table made in two files would be two tables as soon as one of the two databases is moved: a server writes one of them and the
/// watcher reads the other. The matrix of the tables says the same home as the file it stands in.
#[test]
fn every_table_is_made_in_one_file_and_lives_where_the_matrix_says() {
    let mut made: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    for table in tables_in(COMMON) {
        assert_eq!(home_of(&table), Home::Every, "{table} is in common.sql");
        made.entry(table).or_default().push("common.sql");
    }
    for db in Db::ALL {
        for table in tables_in(own_sql(db)) {
            assert_eq!(
                home_of(&table),
                Home::One(db),
                "{table} is in {}",
                file_name(db)
            );
            made.entry(table).or_default().push(file_name(db));
        }
    }
    let twice: Vec<_> = made.iter().filter(|(_, files)| files.len() > 1).collect();
    assert!(twice.is_empty(), "made in more than one file: {twice:?}");
    let every: BTreeSet<String> = made.into_keys().collect();
    assert_eq!(every, tables(), "all() holds the tables of the nine files");
}

/// A database with an address of its own gets the shared tables (a lease guards the rows beside it) and its own, and none of another
/// database: `restore_requests` made in `tele` would be an empty table that somebody reads.
#[test]
fn a_database_alone_has_the_shared_tables_and_its_own() {
    for db in Db::ALL {
        let mut want = tables_in(COMMON);
        want.extend(tables_in(own_sql(db)));
        assert_eq!(tables_in(alone(db)), want, "{}", db.name());
        assert!(
            !tables_in(own_sql(db)).is_empty(),
            "{} has tables",
            db.name()
        );
    }
}

/// As long as nobody has moved a database, four of them lie at the address of `ctl`, and the operator's three do not.
#[test]
fn the_address_of_ctl_holds_the_four_databases_beside_it() {
    let mut want = tables_in(COMMON);
    for db in Db::ALL {
        match db {
            Db::Ctl => want.extend(tables_in(CTL)),
            Db::Rel | Db::Fleet | Db::Tele | Db::Bulk => {
                assert!(beside_ctl(db), "{}", db.name());
                want.extend(tables_in(own_sql(db)));
            }
            Db::Ops | Db::Accounts | Db::Biz => {
                assert!(!beside_ctl(db), "{}", db.name());
                for table in tables_in(own_sql(db)) {
                    assert!(
                        !tables_in(at_address(Db::Ctl)).contains(&table),
                        "{table} of {} would lie where every server reads",
                        db.name()
                    );
                }
            }
        }
    }
    assert_eq!(tables_in(at_address(Db::Ctl)), want);
}

/// The plan's table of the tokens (`azlin_contract::dbtokens`) and the scope a server's token is made with are one answer: a server
/// reads `ctl` and `rel`, writes `fleet`, `tele` and `bulk`, and has no token for the other three.
#[test]
fn a_server_gets_the_tokens_of_the_plan() {
    for db in Db::ALL {
        let planned = Database::parse(db.name()).expect("the plan has the same eight names");
        let want = match dbtokens::access(Principal::Node, planned).token() {
            TokenScope::None => Access::None,
            TokenScope::ReadOnly => Access::Read,
            TokenScope::ReadWrite => Access::ReadWrite,
        };
        assert_eq!(db.node_scope(), want, "{}", db.name());
    }
    assert_eq!(Database::ALL.len(), Db::ALL.len());
}
