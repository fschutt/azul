use super::*;
use crate::admin_model::{sample, Person};

const TODAY: u32 = 20_833;

/// The owner of the sample workspace, and a member who may not look after the servers.
fn people(ws: &Workspace) -> (String, String) {
    let address = |at: usize| ws.people.get(at).and_then(Person::address).unwrap_or_default();
    (address(0), address(1))
}

fn ctx<'a>(actor: &'a str, limits: &'a Limits) -> PagesCtx<'a> {
    PagesCtx { actor, today: TODAY, limits }
}

fn key<T: std::fmt::Debug>(result: Outcome<T>) -> String {
    result.expect_err("a refusal").key
}

#[test]
fn a_database_is_added_with_its_name_its_engine_and_its_address() {
    let limits = Limits::default();
    let mut ws = sample();
    let (owner, _) = people(&ws);
    let added = ws.add_database(&ctx(&owner, &limits), "  shop  ", " postgres://db.example.net:5432/shop?sslmode=require ").expect("added");
    assert_eq!(added.id, "db-0");
    let database = ws.database(&added.id).expect("the database");
    assert_eq!((database.name.as_str(), database.engine), ("shop", Engine::Postgres));
    assert_eq!(database.address, "postgres://db.example.net:5432/shop?sslmode=require");
    assert_eq!(database.host(), "db.example.net:5432");
    let second = ws.add_database(&ctx(&owner, &limits), "notes", "libsql://notes-example.turso.io").expect("added");
    assert_eq!(second.id, "db-1");
    assert_eq!(ws.database("db-1").map(|d| (d.engine, d.host())), Some((Engine::LibSql, "notes-example.turso.io")));
}

#[test]
fn the_scheme_says_the_engine_in_any_case() {
    assert_eq!(Engine::of_scheme("PostgreSQL"), Some(Engine::Postgres));
    assert_eq!(Engine::of_scheme("postgres"), Some(Engine::Postgres));
    assert_eq!(Engine::of_scheme("mariadb"), Some(Engine::MySql));
    assert_eq!(Engine::of_scheme("mysql"), Some(Engine::MySql));
    assert_eq!(Engine::of_scheme("libsql"), Some(Engine::LibSql));
    assert_eq!(Engine::of_scheme("https"), None);
    assert_eq!((Engine::Postgres.label(), Engine::MySql.label(), Engine::LibSql.label()), ("PostgreSQL", "MySQL", "libSQL"));
}

#[test]
fn an_address_with_a_password_or_a_token_is_refused_and_nothing_is_kept() {
    let limits = Limits::default();
    let mut ws = sample();
    let (owner, _) = people(&ws);
    for address in [
        "postgres://shop:hunter2@db.example.net/shop",
        "mysql://db.example.net/shop?password=hunter2",
        "libsql://shop-example.turso.io?authToken=abc",
        "postgres://db.example.net/shop?sslmode=require&sslpassword=x",
    ] {
        assert_eq!(key(ws.add_database(&ctx(&owner, &limits), "shop", address)), "azworkspace-databases-address-secret", "{address}");
    }
    assert!(ws.databases.is_empty());
    // the address as TiDB Cloud shows it, without its password: the relay refuses the options behind it
    let (engine, kept) = read_address("mysql://abc123.root@gateway01.eu.example.com:4000/wp?sslaccept=strict", 500).expect("an address");
    assert_eq!((engine, kept.as_str()), (Engine::MySql, "mysql://abc123.root@gateway01.eu.example.com:4000/wp"));
    // a user without a password is no secret
    assert!(ws.add_database(&ctx(&owner, &limits), "shop", "postgres://shop@db.example.net/shop").is_ok());
    assert_eq!(ws.database("db-0").map(Database::host), Some("db.example.net"));
}

#[test]
fn an_address_that_is_none_is_refused_with_words() {
    let limits = Limits::default();
    let mut ws = sample();
    let (owner, _) = people(&ws);
    assert_eq!(key(ws.add_database(&ctx(&owner, &limits), "shop", "   ")), "azworkspace-databases-address-empty");
    let long = format!("postgres://db.example.net/{}", "a".repeat(limits.database_address_chars));
    for address in ["db.example.net", "https://db.example.net/shop", "postgres://", "postgres:///shop", "postgres://db.example.net/my shop", "postgres://d\u{e4}tenbank.example/shop", long.as_str()] {
        assert_eq!(key(ws.add_database(&ctx(&owner, &limits), "shop", address)), "azworkspace-databases-address-invalid", "{address}");
    }
    assert!(ws.databases.is_empty());
}

