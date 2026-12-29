//! The sample server of the upgrade: it answers the scripts of the upgrade and nothing else, it
//! keeps what they change, and it goes wrong the way a scene says.

use super::*;

const HOST: &str = "203.0.113.7";

fn script(tag: &str) -> String {
    format!("# azlin-upgrade:{tag}\necho nothing\n")
}

fn said(server: &UpgradeServer, tag: &str) -> Output {
    server.answer(HOST, &script(tag)).expect("a script of the upgrade").expect("an answer")
}

#[test]
fn only_the_scripts_of_the_upgrade_are_answered() {
    let server = UpgradeServer::default();
    assert!(server.answer(HOST, "ask stalwart version_of").is_none());
    assert!(server.answer(HOST, "curl http://127.0.0.1/healthz/ready").is_none(), "the health is the sample server's own");
    assert!(server.answer(HOST, &script("preflight")).is_some());
    assert!(server.answer(HOST, "VER='v1.4.0'\nREPLACE=1\nDIR=\"/opt/stalwart/releases/$VER-$CLI_VER\"\n").is_some(), "the fetch of the program is answered");
}

#[test]
fn a_new_server_runs_the_old_release_with_port_25_open_and_no_marker() {
    let server = UpgradeServer::default();
    assert_eq!(server.version(), "1.2.4");
    assert!(server.running());
    assert!(server.port25_open());
    assert!(!server.has_marker());
    let look = said(&server, "preflight");
    assert!(look.stdout.contains(&format!("CURRENT={OLD}")), "{}", look.stdout);
    assert!(look.stdout.contains("FIREWALL=ufw"));
    assert!(!look.stdout.contains("M_AZ-UPGRADE"));
}

#[test]
fn the_unfinished_server_has_the_marker_and_the_port_shut() {
    let server = UpgradeServer::new(Trouble::Unfinished);
    assert!(server.has_marker());
    assert!(!server.port25_open());
    assert!(!server.running());
    let look = said(&server, "show");
    assert!(look.stdout.contains("M_STAGE=backed-up"), "{}", look.stdout);
    assert!(look.stdout.contains(&format!("M_BACKUP=/var/backups/azlin/{OLD}")));
}

#[test]
fn the_connection_is_lost_once_after_the_copy_and_the_copy_stays() {
    let server = UpgradeServer::new(Trouble::LoseAfterBackup);
    let hold = "# azlin-upgrade:hold\nprintf 'AZ-UPGRADE=in-progress\\n' 'v1.2.4-v2.0.1' 'v1.4.0-v2.0.1' \"$HELD\" \"$(date +%s)\" '{}'\n";
    assert!(server.answer(HOST, hold).expect("hold").is_ok());
    assert!(server.has_marker());
    let lost = server.answer(HOST, &script("backup")).expect("backup");
    assert!(lost.is_err(), "the answer is lost");
    let look = said(&server, "show");
    assert!(look.stdout.contains("M_STAGE=backed-up"), "the copy was made: {}", look.stdout);
    assert_eq!(server.count("backup"), 1);
}

#[test]
fn an_unreachable_server_answers_no_script_and_says_which_host() {
    let server = UpgradeServer::new(Trouble::Unreachable);
    let answer = server.answer(HOST, &script("preflight")).expect("a script of the upgrade");
    let words = answer.expect_err("no answer");
    assert_eq!(words.key, "azworkspace-ssh-unreachable");
    assert_eq!(words.get("host"), Some(HOST));
}

#[test]
fn the_versions_script_shows_the_version_that_runs() {
    let server = UpgradeServer::default();
    let facts = "AZ-SAID stalwart Stalwart Mail Server 1.2.4\nAZ-CODE stalwart 0\n";
    assert_eq!(server.facts(facts), facts);
    let download = "VER='v1.4.0'\nCLI_VER='v2.0.1'\nREPLACE=1\nDIR=\"/opt/stalwart/releases/$VER-$CLI_VER\"\n";
    assert!(server.answer(HOST, download).expect("download").is_ok());
    assert_eq!(server.version(), "1.4.0");
    assert!(server.facts(facts).contains("Stalwart Mail Server 1.4.0"));
}

#[test]
fn a_script_it_does_not_know_fails_loudly() {
    let server = UpgradeServer::default();
    let answer = said(&server, "unknown");
    assert_eq!(answer.code, 99);
}
