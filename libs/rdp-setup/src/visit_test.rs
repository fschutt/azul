use std::fs;

use azul_storage::testing::TempDir;
use azworkspace_core::{key_store::MemoryKeyStore, ssh_password::Kept};

use super::*;
use crate::server_test::{listen, read_script, script, Act, Machine, Plan, PASSWORD, USER};

const LINE: &str = "Get-Date";

/// The acts of a server where the script writes `lines` and signs the session out.
fn says(lines: &[&str]) -> Plan {
    Plan { acts: script(lines).into_iter().chain([Act::SignOut]).collect(), ..Plan::default() }
}

fn limits() -> Limits {
    Limits { settle: std::time::Duration::from_millis(50), ..Limits::default() }
}

fn login() -> Login {
    Login::read(USER).unwrap()
}

/// What a window sees of one visit with the typed password `typed`.
fn set_up(visit: &Visit<'_>, agreed: &Certificate, typed: &str, renew: Renew) -> (Result<Exit, Fault>, Vec<Heard>) {
    let mut heard = Vec::new();
    let end = visit.set_up(agreed, &login(), Secret::new(typed), renew, LINE, |one| heard.push(one));
    (end, heard)
}

#[test]
fn a_login_is_read_as_a_person_types_it() {
    for (text, user, domain, of_domain) in [
        ("Administrator", "Administrator", None, false),
        (" .\\Administrator ", "Administrator", None, false),
        ("COMPANY\\anna", "anna", Some("COMPANY"), true),
        ("anna@company.example", "anna@company.example", None, true),
        ("J\u{fc}rgen M", "J\u{fc}rgen M", None, false),
    ] {
        let login = Login::read(text).unwrap_or_else(|| panic!("{text}"));
        assert_eq!((login.user.as_str(), login.domain.as_deref(), login.is_of_domain()), (user, domain, of_domain), "{text}");
    }
    for text in ["", " ", "\\", "COMPANY\\", "\\anna", "a\\b\\c", "a:b", "a\nb", "a*", &"a".repeat(257)] {
        assert_eq!(Login::read(text), None, "{text:?}");
    }
}

#[test]
fn the_first_contact_the_sign_in_and_the_next_contact() {
    let folder = TempDir::new("rdp-visit");
    let known = folder.path().join("known_remote_desktops");
    let store = MemoryKeyStore::new();
    let first = Machine::new(Plan::default());
    let certificate = first.certificate.clone();
    let second = first.again(says(&["AZ-RDP=started", "AZ-RDP=running", "|   code:         123 456", "AZ-RDP=end 0"]));
    let third = first.again(Plan::default());
    let other = Machine::new(Plan::default());
    let now = other.certificate.clone();
    let (server, thread) = listen(vec![first, second, third, other]);
    let visit = Visit { server, known: &known, store: &store, limits: limits(), cancel: Cancel::default() };

    assert_eq!(visit.contact(), Ok(Contact::New(certificate.clone())));
    assert!(!known.exists(), "a look alone keeps no certificate");
    let (end, heard) = set_up(&visit, &certificate, PASSWORD, Renew::No);
    assert_eq!(end, Ok(Exit::Worked));
    assert!(heard.contains(&Heard::Code("123456".to_string())), "{heard:?}");
    assert!(store.names().is_empty());
    assert_eq!(visit.contact(), Ok(Contact::Known(certificate.clone())));
    // the same address shows another certificate
    assert_eq!(visit.contact(), Ok(Contact::Changed { before: vec![certificate], now }));
    thread.join().unwrap();
}

#[test]
fn a_certificate_that_a_person_agreed_to_anew_replaces_the_one_of_before() {
    let folder = TempDir::new("rdp-visit");
    let known = folder.path().join("known_remote_desktops");
    let store = MemoryKeyStore::new();
    let (before, now) = (Machine::new(Plan::default()), Machine::new(Plan::default()));
    let certificates = [before.certificate.clone(), now.certificate.clone()];
    let (server, thread) = listen(vec![before, now]);
    let visit = Visit { server, known: &known, store: &store, limits: limits(), cancel: Cancel::default() };
    for certificate in &certificates {
        assert_eq!(set_up(&visit, certificate, PASSWORD, Renew::No).0, Ok(Exit::Worked));
    }
    assert_eq!(fs::read_to_string(&known).unwrap().lines().count(), 1);
    assert_eq!(pinned_blobs(&known, &visit.server.host, visit.server.port), [certificates[1].der().to_vec()]);
    thread.join().unwrap();
}

/// The server at the second connection is another one than at the first: no password reaches it, and the file stays as it was.
#[test]
fn another_certificate_than_the_agreed_one_gets_no_password() {
    let folder = TempDir::new("rdp-visit");
    let known = folder.path().join("known_remote_desktops");
    let store = MemoryKeyStore::new();
    let agreed = Machine::new(Plan::default()).certificate;
    let (server, thread) = listen(vec![Machine::new(Plan::default())]);
    let visit = Visit { server, known: &known, store: &store, limits: limits(), cancel: Cancel::default() };
    let (end, heard) = set_up(&visit, &agreed, PASSWORD, Renew::Password);
    assert!(matches!(&end, Err(Fault::Stopped(Stop { why: Why::OtherCertificate(_), .. }))), "{end:?}");
    assert!(heard.is_empty(), "{heard:?}");
    assert!(!known.exists());
    // the server never heard of the new password, so none is kept
    assert!(store.names().is_empty(), "{:?}", store.names());
    thread.join().unwrap();
}

