//! The databases screen on its own: no window, only the model, the facts of a stand-in world and the commands it answers with. The
//! servers are the ones of the network `main` of the sample, which serves www.example.org and docs.example.org.

use azul_storage::testing::TempDir;
use azworkspace_core::{databases_backend_fake::FakeDatabases, networks_sample::sample_with_networks};

use super::*;
use crate::screen::Stage;

const SITE: &str = "www.example.org";
const DOCS: &str = "docs.example.org";
const PASSWORD: &str = "right-password";

/// A window's worth of the screen: the sample, its owner, the servers and the open sheet.
struct Bench {
    /// The words of the servers are said while an answer is put in.
    _words: azul_appkit::l10n::FluentWordsGuard,
    model: Workspace,
    stage: Stage,
    st: DatabasesUi,
    servers: Arc<FakeDatabases>,
    sheet: Option<DatabaseSheet>,
    said: Option<Words>,
    copied: Vec<String>,
    saves: usize,
}

fn bench() -> Bench {
    let model = sample_with_networks();
    let owner = model.people.first().map(|p| p.address()).unwrap_or_default();
    let servers = Arc::new(FakeDatabases::sample(Stage::NOW).with_password(PASSWORD));
    let mut stage = Stage::new(&owner);
    stage.backends.databases = servers.clone();
    Bench { _words: crate::l10n::in_english(), model, stage, st: DatabasesUi::default(), servers, sheet: None, said: None, copied: Vec::new(), saves: 0 }
}

impl Bench {
    /// Presses a button and does the work that follows from it.
    fn press(&mut self, act: DatabasesAct) {
        let cmds = update(&mut self.st, &mut self.model, &self.stage.facts(), self.sheet.clone().as_ref(), act);
        self.carry(cmds);
    }

    fn carry(&mut self, cmds: Vec<Cmd>) {
        for cmd in cmds {
            match cmd {
                Cmd::Open(sheet) => self.sheet = Some(sheet),
                Cmd::Close => {
                    self.sheet = None;
                    self.st.closed();
                }
                Cmd::Notice(words) => self.said = words,
                Cmd::Save => self.saves += 1,
                Cmd::Copy(text) => self.copied.push(text),
                Cmd::Out(Out::Job { job, .. }) => {
                    let answer = run(job);
                    let next = apply(&mut self.st, &mut self.model, &self.stage.facts(), answer);
                    self.carry(next);
                }
                Cmd::Log(..) | Cmd::Notify(_) | Cmd::Unfocus => {}
            }
        }
    }

    fn key(&self) -> Option<&str> {
        self.said.as_ref().map(|words| words.key.as_str())
    }

    fn fill(&mut self, name: &str, address: &str, password: &str) {
        for (field, text) in [(DatabaseField::Name, name), (DatabaseField::Address, address), (DatabaseField::Database, "blog"), (DatabaseField::User, "blog"), (DatabaseField::Password, password)] {
            self.st.drafts.set(field, text);
        }
    }

    /// The form of a new database for the company site, sent.
    fn add(&mut self, password: &str) {
        self.press(DatabasesAct::Sheet(DatabaseSheet::Add));
        self.fill("Blog", "db.example.net:3306", password);
        self.press(DatabasesAct::Site(SITE.to_string()));
        self.press(DatabasesAct::Submit);
    }

    fn missed(&self) -> Vec<String> {
        self.model.databases.list[0].bindings[0].missed.clone()
    }
}

#[test]
fn a_person_who_may_not_change_the_databases_gets_words_and_no_sheet() {
    let mut b = bench();
    b.stage.actor = b.model.people.get(1).map(|p| p.address()).unwrap_or_default();
    b.press(DatabasesAct::Sheet(DatabaseSheet::Add));
    assert_eq!((b.sheet.clone(), b.key()), (None, Some("azworkspace-databases-not-allowed")));
}

#[test]
fn save_and_test_puts_the_password_on_every_server_and_the_database_into_the_list() {
    let mut b = bench();
    b.add(PASSWORD);
    assert_eq!((b.key(), b.sheet.clone()), (Some("azworkspace-databases-done"), None));
    let db = &b.model.databases.list[0];
    assert_eq!((db.name.as_str(), db.address.as_str()), ("Blog", "mysql://blog@db.example.net:3306/blog"));
    assert_eq!((db.bindings[0].host.as_str(), db.bindings[0].missed.len()), (SITE, 0));
    for server in ["pages-vm-1", "pages-vm-2"] {
        assert!(b.servers.bound(server, SITE).is_some() && b.servers.has_secret(server, SITE), "{server}");
    }
    assert!(b.st.health[SITE].iter().all(|(_, health)| health.as_ref().is_ok_and(|health| health.ok)));
    assert_eq!(b.servers.calls()[0], format!("set_secret {SITE} {PASSWORD_SECRET}"), "the password is there before the relay signs in");
    let file = serde_json::to_string(&b.model).unwrap();
    assert!(!file.contains(PASSWORD) && b.st.drafts.password.expose().is_empty(), "nothing of it stays here");
}

