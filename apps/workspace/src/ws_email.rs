//! The flow "Email at your own domain": the mail of a domain on a server of one's own, in six steps.
//!
//! ```text
//! Domain        which domain it is; the app looks up who keeps its DNS (the list of companies is under "Advanced")
//! Server        which server holds the mail: one of the list, or a new one
//! Mail server   the mail program comes onto it
//! DNS records   what the domain needs, until the ones that mail cannot do without are found
//! Mailbox       the first one; its password is shown once
//! Done          how a mail app signs in
//! ```
//!
//! The answers and the open page are `Onboarding` of the core crate, saved with the workspace, so a restart loses none. This file has what
//! stands on each page and what its main button does; [`crate::ws_flow`] draws the frame round it.

use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    admin_model::{self, Mailbox, Page, Server, ServerRole, StepStatus},
    checks::{self, Check, Level},
    dns_records::{self, Expected, Need, Role, State},
    mail_today::{mail_today, MailToday},
    presets,
    words::Words,
};

use crate::{
    ws::{Field, Ws},
    ws_actions::{self, Act, Effect},
    ws_certificate, ws_dns,
    ws_flow::{self, Flow, FlowPage, Main, Press},
    ws_jobs::WsJob,
    ws_look::{self, button, code, controls, dot, field, grey_dot, heading, muted, plain, pressable},
    ws_picker::{self, Mode, Pick},
    ws_servers, Manager,
};

/// What the look at the typed domain says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Quick {
    #[default]
    Idle,
    Running,
    Good(Words),
    Problem(Words),
}

/// What the window knows of the flow while it runs.
#[derive(Clone, Debug, Default)]
pub(crate) struct Transient {
    pub(crate) quick: Quick,
    /// "Who looks after your domain?": what the look found and which way the page is on.
    pub(crate) picker: ws_picker::Picker,
}

/// The key of the name of a page: its step in the row, and its title.
pub(crate) const fn name(page: Page) -> &'static str {
    match page {
        Page::Domain => "azworkspace-email-step-domain",
        Page::Server => "azworkspace-email-step-server",
        Page::Install => "azworkspace-email-step-install",
        Page::Records => "azworkspace-email-step-records",
        Page::Mailbox => "azworkspace-email-step-mailbox",
        Page::Done => "azworkspace-email-step-done",
    }
}

// ---- opened, left ----

/// Opens the flow where it was left, or begins it with what the workspace has: its first domain without mail.
pub(crate) fn open(ws: &mut Ws, out: &mut Vec<Effect>) {
    if ws.workspace.onboarding.page().is_none() {
        ws.workspace.onboarding.begin();
        ws.onboard = Transient::default();
        ws.drafts.first_address.clear();
        let without = ws.workspace.domains.iter().find(|domain| domain.mail_server.is_none());
        ws.drafts.domain = without.map(|domain| domain.name.clone()).unwrap_or_default();
        out.push(Effect::Save);
    }
    if ws.drafts.domain.is_empty() {
        ws.drafts.domain.clone_from(&ws.workspace.onboarding.domain);
    }
    ws.flows.open(Flow::Email);
}

/// The answers go. The domain and the server that were added stay.
pub(crate) fn discard(ws: &mut Ws, out: &mut Vec<Effect>) {
    ws.workspace.onboarding.restart();
    ws.onboard = Transient::default();
    ws.drafts.domain.clear();
    ws.drafts.first_address.clear();
    out.push(Effect::Save);
}

/// Whether the flow is in the content area with this page open.
pub(crate) fn shows(ws: &Ws, page: Page) -> bool {
    ws.flows.shown() == Some(Flow::Email) && ws.workspace.onboarding.is_at(page)
}

/// What the page waited for is there: it goes on, also while another page of the app is shown.
pub(crate) fn passed(ws: &mut Ws, page: Page) {
    if ws.workspace.onboarding.is_at(page) {
        ws.workspace.onboarding.next();
    }
}

// ---- the page and its buttons ----

