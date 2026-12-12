//! Roles, permissions and users through the registered statements of the query files.
//!
//! The rights of a role are the rows of `role_permissions`: the key of a permission is a text
//! (`invoice.post`). A role's rights are replaced as a whole inside one transaction.

use std::collections::BTreeSet;

use azul_erp_core::{DbError, ErpDb, Limits, MemDb, Registry, Val};

fn db() -> MemDb {
    MemDb::new(Registry::embedded().expect("the shipped data loads")).expect("opens in memory")
}

fn text(value: &str) -> Val {
    Val::from(value)
}

fn role(db: &MemDb, id: &str, name: &str) {
    db.run("roles__insert", &[("id", text(id)), ("name", text(name))]).expect("inserts a role");
}

fn replace(db: &MemDb, role_id: &str, keys: &str) -> Result<(), DbError> {
    db.run("admin_replace_permissions_for_role", &[("role_id", text(role_id)), ("permissions", text(keys))]).map(|_| ())
}

fn keys_of(db: &MemDb, role_id: &str) -> BTreeSet<String> {
    let rows = db.run("auth_get_permissions_for_role", &[("role_id", text(role_id))]).expect("reads the rights");
    rows.rows
        .iter()
        .map(|row| match row.as_slice() {
            [Val::Text(key)] => key.clone(),
            other => panic!("a row of one text was expected, got {other:?}"),
        })
        .collect()
}

fn session<'a>(id: &'a str, user: &'a str) -> [(&'a str, Val); 6] {
    [
        ("id", text(id)),
        ("user_id", text(user)),
        ("ip_address", text("127.0.0.1")),
        ("user_agent", text("test")),
        ("expires_at", text("2099-01-01T00:00:00Z")),
        ("login_method", text("PASSWORD")),
    ]
}

fn set(keys: &[&str]) -> BTreeSet<String> {
    keys.iter().map(|k| (*k).to_string()).collect()
}

