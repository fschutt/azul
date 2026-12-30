//! The relay of a domain: the sheet, the test from the server, switching on and off, the keys and the
//! file. The server is a stand-in that writes down every script and every list of relays it gets.
//! Nothing here reaches a real relay.

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use azul_appkit::azlin_config::AzlinConfig;
use azul_storage::testing::TempDir;
use azworkspace_core::{
    admin_model::{sample, KeyOpens, Lock, TakesOrders},
    server_orders::{Known, Number, ServerId},
    ssh::{HostKey, Output, SshTransport, Target},
    words::Outcome,
};

use super::*;
use crate::{
    ws_e2e::made_key,
    ws_fakes::{SampleDoor, SampleSsh},
    ws_mail_fakes::{Port25Sample, RelaySample},
    ws_mail_work::{MailAct, MailDrafts},
};

const NOWHERE: &str = "/azworkspace-test-nothing-is-written-here";
const KEY: &str = "relay-key-AAAA1111";
const USER: &str = "postmaster@mg.example.org";

/// The sample server that writes down every script.
struct Wire {
    inner: SampleSsh,
    scripts: Mutex<Vec<String>>,
    door: Arc<SampleDoor>,
}

impl Wire {
    fn new(relay: RelaySample) -> Arc<Wire> {
        Arc::new(Wire { inner: SampleSsh::with_relay(relay), scripts: Mutex::new(Vec::new()), door: Arc::default() })
    }

    /// The host and the key of each relay, one list for each order.
    fn lists(&self) -> Vec<Vec<(String, String)>> {
        self.door.relays_given().iter().map(|list| list.iter().map(|(entry, secret)| (entry.host.clone(), secret.expose().to_string())).collect()).collect()
    }

    fn scripts(&self) -> Vec<String> {
        self.scripts.lock().expect("the list").clone()
    }
}

impl SshTransport for Wire {
    fn scan_host_key(&self, host: &str, port: u16) -> Outcome<HostKey> {
        self.inner.scan_host_key(host, port)
    }

    fn run(&self, target: &Target, script: &str, timeout: Duration) -> Outcome<Output> {
        self.scripts.lock().expect("the list").push(script.to_string());
        self.inner.run(target, script, timeout)
    }
}

/// The sample workspace with the key of its mail server: nothing is written.
fn window_on(wire: &Arc<Wire>) -> Ws {
    let mut workspace = sample();
    if let Some(server) = workspace.servers.first_mut() {
        server.key = Some(made_key());
    }
    let mut ws = Ws::with(PathBuf::from(NOWHERE), workspace, Limits::default(), Services::sample(), None);
    ws.services.ssh = wire.clone();
    ws.services.door = wire.door.clone();
    ws
}

fn window() -> (Ws, Arc<Wire>) {
    let wire = Wire::new(RelaySample::Ready);
    (window_on(&wire), wire)
}

/// A window that writes its settings into `dir`, as a real run does (the server is still a stand-in).
fn window_writing(dir: &TempDir) -> (Ws, Arc<Wire>) {
    let (mut ws, wire) = window();
    ws.dir = dir.0.clone();
    ws.services.sample_dns = None;
    ws.proof.given();
    (ws, wire)
}

/// A press with the work done at once, as the worker does it. The effects that are not work are
/// returned.
fn press_act(ws: &mut Ws, what: Act) -> Vec<Effect> {
    let mut others = Vec::new();
    let mut queue: Vec<WsJob> = Vec::new();
    for effect in crate::ws_actions::reduce(ws, what) {
        match effect {
            Effect::Job(job) => queue.push(*job),
            other => others.push(other),
        }
    }
    while let Some(next_job) = queue.pop() {
        let answer = ws_jobs::run(next_job, &ws.limits);
        ws.running = ws.running.saturating_sub(1);
        let next = ws_jobs::apply(ws, answer);
        ws.running += next.jobs.len();
        queue.extend(next.jobs);
    }
    others
}

fn press(ws: &mut Ws, what: RelayAct) -> Vec<Effect> {
    press_act(ws, act(what))
}

/// Opens the sheet for `domain`, chooses a service (`None`: "My own relay") and types the login.
fn fill(ws: &mut Ws, domain: &str, choice: Option<&str>) {
    press(ws, RelayAct::Open(domain.to_string()));
    press(ws, RelayAct::Pick(choice.map(str::to_string)));
    if choice.is_none() {
        ws.drafts.mail.set(MailField::RelayHost, "smtp.example.net");
    }
    ws.drafts.mail.set(MailField::RelayUser, if choice.is_none() { "sender" } else { USER });
    ws.drafts.mail.set(MailField::RelaySecret, KEY);
}

fn said(ws: &Ws) -> Said {
    ws.mail_ui.relay.form.as_ref().expect("an open form").said.clone()
}

fn notice(ws: &Ws) -> Option<&str> {
    ws.notice.as_ref().map(|w| w.key.as_str())
}

fn keyed(ws: &Ws, domain: &str) -> Option<String> {
    RelaySecret::load(ws.services.keyring.as_ref(), domain).expect("the key store").map(|s| s.expose().to_string())
}

fn add_second_domain(ws: &mut Ws) {
    ws.workspace.add_domain("example.net", &Limits::default()).expect("a second domain");
}