/// The server that holds the mail: the one that was picked, else the only one there is, else the newest one that was added for mail.
pub(crate) fn chosen(ws: &Ws) -> Option<&Server> {
    let servers = &ws.workspace.servers;
    let picked = ws.workspace.onboarding.server.as_deref().and_then(|id| ws.workspace.server(id));
    let only = servers.first().filter(|_| servers.len() == 1);
    picked.or(only).or_else(|| servers.iter().rev().find(|server| server.roles.contains(&ServerRole::Mail)))
}

fn next() -> Press {
    Press::Act(Box::new(Act::Next))
}

fn go(label: &str, press: Press) -> Main {
    Main::Go { label: t(label), press }
}

fn held(label: &str, why: &str) -> Main {
    Main::Held { label: t(label), why: t(why) }
}

/// The open page for the frame.
pub(crate) fn flow_page(m: &Manager, app: &RefAny) -> FlowPage {
    let ws = &m.ws;
    let page = ws.workspace.onboarding.page().unwrap_or(Page::Domain);
    let back = match page {
        Page::Domain => (ws.onboard.picker.mode != Mode::List).then(|| Press::Act(Box::new(Act::BackToList))),
        Page::Server | Page::Install | Page::Records | Page::Mailbox => Some(Press::Act(Box::new(Act::Back))),
        Page::Done => None,
    };
    let is_empty = page == Page::Domain && ws.drafts.domain.trim().is_empty() && ws.onboard.picker.mode == Mode::List;
    FlowPage {
        flow: Flow::Email,
        steps: Page::ALL.iter().map(|page| t(name(*page))).collect(),
        step: page.index(),
        page: content(m, app, page),
        back,
        main: main(ws, page),
        cancel: (page != Page::Done).then(|| ws_flow::cancel(Flow::Email, !is_empty)),
    }
}

/// The main button of a page, or why it waits.
fn main(ws: &Ws, page: Page) -> Main {
    const NEXT: &str = "azworkspace-button-next";
    match page {
        Page::Domain => match ws.onboard.picker.mode {
            Mode::List => go(NEXT, next()),
            Mode::NoDomain => held(NEXT, "azworkspace-pick-need-name"),
            Mode::Waiting => held(NEXT, "azworkspace-pick-need-wait"),
        },
        Page::Server => match chosen(ws) {
            None => go("azworkspace-server-add", Press::Act(Box::new(Act::AddServerSheet))),
            Some(server) if server.host_key.is_some() => go(NEXT, next()),
            Some(_) if ws.running > 0 => held("azworkspace-server-confirm", "azworkspace-busy"),
            Some(server) => go("azworkspace-server-confirm", Press::Act(Box::new(Act::CheckServer(server.id.clone())))),
        },
        Page::Install => {
            let is_installed = ws.workspace.onboarding.server.as_deref().and_then(|id| ws.workspace.server(id)).is_some_and(|server| server.install.finished());
            if is_installed {
                go(NEXT, next())
            } else if ws.running > 0 {
                held("azworkspace-button-install", "azworkspace-busy")
            } else {
                go("azworkspace-button-install", Press::Act(Box::new(Act::InstallNow)))
            }
        }
        Page::Records => {
            let domain = ws.workspace.onboarding.domain.as_str();
            if records_ready(ws, domain) { go(NEXT, next()) } else { held(NEXT, "azworkspace-email-records-wait") }
        }
        Page::Mailbox if ws.running > 0 => held("azworkspace-mailbox-make", "azworkspace-busy"),
        Page::Mailbox => go("azworkspace-mailbox-make", next()),
        Page::Done => go("azworkspace-step-finish", next()),
    }
}

/// Whether the records are there that mail cannot do without. While another company has the mail of the domain, the two records that it needs
/// too do not count: they are replaced when everybody has a mailbox here.
fn records_ready(ws: &Ws, domain: &str) -> bool {
    let Some(domain) = ws.workspace.domain(domain) else { return false };
    match mail_today(&domain.records) {
        MailToday::Elsewhere(_) => {
            let waits = |record: &Expected| record.need == Need::Required && record.role != Role::MailExchanger && record.role != Role::Spf;
            domain.records.iter().filter(|record| waits(record)).all(|record| record.state == State::Found)
        }
        MailToday::LeftAlone | MailToday::NotKnown | MailToday::Nobody | MailToday::Ours => dns_records::required_ready(&domain.records),
    }
}

