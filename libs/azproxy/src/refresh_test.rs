use std::{sync::Arc, time::Duration};

use azul_storage::testing::TempDir;

use super::*;
use crate::{
    answers::{Answers, Watched},
    cli::Vars,
    kept::bed,
    keychain::Keychain,
};

fn go(line: &str) -> Result<String, String> {
    let words: Vec<String> = line.split_whitespace().map(str::to_string).collect();
    let env = Env { home: None, keychain: Keychain::files(), exe_dir: None, ssh_dir: None, host_name: None, vars: Vars::default(), resolve: None, now: 1_800_000_000, stdin: None, allow_classical_kex: false, cloudflare_api: None, #[cfg(feature = "install")] ssh: None };
    let mut out = Vec::new();
    let done = crate::args::parse(crate::help::find("refresh").unwrap(), &words).and_then(|parsed| run(&parsed, &env, &mut out));
    done.map(|_| String::from_utf8(out).unwrap()).map_err(|failure| failure.message)
}

#[test]
fn the_command_makes_every_page_old_once_and_a_start_of_the_proxy_does_not() {
    let dir = TempDir::new("refresh");
    let server = Store::new(dir.path().join("state"));
    let site = server.ensure_site("shop.test").unwrap();
    let root = server.root().display().to_string();
    assert!(go(&format!("--site other.test --root {root}")).unwrap_err().contains("not a site"));
    let version = bed::app_version(&dir, 1);
    let shared = Shared::new(Some(Arc::clone(&version)));
    shared.kept.go_live(Some(&version), &[]);
    bed::put(&shared, "/a", 100).unwrap();
    let is_old = || shared.kept.before(&bed::id(&version, "/a"), crate::kept::ask::Class::default()).unwrap().is_old();
    let (mut refresh, mut lines) = (Refresh::default(), Vec::new());
    ask(site.root(), 7).unwrap();
    let mut look = |refresh: &mut Refresh| refresh.look(site.root(), &shared, &mut |line| lines.push(line.to_string()));
    look(&mut refresh);
    assert!(!is_old(), "the one before heard of it");
    std::thread::sleep(Duration::from_millis(20));
    assert!(go(&format!("--site shop.test --root {root} --json")).unwrap().contains("\"ok\":true"));
    look(&mut refresh);
    look(&mut refresh);
    assert!(is_old());
    assert_eq!(lines.len(), 1);
}

#[test]
fn a_database_that_only_we_write_to_is_not_asked_whether_somebody_else_did() {
    let answers = Answers::new(1 << 20);
    answers.set_watched(Watched::Ours);
    assert!(answers.is_only_ours());
    assert_eq!(answers.longest_now(), Duration::from_secs(86_400));
}
