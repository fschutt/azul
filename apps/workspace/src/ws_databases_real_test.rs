use std::sync::Arc;

use azul_storage::{
    keyring::{CountingKeyring, KeyringStore},
    testing::TempDir,
};
use azworkspace_core::{
    connect::NO_OWNER_KEY,
    databases::{DbAccess, Engine},
    databases_backend::{AuditFormat, BindPlan, DatabasesBackend, DatabasesError, SiteNeed, StatementState},
    secret_stores::Zeroizing,
    stalwart_plan::Secret,
};

use super::{all_of, Found, answer_of, delivery_of, first_of, map_error, needs_in, on_server, parse_audit, parse_audit_verify, parse_statements, serving, worst_of, AzproxyDatabases};
use crate::ws_connect_real::{AzproxyConnect, Ran};

fn ran(status: i32, out: &str, why: &str) -> Ran {
    Ran { status, rows: Vec::new(), out: Zeroizing::new(out.as_bytes().to_vec()), why: why.to_string() }
}

fn bench(name: &str) -> (TempDir, Arc<CountingKeyring>, AzproxyDatabases) {
    let dir = TempDir::new(name);
    let home = dir.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let keyring = Arc::new(CountingKeyring::new());
    let store: Arc<dyn KeyringStore> = keyring.clone();
    let azproxy = AzproxyConnect::at(home, dir.path().join("ssh"), Some(store));
    (dir, keyring, AzproxyDatabases::new(azproxy))
}

#[test]
fn exit_codes_and_owner_key_errors_map_cleanly() {
    assert_eq!(map_error(&ran(75, "", "connection refused")), DatabasesError::Unreachable);
    match map_error(&ran(1, "", "no owner key in keyring")) {
        DatabasesError::Refused(words) => assert_eq!(words.key, NO_OWNER_KEY),
        other => panic!("{other:?}"),
    }
    assert_eq!(map_error(&ran(64, "", "bad argument")), DatabasesError::Failed("bad argument".to_string()));
}

const HOST: &str = "wp.azlin.io";

