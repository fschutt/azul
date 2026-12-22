//! The sheets of "Connect" (`ws_connect`): the host name and its provider, the way the records are written, the servers,
//! and the five rows of the progress. Short labels, one line a row, a fix line only under a red row.
//!
//! One content for both forms: a phone draws it as a bottom sheet, a desktop as a dialog. The views take
//! `(state, model, facts, ...)` and read nothing else.

use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    admin_model::Workspace,
    checks::Level,
    connect::{CertKind, ConnectFix, Step, Way},
    domain_connect::{page_variables, TemplateState},
};

use crate::{
    screen::Facts,
    ws::Field,
    ws_actions::{Act, PathKind},
    ws_connect::{dc_offered, index, manual, serve_of, served, targets, ConnectAct, ConnectField, ConnectSheet, ConnectUi, Row, Target},
    ws_group_sheets::said_words,
    ws_groups_ui::{chip, gbutton},
    ws_look::{self, button, code, controls, dot, grey_dot, idle_button, muted, plain, primary},
};

pub(crate) fn act(a: ConnectAct) -> Act {
    Act::PageConnect(a)
}

fn key(field: ConnectField) -> Field {
    Field::PageConnect(field)
}

/// The certificate of a page on its card: what each server showed when it was last looked at, and the button that looks.
pub(crate) fn certificate_part(st: &ConnectUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, page: &str) -> Vec<Dom> {
    if served(model, page).is_none() {
        return Vec::new();
    }
    let mut rows = vec![ws_look::heading(&t("azworkspace-sitecert-title"))];
    for (i, (server, kind)) in st.kinds.get(page).into_iter().flatten().enumerate() {
        let light = match kind {
            CertKind::Kept { .. } => dot(Level::Ok),
            CertKind::ByHand { .. } => dot(Level::Warn),
            _ => dot(Level::Fail),
        };
        let words = format!("{}: {}", model.proxy_label(server), ws_look::say(&kind.words()));
        rows.push(pieces::flex_row("gap: 8px; align-items: center; min-width: 0px;", vec![light, plain(&words)]).with_id(format!("workspace-page-cert-{i}").as_str()));
    }
    let mut buttons = vec![button(app, "azworkspace-sitecert-look", "workspace-page-cert-look", act(ConnectAct::Look { page: page.to_string() }))];
    if st.kinds.get(page).into_iter().flatten().any(|(_, kind)| matches!(kind, CertKind::Kept { .. })) {
        let stop = Act::Ask(Box::new(act(ConnectAct::StopRenewal { page: page.to_string() })));
        buttons.push(gbutton(app, "azworkspace-sitecert-stop", "workspace-page-cert-stop", stop, f.may_manage_servers(model), "azworkspace-pages-not-allowed"));
    }
    rows.push(controls(buttons));
    rows
}

/// "Update the servers first": which ones, and the way there.
fn not_ready(st: &ConnectUi, app: &RefAny) -> Option<Dom> {
    if st.not_ready.is_empty() {
        return None;
    }
    let too_old = st.not_ready.iter().any(|(_, version)| version.is_ok());
    let mut rows = vec![pieces::block("font-weight: bold; font-size: 14px;", pieces::text(t(if too_old { "azworkspace-pageconnect-update-first" } else { "azworkspace-pageconnect-look-first" })))];
    rows.extend(st.not_ready.iter().map(|(name, version)| {
        let what = version.as_ref().map_or_else(ws_look::say, |version| format!("azproxy {version}"));
        plain(&format!("{name}: {what}"))
    }));
    rows.push(controls(vec![primary(app, "azworkspace-pageconnect-open-updates", "workspace-connect-open-updates", act(ConnectAct::OpenUpdates))]));
    Some(pieces::column("gap: 6px; padding: 8px 10px; border: 1px solid rgba(200, 140, 20, 0.6); border-radius: 6px; min-width: 0px;", rows).with_id("workspace-connect-not-ready"))
}

/// The button of the page card: dim, with the reason, for a person who may not change the pages.
pub(crate) fn card_button(model: &Workspace, f: &Facts<'_>, app: &RefAny, page: &str) -> Dom {
    gbutton(app, "azworkspace-pageconnect-button", "workspace-page-connect", act(ConnectAct::Open { page: page.to_string() }), f.may_manage_servers(model), "azworkspace-pages-not-allowed")
}

