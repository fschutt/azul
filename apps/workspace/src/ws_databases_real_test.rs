use std::sync::Arc;

use azproxy::networks::not_done;
use azul_storage::{
    keyring::{CountingKeyring, KeyringStore},
    testing::TempDir,
};
use azworkspace_core::{
    connect::NO_OWNER_KEY,
    databases::{DbAccess, Engine},
    databases_backend::{BindPlan, DatabasesBackend, DatabasesError, StatementState},
    secret_stores::Zeroizing,
    stalwart_plan::Secret,
};

use super::{delivery_of, map_error, parse_audit, parse_audit_verify, parse_health, parse_statements, AzproxyDatabases};
use crate::ws_connect_real::{AzproxyConnect, Ran};

fn ran(status: i32, out: &str, why: &str) -> Ran {
    Ran { status, out: Zeroizing::new(out.as_bytes().to_vec()), why: why.to_string() }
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

#[test]
fn delivery_parses_clean_and_missed_outputs() {
    let ok = delivery_of(&ran(0, "relay bound\n", ""), "wp.azlin.io").unwrap();
    assert!(ok.complete());
    assert_eq!(ok.done, vec!["wp.azlin.io"]);
    let partial = delivery_of(&ran(0, &format!("ok{}\n", not_done(&["web2"])), ""), "wp.azlin.io").unwrap();
    assert_eq!(partial.missed, vec!["web2"]);
    assert_eq!(delivery_of(&ran(75, "", "down"), "wp.azlin.io"), Err(DatabasesError::Unreachable));
}

#[test]
fn json_parsers_read_exact_relay_contract_and_reject_invalid_payloads() {
    let health = parse_health(br#"{"host":"wp.azlin.io","alias":"main","ok":true,"engine":"postgres","latency_ms":9}"#).unwrap();
    assert!(health.ok);
    assert_eq!((health.host.as_str(), health.alias.as_str(), health.latency_ms), ("wp.azlin.io", "main", Some(9)));
    assert!(matches!(parse_health(b"nope"), Err(DatabasesError::Failed(_))));

    let wrapped = br#"{"statements":[{"id":"s1","handle":"az_list","alias":"main","kind":"select","state":"approved","hits":4}]}"#;
    let rows = parse_statements(wrapped).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0].id.as_str(), rows[0].state, rows[0].hits), ("s1", StatementState::Approved, 4));
    let bare = br#"[{"id":"s2","handle":"az_add","alias":"main","kind":"insert","state":"pending"}]"#;
    assert_eq!(parse_statements(bare).unwrap()[0].state, StatementState::Pending);
    assert!(matches!(parse_statements(b"{}"), Err(DatabasesError::Failed(_))));

    let audit = parse_audit(
        br#"{"chain_intact_up_to":3,"broken_at":null,"entries":[{"seq":3,"at":100,"action":"approve","alias":"main","statement_id":"s1","actor":"admin","outcome":"ok","prev_hash":"aa","hash":"bb"}]}"#,
    )
    .unwrap();
    assert_eq!(audit.chain_intact_up_to, Some(3));
    assert_eq!(audit.broken_at, None);
    assert_eq!(audit.entries.len(), 1);

    let verify = parse_audit_verify(br#"{"ok":false,"chain_intact_up_to":2,"broken_at":3,"checked":3,"message":"mismatch"}"#).unwrap();
    assert!(!verify.ok);
    assert_eq!((verify.chain_intact_up_to, verify.broken_at, verify.checked), (Some(2), Some(3), 3));
}

#[test]
fn mutating_calls_refuse_invalid_inputs_and_missing_owner_key_without_writing_keyring() {
    let (_dir, keyring, backend) = bench("databases-real-no-key");
    let leaky = BindPlan {
        host: "wp.azlin.io".to_string(),
        alias: "main".to_string(),
        engine: Engine::Postgres,
        url: "postgres://u:pw@db.example.net/wp".to_string(),
        access: DbAccess::ReadOnly,
        secret_name: Some("DB_PASS".to_string()),
    };
    match backend.bind(&leaky) {
        Err(DatabasesError::Refused(words)) => assert_eq!(words.key, "azworkspace-databases-address-secret"),
        other => panic!("{other:?}"),
    }

    let valid = BindPlan { url: "postgres://db.example.net/wp".to_string(), ..leaky };
    match backend.bind(&valid) {
        Err(DatabasesError::Refused(words)) => assert_eq!(words.key, NO_OWNER_KEY),
        other => panic!("{other:?}"),
    }
    match backend.set_secret("wp.azlin.io", "DB_PASS", &Secret::new("top-secret")) {
        Err(DatabasesError::Refused(words)) => assert_eq!(words.key, NO_OWNER_KEY),
        other => panic!("{other:?}"),
    }
    match backend.approve_statement("wp.azlin.io", "s1") {
        Err(DatabasesError::Refused(words)) => assert_eq!(words.key, NO_OWNER_KEY),
        other => panic!("{other:?}"),
    }
    match backend.disable_statement("wp.azlin.io", "s1") {
        Err(DatabasesError::Refused(words)) => assert_eq!(words.key, NO_OWNER_KEY),
        other => panic!("{other:?}"),
    }
    match backend.set_secret("wp.azlin.io", "--bad", &Secret::new("top-secret")) {
        Err(DatabasesError::Refused(words)) => assert_eq!(words.key, "azworkspace-databases-secret-name-invalid"),
        other => panic!("{other:?}"),
    }
    assert_eq!(keyring.counts().1, 0, "no key was ever created");
}