#[test]
fn a_name_is_asked_for_capped_and_taken_once() {
    let limits = Limits::default();
    let mut ws = sample();
    let (owner, _) = people(&ws);
    let address = "postgres://db.example.net/shop";
    assert_eq!(key(ws.add_database(&ctx(&owner, &limits), " \n ", address)), "azworkspace-databases-name-empty");
    let long = "n".repeat(DATABASE_NAME_MAX + 1);
    let refused = ws.add_database(&ctx(&owner, &limits), &long, address).expect_err("too long");
    assert_eq!((refused.key.as_str(), refused.get("max")), ("azworkspace-databases-name-long", Some("40")));
    assert!(ws.add_database(&ctx(&owner, &limits), &"n".repeat(DATABASE_NAME_MAX), address).is_ok());
    assert!(ws.add_database(&ctx(&owner, &limits), "Shop", address).is_ok());
    let again = ws.add_database(&ctx(&owner, &limits), "shop", address).expect_err("taken");
    assert_eq!((again.key.as_str(), again.get("name")), ("azworkspace-databases-exists", Some("shop")));
}

#[test]
fn the_list_is_capped() {
    let limits = Limits { databases: 2, ..Limits::default() };
    let mut ws = sample();
    let (owner, _) = people(&ws);
    for name in ["one", "two"] {
        assert!(ws.add_database(&ctx(&owner, &limits), name, "mysql://db.example.net/shop").is_ok());
    }
    let full = ws.add_database(&ctx(&owner, &limits), "three", "mysql://db.example.net/shop").expect_err("full");
    assert_eq!((full.key.as_str(), full.get("max")), ("azworkspace-databases-limit", Some("2")));
    assert_eq!(ws.databases.list.len(), 2);
}

#[test]
fn only_who_looks_after_the_servers_changes_the_databases() {
    let limits = Limits::default();
    let mut ws = sample();
    let (owner, member) = people(&ws);
    assert_eq!(key(ws.add_database(&ctx(&member, &limits), "shop", "postgres://db.example.net/shop")), "azworkspace-databases-not-allowed");
    assert_eq!(key(ws.add_database(&ctx("nobody@example.net", &limits), "shop", "postgres://db.example.net/shop")), "azworkspace-model-unknown");
    let id = ws.add_database(&ctx(&owner, &limits), "shop", "postgres://db.example.net/shop").expect("added").id;
    assert_eq!(key(ws.remove_database(&ctx(&member, &limits), &id)), "azworkspace-databases-not-allowed");
    assert_eq!(ws.databases.list.len(), 1);
}

#[test]
fn a_removed_database_is_gone_and_its_id_is_not_handed_out_again() {
    let limits = Limits::default();
    let mut ws = sample();
    let (owner, _) = people(&ws);
    let id = ws.add_database(&ctx(&owner, &limits), "shop", "postgres://db.example.net/shop").expect("added").id;
    assert_eq!(key(ws.remove_database(&ctx(&owner, &limits), "db-9")), "azworkspace-model-unknown");
    let removed = ws.remove_database(&ctx(&owner, &limits), &id).expect("removed");
    assert_eq!(removed.name, "shop");
    assert!(ws.databases.list.is_empty() && !ws.databases.is_empty(), "the counter is kept");
    let next = ws.add_database(&ctx(&owner, &limits), "shop", "postgres://db.example.net/shop").expect("added");
    assert_eq!(next.id, "db-1");
}

#[test]
fn a_workspace_without_databases_saves_no_section_and_an_old_file_reads() {
    let ws = sample();
    let saved = serde_json::to_value(&ws).expect("json");
    assert!(saved.get("databases").is_none());
    let read: Workspace = serde_json::from_value(saved).expect("an old file");
    assert!(read.databases.is_empty());
    let limits = Limits::default();
    let mut with = sample();
    let (owner, _) = people(&with);
    assert!(with.add_database(&ctx(&owner, &limits), "shop", "postgres://db.example.net/shop").is_ok());
    let saved = serde_json::to_value(&with).expect("json");
    let read: Workspace = serde_json::from_value(saved).expect("the file");
    assert_eq!(read.databases, with.databases);
}

#[test]
fn a_loaded_list_loses_repeats_passwords_and_what_is_over_the_cap() {
    let limits = Limits { databases: 2, ..Limits::default() };
    let mut ws = sample();
    let entry = |id: &str, name: &str, address: &str| Database {
        id: id.to_string(),
        name: name.to_string(),
        engine: Engine::Postgres,
        address: address.to_string(),
        secret_name: None,
        bindings: Vec::new(),
    };
    ws.databases.list = vec![
        entry("db-0", "shop", "postgres://db.example.net/shop"),
        entry("db-0", "shop again", "postgres://db.example.net/shop2"),
        entry("db-1", "leaky", "postgres://shop:hunter2@db.example.net/shop"),
        entry("db-2", "wrong engine", "mysql://db.example.net/shop"),
        entry("db-3", " padded ", "postgres://db.example.net/shop"),
        entry("db-4", "notes", "postgres://db.example.net/notes"),
        entry("db-5", "over the cap", "postgres://db.example.net/more"),
    ];
    assert_eq!(ws.heal_databases(&limits), 5);
    let kept: Vec<&str> = ws.databases.list.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(kept, ["shop", "notes"]);
    assert_eq!(ws.heal_databases(&limits), 0);
}

