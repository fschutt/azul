use azul_storage::testing::TempDir;

use super::*;
use crate::{
    cli::Vars,
    fixtures::{container_with, keyset, open, PROGRAM, SITE},
    keychain::Keychain,
    relay::audit::{AuditEvent, AuditLog, Decision},
    store::version_name,
};

const HOST: &str = "blog.example.org";

fn go(store: &Store, line: &str) -> (Result<i32, i32>, String) {
    let words: Vec<String> = line.split_whitespace().map(str::to_string).chain(["--root".to_string(), store.root().display().to_string()]).collect();
    let env = Env { home: None, keychain: Keychain::files(), exe_dir: None, ssh_dir: None, host_name: None, vars: Vars::default(), resolve: None, now: 1_800_000_000, stdin: None, allow_classical_kex: false, heard: Default::default(), patience: Default::default(), cloudflare_api: None, #[cfg(feature = "install")] ssh: None, colour: false };
    let mut out = Vec::new();
    let done = crate::args::parse(crate::help::find("hosts").unwrap(), &words).and_then(|parsed| run(&parsed, &env, &mut out));
    (done.map_err(|failure| failure.exit), String::from_utf8(out).unwrap())
}

#[test]
fn the_owner_sees_the_hosts_of_each_version_and_the_refused_ones() {
    let dir = TempDir::new("hosts-command");
    let store = Store::new(&dir.path().join("proxy"));
    let site = store.ensure_site(HOST).unwrap();
    assert_eq!(go(&store, "--site blog.example.org"), (Ok(0), "the app of blog.example.org reaches no host\n".to_string()));
    note(&site, &BTreeMap::new()).unwrap();
    assert!(!site.hosts_file().exists(), "nothing is written for a site that never had a list");
    note(&site, &BTreeMap::from([(7, vec!["api.example.org".to_string(), "pay.example.org".to_string()])])).unwrap();
    let event = AuditEvent { site: HOST.to_string(), alias: "hosts".to_string(), stmt: "other.example.org".to_string(), kind: "not-listed".to_string(), decision: Decision::Deny, reason: "the host is not in run.reach of azproxy.json".to_string(), count: 1, rows: 0 };
    let log = AuditLog::open(site.hosts_log_file(), 100_000, 2).unwrap();
    log.append(&event, 1_799_999_000).unwrap();
    // A line of the log about itself is no host.
    log.append(&AuditEvent { alias: "audit".to_string(), stmt: "begun anew".to_string(), ..event }, 1_799_999_001).unwrap();
    let (code, text) = go(&store, "--site blog.example.org");
    assert!(code == Ok(0) && text.starts_with("version 7 reaches api.example.org, pay.example.org\n") && text.contains(" refused other.example.org: the host is not in run.reach"), "{text}");
    let answer: Value = serde_json::from_str(&go(&store, "--site blog.example.org --json").1).unwrap();
    assert_eq!(answer["versions"], json!([{ "version": 7, "hosts": ["api.example.org", "pay.example.org"] }]));
    assert_eq!(answer["refused"], json!([{ "at": 1_799_999_000, "host": "other.example.org", "is": "not-listed", "words": "the host is not in run.reach of azproxy.json" }]));
    // The version is gone: the list says so.
    note(&site, &BTreeMap::new()).unwrap();
    assert!(go(&store, "--site blog.example.org").1.starts_with("the app of blog.example.org reaches no host\n"));
}

/// The disk was full, or azproxy does not run: the list is not the one of the live version, and nobody says that its app reaches no host.
#[test]
fn a_list_without_the_live_version_is_not_known() {
    let dir = TempDir::new("hosts-command");
    let store = Store::new(&dir.path().join("proxy"));
    let site = store.ensure_site(HOST).unwrap();
    let text = format!(
        "format = 2\nmin_azproxy = \"{PROGRAM}\"\n\n[site]\nname = \"App\"\nhosts = [\"{HOST}\"]\nkind = \"wasix\"\n\n[run]\nruntime = {{ tool = \"php\", version = \"8.3.38\", sha256 = \"sha256-{}\" }}\ncommand = [\"php\", \"-S\", \"127.0.0.1:${{PORT}}\"]\nreach = [\"https://api.example.org\"]\n\n[[run.mount]]\nguest = \"/app\"\nfrom = \"tree\"\n",
        "f2".repeat(32)
    );
    let keys = keyset();
    let (bytes, _) = container_with(&keys, &text, SITE, 8, &[("index.php", b"<?php echo 1;")]);
    let opened = open(bytes, &keys);
    let name = version_name(8, &opened.root());
    crate::fixtures::decode(&opened, &site.versions_dir().join(&name)).unwrap();
    site.set_current(&name).unwrap();
    let hosts = || vec!["api.example.org".to_string()];
    assert_eq!(go(&store, "--site blog.example.org").0, Err(exit::FAILED), "nothing is written");
    note(&site, &BTreeMap::from([(7, hosts())])).unwrap();
    assert_eq!(go(&store, "--site blog.example.org").0, Err(exit::FAILED), "the list is the one of version 7");
    note(&site, &BTreeMap::from([(7, hosts()), (8, hosts())])).unwrap();
    assert!(go(&store, "--site blog.example.org").1.contains("version 8 reaches api.example.org\n"));
}

#[test]
fn a_list_that_is_damaged_and_a_site_that_is_not_there_are_said() {
    let dir = TempDir::new("hosts-command");
    let store = Store::new(&dir.path().join("proxy"));
    let site = store.ensure_site(HOST).unwrap();
    note(&site, &BTreeMap::from([(1, vec!["api.example.org".to_string()])])).unwrap();
    for damaged in ["[{", "{}", "null", "[7]", r#"[{"version":1}]"#, r#"[{"version":"1","hosts":[]}]"#, r#"[{"version":1,"hosts":[7]}]"#] {
        std::fs::write(site.hosts_file(), damaged).unwrap();
        assert!(go(&store, "--site blog.example.org").0.is_err(), "{damaged}");
    }
    assert!(go(&store, "--site other.example.org").0.is_err());
    assert_eq!(go(&store, "").0, Err(exit::USAGE));
}