fn only_one_look(wire: &Wire) {
    let scripts = wire.scripts();
    assert_eq!(scripts.len(), 1, "one look and nothing else");
    assert!(scripts[0].contains("AZPROBE"));
    assert!(wire.lists().is_empty(), "the mail server got no list");
}

/// A list as [`Wire::lists`] shows it.
fn list(relays: &[(&str, &str)]) -> Vec<(String, String)> {
    relays.iter().map(|(host, key)| (host.to_string(), key.to_string())).collect()
}

// ---- the sheet ----

#[test]
fn the_sheet_opens_for_a_known_domain_with_nothing_chosen_and_for_no_other() {
    let (mut ws, _) = window();
    press(&mut ws, RelayAct::Open("nowhere.example".to_string()));
    assert!(matches!(ws.sheet, Sheet::None) && ws.mail_ui.relay.form.is_none());
    press(&mut ws, RelayAct::Open("example.org".to_string()));
    assert!(matches!(ws.sheet, Sheet::Mail(MailSheet::Relay)));
    let form = ws.mail_ui.relay.form.clone().expect("a form");
    assert_eq!((form.domain.as_str(), form.choice, form.said), ("example.org", Choice::Unchosen, Said::Nothing));
}

#[test]
fn choosing_a_service_takes_its_first_host_and_port_and_forgets_what_was_typed_for_the_other() {
    let (mut ws, _) = window();
    fill(&mut ws, "example.org", Some("mailgun"));
    let form = ws.mail_ui.relay.form.clone().expect("a form");
    assert_eq!((form.choice, form.host.as_str(), form.port), (Choice::Preset("mailgun".to_string()), "smtp.mailgun.org", 587));
    assert_eq!(ws.drafts.mail.get(MailField::RelayUser), USER);
    // another service: the login of the first is gone
    press(&mut ws, RelayAct::Pick(Some("brevo".to_string())));
    assert!(ws.drafts.mail.get(MailField::RelayUser).is_empty() && ws.drafts.mail.get(MailField::RelaySecret).is_empty());
    // "My own relay": the port list is the one for an own relay
    press(&mut ws, RelayAct::Pick(None));
    let form = ws.mail_ui.relay.form.clone().expect("a form");
    assert_eq!((form.choice, form.port), (Choice::Own, 587));
    press(&mut ws, RelayAct::Port(2525));
    assert_eq!(ws.mail_ui.relay.form.as_ref().map(|f| f.port), Some(2525));
    press(&mut ws, RelayAct::Port(25));
    assert_eq!(ws.mail_ui.relay.form.as_ref().map(|f| f.port), Some(2525), "port 25 is not offered");
}

#[test]
fn only_a_host_and_a_port_of_the_service_can_be_chosen() {
    let (mut ws, _) = window();
    fill(&mut ws, "example.org", Some("mailgun"));
    press(&mut ws, RelayAct::Host("smtp.eu.mailgun.org".to_string()));
    assert_eq!(ws.mail_ui.relay.form.as_ref().map(|f| f.host.as_str()), Some("smtp.eu.mailgun.org"));
    press(&mut ws, RelayAct::Host("evil.example.com".to_string()));
    assert_eq!(ws.mail_ui.relay.form.as_ref().map(|f| f.host.as_str()), Some("smtp.eu.mailgun.org"));
    press(&mut ws, RelayAct::Port(2525));
    press(&mut ws, RelayAct::Port(9999));
    assert_eq!(ws.mail_ui.relay.form.as_ref().map(|f| f.port), Some(2525));
}

#[test]
fn the_pages_of_the_service_open_only_when_they_are_https_and_only_for_a_service() {
    let (mut ws, _) = window();
    fill(&mut ws, "example.org", Some("mailgun"));
    let opened = press(&mut ws, RelayAct::OpenSignup);
    assert!(matches!(opened.as_slice(), [Effect::OpenUrl(url)] if url.starts_with("https://")), "{opened:?}");
    let docs = press(&mut ws, RelayAct::OpenDocs);
    assert!(matches!(docs.as_slice(), [Effect::OpenUrl(url)] if url.starts_with("https://")), "{docs:?}");
    fill(&mut ws, "example.org", None);
    assert!(press(&mut ws, RelayAct::OpenSignup).is_empty(), "my own relay has no signup page");
    for preset in &mail_relay::RELAY_PRESETS {
        assert!(preset.signup_url.starts_with("https://") && preset.docs_url.starts_with("https://"), "{}", preset.id);
    }
}

#[test]
fn closing_the_sheet_by_a_button_or_by_the_dialog_forgets_the_login_and_the_form() {
    for by_button in [true, false] {
        let (mut ws, _) = window();
        fill(&mut ws, "example.org", Some("mailgun"));
        if by_button {
            press(&mut ws, RelayAct::Close);
        } else {
            // the dialog and the sheet of a phone close through this
            ws.close_sheet();
        }
        assert!(matches!(ws.sheet, Sheet::None), "{by_button}");
        assert!(ws.mail_ui.relay.form.is_none(), "{by_button}");
        assert!(ws.drafts.mail.get(MailField::RelaySecret).is_empty() && ws.drafts.mail.get(MailField::RelayUser).is_empty(), "{by_button}");
    }
}

#[test]
fn the_enter_key_in_a_field_of_the_relay_tests_the_relay_and_switches_nothing_on() {
    for field in [MailField::RelayHost, MailField::RelayUser, MailField::RelaySecret] {
        assert_eq!(crate::ws_mail_work::enter(field), Some(act(RelayAct::Test)), "{field:?}");
    }
}