#[test]
fn secret_names_aliases_and_hosts_are_validated() {
    assert!(valid_secret_name("SHOP_DB_PASS"));
    assert!(valid_secret_name("shop-db.pass1"));
    assert!(!valid_secret_name(""));
    assert!(!valid_secret_name("-flag"));
    assert!(!valid_secret_name("has space"));
    assert!(!valid_secret_name("a/b"));
    assert!(!valid_secret_name(&"a".repeat(SECRET_NAME_MAX + 1)));

    assert!(valid_alias("main"));
    assert!(valid_alias("wp_ro-1"));
    assert!(!valid_alias(""));
    assert!(!valid_alias("-main"));
    assert!(!valid_alias("a.b"));
    assert!(!valid_alias(&"a".repeat(ALIAS_MAX + 1)));

    assert!(valid_site_host("wp.azlin.io"));
    assert!(valid_site_host("app-1.example.com"));
    assert!(!valid_site_host(""));
    assert!(!valid_site_host("localhost"));
    assert!(!valid_site_host("-bad.example.com"));
    assert!(!valid_site_host("bad-.example.com"));
    assert!(!valid_site_host("https://wp.azlin.io"));
}

#[test]
fn a_database_stores_only_a_secret_name_and_bindings_are_managed_and_cleaned_up() {
    let limits = Limits::default();
    let mut ws = sample();
    let (owner, member) = people(&ws);
    let added = ws
        .add_database_with_secret(&ctx(&owner, &limits), "shop", "postgres://db.example.net/shop", Some("SHOP_DB_PASS"))
        .expect("added");
    assert_eq!(ws.database(&added.id).and_then(|d| d.secret_name.as_deref()), Some("SHOP_DB_PASS"));

    assert_eq!(
        key(ws.add_database_with_secret(&ctx(&owner, &limits), "bad", "postgres://db.example.net/bad", Some("--flag"))),
        "azworkspace-databases-secret-name-invalid"
    );
    assert_eq!(key(ws.bind_site(&ctx(&member, &limits), &added.id, "wp.azlin.io", "main", DbAccess::ReadOnly)), "azworkspace-databases-not-allowed");
    assert_eq!(key(ws.bind_site(&ctx(&owner, &limits), &added.id, "localhost", "main", DbAccess::ReadOnly)), "azworkspace-databases-bind-host-invalid");
    assert_eq!(key(ws.bind_site(&ctx(&owner, &limits), &added.id, "wp.azlin.io", "-bad", DbAccess::ReadOnly)), "azworkspace-databases-alias-invalid");

    assert!(!ws.has_database("wp.azlin.io"));
    let bound = ws.bind_site(&ctx(&owner, &limits), &added.id, "WP.Azlin.io", "main", DbAccess::ReadWrite).expect("bound");
    assert!(ws.has_database("wp.azlin.io") && !ws.has_database("azlin.io"), "a preview of it uses the live database");
    assert_eq!(bound, SiteBinding { host: "wp.azlin.io".to_string(), alias: "main".to_string(), access: DbAccess::ReadWrite });
    // Another access, or another database, is a change of the one that the site has.
    ws.bind_site(&ctx(&owner, &limits), &added.id, "wp.azlin.io", "MAIN", DbAccess::ReadOnly).expect("changed");
    assert_eq!(ws.database(&added.id).unwrap().bindings, [SiteBinding { host: "wp.azlin.io".to_string(), alias: "MAIN".to_string(), access: DbAccess::ReadOnly }]);

    let second = ws.add_database(&ctx(&owner, &limits), "analytics", "libsql://an.example.net").expect("second");
    ws.bind_site(&ctx(&owner, &limits), &second.id, "wp.azlin.io", "main", DbAccess::ReadOnly).expect("moved");
    assert_eq!((ws.database(&added.id).unwrap().bindings.len(), ws.database(&second.id).unwrap().bindings.len()), (0, 1));
    ws.bind_site(&ctx(&owner, &limits), &added.id, "wp.azlin.io", "main", DbAccess::ReadWrite).expect("moved back");

    ws.set_database_secret_name(&ctx(&owner, &limits), &second.id, Some("AN_TOKEN")).expect("set");
    assert_eq!(ws.database(&second.id).and_then(|d| d.secret_name.as_deref()), Some("AN_TOKEN"));

    let saved = serde_json::to_value(&ws).expect("json");
    let roundtrip: Workspace = serde_json::from_value(saved).expect("read");
    assert_eq!(roundtrip.databases, ws.databases);

    let removed_binding = ws.unbind_site(&ctx(&owner, &limits), &added.id, "wp.azlin.io", "main").expect("unbound");
    assert_eq!(removed_binding.alias, "main");
    assert!(ws.database(&added.id).is_some_and(|d| d.bindings.is_empty()));

    ws.bind_site(&ctx(&owner, &limits), &added.id, "wp.azlin.io", "main", DbAccess::ReadOnly).expect("rebound");
    let removed_db = ws.remove_database(&ctx(&owner, &limits), &added.id).expect("removed");
    assert_eq!(removed_db.bindings.len(), 1);
    assert!(ws.database(&added.id).is_none());
}