#[test]
fn a_new_password_is_kept_when_the_server_has_it() {
    let folder = TempDir::new("rdp-visit");
    let known = folder.path().join("known_remote_desktops");
    for (said, kept_after) in [("AZ-NEW=done", 1), ("AZ-NEW=refused", 0)] {
        let store = MemoryKeyStore::new();
        let mut all = script(&["AZ-RDP=started", said]);
        all.extend(script(&["AZ-RDP=running", "AZ-RDP=end 0"]));
        all.push(Act::SignOut);
        let machine = Machine::new(Plan { acts: all, ..Plan::default() });
        let certificate = machine.certificate.clone();
        let (server, thread) = listen(vec![machine]);
        let kept = Kept::login(USER, &server.host, server.port);
        let visit = Visit { server, known: &known, store: &store, limits: limits(), cancel: Cancel::default() };
        assert_eq!(set_up(&visit, &certificate, PASSWORD, Renew::Password).0, Ok(Exit::Worked), "{said}");
        assert_eq!(kept.passwords(&store).unwrap().len(), kept_after, "{said}");
        assert_eq!(store.names().iter().filter(|name| name.ends_with("-next")).count(), 0, "{said}");
        thread.join().unwrap();
    }
}

/// The connection ends after the server has read the new password, and before it says what it did with it.
#[test]
fn a_new_password_without_an_answer_stays_and_is_tried_at_the_next_visit() {
    let folder = TempDir::new("rdp-visit");
    let known = folder.path().join("known_remote_desktops");
    let store = MemoryKeyStore::new();
    let mut acts = read_script();
    acts.push(Act::SignOut);
    let first = Machine::new(Plan { acts, ..Plan::default() });
    let certificate = first.certificate.clone();
    let (server, thread) = listen(vec![first]);
    let kept = Kept::login(USER, &server.host, server.port);
    let visit = Visit { server: server.clone(), known: &known, store: &store, limits: limits(), cancel: Cancel::default() };
    let (end, _) = set_up(&visit, &certificate, PASSWORD, Renew::Password);
    assert!(matches!(&end, Err(Fault::Stopped(_))), "{end:?}");
    thread.join().unwrap();
    let new = kept.passwords(&store).unwrap().remove(0);
    assert!(store.names()[0].ends_with("-next"));

    // the server did take it: the mailed one is refused, and the one of the app opens it. The address is the same, on another port of this computer.
    let plan = || Plan { password: new.expose().to_string(), ..Plan::default() };
    let refuses = Machine::new(plan());
    let certificate = refuses.certificate.clone();
    let opens = refuses.again(plan());
    let (again, thread) = listen(vec![refuses, opens]);
    store.put(&format!("azlin-workspace-login-{USER}-{}-{}-next", again.host, again.port), &new).unwrap();
    let kept = Kept::login(USER, &again.host, again.port);
    let visit = Visit { server: again, known: &known, store: &store, limits: limits(), cancel: Cancel::default() };
    let (end, _) = set_up(&visit, &certificate, PASSWORD, Renew::Password);
    assert_eq!(end, Ok(Exit::Worked));
    assert_eq!(kept.passwords(&store).unwrap(), [new], "it counts now, and no other one was made");
    thread.join().unwrap();
}

#[test]
fn a_wrong_password_and_nothing_of_the_app_to_try() {
    let folder = TempDir::new("rdp-visit");
    let known = folder.path().join("known_remote_desktops");
    let store = MemoryKeyStore::new();
    let machine = Machine::new(Plan::default());
    let certificate = machine.certificate.clone();
    let (server, thread) = listen(vec![machine]);
    let visit = Visit { server, known: &known, store: &store, limits: limits(), cancel: Cancel::default() };
    let (end, heard) = set_up(&visit, &certificate, "wrong", Renew::Password);
    let Err(Fault::Stopped(stop)) = &end else { panic!("{end:?}") };
    assert_eq!((stop.at, &stop.why), (At::SigningIn, &Why::Refused(Refusal::Password)));
    assert!(heard.is_empty(), "{heard:?}");
    assert!(store.names().is_empty() && !known.exists());
    assert!(!format!("{end:?}").contains("wrong"));
    thread.join().unwrap();
}

#[test]
fn the_exit_code_of_the_line() {
    let folder = TempDir::new("rdp-visit");
    let known = folder.path().join("known_remote_desktops");
    let store = MemoryKeyStore::new();
    for (said, exit) in [("AZ-RDP=end 101", Exit::NoProgram), ("AZ-RDP=end 9", Exit::Failed(9)), ("AZ-RDP=end -1", Exit::Failed(-1))] {
        let machine = Machine::new(says(&["AZ-RDP=started", "AZ-RDP=running", said]));
        let certificate = machine.certificate.clone();
        let (server, thread) = listen(vec![machine]);
        let visit = Visit { server, known: &known, store: &store, limits: limits(), cancel: Cancel::default() };
        assert_eq!(set_up(&visit, &certificate, PASSWORD, Renew::No).0, Ok(exit));
        thread.join().unwrap();
    }
}

#[test]
fn an_account_of_a_company_network_gets_no_new_password() {
    let folder = TempDir::new("rdp-visit");
    let known = folder.path().join("known_remote_desktops");
    let store = MemoryKeyStore::new();
    let certificate = Machine::new(Plan::default()).certificate;
    // no server listens there: the answer comes before a connection
    let visit = Visit { server: Server { host: "127.0.0.1".to_string(), port: 1 }, known: &known, store: &store, limits: limits(), cancel: Cancel::default() };
    let end = visit.set_up(&certificate, &Login::read("COMPANY\\anna").unwrap(), Secret::new("x"), Renew::Password, LINE, |_| {});
    assert_eq!(end, Err(Fault::OfDomain));
    assert!(store.names().is_empty());
}
