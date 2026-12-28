//! The Reputation tab of Mail: what a mailbox provider can see of the server before it lets the mail
//! into the inbox, said in plain words with a calm tip for each finding (`azworkspace_core::reputation`).
//!
//! One card per domain. Some findings come from what the app already knows: SPF, DKIM and DMARC are
//! rows of the last DNS check of the domain. The rest needs a look: the reverse name of the server
//! address (asked from this computer), the block lists and the delivery rates of the last day (asked
//! from the server, in one call over SSH). "Check now" makes the look. A look is made once and never
//! repeated by itself.
//!
//! With a relay for the domain the mail leaves from the addresses of the relay. The reverse name and
//! the address lists of the server then say nothing, and the card says so.
//!
//! Below the cards stand two explain-only cards: Gmail Postmaster Tools and Microsoft SNDS show a sender
//! their own reputation. Azlin does not sign in there. The card says what the service is and opens its
//! page in the browser.
//!
//! A look is kept in memory only. After a restart the card says it has not looked yet. The graphs of
//! Mail keep a history of the same numbers: the monitoring takes a look of its own now and then
//! ([`monitor_sources`]) and writes four numbers for each domain.

use std::sync::Arc;

use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    checks::{Check, Fix, Level},
    dns::DnsLookup,
    limits::Limits,
    metrics::{self, source::Source},
    rep_dmarc,
    rep_dmarc_server::Read,
    rep_dnsbl::{self, BlResult, BlStatus, DNSBLS},
    rep_look,
    reputation::{self, Delivery, Inputs, Rdns, CARDS},
    ssh::Target,
    vm::facts::reverse_dns_words,
    words::Words,
};

use crate::{
    ws::{Services, Ws},
    ws_actions::{work, Act, Effect},
    ws_jobs::{self, Next, WsJob},
    ws_look::{self, button, button_text, card, controls, dot, heading, idle_button, line_row, muted, plain},
    ws_mail_work::MailAct,
    ws_nav::Section,
    Manager,
};

/// What the card knows of the reputation.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct RepUi {
    /// The last look at each domain, in this run.
    pub(crate) looks: Vec<(String, Look)>,
    /// The domain whose look is running.
    pub(crate) pending: Option<String>,
}

impl RepUi {
    fn look_of(&self, domain: &str) -> Option<&Look> {
        self.looks.iter().find(|(d, _)| d == domain).map(|(_, l)| l)
    }
}

/// What one look found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Look {
    pub(crate) at: u64,
    /// The address of the server the look was about.
    pub(crate) ip: Option<String>,
    /// The reverse name, when it was asked.
    pub(crate) rdns: Option<Rdns>,
    /// What the block lists said.
    pub(crate) lists: Vec<BlResult>,
    /// The outcomes of the mail of the last day, when the log could be read.
    pub(crate) delivery: Option<Delivery>,
    /// The DMARC reports the server has read, when the server could be asked for them.
    pub(crate) dmarc: Option<Read>,
    /// Why the server could not be asked (the lists and the delivery rates are then missing).
    pub(crate) server: Option<Words>,
}

// ---- the work ----

/// One piece of work.
#[derive(Clone)]
pub(crate) enum Job {
    /// The look at one domain.
    Look { domain: String, ip: Option<String>, relay: bool, target: Target, services: Services },
}

/// What a job found.
#[derive(Clone, Debug)]
pub(crate) enum Answer {
    Looked { domain: String, look: Look },
}

fn job(job: Job) -> WsJob {
    WsJob::Mail(Box::new(crate::ws_mail_work::Job::Reputation(job)))
}

/// Runs `job`. Blocking.
pub(crate) fn run(job: Job, limits: &Limits) -> Answer {
    match job {
        Job::Look { domain, ip, relay, target, services } => {
            let look = look_at(&services, &target, &domain, ip, relay, limits);
            Answer::Looked { domain, look }
        }
    }
}

fn look_at(services: &Services, target: &Target, domain: &str, ip: Option<String>, relay: bool, limits: &Limits) -> Look {
    let found = rep_look::look(services.ssh.as_ref(), services.reverse_dns().as_ref(), target, domain, ip, relay, limits);
    Look { at: azul_appkit::update::unix_now(), ip: found.ip, rdns: found.rdns, lists: found.lists, delivery: found.delivery, dmarc: found.dmarc, server: found.server }
}

