//! The Servers view of the updates: the newest release, and a card for every network with its servers, the versions they run
//! and what an update does right now. The machines of azci have a card of their own.
//!
//! An update that needs a newer AzWorkspace is not offered: the page says so, with the button that leads there.

use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    admin_model::Workspace,
    checks::Level,
    fleet::{Node, NodeSeen, ServerSeen, Standing, Step},
    installs::Program,
    mesh::{Machine, MachineState, UpdateState},
    networks::Network,
};

use crate::{
    ws_changes_ui::day_and_clock,
    screen::Facts,
    ws_actions::Act,
    ws_fleet::{group_name, groups, outdated_machines, proxies_of, tally, FleetAct, FleetSheet, FleetUi, Run},
    ws_group_sheets::said_words,
    ws_groups_ui::{gbutton, tag, GREEN, GREY, YELLOW},
    ws_look::{self, button, card, controls, danger, dot, frame_page, grey_dot, heading, muted, plain, primary},
    ws_mesh::{MeshAct, MeshUi},
    ws_runners_ui::switch,
};

/// The box of a server in the card of its network.
const ROW: &str = "gap: 10px; align-items: center; flex-wrap: wrap; padding: 8px 10px; border: 1px solid rgba(127, 127, 127, 0.3); border-radius: 8px; min-width: 0px;";

/// A button of the screen as an `Act`.
pub(crate) fn act(a: FleetAct) -> Act {
    Act::Fleet(a)
}

const NOT_ALLOWED: &str = "azworkspace-networks-not-allowed";