#[test]
fn a_wrong_password_keeps_the_form_open_and_the_next_press_corrects_it() {
    let mut b = bench();
    b.add("wrong");
    assert_eq!(b.key(), Some("azworkspace-databases-sign-in-failed"));
    // the servers have it now, so the list shows it, and the form is the one of the saved database
    let id = b.model.databases.list[0].id.clone();
    assert_eq!(b.sheet, Some(DatabaseSheet::Change { id }));
    assert_eq!(b.st.drafts.get(DatabaseField::Address), "db.example.net:3306");
    b.st.drafts.set(DatabaseField::Password, PASSWORD);
    b.press(DatabasesAct::Submit);
    assert_eq!((b.key(), b.sheet.clone(), b.model.databases.list.len()), (Some("azworkspace-databases-done"), None, 1));
}

#[test]
fn a_database_that_no_server_took_is_not_saved_and_the_form_keeps_what_was_typed() {
    let mut b = bench();
    b.servers.set_silent("pages-vm-1", true);
    b.servers.set_silent("pages-vm-2", true);
    b.add(PASSWORD);
    assert_eq!((b.key(), b.sheet.clone(), b.saves), (Some("azworkspace-databases-missed"), Some(DatabaseSheet::Add), 0));
    assert!(b.model.databases.list.is_empty());
    assert_eq!((b.st.drafts.get(DatabaseField::Name), b.st.drafts.get(DatabaseField::Password)), ("Blog", PASSWORD));
    // the same press works once they answer
    b.servers.set_silent("pages-vm-1", false);
    b.servers.set_silent("pages-vm-2", false);
    b.press(DatabasesAct::Submit);
    assert_eq!(b.key(), Some("azworkspace-databases-done"));
}

#[test]
fn a_password_does_not_stay_on_servers_that_refused_the_database() {
    let mut b = bench();
    b.servers = Arc::new(FakeDatabases::sample(Stage::NOW).refusing_settings());
    b.stage.backends.databases = b.servers.clone();
    b.add(PASSWORD);
    assert_eq!((b.key(), b.model.databases.list.len()), (Some("azworkspace-databases-missed"), 0));
    assert!(b.said.as_ref().and_then(|w| w.get("why")).is_some_and(|why| why.contains("no such site")), "{:?}", b.said);
    assert!(!b.servers.has_secret("pages-vm-1", SITE) && !b.servers.has_secret("pages-vm-2", SITE));
}

#[test]
fn a_server_that_missed_it_is_named_on_the_row_until_it_has_it() {
    let mut b = bench();
    b.servers.set_silent("pages-vm-2", true);
    b.add(PASSWORD);
    assert_eq!((b.key(), b.said.as_ref().and_then(|w| w.get("servers"))), (Some("azworkspace-databases-missed"), Some("pages-vm-2")));
    assert_eq!(b.missed(), ["pages-vm-2"]);
    b.servers.set_silent("pages-vm-2", false);
    b.press(DatabasesAct::Submit);
    assert!(b.missed().is_empty() && b.servers.has_secret("pages-vm-2", SITE));
}

#[test]
fn a_new_password_reaches_every_website_of_the_database() {
    let mut b = bench();
    b.add(PASSWORD);
    let id = b.model.databases.list[0].id.clone();
    b.press(DatabasesAct::Sheet(DatabaseSheet::Site { id: id.clone() }));
    b.press(DatabasesAct::Submit);
    assert_eq!(b.key(), Some("azworkspace-databases-site-empty"));
    b.press(DatabasesAct::Site(DOCS.to_string()));
    b.press(DatabasesAct::Submit);
    assert_eq!(b.key(), Some("azworkspace-databases-password-empty"));
    b.st.drafts.set(DatabaseField::Password, PASSWORD);
    b.press(DatabasesAct::Submit);
    assert_eq!(b.model.databases.list[0].bindings.len(), 2);
    let before = b.servers.calls().len();
    b.press(DatabasesAct::Sheet(DatabaseSheet::Change { id: id.clone() }));
    b.st.drafts.set(DatabaseField::Password, PASSWORD);
    b.press(DatabasesAct::Submit);
    let calls = b.servers.calls().split_off(before);
    assert_eq!(calls.iter().filter(|call| call.starts_with("set_secret")).count(), 2, "{calls:?}");
    // an empty password changes the settings and leaves the password
    let before = b.servers.calls().len();
    b.press(DatabasesAct::Sheet(DatabaseSheet::Change { id }));
    b.st.drafts.set(DatabaseField::Name, "Shop");
    b.press(DatabasesAct::Submit);
    let calls = b.servers.calls().split_off(before);
    assert!(!calls.iter().any(|call| call.starts_with("set_secret")) && calls.iter().filter(|call| call.starts_with("bind")).count() == 2, "{calls:?}");
    assert_eq!(b.model.databases.list[0].name, "Shop");
}

