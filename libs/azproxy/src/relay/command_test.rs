use std::os::unix::fs::PermissionsExt;

use azul_storage::testing::TempDir;

use super::*;
use crate::{
    cli::{run as cli, Input, Vars},
    keychain::Keychain,
};

const SITE: &str = "wp.example.org";

fn env(dir: &TempDir, stdin: Option<&'static str>) -> Env {
    Env { home: Some(dir.path().join("home")), keychain: Keychain::files(), exe_dir: None, ssh_dir: None, ssh: None, host_name: None, vars: Vars::default(), resolve: None, now: 1_800_000_000, stdin: stdin.map(|text| Input::new(move |cap| Ok(text.as_bytes()[..text.len().min(cap)].to_vec()))), allow_classical_kex: false, cloudflare_api: None }
}

fn go(dir: &TempDir, stdin: Option<&'static str>, line: &str) -> (i32, String, String) {
    let words: Vec<String> = line.split_whitespace().map(|word| word.replace("ROOT", &dir.path().join("r").display().to_string())).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = cli(&words, &env(dir, stdin), &mut out, &mut err);
    (code, String::from_utf8(out).unwrap(), String::from_utf8(err).unwrap())
}

fn proxy(dir: &TempDir) -> Store {
    let store = Store::new(dir.path().join("r"));
    std::fs::create_dir_all(store.root()).unwrap();
    store.ensure_site(SITE).unwrap()
}

#[test]
fn a_call_that_names_no_server_is_refused_and_writes_nothing() {
    let dir = TempDir::new("relay-cmd");
    for (stdin, line) in [(Some("pw"), "set --site wp.example.org --secret DB_PASSWORD"), (None, "relay bind --site wp.example.org --engine mysql --url mysql://u@h/db --access rw"), (None, "relay check --site wp.example.org"), (None, "relay disable --site wp.example.org --id x"), (None, "relay audit --site wp.example.org")] {
        let (code, _, err) = go(&dir, stdin, line);
        assert_eq!(code, exit::USAGE, "{line}");
        assert!(err.contains("say which server"), "{err}");
    }
    assert!(!dir.path().join("home").join("secrets").exists());
    // A folder that is no folder of a proxy is not made one.
    let (code, _, err) = go(&dir, Some("pw"), "set --site wp.example.org --secret X --root ROOT");
    assert_eq!(code, exit::REFUSED, "{err}");
}

#[test]
fn a_bind_keeps_what_is_not_given_and_never_widens_a_relay_by_itself() {
    let dir = TempDir::new("relay-cmd");
    let site = proxy(&dir);
    let (code, _, err) = go(&dir, None, "relay bind --site wp.example.org --root ROOT --engine mysql --url mysql://u@db.example.org/blog");
    assert_eq!(code, exit::USAGE, "a new relay needs its access: {err}");
    let (code, out, err) = go(&dir, None, "relay bind --site wp.example.org --root ROOT --engine mysql --url mysql://u@db.example.org/blog --access ro --secret DB_PASSWORD");
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("mysql://u@db.example.org:3306/blog"), "{out}");
    let load = || store::load_config(&site.relay_dir()).unwrap();
    assert_eq!((load().who_may_write, load().mode, load().tls), (WritePolicy::ReadOnly, RelayMode::Text, TlsMode::VerifySystem));
    let (code, _, err) = go(&dir, None, "relay bind --site wp.example.org --root ROOT --secret NEW");
    assert_eq!(code, 0, "{err}");
    assert_eq!((load().who_may_write, load().secret_name.as_str(), load().address.as_deref()), (WritePolicy::ReadOnly, "NEW", Some("mysql://u@db.example.org:3306/blog")));
    for bad in ["--alias other", "--engine postgres", "--url mysql://u:pw@h/db", "--url mysql://u@h/db?ssl-mode=disabled", "--url mysql://h/db", "--tls off", "--access all"] {
        let before = load();
        let (code, _, err) = go(&dir, None, &format!("relay bind --site wp.example.org --root ROOT {bad}"));
        assert_ne!(code, 0, "{bad}");
        assert!(!err.contains("pw@"), "{err}");
        assert_eq!(load(), before, "{bad} changes nothing");
    }
    std::fs::write(site.relay_dir().join("config.toml"), "engine = \"what\"\n").unwrap();
    let (code, _, err) = go(&dir, None, "relay bind --site wp.example.org --root ROOT --secret NEW");
    assert_eq!(code, exit::REFUSED, "{err}");
    assert_eq!(std::fs::read_to_string(site.relay_dir().join("config.toml")).unwrap(), "engine = \"what\"\n", "a damaged configuration is left as it is");
}