/// Puts an answer into the state.
pub(crate) fn apply(ws: &mut Ws, answer: Answer) -> Next {
    match answer {
        Answer::Looked { domain, look } => {
            let ui = &mut ws.mail_ui.rep;
            if ui.pending.as_deref() == Some(domain.as_str()) {
                ui.pending = None;
            }
            ui.looks.retain(|(d, _)| *d != domain);
            ui.looks.push((domain, look));
        }
    }
    Next::default()
}

// ---- what a button does ----

/// What a button of the card does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RepAct {
    /// Makes the look at a domain.
    Check(String),
    /// Opens the DNS records of a domain.
    FixDns(String),
    /// Opens the page of a block list (by its id).
    OpenList(String),
    /// Opens the page of an explain card (by its id).
    OpenCard(String),
}

/// The act of a button of the tab.
pub(crate) fn act(act: RepAct) -> Act {
    Act::Mail(MailAct::Reputation(act))
}

/// The address of the mail server of `domain`: the one the host check found, else the host if it is
/// an address.
fn server_ip(ws: &Ws, domain: &str) -> Option<String> {
    let server = ws.workspace.server(&ws_jobs::mail_server_of(ws, domain)?)?;
    server.ipv4.clone().or_else(|| server.host.parse::<std::net::IpAddr>().ok().map(|ip| ip.to_string()))
}

/// The way in to the mail server of `domain`, when it has its key and its confirmed code.
fn server_of(ws: &Ws, domain: &str) -> Option<Target> {
    let id = ws_jobs::mail_server_of(ws, domain)?;
    ws.workspace.server(&id)?.host_key.as_ref()?;
    ws_jobs::target_of(ws, &id)
}

/// The looks the monitoring takes now and then, as history for the graphs: one for each mail domain
/// whose server can be asked. The monitor asks each one at most every six hours.
pub(crate) fn monitor_sources(ws: &Ws) -> Vec<Arc<dyn Source>> {
    let relays: Vec<String> = ws.workspace.domains.iter().filter(|d| ws.mail_ui.relay.settings.for_domain(&d.name).is_some()).map(|d| d.name.clone()).collect();
    let dns: Arc<dyn DnsLookup> = Arc::from(ws.services.reverse_dns());
    metrics::source_reputation::sources(&crate::ws_monitor::readable(ws), &ws.known_hosts(), &crate::ws_monitor::ssh_of(ws), &dns, &relays)
}

/// `act` on the state.
pub(crate) fn reduce(ws: &mut Ws, what: RepAct, out: &mut Vec<Effect>) {
    match what {
        RepAct::Check(domain) => {
            if ws.running > 0 || ws.mail_ui.rep.pending.is_some() || ws.workspace.domain(&domain).is_none() {
                return;
            }
            let Some(target) = server_of(ws, &domain) else {
                ws.notice = Some(Words::new("azworkspace-rep-need-server"));
                return;
            };
            let relay = ws.mail_ui.relay.settings.for_domain(&domain).is_some();
            let ip = server_ip(ws, &domain);
            ws.mail_ui.rep.pending = Some(domain.clone());
            let services = ws.services.clone();
            work(ws, "azworkspace-busy-reputation", job(Job::Look { domain, ip, relay, target, services }), out);
        }
        RepAct::FixDns(domain) => {
            if ws.workspace.domain(&domain).is_some() {
                ws.open_section(Section::Domains);
                ws.tab = 1;
                crate::ws_cloudflare::open(ws, Some(domain));
            }
        }
        RepAct::OpenList(id) => {
            let url = DNSBLS.iter().find(|l| l.id == id).and_then(|l| l.facts.first()).map(|f| f.url);
            push_url(url, out);
        }
        RepAct::OpenCard(id) => push_url(CARDS.iter().find(|c| c.id == id).map(|c| c.url), out),
    }
}

/// Opens `url` only when it is an https address.
fn push_url(url: Option<&str>, out: &mut Vec<Effect>) {
    if let Some(url) = url.filter(|u| u.starts_with("https://")) {
        out.push(Effect::OpenUrl(url.to_string()));
    }
}

// ---- the findings ----

