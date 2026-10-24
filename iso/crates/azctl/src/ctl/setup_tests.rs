//! The Setup page's library side without a network: what an address, a secret's name and
//! Turso's answers read as, and what counts as encrypted.

use super::*;

fn platform() -> azlin_token::upkeep::TursoPlatform {
    azlin_token::upkeep::TursoPlatform {
        api_token: "t".to_string(),
        org: "acme".to_string(),
        database: "azlin-trial".to_string(),
        base: None,
    }
}

#[test]
fn a_control_database_is_a_libsql_or_https_address() {
    assert!(control_url_ok("libsql://azlin-trial-acme.turso.io"));
    assert!(control_url_ok("https://db.example.com"));
    assert!(control_url_ok(" http://127.0.0.1:8080 "));
    assert!(!control_url_ok("azlin-trial"));
    assert!(!control_url_ok("libsql://"));
    assert!(!control_url_ok("libsql://a b"));
}

#[test]
fn a_secrets_name_is_a_file_and_a_key() {
    assert!(secret_key_ok("cloudflare.token"));
    assert!(secret_key_ok("token-server.turso_api_token"));
    assert!(!secret_key_ok("token"));
    assert!(!secret_key_ok("../x.token"));
    assert!(!secret_key_ok("a.b c"));
    for known in KNOWN_SECRETS {
        assert!(secret_key_ok(known), "{known}");
    }
}

#[test]
fn turso_is_asked_at_its_platform_api_for_the_organisations_database() {
    let p = platform();
    assert_eq!(create_url(&p), "https://api.turso.tech/v1/organizations/acme/databases");
    assert_eq!(
        ctl_token_url(&p),
        "https://api.turso.tech/v1/organizations/acme/databases/azlin-trial/auth/tokens?authorization=full-access"
    );
    let local = azlin_token::upkeep::TursoPlatform {
        base: Some("http://127.0.0.1:9999/".to_string()),
        ..platform()
    };
    assert_eq!(create_url(&local), "http://127.0.0.1:9999/v1/organizations/acme/databases");
}

#[test]
fn a_made_database_is_found_by_its_host_name() {
    let v = serde_json::json!({"database": {"DbId": "x", "Hostname": "azlin-trial-acme.turso.io", "Name": "azlin-trial"}});
    assert_eq!(created_host(&v).as_deref(), Some("azlin-trial-acme.turso.io"));
    assert_eq!(created_host(&serde_json::json!({})), None);
}

#[test]
fn what_is_encrypted_follows_the_stores_and_the_keys() {
    let mut s = SecretsState {
        repo: Some("/x".to_string()),
        identity: true,
        recipients: 1,
        ..SecretsState::default()
    };
    let c = ControlState { token: true, ..ControlState::default() };
    let k = KeysState { token_master: true, map_key: None };
    let ok = |rows: &[EncryptionRow], id: &str| rows.iter().find(|r| r.id == id).map(|r| r.ok);
    let rows = encryption_rows(&c, &s, &k);
    assert_eq!(ok(&rows, "secrets-store"), Some(true));
    assert_eq!(ok(&rows, "offsite"), Some(false), "no off-site copy set up");
    s.set = ["offsite.url", "offsite.user", "offsite.password"].map(String::from).to_vec();
    assert_eq!(ok(&encryption_rows(&c, &s, &k), "offsite"), Some(true));
    s.recipients = 0;
    let rows = encryption_rows(&c, &s, &k);
    assert_eq!(ok(&rows, "secrets-store"), Some(false), "encrypted to nobody");
    assert_eq!(ok(&rows, "backups"), Some(false));
    assert_eq!(rows.len(), 7);
}
