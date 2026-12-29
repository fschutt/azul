//! The sheets of "Connect" (`ws_connect`): one that shows what was found and asks for what is missing, and the five rows of the
//! progress. A row says what happens now or what came of it; a fix line stands only under a red row.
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
    cf_access::{RIGHT_DNS_EDIT, RIGHT_ZONE_READ, TOKENS_PAGE},
    checks::Level,
    connect::{CertKind, ConnectFix, Goes, Registration, Step, Way},
    domain_connect::{page_variables, site_of, PageSite, TemplateState},
};

use crate::{
    screen::Facts,
    ws::Field,
    ws_actions::{Act, PathKind},
    ws_connect::{
        dc_offered, group_of, index, lacks, manual, serve_of, served, target_of_page, targets, updated_with, Access, Choosing, ConnectAct, ConnectField, ConnectSheet, ConnectUi, Doing, Kept, NotReady, Row, Servers,
        SiteThere, Target,
    },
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
            CertKind::SelfSigned | CertKind::Untrusted { .. } | CertKind::StandIn | CertKind::None | CertKind::NotSeen => dot(Level::Fail),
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

/// A box around lines that ask for something.
fn boxed(id: &str, rows: Vec<Dom>) -> Dom {
    pieces::column("gap: 6px; padding: 8px 10px; border: 1px solid rgba(200, 140, 20, 0.6); border-radius: 6px; min-width: 0px;", rows).with_id(id)
}

fn bold(text: &str) -> Dom {
    pieces::block("font-weight: bold; font-size: 14px;", pieces::text(text))
}

/// The servers that come first: the ones that are too old, with the button that updates them, and the ones that did not answer. The servers
/// that are updated with them are named before the press.
fn not_ready(st: &ConnectUi, model: &Workspace, app: &RefAny, late: &[(String, NotReady)]) -> Dom {
    let mut rows = vec![bold(&t("azworkspace-pageconnect-look-first"))];
    let mut old = false;
    for (name, why) in late {
        rows.push(plain(&match why {
            NotReady::TooOld(version) => {
                old = true;
                t_args("azworkspace-pageconnect-server-old", &[("server", Arg::from(name.as_str())), ("version", Arg::from(version.as_str()))])
            }
            NotReady::Silent(words) => format!("{name}: {}", ws_look::say(words)),
        }));
    }
    let with_them: Vec<String> = st.target.as_ref().map(|target| updated_with(model, target, &group_of(model, target))).unwrap_or_default();
    let with_them: Vec<String> = with_them.iter().map(|proxy| model.proxy_label(proxy)).filter(|name| !late.iter().any(|(first, _)| first == name)).collect();
    if old && !with_them.is_empty() {
        rows.push(plain(&t_args("azworkspace-pageconnect-updated-too", &[("servers", Arg::from(with_them.join(", ")))])).with_id("workspace-connect-updated-too"));
    }
    let again = button(app, "azworkspace-pageconnect-again", "workspace-connect-ask-servers", act(ConnectAct::AskServers));
    rows.push(controls(if old {
        vec![primary(app, "azworkspace-pageconnect-update-servers", "workspace-connect-update-servers", act(ConnectAct::UpdateServers)), again]
    } else {
        vec![again, button(app, "azworkspace-pageconnect-open-updates", "workspace-connect-open-updates", act(ConnectAct::OpenUpdates))]
    }));
    boxed("workspace-connect-not-ready", rows)
}

/// The button of the page card: dim, with the reason, for a person who may not change the pages.
pub(crate) fn card_button(model: &Workspace, f: &Facts<'_>, app: &RefAny, page: &str) -> Dom {
    gbutton(app, "azworkspace-pageconnect-button", "workspace-page-connect", act(ConnectAct::Open { page: page.to_string() }), f.may_manage_servers(model), "azworkspace-pages-not-allowed")
}

/// The title (a key) and the content of a sheet.
pub(crate) fn sheet(st: &ConnectUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, sheet: &ConnectSheet) -> (&'static str, Dom) {
    let (title, rows) = match sheet {
        ConnectSheet::Setup { page } => ("azworkspace-pageconnect-title", setup(st, model, f, app, page)),
        ConnectSheet::Progress { page: _ } => ("azworkspace-pageconnect-title", progress(st, model, f, app)),
    };
    (title, pieces::column("gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;", rows))
}

// ---- what was found, and what is missing ----

fn found_line(id: &str, level: Level, text: &str, end: Vec<Dom>) -> Dom {
    let mut parts = vec![dot(level), pieces::block("font-size: 13px; flex-grow: 1; min-width: 0px;", pieces::text(text))];
    parts.extend(end);
    pieces::flex_row("gap: 8px; align-items: center; min-width: 0px;", parts).with_id(id)
}

fn setup(st: &ConnectUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, page: &str) -> Vec<Dom> {
    let mut rows: Vec<Dom> = said_words(f.notice).into_iter().collect();
    rows.push(ws_look::field(app, key(ConnectField::Host), &st.drafts.host, "azworkspace-pageconnect-host", "azworkspace-pageconnect-host-placeholder", "workspace-connect-host", "gap: 3px;"));
    let cancel = button(app, "azworkspace-cancel", "workspace-sheet-cancel", Act::CloseSheet);
    if !st.host_known() {
        let next = act(ConnectAct::Find);
        let next = if st.doing == Doing::Finding {
            idle_button(app, "azworkspace-pageconnect-next", "workspace-connect-next", next, "azworkspace-busy")
        } else {
            primary(app, "azworkspace-pageconnect-next", "workspace-connect-next", next)
        };
        rows.push(controls(vec![cancel, next]));
        return rows;
    }
    rows.extend(way_part(st, model, app));
    rows.extend(servers_part(st, model, app, page));
    let start = act(ConnectAct::Start);
    rows.push(controls(vec![
        cancel,
        match lacks(st, model) {
            None if st.idle() => primary(app, "azworkspace-pageconnect-start", "workspace-connect-start", start),
            None => idle_button(app, "azworkspace-pageconnect-start", "workspace-connect-start", start, "azworkspace-busy"),
            Some(what) => idle_button(app, "azworkspace-pageconnect-start", "workspace-connect-start", start, what.words()),
        },
    ]));
    rows
}

// ---- the way the records are written ----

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

/// Who looks after the DNS, and what opens it: the line of what the keychain has, or the field for what it has not.
fn way_part(st: &ConnectUi, model: &Workspace, app: &RefAny) -> Vec<Dom> {
    let Some(found) = &st.found else { return Vec::new() };
    let picked = st.way().unwrap_or(found.way);
    let mut ways = vec![found.way];
    if dc_offered(st) && found.way != Way::DomainConnect {
        ways.push(Way::DomainConnect);
    }
    if found.way != Way::Manual {
        ways.push(Way::Manual);
    }
    let change = if ways.len() > 1 { vec![button(app, "azworkspace-pageconnect-change", "workspace-connect-change-way", act(ConnectAct::Choose(Choosing::Way)))] } else { Vec::new() };
    let mut rows = vec![match &found.provider {
        Some(provider) => found_line("workspace-connect-provider", Level::Ok, &t_args("azworkspace-pageconnect-provider", &[("provider", Arg::from(provider.as_str()))]), change),
        None => found_line("workspace-connect-provider", Level::Warn, &t("azworkspace-pageconnect-provider-unknown"), change),
    }];
    if st.choosing == Choosing::Way {
        let chips: Vec<Dom> = ways.iter().map(|way| chip(app, &way_label(*way), &format!("workspace-connect-way-{}", way_slug(*way)), act(ConnectAct::Way(*way)), *way == picked)).collect();
        rows.push(pieces::flex_row("gap: 8px; flex-wrap: wrap;", chips));
    }
    let silent = match &st.access {
        Access::Silent(words) => Some(muted(&ws_look::say(words)).with_id("workspace-connect-keychain")),
        Access::NotLooked | Access::Missing | Access::Token(_) | Access::Key => None,
    };
    match (picked, &st.access) {
        (Way::Cloudflare, Access::Token(_)) => rows.push(found_line("workspace-connect-token-saved", Level::Ok, &t("azworkspace-pageconnect-token-saved"), Vec::new())),
        (Way::Cloudflare, Access::NotLooked | Access::Missing | Access::Silent(_) | Access::Key) => {
            rows.extend(silent);
            rows.push(ws_look::secret_field(
                app,
                key(ConnectField::Token),
                st.drafts.token.as_str(),
                "azworkspace-pageconnect-token",
                "azworkspace-pageconnect-token-placeholder",
                "workspace-connect-token",
                "gap: 3px;",
            ));
            let rights = t_args("azworkspace-pageconnect-token-needs", &[("read", Arg::from(RIGHT_ZONE_READ)), ("edit", Arg::from(RIGHT_DNS_EDIT))]);
            rows.push(muted(&rights).with_id("workspace-connect-token-rights"));
            rows.push(controls(vec![button(app, "azworkspace-zone-tokens-page", "workspace-connect-token-make", Act::OpenUrl(TOKENS_PAGE.to_string()))]));
        }
        (Way::Provider(id), Access::Key) => rows.push(found_line("workspace-connect-provider-key", Level::Ok, &t_args("azworkspace-pageconnect-key-saved", &[("provider", Arg::from(id.name()))]), Vec::new())),
        (Way::Provider(_), Access::NotLooked | Access::Missing | Access::Silent(_) | Access::Token(_)) => {
            rows.extend(silent);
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
        (Way::DomainConnect, _) => {
            rows.push(plain(&t("azworkspace-pageconnect-dc-note")).with_id("workspace-connect-dc-note"));
            if let Some(warning) = dc_target_warning(st, model) {
                rows.push(muted(&warning).with_id("workspace-connect-dc-warning"));
            }
        }
        (Way::Manual, _) => {}
    }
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

/// The servers that serve the page, what they said, and the source of the site when they do not have it.
fn servers_part(st: &ConnectUi, model: &Workspace, app: &RefAny, page: &str) -> Vec<Dom> {
    let list = targets(model);
    if list.is_empty() {
        return vec![muted(&t("azworkspace-pageconnect-no-target")).with_id("workspace-connect-no-target")];
    }
    let mut rows = Vec::new();
    // several, and the page names none: the person picks
    let pick = st.choosing == Choosing::Servers || (list.len() > 1 && target_of_page(model, page).is_none());
    if let Some(target) = st.target.as_ref().filter(|_| !pick) {
        let change = if list.len() > 1 { vec![button(app, "azworkspace-pageconnect-change", "workspace-connect-change-servers", act(ConnectAct::Choose(Choosing::Servers)))] } else { Vec::new() };
        let level = match &st.servers {
            Servers::Ready(SiteThere::There | SiteThere::NotThere) => Level::Ok,
            Servers::NotAsked | Servers::NotReady(_) | Servers::Ready(SiteThere::Silent(_)) => Level::Warn,
        };
        rows.push(found_line("workspace-connect-servers", level, &target_label(model, target), change));
    } else {
        let chips: Vec<Dom> = list
            .iter()
            .enumerate()
            .map(|(i, one)| chip(app, &target_label(model, one), &format!("workspace-connect-target-{i}"), act(ConnectAct::Target(one.clone())), st.target.as_ref() == Some(one)))
            .collect();
        rows.push(pieces::flex_row("gap: 8px; flex-wrap: wrap;", chips));
    }
    match (&st.doing, &st.servers) {
        (Doing::Updating { steps, .. }, _) => {
            let mut lines = vec![bold(&t("azworkspace-pageconnect-updating"))];
            lines.extend(steps.iter().map(|(proxy, step)| plain(&format!("{}: {}", model.proxy_label(proxy), ws_look::say(&step.words())))));
            rows.push(boxed("workspace-connect-updating", lines));
        }
        (Doing::Asking(_), _) => rows.push(muted(&t("azworkspace-busy-pageconnect-servers")).with_id("workspace-connect-asking")),
        (Doing::Nothing | Doing::Finding | Doing::Working, Servers::NotAsked) => {}
        (Doing::Nothing | Doing::Finding | Doing::Working, Servers::NotReady(late)) => rows.push(not_ready(st, model, app, late)),
        (Doing::Nothing | Doing::Finding | Doing::Working, Servers::Ready(SiteThere::Silent(words))) => rows.push(boxed(
            "workspace-connect-site-unknown",
            vec![plain(&ws_look::say(words)), controls(vec![button(app, "azworkspace-pageconnect-again", "workspace-connect-ask-servers", act(ConnectAct::AskServers))])],
        )),
        (Doing::Nothing | Doing::Finding | Doing::Working, Servers::Ready(SiteThere::NotThere)) => {
            rows.push(ws_look::path_field(app, key(ConnectField::Source), &st.drafts.source, "azworkspace-pageconnect-source", "azworkspace-pageconnect-source-placeholder", "workspace-connect-source", PathKind::File));
        }
        (Doing::Nothing | Doing::Finding | Doing::Working, Servers::Ready(SiteThere::There)) => {}
    }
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

/// What a row that runs does now.
fn running(st: &ConnectUi, step: Step) -> String {
    let host = st.plan.as_ref().map_or("", |plan| plan.host.as_str());
    match step {
        Step::Token => match st.way() {
            Some(Way::Provider(id)) => t_args("azworkspace-pageconnect-run-key", &[("provider", Arg::from(id.name()))]),
            Some(Way::Cloudflare | Way::DomainConnect | Way::Manual) | None => t("azworkspace-pageconnect-run-token"),
        },
        Step::Records if st.way() == Some(Way::DomainConnect) && st.dc_url.is_some() => match site_of(st.dc_url.as_deref().unwrap_or_default()) {
            PageSite::Known(_) => t("azworkspace-pageconnect-row-dc-waiting"),
            PageSite::Other(host) => t_args("azworkspace-connect-elsewhere", &[("host", Arg::from(host))]),
        },
        Step::Records => t("azworkspace-pageconnect-run-records"),
        Step::Resolves if st.missing.is_empty() => t_args("azworkspace-pageconnect-run-resolves", &[("host", Arg::from(host))]),
        Step::Resolves => t_args("azworkspace-pageconnect-run-resolves-again", &[("missing", Arg::from(st.missing.join(", ")))]),
        Step::Registered => t(match &st.servers {
            Servers::Ready(SiteThere::NotThere) => "azworkspace-pageconnect-run-send",
            Servers::Ready(SiteThere::There | SiteThere::Silent(_)) | Servers::NotAsked | Servers::NotReady(_) => "azworkspace-pageconnect-run-site",
        }),
        Step::Certificate => t("azworkspace-pageconnect-run-certificate"),
    }
}

/// What came of a row that is done.
fn done(st: &ConnectUi, step: Step) -> String {
    match step {
        Step::Token => {
            let zone = Arg::from(st.zone.as_ref().map_or("", |zone| zone.name.as_str()));
            match (&st.kept, st.way()) {
                (_, Some(Way::Provider(id))) => t_args("azworkspace-pageconnect-did-key", &[("provider", Arg::from(id.name()))]),
                (Kept::AsBefore, _) => t_args("azworkspace-pageconnect-did-token", &[("zone", zone)]),
                (Kept::Saved, _) => t_args("azworkspace-pageconnect-did-token-saved", &[("zone", zone)]),
                (Kept::Refused(words), _) => t_args("azworkspace-pageconnect-did-token-unsaved", &[("zone", zone), ("why", Arg::from(ws_look::say(words)))]),
            }
        }
        Step::Records => {
            let Some(records) = &st.records else { return t("azworkspace-pageconnect-row-done") };
            let parts = [
                ("azworkspace-pageconnect-did-added", &records.created),
                ("azworkspace-pageconnect-did-removed", &records.deleted),
                ("azworkspace-pageconnect-did-kept", &records.kept),
            ];
            parts.iter().filter(|(_, list)| !list.is_empty()).map(|(words, list)| t_args(words, &[("records", Arg::from(list.join(", ")))])).collect::<Vec<_>>().join(" ")
        }
        Step::Resolves => st.plan.as_ref().map_or_else(String::new, |plan| {
            let addresses: Vec<String> = plan.addresses.iter().map(ToString::to_string).collect();
            t_args("azworkspace-pageconnect-did-resolves", &[("host", Arg::from(plan.host.as_str())), ("addresses", Arg::from(addresses.join(", ")))])
        }),
        Step::Registered => t(match st.registration {
            Some(Registration::AlreadyServed) => "azworkspace-pageconnect-row-served",
            Some(Registration::New) => "azworkspace-pageconnect-did-sent",
            None => "azworkspace-pageconnect-row-done",
        }),
        // who issued it and that the servers renew it, as every server showed it
        Step::Certificate => {
            let now = st.page.as_ref().and_then(|page| st.kinds.get(page)).and_then(|kinds| kinds.first()).map_or_else(|| t("azworkspace-pageconnect-row-done"), |(_, kind)| ws_look::say(&kind.words()));
            match st.yes.replace.first() {
                Some((_, before)) => t_args("azworkspace-pageconnect-did-replace", &[("now", Arg::from(now)), ("before", Arg::from(ws_look::say(&before.words())))]),
                None => now,
            }
        }
    }
}

/// The words after the name of a row.
fn detail(st: &ConnectUi, step: Step, row: &Row) -> String {
    match row {
        Row::Waiting => t("azworkspace-pageconnect-row-waiting"),
        Row::Running => running(st, step),
        Row::Done => done(st, step),
        Row::Skipped => t("azworkspace-pageconnect-row-skipped"),
        Row::Failed(stop) => ws_look::say(&stop.words),
    }
}

/// One row: its mark, its name, one line; a red row adds its fix line and its buttons.
fn step_row(st: &ConnectUi, model: &Workspace, app: &RefAny, step: Step) -> Dom {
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
        match stop.fix {
            // the words of the stop and the buttons say it
            ConnectFix::TryAgain | ConnectFix::ImportKey | ConnectFix::TokenPermission | ConnectFix::NameSource => {}
            ConnectFix::NewToken
            | ConnectFix::AddZone
            | ConnectFix::SwitchNameServers
            | ConnectFix::ReplaceRecords
            | ConnectFix::WaitForDns
            | ConnectFix::UseDnsProof
            | ConnectFix::SendToken
            | ConnectFix::ReplaceCertificate => parts.push(plain(&ws_look::say(&stop.fix.words())).with_id(format!("workspace-connect-fix-{slug}").as_str())),
        }
        let writes = !matches!(st.way(), Some(Way::Manual | Way::DomainConnect));
        match &stop.goes {
            // every certificate that goes, when there is more than the one in the words of the stop
            Goes::Certificates(all) if all.len() > 1 => parts.extend(all.iter().map(|(server, kind)| plain(&format!("{}: {}", model.proxy_label(server), ws_look::say(&kind.words()))))),
            Goes::Records(_) if writes => parts.push(plain(&t("azworkspace-pageconnect-replace-deletes")).with_id("workspace-connect-replace-deletes")),
            Goes::Certificates(_) | Goes::Records(_) | Goes::Nothing => {}
        }
        let mut buttons = Vec::new();
        if stop.fix == ConnectFix::ReplaceRecords && writes {
            buttons.push(primary(app, "azworkspace-pageconnect-replace", "workspace-connect-replace", act(ConnectAct::Replace)));
        }
        if stop.fix == ConnectFix::ReplaceCertificate {
            buttons.push(primary(app, "azworkspace-pageconnect-replace-certificate", "workspace-connect-replace-certificate", act(ConnectAct::ReplaceCertificate)));
        }
        if stop.fix == ConnectFix::SendToken {
            buttons.push(primary(app, "azworkspace-pageconnect-send-token", "workspace-connect-send-token", act(ConnectAct::SendToken)));
        }
        if matches!(stop.fix, ConnectFix::NewToken | ConnectFix::TokenPermission | ConnectFix::AddZone) {
            match st.way() {
                Some(Way::Cloudflare) => {
                    buttons.push(button(app, "azworkspace-zone-tokens-page", "workspace-connect-tokens-page", Act::OpenUrl(TOKENS_PAGE.to_string())));
                    buttons.push(button(app, "azworkspace-pageconnect-new-token", "workspace-connect-new-token", act(ConnectAct::NewToken)));
                }
                Some(Way::Provider(_)) => buttons.push(button(app, "azworkspace-pageconnect-new-key", "workspace-connect-new-key", act(ConnectAct::NewToken))),
                Some(Way::DomainConnect | Way::Manual) | None => {}
            }
        }
        if stop.fix == ConnectFix::NameSource {
            buttons.push(primary(app, "azworkspace-pageconnect-name-source", "workspace-connect-name-source", act(ConnectAct::NameSource)));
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

fn progress(st: &ConnectUi, model: &Workspace, f: &Facts<'_>, app: &RefAny) -> Vec<Dom> {
    let mut rows: Vec<Dom> = said_words(f.notice).into_iter().collect();
    if let Some(plan) = &st.plan {
        rows.push(code(&plan.host).with_id("workspace-connect-host-shown"));
    }
    rows.extend(Step::ALL.iter().map(|step| step_row(st, model, app, *step)));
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