/// The findings of the card of `domain`, in the order the panel shows them.
pub(crate) fn findings_of(ws: &Ws, domain: &str) -> Vec<Check> {
    let Some(entry) = ws.workspace.domain(domain) else { return Vec::new() };
    let relay = ws.mail_ui.relay.settings.for_domain(domain).is_some();
    let look = ws.mail_ui.rep.look_of(domain);
    let ip = look.and_then(|l| l.ip.clone()).or_else(|| server_ip(ws, domain));
    let summary = look.and_then(|l| l.dmarc.as_ref()).map(|read| rep_dmarc::summarise(&read.reports));
    let inputs = Inputs {
        domain,
        server_ip: ip.as_deref(),
        relay,
        records: &entry.records,
        rdns: look.and_then(|l| l.rdns.as_ref()),
        lists: look.map_or(&[][..], |l| l.lists.as_slice()),
        dmarc: summary.as_ref(),
        delivery: look.and_then(|l| l.delivery.as_ref()),
        age_days: None,
    };
    let mut out = reputation::findings(&inputs);
    // the server was asked, and these two parts of its answer are missing: said, and not left out as if all were well
    if let Some(look) = look.filter(|l| l.server.is_none()) {
        if look.delivery.is_none() {
            out.push(Check::new("rep-delivery", Level::Warn, Words::new("azworkspace-rep-delivery-not-known")));
        }
        if look.dmarc.is_none() {
            out.push(Check::new("rep-reports", Level::Warn, Words::new("azworkspace-rep-reports-not-known")));
        }
    }
    out
}

fn level_name(level: Level) -> &'static str {
    match level {
        Level::Ok => "ok",
        Level::Warn => "warn",
        Level::Fail => "fail",
    }
}

/// The state as the state op shows it. `fails`, `warns` and `oks` count the findings of the first
/// domain.
pub(crate) fn state_json(ws: &Ws) -> serde_json::Value {
    let first = ws.workspace.domains.first().map(|d| findings_of(ws, &d.name)).unwrap_or_default();
    let count = |level: Level| first.iter().filter(|c| c.level == level).count();
    let domains: Vec<serde_json::Value> = ws
        .workspace
        .domains
        .iter()
        .map(|d| {
            let look = ws.mail_ui.rep.look_of(&d.name);
            serde_json::json!({
                "domain": d.name,
                "looked": look.is_some(),
                "ip": look.and_then(|l| l.ip.clone()),
                "dmarc_reports": look.and_then(|l| l.dmarc.as_ref()).map(|read| read.reports.len()),
                "findings": findings_of(ws, &d.name).iter().map(|c| serde_json::json!({ "id": c.id, "level": level_name(c.level) })).collect::<Vec<_>>(),
            })
        })
        .collect();
    serde_json::json!({
        "looked": ws.workspace.domains.first().is_some_and(|d| ws.mail_ui.rep.look_of(&d.name).is_some()),
        "fails": count(Level::Fail),
        "warns": count(Level::Warn),
        "oks": count(Level::Ok),
        "pending": ws.mail_ui.rep.pending.is_some(),
        "domains": domains,
    })
}

// ---- the page ----

/// How long ago `at` (seconds since 1970) was.
fn ago_of(at: u64) -> String {
    ws_look::ago_seconds(azul_appkit::update::unix_now().saturating_sub(at))
}

/// The page of the Reputation tab.
pub(crate) fn page(m: &Manager, app: &RefAny) -> Dom {
    let ws = &m.ws;
    let mut children: Vec<Dom> = ws.workspace.domains.iter().enumerate().map(|(i, d)| domain_card(ws, app, i, &d.name)).collect();
    children.push(ws_look::asked_dns());
    children.push(cards_of_providers(app));
    ws_look::frame_page("workspace-page-reputation", children)
}