#[test]
fn the_typed_texts_are_cut_to_what_a_relay_can_have() {
    let mut drafts = MailDrafts::default();
    drafts.set(MailField::RelaySecret, &"k".repeat(5000));
    drafts.set(MailField::RelayUser, &"u".repeat(5000));
    drafts.set(MailField::RelayHost, &"h".repeat(5000));
    assert_eq!(drafts.get(MailField::RelaySecret).chars().count(), mail_relay::MAX_SECRET_CHARS);
    assert_eq!(drafts.get(MailField::RelayUser).chars().count(), mail_relay::MAX_USER_CHARS);
    assert_eq!(drafts.get(MailField::RelayHost).chars().count(), 253);
}

// ---- the test from the server ----

#[test]
fn a_test_tells_what_the_relay_is_and_changes_nothing_on_the_server_or_in_the_key_store() {
    for (sample, expected) in [
        (RelaySample::Ready, RelayVerdict::Ready),
        (RelaySample::Blocked, RelayVerdict::PortBlocked),
        (RelaySample::WrongPassword, RelayVerdict::WrongPassword),
        (RelaySample::NoTls, RelayVerdict::NoTls),
    ] {
        let wire = Wire::new(sample);
        let mut ws = window_on(&wire);
        fill(&mut ws, "example.org", Some("mailgun"));
        press(&mut ws, RelayAct::Test);
        assert!(matches!(said(&ws), Said::Verdict(v, _) if v == expected), "{sample:?}: {:?}", said(&ws));
        only_one_look(&wire);
        assert!(ws.mail_ui.relay.settings.entries.is_empty(), "{sample:?}");
        assert_eq!(keyed(&ws, "example.org"), None, "{sample:?}");
        assert!(matches!(ws.sheet, Sheet::Mail(MailSheet::Relay)), "{sample:?}: the sheet stays open");
        assert_eq!(ws.running, 0);
    }
}

#[test]
fn a_server_that_cannot_be_reached_is_told_in_the_sheet_and_nothing_is_kept() {
    let wire = Wire::new(RelaySample::Down);
    let mut ws = window_on(&wire);
    fill(&mut ws, "example.org", Some("mailgun"));
    press(&mut ws, RelayAct::Test);
    assert!(matches!(said(&ws), Said::Failed(w) if w.key == "azworkspace-ssh-unreachable"), "{:?}", said(&ws));
    press(&mut ws, RelayAct::SwitchOn);
    assert!(matches!(said(&ws), Said::Failed(_)));
    assert!(ws.mail_ui.relay.settings.entries.is_empty());
    assert_eq!(keyed(&ws, "example.org"), None);
    assert_eq!(wire.scripts().len(), 2, "one try for each press and no repeat by itself");
}

#[test]
fn a_form_that_is_not_complete_says_what_is_missing_and_runs_nothing() {
    let (mut ws, wire) = window();
    press(&mut ws, RelayAct::Open("example.org".to_string()));
    press(&mut ws, RelayAct::Test);
    assert!(matches!(said(&ws), Said::Failed(w) if w.key == "azworkspace-relay-pick-first"));
    press(&mut ws, RelayAct::Pick(Some("mailgun".to_string())));
    ws.drafts.mail.set(MailField::RelayUser, USER);
    press(&mut ws, RelayAct::Test);
    assert!(matches!(said(&ws), Said::Failed(w) if w.key == "azworkspace-relay-secret-invalid"), "no key typed");
    ws.drafts.mail.set(MailField::RelaySecret, "key\nwith a break");
    press(&mut ws, RelayAct::SwitchOn);
    assert!(matches!(said(&ws), Said::Failed(w) if w.key == "azworkspace-relay-secret-invalid"), "a line break");
    ws.drafts.mail.set(MailField::RelaySecret, KEY);
    ws.drafts.mail.set(MailField::RelayUser, "");
    press(&mut ws, RelayAct::SwitchOn);
    assert!(matches!(said(&ws), Said::Failed(w) if w.key == "azworkspace-relay-setup-invalid"), "no user name");
    assert!(wire.scripts().is_empty(), "nothing reached the server");
}

#[test]
fn a_mail_server_without_its_key_cannot_be_asked() {
    let (mut ws, wire) = window();
    ws.workspace.servers[0].host_key = None;
    fill(&mut ws, "example.org", Some("mailgun"));
    press(&mut ws, RelayAct::Test);
    assert!(matches!(said(&ws), Said::Failed(w) if w.key == "azworkspace-relay-need-server"));
    assert!(wire.scripts().is_empty());
    assert_eq!(ws.running, 0);
}

// ---- switching on and off ----