/// Why the buttons that change servers are off now.
fn why_off(st: &FleetUi, model: &Workspace, f: &Facts<'_>) -> Option<&'static str> {
    if !f.may_manage_servers(model) {
        Some(NOT_ALLOWED)
    } else if st.running() || f.running > 0 {
        Some("azworkspace-busy")
    } else if st.release().is_some_and(|newest| newest.needs_newer) {
        Some("azworkspace-fleet-needs-newer")
    } else {
        None
    }
}

fn change(app: &RefAny, label: &str, id: &str, press: Act, off: Option<&'static str>) -> Dom {
    gbutton(app, label, id, press, off.is_none(), off.unwrap_or(NOT_ALLOWED))
}

/// `azproxy 0.2.0`, with the colour of how it stands.
fn node_tag(node: &NodeSeen) -> Dom {
    let text = format!("{} {}", node.node.bin(), node.version);
    match node.standing {
        _ if !node.active => tag(&t_args("azworkspace-fleet-stopped-tag", &[("program", Arg::from(text))]), YELLOW),
        Standing::Current => tag(&text, GREEN),
        Standing::Outdated => tag(&t_args("azworkspace-fleet-outdated-tag", &[("program", Arg::from(text))]), YELLOW),
        Standing::Unknown => tag(&text, GREY),
    }
}

/// The light and the words of a server.
fn standing(seen: Option<&Result<ServerSeen, azworkspace_core::words::Words>>, step: Option<&Step>) -> (Option<Level>, String) {
    if let Some(step) = step {
        let level = match step {
            Step::Updating | Step::Preparing | Step::Watching | Step::Skipped => None,
            Step::Updated | Step::Current => Some(Level::Ok),
            Step::TakenBack | Step::RolledBack(_) | Step::Failed(_) | Step::NoProgram => Some(Level::Warn),
            Step::Broken(_) | Step::Unknown(_) => Some(Level::Fail),
        };
        return (level, ws_look::say(&step.words()));
    }
    match seen {
        None => (None, t("azworkspace-fleet-not-looked")),
        Some(Err(words)) => (Some(Level::Fail), ws_look::say(words)),
        Some(Ok(seen)) if seen.nodes.iter().any(|node| !node.active) => (Some(Level::Fail), t("azworkspace-fleet-stopped-service")),
        Some(Ok(seen)) if seen.outdated() => (Some(Level::Warn), t("azworkspace-fleet-outdated")),
        Some(Ok(seen)) if seen.nodes.iter().any(|node| node.standing == Standing::Current) => (Some(Level::Ok), t("azworkspace-fleet-current")),
        Some(Ok(_)) => (None, t("azworkspace-fleet-unknown")),
    }
}

fn server_row(st: &FleetUi, model: &Workspace, app: &RefAny, network: Option<&Network>, proxy: &str, run: Option<&Run>, (card, id): (&str, &str), off: Option<&'static str>) -> Dom {
    let server = model.server_of_program(proxy, Program::Azproxy);
    let (name, host) = server.map_or((proxy, ""), |s| (s.name.as_str(), s.host.as_str()));
    let seen = st.seen.get(proxy);
    let (level, words) = standing(seen, run.and_then(|run| run.steps.get(proxy)));
    let mut tags = Vec::new();
    if let Some(Ok(seen)) = seen {
        tags.extend(seen.nodes.iter().map(node_tag));
        if let Some((_, signed)) = seen.lists.iter().find(|(list, _)| network.is_some_and(|network| *list == network.name)) {
            let (day, clock) = day_and_clock(*signed);
            tags.push(tag(&t_args("azworkspace-fleet-list-tag", &[("date", Arg::from(format!("{day} {clock}")))]), GREY));
        }
        if seen.runs_apps() {
            tags.push(tag(&t("azworkspace-fleet-runs-apps"), GREEN).with_id(format!("{id}-apps").as_str()));
        } else if seen.nodes.iter().any(|node| node.node == Node::Azproxy) {
            // without the app runner another server of the network runs the apps for it
            let off = off.or(seen.outdated().then_some("azworkspace-fleet-runner-old"));
            tags.push(change(app, "azworkspace-fleet-runner", &format!("{id}-runner"), act(FleetAct::Runner { network: card.to_string(), proxy: proxy.to_string() }), off));
        }
    }
    pieces::flex_row(
        ROW,
        vec![
            level.map_or_else(grey_dot, dot),
            pieces::column(
                "gap: 1px; flex-grow: 1; min-width: 150px;",
                vec![pieces::block("font-weight: bold; font-size: 14px;", pieces::text(name)), pieces::block("font-family: monospace; font-size: 11px; opacity: 0.7; word-break: break-all;", pieces::text(host)), muted(&words)],
            ),
            pieces::flex_row("gap: 6px; flex-wrap: wrap; min-width: 0px;", tags),
        ],
    )
    .with_id(id)
}

/// The card of a network of pages, or of the servers that are in none ([`ALONE`]).
fn network_card(st: &FleetUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, id: &str, index: usize) -> Dom {
    let network = model.network(id);
    let title = network.map_or_else(|| t("azworkspace-fleet-alone"), |network| network.name.clone());
    let proxies = proxies_of(model, id);
    let count = tally(st, model, id);
    let run = st.run.as_ref().filter(|run| run.network == id);
    let state = if count.all == 0 {
        t("azworkspace-networks-no-servers")
    } else if count.silent == count.all {
        t("azworkspace-fleet-not-looked")
    } else if count.outdated > 0 {
        t_args("azworkspace-fleet-count", &[("count", Arg::from(count.outdated)), ("all", Arg::from(count.all))])
    } else if st.release().is_some() {
        t("azworkspace-fleet-all-current")
    } else {
        String::new()
    };
    let mut rows = vec![pieces::flex_row("gap: 10px; align-items: baseline; flex-wrap: wrap;", vec![pieces::block("font-weight: bold; font-size: 16px;", pieces::text(title.as_str())), muted(&state)])];
    let off = why_off(st, model, f);
    let unsent = network.and_then(|network| crate::ws_networks_ui::unsent(network, model, f, app, &format!("workspace-fleet-{index}-unsent")));
    // its button does the same as "Send server list"
    let sends_again = unsent.is_some();
    rows.extend(unsent);
    rows.extend(proxies.iter().enumerate().map(|(i, proxy)| server_row(st, model, app, network, proxy, run, (id, &format!("workspace-fleet-{index}-server-{i}")), off)));
    let id = id.to_string();
    let mut buttons = Vec::new();
    if count.outdated > 0 {
        buttons.push(change(app, "azworkspace-fleet-update", &format!("workspace-fleet-{index}-update"), act(FleetAct::Update(Some(id.clone()))), off));
    }
    if count.kept > 0 {
        // the way back stays open when the release needs a newer app
        let off = off.filter(|reason| *reason != "azworkspace-fleet-needs-newer");
        buttons.push(change(app, "azworkspace-fleet-back", &format!("workspace-fleet-{index}-back"), act(FleetAct::AskBack(id.clone())), off));
    }
    if count.all > 0 && network.is_some() && !sends_again {
        buttons.push(change(app, "azworkspace-fleet-list", &format!("workspace-fleet-{index}-list"), act(FleetAct::Publish(id.clone())), off.filter(|reason| *reason != "azworkspace-fleet-needs-newer")));
    }
    if !buttons.is_empty() {
        rows.push(controls(buttons));
    }
    if let Some(network) = network.filter(|_| count.all > 0) {
        let on = network.updates.auto;
        rows.push(switch(app, &format!("workspace-fleet-{index}-auto"), &t("azworkspace-fleet-auto"), on, act(FleetAct::Auto { network: id, on: !on }), f.may_manage_servers(model)));
    }
    card(&format!("workspace-fleet-{index}"), rows)
}

fn machine_row(app: &RefAny, machine: &Machine, index: usize, off: Option<&'static str>) -> Dom {
    let version = machine.version.clone().unwrap_or_default();
    let (level, state, outdated) = match (&machine.state, &machine.update) {
        (MachineState::Silent(_), _) => (Some(Level::Fail), t("azworkspace-fleet-unreachable"), false),
        (_, UpdateState::Available(_)) => (Some(Level::Warn), t("azworkspace-fleet-outdated"), true),
        (_, UpdateState::Other(_)) => (None, t("azworkspace-fleet-other"), false),
        (_, UpdateState::Current) => (Some(Level::Ok), t("azworkspace-fleet-current"), false),
        _ => (None, t("azworkspace-fleet-unknown"), false),
    };
    let mut cells = vec![
        level.map_or_else(grey_dot, dot),
        pieces::column("gap: 1px; flex-grow: 1; min-width: 150px;", vec![pieces::block("font-weight: bold; font-size: 14px;", pieces::text(machine.name.as_str())), muted(&state)]),
        tag(&format!("azci {version}"), if outdated { YELLOW } else { GREY }),
    ];
    if outdated {
        cells.push(controls(vec![change(app, "azworkspace-fleet-update", &format!("workspace-fleet-machine-{index}-update"), Act::Mesh(MeshAct::Update(crate::ws_mesh::Named::of(machine))), off)]));
    }
    pieces::flex_row(ROW, cells).with_id(format!("workspace-fleet-machine-{index}").as_str())
}

/// The Servers view of the updates.
pub(crate) fn page(st: &FleetUi, mesh: &MeshUi, model: &Workspace, f: &Facts<'_>, app: &RefAny) -> Dom {
    let groups = groups(model);
    let outdated = groups.iter().map(|id| tally(st, model, id).outdated).sum::<usize>() + outdated_machines(&mesh.machines).len();
    let off = why_off(st, model, f);
    let nothing = if outdated == 0 { Some("azworkspace-nothing-to-update") } else { None };
    let mut buttons = vec![change(app, "azworkspace-check", "workspace-fleet-look", act(FleetAct::Look), (f.running > 0).then_some("azworkspace-busy"))];
    if off.or(nothing).is_none() {
        buttons.push(primary(app, "azworkspace-fleet-update-all", "workspace-fleet-update-all", act(FleetAct::Update(None))));
    } else {
        buttons.push(change(app, "azworkspace-fleet-update-all", "workspace-fleet-update-all", act(FleetAct::Update(None)), off.or(nothing)));
    }
    buttons.push(change(app, "azworkspace-fleet-import", "workspace-fleet-import", act(FleetAct::PickFolder), (!f.may_manage_servers(model)).then_some(NOT_ALLOWED).or(st.running().then_some("azworkspace-busy"))));
    let mut children = vec![controls(buttons)];
    if let Some(version) = st.newer_app() {
        let needs = st.release().is_some_and(|newest| newest.needs_newer);
        let words = t_args(if needs { "azworkspace-fleet-app-first" } else { "azworkspace-fleet-app-newer" }, &[("version", Arg::from(version))]);
        children.push(
            pieces::flex_row(ROW, vec![dot(Level::Warn), pieces::block("flex-grow: 1; font-size: 14px; min-width: 150px;", pieces::text(words)), controls(vec![primary(app, "azworkspace-fleet-app-update", "workspace-fleet-app", act(FleetAct::OpenApps))])])
                .with_id("workspace-fleet-app-row"),
        );
    }
    match &st.newest {
        Some(Ok(newest)) => {
            children.push(plain(&t_args("azworkspace-fleet-newest", &[("version", Arg::from(newest.version.as_str()))])).with_id("workspace-fleet-newest"));
            if newest.needs_newer && st.newer_app().is_none() {
                children.push(pieces::flex_row("gap: 8px; align-items: center;", vec![dot(Level::Warn), plain(&t("azworkspace-fleet-needs-newer"))]).with_id("workspace-fleet-needs-newer"));
            }
        }
        Some(Err(words)) => children.push(pieces::flex_row("gap: 8px; align-items: center;", vec![dot(Level::Warn), plain(&ws_look::say(words))]).with_id("workspace-fleet-no-release")),
        None => {}
    }
    if groups.is_empty() && mesh.machines.is_empty() {
        children.push(card("workspace-fleet-empty", vec![plain(&t("azworkspace-fleet-empty"))]));
    }
    children.extend(groups.iter().enumerate().map(|(i, id)| network_card(st, model, f, app, id, i)));
    if !st.others.is_empty() {
        let names: Vec<String> = st.others.iter().map(|(name, address)| format!("{name} ({address})")).collect();
        children.push(card("workspace-fleet-others", vec![muted(&t_args("azworkspace-fleet-others", &[("servers", Arg::from(names.join(", ")))])), controls(vec![button(app, "azworkspace-server-add", "workspace-fleet-add", Act::AddServerSheet)])]));
    }
    if !mesh.machines.is_empty() {
        let mut rows = vec![heading(&t("azworkspace-mesh-machines-title"))];
        rows.extend(mesh.machines.iter().enumerate().map(|(i, machine)| machine_row(app, machine, i, off.filter(|reason| *reason != "azworkspace-fleet-needs-newer"))));
        children.push(card("workspace-fleet-machines", rows));
    }
    frame_page("workspace-page-fleet", children)
}

/// The title (a key) and the content of a sheet.
pub(crate) fn sheet(model: &Workspace, f: &Facts<'_>, app: &RefAny, sheet: &FleetSheet) -> (&'static str, Dom) {
    let close = |label: &str| button(app, label, "workspace-sheet-close", act(FleetAct::Close));
    let (title, mut rows, buttons) = match sheet {
        FleetSheet::Back { network } => {
            let name = group_name(model, network);
            let ask = plain(&t_args("azworkspace-fleet-back-ask", &[("network", Arg::from(name))]));
            ("azworkspace-fleet-back", vec![ask], vec![close("azworkspace-cancel"), danger(app, "azworkspace-fleet-back", "workspace-fleet-back-go", act(FleetAct::Back(network.clone())))])
        }
        FleetSheet::Keys { files } => {
            let mut rows = vec![plain(&t("azworkspace-fleet-keys"))];
            rows.extend(files.iter().map(|file| ws_look::code(file)));
            ("azworkspace-fleet-keys-title", rows, vec![close("azworkspace-fleet-keys-keep"), danger(app, "azworkspace-fleet-keys-delete", "workspace-fleet-keys-delete", act(FleetAct::DeleteKeys))])
        }
    };
    rows.push(controls(buttons));
    let rows = said_words(f.notice).into_iter().chain(rows).collect();
    (title, pieces::column("gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;", rows))
}

#[cfg(test)]
#[path = "ws_fleet_ui_test.rs"]
mod ws_fleet_ui_test;
