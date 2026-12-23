//! The sheet of "Open website file", and the lines about the file on the card of a page.

use azul::{file::DiskSpace, prelude::*};
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    admin_model::Workspace,
    checks::Level,
    installs::Program,
    networks::NetworkKind,
    page_file::{file_name, OnDisk, PageFile, PushStep},
    pages::Page,
};

use crate::{
    screen::Facts,
    ws::Field,
    ws_actions::Act,
    ws_group_sheets::said_words,
    ws_groups_ui::{chip, gbutton},
    ws_look::{self, button, controls, dot, field, grey_dot, heading, idle_button, muted, plain, primary},
    ws_openfile::{FileAct, FileField, FileUi},
};

/// A button of the screen as an `Act`.
pub(crate) fn act(a: FileAct) -> Act {
    Act::File(a)
}

fn size(bytes: u64) -> String {
    DiskSpace::format_bytes(bytes).as_str().to_string()
}

/// One fact of the file: its name and its value.
fn fact(label: &str, value: &str, id: &str) -> Dom {
    pieces::flex_row(
        "gap: 10px; align-items: baseline; min-width: 0px;",
        vec![pieces::block("width: 90px; flex-shrink: 0; font-size: 12px; opacity: 0.75;", pieces::text(t(label))), pieces::block("font-size: 14px; min-width: 0px; word-break: break-all;", pieces::text(value))],
    )
    .with_id(id)
}

/// The publisher as a person compares it: the first 16 digits of the key, in groups.
pub(crate) fn publisher_words(key: &str) -> String {
    key.as_bytes().chunks(4).take(4).filter_map(|part| std::str::from_utf8(part).ok()).collect::<Vec<_>>().join(" ")
}

/// Whether a server of the network has the app runner, as far as the last look says: the others pass their visitors on to it.
fn has_runner(model: &Workspace, fleet: &crate::ws_fleet::FleetUi, network: &str) -> Option<bool> {
    let looks: Vec<bool> = model.network_proxies(network).iter().filter_map(|proxy| fleet.seen.get(proxy)?.as_ref().ok()).map(|seen| seen.nodes.iter().any(|node| node.node == azworkspace_core::fleet::Node::Azrun)).collect();
    (!looks.is_empty()).then(|| looks.contains(&true))
}

fn needs(model: &Workspace, fleet: &crate::ws_fleet::FleetUi, file: &PageFile, network: Option<&str>) -> Vec<Dom> {
    let mut rows = Vec::new();
    if file.needs_runner {
        let missing = network.and_then(|network| has_runner(model, fleet, network)) == Some(false);
        rows.push(pieces::flex_row("gap: 8px; align-items: center;", vec![if missing { dot(Level::Warn) } else { grey_dot() }, plain(&t(if missing { "azworkspace-file-runner-missing" } else { "azworkspace-file-needs-runner" }))]).with_id("workspace-file-runner"));
    }
    if file.needs_database {
        rows.push(pieces::flex_row("gap: 8px; align-items: center;", vec![grey_dot(), plain(&t("azworkspace-file-needs-database"))]).with_id("workspace-file-database"));
    }
    rows
}