#[test]
fn switching_on_a_ready_relay_gives_it_to_the_server_and_keeps_the_key_in_the_key_store() {
    let (mut ws, wire) = window();
    fill(&mut ws, "example.org", Some("mailgun"));
    press(&mut ws, RelayAct::SwitchOn);
    let scripts = wire.scripts();
    assert!(scripts.len() == 1 && scripts[0].contains("AZPROBE"), "the look, and no script for the change");
    assert_eq!(wire.lists(), [list(&[("smtp.mailgun.org", KEY)])]);
    let orders = ws.workspace.servers[0].orders;
    assert!(matches!(orders, azworkspace_core::admin_model::TakesOrders::Yes { .. }), "the number of the order is kept: {orders:?}");
    let entry = ws.mail_ui.relay.settings.for_domain("example.org").expect("the relay is set").clone();
    assert_eq!((entry.host.as_str(), entry.port, entry.username.as_str()), ("smtp.mailgun.org", 587, USER));
    assert_eq!(keyed(&ws, "example.org").as_deref(), Some(KEY));
    assert_eq!(notice(&ws), Some("azworkspace-relay-on"));
    assert!(matches!(ws.sheet, Sheet::None) && ws.mail_ui.relay.form.is_none());
    assert!(ws.drafts.mail.get(MailField::RelaySecret).is_empty());
    assert!(matches!(ws.mail_ui.relay.look_of("example.org").map(|l| &l.result), Some(Ok(RelayVerdict::Ready))));
}

fn spf_line(ws: &Ws, domain: &str) -> String {
    ws.workspace.domain(domain).and_then(|d| d.records.iter().find(|r| r.role == Role::Spf)).map(|r| r.value.clone()).expect("an SPF line")
}

#[test]
fn the_spf_line_of_a_domain_follows_its_relay() {
    let (mut ws, _) = window();
    assert_eq!(spf_line(&ws, "example.org"), "v=spf1 mx ~all");
    fill(&mut ws, "example.org", Some("mailgun"));
    press(&mut ws, RelayAct::SwitchOn);
    assert_eq!(spf_line(&ws, "example.org"), "v=spf1 mx include:mailgun.org ~all");
    let others = |ws: &Ws| ws.workspace.domain("example.org").is_some_and(|d| d.records.iter().all(|r| r.role == Role::Spf || r.state == State::Found));
    assert!(others(&ws), "what was found for the other lines stays");
    // a server that is set up again plans the lines anew
    let server = ws.workspace.domain("example.org").and_then(|d| d.mail_server.clone()).expect("a server");
    ws.workspace.plan_mail_records("example.org", &server).expect("planned");
    assert_eq!(spf_line(&ws, "example.org"), "v=spf1 mx include:mailgun.org ~all");
    press(&mut ws, RelayAct::SwitchOff("example.org".to_string()));
    assert_eq!(spf_line(&ws, "example.org"), "v=spf1 mx ~all");
}

/// At the start: in a workspace of several people the signed list says which relay a domain has, and the older settings of this computer do not.
#[test]
fn the_relay_of_this_computer_does_not_overwrite_the_one_of_the_list() {
    use azworkspace_core::team_file::{Place, TeamFile};
    let (mut ws, _) = window();
    fill(&mut ws, "example.org", Some("mailgun"));
    press(&mut ws, RelayAct::SwitchOn);
    assert!(ws.workspace.set_spf_include("example.org", Some("spf.example.net")), "somebody else chose another one");
    ws.team.file = Some(TeamFile::new(Place::Folder(NOWHERE.to_string()), "a1", "key"));
    plan_all_spf(&mut ws);
    assert_eq!(spf_line(&ws, "example.org"), "v=spf1 mx include:spf.example.net ~all");
    ws.team.file = None;
    plan_all_spf(&mut ws);
    assert_eq!(spf_line(&ws, "example.org"), "v=spf1 mx include:mailgun.org ~all");
    // she shares it anew, and another computer has the settings of the relay
    ws.mail_ui.relay.settings = RelaySettings::default();
    plan_all_spf(&mut ws);
    assert_eq!(spf_line(&ws, "example.org"), "v=spf1 mx include:mailgun.org ~all");
}

#[test]
fn a_relay_that_is_not_ready_is_not_switched_on() {
    for sample in [RelaySample::Blocked, RelaySample::WrongPassword, RelaySample::NoTls] {
        let wire = Wire::new(sample);
        let mut ws = window_on(&wire);
        fill(&mut ws, "example.org", Some("mailgun"));
        press(&mut ws, RelayAct::SwitchOn);
        only_one_look(&wire);
        assert!(matches!(said(&ws), Said::Verdict(v, _) if v != RelayVerdict::Ready), "{sample:?}");
        assert!(ws.mail_ui.relay.settings.entries.is_empty(), "{sample:?}");
        assert_eq!(keyed(&ws, "example.org"), None, "{sample:?}");
        assert!(ws.notice.is_none(), "{sample:?}");
    }
}

#[test]
fn a_mail_server_that_refuses_the_order_leaves_the_relay_off() {
    let wire = Wire::new(RelaySample::Ready);
    let mut ws = window_on(&wire);
    ws.services.door = Arc::new(SampleDoor::refusing(Words::new("azworkspace-orders-not-yet")));
    fill(&mut ws, "example.org", Some("mailgun"));
    press(&mut ws, RelayAct::SwitchOn);
    assert!(matches!(said(&ws), Said::Failed(words) if words.key == "azworkspace-orders-not-yet"), "{:?}", said(&ws));
    assert!(ws.mail_ui.relay.settings.entries.is_empty());
    assert_eq!(keyed(&ws, "example.org"), None);
}

