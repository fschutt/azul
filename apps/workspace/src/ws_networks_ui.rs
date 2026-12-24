//! The Networks tab of the Pages and the Runners sections, and the sheets that go with it.
//!
//! Built like the groups of the people sections: a flat list of networks on the left, the open one on the right (a phone
//! shows the list, and the open network as a bottom sheet). The tab is there from the second network of a kind on; with one,
//! a small card on the machines tab says how to make another. Every change is a model command; the page shows its words.
//! Where a program has a verb for what a button does, the command is one line under it.

use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    admin_model::Workspace,
    checks::Level,
    installs::Program,
    networks::{Network, NetworkKind, NetworkRow, NetworkSync, DEFAULT_MEMORY_MB, DEFAULT_SURGE_HEADROOM_MB, NETWORK_NAME_MAX},
};

use crate::{
    screen::Facts,
    ws::Field,
    ws_actions::Act,
    ws_cli,
    ws_deploy::{DeployAct, DeploySheet},
    ws_fleet::FleetAct,
    ws_group_sheets::said_words,
    ws_groups_ui::{chip, gbutton, PICKED},
    ws_look::{self, button, card, controls, danger, dot, field, frame_page, heading, idle_button, muted, plain, pressable, primary},
    ws_networks::{open_network, NetworkField, NetworkSheet, NetworksAct, NetworksUi},
    ws_programs::ProgramsAct,
};

/// The key the look layer gives a field of the form.
fn key(field: NetworkField) -> Field {
    Field::Networks(field)
}

/// A button of the networks as an `Act`.
pub(crate) fn act(a: NetworksAct) -> Act {
    Act::Networks(a)
}

/// The words of the kind of network the section is about, for headings.
fn kind_slug(kind: NetworkKind) -> &'static str {
    match kind {
        NetworkKind::Pages => "pages",
        NetworkKind::Runners => "runners",
    }
}

/// A button that changes the networks: off, with the reason, when the person may not.
fn change(model: &Workspace, f: &Facts<'_>, app: &RefAny, label: &str, id: &str, press: Act) -> Dom {
    gbutton(app, label, id, press, f.may_manage_servers(model), "azworkspace-networks-not-allowed")
}

// ---- the tab ----

fn network_row(app: &RefAny, row: &NetworkRow, index: usize, selected: bool) -> Dom {
    let counts = t_args("azworkspace-networks-counts", &[("servers", Arg::from(row.members.len())), ("pages", Arg::from(row.pages.len()))]);
    let lines = vec![pieces::block("font-weight: bold; font-size: 14px;", pieces::text(row.name.as_str())), muted(&counts)];
    let tint = if selected { PICKED } else { "" };
    let inside = pieces::flex_row(
        &format!("gap: 12px; align-items: center; flex-wrap: wrap; padding: 8px 12px; border: 1px solid rgba(127, 127, 127, 0.35); border-radius: 8px; min-width: 0px; {tint}"),
        vec![dot(row.level), pieces::column("gap: 1px; flex-grow: 1; min-width: 120px;", lines)],
    );
    pressable(app, inside, &row.name, act(NetworksAct::Open(row.id.clone()))).with_id(format!("workspace-network-row-{index}").as_str())
}

/// The page of the networks: the ones of each kind, and the open one beside them.
pub(crate) fn page(st: &NetworksUi, model: &Workspace, f: &Facts<'_>, app: &RefAny) -> Dom {
    let rows: Vec<NetworkRow> = model.network_rows();
    let open = open_network(st, model);
    let mut list = Vec::new();
    for kind in NetworkKind::ALL.into_iter().filter(|kind| rows.iter().any(|row| row.kind == *kind)) {
        let new = change(model, f, app, "azworkspace-networks-new", &format!("workspace-network-new-{}", kind_slug(kind)), act(NetworksAct::Sheet(NetworkSheet::New { kind })));
        list.push(pieces::flex_row("gap: 10px; justify-content: space-between;", vec![heading(&ws_look::say(&kind.label())), new]));
        list.extend(rows.iter().enumerate().filter(|(_, row)| row.kind == kind).map(|(i, row)| network_row(app, row, i, !f.phone && open.as_deref() == Some(row.id.as_str()))));
    }
    if rows.is_empty() {
        list.push(muted(&t("azworkspace-networks-none")).with_id("workspace-networks-empty"));
    }
    let list = pieces::column("gap: 6px; flex-grow: 1; min-width: 0px;", list);
    let inside = match open {
        Some(id) if !f.phone => pieces::flex_row("gap: 14px; align-items: flex-start; min-width: 0px;", vec![list, pieces::column("width: 400px; flex-shrink: 0;", vec![network_card(model, f, app, &id)])]),
        Some(_) | None => list,
    };
    frame_page("workspace-page-networks", vec![inside])
}