/// The title (a key) and the content of a sheet.
pub(crate) fn sheet(st: &ConnectUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, sheet: &ConnectSheet) -> (&'static str, Dom) {
    let (title, rows) = match sheet {
        ConnectSheet::Domain { page } => ("azworkspace-pageconnect-title-domain", domain(st, f, app, page)),
        ConnectSheet::Credentials { page } => ("azworkspace-pageconnect-title-credentials", credentials(st, model, f, app, page)),
        ConnectSheet::Target { page } => ("azworkspace-pageconnect-title-target", target(st, model, f, app, page)),
        ConnectSheet::Progress { page } => ("azworkspace-pageconnect-title-progress", progress(st, f, app, page)),
    };
    (title, pieces::column("gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;", rows))
}

fn foot(back: Dom, go: Dom) -> Dom {
    controls(vec![back, go])
}

// ---- the host name ----

fn domain(st: &ConnectUi, f: &Facts<'_>, app: &RefAny, page: &str) -> Vec<Dom> {
    let mut rows: Vec<Dom> = said_words(f.notice).into_iter().collect();
    rows.push(ws_look::field(app, key(ConnectField::Host), &st.drafts.host, "azworkspace-pageconnect-host", "azworkspace-pageconnect-host-placeholder", "workspace-connect-host", "gap: 3px;"));
    rows.push(controls(vec![button(app, "azworkspace-pageconnect-find", "workspace-connect-find", act(ConnectAct::Find))]));
    if let Some(found) = &st.found {
        let line = match &found.provider {
            Some(provider) => pieces::flex_row("gap: 8px; align-items: center;", vec![dot(Level::Ok), plain(&t_args("azworkspace-pageconnect-provider", &[("provider", Arg::from(provider.as_str()))]))]),
            None => pieces::flex_row("gap: 8px; align-items: center;", vec![grey_dot(), plain(&t("azworkspace-pageconnect-provider-unknown"))]),
        };
        rows.push(line.with_id("workspace-connect-provider"));
    }
    let cancel = button(app, "azworkspace-cancel", "workspace-sheet-cancel", Act::CloseSheet);
    let next = act(ConnectAct::Go(ConnectSheet::Credentials { page: page.to_string() }));
    let next = if st.found.is_some() { primary(app, "azworkspace-pageconnect-next", "workspace-connect-next", next) } else { idle_button(app, "azworkspace-pageconnect-next", "workspace-connect-next", next, "azworkspace-pageconnect-find-first") };
    rows.push(foot(cancel, next));
    rows
}

// ---- the way the records are written ----

/// Where a person makes a token at Cloudflare.
const TOKENS_AT_CLOUDFLARE: &str = "https://dash.cloudflare.com/profile/api-tokens";

fn way_slug(way: Way) -> &'static str {
    match way {
        Way::Cloudflare => "cloudflare",
        Way::Provider(_) => "provider",
        Way::DomainConnect => "domain-connect",
        Way::Manual => "manual",
    }
}

fn way_label(way: Way) -> String {
    match way {
        Way::Cloudflare => t("azworkspace-pageconnect-way-cloudflare"),
        Way::Provider(id) => t_args("azworkspace-pageconnect-way-provider", &[("provider", Arg::from(id.name()))]),
        Way::DomainConnect => t("azworkspace-pageconnect-way-dc"),
        Way::Manual => t("azworkspace-pageconnect-way-manual"),
    }
}

fn dc_target_warning(st: &ConnectUi, model: &Workspace) -> Option<String> {
    if !st.can_sign {
        return Some(t("azworkspace-dc-why-no-signer"));
    }
    let Some(dc) = st.dc.as_ref() else {
        return Some(t("azworkspace-pageconnect-dc-unavailable"));
    };
    if dc.discovery.settings.as_ref().and_then(|s| s.url_sync_ux.as_deref()).is_none_or(|u| u.trim().is_empty()) {
        return Some(t("azworkspace-dc-why-no-sync"));
    }
    let target = st.target.as_ref()?;
    let (_, addresses) = serve_of(model, target)?;
    let ips: Vec<String> = addresses.iter().map(ToString::to_string).collect();
    match page_variables(&ips) {
        Err(_) => Some(t("azworkspace-pageconnect-dc-addresses")),
        Ok((service, _)) => match dc.template_for(service) {
            TemplateState::Known => None,
            TemplateState::NotOnboarded => Some(t("azworkspace-dc-why-no-template")),
            TemplateState::NotChecked => Some(t("azworkspace-dc-why-unchecked")),
        },
    }
}

