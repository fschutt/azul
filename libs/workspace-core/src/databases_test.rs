use super::*;
use crate::admin_model::sample;

const TODAY: u32 = 20_833;

/// The owner of the sample workspace, and a member who may not look after the servers.
fn people(ws: &Workspace) -> (String, String) {
    let address = |at: usize| ws.people.get(at).map(|p| p.address()).unwrap_or_default();
    (address(0), address(1))
}

fn ctx<'a>(actor: &'a str, limits: &'a Limits) -> PagesCtx<'a> {
    PagesCtx { actor, today: TODAY, limits }
}

/// Adds a database with the certificate check of the server.
fn add(ws: &mut Workspace, c: &PagesCtx<'_>, name: &str, address: &str) -> Outcome<Id> {
    ws.put_database(c, None, name, address, DbTls::System)
}

/// The website `host` on the servers of the network `main`.
fn site(host: &str) -> SiteOn {
    SiteOn { host: host.to_string(), to: vec![Serve::Network("main".to_string())] }
}

fn key<T: std::fmt::Debug>(result: Outcome<T>) -> String {
    result.expect_err("a refusal").key
}

#[test]
fn a_database_is_saved_with_its_name_its_engine_and_its_address() {
    let limits = Limits::default();
    let mut ws = sample();
    let (owner, _) = people(&ws);
    let id = add(&mut ws, &ctx(&owner, &limits), "  shop  ", " mysql://shop@db.example.net:3306/shop ").expect("added");
    assert_eq!(id, "db-0");
    let database = ws.database(&id).expect("the database");
    assert_eq!((database.name.as_str(), database.engine, database.host()), ("shop", Engine::MySql, "db.example.net:3306"));
    assert_eq!((database.address.as_str(), database.secret()), ("mysql://shop@db.example.net:3306/shop", PASSWORD_SECRET));
    let second = add(&mut ws, &ctx(&owner, &limits), "notes", "libsql://notes-example.turso.io").expect("added");
    assert_eq!(ws.database(&second).map(|d| (d.id.as_str(), d.engine, d.host())), Some(("db-1", Engine::LibSql, "notes-example.turso.io")));
    // the same one again, changed: its own name is no other one
    let ca = DbTls::Ca("-----BEGIN CERTIFICATE-----\nAA==\n-----END CERTIFICATE-----".to_string());
    assert_eq!(ws.put_database(&ctx(&owner, &limits), Some(&id), "Shop", "mysql://shop@db2.example.net/shop", ca.clone()).expect("changed"), id);
    assert_eq!(ws.database(&id).map(|d| (d.name.as_str(), d.host(), d.tls.clone())), Some(("Shop", "db2.example.net", ca)));
    assert_eq!(key(ws.put_database(&ctx(&owner, &limits), Some(&id), "notes", "mysql://a@b.example.net/c", DbTls::System)), "azworkspace-databases-exists");
    assert_eq!(ws.databases.list.len(), 2);
}