/// How much memory the websites of a server may take, one row for each network it is in, with the button that changes it.
pub(crate) fn memory_of(model: &Workspace, f: &Facts<'_>, app: &RefAny, server: &str) -> Vec<Dom> {
    let networks = model.networks_of_server(server).into_iter().filter(|network| network.kind == NetworkKind::Pages);
    networks
        .enumerate()
        .map(|(i, network)| {
            let summary = t_args(
                "azworkspace-pages-memory-summary",
                &[
                    ("network", Arg::from(network.name.as_str())),
                    ("memory", Arg::from(network.memory_mb.unwrap_or(DEFAULT_MEMORY_MB) as usize)),
                    ("headroom", Arg::from(network.surge_headroom_mb.unwrap_or(DEFAULT_SURGE_HEADROOM_MB) as usize)),
                ],
            );
            let open = Act::Deploy(DeployAct::Sheet(DeploySheet::Memory { network: network.id.clone() }));
            let edit = change(model, f, app, "azworkspace-pages-memory-edit", &format!("workspace-server-memory-{i}"), open);
            card(&format!("workspace-server-memory-row-{i}"), vec![muted(&summary), controls(vec![edit])])
        })
        .collect()
}

/// The row of a change that no server knows of, with the button that sends it again. `None`: there is none.
pub(crate) fn unsent(network: &Network, model: &Workspace, f: &Facts<'_>, app: &RefAny, id: &str) -> Option<Dom> {
    let words = network.sent.words()?;
    let again = change(model, f, app, "azworkspace-try-again", &format!("{id}-again"), Act::Fleet(FleetAct::Publish(network.id.clone())));
    let cells = vec![dot(Level::Warn), pieces::block("flex-grow: 1; font-size: 14px; min-width: 120px;", pieces::text(ws_look::say(&words))), controls(vec![again])];
    Some(pieces::flex_row("gap: 10px; align-items: center; flex-wrap: wrap; min-width: 0px;", cells).with_id(id))
}

/// The open network: its servers, the pages it serves, and what can be done with it.
pub(crate) fn network_card(model: &Workspace, f: &Facts<'_>, app: &RefAny, id: &str) -> Dom {
    let Some(row) = model.network_rows().into_iter().find(|r| r.id == id) else {
        return card("workspace-network-detail", vec![muted(&t("azworkspace-networks-none-open"))]);
    };
    let mut rows = vec![
        pieces::block("font-weight: bold; font-size: 18px;", pieces::text(row.name.as_str())),
        muted(&ws_look::say(&row.kind.label())),
    ];
    rows.extend(model.network(id).and_then(|network| unsent(network, model, f, app, "workspace-network-unsent")));
    rows.push(heading(&t("azworkspace-networks-servers")));
    if row.members.is_empty() {
        rows.push(muted(&t("azworkspace-networks-no-servers")).with_id("workspace-network-no-servers"));
    }
    for (i, member) in row.members.iter().enumerate() {
        let version = member.version.as_deref().map(|v| t_args("azworkspace-pages-vm-version", &[("version", Arg::from(v))])).unwrap_or_default();
        let mut lines = vec![pieces::block("font-weight: bold; font-size: 14px;", pieces::text(member.name.as_str())), muted(&ws_look::say(&member.state)), muted(&version)];
        // azproxy hands apps from server to server only when each of them is in one network
        let networks = model.networks_of_server(&member.server).into_iter().filter(|network| network.kind == NetworkKind::Pages).count();
        if row.kind == NetworkKind::Pages && networks > 1 {
            lines.push(muted(&t_args("azworkspace-networks-apps-alone", &[("count", Arg::from(networks))])).with_id(format!("workspace-network-member-alone-{i}").as_str()));
        }
        let cells = vec![
            dot(member.level),
            pieces::column("gap: 1px; flex-grow: 1; min-width: 120px;", lines),
            controls(vec![change(model, f, app, "azworkspace-networks-remove-server", &format!("workspace-network-member-remove-{i}"), act(NetworksAct::Sheet(NetworkSheet::RemoveServer { id: id.to_string(), server: member.server.clone() })))]),
        ];
        rows.push(pieces::flex_row("gap: 10px; align-items: center; flex-wrap: wrap; padding: 4px 2px; min-width: 0px;", cells).with_id(format!("workspace-network-member-{i}").as_str()));
    }
    rows.push(controls(vec![change(model, f, app, "azworkspace-networks-add-server", "workspace-network-add-server", act(NetworksAct::Sheet(NetworkSheet::AddServer { id: id.to_string() })))]));
    if row.kind == NetworkKind::Pages {
        rows.push(heading(&t("azworkspace-networks-pages")));
        if row.pages.is_empty() {
            rows.push(muted(&t("azworkspace-networks-no-pages")).with_id("workspace-network-no-pages"));
        }
        for (i, (_, name)) in row.pages.iter().enumerate() {
            rows.push(plain(name).with_id(format!("workspace-network-page-{i}").as_str()));
        }
    }
    if let Some(line) = model.network_sync(id).ok().and_then(|sync| sync.create_command()) {
        rows.extend(ws_cli::command(app, "workspace-network-command", &line));
    }
    card("workspace-network-detail", rows)
}

