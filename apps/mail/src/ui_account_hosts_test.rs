//! A server outside of the address's domain that only DNS names: the wizard asks before the password can go there.

use super::*;
use crate::testutil::{MailFolder, TempDir};
use azmail_core::autoconfig::{Found, LoginName, Source};

const EVIL: &str = "imap.evil.example";

/// What discovery brings back when somebody in the same network answers DNS.
fn answer_of_a_stranger() -> Found {
    let server = |host: &str, port| account::Server { host: host.to_string(), port };
    Found {
        imap: server(EVIL, 993),
        imap_security: account::Security::Tls,
        smtp: server("smtp.example.org", 465),
        login: LoginName::Address,
        source: Source::Srv,
        pop3: None,
        jmap: None,
        only_dns: vec![EVIL.to_string()],
    }
}

/// The wizard on its page with the servers: the address and the password are typed, and discovery came back.
fn at_the_servers(dir: &TempDir) -> MailApp {
    let mut s = crate::test_app(dir.folder(), Vec::new());
    open_wizard(&mut s, None);
    let editor = s.editor.as_mut().unwrap();
    editor.form.email = String::from("ada@example.org");
    editor.secret = Secret::new(String::from("hunter2"));
    editor.step = 1;
    discovered(&mut s, "ada@example.org", Some(answer_of_a_stranger()));
    s
}

/// What Next and Finish look at.
fn checked(s: &MailApp) -> Result<(), String> {
    check_step(s, s.editor.as_ref().unwrap(), 1)
}

/// Without a token, and without a device in an account, there is no drive to go on with.
#[test]
fn an_azlin_account_needs_a_drive_token_or_a_device_in_the_account() {
    let _words = crate::l10n::in_english();
    let dir = TempDir::new("azlin-ways");
    let mut s = crate::test_app(dir.folder(), Vec::new());
    open_wizard(&mut s, None);
    let editor = s.editor.as_mut().unwrap();
    editor.form.email = String::from("ada@example.org");
    editor.form.azlin = true;
    editor.form.drive_at = DriveAt::Servers;
    assert_eq!(checked(&s), Err(t("azmail-space-connect-first")));
    let editor = s.editor.as_mut().unwrap();
    editor.space = ui_space::Page::of_saved(&account::account_id("ada@example.org").unwrap());
    assert_eq!(checked(&s), Ok(()));
    // The device keeps its own keys, so a token that was typed before is not saved.
    let editor = s.editor.as_mut().unwrap();
    editor.secret = Secret::new(String::from("dt_1"));
    let account = editor.form.to_account().unwrap();
    assert!(account.is_on_servers());
    assert!(editor.secret_to_save(&account).is_none());

    editor.secret = Secret::new(String::new());
    editor.form.drive_at = DriveAt::Bucket;
    editor.form.token_url = String::from("https://token.example.org");
    editor.form.drive_id = String::from("d_1");
    assert_eq!(checked(&s), Err(t("azmail-acct-enter-token")));
}

#[test]
fn the_wizard_stays_at_the_servers_until_the_question_is_answered() {
    let _words = crate::l10n::in_english();
    let dir = TempDir::new("hosts-yes");
    let mut s = at_the_servers(&dir);
    let app = RefAny::new(0u8);
    let editor = s.editor.as_ref().unwrap();
    let hosts = editor.form.hosts_to_ask();
    let words = hosts_words(editor, &hosts);
    assert!(words.contains("example.org") && words.contains(EVIL) && words.contains("password"), "{words}");
    assert!(hosts_question(editor, &app).is_some());
    assert!(checked(&s).unwrap_err().contains(EVIL));
    assert!(editor.form.to_account().is_err(), "without an account no program signs in");
    let editor = s.editor.as_mut().unwrap();
    editor.answer_hosts(hosts, HostsAnswer::Send);
    assert!(hosts_question(editor, &app).is_none());
    assert_eq!(editor.form.to_account().unwrap().imap.host, EVIL);
    assert_eq!(checked(&s), Ok(()));
}

#[test]
fn a_no_brings_back_the_names_of_the_domain() {
    let _words = crate::l10n::in_english();
    let dir = TempDir::new("hosts-no");
    let mut s = at_the_servers(&dir);
    let editor = s.editor.as_mut().unwrap();
    let hosts = editor.form.hosts_to_ask();
    editor.answer_hosts(hosts, HostsAnswer::Keep);
    assert!(hosts_question(editor, &RefAny::new(0u8)).is_none());
    let account = editor.form.to_account().unwrap();
    assert_eq!((account.imap.host.as_str(), account.smtp.host.as_str()), ("imap.example.org", "smtp.example.org"));
    assert_eq!(editor.drawn.imap_host, "imap.example.org", "the field shows it");
}

/// The answer of DNS can come after the person has passed the page: Finish checks each page again.
#[test]
fn an_answer_that_comes_late_is_asked_about_at_the_end() {
    let _words = crate::l10n::in_english();
    let dir = TempDir::new("hosts-late");
    let mut s = crate::test_app(dir.folder(), Vec::new());
    open_wizard(&mut s, None);
    let editor = s.editor.as_mut().unwrap();
    editor.form.email = String::from("ada@example.org");
    editor.secret = Secret::new(String::from("hunter2"));
    editor.step = 3;
    assert_eq!(checked(&s), Ok(()));
    discovered(&mut s, "ada@example.org", Some(answer_of_a_stranger()));
    assert!(checked(&s).unwrap_err().contains(EVIL));
}