fn credentials(st: &ConnectUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, page: &str) -> Vec<Dom> {
    let mut rows: Vec<Dom> = said_words(f.notice).into_iter().collect();
    let found_way = st.found.as_ref().map_or(Way::Manual, |found| found.way);
    let picked = st.way().unwrap_or(found_way);
    let mut ways = vec![found_way];
    if dc_offered(st) && found_way != Way::DomainConnect {
        ways.push(Way::DomainConnect);
    }
    if found_way != Way::Manual {
        ways.push(Way::Manual);
    }
    let chips: Vec<Dom> = ways.iter().map(|way| chip(app, &way_label(*way), &format!("workspace-connect-way-{}", way_slug(*way)), act(ConnectAct::Way(*way)), *way == picked)).collect();
    rows.push(pieces::flex_row("gap: 8px; flex-wrap: wrap;", chips));
    match picked {
        Way::Cloudflare => {
            rows.push(ws_look::secret_field(
                app,
                key(ConnectField::Token),
                st.drafts.token.as_str(),
                "azworkspace-pageconnect-token",
                "azworkspace-pageconnect-token-placeholder",
                "workspace-connect-token",
                "gap: 3px;",
            ));
            rows.push(muted(&t("azworkspace-pageconnect-token-rights")).with_id("workspace-connect-token-rights"));
            rows.push(controls(vec![button(app, "azworkspace-pageconnect-token-make", "workspace-connect-token-make", Act::OpenUrl(TOKENS_AT_CLOUDFLARE.to_string()))]));
        }
        Way::Provider(_) if !st.key_saved => {
            rows.push(ws_look::secret_field(
                app,
                key(ConnectField::ProviderKey),
                st.drafts.provider_key.as_str(),
                "azworkspace-pageconnect-provider-key-field",
                "azworkspace-pageconnect-provider-key-placeholder",
                "workspace-connect-provider-key-field",
                "gap: 3px;",
            ));
            rows.push(controls(vec![button(app, "azworkspace-pageconnect-save-key", "workspace-connect-save-key", act(ConnectAct::SaveKey))]));
        }
        Way::Provider(id) => rows.push(plain(&t_args("azworkspace-pageconnect-provider-key", &[("provider", Arg::from(id.name()))])).with_id("workspace-connect-provider-key")),
        Way::DomainConnect => {
            rows.push(plain(&t("azworkspace-pageconnect-dc-note")).with_id("workspace-connect-dc-note"));
            if let Some(warning) = dc_target_warning(st, model) {
                rows.push(muted(&warning).with_id("workspace-connect-dc-warning"));
            }
        }
        Way::Manual => {}
    }
    let back = button(app, "azworkspace-pageconnect-back", "workspace-connect-back", act(ConnectAct::Go(ConnectSheet::Domain { page: page.to_string() })));
    let next = primary(app, "azworkspace-pageconnect-next", "workspace-connect-next", act(ConnectAct::Go(ConnectSheet::Target { page: page.to_string() })));
    rows.push(foot(back, next));
    rows
}

// ---- the servers ----

fn target_label(model: &Workspace, target: &Target) -> String {
    match target {
        Target::Network(id) => match model.network(id) {
            Some(network) => t_args("azworkspace-pageconnect-network", &[("name", Arg::from(network.name.as_str())), ("count", Arg::from(network.members.len()))]),
            None => id.clone(),
        },
        Target::Server(id) => model.server(id).map_or_else(|| id.clone(), |server| server.name.clone()),
    }
}