#[test]
fn the_rights_of_a_role_are_replaced_as_a_whole() {
    let db = db();
    role(&db, "r-1", "Accountant");
    assert!(keys_of(&db, "r-1").is_empty());
    replace(&db, "r-1", r#"["invoice.read","invoice.post","report.read"]"#).expect("sets three rights");
    assert_eq!(keys_of(&db, "r-1"), set(&["invoice.read", "invoice.post", "report.read"]));
    replace(&db, "r-1", r#"["invoice.read"]"#).expect("sets one right");
    assert_eq!(keys_of(&db, "r-1"), set(&["invoice.read"]));
    replace(&db, "r-1", "[]").expect("an empty list takes every right away");
    assert!(keys_of(&db, "r-1").is_empty());
}

#[test]
fn a_right_is_named_once_and_a_role_does_not_see_the_rights_of_another() {
    let db = db();
    role(&db, "r-1", "Accountant");
    role(&db, "r-2", "Clerk");
    replace(&db, "r-1", r#"["a.read","b.read"]"#).expect("sets");
    replace(&db, "r-2", r#"["a.read"]"#).expect("sets");
    assert_eq!(keys_of(&db, "r-1"), set(&["a.read", "b.read"]));
    assert_eq!(keys_of(&db, "r-2"), set(&["a.read"]));
    let twice = replace(&db, "r-2", r#"["x.read","x.read"]"#);
    assert!(matches!(twice, Err(DbError::Constraint(_))), "a key twice is refused: {twice:?}");
    assert_eq!(keys_of(&db, "r-2"), set(&["a.read"]), "and the old rights stay");
}

#[test]
fn a_failed_replacement_leaves_the_old_rights() {
    let db = db();
    role(&db, "r-1", "Accountant");
    replace(&db, "r-1", r#"["invoice.read"]"#).expect("sets");
    let missing = replace(&db, "no-such-role", r#"["invoice.read"]"#);
    assert!(matches!(missing, Err(DbError::Constraint(_))), "a role that is not there: {missing:?}");
    assert_eq!(keys_of(&db, "r-1"), set(&["invoice.read"]));
}

#[test]
fn the_rights_are_replaced_in_one_transaction_and_the_rows_are_touched() {
    let db = db();
    role(&db, "r-1", "Accountant");
    let touched = db
        .transaction(&mut |tx| {
            tx.run("admin_update_role_permissions", &[("role_id", text("r-1")), ("permissions", text(r#"["a","b"]"#))])?;
            tx.run("roles__update", &[("id", text("r-1")), ("description", text("Books"))]).map(|_| ())
        })
        .expect("commits");
    assert_eq!(keys_of(&db, "r-1"), set(&["a", "b"]));
    assert!(touched.0.iter().any(|(table, key)| table == "roles" && key == &vec![text("r-1")]), "{touched:?}");
    let rolled_back = db.transaction(&mut |tx| {
        tx.run("admin_update_role_permissions", &[("role_id", text("r-1")), ("permissions", text(r#"["c"]"#))])?;
        Err(DbError::Sql("the caller changed its mind".to_string()))
    });
    assert!(rolled_back.is_err());
    assert_eq!(keys_of(&db, "r-1"), set(&["a", "b"]), "an error of the closure rolls the rights back");
}

#[test]
fn a_role_is_read_with_its_rights_in_one_row() {
    let db = db();
    role(&db, "r-1", "Accountant");
    replace(&db, "r-1", r#"["a.read","b.read"]"#).expect("sets");
    let rows = db.run("admin_get_role_with_permissions", &[("id", text("r-1"))]).expect("reads");
    assert_eq!(rows.rows.len(), 1);
    assert_eq!(rows.get(0, "name"), Some(&text("Accountant")));
    let joined = match rows.get(0, "permissions") {
        Some(Val::Text(joined)) => joined.clone(),
        other => panic!("a text of keys was expected, got {other:?}"),
    };
    assert_eq!(joined.split(',').map(str::to_string).collect::<BTreeSet<_>>(), set(&["a.read", "b.read"]));
    let none = db.run("admin_get_role_with_permissions", &[("id", text("r-9"))]).expect("reads");
    assert!(none.rows.is_empty());
}

#[test]
fn a_user_has_a_role_and_the_roles_are_listed_by_name() {
    let db = db();
    role(&db, "r-2", "Clerk");
    role(&db, "r-1", "Accountant");
    db.run(
        "admin_create_user",
        &[
            ("id", text("u-1")),
            ("email", text("ada@example.com")),
            ("full_name", text("Ada Accountant")),
            ("password_hash", text("not-a-hash")),
            ("role_id", text("r-1")),
            ("is_active", Val::Int(1)),
        ],
    )
    .expect("creates a user");
    let profile = db.run("auth_get_user_profile_by_id", &[("id", text("u-1"))]).expect("reads");
    assert_eq!(profile.get(0, "role_name"), Some(&text("Accountant")));
    let roles = db.run("admin_list_roles", &[]).expect("lists");
    assert_eq!(roles.get(0, "name"), Some(&text("Accountant")));
    assert_eq!(roles.get(1, "name"), Some(&text("Clerk")));
    let second = db.run(
        "admin_create_user",
        &[
            ("id", text("u-2")),
            ("email", text("ada@example.com")),
            ("full_name", text("Another Ada")),
            ("password_hash", text("x")),
            ("role_id", text("r-1")),
            ("is_active", Val::Int(1)),
        ],
    );
    assert!(matches!(second, Err(DbError::Constraint(_))), "an email is used once: {second:?}");
    let nobody = db.run(
        "admin_create_user",
        &[
            ("id", text("u-3")),
            ("email", text("b@example.com")),
            ("full_name", text("B")),
            ("password_hash", text("x")),
            ("role_id", text("r-none")),
            ("is_active", Val::Int(1)),
        ],
    );
    assert!(matches!(nobody, Err(DbError::Constraint(_))), "a role that is not there: {nobody:?}");
}

#[test]
fn a_session_belongs_to_a_user_and_a_revoked_session_is_not_found() {
    let db = db();
    role(&db, "r-1", "Clerk");
    db.run(
        "users__insert",
        &[
            ("id", text("u-1")),
            ("email", text("a@example.com")),
            ("full_name", text("Ada")),
            ("password_hash", text("x")),
            ("role_id", text("r-1")),
        ],
    )
    .expect("inserts");
    db.run(
        "auth_create_session",
        &session("s-1", "u-1"),
    )
    .expect("creates a session");
    assert_eq!(db.run("auth_get_session_by_id", &[("id", text("s-1"))]).expect("reads").rows.len(), 1);
    db.run("sessions__update", &[("id", text("s-1")), ("is_revoked", Val::Int(1))]).expect("revokes");
    assert!(db.run("auth_get_session_by_id", &[("id", text("s-1"))]).expect("reads").rows.is_empty());
    let orphan = db.run("auth_create_session", &session("s-2", "u-none"));
    assert!(matches!(orphan, Err(DbError::Constraint(_))), "{orphan:?}");
}

#[test]
fn a_list_of_rights_over_the_cap_is_refused_with_a_sentence() {
    let mut db = db();
    role(&db, "r-1", "Accountant");
    let notes = db.set_limits(Limits { max_rows: 1000, max_text_bytes: 1024, max_params: 64 });
    assert!(notes.is_empty(), "{notes:?}");
    // The text of a list may be 64 times the cap of a text: 64 KiB here.
    let keys: Vec<String> = (0..4000).map(|i| format!("permission.number.{i}")).collect();
    let big = format!("[{}]", keys.iter().map(|k| format!("\"{k}\"")).collect::<Vec<_>>().join(","));
    assert!(big.len() > 64 * 1024);
    match replace(&db, "r-1", &big) {
        Err(DbError::BadArgument { statement, param, why }) => {
            assert_eq!(statement, "admin_replace_permissions_for_role");
            assert_eq!(param, "permissions");
            assert!(!why.is_empty());
            assert!(!why.contains("permission.number"), "an error never holds a value: {why}");
        }
        other => panic!("a list over the cap was expected to be refused, got {other:?}"),
    }
    let few: Vec<String> = (0..100).map(|i| format!("\"p.{i}\"")).collect();
    replace(&db, "r-1", &format!("[{}]", few.join(","))).expect("a list under the cap is accepted");
    assert_eq!(keys_of(&db, "r-1").len(), 100);
}