#[test]
fn switching_off_puts_the_direct_way_back_and_takes_the_key_out_of_the_key_store() {
    let (mut ws, wire) = window();
    fill(&mut ws, "example.org", Some("mailgun"));
    press(&mut ws, RelayAct::SwitchOn);
    press(&mut ws, RelayAct::SwitchOff("example.org".to_string()));
    assert_eq!(wire.scripts().len(), 1, "no look is made when a relay is taken off");
    assert_eq!(wire.lists(), [list(&[("smtp.mailgun.org", KEY)]), Vec::new()]);
    assert!(ws.mail_ui.relay.settings.entries.is_empty());
    assert_eq!(keyed(&ws, "example.org"), None);
    assert!(ws.mail_ui.relay.look_of("example.org").is_none());
    assert_eq!(notice(&ws), Some("azworkspace-relay-direct-again"));
    assert_eq!(ws.mail_ui.relay.pending, None);
}

#[test]
fn the_relay_of_another_domain_stays_when_one_is_switched_on_changed_or_off() {
    let (mut ws, wire) = window();
    add_second_domain(&mut ws);
    fill(&mut ws, "example.net", None);
    press(&mut ws, RelayAct::SwitchOn);
    fill(&mut ws, "example.org", Some("mailgun"));
    press(&mut ws, RelayAct::SwitchOn);
    assert_eq!(wire.lists().pop().expect("a list"), list(&[("smtp.example.net", KEY), ("smtp.mailgun.org", KEY)]));
    assert_eq!(ws.mail_ui.relay.settings.entries.len(), 2);
    // example.org changes to another service: its old relay is replaced, the other stays
    fill(&mut ws, "example.org", Some("brevo"));
    ws.drafts.mail.set(MailField::RelayUser, "login@example.org");
    ws.drafts.mail.set(MailField::RelaySecret, "brevo-key-CCCC3333");
    press(&mut ws, RelayAct::SwitchOn);
    assert_eq!(wire.lists().pop().expect("a list"), list(&[("smtp.example.net", KEY), ("smtp-relay.brevo.com", "brevo-key-CCCC3333")]));
    assert_eq!(ws.mail_ui.relay.settings.entries.len(), 2);
    // example.org goes back to direct: only the other relay remains on the server and in the key store
    press(&mut ws, RelayAct::SwitchOff("example.org".to_string()));
    assert_eq!(wire.lists().pop().expect("a list"), list(&[("smtp.example.net", KEY)]));
    assert_eq!(ws.mail_ui.relay.settings.entries.len(), 1);
    assert_eq!(keyed(&ws, "example.org"), None);
    assert_eq!(keyed(&ws, "example.net").as_deref(), Some(KEY));
}

#[test]
fn a_key_that_is_missing_from_the_key_store_is_told_by_domain_before_anything_runs() {
    let (mut ws, wire) = window();
    add_second_domain(&mut ws);
    let other = RelayEntry::new("example.net", None, "smtp.example.net", 587, "sender", &Limits::default()).expect("an entry");
    ws.mail_ui.relay.settings.set(other).expect("set");
    fill(&mut ws, "example.org", Some("mailgun"));
    press(&mut ws, RelayAct::SwitchOn);
    assert!(matches!(said(&ws), Said::Failed(w) if w.key == "azworkspace-relay-secret-missing" && w.get("domain") == Some("example.net")), "{:?}", said(&ws));
    assert!(wire.scripts().is_empty());
    assert_eq!(keyed(&ws, "example.org"), None);
    // the test of a saved relay says the same, in the notice
    press(&mut ws, RelayAct::Close);
    press(&mut ws, RelayAct::TestSaved("example.net".to_string()));
    let look = ws.mail_ui.relay.look_of("example.net").expect("a look");
    assert!(matches!(&look.result, Err(w) if w.key == "azworkspace-relay-secret-missing"));
}

/// The test is a script. The key of this computer opens a shell for it, and the workspace is saved before that with a note to close it again.
#[test]
fn the_shell_for_the_test_of_a_relay_closes_after_it() {
    let (mut ws, wire) = window();
    let known = Known { server: ServerId([7; 32]), last: Number::new(1), changed: Number::NONE };
    ws.workspace.servers[0].orders = TakesOrders::Yes { known, lock: Lock::Open, opens: KeyOpens::OnlyOrders };
    let id = ws.workspace.servers[0].id.clone();
    fill(&mut ws, "example.org", Some("mailgun"));
    assert!(press(&mut ws, RelayAct::Test).contains(&Effect::Save));
    let told: Vec<&str> = wire.door.ssh_keys().iter().map(|(what, ..)| *what).collect();
    assert_eq!((told, wire.scripts().len()), (vec!["opens a shell", "opens only orders"], 1));
    assert_eq!((ws_orders::opens_noted(&ws, &id), ws.ssh_ui.shells.len()), (KeyOpens::OnlyOrders, 0));
}

#[test]
fn a_saved_relay_is_tested_with_the_key_of_the_key_store() {
    let (mut ws, wire) = window();
    fill(&mut ws, "example.org", Some("mailgun"));
    press(&mut ws, RelayAct::SwitchOn);
    press(&mut ws, RelayAct::TestSaved("example.org".to_string()));
    let scripts = wire.scripts();
    assert_eq!(scripts.len(), 2);
    assert!(scripts[1].contains("AZPROBE") && scripts[1].contains(KEY));
    assert!(matches!(ws.mail_ui.relay.look_of("example.org").map(|l| &l.result), Some(Ok(RelayVerdict::Ready))));
    assert_eq!(ws.mail_ui.relay.pending, None);
}