/// What a page holds.
fn content(m: &Manager, app: &RefAny, page: Page) -> Vec<Dom> {
    let ws = &m.ws;
    match page {
        Page::Domain => ws_picker::content(m, app),
        Page::Server => servers(ws, app),
        Page::Install => install(ws),
        Page::Records => {
            let domain = ws.workspace.onboarding.domain.as_str();
            let (found, all) = ws_dns::tally(&ws.workspace.lines_to_have(domain));
            let tally = (all > 0).then(|| plain(&t_args("azworkspace-adv-summary", &[("found", Arg::from(found)), ("total", Arg::from(all))])).with_id("workspace-email-tally"));
            tally.into_iter().chain(crate::ws_domains::names_of(m, app, domain)).chain(ws_certificate::card_of(ws, app, domain)).collect()
        }
        Page::Mailbox => vec![pieces::flex_row(
            "gap: 8px; align-items: flex-end; flex-wrap: wrap;",
            vec![
                field(app, Field::FirstAddress, &ws.drafts.first_address, "azworkspace-email-address", "azworkspace-email-address-placeholder", "workspace-email-address", "gap: 3px; flex: 1 1 200px; min-width: 0px;"),
                pieces::block("padding-bottom: 6px;", pieces::text(format!("@{}", ws.workspace.onboarding.domain))),
            ],
        )]
        .into_iter()
        .chain(crate::ws_group_sheets::said_words(ws.notice.as_ref()))
        .collect(),
        Page::Done => {
            let domain = ws.workspace.onboarding.domain.as_str();
            let mut rows = vec![plain(&t_args("azworkspace-email-done", &[("domain", Arg::from(domain))]))];
            // the last step is left: the mail of the domain comes here
            if let Some(line) = crate::ws_domains::mail_elsewhere(ws, domain) {
                rows.push(line);
                rows.push(controls(vec![button(app, "azworkspace-view-names", "workspace-email-records", Act::OpenDomain(domain.to_string()))]));
            }
            rows.extend(sign_in(ws, domain));
            rows
        }
    }
}

/// The servers of the workspace, one of them picked, with what the look at it found.
fn servers(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    if ws.workspace.servers.is_empty() {
        return vec![plain(&t("azworkspace-email-server-none")).with_id("workspace-email-server-none")];
    }
    let picked = chosen(ws);
    let is_picked = |server: &Server| picked.is_some_and(|one| one.id == server.id);
    let mut rows: Vec<Dom> = ws.workspace.servers.iter().enumerate().map(|(at, server)| server_row(app, server, is_picked(server), at)).collect();
    if let Some(server) = picked.filter(|server| server.host_key.is_some()) {
        rows.extend(server.checks.iter().map(|check| check_row(app, server, check)));
    }
    let mut more = vec![button(app, "azworkspace-server-add", "workspace-email-server-add", Act::AddServerSheet)];
    if let Some(server) = picked.filter(|server| server.host_key.is_some()) {
        more.push(button(app, "azworkspace-check-now", "workspace-email-server-check", Act::CheckServer(server.id.clone())));
    }
    rows.push(controls(more));
    rows
}

/// One server to pick: how it is, its name, its address.
fn server_row(app: &RefAny, server: &Server, is_picked: bool, at: usize) -> Dom {
    let mark = if server.host_key.is_none() || server.checks.is_empty() { grey_dot() } else { dot(checks::worst(&server.checks)) };
    let border = if is_picked { "2px solid system:accent" } else { "1px solid system:separator" };
    let row = pieces::flex_row(
        &format!("gap: 10px; align-items: center; padding: 10px 12px; min-width: 0px; box-sizing: border-box; border-radius: 8px; border: {border}; @theme(flora) {{ border-radius: 3px; }}"),
        vec![
            mark,
            pieces::column("flex: 1 1 0px; min-width: 0px; gap: 2px;", vec![pieces::block("font-weight: bold;", pieces::text(server.name.as_str())), muted(&server.host)]),
        ],
    );
    pressable(app, row, &server.name, Act::PickMailServer(server.id.clone())).with_id(format!("workspace-email-server-{at}").as_str())
}