/// Row 12 of the review: what the form reads is what the relay of a server takes (`azproxy::relay::backend::DbAddress::parse`; the
/// other half of this test stands in the app, which has both).
#[test]
fn the_form_takes_a_host_and_its_fields_or_the_url_of_a_provider() {
    let read = |engine: Engine, address: &str, database: &str, user: &str| {
        read_form(&DbTyped { engine, address, database, user }, 512).map(|read| (read.engine, read.address, read.password.map(|p| p.to_string())))
    };
    let mysql = |address: &str, password: Option<&str>| Ok((Engine::MySql, address.to_string(), password.map(str::to_string)));
    assert_eq!(read(Engine::MySql, " db.example.net ", "blog", "blog"), mysql("mysql://blog@db.example.net/blog", None));
    assert_eq!(read(Engine::MySql, "db.example.net:3307", "my blog", "a@b"), mysql("mysql://a%40b@db.example.net:3307/my%20blog", None));
    // a whole URL: its parts win, its password is taken out, its options are dropped
    let url = "mysql://avnadmin:p%40ss%2Fword@db.example.net:13306/defaultdb?ssl-mode=REQUIRED";
    assert_eq!(read(Engine::LibSql, url, "other", "other"), mysql("mysql://avnadmin@db.example.net:13306/defaultdb", Some("p@ss/word")));
    assert_eq!(read(Engine::MySql, "mariadb://shop@db.example.net", "shop", ""), mysql("mysql://shop@db.example.net/shop", None));
    let turso = |password: Option<&str>| Ok((Engine::LibSql, "libsql://shop-example.turso.io".to_string(), password.map(str::to_string)));
    assert_eq!(read(Engine::MySql, "libsql://shop-example.turso.io", "", ""), turso(None));
    assert_eq!(read(Engine::MySql, "libsql://shop-example.turso.io?authToken=abc", "", ""), turso(Some("abc")));
    assert_eq!(read(Engine::LibSql, "https://shop-example.turso.io/", "", ""), turso(None));
    assert_eq!(read(Engine::MySql, " ", "b", "u").map_err(|w| w.key), Err("azworkspace-databases-address-empty".to_string()));
    assert_eq!(read(Engine::MySql, "db.example.net", "", "u").map_err(|w| w.key), Err("azworkspace-databases-database-empty".to_string()));
    assert_eq!(read(Engine::MySql, "db.example.net", "b", "").map_err(|w| w.key), Err("azworkspace-databases-user-empty".to_string()));
    for wrong in ["postgres://db.example.net/shop", "https://db.example.net/shop", "mysql://", "mysql://u@/b", "db example", "mysql://u%4@h/b", "d\u{e4}tenbank.example"] {
        assert_eq!(read(Engine::MySql, wrong, "b", "u").map_err(|w| w.key), Err("azworkspace-databases-address-invalid".to_string()), "{wrong}");
    }
}

#[test]
fn a_saved_address_fills_the_form_again() {
    let parts = |host: &str, database: &str, user: &str| (host.to_string(), database.to_string(), user.to_string());
    assert_eq!(form_of("mysql://a%40b@db.example.net:3307/my%20blog"), parts("db.example.net:3307", "my blog", "a@b"));
    assert_eq!(form_of("libsql://shop-example.turso.io"), parts("shop-example.turso.io", "", ""));
}

#[test]
fn the_certificate_of_an_authority_is_a_certificate_and_no_key() {
    let pem = "-----BEGIN CERTIFICATE-----\nAA==\n-----END CERTIFICATE-----\n";
    assert_eq!(read_ca(pem.as_bytes()).as_deref(), Ok(pem.trim()));
    let with_key = format!("{pem}-----BEGIN PRIVATE KEY-----\nAA==\n-----END PRIVATE KEY-----\n");
    let long = format!("{pem}{}", "x".repeat(CA_MAX));
    for wrong in ["", "hello", with_key.as_str(), long.as_str()] {
        assert_eq!(key(read_ca(wrong.as_bytes())), "azworkspace-databases-ca-invalid");
    }
    assert!(read_ca(&[0xFF, 0xFE]).is_err());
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
        assert_eq!(key(add(&mut ws, &ctx(&owner, &limits), "shop", address)), "azworkspace-databases-address-secret", "{address}");
    }
    assert!(ws.databases.is_empty());
    // a user without a password is no secret
    assert!(add(&mut ws, &ctx(&owner, &limits), "shop", "mysql://shop@db.example.net/shop").is_ok());
    assert_eq!(ws.database("db-0").map(Database::host), Some("db.example.net"));
}

#[test]
fn an_address_that_is_none_is_refused_with_words() {
    let limits = Limits::default();
    let mut ws = sample();
    let (owner, _) = people(&ws);
    assert_eq!(key(add(&mut ws, &ctx(&owner, &limits), "shop", "   ")), "azworkspace-databases-address-empty");
    let long = format!("postgres://db.example.net/{}", "a".repeat(limits.database_address_chars));
    for address in ["db.example.net", "postgres://db.example.net/shop", "https://db.example.net/shop", "postgres://", "postgres:///shop", "postgres://db.example.net/my shop", "postgres://d\u{e4}tenbank.example/shop", long.as_str()] {
        assert_eq!(key(add(&mut ws, &ctx(&owner, &limits), "shop", address)), "azworkspace-databases-address-invalid", "{address}");
    }
    assert!(ws.databases.is_empty());
}