#[test]
fn a_press_while_work_runs_does_nothing() {
    let (mut ws, wire) = window();
    fill(&mut ws, "example.org", Some("mailgun"));
    ws.running = 1;
    let effects = crate::ws_actions::reduce(&mut ws, act(RelayAct::Test));
    assert!(effects.is_empty());
    let effects = crate::ws_actions::reduce(&mut ws, act(RelayAct::SwitchOn));
    assert!(effects.is_empty());
    assert!(wire.scripts().is_empty());
}

#[test]
fn the_include_of_the_service_is_copied_and_a_service_without_one_says_so() {
    let (mut ws, _) = window();
    fill(&mut ws, "example.org", Some("mailgun"));
    press(&mut ws, RelayAct::SwitchOn);
    let copied = press(&mut ws, RelayAct::CopyInclude("example.org".to_string()));
    let include = mail_relay::preset("mailgun").and_then(|p| p.spf_include).expect("mailgun has an include");
    assert!(matches!(copied.as_slice(), [Effect::CopySays(text, says)] if *text == format!("include:{include}") && says.key == "azworkspace-relay-include-copied"), "{copied:?}");
    let none = press(&mut ws, RelayAct::CopyInclude("example.net".to_string()));
    assert!(none.is_empty());
    assert_eq!(notice(&ws), Some("azworkspace-relay-no-include"));
}

// ---- the keys stay secret ----

#[test]
fn the_typed_key_is_in_no_debug_text_and_no_state_and_the_saved_key_only_in_the_key_store() {
    let (mut ws, wire) = window();
    fill(&mut ws, "example.org", Some("mailgun"));
    assert!(!format!("{:?}", ws.drafts.mail).contains(KEY));
    let state = crate::ws_e2e::state_json(&ws);
    assert!(!state.contains(KEY), "the state op shows no key");
    press(&mut ws, RelayAct::SwitchOn);
    assert!(!format!("{:?}", ws.mail_ui).contains(KEY));
    assert!(!crate::ws_e2e::state_json(&ws).contains(KEY));
    // the key goes into the text of the script and nowhere else of the call
    assert!(wire.scripts().iter().any(|s| s.contains(KEY)));
    assert!(!format!("{:?}", ws.notice).contains(KEY));
}

#[test]
fn the_settings_are_saved_without_the_key_and_read_back_and_a_sample_run_writes_nothing() {
    let dir = TempDir::new("relay-settings");
    let (mut ws, _) = window_writing(&dir);
    fill(&mut ws, "example.org", Some("mailgun"));
    press(&mut ws, RelayAct::SwitchOn);
    let text = std::fs::read_to_string(dir.0.join(FILE)).expect("the file is written");
    assert!(text.contains("example.org") && text.contains("smtp.mailgun.org"));
    assert!(!text.contains(KEY), "the file holds no key");
    let again = RelayUi::open(&dir.0);
    assert_eq!(again.settings, ws.mail_ui.relay.settings);
    assert!(again.unreadable.is_none());
    // a sample run writes nothing
    let (mut sample_run, _) = window();
    fill(&mut sample_run, "example.org", Some("mailgun"));
    press(&mut sample_run, RelayAct::SwitchOn);
    assert!(!std::path::Path::new(NOWHERE).join(FILE).exists());
    // switching off writes the empty list
    press(&mut ws, RelayAct::SwitchOff("example.org".to_string()));
    assert!(RelayUi::open(&dir.0).settings.entries.is_empty());
}

#[test]
fn a_settings_file_that_cannot_be_read_is_said_and_nothing_opens_over_it() {
    let dir = TempDir::new("relay-unreadable");
    std::fs::write(dir.0.join(FILE), "this is not the settings").expect("write");
    let ui = RelayUi::open(&dir.0);
    assert!(ui.unreadable.is_some() && ui.settings.entries.is_empty());
    let (mut ws, _) = window();
    ws.mail_ui.relay = ui;
    press(&mut ws, RelayAct::Open("example.org".to_string()));
    assert!(matches!(ws.sheet, Sheet::None), "the sheet does not open over a file that was not read");
    // a file that is too big is not read at all
    let big = TempDir::new("relay-big");
    std::fs::write(big.0.join(FILE), "x".repeat(usize::try_from(FILE_MAX).unwrap_or(0) + 1)).expect("write");
    assert!(RelayUi::open(&big.0).unreadable.is_some());
    // no file: the first start
    let none = TempDir::new("relay-none");
    assert_eq!(RelayUi::open(&none.0), RelayUi::default());
}

#[test]
fn a_setting_that_cannot_be_written_is_told_after_the_relay_is_on() {
    let dir = TempDir::new("relay-not-writable");
    let blocker = dir.0.join("not-a-folder");
    std::fs::write(&blocker, "a file").expect("write");
    let (mut ws, _) = window();
    ws.dir = blocker;
    ws.services.sample_dns = None;
    ws.proof.given();
    fill(&mut ws, "example.org", Some("mailgun"));
    press(&mut ws, RelayAct::SwitchOn);
    assert_eq!(notice(&ws), Some("azworkspace-relay-not-saved"));
    assert!(ws.mail_ui.relay.settings.for_domain("example.org").is_some());
}

// ---- the state op ----