#[test]
fn a_secret_is_written_for_the_proxy_and_unbind_takes_it_away_with_the_configuration() {
    let dir = TempDir::new("relay-cmd");
    let site = proxy(&dir);
    assert_eq!(go(&dir, Some("s3cret\n"), "set --site wp.example.org --secret DB_PASSWORD --root ROOT").0, 0);
    let file = dir.path().join("r/secrets").join(SITE).join("DB_PASSWORD");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "s3cret");
    assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(go(&dir, None, "relay bind --site wp.example.org --root ROOT --engine mysql --url mysql://u@localhost/blog --access rw --secret DB_PASSWORD --tls plaintext").0, 0);
    let cfg = store::load_config(&site.relay_dir()).unwrap();
    let backend = store::backend_of(&cfg, &dir.path().join("r/secrets"), SITE).unwrap();
    assert!(!format!("{backend:?}").contains("s3cret"));
    write_secret(&dir.path().join("r"), SITE, APP_SECRET, b"app").unwrap();
    write_secret(&dir.path().join("r"), SITE, "WP_SECRET", b"stays").unwrap();
    assert_eq!(go(&dir, None, "relay unbind --site wp.example.org --root ROOT").0, 0);
    assert!(!file.exists() && !file.with_file_name(APP_SECRET).exists() && !site.relay_dir().join("config.toml").exists());
    assert!(file.with_file_name("WP_SECRET").exists(), "the other secrets of the site stay");
    assert_eq!(go(&dir, None, "relay unbind --site wp.example.org --root ROOT").0, 0, "a second time is no failure");
}

#[test]
fn the_check_of_a_database_that_does_not_answer_says_why_in_json() {
    let dir = TempDir::new("relay-cmd");
    let _ = proxy(&dir);
    let port = { std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port() };
    assert_eq!(go(&dir, None, &format!("relay bind --site wp.example.org --root ROOT --engine mysql --url mysql://u@127.0.0.1:{port}/blog --access rw --secret DB_PASSWORD --tls plaintext")).0, 0);
    let (code, out, _) = go(&dir, None, "relay check --site wp.example.org --root ROOT --json");
    let value: Value = serde_json::from_str(&out).unwrap();
    assert_eq!((code, value["ok"].as_bool()), (exit::REFUSED, Some(false)));
    assert!(value["message"].as_str().unwrap().contains("DB_PASSWORD"), "the secret is not set: {out}");
    go(&dir, Some("pw"), "set --site wp.example.org --secret DB_PASSWORD --root ROOT");
    let (_, out, _) = go(&dir, None, "relay check --site wp.example.org --root ROOT --json");
    assert!(out.contains("nothing listens on 127.0.0.1"), "{out}");
}

#[test]
fn an_unknown_statement_is_not_said_to_be_approved() {
    let dir = TempDir::new("relay-cmd");
    let site = proxy(&dir);
    let entry = store::approve_statement(&site.relay_dir(), "SELECT id FROM t WHERE a = ?", "one", "main", BackendKind::MySql, &[7u8; 32]).unwrap();
    assert_eq!(go(&dir, None, "relay approve --site wp.example.org --root ROOT --id nothing").0, exit::REFUSED);
    assert_eq!(go(&dir, None, &format!("relay disable --site wp.example.org --root ROOT --id {}", entry.id)).0, 0);
    assert!(go(&dir, None, "relay statements --site wp.example.org --root ROOT --json").1.contains("\"disabled\""));
    assert_eq!(go(&dir, None, &format!("relay approve --site wp.example.org --root ROOT --id {}", entry.id)).0, 0);
    assert!(go(&dir, None, "relay statements --site wp.example.org --root ROOT --json").1.contains("\"approved\""));
}

#[test]
fn an_export_in_parts_is_the_whole_export() {
    let dir = TempDir::new("relay-cmd");
    let site = proxy(&dir);
    let log = audit::AuditLog::open(site.relay_dir().join("audit.jsonl"), 0, 2).unwrap();
    for n in 0..5 {
        log.append(&audit::AuditEvent { site: SITE.to_string(), alias: "main".to_string(), stmt: format!("s{n}"), kind: "read".to_string(), decision: audit::Decision::Allow, reason: "AZ_OK".to_string(), count: 1, rows: n }, 100 + n).unwrap();
    }
    log.flush().unwrap();
    let whole = go(&dir, None, "relay audit --site wp.example.org --root ROOT --export csv --until 4").1;
    assert_eq!(whole.lines().count(), 5, "{whole}");
    let part: Value = serde_json::from_str(&go(&dir, None, "relay audit --site wp.example.org --root ROOT --export csv --until 4 --part 0 --json").1).unwrap();
    assert_eq!(super::super::backend::base64_decode(part["data"].as_str().unwrap()).unwrap(), whole.as_bytes());
    let (code, out, _) = go(&dir, None, "relay audit --site wp.example.org --root ROOT --verify --json");
    assert_eq!(code, 0, "{out}");
}