fn domain_card(ws: &Ws, app: &RefAny, i: usize, domain: &str) -> Dom {
    let ui = &ws.mail_ui.rep;
    let busy = ws.running > 0 || ui.pending.is_some();
    let ready = server_of(ws, domain).is_some();
    let relay = ws.mail_ui.relay.settings.for_domain(domain).is_some();
    let look = ui.look_of(domain);
    let check_id = format!("workspace-rep-check-{i}");
    let check = if !ready {
        None
    } else if busy {
        Some(idle_button(app, "azworkspace-check-now", &check_id, act(RepAct::Check(domain.to_string())), "azworkspace-busy"))
    } else {
        Some(button(app, "azworkspace-check-now", &check_id, act(RepAct::Check(domain.to_string()))))
    };
    let mut top = vec![pieces::block("flex-grow: 1; min-width: 160px; font-weight: bold; font-size: 15px;", pieces::text(t_args("azworkspace-rep-title", &[("domain", Arg::from(domain))])))];
    top.extend(check);
    let mut children = vec![pieces::flex_row("gap: 10px; align-items: center; flex-wrap: wrap;", top)];
    if !ready {
        children.push(muted(&t("azworkspace-rep-need-server")).with_id(format!("workspace-rep-need-server-{i}").as_str()));
    }
    match look {
        Some(look) => children.push(muted(&t_args("azworkspace-health-looked", &[("ago", Arg::from(ago_of(look.at)))])).with_id(format!("workspace-rep-looked-{i}").as_str())),
        None if ready => children.push(muted(&t("azworkspace-rep-not-looked")).with_id(format!("workspace-rep-not-looked-{i}").as_str())),
        None => {}
    }
    if let Some(unreadable) = look.and_then(|l| l.dmarc.as_ref()).map(|read| read.unreadable).filter(|n| *n > 0) {
        children.push(muted(&t_args("azworkspace-rep-dmarc-skipped", &[("count", Arg::from(unreadable))])).with_id(format!("workspace-rep-dmarc-unreadable-{i}").as_str()));
    }
    if let Some(words) = look.and_then(|l| l.server.as_ref()) {
        children.push(pieces::flex_row("gap: 8px; align-items: flex-start;", vec![dot(Level::Warn), plain(&ws_look::say(words))]).with_id(format!("workspace-rep-server-{i}").as_str()));
    }
    if relay {
        children.push(muted(&t("azworkspace-rep-relay-note")).with_id(format!("workspace-rep-relay-{i}").as_str()));
    } else if look.is_some_and(|l| l.ip.is_none()) {
        children.push(muted(&t("azworkspace-rep-no-ip")).with_id(format!("workspace-rep-no-ip-{i}").as_str()));
    }
    for check in findings_of(ws, domain) {
        let reverse = check.id == "rep-rdns" && check.level != Level::Ok;
        children.push(finding_row(app, i, domain, &check, look));
        if reverse {
            children.extend(reverse_way(ws, domain).map(|words| muted(&ws_look::say(&words)).with_id(format!("workspace-rep-reverse-way-{i}").as_str())));
        }
    }
    if look.is_some_and(|l| !l.lists.is_empty()) {
        children.push(muted(&t(rep_dnsbl::TERMS)).with_id(format!("workspace-rep-terms-{i}").as_str()));
    }
    card(&format!("workspace-rep-{i}"), children)
}

/// One finding: its mark, its words and the button it may have.
/// Where the reverse name is set at the company of the mail server; none while the company is not known.
fn reverse_way(ws: &Ws, domain: &str) -> Option<Words> {
    let server = ws.workspace.server(&ws_jobs::mail_server_of(ws, domain)?)?;
    crate::ws_vm_measured::known_provider_of(ws, server).map(reverse_dns_words)
}

fn finding_row(app: &RefAny, i: usize, domain: &str, check: &Check, look: Option<&Look>) -> Dom {
    let mut end = Vec::new();
    if check.fix == Some(Fix::AddDnsRecords) {
        end.push(button(app, "azworkspace-rep-fix-dns", &format!("workspace-rep-fix-{i}-{}", check.id), act(RepAct::FixDns(domain.to_string()))));
    }
    // a listing: the page of the list opens on request
    if let Some(list) = look.and_then(|l| l.lists.iter().find(|r| check.id == format!("rep-dnsbl-{}", r.id) && matches!(r.status, BlStatus::Listed(_) | BlStatus::Refused))) {
        end.push(button_text(app, &t_args("azworkspace-rep-open-list", &[("list", Arg::from(list.name))]), &format!("workspace-rep-list-{i}-{}", list.id), act(RepAct::OpenList(list.id.to_string()))));
    }
    line_row(&format!("workspace-rep-{i}-{}", check.id), check.level, "", &ws_look::say(&check.words), end)
}

/// The two explain-only cards: where the big providers show a sender its reputation.
fn cards_of_providers(app: &RefAny) -> Dom {
    let mut children = vec![heading(&t("azworkspace-rep-cards-title"))];
    for entry in &CARDS {
        let mut inner = vec![pieces::block("font-weight: bold; font-size: 14px;", pieces::text(t(entry.title))), plain(&t(entry.body))];
        if entry.url.starts_with("https://") {
            inner.push(controls(vec![button_text(app, &t_args("azworkspace-rep-card-open", &[("title", Arg::from(t(entry.title)))]), &format!("workspace-rep-card-open-{}", entry.id), act(RepAct::OpenCard(entry.id.to_string())))]));
        }
        children.push(card(&format!("workspace-rep-card-{}", entry.id), inner));
    }
    pieces::column("gap: 10px; min-width: 0px;", children)
}

#[cfg(test)]
#[path = "ws_mail_reputation_test.rs"]
mod ws_mail_reputation_test;
