use azul_storage::testing::TempDir;

use super::*;
use crate::{cli::Vars, clock::Clock, keychain::Keychain, line::Line, limits::Limits, serve::start};

fn go(line: &str) -> (Result<i32, i32>, String) {
    let words: Vec<String> = line.split_whitespace().map(str::to_string).collect();
    let env = Env { home: None, keychain: Keychain::files(), exe_dir: None, ssh_dir: None, host_name: None, vars: Vars::default(), resolve: None, now: 1_800_000_000, stdin: None, allow_classical_kex: false, heard: Default::default(), patience: Default::default(), cloudflare_api: None, #[cfg(feature = "install")] ssh: None, colour: false };
    let mut out = Vec::new();
    let done = crate::args::parse(crate::help::find("line").unwrap(), &words).and_then(|parsed| run(&parsed, &env, &mut out));
    (done.map_err(|failure| failure.exit), String::from_utf8(out).unwrap())
}

#[test]
fn a_site_has_no_line_until_the_owner_switches_it_on() {
    let dir = TempDir::new("line-command");
    let store = Store::new(&dir.path().join("proxy"));
    store.ensure_site("blog.example.org").unwrap();
    let root = store.root().display().to_string();
    let say = |word: &str| go(&format!("{word} --site blog.example.org --root {root}"));
    assert_eq!(say("status"), (Ok(0), "the line of blog.example.org is off\n".into()));
    let mut config = crate::config::Config::parse(&format!("azproxy-config 1\nroot {root}\nbind 127.0.0.1\nport 8080\npoll 60\n")).unwrap();
    // One that is free.
    config.port = 0;
    let clock: Clock = std::sync::Arc::new(|| 1_800_000_000);
    let mut started = start(&crate::store::rooms::NetworkRoom::of_test(&store), &config, &Limits::default(), &clock, &mut |_| {}).unwrap();
    let line: std::sync::Arc<Line> = std::sync::Arc::clone(started.fleet.sites.line());
    assert!(!line.is_on("blog.example.org") && !line.is_on("never.example.org"));
    assert_eq!(say("on"), (Ok(0), "the line of blog.example.org is on\n".into()));
    let _ = started.fleet.scan(&mut |_| {});
    assert!(line.is_on("blog.example.org"));
    assert_eq!(say("off"), (Ok(0), "the line of blog.example.org is off\n".into()));
    let _ = started.fleet.scan(&mut |_| {});
    assert!(!line.is_on("blog.example.org"));
    assert_eq!((say("off").0, say("on").0), (Ok(0), Ok(0)));
    let (code, text) = go(&format!("status --site blog.example.org --root {root} --json"));
    let said: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!((code, said["on"].as_bool()), (Ok(0), Some(true)));
    started.stop();
}

#[test]
fn a_call_that_is_none_changes_nothing() {
    let dir = TempDir::new("line-command");
    let store = Store::new(&dir.path().join("proxy"));
    store.ensure_site("blog.example.org").unwrap();
    let root = store.root().display();
    for line in [format!("--site blog.example.org --root {root}"), format!("stop --site blog.example.org --root {root}"), format!("on --root {root}"), "on --site blog.example.org".into(), format!("on --site ../x --root {root}"), format!("off on --site blog.example.org --root {root}")] {
        assert_eq!(go(&line).0, Err(64), "{line}");
    }
    assert!(go(&format!("on --site other.example.org --root {root}")).0.is_err(), "a site that is not there");
    assert!(!is_on(&store.site("blog.example.org").unwrap()));
}
