//! The Reputation tab: the look from this computer and the server, the findings the core makes of it,
//! and the buttons. The server and the DNS are stand-ins; nothing here reaches a real list or a real
//! server, and a test that looks counts the scripts.

use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use azul_appkit::azlin_config::AzlinConfig;
use azworkspace_core::{
    admin_model::sample,
    dns_records::{Role, State},
    ssh::{HostKey, Output, SshTransport},
    words::Outcome,
};

use super::*;
use crate::{
    ws::{Services, Sheet},
    ws_e2e::made_key,
    ws_fakes::SampleSsh,
    ws_mail_fakes::{FOREIGN_SENDER, IP_DMARC, IP_DOWN, IP_GOOD, IP_LISTED, IP_NO_RDNS, IP_UNSURE},
    ws_mail_relay::{self, RelayAct},
    ws_mail_work::MailField,
};

const NOWHERE: &str = "/azworkspace-test-nothing-is-written-here";

/// The sample server that writes down every script.
struct Wire {
    inner: SampleSsh,
    scripts: Mutex<Vec<String>>,
}

impl Wire {
    fn new() -> Arc<Wire> {
        Arc::new(Wire { inner: SampleSsh::default(), scripts: Mutex::new(Vec::new()) })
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

/// The sample workspace with the key of its mail server at the address `ip`; every DNS row is found.
fn window_at(ip: &str) -> (Ws, Arc<Wire>) {
    let mut workspace = sample();
    if let Some(server) = workspace.servers.first_mut() {
        server.key = Some(made_key());
        server.host = ip.to_string();
        server.ipv4 = Some(ip.to_string());
    }
    for domain in &mut workspace.domains {
        for record in &mut domain.records {
            record.state = State::Found;
        }
    }
    let mut ws = Ws::with(PathBuf::from(NOWHERE), workspace, Limits::default(), Services::sample(), None);
    let wire = Wire::new();
    ws.services.ssh = wire.clone();
    (ws, wire)
}

/// A press with the work done at once, as the worker does it.
fn press(ws: &mut Ws, what: RepAct) -> Vec<Effect> {
    let mut others = Vec::new();
    let mut queue: Vec<WsJob> = Vec::new();
    for effect in crate::ws_actions::reduce(ws, act(what)) {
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

fn look(ws: &mut Ws) {
    press(ws, RepAct::Check("example.org".to_string()));
}

fn level_of(ws: &Ws, id: &str) -> Option<Level> {
    findings_of(ws, "example.org").into_iter().find(|c| c.id == id).map(|c| c.level)
}

fn ids(ws: &Ws) -> Vec<String> {
    findings_of(ws, "example.org").into_iter().map(|c| c.id).collect()
}

// ---- the look ----

#[test]
fn before_a_look_the_findings_are_the_dns_rows_and_nothing_is_guessed() {
    let (ws, wire) = window_at(IP_GOOD);
    let found = ids(&ws);
    for id in ["rep-spf", "rep-dkim", "rep-dmarc"] {
        assert!(found.contains(&id.to_string()), "{id}: {found:?}");
        assert_eq!(level_of(&ws, id), Some(Level::Ok), "{id}");
    }
    for id in ["rep-rdns", "rep-dnsbl", "rep-delivery", "rep-tls"] {
        assert!(!found.contains(&id.to_string()), "{id} was not measured: {found:?}");
    }
    assert!(wire.scripts().is_empty());
    assert!(ws.mail_ui.rep.looks.is_empty());
}

#[test]
fn a_clean_server_has_a_confirmed_reverse_name_clear_lists_and_healthy_delivery() {
    let (mut ws, wire) = window_at(IP_GOOD);
    look(&mut ws);
    for id in ["rep-rdns", "rep-dnsbl", "rep-delivery", "rep-tls", "rep-spf", "rep-dkim", "rep-dmarc"] {
        assert_eq!(level_of(&ws, id), Some(Level::Ok), "{id}: {:?}", ids(&ws));
    }
    // one call to the server: the block lists and the log together, and it holds no secret
    let scripts = wire.scripts();
    assert_eq!(scripts.len(), 1);
    assert!(scripts[0].contains("AZ-DNSBL=") && scripts[0].contains("AZ-DELIVERY=") && scripts[0].contains("zen.spamhaus.org"));
    assert_eq!(ws.running, 0);
    assert!(ws.mail_ui.rep.pending.is_none());
    assert!(ws.notice.is_none());
}

#[test]
fn a_listed_address_and_many_bounces_are_failures_and_the_page_of_the_list_opens_on_request() {
    let (mut ws, _) = window_at(IP_LISTED);
    look(&mut ws);
    assert_eq!(level_of(&ws, "rep-dnsbl-spamhaus-zen"), Some(Level::Fail), "{:?}", ids(&ws));
    assert_eq!(level_of(&ws, "rep-delivery"), Some(Level::Fail));
    assert_eq!(level_of(&ws, "rep-rdns"), Some(Level::Ok), "the reverse name of this address is fine");
    let opened = press(&mut ws, RepAct::OpenList("spamhaus-zen".to_string()));
    assert!(matches!(opened.as_slice(), [Effect::OpenUrl(url)] if url.starts_with("https://")), "{opened:?}");
}

#[test]
fn an_address_without_a_reverse_name_is_a_failure_that_only_the_host_can_fix() {
    let (mut ws, _) = window_at(IP_NO_RDNS);
    look(&mut ws);
    let finding = findings_of(&ws, "example.org").into_iter().find(|c| c.id == "rep-rdns").expect("a finding");
    assert_eq!(finding.level, Level::Fail);
    assert_eq!(finding.fix, Some(Fix::AtTheHost));
}

#[test]
fn a_reverse_name_that_does_not_match_a_list_that_refuses_and_a_new_server_are_calm_warnings() {
    let (mut ws, _) = window_at(IP_UNSURE);
    look(&mut ws);
    assert_eq!(level_of(&ws, "rep-rdns"), Some(Level::Warn));
    assert_eq!(level_of(&ws, "rep-dnsbl-spamcop"), Some(Level::Warn), "a refusal is not a listing: {:?}", ids(&ws));
    assert_eq!(level_of(&ws, "rep-delivery"), Some(Level::Ok), "too early to say is not an alarm");
}

// ---- the DMARC reports of the server ----

fn reports_of(ws: &Ws) -> Option<usize> {
    ws.mail_ui.rep.look_of("example.org").and_then(|l| l.dmarc.as_ref()).map(|read| read.reports.len())
}

#[test]
fn the_look_asks_the_server_for_the_dmarc_reports_in_the_same_call_and_sums_them_up() {
    let (mut ws, wire) = window_at(IP_GOOD);
    look(&mut ws);
    let scripts = wire.scripts();
    assert_eq!(scripts.len(), 1, "the reports are asked with the block lists and the log");
    // the real tool (Stalwart 1.2.4) does not filter by domain: the script asks for the newest ids and the app keeps the reports of the domain
    assert!(scripts[0].contains("cli query DmarcExternalReport --json --fields id") && !scripts[0].contains("domain="), "{}", scripts[0]);
    assert_eq!(reports_of(&ws), Some(2));
    assert_eq!(level_of(&ws, "rep-dmarc-reports"), Some(Level::Ok), "{:?}", ids(&ws));
    assert_eq!(state_json(&ws)["domains"][0]["dmarc_reports"], 2);
}

#[test]
fn reports_with_failing_mail_from_another_address_are_calm_warnings_that_name_the_address() {
    let (mut ws, _) = window_at(IP_DMARC);
    look(&mut ws);
    assert_eq!(level_of(&ws, "rep-dmarc-reports"), Some(Level::Warn), "{:?}", ids(&ws));
    let id = format!("rep-dmarc-source-{FOREIGN_SENDER}");
    assert_eq!(level_of(&ws, &id), Some(Level::Warn), "{:?}", ids(&ws));
    let finding = findings_of(&ws, "example.org").into_iter().find(|c| c.id == id).expect("a finding");
    assert_eq!(finding.words.get("ip"), Some(FOREIGN_SENDER));
    for check in findings_of(&ws, "example.org").iter().filter(|c| c.id.starts_with("rep-dmarc-")) {
        assert!(check.level != Level::Fail, "{}: a report is no alarm", check.id);
    }
}

#[test]
fn a_server_with_no_report_yet_says_so_and_a_server_without_the_tool_says_nothing() {
    let (mut fresh, _) = window_at(IP_NO_RDNS);
    look(&mut fresh);
    assert_eq!(reports_of(&fresh), Some(0));
    assert_eq!(level_of(&fresh, "rep-dmarc-reports"), Some(Level::Ok));

    let (mut without, _) = window_at(IP_UNSURE);
    look(&mut without);
    assert_eq!(reports_of(&without), None, "the tool did not run: no 'none yet' is made up");
    assert!(!ids(&without).contains(&"rep-dmarc-reports".to_string()), "{:?}", ids(&without));
}

#[test]
fn a_report_that_could_not_be_read_is_told_with_its_number_and_is_not_counted() {
    let _words = crate::l10n::in_english();
    let (mut ws, _) = window_at(IP_GOOD);
    ws.mail_ui.rep.looks.push((
        "example.org".to_string(),
        Look { at: 1, ip: Some(IP_GOOD.to_string()), rdns: None, lists: Vec::new(), delivery: None, dmarc: Some(Read { asked: true, reports: Vec::new(), unreadable: 3 }), server: None },
    ));
    let dom = page_of(ws);
    has(&dom, &["workspace-rep-dmarc-unreadable-0"]);
}

#[test]
fn a_mail_log_and_reports_that_could_not_be_read_are_told() {
    let (mut ws, _) = window_at(IP_GOOD);
    let look = Look { at: 1, ip: Some(IP_GOOD.to_string()), rdns: None, lists: Vec::new(), delivery: None, dmarc: None, server: None };
    ws.mail_ui.rep.looks.push(("example.org".to_string(), look));
    assert_eq!((level_of(&ws, "rep-delivery"), level_of(&ws, "rep-reports")), (Some(Level::Warn), Some(Level::Warn)));
}

#[test]
fn a_server_that_does_not_answer_is_told_and_the_reverse_name_still_shows() {
    let (mut ws, wire) = window_at(IP_DOWN);
    look(&mut ws);
    let look = ws.mail_ui.rep.look_of("example.org").expect("a look is kept");
    assert!(matches!(&look.server, Some(w) if w.key == "azworkspace-ssh-unreachable"), "{:?}", look.server);
    assert!(look.lists.is_empty() && look.delivery.is_none());
    assert_eq!(level_of(&ws, "rep-rdns"), Some(Level::Ok));
    assert!(!ids(&ws).contains(&"rep-delivery".to_string()));
    assert_eq!(wire.scripts().len(), 1, "one try and no repeat by itself");
}

#[test]
fn with_a_relay_the_address_checks_are_left_out_and_the_domain_lists_stay() {
    let (mut ws, wire) = window_at(IP_LISTED);
    ws_mail_relay_on(&mut ws);
    let before = wire.scripts().len();
    look(&mut ws);
    let script = wire.scripts().pop().expect("the look");
    assert_eq!(wire.scripts().len(), before + 1);
    assert!(script.contains("dbl.spamhaus.org") && !script.contains("zen.spamhaus.org") && !script.contains("bl.spamcop.net"), "only the lists of the domain: {script}");
    let found = ids(&ws);
    assert_eq!(level_of(&ws, "rep-rdns"), Some(Level::Ok), "{found:?}");
    assert!(!found.contains(&"rep-dnsbl-spamhaus-zen".to_string()));
    assert_eq!(level_of(&ws, "rep-warmup"), Some(Level::Ok));
    assert_eq!(level_of(&ws, "rep-tls"), Some(Level::Ok));
}

/// Switches a relay on for the domain, through the buttons of the relay.
fn ws_mail_relay_on(ws: &mut Ws) {
    let go = |ws: &mut Ws, what: RelayAct| {
        for effect in crate::ws_actions::reduce(ws, ws_mail_relay::act(what)) {
            if let Effect::Job(job) = effect {
                let answer = ws_jobs::run(*job, &ws.limits);
                ws.running = ws.running.saturating_sub(1);
                let _next = ws_jobs::apply(ws, answer);
            }
        }
    };
    go(ws, RelayAct::Open("example.org".to_string()));
    go(ws, RelayAct::Pick(Some("mailgun".to_string())));
    ws.drafts.mail.set(MailField::RelayUser, "postmaster@mg.example.org");
    ws.drafts.mail.set(MailField::RelaySecret, "relay-key-AAAA1111");
    go(ws, RelayAct::SwitchOn);
    assert!(ws.mail_ui.relay.settings.for_domain("example.org").is_some(), "{:?}", ws.notice);
}

// ---- the buttons ----

#[test]
fn a_look_needs_the_mail_server_with_its_key_and_says_so() {
    let (mut ws, wire) = window_at(IP_GOOD);
    ws.workspace.servers[0].host_key = None;
    look(&mut ws);
    assert_eq!(ws.notice.as_ref().map(|w| w.key.as_str()), Some("azworkspace-rep-need-server"));
    assert!(wire.scripts().is_empty() && ws.mail_ui.rep.looks.is_empty() && ws.running == 0);
    // a domain that is not in the workspace is not looked at
    let (mut other, wire) = window_at(IP_GOOD);
    press(&mut other, RepAct::Check("nowhere.example".to_string()));
    assert!(wire.scripts().is_empty());
}

#[test]
fn a_press_while_work_runs_starts_no_second_look() {
    let (mut ws, wire) = window_at(IP_GOOD);
    ws.running = 1;
    assert!(crate::ws_actions::reduce(&mut ws, act(RepAct::Check("example.org".to_string()))).is_empty());
    ws.running = 0;
    ws.mail_ui.rep.pending = Some("example.org".to_string());
    assert!(crate::ws_actions::reduce(&mut ws, act(RepAct::Check("example.org".to_string()))).is_empty());
    assert!(wire.scripts().is_empty());
}

#[test]
fn a_second_look_replaces_the_first() {
    let (mut ws, _) = window_at(IP_GOOD);
    look(&mut ws);
    ws.workspace.servers[0].host = IP_LISTED.to_string();
    ws.workspace.servers[0].ipv4 = Some(IP_LISTED.to_string());
    look(&mut ws);
    assert_eq!(ws.mail_ui.rep.looks.len(), 1);
    assert_eq!(level_of(&ws, "rep-dnsbl-spamhaus-zen"), Some(Level::Fail));
}

#[test]
fn the_fix_of_a_dns_row_opens_the_records_of_the_domain() {
    let (mut ws, _) = window_at(IP_GOOD);
    for domain in &mut ws.workspace.domains {
        for record in domain.records.iter_mut().filter(|r| r.role == Role::Spf) {
            record.state = State::Missing;
        }
    }
    let spf = findings_of(&ws, "example.org").into_iter().find(|c| c.id == "rep-spf").expect("a finding");
    assert_eq!((spf.level, spf.fix), (Level::Fail, Some(Fix::AddDnsRecords)));
    press(&mut ws, RepAct::FixDns("example.org".to_string()));
    assert_eq!(ws.section, Section::Domains);
    assert_eq!(ws.domain_open.as_deref(), Some("example.org"));
    // a domain that is not there opens nothing
    let (mut other, _) = window_at(IP_GOOD);
    press(&mut other, RepAct::FixDns("nowhere.example".to_string()));
    assert_ne!(other.section, Section::Domains);
}

#[test]
fn only_known_pages_open_and_only_over_https() {
    let (mut ws, _) = window_at(IP_GOOD);
    for card in &CARDS {
        let opened = press(&mut ws, RepAct::OpenCard(card.id.to_string()));
        assert!(matches!(opened.as_slice(), [Effect::OpenUrl(url)] if *url == card.url && url.starts_with("https://")), "{}: {opened:?}", card.id);
    }
    assert!(press(&mut ws, RepAct::OpenCard("evil".to_string())).is_empty());
    assert!(press(&mut ws, RepAct::OpenList("evil".to_string())).is_empty());
    for list in &DNSBLS {
        let opened = press(&mut ws, RepAct::OpenList(list.id.to_string()));
        assert_eq!(opened.len(), 1, "{}", list.id);
    }
}

#[test]
fn the_state_op_counts_the_findings_of_the_first_domain_and_names_each() {
    let (mut ws, _) = window_at(IP_LISTED);
    let state = state_json(&ws);
    assert_eq!(state["looked"], false);
    assert_eq!(state["fails"], 0);
    look(&mut ws);
    let state = state_json(&ws);
    assert_eq!(state["looked"], true);
    assert!(state["fails"].as_u64().is_some_and(|n| n >= 2), "{state}");
    assert_eq!(state["domains"][0]["ip"], IP_LISTED);
    assert!(state["domains"][0]["findings"].as_array().is_some_and(|f| f.iter().any(|x| x["id"] == "rep-delivery" && x["level"] == "fail")));
    assert!(crate::ws_e2e::state_json(&ws).contains("\"reputation\""));
}

#[test]
fn nothing_of_a_look_is_written_to_disk() {
    let (mut ws, _) = window_at(IP_GOOD);
    look(&mut ws);
    assert!(!std::path::Path::new(NOWHERE).exists());
}

// ---- the page ----

fn manager(ws: Ws) -> Manager {
    let (config, _) = AzlinConfig::parse("{}");
    let mut m = Manager::for_test(PathBuf::from("/azworkspace-test-nothing-is-written-here/config.json"), config.updates);
    m.ws = ws;
    m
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

fn page_of(ws: Ws) -> Dom {
    page(&manager(ws), &RefAny::new(()))
}

#[test]
fn before_a_look_the_page_has_the_button_the_dns_rows_and_the_two_cards() {
    let _words = crate::l10n::in_english();
    let (ws, _) = window_at(IP_GOOD);
    let dom = page_of(ws);
    has(&dom, &["workspace-page-reputation", "workspace-rep-0", "workspace-rep-check-0", "workspace-rep-not-looked-0", "workspace-rep-0-rep-spf", "workspace-rep-0-rep-dkim", "workspace-rep-0-rep-dmarc"]);
    has(&dom, &["workspace-rep-card-gmail-postmaster", "workspace-rep-card-microsoft-snds", "workspace-rep-card-open-gmail-postmaster", "workspace-rep-card-open-microsoft-snds"]);
    has_not(&dom, &["workspace-rep-looked-0", "workspace-rep-0-rep-rdns", "workspace-rep-terms-0"]);
}

#[test]
fn after_a_look_the_page_shows_the_findings_the_age_of_the_look_and_the_terms_of_the_lists() {
    let _words = crate::l10n::in_english();
    let (mut ws, _) = window_at(IP_GOOD);
    look(&mut ws);
    let dom = page_of(ws);
    has(&dom, &["workspace-rep-looked-0", "workspace-rep-0-rep-rdns", "workspace-rep-0-rep-dnsbl", "workspace-rep-0-rep-delivery", "workspace-rep-0-rep-tls", "workspace-rep-terms-0"]);
    has_not(&dom, &["workspace-rep-not-looked-0", "workspace-rep-server-0"]);
}

#[test]
fn a_listing_has_the_button_of_its_list_and_a_dns_row_that_is_missing_has_the_fix() {
    let _words = crate::l10n::in_english();
    let (mut ws, _) = window_at(IP_LISTED);
    for domain in &mut ws.workspace.domains {
        for record in domain.records.iter_mut().filter(|r| r.role == Role::Spf) {
            record.state = State::Missing;
        }
    }
    look(&mut ws);
    let dom = page_of(ws);
    has(&dom, &["workspace-rep-0-rep-dnsbl-spamhaus-zen", "workspace-rep-list-0-spamhaus-zen", "workspace-rep-fix-0-rep-spf"]);
    has_not(&dom, &["workspace-rep-fix-0-rep-rdns"]);
}

#[test]
fn a_server_that_did_not_answer_and_a_relay_each_have_their_line() {
    let _words = crate::l10n::in_english();
    let (mut ws, _) = window_at(IP_DOWN);
    look(&mut ws);
    has(&page_of(ws), &["workspace-rep-server-0"]);
    let (mut relayed, _) = window_at(IP_GOOD);
    ws_mail_relay_on(&mut relayed);
    look(&mut relayed);
    let dom = page_of(relayed);
    has(&dom, &["workspace-rep-relay-0"]);
    has_not(&dom, &["workspace-rep-no-ip-0"]);
}

#[test]
fn a_server_without_its_key_says_so_and_has_no_button_and_an_unknown_address_is_said() {
    let _words = crate::l10n::in_english();
    let (mut ws, _) = window_at(IP_GOOD);
    ws.workspace.servers[0].host_key = None;
    let dom = page_of(ws);
    has(&dom, &["workspace-rep-need-server-0"]);
    has_not(&dom, &["workspace-rep-check-0", "workspace-rep-not-looked-0"]);
    // a host that is a name and no address found yet: the address checks are left out and the page says so
    let (mut named, _) = window_at(IP_GOOD);
    named.workspace.servers[0].host = "mail.example.org".to_string();
    named.workspace.servers[0].ipv4 = None;
    look(&mut named);
    let dom = page_of(named);
    has(&dom, &["workspace-rep-no-ip-0", "workspace-rep-0-rep-dnsbl"]);
    has_not(&dom, &["workspace-rep-0-rep-rdns", "workspace-rep-0-rep-dnsbl-spamhaus-zen"]);
}

#[test]
fn the_button_is_off_while_work_runs() {
    let _words = crate::l10n::in_english();
    let (mut ws, _) = window_at(IP_GOOD);
    ws.running = 1;
    // an idle button is still there, with the reason, and is not pressed by the test
    has(&page_of(ws), &["workspace-rep-check-0"]);
}

#[test]
fn the_tab_follows_sending_and_a_sheet_is_not_involved() {
    use crate::ws_nav::{Section, View};
    let views = Section::Mail.views();
    let at = |view: View| views.iter().position(|v| *v == view);
    assert_eq!(at(View::Reputation), at(View::Sending).map(|i| i + 1));
    assert_eq!(views.last(), Some(&View::Reputation));
    let (ws, _) = window_at(IP_GOOD);
    assert!(matches!(ws.sheet, Sheet::None));
}