/// What one check of the server said, with the button that mends it.
fn check_row(app: &RefAny, server: &Server, check: &Check) -> Dom {
    let id = format!("workspace-email-check-{}", check.id);
    let mend = check.fix.and_then(|fix| crate::ws_lines::fix_label(fix).map(|label| button(app, label, &format!("{id}-fix"), Act::ServerFix(server.id.clone(), fix))));
    ws_look::line_row(&id, check.level, "", &ws_look::say(&check.words), mend.into_iter().collect())
}

/// The steps of the install on the server.
fn install(ws: &Ws) -> Vec<Dom> {
    let Some(server) = ws.workspace.onboarding.server.as_deref().and_then(|id| ws.workspace.server(id)) else {
        return vec![plain(&t("azworkspace-email-install-needs-server"))];
    };
    let mut rows: Vec<Dom> = server.install.steps.iter().map(|(step, status)| ws_servers::step_row(*step, status)).collect();
    if server.install.steps.iter().any(|(_, status)| *status == StepStatus::Running) {
        rows.push(muted(&t("azworkspace-email-install-open")));
    }
    rows
}

/// How to sign in with a mail app: the server, the ports and the user name. The password is the one that was shown once when the mailbox was
/// made.
fn sign_in(ws: &Ws, domain: &str) -> Vec<Dom> {
    let first = &ws.workspace.onboarding.first_address;
    if first.is_empty() || !ws.workspace.people.iter().any(|p| p.local_part == *first && p.mailbox == Mailbox::Yes) {
        return Vec::new();
    }
    let host = dns_records::mail_host(domain);
    let line = |label: &str, value: &str, id: &str| pieces::flex_row("gap: 10px; align-items: baseline; flex-wrap: wrap;", vec![muted(&t(label)), code(value)]).with_id(id);
    vec![
        heading(&t("azworkspace-email-signin-title")),
        pieces::column(
            "gap: 4px;",
            vec![
                line("azworkspace-email-signin-user", &format!("{first}@{domain}"), "workspace-email-signin-user"),
                line("azworkspace-email-signin-server", &host, "workspace-email-signin-server"),
                line("azworkspace-email-signin-imap", "993", "workspace-email-signin-imap"),
                line("azworkspace-email-signin-smtp", "465", "workspace-email-signin-smtp"),
            ],
        ),
        muted(&t("azworkspace-email-signin-password")),
    ]
}

/// What the look at the typed domain says, if it said anything.
pub(crate) fn quick_line(ws: &Ws) -> Option<Dom> {
    let line = |level: Level, words: &Words| pieces::flex_row("gap: 8px;", vec![dot(level), plain(&ws_look::say(words))]).with_id("workspace-email-quick");
    match &ws.onboard.quick {
        Quick::Idle => None,
        Quick::Running => Some(muted(&t("azworkspace-email-quick-running"))),
        Quick::Good(words) => Some(line(Level::Ok, words)),
        Quick::Problem(words) => Some(line(Level::Warn, words)),
    }
}

// ---- the main button ----

/// The main button of the open page: what the page asked for is kept, then the next page opens.
pub(crate) fn go_on(ws: &mut Ws, out: &mut Vec<Effect>) {
    let Some(page) = ws.workspace.onboarding.page() else { return };
    let is_kept = match page {
        Page::Domain => keep_domain(ws, out),
        Page::Server => keep_server(ws),
        Page::Install => {
            plan_records(ws);
            true
        }
        Page::Records => true,
        // the page after opens when the server has made the mailbox
        Page::Mailbox => first_mailbox(ws, out),
        Page::Done => {
            ws.flows.end(Flow::Email);
            true
        }
    };
    if is_kept {
        ws.workspace.onboarding.next();
        out.push(Effect::Save);
    }
}