/// What `azproxy relay ... --json --proxy NAME` prints for its one server.
fn answer(name: &str, answer: &str) -> (String, Result<serde_json::Value, DatabasesError>) {
    (name.to_string(), answer_of(&ran(0, &format!(r#"[{{"proxy":"{name}","answer":{answer},"error":null}}]"#), "")))
}

fn failed(name: &str, status: i32, error: &str) -> (String, Result<serde_json::Value, DatabasesError>) {
    (name.to_string(), answer_of(&ran(status, &format!(r#"[{{"proxy":"{name}","answer":null,"error":"{error}"}}]"#), "exit")))
}

/// The commands of the relay run on a server, and refuse a call that names none: "say which server: --proxy NAME or --network NAME".
#[test]
fn every_command_names_its_server_and_asks_for_json() {
    let plan = BindPlan { host: HOST.to_string(), alias: "main".to_string(), engine: Engine::MySql, url: "mysql://wp@db.example.net/wp".to_string(), access: DbAccess::ReadWrite, secret_name: None };
    for args in [plan.args(), BindPlan::set_secret_args(HOST, "DB_URL"), BindPlan::unbind_args(HOST), BindPlan::check_args(HOST, "main"), BindPlan::statements_args(HOST), BindPlan::approve_args(HOST, "s1"), BindPlan::disable_args(HOST, "s1"), BindPlan::audit_args(HOST, 5), BindPlan::audit_verify_args(HOST)] {
        let words = on_server(&args, "web1");
        assert_eq!(words[words.len() - 2..], ["--proxy".to_string(), "web1".to_string()], "{words:?}");
        assert_eq!(words.iter().filter(|word| *word == "--json").count(), 1, "{words:?}");
    }
    let export = on_server(&BindPlan::audit_export_args(HOST, AuditFormat::Csv), "web1");
    assert!(!export.contains(&"--json".to_string()) && export.ends_with(&["--proxy".to_string(), "web1".to_string()]), "{export:?}");
}

#[test]
fn the_servers_of_a_website_are_read_from_the_site_list() {
    let row = |name: &str, reachable: bool, host: &str| format!(r#"{{"name":"{name}","reachable":{reachable},"sites":[{{"host":"{host}"}}]}}"#);
    let list = |rows: &[String]| format!(r#"{{"proxies":[{}],"sites":[]}}"#, rows.join(",")).into_bytes();
    let names = |names: &[&str]| Some(names.iter().map(ToString::to_string).collect::<Vec<_>>());
    assert_eq!(serving(&list(&[row("web1", true, HOST), row("web2", true, HOST), row("web3", true, "other.test")]), HOST, "main"), names(&["web1", "web2"]));
    // a server that is silent may have the website: it is asked, and named when it misses the change
    assert_eq!(serving(&list(&[row("web1", true, HOST), r#"{"name":"web2","reachable":false,"sites":[]}"#.to_string()]), HOST, "main"), names(&["web1", "web2"]));
    assert_eq!(serving(&list(&[row("web1", true, "other.test")]), HOST, "main"), names(&[]));
    assert_eq!(serving(&list(&[row("web1", true, "other.test"), r#"{"name":"web2","reachable":false,"sites":[]}"#.to_string()]), HOST, "main"), None, "nobody knows");
    let one = format!(r#"{{"proxies":[],"sites":[{{"host":"{HOST}"}}]}}"#);
    assert_eq!((serving(one.as_bytes(), HOST, "web1"), serving(one.as_bytes(), "x.test", "web1")), (names(&["web1"]), names(&[])));
    assert_eq!(serving(b"nothing", HOST, "web1"), None);
}

#[test]
fn a_change_goes_to_the_servers_of_every_network_and_names_the_ones_that_say_nothing() {
    let names = |names: &[&str]| names.iter().map(ToString::to_string).collect::<Vec<_>>();
    let mut found = Found::default();
    found.add("main", Some(names(&["web1", "web2"])));
    found.add("shop", Some(names(&["web2", "web3"])));
    found.add("test", Some(Vec::new()));
    found.add("old", None);
    let found = found.or_nobody(HOST).unwrap();
    assert_eq!((found.servers, found.silent), (names(&["web1", "web2", "web3"]), names(&["old"])));
    let mut nobody = Found::default();
    nobody.add("main", Some(Vec::new()));
    assert!(matches!(nobody.clone().or_nobody(HOST), Err(DatabasesError::Refused(words)) if words.key == "azworkspace-databases-no-server"));
    nobody.add("old", None);
    assert_eq!(nobody.or_nobody(HOST), Err(DatabasesError::Unreachable));
}

#[test]
fn a_change_that_a_server_missed_is_said_with_its_name() {
    let done = delivery_of(vec![answer("web1", r#"{"ok":true}"#), failed("web2", 1, "the disk is full")]).unwrap();
    assert_eq!((done.done, done.missed), (vec!["web1".to_string()], vec!["web2".to_string()]));
    assert_eq!(delivery_of(vec![failed("web1", 1, "the disk is full")]), Err(DatabasesError::Failed("the disk is full".to_string())));
    assert_eq!(all_of(vec![answer("web1", "true"), answer("web2", "true")]), Ok(()));
    match all_of(vec![answer("web1", "true"), failed("web2", 75, "no connection")]) {
        Err(DatabasesError::Refused(words)) => assert_eq!((words.key.as_str(), words.to_string().contains("web2")), ("azworkspace-databases-missed", true)),
        other => panic!("{other:?}"),
    }
    assert_eq!(all_of(vec![failed("web1", 75, "no connection")]), Err(DatabasesError::Unreachable));
    // `set --secret` prints a line and no JSON
    assert_eq!(answer_of(&ran(0, "web1: secret DB_URL written\n", "")), Ok(serde_json::Value::Null));
    assert_eq!(answer_of(&ran(1, "web1: failed\n", "exit 1")), Err(DatabasesError::Failed("exit 1".to_string())));
}

#[test]
fn a_database_is_reached_when_every_server_reaches_it() {
    let good = |name: &str, ms: u32| answer(name, &format!(r#"{{"host":"{HOST}","alias":"main","ok":true,"engine":"mysql","latency_ms":{ms},"message":null}}"#));
    let health = worst_of(HOST, "main", vec![good("web1", 9), good("web2", 20)]).unwrap();
    assert_eq!((health.ok, health.latency_ms), (true, Some(9)));
    let bad = answer("web2", &format!(r#"{{"host":"{HOST}","alias":"main","ok":false,"engine":"mysql","latency_ms":3,"message":"access denied"}}"#));
    let health = worst_of(HOST, "main", vec![good("web1", 9), bad.clone()]).unwrap();
    assert_eq!((health.ok, health.message.as_deref()), (false, Some("web2: access denied")));
    assert_eq!(worst_of(HOST, "main", vec![bad]).unwrap().message.as_deref(), Some("access denied"));
    assert!(!worst_of(HOST, "main", vec![good("web1", 9), failed("web2", 75, "no connection")]).unwrap().ok);
    assert_eq!(worst_of(HOST, "main", vec![failed("web1", 75, "no connection")]), Err(DatabasesError::Unreachable));
}

#[test]
fn the_answers_of_a_server_are_read_as_the_relay_writes_them() {
    let rows = parse_statements(first_of(vec![failed("web1", 1, "busy"), answer("web2", r#"{"statements":[{"id":"s1","handle":"az_list","name":"list","alias":"main","kind":"select","params":0,"state":"approved","hits":0}]}"#)]).unwrap()).unwrap();
    assert_eq!((rows.len(), rows[0].id.as_str(), rows[0].state), (1, "s1", StatementState::Approved));
    assert!(matches!(parse_statements(serde_json::json!({})), Err(DatabasesError::Failed(_))));
    let audit = parse_audit(serde_json::json!({ "chain_intact_up_to": 3, "broken_at": null, "entries": [{ "seq": 3, "at": 100, "action": "query", "alias": "main", "statement_id": "s1", "actor": "relay", "outcome": "ok", "reason": null, "rows": 2, "prev_hash": "aa", "hash": "bb" }] })).unwrap();
    assert_eq!((audit.chain_intact_up_to, audit.broken_at, audit.entries.len()), (Some(3), None, 1));
    let verify = parse_audit_verify(serde_json::json!({ "ok": false, "chain_intact_up_to": 2, "broken_at": 3, "checked": 3, "message": "mismatch" })).unwrap();
    assert_eq!((verify.ok, verify.chain_intact_up_to, verify.broken_at, verify.checked), (false, Some(2), Some(3), 3));
}

#[test]
fn a_call_refuses_invalid_inputs_and_a_website_that_no_server_has_and_touches_no_key() {
    let (_dir, keyring, backend) = bench("databases-real-no-server");
    let leaky = BindPlan {
        host: HOST.to_string(),
        alias: "main".to_string(),
        engine: Engine::MySql,
        url: "mysql://u:pw@db.example.net/wp".to_string(),
        access: DbAccess::ReadOnly,
        secret_name: Some("DB_PASS".to_string()),
    };
    let refused = |error: DatabasesError| match error {
        DatabasesError::Refused(words) => words.key,
        other => panic!("{other:?}"),
    };
    assert_eq!(refused(backend.bind(&leaky).unwrap_err()), "azworkspace-databases-address-secret");
    let valid = BindPlan { url: "mysql://db.example.net/wp".to_string(), ..leaky };
    assert_eq!(refused(backend.bind(&valid).unwrap_err()), "azworkspace-databases-no-server");
    assert_eq!(refused(backend.set_secret(HOST, "DB_PASS", &Secret::new("top-secret")).unwrap_err()), "azworkspace-databases-no-server");
    assert_eq!(refused(backend.approve_statement(HOST, "s1").unwrap_err()), "azworkspace-databases-no-server");
    assert_eq!(refused(backend.disable_statement(HOST, "s1").unwrap_err()), "azworkspace-databases-no-server");
    assert_eq!(refused(backend.check(HOST, "main").unwrap_err()), "azworkspace-databases-no-server");
    assert_eq!(refused(backend.set_secret(HOST, "--bad", &Secret::new("top-secret")).unwrap_err()), "azworkspace-databases-secret-name-invalid");
    assert_eq!(keyring.operations(), 0, "a database needs no key of the owner");
}

#[test]
fn the_need_of_a_site_is_read_from_the_list_of_its_proxies() {
    use azproxy::app_database::Need;
    let site = |need: &str| format!(r#"{{"sites":[{{"host":"{HOST}","services":{{"database":"{need}"}}}},{{"host":"other.test","services":{{"database":"writes"}}}}]}}"#);
    let of = |json: &str| needs_in(json.as_bytes(), HOST);
    // the words of azproxy and the ones read here are the same
    for (need, here) in [(Need::Nothing, SiteNeed::NotSaid), (Need::Reads, SiteNeed::Reads), (Need::NotSaid, SiteNeed::NotSaid), (Need::Writes, SiteNeed::Writes)] {
        assert_eq!(of(&site(need.word())), [here]);
    }
    let several = format!(r#"{{"proxies":[{},{{"name":"web2","reachable":false}},{}]}}"#, site("reads"), site("writes"));
    assert_eq!(of(&several).into_iter().max(), Some(SiteNeed::Writes), "one of two servers has a version that writes");
    let silent = format!(r#"{{"proxies":[{},{{"name":"web2","reachable":false}}]}}"#, site("reads"));
    assert_eq!(of(&silent).into_iter().max(), Some(SiteNeed::NotSaid), "the silent one may have a version that writes");
    // a proxy of an earlier version does not say it
    for old in [r#""services":{}"#, r#""mode":"auto""#] {
        assert_eq!(of(&format!(r#"{{"sites":[{{"host":"{HOST}",{old}}}]}}"#)), [SiteNeed::NotSaid]);
    }
    assert!(of("nothing").is_empty());
}