#[test]
fn the_state_op_shows_the_relays_the_looks_and_the_form() {
    let (mut ws, _) = window();
    fill(&mut ws, "example.org", Some("mailgun"));
    press(&mut ws, RelayAct::Test);
    let state = crate::ws_mail_relay::state_json(&ws);
    assert_eq!(state["form"]["domain"], "example.org");
    assert_eq!(state["form"]["choice"], "mailgun");
    assert_eq!(state["form"]["said"], "ready");
    press(&mut ws, RelayAct::SwitchOn);
    let state = crate::ws_mail_relay::state_json(&ws);
    assert!(state["form"].is_null());
    assert_eq!(state["relays"][0]["domain"], "example.org");
    assert_eq!(state["relays"][0]["preset"], "mailgun");
    assert_eq!(state["looks"][0]["verdict"], "ready");
    assert_eq!(state["unreadable"], false);
    assert!(crate::ws_e2e::state_json(&ws).contains("\"relay\""));
}

// ---- the page and the sheet ----

fn manager(ws: Ws) -> Manager {
    let (config, _) = AzlinConfig::parse("{}");
    let mut m = Manager::for_test(PathBuf::from("/azworkspace-test-nothing-is-written-here/config.json"), config.updates);
    m.ws = ws;
    m
}

fn cards_dom(m: &Manager) -> Dom {
    pieces::column("", cards(m, &RefAny::new(())))
}

fn sheet_dom(ws: &Ws) -> Dom {
    sheet(ws, &RefAny::new(()))
}

fn has(dom: &Dom, ids: &[&str]) {
    for id in ids {
        assert!(crate::has_id(dom, id), "{id}");
    }
}

fn has_not(dom: &Dom, ids: &[&str]) {
    for id in ids {
        assert!(!crate::has_id(dom, id), "{id}");
    }
}

#[test]
fn the_card_of_a_domain_that_sends_directly_offers_a_relay() {
    let _words = crate::l10n::in_english();
    let (ws, _) = window();
    let dom = cards_dom(&manager(ws));
    has(&dom, &["workspace-relay-0", "workspace-relay-direct-0", "workspace-relay-setup-0"]);
    has_not(&dom, &["workspace-relay-through-0", "workspace-relay-test-0", "workspace-relay-off-0", "workspace-relay-need-server-0"]);
}

#[test]
fn the_card_of_a_domain_with_a_relay_has_its_checks_and_four_commands_and_sending_directly_asks() {
    let _words = crate::l10n::in_english();
    let (mut ws, _) = window();
    fill(&mut ws, "example.org", Some("mailgun"));
    press(&mut ws, RelayAct::SwitchOn);
    let list = domain_commands(&ws, 0, "example.org");
    let dangers: Vec<_> = list.all().filter(|(weight, _)| *weight == commands::Weight::Danger).collect();
    assert!(matches!(dangers.as_slice(), [(_, off)] if off.id == "workspace-relay-off-0" && matches!(&off.act, Act::Ask(_))));
    let dom = cards_dom(&manager(ws));
    has(&dom, &["workspace-relay-through-0", "workspace-relay-look-0", "workspace-relay-check-0-0", "workspace-relay-check-0-1", "workspace-relay-copy-0", "workspace-relay-test-0", "workspace-relay-change-0", "workspace-relay-off-0"]);
    has_not(&dom, &["workspace-relay-direct-0", "workspace-relay-setup-0"]);
}

#[test]
fn a_relay_of_a_service_that_wants_no_include_has_no_copy_button() {
    let _words = crate::l10n::in_english();
    let (mut ws, _) = window();
    let preset = mail_relay::RELAY_PRESETS.iter().find(|p| p.spf_include.is_none()).expect("a service without an include");
    fill(&mut ws, "example.org", Some(preset.id));
    press(&mut ws, RelayAct::SwitchOn);
    assert!(ws.mail_ui.relay.settings.for_domain("example.org").is_some(), "{:?}", said_or_notice(&ws));
    let dom = cards_dom(&manager(ws));
    has(&dom, &["workspace-relay-test-0", "workspace-relay-off-0"]);
    has_not(&dom, &["workspace-relay-copy-0"]);
}

fn said_or_notice(ws: &Ws) -> String {
    format!("{:?} / {:?}", ws.mail_ui.relay.form.as_ref().map(|f| f.said.clone()), ws.notice)
}

#[test]
fn a_domain_without_a_ready_mail_server_says_so_and_its_button_is_held_with_the_same_reason() {
    let _words = crate::l10n::in_english();
    let (mut ws, _) = window();
    ws.workspace.servers[0].host_key = None;
    let list = domain_commands(&ws, 0, "example.org");
    assert_eq!(list.find("workspace-relay-setup-0").map(|command| &command.held), Some(&commands::Held::Because("azworkspace-relay-need-server".to_string())));
    let dom = cards_dom(&manager(ws));
    has(&dom, &["workspace-relay-direct-0", "workspace-relay-need-server-0"]);
    has_not(&dom, &["workspace-relay-test-0"]);
}

#[test]
fn a_settings_file_that_was_not_read_shows_one_line_and_no_button() {
    let _words = crate::l10n::in_english();
    let (mut ws, _) = window();
    ws.mail_ui.relay.unreadable = Some(Words::new("azworkspace-relay-settings-unreadable"));
    let dom = cards_dom(&manager(ws));
    has(&dom, &["workspace-relay-unreadable-0"]);
    has_not(&dom, &["workspace-relay-setup-0", "workspace-relay-test-0"]);
}