#[test]
fn a_name_is_asked_for_capped_and_taken_once() {
    let limits = Limits::default();
    let mut ws = sample();
    let (owner, _) = people(&ws);
    let address = "mysql://shop@db.example.net/shop";
    assert_eq!(key(add(&mut ws, &ctx(&owner, &limits), " \n ", address)), "azworkspace-databases-name-empty");
    let long = "n".repeat(DATABASE_NAME_MAX + 1);
    let refused = add(&mut ws, &ctx(&owner, &limits), &long, address).expect_err("too long");
    assert_eq!((refused.key.as_str(), refused.get("max")), ("azworkspace-databases-name-long", Some("40")));
    assert!(add(&mut ws, &ctx(&owner, &limits), &"n".repeat(DATABASE_NAME_MAX), address).is_ok());
    assert!(add(&mut ws, &ctx(&owner, &limits), "Shop", address).is_ok());
    let again = add(&mut ws, &ctx(&owner, &limits), "shop", address).expect_err("taken");
    assert_eq!((again.key.as_str(), again.get("name")), ("azworkspace-databases-exists", Some("shop")));
}

#[test]
fn the_list_is_capped() {
    let limits = Limits { databases: 2, ..Limits::default() };
    let mut ws = sample();
    let (owner, _) = people(&ws);
    for name in ["one", "two"] {
        assert!(add(&mut ws, &ctx(&owner, &limits), name, "mysql://db.example.net/shop").is_ok());
    }
    let full = add(&mut ws, &ctx(&owner, &limits), "three", "mysql://db.example.net/shop").expect_err("full");
    assert_eq!((full.key.as_str(), full.get("max")), ("azworkspace-databases-limit", Some("2")));
    assert_eq!(ws.databases.list.len(), 2);
}

#[test]
fn only_who_looks_after_the_servers_changes_the_databases() {
    let limits = Limits::default();
    let mut ws = sample();
    let (owner, member) = people(&ws);
    assert_eq!(key(add(&mut ws, &ctx(&member, &limits), "shop", "mysql://shop@db.example.net/shop")), "azworkspace-databases-not-allowed");
    assert_eq!(key(add(&mut ws, &ctx("nobody@example.net", &limits), "shop", "mysql://shop@db.example.net/shop")), "azworkspace-model-unknown");
    let id = add(&mut ws, &ctx(&owner, &limits), "shop", "mysql://shop@db.example.net/shop").expect("added");
    assert_eq!(key(ws.remove_database(&ctx(&member, &limits), &id)), "azworkspace-databases-not-allowed");
    assert_eq!(ws.databases.list.len(), 1);
}

