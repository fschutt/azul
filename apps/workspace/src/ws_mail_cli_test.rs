use std::sync::Arc;

use azworkspace_core::mail_check_fake::GoodNames;

use super::*;
use crate::{
    ws_fakes::{SampleReach, SampleSsh},
    ws_upgrade_fakes::{Trouble, UpgradeServer, NEW, OLD},
};

fn argv(text: &str) -> Vec<String> {
    text.split(' ').map(str::to_string).collect()
}

/// Runs the words `text` against a server that goes wrong the way `trouble` says. The key of the server is confirmed.
fn on(trouble: Trouble, text: &str) -> (End, Vec<String>, Arc<UpgradeServer>) {
    let _words = crate::l10n::in_english();
    // a folder of its own: the file of known hosts is written
    let home = crate::ws_e2e::scratch().join(format!("cli-{trouble:?}-{}", text.split(' ').next().unwrap_or_default()));
    std::fs::create_dir_all(&home).expect("a folder");
    let server = Arc::new(UpgradeServer::new(trouble));
    let ssh = SampleSsh::with_upgrade(server.clone());
    let key = ssh.scan_host_key("mail.example.org", 22).expect("a key");
    let text = format!("{text} --domain example.org --key k --known-hosts {}/known", home.display());
    let mut asked = parse(&argv(&text)).expect("good words");
    asked.fingerprint.get_or_insert(key.fingerprint);
    let mut said = Vec::new();
    let with = With { ssh: &ssh, reach: &SampleReach(true), names: &GoodNames, approved: &Approved::default(), home: &home };
    let end = run(&asked, &with, &mut |line| said.push(line.to_string()));
    (end, said, server)
}

#[test]
fn the_words_of_the_commands_are_read_and_wrong_ones_are_named() {
    let asked = parse(&argv("mail-update root@mail.example.org --domain example.org --key k --port 2222 --mailbox Anna@example.org=/p --back")).expect("good words");
    assert_eq!((asked.verb, asked.port, asked.host.as_str()), (Verb::Update(Plan::Back), 2222, "mail.example.org"));
    assert_eq!(asked.mailboxes, [("anna@example.org".to_string(), PathBuf::from("/p"))]);
    for (text, why) in [
        ("mail-check", "USER@HOST"),
        ("mail-check mail.example.org", "expected USER@HOST"),
        ("mail-check -oProxyCommand=x@h --domain d --key k", "expected USER@HOST"),
        ("mail-check a@h --key k", "--domain"),
        ("mail-check a@h --domain d", "--key"),
        ("mail-check a@h --domain d --key", "a value is missing"),
        ("mail-check a@h --domain d --key k --back", "--back"),
        ("mail-update a@h --domain d --key k --back --continue", "--continue"),
        ("mail-check a@h --domain d --key k --port x", "--port"),
    ] {
        let said = parse(&argv(text)).expect_err(text);
        assert!(said.contains(why), "{text}: {said}");
    }
}

#[test]
fn a_check_says_each_line_and_ends_with_the_code() {
    let (end, said, server) = on(Trouble::None, "mail-check root@mail.example.org");
    assert_eq!(end, End::Good, "{said:#?}");
    assert!(said.iter().any(|line| line.starts_with("ok")), "{said:#?}");
    assert_eq!(server.version(), "1.2.4", "a check updates nothing");
}

#[test]
fn an_update_ends_on_the_new_version_and_a_broken_one_on_the_old() {
    let (end, said, server) = on(Trouble::None, "mail-update root@mail.example.org");
    assert_eq!((end, server.version()), (End::Good, dir_version(NEW)), "{said:#?}");
    let (end, said, server) = on(Trouble::NewLosesMail, "mail-update root@mail.example.org");
    assert_eq!((end, server.version()), (End::Bad, dir_version(OLD)), "{said:#?}");
    assert!(said.iter().any(|line| line.contains("certificate")), "what failed is said: {said:#?}");
}

/// `v1.4.0-v2.0.1`: `1.4.0`.
fn dir_version(dir: &str) -> String {
    dir.trim_start_matches('v').split('-').next().unwrap_or_default().to_string()
}

#[test]
fn a_server_nobody_confirmed_is_not_signed_in_to() {
    let _words = crate::l10n::in_english();
    let home = crate::ws_e2e::scratch().join("cli-unconfirmed");
    std::fs::create_dir_all(&home).expect("a folder");
    let server = Arc::new(UpgradeServer::new(Trouble::None));
    let ssh = SampleSsh::with_upgrade(server.clone());
    let text = format!("mail-update root@mail.example.org --domain example.org --key k --known-hosts {}/known", home.display());
    let mut said = Vec::new();
    let with = With { ssh: &ssh, reach: &SampleReach(true), names: &GoodNames, approved: &Approved::default(), home: &home };
    let end = run(&parse(&argv(&text)).expect("good words"), &with, &mut |line| said.push(line.to_string()));
    assert_eq!(end, End::NotTried);
    assert!(said.iter().any(|line| line.starts_with("--fingerprint SHA256:")), "{said:#?}");
    assert_eq!(server.count("preflight"), 0);
}

#[test]
fn a_connection_that_breaks_with_the_server_stopped_is_not_called_not_tried() {
    let (end, said, server) = on(Trouble::LoseAfterBackup, "mail-update root@mail.example.org");
    assert!(!server.running(), "{said:#?}");
    assert_ne!(end, End::NotTried, "{said:#?}");
    let line = said.iter().find(|line| line.contains("--continue")).expect("how it goes on");
    assert!(line.contains("mail-update root@mail.example.org --domain example.org --key k") && line.contains("--back"), "{line}");
}