fn target(st: &ConnectUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, page: &str) -> Vec<Dom> {
    let mut rows: Vec<Dom> = said_words(f.notice).into_iter().chain(not_ready(st, app)).collect();
    let list = targets(model);
    if list.is_empty() {
        rows.push(muted(&t("azworkspace-pageconnect-no-target")).with_id("workspace-connect-no-target"));
    }
    let chips: Vec<Dom> = list
        .iter()
        .enumerate()
        .map(|(i, one)| chip(app, &target_label(model, one), &format!("workspace-connect-target-{i}"), act(ConnectAct::Target(one.clone())), st.target.as_ref() == Some(one)))
        .collect();
    rows.push(pieces::flex_row("gap: 8px; flex-wrap: wrap;", chips));
    if st.way() == Some(Way::DomainConnect) {
        if let Some(warning) = dc_target_warning(st, model) {
            rows.push(muted(&warning).with_id("workspace-connect-dc-warning"));
        }
    }
    rows.push(ws_look::path_field(app, key(ConnectField::Source), &st.drafts.source, "azworkspace-pageconnect-source", "azworkspace-pageconnect-source-placeholder", "workspace-connect-source", PathKind::File));
    let back = button(app, "azworkspace-pageconnect-back", "workspace-connect-back", act(ConnectAct::Go(ConnectSheet::Credentials { page: page.to_string() })));
    let ready = st.target.is_some() && !st.drafts.source.trim().is_empty();
    let start = if ready {
        primary(app, "azworkspace-pageconnect-start", "workspace-connect-start", act(ConnectAct::Start))
    } else {
        idle_button(app, "azworkspace-pageconnect-start", "workspace-connect-start", act(ConnectAct::Start), "azworkspace-pageconnect-source-missing")
    };
    rows.push(foot(back, start));
    rows
}

// ---- the progress ----

fn step_slug(step: Step) -> &'static str {
    match step {
        Step::Token => "token",
        Step::Records => "records",
        Step::Resolves => "resolves",
        Step::Registered => "registered",
        Step::Certificate => "certificate",
    }
}

/// The words after the name of a row.
fn detail(st: &ConnectUi, step: Step, row: &Row) -> String {
    match row {
        Row::Waiting => t("azworkspace-pageconnect-row-waiting"),
        Row::Running if step == Step::Records && st.way() == Some(Way::DomainConnect) && st.dc_url.is_some() => t("azworkspace-pageconnect-row-dc-waiting"),
        Row::Running if step == Step::Resolves && !st.missing.is_empty() => t("azworkspace-pageconnect-row-dns"),
        Row::Running => t("azworkspace-pageconnect-row-running"),
        // who issued it and that the servers renew it, as every server showed it
        Row::Done if step == Step::Certificate => match st.page.as_ref().and_then(|page| st.kinds.get(page)).and_then(|kinds| kinds.first()) {
            Some((_, kind)) => ws_look::say(&kind.words()),
            None => t("azworkspace-pageconnect-row-done"),
        },
        Row::Done if step == Step::Registered && st.served => t("azworkspace-pageconnect-row-served"),
        Row::Done => t("azworkspace-pageconnect-row-done"),
        Row::Skipped => t("azworkspace-pageconnect-row-skipped"),
        Row::Failed(stop) => ws_look::say(&stop.words),
    }
}

