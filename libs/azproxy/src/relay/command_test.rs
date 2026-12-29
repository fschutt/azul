use std::os::unix::fs::PermissionsExt;

use azul_storage::testing::TempDir;

use super::*;
use crate::{
    cli::{run as cli, Input, Vars},
    keychain::Keychain,
};

const SITE: &str = "wp.example.org";

fn env(dir: &TempDir, stdin: Option<&'static str>) -> Env {
    Env { home: Some(dir.path().join("home")), keychain: Keychain::files(), exe_dir: None, ssh_dir: None, #[cfg(feature = "install")] ssh: None, host_name: None, vars: Vars::default(), resolve: None, now: 1_800_000_000, stdin: stdin.map(|text| Input::new(move |cap| Ok(text.as_bytes()[..text.len().min(cap)].to_vec()))), allow_classical_kex: false, heard: Default::default(), patience: Default::default(), cloudflare_api: None, colour: false }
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
    assert_eq!(crate::app_database::address_of(&site, SITE), crate::app_database::Address::Known, "the app of the site has its database with it");
    assert!(load().set.is_empty(), "nobody has set anything but what the site is: {:?}", load().set);
    let (code, _, err) = go(&dir, None, "relay bind --site wp.example.org --root ROOT --secret NEW");
    assert_eq!(code, 0, "{err}");
    assert_eq!((load().who_may_write, load().secret_name.as_str(), load().address.as_deref()), (WritePolicy::ReadOnly, "NEW", Some("mysql://u@db.example.org:3306/blog")));
    assert_eq!(go(&dir, None, "relay bind --site wp.example.org --root ROOT --browser read --tls system").0, 0);
    assert_eq!(load().set.iter().copied().collect::<Vec<_>>(), ["browser", "tls"], "what is given stays");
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
    assert_eq!((value["state"].as_str(), value["code"].as_str()), (Some("partly"), Some(outcome::DATABASE_CHECK)));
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
    // The stop of an emergency never says that it worked when it did not: an unknown id, half an id.
    for wrong in ["nothing", &entry.id[..20]] {
        let (code, out, err) = go(&dir, None, &format!("relay disable --site wp.example.org --root ROOT --id {wrong}"));
        assert!(code == exit::REFUSED && !out.contains("refused from now on") && err.contains("has no statement"), "{out}{err}");
    }
    assert!(!site.relay_dir().join("disabled.txt").exists());
    // The handle stands beside the id in the list, and the name does too.
    for word in [&entry.handle, &entry.name] {
        assert_eq!(go(&dir, None, &format!("relay disable --site wp.example.org --root ROOT --id {word}")).0, 0);
        assert!(store::list_statements(&site.relay_dir()).unwrap()[0].disabled, "{word}");
        assert_eq!(go(&dir, None, &format!("relay enable --site wp.example.org --root ROOT --id {word}")).0, 0);
        assert!(!store::list_statements(&site.relay_dir()).unwrap()[0].disabled, "{word}");
    }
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

#[test]
fn a_configuration_of_an_earlier_version_gets_no_wider_and_its_engine_decides_the_rest() {
    let dir = TempDir::new("relay-cmd");
    let site = proxy(&dir);
    // What 0.2.0 wrote for `--access rw`: everybody writes.
    let old = RelayConfig { site: SITE.to_string(), engine: BackendKind::MySql, who_may_write: WritePolicy::Any, secret_columns: vec!["pin".to_string()], address: Some("mysql://u@db.example.org:3306/blog".to_string()), mode: RelayMode::Handles, ..RelayConfig::default() };
    store::save_config(&site.relay_dir(), &old).unwrap();
    let (code, _, err) = go(&dir, None, "relay bind --site wp.example.org --root ROOT --browser write");
    assert_eq!(code, 0, "{err}");
    let now = store::load_config(&site.relay_dir()).unwrap();
    assert_eq!((now.who_may_write, now.mode, now.browser), (WritePolicy::Claim, RelayMode::Text, BrowserAccess::Write));
    assert!(now.secret_columns.iter().any(|name| name == "pin") && RelayConfig::default().secret_columns.iter().all(|name| now.secret_columns.contains(name)), "{:?}", now.secret_columns);
    let (code, _, err) = go(&dir, None, "relay bind --site wp.example.org --root ROOT --engine libsql --url libsql://db.example.org --ca /nothing.pem");
    assert!(code == exit::USAGE && err.contains("--ca is for mysql"), "{err}");
    assert_eq!(go(&dir, None, "relay bind --site wp.example.org --root ROOT --engine libsql --url libsql://db.example.org").0, 0);
    assert_eq!(store::load_config(&site.relay_dir()).unwrap().mode, RelayMode::Handles);
}

#[test]
fn unbind_finds_the_password_of_a_damaged_configuration_and_names_what_stays() {
    let dir = TempDir::new("relay-cmd");
    let site = proxy(&dir);
    let root = dir.path().join("r");
    let unbind = |config: &str| {
        for name in ["SHOP_DB", "WP_SECRET"] {
            write_secret(&root, SITE, name, b"x").unwrap();
        }
        std::fs::create_dir_all(site.relay_dir()).unwrap();
        std::fs::write(site.relay_dir().join("config.toml"), config).unwrap();
        go(&dir, None, "relay unbind --site wp.example.org --root ROOT")
    };
    let (code, out, err) = unbind("engine = \"what\"\nsecret_name = \"SHOP_DB\"\n[broken\n");
    assert_eq!(code, 0, "the name can be read: {err}");
    assert!(out.contains("WP_SECRET") && !out.contains("SHOP_DB") && !out.contains("may be one"), "{out}");
    assert!(!root.join("secrets").join(SITE).join("SHOP_DB").exists());
    let (code, out, err) = unbind("engine = \"what\"\n[broken\n");
    assert_eq!(code, 1, "a second try does not find it out: {err}");
    assert!(out.contains("the password may be one of the secrets that stay") && out.contains("SHOP_DB") && out.contains("WP_SECRET"), "{out}");
    assert!(root.join("secrets").join(SITE).join("SHOP_DB").exists());
}

/// What another user writes there the proxy cannot read, and root would follow a link of the proxy.
#[test]
fn the_folder_of_a_proxy_is_written_by_its_own_user_only() {
    use std::os::unix::fs::MetadataExt;
    let dir = TempDir::new("relay-cmd");
    let owner = std::fs::metadata(dir.path()).unwrap().uid();
    assert!(as_owner(dir.path(), Some(owner)).is_ok() && as_owner(dir.path(), None).is_ok());
    let error = as_owner(dir.path(), Some(owner + 1)).unwrap_err();
    assert!(error.exit == exit::DENIED && error.message.contains("run it as"), "{}", error.message);
}

#[test]
fn a_statement_that_the_list_leaves_out_is_shown_with_its_reason_and_cannot_be_approved() {
    let dir = TempDir::new("relay-cmd");
    let site = proxy(&dir);
    let entry = store::approve_statement(&site.relay_dir(), "SELECT id FROM t WHERE a = ?", "one", "main", BackendKind::MySql, &[7u8; 32]).unwrap();
    let file = site.relay_dir().join("statements.json");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, text.replace("params = 1", "params = 3")).unwrap();
    let out = go(&dir, None, "relay statements --site wp.example.org --root ROOT").1;
    assert!(out.contains("one") && out.contains("refused") && out.contains("says it takes 3 values"), "{out}");
    let (code, _, err) = go(&dir, None, &format!("relay approve --site wp.example.org --root ROOT --id {}", entry.handle));
    assert!(code == exit::REFUSED && err.contains("runs for nobody"), "{err}");
}

#[test]
fn a_user_with_more_rights_than_the_site_needs_is_named() {
    let grants = |lines: &[&str]| lines.iter().map(|line| (*line).to_string()).collect::<Vec<_>>();
    let own = grants(&["GRANT USAGE ON *.* TO `u`@`%` IDENTIFIED BY PASSWORD '*AB' REQUIRE SSL", "GRANT ALL PRIVILEGES ON `wp`.* TO `u`@`%`"]);
    assert_eq!(rights_note(&own, false), None);
    assert!(rights_note(&own, true).unwrap().contains("SELECT alone"));
    assert_eq!(rights_note(&grants(&["GRANT USAGE ON *.* TO `u`@`%`", "GRANT SELECT, SHOW VIEW ON `wp`.* TO `u`@`%`"]), true), None);
    assert!(rights_note(&grants(&["GRANT FILE ON *.* TO `u`@`%`"]), false).unwrap().contains("FILE"));
    let root = rights_note(&grants(&["GRANT ALL PRIVILEGES ON *.* TO `root`@`localhost` WITH GRANT OPTION"]), true).unwrap();
    assert!(root.contains("FILE") && root.contains("SELECT alone"), "{root}");
}

#[test]
fn a_first_bind_says_what_happens_to_the_contents_and_the_name_of_the_apps_password_is_taken() {
    let dir = TempDir::new("relay-cmd");
    let site = proxy(&dir);
    for (stdin, line) in [(Some("pw"), "set --site wp.example.org --secret AZL_DB_PASSWORD --root ROOT"), (None, "relay bind --site wp.example.org --root ROOT --engine mysql --url mysql://u@db.example.org/blog --access rw --secret AZL_DB_PASSWORD")] {
        let (code, _, err) = go(&dir, stdin, line);
        assert!(code == exit::USAGE && err.contains("DB_PASSWORD"), "{err}");
    }
    assert!(!site.relay_dir().join("config.toml").exists() && !dir.path().join("r/secrets").join(SITE).join(APP_SECRET).exists());
    let line = "relay bind --site wp.example.org --root ROOT --engine mysql --url mysql://u@db.example.org/blog --access rw --secret DB_PASSWORD";
    let (_, first, _) = go(&dir, None, line);
    assert!(first.contains("not moved over") && first.contains("db-backup") && first.contains("preview"), "{first}");
    assert!(!go(&dir, None, line).1.contains("not moved over"), "once");
    let shop = dir.path().join("shop");
    std::fs::create_dir(&shop).unwrap();
    std::fs::write(shop.join("index.php"), "<?php echo 1;").unwrap();
    let (code, _, err) = go(&dir, None, &format!("package {} --site wp.example.org --sql handles", shop.display()));
    assert!(code == exit::USAGE && err.contains("not built"), "{err}");
}

#[test]
fn the_check_names_what_is_said_in_other_words() {
    let value = json!({ "host": "wp.example.org", "ok": true, "latency_ms": 213, "message": null, "failing": [], "note": "a note", "translations": ["collations: one", "found-rows: two"] });
    assert_eq!(answer_text(&value), "ok (213 ms)\n  translated: collations: one\n  translated: found-rows: two\n  a note\n");
}

/// The computer that asks acts on the code: a site without a database is one thing, and a configuration that nobody can read another.
#[test]
fn a_refusal_in_json_has_a_code_and_a_damaged_configuration_is_no_missing_one() {
    let dir = TempDir::new("relay-cmd");
    let site = proxy(&dir);
    let said = |line: &str| {
        let (code, out, _) = go(&dir, None, line);
        let value: Value = serde_json::from_str(&out).unwrap_or_else(|_| panic!("{out}"));
        (code, value["ok"].as_bool(), value["state"].as_str().unwrap_or("").to_string(), value["code"].as_str().unwrap_or("").to_string())
    };
    for command in ["settings", "check"] {
        assert_eq!(said(&format!("relay {command} --site wp.example.org --root ROOT --json")), (exit::REFUSED, Some(false), "refused".to_string(), outcome::NO_DATABASE.to_string()));
    }
    assert_eq!(said("relay check --site other.example.org --root ROOT --json").3, "no-site");
    std::fs::create_dir_all(site.relay_dir()).unwrap();
    std::fs::write(site.relay_dir().join("config.toml"), "engine = \"what\"\n").unwrap();
    for command in ["settings", "check"] {
        assert_eq!(said(&format!("relay {command} --site wp.example.org --root ROOT --json")).3, "relay-refused");
    }
}

/// The list is in place, and nobody could ask the database whether its statements run: that is not "all of them run".
#[test]
fn statements_for_a_database_that_does_not_answer_are_not_known_to_run() {
    let dir = TempDir::new("relay-cmd");
    let site = proxy(&dir);
    assert!(unrun(&site.relay_dir(), &dir.path().join("r"), SITE).is_empty(), "without a database nobody refuses them");
    let port = { std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port() };
    assert_eq!(go(&dir, None, &format!("relay bind --site wp.example.org --root ROOT --engine mysql --url mysql://u@127.0.0.1:{port}/blog --access rw --secret DB_PASSWORD --tls plaintext")).0, 0);
    let left = unrun(&site.relay_dir(), &dir.path().join("r"), SITE);
    assert!(matches!(&left[..], [Left::Open(reason)] if reason.why == Cause::StatementsUnasked), "{left:?}");
    std::fs::write(site.relay_dir().join("config.toml"), "engine = \"what\"\n").unwrap();
    assert!(matches!(&unrun(&site.relay_dir(), &dir.path().join("r"), SITE)[..], [Left::Open(_)]));
}

/// What a line says is what the status says.
#[test]
fn a_part_that_is_left_stands_in_the_line_in_the_json_and_in_the_status() {
    let left = || vec![Left::Undone(Reason::new(Cause::StatementsFail, "one of them does not run"))];
    let text = with_left(json!({ "ok": true, "message": "2 statements" }), &left());
    assert_eq!(answer_text(&text), "2 statements; not done: one of them does not run\n");
    assert!(matches!(outcome::of_value(text), Answer::Partly { left: read, .. } if read == left()));
    let parsed = crate::args::parse(crate::help::find("relay").unwrap(), &["push-statements".to_string(), "--json".to_string()]).unwrap();
    let mut out = Vec::new();
    assert_eq!(told(&parsed, &mut out, "2 statements", left()).unwrap(), 1);
    assert_eq!(told(&parsed, &mut Vec::new(), "2 statements", Vec::new()).unwrap(), 0);
    assert!(String::from_utf8(out).unwrap().contains("statements-fail"));
}

#[test]
fn the_reads_of_an_app_are_approved_from_one_file() {
    let dir = TempDir::new("relay-cmd-reads");
    let folder = dir.path().join("r/site");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("azproxy.json"), r#"{ "format": 3, "site": { "name": "P", "hosts": ["wp.example.org"], "kind": "static" }, "package": { "root": "app" } }"#).unwrap();
    std::fs::write(dir.path().join("r/reads.json"), include_str!("../../fixtures/reads/wordpress.json")).unwrap();
    let line = "relay add --site wp.example.org --folder ROOT/site --reads ROOT/reads.json";

    let (code, _, err) = go(&dir, None, line);
    assert!(code != exit::OK && err.contains("prefix"), "a word that is not given is named: {err}");
    assert!(!folder.join("statements.toml").exists(), "nothing is approved by a refused file");

    let words = "--set prefix=wp_ --set theme=ipsum --set patterns=5985820ea76d9f493353520450017597";
    let (code, out, err) = go(&dir, None, &format!("{line} {words}"));
    assert_eq!(code, exit::OK, "{err}");
    assert!(out.contains("Every visitor can read this, and nothing else of the database"), "{out}");

    let (code, _, err) = go(&dir, None, &format!("{line} {words} --name one"));
    assert!(code != exit::OK && err.contains("leave --name"), "{err}");
}