#[test]
fn the_sheet_lists_the_eight_services_and_my_own_relay_first() {
    let _words = crate::l10n::in_english();
    let (mut ws, _) = window();
    press(&mut ws, RelayAct::Open("example.org".to_string()));
    let dom = sheet_dom(&ws);
    for preset in &mail_relay::RELAY_PRESETS {
        has(&dom, &[&format!("workspace-relay-pick-{}", preset.id)]);
    }
    has(&dom, &["workspace-relay-pick-own", "workspace-relay-close"]);
    has_not(&dom, &["workspace-relay-secret", "workspace-relay-test", "workspace-relay-switch-on"]);
}

#[test]
fn the_sheet_of_a_service_has_where_to_get_the_key_its_pages_the_ports_and_the_login() {
    let _words = crate::l10n::in_english();
    let (mut ws, _) = window();
    fill(&mut ws, "example.org", Some("mailgun"));
    let dom = sheet_dom(&ws);
    has(&dom, &["workspace-relay-get-key", "workspace-relay-signup", "workspace-relay-docs", "workspace-relay-host-us", "workspace-relay-host-eu", "workspace-relay-port-587", "workspace-relay-user", "workspace-relay-secret", "workspace-relay-test", "workspace-relay-switch-on", "workspace-relay-close"]);
    has_not(&dom, &["workspace-relay-host", "workspace-relay-said", "workspace-relay-failed"]);
    // a service with a fixed user name shows it instead of a field
    fill(&mut ws, "example.org", Some("sendgrid"));
    let dom = sheet_dom(&ws);
    has(&dom, &["workspace-relay-user-fixed"]);
    has_not(&dom, &["workspace-relay-user"]);
}

#[test]
fn the_sheet_of_my_own_relay_has_a_host_field_and_the_three_ports() {
    let _words = crate::l10n::in_english();
    let (mut ws, _) = window();
    fill(&mut ws, "example.org", None);
    let dom = sheet_dom(&ws);
    has(&dom, &["workspace-relay-host", "workspace-relay-port-587", "workspace-relay-port-465", "workspace-relay-port-2525", "workspace-relay-user", "workspace-relay-secret"]);
    has_not(&dom, &["workspace-relay-signup", "workspace-relay-docs", "workspace-relay-port-25"]);
}

#[test]
fn the_sheet_shows_what_the_test_said_and_what_is_running() {
    let _words = crate::l10n::in_english();
    let (mut ws, _) = window();
    fill(&mut ws, "example.org", Some("mailgun"));
    press(&mut ws, RelayAct::Test);
    has(&sheet_dom(&ws), &["workspace-relay-said", "workspace-relay-test", "workspace-relay-switch-on"]);
    ws.mail_ui.relay.form.as_mut().expect("a form").said = Said::Working;
    let dom = sheet_dom(&ws);
    has(&dom, &["workspace-relay-working"]);
    has_not(&dom, &["workspace-relay-said"]);
    ws.mail_ui.relay.form.as_mut().expect("a form").said = Said::Failed(Words::new("azworkspace-relay-secret-invalid"));
    has(&sheet_dom(&ws), &["workspace-relay-failed"]);
}

#[test]
fn the_card_of_port_25_offers_a_relay_only_while_the_port_is_shut_and_the_domain_has_none() {
    let _words = crate::l10n::in_english();
    let mut m = manager(window().0);
    let shut = |m: &Manager| pieces::column("", crate::ws_port25::card_of(m, &RefAny::new(())));
    // the port is not looked at yet
    has_not(&shut(&m), &["workspace-port25-use-relay"]);
    m.ws.services.door = Arc::new(SampleDoor::with_port25(Port25Sample::Shut));
    press_act(&mut m.ws, crate::ws_port25::act(crate::ws_port25::Port25Act::Probe));
    has(&shut(&m), &["workspace-port25-use-relay"]);
    // also after a provider was picked
    press_act(&mut m.ws, crate::ws_port25::act(crate::ws_port25::Port25Act::Provider(Some("hetzner".to_string()))));
    has(&shut(&m), &["workspace-port25-use-relay"]);
    // pressing it opens the sheet for the domain of the mail server
    press(&mut m.ws, RelayAct::Open("example.org".to_string()));
    assert!(matches!(m.ws.sheet, Sheet::Mail(MailSheet::Relay)));
    press(&mut m.ws, RelayAct::Close);
    // with a relay on, the card does not offer it again
    fill(&mut m.ws, "example.org", Some("mailgun"));
    press(&mut m.ws, RelayAct::SwitchOn);
    has_not(&shut(&m), &["workspace-port25-use-relay"]);
}

#[test]
fn every_button_of_the_relay_is_a_button_of_the_mail_tab() {
    for what in [RelayAct::Open("example.org".to_string()), RelayAct::Test, RelayAct::SwitchOn, RelayAct::Close] {
        assert!(matches!(act(what), Act::Mail(MailAct::Relay(_))));
    }
}

#[cfg(unix)]
#[test]
fn the_relay_settings_file_is_0600_in_a_folder_of_0700_under_umask_002() {
    use azul_storage::testing::{mode_bits, under_umask_002};

    under_umask_002(
        module_path!(),
        "the_relay_settings_file_is_0600_in_a_folder_of_0700_under_umask_002",
        |base| {
            let path = base.join("state").join("relay.json");
            run(Job::Keep { path: path.clone(), text: "{}".to_string() }, &Limits::default());
            assert_eq!(mode_bits(&path), 0o600, "the settings file");
            assert_eq!(mode_bits(path.parent().unwrap()), 0o700, "its folder");
        },
    );
}