/// One row: its mark, its name, one line; a red row adds its fix line and its buttons.
fn step_row(st: &ConnectUi, app: &RefAny, page: &str, step: Step) -> Dom {
    let row = &st.rows[index(step)];
    let slug = step_slug(step);
    let mark = match row {
        Row::Done => dot(Level::Ok),
        Row::Running => dot(Level::Warn),
        Row::Failed(_) => dot(Level::Fail),
        Row::Waiting | Row::Skipped => grey_dot(),
    };
    let line = pieces::flex_row(
        "gap: 10px; align-items: center; min-width: 0px;",
        vec![
            mark,
            pieces::block("font-weight: bold; font-size: 13px; min-width: 96px;", pieces::text(ws_look::say(&step.words()))),
            pieces::block("font-size: 13px; flex-grow: 1; min-width: 0px;", pieces::text(detail(st, step, row))),
        ],
    );
    let mut parts = vec![line];
    if step == Step::Records
        && st.way() == Some(Way::DomainConnect)
        && st.dc_url.is_some()
        && st.rows[index(Step::Resolves)] != Row::Done
        && !matches!(row, Row::Failed(_))
    {
        parts.push(controls(vec![
            primary(app, "azworkspace-pageconnect-dc-open", "workspace-connect-dc-open", act(ConnectAct::OpenDcLink)),
            button(app, "azworkspace-pageconnect-dc-copy", "workspace-connect-dc-copy", act(ConnectAct::CopyDcLink)),
        ]));
    }
    if let Row::Failed(stop) = row {
        // "Try again" and the field for the key say it themselves
        if !matches!(stop.fix, ConnectFix::TryAgain | ConnectFix::ImportKey) {
            parts.push(plain(&ws_look::say(&stop.fix.words())).with_id(format!("workspace-connect-fix-{slug}").as_str()));
        }
        let mut buttons = Vec::new();
        if stop.fix == ConnectFix::ReplaceRecords && !matches!(st.way(), Some(Way::Manual | Way::DomainConnect)) {
            buttons.push(primary(app, "azworkspace-pageconnect-replace", "workspace-connect-replace", act(ConnectAct::Replace)));
        }
        if stop.fix == ConnectFix::ReplaceCertificate {
            buttons.push(primary(app, "azworkspace-pageconnect-replace", "workspace-connect-replace-certificate", act(ConnectAct::ReplaceCertificate)));
        }
        if stop.fix == ConnectFix::SendToken {
            buttons.push(primary(app, "azworkspace-pageconnect-send-token", "workspace-connect-send-token", act(ConnectAct::SendToken)));
        }
        if matches!(stop.fix, ConnectFix::NewToken | ConnectFix::TokenPermission | ConnectFix::AddZone) && st.way() == Some(Way::Cloudflare) {
            buttons.push(button(app, "azworkspace-pageconnect-new-token", "workspace-connect-new-token", act(ConnectAct::Go(ConnectSheet::Credentials { page: page.to_string() }))));
        }
        if stop.fix == ConnectFix::ImportKey {
            parts.push(ws_look::secret_field(
                app,
                key(ConnectField::OwnerKey),
                st.drafts.owner_key.as_str(),
                "azworkspace-pageconnect-owner-key",
                "azworkspace-pageconnect-owner-key-placeholder",
                "workspace-connect-owner-key",
                "gap: 3px;",
            ));
            buttons.push(primary(app, "azworkspace-pageconnect-import-key", "workspace-connect-import-key", act(ConnectAct::ImportKey)));
        } else {
            buttons.push(button(app, "azworkspace-pageconnect-again", &format!("workspace-connect-again-{slug}"), act(ConnectAct::Again(step))));
        }
        parts.push(controls(buttons));
    }
    pieces::column("gap: 6px; padding: 8px 10px; border: 1px solid rgba(127, 127, 127, 0.3); border-radius: 6px; min-width: 0px;", parts)
        .with_id(format!("workspace-connect-row-{slug}").as_str())
}

fn progress(st: &ConnectUi, f: &Facts<'_>, app: &RefAny, page: &str) -> Vec<Dom> {
    let mut rows: Vec<Dom> = said_words(f.notice).into_iter().collect();
    if let Some(plan) = &st.plan {
        rows.push(code(&plan.host).with_id("workspace-connect-host-shown"));
    }
    rows.extend(Step::ALL.iter().map(|step| step_row(st, app, page, *step)));
    if st.way() == Some(Way::Manual) && st.rows[index(Step::Resolves)] != Row::Done {
        if let Some((list, _)) = manual(st) {
            rows.push(pieces::block("font-weight: bold; font-size: 13px;", pieces::text(t("azworkspace-pageconnect-records"))));
            let lines: Vec<Dom> = list.iter().map(|row| code(&format!("{} {} {}", row.kind, row.name, row.value))).collect();
            rows.push(pieces::column("gap: 2px; min-width: 0px;", lines).with_id("workspace-connect-rows"));
            rows.push(controls(vec![button(app, "azworkspace-pageconnect-copy", "workspace-connect-copy", act(ConnectAct::CopyRows))]));
        }
    }
    rows.push(controls(vec![button(app, "azworkspace-close", "workspace-sheet-close", Act::CloseSheet)]));
    rows
}