/// The small card beside the servers of a kind while they are all in one network: how to make another.
pub(crate) fn hint(model: &Workspace, f: &Facts<'_>, app: &RefAny, kind: NetworkKind) -> Option<Dom> {
    if model.networks_of_kind(kind).len() != 1 {
        return None;
    }
    let id = format!("workspace-networks-hint-{}", kind_slug(kind));
    let press = act(NetworksAct::Sheet(NetworkSheet::New { kind }));
    let make = if f.may_manage_servers(model) { button(app, "azworkspace-networks-new", &format!("{id}-new"), press) } else { idle_button(app, "azworkspace-networks-new", &format!("{id}-new"), press, "azworkspace-networks-not-allowed") };
    Some(card(&id, vec![plain(&t(if kind == NetworkKind::Pages { "azworkspace-networks-hint-pages" } else { "azworkspace-networks-hint-runners" })), controls(vec![make])]))
}

// ---- the sheets ----

/// "Cancel" and the buttons after it. A phone's "Cancel" goes back to the network.
fn foot(app: &RefAny, back: Option<&str>, buttons: Vec<Dom>) -> Dom {
    let mut row = vec![button(app, "azworkspace-cancel", "workspace-sheet-cancel", act(NetworksAct::Back(back.map(str::to_string))))];
    row.extend(buttons);
    controls(row)
}

/// The title (a key) and the content of a sheet of the networks.
pub(crate) fn sheet(st: &NetworksUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, sheet: &NetworkSheet) -> (&'static str, Dom) {
    let (title, rows) = match sheet {
        NetworkSheet::Network { id } => ("azworkspace-networks-sheet-network", vec![network_card(model, f, app, id), controls(vec![button(app, "azworkspace-close", "workspace-sheet-close", Act::CloseSheet)])]),
        NetworkSheet::New { kind } => ("azworkspace-networks-sheet-new", new_form(st, f, app, *kind)),
        NetworkSheet::AddServer { id } => ("azworkspace-networks-sheet-add", add_server(model, f, app, id)),
        NetworkSheet::RemoveServer { id, server } => ("azworkspace-networks-sheet-remove", remove_server(model, f, app, id, server)),
    };
    (title, pieces::column("gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;", rows))
}

fn new_form(st: &NetworksUi, f: &Facts<'_>, app: &RefAny, kind: NetworkKind) -> Vec<Dom> {
    let typed = st.drafts.name.trim().to_string();
    let mut rows: Vec<Dom> = Vec::new();
    rows.extend(said_words(f.notice));
    rows.push(field(app, key(NetworkField::Name), &st.drafts.name, "azworkspace-networks-name", "azworkspace-networks-name-ph", "workspace-network-name", "gap: 3px;"));
    rows.push(muted(&t_args("azworkspace-networks-name-rule", &[("max", Arg::from(NETWORK_NAME_MAX))])));
    if !typed.is_empty() {
        let sync = NetworkSync { name: typed, kind, members: Vec::new() };
        if let Some(line) = sync.create_command() {
            rows.extend(ws_cli::command(app, "workspace-network-new-command", &line));
        }
    }
    rows.push(foot(app, None, vec![primary(app, "azworkspace-networks-create", "workspace-network-create", act(NetworksAct::Create(kind)))]));
    rows
}