#[test]
fn old_database_json_without_secret_name_or_bindings_reads_and_heal_cleans_bad_entries() {
    let old = serde_json::json!({
        "id": "db-0",
        "name": "legacy",
        "engine": "Postgres",
        "address": "postgres://db.example.net/legacy"
    });
    let parsed: Database = serde_json::from_value(old).expect("old database");
    assert_eq!(parsed.secret_name, None);
    assert!(parsed.bindings.is_empty());
    let serialized = serde_json::to_value(&parsed).expect("json");
    assert!(serialized.get("secret_name").is_none());
    assert!(serialized.get("bindings").is_none());

    let limits = Limits::default();
    let mut ws = sample();
    ws.databases.list = vec![
        Database {
            id: "db-0".to_string(),
            name: "shop".to_string(),
            engine: Engine::Postgres,
            address: "postgres://db.example.net/shop".to_string(),
            secret_name: Some("--bad".to_string()),
            bindings: vec![
                SiteBinding { host: "wp.azlin.io".to_string(), alias: "main".to_string(), access: DbAccess::ReadOnly },
                SiteBinding { host: "wp.azlin.io".to_string(), alias: "MAIN".to_string(), access: DbAccess::ReadWrite },
                SiteBinding { host: "bad".to_string(), alias: "x".to_string(), access: DbAccess::ReadOnly },
            ],
        },
        Database {
            id: "db-1".to_string(),
            name: "other".to_string(),
            engine: Engine::MySql,
            address: "mysql://db.example.net/other".to_string(),
            secret_name: Some("VALID_KEY".to_string()),
            bindings: vec![
                SiteBinding { host: "wp.azlin.io".to_string(), alias: "main".to_string(), access: DbAccess::ReadOnly },
            ],
        },
    ];
    assert_eq!(ws.heal_databases(&limits), 0);
    assert_eq!(ws.databases.list[0].secret_name, None);
    assert_eq!(ws.databases.list[0].bindings.len(), 1);
    assert_eq!(ws.databases.list[1].secret_name.as_deref(), Some("VALID_KEY"));
    assert!(ws.databases.list[1].bindings.is_empty());
}

#[test]
fn engine_and_access_cli_names_match_azproxy_contract() {
    assert_eq!((Engine::Postgres.cli_name(), Engine::MySql.cli_name(), Engine::LibSql.cli_name()), ("postgres", "mysql", "libsql"));
    assert_eq!((DbAccess::ReadOnly.cli_name(), DbAccess::ReadWrite.cli_name()), ("ro", "rw"));
    assert_eq!(DbAccess::parse_cli("RO"), Some(DbAccess::ReadOnly));
    assert_eq!(DbAccess::parse_cli("rw"), Some(DbAccess::ReadWrite));
    assert_eq!(DbAccess::parse_cli("admin"), None);
}

#[test]
fn a_connection_string_gives_its_address_and_its_password_apart() {
    let split = |text: &str| split_password(text).map(|(address, password)| (address, password.expose().to_string()));
    let made = |address: &str, password: &str| Some((address.to_string(), password.to_string()));
    assert_eq!(
        split(" mysql://abc123.root:Ge%40heim@gateway01.eu.example.com:4000/wp?sslaccept=strict "),
        made("mysql://abc123.root@gateway01.eu.example.com:4000/wp?sslaccept=strict", "Ge@heim")
    );
    assert_eq!(split("mysql://wp:a@b@db.example.org/wp"), made("mysql://wp@db.example.org/wp", "a@b"));
    assert_eq!(split("mysql://wp:100%@db.example.org/wp"), made("mysql://wp@db.example.org/wp", "100%"));
    for whole in ["mysql://wp@db.example.org:3306/wp", "mysql://db.example.org/wp?a=b:c@d", "db.example.org", "mysql://wp:half"] {
        assert_eq!(split(whole), None, "{whole}");
    }
}