#[test]
fn a_url_of_a_provider_is_taken_apart_and_its_password_goes_to_the_servers_only() {
    let mut b = bench();
    b.press(DatabasesAct::Sheet(DatabaseSheet::Add));
    b.st.drafts.set(DatabaseField::Name, "Shop");
    b.st.drafts.set(DatabaseField::Address, &format!("mysql://admin:{PASSWORD}@db.example.net:13306/shop?ssl-mode=REQUIRED"));
    b.press(DatabasesAct::Submit);
    assert_eq!(b.key(), Some("azworkspace-databases-password-needs-site"), "without a website there is no server to keep it");
    b.press(DatabasesAct::Site(SITE.to_string()));
    b.press(DatabasesAct::Submit);
    assert_eq!((b.key(), b.model.databases.list[0].address.as_str()), (Some("azworkspace-databases-done"), "mysql://admin@db.example.net:13306/shop"));
    assert!(!serde_json::to_string(&b.model).unwrap().contains(PASSWORD));
}

#[test]
fn a_database_without_a_website_is_only_noted() {
    let mut b = bench();
    b.press(DatabasesAct::Sheet(DatabaseSheet::Add));
    b.fill("Blog", "db.example.net", "");
    b.press(DatabasesAct::Enter);
    assert_eq!((b.model.databases.list.len(), b.sheet.clone(), b.saves), (1, None, 1));
    assert!(b.servers.calls().is_empty());
    // a website needs the password
    b.press(DatabasesAct::Sheet(DatabaseSheet::Add));
    b.fill("Shop", "db.example.net", "");
    b.press(DatabasesAct::Site(SITE.to_string()));
    b.press(DatabasesAct::Submit);
    assert_eq!(b.key(), Some("azworkspace-databases-password-empty"));
}

#[test]
fn the_certificate_of_the_provider_is_read_from_its_file() {
    let dir = TempDir::new("workspace-database-ca");
    let file = dir.path().join("ca.pem");
    let pem = "-----BEGIN CERTIFICATE-----\nAA==\n-----END CERTIFICATE-----";
    let mut b = bench();
    b.press(DatabasesAct::Sheet(DatabaseSheet::Add));
    b.fill("Blog", "db.example.net", PASSWORD);
    b.press(DatabasesAct::Site(SITE.to_string()));
    b.press(DatabasesAct::Tls(TlsPick::Ca));
    b.press(DatabasesAct::Submit);
    assert_eq!(b.key(), Some("azworkspace-databases-ca-empty"));
    b.st.drafts.set(DatabaseField::CaFile, &file.display().to_string());
    b.press(DatabasesAct::Submit);
    assert_eq!((b.key(), b.servers.calls().len()), (Some("azworkspace-databases-ca-unread"), 0));
    std::fs::write(&file, "no certificate").unwrap();
    b.press(DatabasesAct::Submit);
    assert_eq!((b.key(), b.servers.calls().len()), (Some("azworkspace-databases-ca-invalid"), 0));
    std::fs::write(&file, pem).unwrap();
    b.press(DatabasesAct::Submit);
    assert_eq!((b.key(), b.model.databases.list[0].tls.clone()), (Some("azworkspace-databases-done"), DbTls::Ca(pem.to_string())));
    assert_eq!(b.servers.bound("pages-vm-1", SITE).map(|plan| plan.tls), Some(DbTls::Ca(pem.to_string())));
}