/// The servers that could join, and the ones that need their program first.
fn add_server(model: &Workspace, f: &Facts<'_>, app: &RefAny, id: &str) -> Vec<Dom> {
    let program = model.network(id).map_or(Program::Azproxy, |n| n.kind.program());
    let mut rows: Vec<Dom> = said_words(f.notice).into_iter().collect();
    let candidates = model.network_candidates(id);
    if candidates.is_empty() {
        rows.push(muted(&t("azworkspace-networks-add-none")).with_id("workspace-network-add-none"));
    }
    for (i, candidate) in candidates.iter().enumerate() {
        let name = pieces::block("font-weight: bold; font-size: 14px; flex-grow: 1; min-width: 120px;", pieces::text(candidate.name.as_str()));
        let button_dom = if candidate.ready {
            primary(app, "azworkspace-networks-add", &format!("workspace-network-add-{i}"), act(NetworksAct::Member { id: id.to_string(), server: candidate.server.clone(), on: true }))
        } else {
            button(app, "azworkspace-networks-install-first", &format!("workspace-network-install-{i}"), Act::Programs(ProgramsAct::Install { server: candidate.server.clone(), program }))
        };
        let note = if candidate.ready { String::new() } else { t_args("azworkspace-networks-needs-program", &[("program", Arg::from(program.bin()))]) };
        rows.push(pieces::flex_row("gap: 10px; align-items: center; flex-wrap: wrap; padding: 4px 2px; min-width: 0px;", vec![name, muted(&note), controls(vec![button_dom])]).with_id(format!("workspace-network-candidate-{i}").as_str()));
    }
    rows.push(foot(app, Some(id), Vec::new()));
    rows
}

/// The question before a server leaves a network: what it means for the pages, and the command.
fn remove_server(model: &Workspace, f: &Facts<'_>, app: &RefAny, id: &str, server: &str) -> Vec<Dom> {
    let name = model.server(server).map_or_else(|| server.to_string(), |s| s.name.clone());
    let network = model.network(id).map(|n| n.name.clone()).unwrap_or_default();
    let mut rows = vec![plain(&t_args("azworkspace-networks-remove-ask", &[("server", Arg::from(name.as_str())), ("network", Arg::from(network.as_str()))])), muted(&t("azworkspace-networks-remove-note"))];
    rows.extend(said_words(f.notice));
    if let Some(line) = model.network_sync(id).ok().and_then(|sync| {
        let proxy = model.program_name(server, Program::Azproxy);
        sync.remove_command(&[proxy.as_str()])
    }) {
        rows.extend(ws_cli::command(app, "workspace-network-remove-command", &line));
    }
    rows.push(foot(app, Some(id), vec![danger(app, "azworkspace-networks-remove-go", "workspace-network-remove-go", act(NetworksAct::Member { id: id.to_string(), server: server.to_string(), on: false }))]));
    rows
}

/// The chips of the networks a page is served by, or the one switch while there is one network. `None` when there is none.
pub(crate) fn served_by(model: &Workspace, f: &Facts<'_>, app: &RefAny, page: &azworkspace_core::pages::Page) -> Option<Vec<Dom>> {
    let networks = model.networks_of_kind(NetworkKind::Pages);
    if networks.is_empty() {
        return None;
    }
    let may = f.may_manage_servers(model);
    let mut rows = vec![heading(&t("azworkspace-networks-served-by"))];
    if let [only] = networks.as_slice() {
        let on = page.networks.contains(&only.id);
        let names: Vec<String> = only.members.iter().filter_map(|m| model.server(m).map(|s| s.name.clone())).collect();
        let text = if names.is_empty() { t("azworkspace-networks-your-servers") } else { names.join(", ") };
        let press = act(NetworksAct::PageNetwork { page: page.id.clone(), network: only.id.clone(), on: !on });
        rows.push(crate::ws_runners_ui::switch(app, "workspace-page-network-0", &text, on, press, may));
        return Some(rows);
    }
    let chips: Vec<Dom> = networks
        .iter()
        .enumerate()
        .map(|(i, network)| {
            let on = page.networks.contains(&network.id);
            let press = act(NetworksAct::PageNetwork { page: page.id.clone(), network: network.id.clone(), on: !on });
            let id = format!("workspace-page-network-{i}");
            if may { chip(app, &network.name, &id, press, on) } else { ws_look::button_text(app, &network.name, &id, press) }
        })
        .collect();
    rows.push(pieces::flex_row("gap: 8px; flex-wrap: wrap;", chips));
    Some(rows)
}

/// A tag with the name of a network, for the rows of a page.
#[cfg(test)]
pub(crate) fn name_tag(name: &str) -> Dom {
    crate::ws_groups_ui::tag(name, crate::ws_groups_ui::GREY)
}