#[test]
fn a_removed_database_is_gone_and_its_id_is_not_handed_out_again() {
    let limits = Limits::default();
    let mut ws = sample();
    let (owner, _) = people(&ws);
    let id = add(&mut ws, &ctx(&owner, &limits), "shop", "mysql://shop@db.example.net/shop").expect("added");
    assert_eq!(key(ws.remove_database(&ctx(&owner, &limits), "db-9")), "azworkspace-model-unknown");
    let removed = ws.remove_database(&ctx(&owner, &limits), &id).expect("removed");
    assert_eq!(removed.name, "shop");
    assert!(ws.databases.list.is_empty() && !ws.databases.is_empty(), "the counter is kept");
    let next = add(&mut ws, &ctx(&owner, &limits), "shop", "mysql://shop@db.example.net/shop").expect("added");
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
    assert!(add(&mut with, &ctx(&owner, &limits), "shop", "mysql://shop@db.example.net/shop").is_ok());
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
        tls: DbTls::System,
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
fn a_website_uses_one_database_and_leaves_the_list_when_every_server_forgot_it() {
    let limits = Limits::default();
    let mut ws = sample();
    let (owner, member) = people(&ws);
    let (o, m) = (ctx(&owner, &limits), ctx(&member, &limits));
    let shop = add(&mut ws, &o, "shop", "mysql://shop@db.example.net/shop").expect("added");
    let notes = add(&mut ws, &o, "notes", "libsql://notes.example.net").expect("added");
    assert_eq!(key(ws.bind_site(&m, &shop, &site("wp.example.org"), DbAccess::ReadOnly, Vec::new())), "azworkspace-databases-not-allowed");
    assert_eq!(key(ws.bind_site(&o, &shop, &site("localhost"), DbAccess::ReadOnly, Vec::new())), "azworkspace-databases-bind-host-invalid");
    ws.bind_site(&o, &shop, &site("WP.example.org"), DbAccess::ReadOnly, vec!["vps2".to_string()]).expect("bound");
    // the second try changes the row and adds none
    ws.bind_site(&o, &shop, &site("wp.example.org"), DbAccess::ReadWrite, Vec::new()).expect("bound again");
    let binding = SiteBinding { host: "wp.example.org".to_string(), alias: MAIN.to_string(), access: DbAccess::ReadWrite, on: vec![Serve::Network("main".to_string())], missed: Vec::new() };
    assert_eq!(ws.database(&shop).map(|d| d.bindings.clone()), Some(vec![binding]));
    let taken = ws.check_binding(&o, Some(&notes), "wp.example.org").expect_err("one database for each website");
    assert_eq!((taken.key.as_str(), taken.get("name")), ("azworkspace-databases-bind-exists", Some("shop")));

    let saved = serde_json::to_value(&ws).expect("json");
    let read: Workspace = serde_json::from_value(saved).expect("the file");
    assert_eq!(read.databases, ws.databases);

    // a server that did not answer keeps the row, with its name
    ws.unbind_site(&o, &shop, "wp.example.org", vec!["vps1".to_string()]).expect("noted");
    assert_eq!(ws.database(&shop).map(|d| d.bindings[0].missed.clone()), Some(vec!["vps1".to_string()]));
    ws.unbind_site(&o, &shop, "wp.example.org", Vec::new()).expect("gone");
    assert!(ws.database(&shop).is_some_and(|d| d.bindings.is_empty()));
    assert_eq!(key(ws.unbind_site(&o, &shop, "wp.example.org", Vec::new())), "azworkspace-model-unknown");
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
            tls: DbTls::Ca("no certificate".to_string()),
            bindings: vec![
                SiteBinding { host: "wp.azlin.io".to_string(), alias: "main".to_string(), access: DbAccess::ReadOnly, on: Vec::new(), missed: Vec::new() },
                SiteBinding { host: "wp.azlin.io".to_string(), alias: "MAIN".to_string(), access: DbAccess::ReadWrite, on: Vec::new(), missed: Vec::new() },
                SiteBinding { host: "bad".to_string(), alias: "x".to_string(), access: DbAccess::ReadOnly, on: Vec::new(), missed: Vec::new() },
            ],
        },
        Database {
            id: "db-1".to_string(),
            name: "other".to_string(),
            engine: Engine::MySql,
            address: "mysql://db.example.net/other".to_string(),
            secret_name: Some("VALID_KEY".to_string()),
            tls: DbTls::System,
            bindings: vec![
                SiteBinding { host: "wp.azlin.io".to_string(), alias: "main".to_string(), access: DbAccess::ReadOnly, on: Vec::new(), missed: Vec::new() },
            ],
        },
    ];
    assert_eq!(ws.heal_databases(&limits), 0);
    assert_eq!((ws.databases.list[0].secret_name.clone(), ws.databases.list[0].tls.clone()), (None, DbTls::System));
    assert_eq!(ws.databases.list[0].bindings.len(), 1);
    assert_eq!(ws.databases.list[1].secret_name.as_deref(), Some("VALID_KEY"));
    assert!(ws.databases.list[1].bindings.is_empty());
}

#[test]
fn a_website_is_served_by_the_networks_of_its_page_or_by_its_own_servers() {
    let ws = crate::networks_sample::sample_with_networks();
    let sites = ws.sites_for_databases();
    assert!(!sites.is_empty());
    for host in &sites {
        let site = ws.site_on(&host.to_ascii_uppercase()).expect("the host in any case");
        assert_eq!(&site.host, host);
        let page = ws.pages.list.iter().find(|page| page.address.eq_ignore_ascii_case(host)).expect("its page");
        let networks: Vec<Serve> = page.networks.iter().filter_map(|id| ws.network(id)).map(|network| Serve::Network(network.name.clone())).collect();
        assert_eq!(site.to.iter().all(|serve| matches!(serve, Serve::Network(_))), !networks.is_empty());
        assert!(!site.to.is_empty() && (networks.is_empty() || site.to == networks));
    }
    assert_eq!(ws.site_on("nothing.example.org"), None);
}