#[test]
fn a_website_leaves_the_list_only_when_every_server_forgot_the_password() {
    let mut b = bench();
    b.add(PASSWORD);
    let id = b.model.databases.list[0].id.clone();
    b.servers.set_silent("pages-vm-2", true);
    b.press(DatabasesAct::Disconnect { id: id.clone(), host: SITE.to_string() });
    assert_eq!((b.key(), b.missed()), (Some("azworkspace-databases-still-there"), vec!["pages-vm-2".to_string()]));
    assert!(!b.servers.has_secret("pages-vm-1", SITE) && b.servers.has_secret("pages-vm-2", SITE));
    // Remove asks the same servers, and the database stays while one of them has it
    b.press(DatabasesAct::Remove(id.clone()));
    assert_eq!((b.key(), b.model.databases.list.len()), (Some("azworkspace-databases-still-there"), 1));
    b.servers.set_silent("pages-vm-2", false);
    b.press(DatabasesAct::Remove(id));
    assert_eq!((b.key(), b.model.databases.list.len()), (None, 0));
    assert!(!b.servers.has_secret("pages-vm-2", SITE));
}

#[test]
fn a_page_that_moved_away_does_not_leave_the_password_on_its_old_servers() {
    let mut b = bench();
    b.add(PASSWORD);
    let id = b.model.databases.list[0].id.clone();
    b.model.pages.list.retain(|page| page.address != SITE);
    b.press(DatabasesAct::Disconnect { id, host: SITE.to_string() });
    assert!(b.model.databases.list[0].bindings.is_empty());
    assert!(!b.servers.has_secret("pages-vm-1", SITE) && !b.servers.has_secret("pages-vm-2", SITE));
}

#[test]
fn a_statement_is_turned_off_on_the_servers_and_a_silent_one_is_named() {
    let mut b = bench();
    b.add(PASSWORD);
    b.press(DatabasesAct::Sheet(DatabaseSheet::Statements { host: SITE.to_string() }));
    let first = b.st.statements[SITE][0].clone();
    b.press(DatabasesAct::Statement { host: SITE.to_string(), id: first.id.clone(), on: false });
    assert_eq!(b.key(), Some("azworkspace-databases-stmt-disabled-done"));
    assert_ne!(b.st.statements[SITE][0].state, first.state);
    b.servers.set_silent("pages-vm-2", true);
    b.press(DatabasesAct::Statement { host: SITE.to_string(), id: first.id, on: true });
    assert_eq!((b.key(), b.said.as_ref().and_then(|w| w.get("servers"))), (Some("azworkspace-databases-missed"), Some("pages-vm-2")));
}

#[test]
fn a_newer_reading_of_the_log_replaces_the_last_whole_check() {
    let mut b = bench();
    b.add(PASSWORD);
    let host = || SITE.to_string();
    b.press(DatabasesAct::Sheet(DatabaseSheet::Audit { host: host() }));
    b.press(DatabasesAct::VerifyAudit { host: host() });
    assert!(b.st.audit_verify[SITE].iter().all(|(_, verify)| verify.as_ref().is_ok_and(|verify| verify.ok)));
    b.servers.tamper_audit("pages-vm-1", SITE, 1);
    b.press(DatabasesAct::LoadAudit { host: host() });
    assert!(!b.st.audit_verify.contains_key(SITE));
    assert_eq!(b.st.audit[SITE][0].1.as_ref().map(|log| log.broken_at), Ok(Some(1)));
    b.press(DatabasesAct::ExportAudit { server: "pages-vm-2".to_string(), host: host(), format: AuditFormat::Csv });
    assert!(b.copied[0].starts_with("seq,at,") && !b.copied[0].contains(PASSWORD));
    b.servers.set_silent("pages-vm-2", true);
    b.press(DatabasesAct::ExportAudit { server: "pages-vm-2".to_string(), host: host(), format: AuditFormat::Csv });
    assert_eq!((b.copied.len(), b.key()), (1, Some("azworkspace-databases-backend-unreachable")));
}

#[test]
fn a_closed_form_has_no_password_and_every_sheet_has_a_name() {
    let mut b = bench();
    b.press(DatabasesAct::Sheet(DatabaseSheet::Add));
    b.fill("Blog", "db.example.net", PASSWORD);
    assert!(!format!("{:?}", b.st).contains(PASSWORD), "no Debug output holds it");
    b.press(DatabasesAct::Back);
    assert!(b.st.drafts.password.expose().is_empty() && b.sheet.is_none());
    let id = || "db-0".to_string();
    let host = || SITE.to_string();
    let sheets = [DatabaseSheet::Add, DatabaseSheet::Change { id: id() }, DatabaseSheet::Site { id: id() }, DatabaseSheet::Remove { id: id() }, DatabaseSheet::Statements { host: host() }, DatabaseSheet::Audit { host: host() }];
    let names: std::collections::BTreeSet<&str> = sheets.iter().map(name).collect();
    assert_eq!(names.len(), sheets.len());
}
