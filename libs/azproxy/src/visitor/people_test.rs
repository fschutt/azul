use std::sync::Arc;

use super::*;
use crate::visitor::testbed::{person, Database, PHPASS};

fn table() -> UserTable {
    UserTable { table: "users".to_string(), id: "id".to_string(), login: "login".to_string(), login2: Some("email".to_string()), hash: "hash".to_string(), kinds: vec!["phpass".to_string()], email_link: None, claims: BTreeMap::from([("user.email".to_string(), "email".to_string())]) }
}

fn people(database: &Arc<Database>, table: UserTable) -> People {
    let database = Arc::clone(database);
    People::new(table, Arc::new(move || Ok(Arc::clone(&database) as Arc<dyn SqlBackend>)))
}

#[test]
fn two_rows_for_one_login_sign_nobody_in_and_a_name_wins_over_an_address() {
    let database = Arc::new(Database::default());
    *database.rows.lock().unwrap() = vec![person(1, "anna", "a@example.org", PHPASS, ""), person(2, "anna", "b@example.org", PHPASS, ""), person(3, "a@example.org", "c@example.org", PHPASS, "")];
    let people = people(&database, table());
    assert!(people.find("anna", 1).unwrap().is_none());
    assert_eq!(people.find("a@example.org", 1).unwrap().unwrap().id, BindValue::Int(3));
    assert_eq!(people.find("b@example.org", 1).unwrap().unwrap().id, BindValue::Int(2));
}

#[test]
fn an_account_that_is_not_there_costs_the_statements_and_the_hash_of_one_that_is() {
    let database = Arc::new(Database::default());
    *database.rows.lock().unwrap() = vec![person(1, "anna", "a@example.org", PHPASS, "")];
    let people = people(&database, table());
    let mut counts = Vec::new();
    for login in ["anna", "a@example.org", "nobody"] {
        database.asked.lock().unwrap().clear();
        let row = people.find(login, 1).unwrap();
        counts.push(database.asked.lock().unwrap().len());
        assert_eq!(people.matches(row.as_ref(), "x", 1), Ok(false));
    }
    assert_eq!(counts, [2, 2, 2]);
    assert_eq!(people.sample.lock().unwrap().as_ref().map(|hash| hash.to_string()), Some(PHPASS.to_string()));
    let row = people.find("anna", 1).unwrap();
    assert_eq!(people.matches(row.as_ref(), "test12345", 1), Ok(true));
}

#[test]
fn every_wrong_answer_takes_as_long_as_the_longest_of_the_last_ones() {
    let people = people(&Arc::new(Database::default()), table());
    let ms = Duration::from_millis;
    assert_eq!(people.pace(ms(200)), ms(0));
    let waits = people.pace(ms(2));
    assert!(waits > ms(190) && waits < ms(200), "{waits:?}");
    assert_eq!(people.pace(ms(60_000)), ms(0));
    assert!(people.pace(ms(0)) <= MOST_PACE);
}

#[test]
fn a_claim_that_is_empty_or_too_long_is_left_out() {
    let database = Arc::new(Database::default());
    for (email, there) in [(BindValue::Null, false), (BindValue::Text("x".repeat(MAX_CLAIM_BYTES + 1)), false), (BindValue::Text(String::new()), false), (BindValue::Text("a@b.de".to_string()), true), (BindValue::Int(5), true)] {
        let mut row = person(1, "anna", "", PHPASS, "");
        row.insert("email", email);
        *database.rows.lock().unwrap() = vec![row];
        let found = people(&database, table()).find("anna", 1).unwrap().unwrap();
        assert_eq!(found.claims.contains_key("user.email"), there);
    }
}

#[test]
fn a_table_with_another_kind_of_hash_is_said_by_the_check() {
    let database = Arc::new(Database::default());
    let probe = || people(&database, table()).probe(1);
    assert_eq!(probe(), Ok(()));
    *database.rows.lock().unwrap() = vec![person(1, "anna", "", "5f4dcc3b5aa765d61d8327deb882cf99", "")];
    assert!(probe().unwrap_err().contains("another kind"));
    *database.down.lock().unwrap() = true;
    assert!(probe().is_err());
}

#[test]
fn a_password_is_read_where_the_app_writes_it() {
    use topology::config::{Kind, Node, Role, Topology};
    let dir = azul_storage::testing::TempDir::new("azproxy-people");
    let proxy = Store::new(dir.path());
    let site = proxy.ensure_site("site.example.org").unwrap();
    for name in ["DB_PASSWORD", "DB_OTHER"] {
        relay_store::secret_write(&dir.path().join("secrets"), "site.example.org", name, name.as_bytes()).unwrap();
    }
    assert!(matches!(database_of(&site), Err(RelayError::BadConfig(why)) if why.contains("bind one first")));
    let one = relay_store::RelayConfig { site: "site.example.org".to_string(), engine: BackendKind::MySql, address: Some("mysql://shop@db0:3306/shop".to_string()), secret_name: "DB_PASSWORD".to_string(), ..relay_store::RelayConfig::default() };
    relay_store::save_config(&site.relay_dir(), &one).unwrap();
    let chosen = |site: &Store| match database_of(site).unwrap() {
        BackendConfig::MySql { host, password, .. } => (host, password.to_string()),
        other => panic!("{other:?}"),
    };
    assert_eq!(chosen(&site), ("db0".to_string(), "DB_PASSWORD".to_string()));
    // Several servers: the replica is first in the file, and it may be behind.
    let replica = Node { role: Role::Replica, ..Node::new("db2", "mysql://shop@db2:3306/shop", "DB_PASSWORD") };
    let topology = Topology { kind: Kind::Replicas, epoch: 1, nodes: vec![replica, Node::new("db1", "mysql://shop@db1:3306/shop", "DB_OTHER")], ..Topology::default() };
    topology.save(&site.relay_dir()).unwrap();
    assert_eq!(chosen(&site), ("db1".to_string(), "DB_OTHER".to_string()));
    std::fs::write(site.relay_dir().join("config.toml"), "who_may_write = \"somebody\"\n").unwrap();
    assert!(matches!(database_of(&site), Err(RelayError::BadConfig(why)) if why.contains("cannot be read")));
}