/// The title (a key) and the content of the sheet.
pub(crate) fn sheet(st: &FileUi, model: &Workspace, fleet: &crate::ws_fleet::FleetUi, f: &Facts<'_>, app: &RefAny) -> (&'static str, Dom) {
    let mut rows: Vec<Dom> = said_words(f.notice).into_iter().collect();
    let close = |label: &str| button(app, label, "workspace-sheet-close", act(FileAct::Close));
    let Some(file) = &st.file else {
        rows.push(controls(vec![close("azworkspace-close")]));
        return ("azworkspace-file-title", pieces::column("gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;", rows));
    };
    rows.push(pieces::block("font-weight: bold; font-size: 18px;", pieces::text(if file.name.is_empty() { file_name(&file.path) } else { file.name.as_str() })));
    rows.push(ws_look::code(&file.path).with_id("workspace-file-path"));
    rows.push(pieces::column(
        "gap: 4px;",
        vec![
            fact("azworkspace-file-version", &file.version.to_string(), "workspace-file-version"),
            fact("azworkspace-file-publisher", &publisher_words(&file.publisher), "workspace-file-publisher"),
            fact("azworkspace-file-size", &size(file.bytes), "workspace-file-size"),
        ],
    ));
    rows.extend(needs(model, fleet, file, st.network.as_deref()));
    rows.push(field(app, Field::File(FileField::Host), &st.host, "azworkspace-pages-address", "azworkspace-pages-address-placeholder", "workspace-file-host", "gap: 3px;"));
    if file.hosts.len() > 1 {
        let chips = file.hosts.iter().take(12).enumerate().map(|(i, host)| chip(app, host, &format!("workspace-file-host-{i}"), act(FileAct::Host(host.clone())), st.host == *host)).collect();
        rows.push(pieces::flex_row("gap: 8px; flex-wrap: wrap;", chips));
    }
    let networks = model.networks_of_kind(NetworkKind::Pages);
    rows.push(heading(&t("azworkspace-networks-served-by")));
    if networks.len() > 1 {
        let chips = networks.iter().enumerate().map(|(i, n)| chip(app, &n.name, &format!("workspace-file-network-{i}"), act(FileAct::Network(n.id.clone())), st.network.as_deref() == Some(n.id.as_str()))).collect();
        rows.push(pieces::flex_row("gap: 8px; flex-wrap: wrap;", chips));
    }
    let proxies = st.network.as_deref().map(|id| model.network_proxies(id)).unwrap_or_default();
    if proxies.is_empty() {
        rows.push(muted(&t("azworkspace-file-no-servers")).with_id("workspace-file-no-servers"));
    }
    for (i, proxy) in proxies.iter().enumerate() {
        let name = model.server_of_program(proxy, Program::Azproxy).map_or(proxy.as_str(), |s| s.name.as_str());
        let step = st.steps.get(proxy);
        let light = match step {
            Some(PushStep::Done) => dot(Level::Ok),
            Some(PushStep::Failed) => dot(Level::Fail),
            Some(PushStep::Unsure) => dot(Level::Warn),
            _ => grey_dot(),
        };
        let words = step.map(|step| ws_look::say(&step.words())).unwrap_or_default();
        rows.push(pieces::flex_row("gap: 8px; align-items: center; min-width: 0px;", vec![light, pieces::block("font-size: 14px; flex-grow: 1;", pieces::text(name)), muted(&words)]).with_id(format!("workspace-file-server-{i}").as_str()));
    }
    let done = !st.steps.is_empty() && !st.pushing && st.steps.values().all(|step| *step == PushStep::Done);
    let push = act(FileAct::Push);
    let go = if st.pushing {
        idle_button(app, "azworkspace-file-push", "workspace-file-push", push, "azworkspace-busy")
    } else if proxies.is_empty() {
        idle_button(app, "azworkspace-file-push", "workspace-file-push", push, "azworkspace-file-no-servers")
    } else if done {
        button(app, "azworkspace-file-push-again", "workspace-file-push", push)
    } else {
        primary(app, "azworkspace-file-push", "workspace-file-push", push)
    };
    rows.push(controls(vec![close(if done { "azworkspace-close" } else { "azworkspace-cancel" }), go]));
    ("azworkspace-file-title", pieces::column("gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;", rows))
}

/// The lines about the file of a page on its card: where it is, and what to do when it changed or is gone.
pub(crate) fn part(st: &FileUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, page: &Page) -> Vec<Dom> {
    let Some(source) = &page.source else { return Vec::new() };
    let may = f.may_manage_servers(model);
    let mut rows = vec![heading(&t("azworkspace-file-heading")), ws_look::code(&source.path).with_id("workspace-page-file-path")];
    let line = |level: Level, text: String, id: &str, press: Dom| pieces::flex_row("gap: 8px; align-items: center; flex-wrap: wrap;", vec![dot(level), pieces::block("font-size: 13px; flex-grow: 1; min-width: 120px;", pieces::text(text)), controls(vec![press])]).with_id(id);
    match st.disk.get(&page.id) {
        Some(OnDisk::Changed) => rows.push(line(Level::Warn, t("azworkspace-file-changed"), "workspace-page-file-changed", gbutton(app, "azworkspace-file-review", "workspace-page-file-again", act(FileAct::Again(page.id.clone())), may, "azworkspace-pages-not-allowed"))),
        Some(OnDisk::Gone) => rows.push(line(Level::Warn, t_args("azworkspace-file-gone", &[("file", Arg::from(file_name(&source.path)))]), "workspace-page-file-gone", gbutton(app, "azworkspace-file-find", "workspace-page-file-find", act(FileAct::Pick), may, "azworkspace-pages-not-allowed"))),
        _ => {}
    }
    rows
}

#[cfg(test)]
#[path = "ws_openfile_ui_test.rs"]
mod ws_openfile_ui_test;
