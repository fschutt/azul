use std::sync::Arc;

use azul_storage::{
    keyring::{CountingKeyring, KeyringStore},
    testing::TempDir,
};
use azproxy::outcome::{Answer, Cause, Left, Net, Reason, Sent};
use azworkspace_core::{
    databases::{DbAccess, Engine},
    databases_backend::{AuditFormat, BindPlan, DatabasesBackend, DatabasesError, SiteKinds, SiteNeed, StatementState},
    secret_stores::Zeroizing,
    stalwart_plan::Secret,
};

use super::{all_of, Found, answer_of, delivery_of, first_of, map_error, on_server, parse_audit, parse_audit_verify, parse_statements, serving, together, uses_in, worst_of, AzproxyDatabases};
use crate::ws_connect_real::{AzproxyConnect, Ran};

fn ran(status: i32, out: &str, why: &str) -> Ran {
    Ran { status, rows: Vec::new(), out: Zeroizing::new(out.as_bytes().to_vec()), why: why.to_string(), notes: Vec::new() }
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
fn a_command_that_ended_by_itself_says_why() {
    assert_eq!(map_error(&ran(75, "", "connection refused")), DatabasesError::Unreachable);
    assert_eq!(map_error(&ran(64, "", "bad argument")), DatabasesError::Failed("bad argument".to_string()));
}

const HOST: &str = "wp.azlin.io";

/// A server that did it, with what `azproxy relay ... --json --proxy NAME` prints for it.
fn answer(name: &str, did: &str) -> (String, Answer<serde_json::Value>) {
    let printed = format!(r#"{{"end":"done","exit":0,"servers":[{{"server":"{name}","state":"done","did":{did}}}]}}"#);
    (name.to_string(), answer_of(&Ran { rows: vec![(name.to_string(), Answer::Done(()))], ..ran(0, &printed, "") }))
}

fn why(text: &str) -> Reason {
    Reason::new(Cause::Unlisted("x".to_string()), text)
}

fn failed(name: &str, text: &str) -> (String, Answer<serde_json::Value>) {
    (name.to_string(), Answer::Failed(why(text)))
}

fn away(name: &str) -> (String, Answer<serde_json::Value>) {
    (name.to_string(), Answer::NoAnswer { sent: Sent::No, reason: Reason::new(Cause::Net(Net::Unreachable), "no connection") })
}

fn lost(name: &str) -> (String, Answer<serde_json::Value>) {
    (name.to_string(), Answer::NoAnswer { sent: Sent::Maybe, reason: Reason::new(Cause::Net(Net::LinkLost), "the line broke") })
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
    let done = delivery_of(vec![answer("web1", r#"{"ok":true}"#), failed("web2", "the disk is full")]).unwrap();
    assert_eq!((done.done, done.missed), (vec!["web1".to_string()], vec!["web2".to_string()]));
    assert_eq!(delivery_of(vec![failed("web1", "the disk is full")]), Err(DatabasesError::Failed("the disk is full".to_string())));
    assert_eq!(all_of(vec![answer("web1", "true"), answer("web2", "true")]), Ok(()));
    match all_of(vec![answer("web1", "true"), away("web2")]) {
        Err(DatabasesError::Refused(words)) => assert_eq!((words.key.as_str(), words.to_string().contains("web2")), ("azworkspace-databases-missed", true)),
        other => panic!("{other:?}"),
    }
    assert_eq!(all_of(vec![away("web1")]), Err(DatabasesError::Unreachable));
    // a command that never asked the server, and an answer that is not in the output
    assert!(matches!(answer_of(&ran(1, "", "exit 1")), Answer::NotAsked(reason) if reason.text == "exit 1"));
    let cut = Ran { rows: vec![("web1".to_string(), Answer::Done(()))], ..ran(0, r#"{"end":"done","ser"#, "") };
    assert!(matches!(answer_of(&cut), Answer::NotKnown(_)));
}

/// The stop of a statement, or a new password, on a server whose line broke: nobody may read that it is not there, nor that it is.
#[test]
fn a_change_that_may_have_arrived_is_neither_taken_nor_missed() {
    let key = |answers| match all_of(answers) {
        Err(DatabasesError::Refused(words)) => words.key,
        other => panic!("{other:?}"),
    };
    assert_eq!(key(vec![answer("web1", "true"), lost("web2")]), "azworkspace-databases-unsure");
    assert_eq!(key(vec![lost("web1")]), "azworkspace-databases-unsure");
    let open = Answer::Partly { did: serde_json::json!(true), left: vec![Left::Open(why("it takes it at its next look"))] };
    assert_eq!(key(vec![("web1".to_string(), open)]), "azworkspace-databases-unsure");
    // It is off the database, and what may be left of it is said with the names, whatever the other servers did: a second try does not say it.
    let left = vec![Left::Undone(Reason::new(Cause::SecretsStay, "the password may be one of the secrets that stay: WP_SECRET"))];
    let stays = Answer::Partly { did: serde_json::json!({"ok": true, "secrets": ["WP_SECRET"]}), left };
    match delivery_of(vec![("web1".to_string(), stays.clone()), answer("web2", "true")]) {
        Err(DatabasesError::Refused(words)) => assert_eq!(words.key, "azworkspace-databases-password-may-stay", "one server that is done does not hide it"),
        other => panic!("{other:?}"),
    }
    match all_of(vec![("web1".to_string(), stays), lost("web2")]) {
        Err(DatabasesError::Refused(words)) => assert!(words.key == "azworkspace-databases-password-may-stay" && words.to_string().contains("web1") && words.to_string().contains("WP_SECRET"), "{words}"),
        other => panic!("{other:?}"),
    }
    match delivery_of(vec![lost("web1"), failed("web2", "the disk is full")]) {
        Err(DatabasesError::Refused(words)) => assert_eq!(words.key, "azworkspace-databases-unsure"),
        other => panic!("{other:?}"),
    }
}

/// Statements that do not run stand beside the light of a database that answers.
#[test]
fn a_database_that_answers_and_refuses_statements_says_so() {
    let did = serde_json::json!({ "host": HOST, "alias": "main", "ok": true, "engine": "mysql", "latency_ms": 9, "message": null, "note": "a right too many" });
    let partly = ("web2".to_string(), Answer::Partly { did, left: vec![Left::Undone(why("1 of the approved statements do not run"))] });
    let health = worst_of(HOST, "main", vec![answer("web1", &format!(r#"{{"host":"{HOST}","alias":"main","ok":true,"engine":"mysql","latency_ms":9,"message":null}}"#)), partly]).unwrap();
    assert!(health.ok && health.note.as_deref() == Some("web2: 1 of the approved statements do not run"), "{health:?}");
}

#[test]
fn a_database_is_reached_when_every_server_reaches_it() {
    let good = |name: &str, ms: u32| answer(name, &format!(r#"{{"host":"{HOST}","alias":"main","ok":true,"engine":"mysql","latency_ms":{ms},"message":null}}"#));
    let health = worst_of(HOST, "main", vec![good("web1", 9), good("web2", 20)]).unwrap();
    assert_eq!((health.ok, health.latency_ms), (true, Some(9)));
    let did = serde_json::json!({ "host": HOST, "alias": "main", "ok": false, "engine": "mysql", "latency_ms": 3, "message": "access denied" });
    let bad = ("web2".to_string(), Answer::Partly { did, left: vec![Left::Undone(why("access denied"))] });
    let health = worst_of(HOST, "main", vec![good("web1", 9), bad.clone()]).unwrap();
    assert_eq!((health.ok, health.message.as_deref()), (false, Some("web2: access denied")));
    assert_eq!(worst_of(HOST, "main", vec![bad]).unwrap().message.as_deref(), Some("access denied"));
    assert!(!worst_of(HOST, "main", vec![good("web1", 9), away("web2")]).unwrap().ok);
    assert_eq!(worst_of(HOST, "main", vec![away("web1")]), Err(DatabasesError::Unreachable));
}

#[test]
fn the_answers_of_a_server_are_read_as_the_relay_writes_them() {
    let rows = parse_statements(first_of(vec![failed("web1", "busy"), answer("web2", r#"{"ok":true,"statements":[{"id":"s1","handle":"az_list","name":"list","alias":"main","kind":"select","params":0,"state":"approved","hits":0},{"id":"s2","handle":"az_old","name":"old","alias":"main","kind":"select","params":3,"state":"refused","why":"says it takes 3 values","hits":0}]}"#)]).unwrap()).unwrap();
    assert_eq!((rows.len(), rows[0].id.as_str(), rows[0].state), (2, "s1", StatementState::Approved));
    assert_eq!(rows[1].state, StatementState::Refused, "one that the list leaves out hides no other");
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
fn the_need_and_the_kinds_of_a_site_are_read_from_the_list_of_its_proxies() {
    use azproxy::app_database::Need;
    let site = |need: &str, kinds: &str| format!(r#"{{"sites":[{{"host":"{HOST}","services":{{"database":"{need}","databases":{kinds}}}}},{{"host":"other.test","services":{{"database":"writes"}}}}]}}"#);
    let of = |json: &str| {
        let (uses, silent) = uses_in(json.as_bytes());
        together(uses, silent).into_iter().find(|site| site.host == HOST).map(|site| (site.need, site.kinds))
    };
    let mysql = || SiteKinds::Only(vec![Engine::MySql]);
    // the words of azproxy and the ones read here are the same
    for (need, here) in [(Need::Nothing, SiteNeed::NotSaid), (Need::Reads, SiteNeed::Reads), (Need::NotSaid, SiteNeed::NotSaid), (Need::Writes, SiteNeed::Writes)] {
        assert_eq!(of(&site(need.word(), r#"["mysql"]"#)), Some((here, mysql())));
    }
    for kind in azlin_sdt::sitemeta_web::DatabaseKind::ALL {
        assert!(matches!(of(&site("reads", &format!(r#"["{}"]"#, kind.word()))), Some((_, SiteKinds::Only(kinds))) if kinds.len() == 1), "{kind:?} has a word that this program knows");
    }
    let several = format!(r#"{{"proxies":[{},{{"name":"web2","reachable":false}},{}]}}"#, site("reads", r#"["libsql","mysql"]"#), site("writes", r#"["mysql"]"#));
    assert_eq!(of(&several), Some((SiteNeed::Writes, mysql())), "one of two servers has a version that writes, and both can use MySQL");
    let silent = format!(r#"{{"proxies":[{},{{"name":"web2","reachable":false}}]}}"#, site("reads", "null"));
    assert_eq!(of(&silent), Some((SiteNeed::NotSaid, SiteKinds::NotSaid)), "the silent one may have a version that writes");
    // a proxy of an earlier version does not say it
    for old in [r#""services":{}"#, r#""mode":"auto""#] {
        assert_eq!(of(&format!(r#"{{"sites":[{{"host":"{HOST}",{old}}}]}}"#)), Some((SiteNeed::NotSaid, SiteKinds::NotSaid)));
    }
    assert_eq!(uses_in(b"nothing"), (Vec::new(), 1));
}
