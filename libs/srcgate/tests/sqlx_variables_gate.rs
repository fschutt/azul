//! Gate: a new version of sqlx-postgres is compared with what a PostgreSQL drive refuses, before it goes in.
//!
//! sqlx fills a connection from the environment by itself. Example: with `PGHOSTADDR` in a profile, the password of a drive would go to another
//! computer. `postgres_connect` (libs/storage/src/database.rs) refuses or sets over each variable that sqlx reads, and that list is true for one
//! version only. The row of database.rs in `env_reads.txt` names this version, and `Cargo.lock` has to have the same one.

use azul_srcgate::workspace;

static CRATE: &str = "sqlx-postgres";

static COMPARE: &str = "Read src/options/mod.rs of the new version (PgConnectOptions::new_without_pgpass) and list each variable it reads. Each one is either in \
                        PG_VARIABLES of libs/storage/src/database.rs, which refuses it, or postgres_connect sets its own value over it. The password file \
                        (PGPASSFILE, ~/.pgpass) must not be read there. Then write the new version and what changed into the row of database.rs in \
                        libs/srcgate/tests/env_reads.txt.";

/// The versions of `CRATE` in the text of a `Cargo.lock`.
fn locked(lock: &str) -> Vec<&str> {
    let name = format!("name = \"{CRATE}\"");
    let mut lines = lock.lines();
    let mut found = Vec::new();
    while lines.any(|line| line == name) {
        found.extend(lines.next().and_then(|line| line.strip_prefix("version = \"")?.strip_suffix('"')));
    }
    found
}

/// The version that the row of database.rs in the text of `env_reads.txt` was compared with.
fn compared(register: &str) -> Option<&str> {
    let row = register.lines().find(|line| line.contains(" libs/storage/src/database.rs |"))?;
    let (_, after) = row.split_once(&format!("Compared with {CRATE} "))?;
    after.split([',', ' ']).next()
}

fn check(lock: &str, register: &str) -> Result<(), String> {
    let (locked, compared) = (locked(lock), compared(register));
    if locked.len() == 1 && locked.first().copied() == compared {
        return Ok(());
    }
    Err(format!("Cargo.lock has {CRATE} {locked:?}, and the row was compared with {compared:?}. {COMPARE}"))
}

#[test]
fn the_variables_of_sqlx_were_compared_at_the_version_in_the_lock_file() {
    let read = |file: &str| std::fs::read_to_string(workspace().join(file)).unwrap_or_else(|why| panic!("{file}: {why}"));
    check(&read("Cargo.lock"), &read("libs/srcgate/tests/env_reads.txt")).unwrap_or_else(|wrong| panic!("{wrong}"));
}

#[test]
fn another_version_a_second_one_and_a_missing_row_are_seen() {
    let lock = |version: &str| format!("[[package]]\nname = \"{CRATE}\"\nversion = \"{version}\"\nsource = \"registry\"\n\n");
    let row = format!("1 libs/storage/src/database.rs | Compared with {CRATE} 0.9.1, whose words follow\n");
    assert_eq!(check(&lock("0.9.1"), &row), Ok(()));
    assert!(check(&lock("0.9.2"), &row).is_err());
    assert!(check(&(lock("0.9.1") + &lock("0.10.0")), &row).is_err());
    assert!(check("", &row).is_err());
    assert!(check(&lock("0.9.1"), "1 libs/storage/src/database.rs | a reason without a version\n").is_err());
    assert!(check(&lock("0.9.1"), "").is_err());
}