/// The typed domain is the one of the flow, and the app looks who keeps its DNS.
fn keep_domain(ws: &mut Ws, out: &mut Vec<Effect>) -> bool {
    if ws.onboard.picker.mode != Mode::List {
        return false;
    }
    let typed = ws.drafts.domain.trim().to_string();
    if typed.is_empty() {
        ws.notice = Some(Words::new("azworkspace-email-domain-empty"));
        return false;
    }
    match ws.workspace.add_domain(&typed, &ws.limits) {
        Ok(added) => {
            ws.workspace.onboarding.domain.clone_from(&added.id);
            ws.domain_view(&added.id);
            keep_pick(ws, &added.id);
            let services = ws.services.clone();
            ws_actions::work(ws, "azworkspace-busy-who", WsJob::Discover { domain: added.id, services }, out);
            true
        }
        Err(words) => {
            // a domain of the workspace, or the person went back
            let id = typed.to_ascii_lowercase();
            if ws.workspace.domain(&id).is_none() {
                ws.notice = Some(words);
                return false;
            }
            ws.workspace.onboarding.domain.clone_from(&id);
            keep_pick(ws, &id);
            true
        }
    }
}

/// The picked server holds the mail, and the records of the domain are planned from what is known of it.
fn keep_server(ws: &mut Ws) -> bool {
    let Some(id) = chosen(ws).filter(|server| server.host_key.is_some()).map(|server| server.id.clone()) else { return false };
    if let Some(server) = ws.workspace.server_mut(&id) {
        if !server.roles.contains(&ServerRole::Mail) {
            server.roles.push(ServerRole::Mail);
        }
    }
    ws.workspace.onboarding.server = Some(id);
    plan_records(ws);
    true
}

fn plan_records(ws: &mut Ws) {
    let (domain, server) = (ws.workspace.onboarding.domain.clone(), ws.workspace.onboarding.server.clone());
    if let (false, Some(server)) = (domain.is_empty(), server) {
        // a server without an IPv4 address yet: the install plans them again
        let _planned = ws.workspace.plan_mail_records(&domain, &server);
    }
}

/// The person is added (the owner, when there is none yet) and the server makes the mailbox. Whether the page goes on now: only when the
/// mailbox is there already.
fn first_mailbox(ws: &mut Ws, out: &mut Vec<Effect>) -> bool {
    let domain = ws.workspace.onboarding.domain.clone();
    let local = ws.drafts.first_address.split('@').next().unwrap_or_default().trim().to_ascii_lowercase();
    if local.is_empty() {
        ws.notice = Some(Words::new("azworkspace-email-address-empty"));
        return false;
    }
    let theirs = ws.workspace.people.iter().find(|p| p.local_part == local && p.domain == domain).map(|p| p.mailbox == Mailbox::Yes);
    let is_first = !ws.workspace.people.iter().any(|p| p.role == admin_model::Role::Owner);
    match theirs {
        Some(true) => {
            ws.workspace.onboarding.first_address = local;
            return true;
        }
        Some(false) => {}
        None => match ws.workspace.add_person("", &local, &domain, if is_first { admin_model::Role::Owner } else { admin_model::Role::Member }, &ws.limits) {
            Ok(added) => {
                if is_first {
                    ws.workspace.maker_is(&added.id);
                }
                ws.notice = added.notes.into_iter().next();
            }
            Err(words) => {
                ws.notice = Some(words);
                return false;
            }
        },
    }
    ws.workspace.onboarding.first_address.clone_from(&local);
    out.push(Effect::Save);
    ws_actions::make_mailbox(ws, &domain, &local, None, out);
    false
}

/// What was picked on the page of the domain is kept with it: the company that looks after it, or that the records are copied by hand.
fn keep_pick(ws: &mut Ws, domain: &str) {
    let (provider, path) = match ws.onboard.picker.pick {
        Some(Pick::Provider(id)) => (presets::by_id(id).map(|p| p.name.to_string()), None),
        Some(Pick::Advanced) => (None, Some(azworkspace_core::admin_model::ConnectPath::Checklist)),
        None => (None, None),
    };
    let before = crate::ws_cloudflare::company_of(ws, domain);
    if let Some(entry) = ws.workspace.domain_mut(domain) {
        if provider.is_some() {
            entry.provider = provider;
        }
        if let Some(path) = path {
            entry.path = path;
        }
    }
    if before != crate::ws_cloudflare::company_of(ws, domain) {
        crate::ws_cloudflare::company_changed(ws, domain);
    }
}

#[cfg(test)]
#[path = "ws_email_test.rs"]
mod ws_email_test;
