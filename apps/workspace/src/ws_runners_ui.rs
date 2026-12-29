//! The Runners section: the machines of the network with what each may do (Runners), the names of the secrets (Secrets) and the agents
//! (Agents). On a phone the list is the page and the open runner is a bottom sheet.
//!
//! What a runner may do is azci's: the card shows what each machine says that it follows, and the switches make a change that "Save"
//! hands to azci. A switch is there and off when the person who acts may not change the runners, or when another computer holds the key
//! of the network; one line says why. No secret value is shown or asked for: a secret is a name.

use std::collections::BTreeSet;

use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    admin_model::Workspace,
    mesh::{Machine, MachineKind},
    networks::NetworkKind,
    runner_rules::{Follows, Hardware, Heavy, Native, Rules, Runner, RunnerList},
    runners::RunnerRow,
};

use crate::{
    screen::Facts,
    ws_actions::Act,
    ws_changes_ui::day_and_clock,
    ws_groups_ui::{advanced_toggle, gbutton, icon_in, tag, GREY},
    ws_look::{self, button, card, controls, dot, frame_page, heading, idle_button, muted, plain, pressable, primary},
    ws_mesh::{Draft, MeshAct, MeshUi},
    ws_mesh_ui::state_words,
    ws_runners::{secret_name, shown_rules, RunnerSheet, RunnersAct, RunnersPage, RunnersUi},
};

const ROW: &str = "gap: 12px; align-items: center; flex-wrap: wrap; padding: 8px 12px; border: 1px solid rgba(127, 127, 127, 0.35); border-radius: 8px; min-width: 0px;";

/// A button of the Runners section as an `Act`.
pub(crate) fn act(a: RunnersAct) -> Act {
    Act::Runners(a)
}

/// The page of the open view of the Runners section.
pub(crate) fn page(st: &RunnersUi, mesh: &MeshUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, page: RunnersPage) -> Dom {
    match page {
        RunnersPage::Secrets => secrets(mesh, model, f, app),
        RunnersPage::Agents => agents(mesh, model, f, app),
        RunnersPage::Runners => runners(st, mesh, model, f, app),
    }
}

/// A line with a box that is ticked or not, and what it says. Pressing it changes the switch.
/// A switch that may not be changed is dim and does nothing.
pub(crate) fn switch(app: &RefAny, id: &str, text: &str, on: bool, press: Act, enabled: bool) -> Dom {
    let mark = if on { icon_in("check_box", "system:accent") } else { icon_in("check_box_outline_blank", "#8a8a8a") };
    let label = pieces::block("font-size: 14px; flex-grow: 1; min-width: 0px;", pieces::text(text));
    let dim = if enabled { "" } else { " opacity: 0.55;" };
    let inside = pieces::flex_row(&format!("gap: 8px; align-items: center; padding: 4px 2px; min-width: 0px;{dim}"), vec![mark, label]);
    if enabled { pressable(app, inside, text, press).with_id(id) } else { inside.with_id(id) }
}

// ---- the runners ----

/// A server that is a runner: its name, its address and what the last look found.
fn runner_row(row: &RunnerRow, index: usize) -> Dom {
    let lines = vec![
        pieces::block("font-weight: bold; font-size: 14px;", pieces::text(row.name.as_str())),
        pieces::selectable(pieces::address(row.host.as_str())),
    ];
    pieces::flex_row(ROW, vec![dot(row.level), pieces::column("gap: 1px; flex-grow: 1; min-width: 150px;", lines), muted(&ws_look::say(&row.state))]).with_id(format!("workspace-runner-row-{index}").as_str())
}

/// The button that adds a computer as a runner: off, with the reason, when the person may not or
/// the list is full.
fn add_button(model: &Workspace, f: &Facts<'_>, app: &RefAny) -> Dom {
    if !f.may_manage_servers(model) {
        return idle_button(app, "azworkspace-runners-add", "workspace-runner-add", act(RunnersAct::AddRunner), "azworkspace-runners-not-allowed");
    }
    primary(app, "azworkspace-runners-add", "workspace-runner-add", act(RunnersAct::AddRunner))
}

fn runners(st: &RunnersUi, mesh: &MeshUi, model: &Workspace, f: &Facts<'_>, app: &RefAny) -> Dom {
    let mut children = vec![controls(vec![add_button(model, f, app)])];
    children.extend(crate::ws_mesh_ui::requests_card(mesh, app));
    children.extend(crate::ws_networks_ui::hint(model, f, app, NetworkKind::Runners));
    let open = st.runner.as_deref().filter(|id| !f.phone && mesh.rules.as_ref().is_some_and(|rules| rules.get(id).is_some()));
    match (crate::ws_mesh_ui::machines_card(mesh, model, f, app), open) {
        (Some(machines), Some(id)) => children.push(pieces::flex_row(
            "gap: 14px; align-items: flex-start; min-width: 0px;",
            vec![pieces::column("flex-grow: 1; min-width: 0px;", vec![machines]), pieces::column("width: 380px; flex-shrink: 0;", vec![runner_card(st, mesh, model, f, app, id)])],
        )),
        (machines, _) => children.extend(machines),
    }
    let rows = model.runner_rows();
    if rows.is_empty() && mesh.machines.is_empty() {
        children.push(muted(&t("azworkspace-runners-empty")).with_id("workspace-runners-empty"));
    }
    children.push(pieces::column("gap: 6px; min-width: 0px;", rows.iter().enumerate().map(|(i, row)| runner_row(row, i)).collect()));
    frame_page("workspace-page-runners", children)
}

/// Which settings a machine works by, as it said itself, and since when.
fn follows_line(runner: &Runner, newest: u64) -> String {
    let (version, since) = match &runner.follows {
        Follows::Silent => return t("azworkspace-runner-not-reached"),
        Follows::Stopped(why) => return t_args("azworkspace-runner-stopped", &[("why", Arg::from(t(why.key())))]),
        Follows::Version { version: 0, .. } if newest == 0 => return t("azworkspace-runner-follows-defaults"),
        Follows::Version { version, since } => (*version, *since),
    };
    let mut line = if since == 0 {
        t_args("azworkspace-runner-follows", &[("version", Arg::from(version))])
    } else {
        let (day, clock) = day_and_clock(since);
        t_args("azworkspace-runner-follows-since", &[("version", Arg::from(version)), ("day", Arg::from(day)), ("clock", Arg::from(clock))])
    };
    if version < newest {
        line = format!("{line} {}", t_args("azworkspace-runner-older", &[("version", Arg::from(newest))]));
    }
    line
}

/// Why the person here changes nothing; `None` when they may.
fn why_not(mesh: &RunnerList, model: &Workspace, f: &Facts<'_>) -> Option<&'static str> {
    if !f.may_manage_servers(model) {
        Some("azworkspace-runners-not-allowed")
    } else if !mesh.may_sign {
        Some("azworkspace-runner-no-owner-key")
    } else {
        None
    }
}

/// One machine of the network: how it is, which settings it follows, and under "Advanced" what it may do.
pub(crate) fn runner_card(st: &RunnersUi, mesh: &MeshUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, id: &str) -> Dom {
    let Some((list, runner)) = mesh.rules.as_ref().and_then(|list| list.get(id).map(|runner| (list, runner))) else {
        return card("workspace-runner-detail", vec![muted(&t("azworkspace-runner-gone"))]);
    };
    let mut rows = vec![pieces::block("font-weight: bold; font-size: 18px; word-break: break-word;", pieces::text(runner.name.as_str()))];
    if let Some(machine) = member(mesh, id) {
        rows.push(plain(&state_words(&machine.state)).with_id("workspace-runner-state"));
    }
    rows.push(muted(&follows_line(runner, list.version)).with_id("workspace-runner-follows"));
    if let Some(words) = &mesh.rules_error {
        rows.push(muted(&ws_look::say(words)).with_id("workspace-runner-error"));
    }
    if runner.agent {
        rows.push(tag(&t("azworkspace-runner-is-agent"), GREY).with_id("workspace-runner-agent"));
        return card("workspace-runner-detail", rows);
    }
    let rules = shown_rules(st, id, &runner.rules);
    rows.push(advanced_toggle(app, "workspace-runner-advanced", st.advanced, rules.changed(), act(RunnersAct::Advanced)));
    if st.advanced {
        rows.extend(advanced(list, runner, rules, model, f, app));
    }
    card("workspace-runner-detail", rows)
}

/// The machine of the network with this id in the list of the mesh.
fn member<'a>(mesh: &'a MeshUi, id: &str) -> Option<&'a Machine> {
    mesh.machines.iter().find(|m| m.kind == MachineKind::Member && m.id == id)
}

/// The set with `one` in it, or without it.
fn with(set: &BTreeSet<String>, one: &str, on: bool) -> BTreeSet<String> {
    let mut set = set.clone();
    if on {
        set.insert(one.to_string());
    } else {
        set.remove(one);
    }
    set
}

fn advanced(list: &RunnerList, runner: &Runner, rules: &Rules, model: &Workspace, f: &Facts<'_>, app: &RefAny) -> Vec<Dom> {
    let why = why_not(list, model, f);
    let may = why.is_none();
    let draft = |rules: Rules| act(RunnersAct::Draft(Box::new(Draft { id: runner.id.clone(), was: runner.rules.clone(), rules })));
    let line = |id: &str, text: &str, on: bool, then: Rules, enabled: bool| switch(app, &format!("workspace-runner-{id}"), text, on, draft(then), enabled);
    let mut rows: Vec<Dom> = why.map(|key| muted(&t(key)).with_id("workspace-runner-not-allowed")).into_iter().collect();
    rows.push(heading(&t("azworkspace-runner-may")));
    rows.push(line("builds", &t("azworkspace-runner-builds"), rules.builds, Rules { builds: !rules.builds, ..rules.clone() }, may));
    rows.push(line("tests", &t("azworkspace-runner-tests"), rules.tests, Rules { tests: !rules.tests, ..rules.clone() }, may));
    // what the size of the machine decides is known while nobody decided for it
    let by_size = match (runner.rules.heavy, runner.heavy) {
        (None, Heavy::Taken) => Some(true),
        (None, Heavy::Small) => Some(false),
        (None, Heavy::Off | Heavy::NotSaid) | (Some(_), _) => None,
    };
    let heavy = rules.heavy.or(by_size).unwrap_or(false);
    rows.push(line("heavy", &t("azworkspace-runner-heavy"), heavy, Rules { heavy: Some(!heavy).filter(|on| Some(*on) != by_size), ..rules.clone() }, may));
    if rules.heavy.is_none() && by_size.is_none() {
        rows.push(muted(&t("azworkspace-runner-heavy-by-size")).with_id("workspace-runner-heavy-why"));
    }
    rows.push(line("compute", &t("azworkspace-runner-compute"), rules.compute, Rules { compute: !rules.compute, compute_idle: true, ..rules.clone() }, may && (runner.compute == Hardware::Possible || rules.compute)));
    if runner.compute == Hardware::Missing {
        rows.push(muted(&t("azworkspace-runner-compute-no-hardware")).with_id("workspace-runner-compute-why"));
    }
    if rules.compute {
        rows.push(line("compute-idle", &t("azworkspace-runner-compute-idle"), rules.compute_idle, Rules { compute_idle: !rules.compute_idle, ..rules.clone() }, may));
    }
    rows.push(line("native", &t("azworkspace-runner-native"), rules.native, Rules { native: !rules.native, ..rules.clone() }, may && (!runner.agent || rules.native)));
    if rules.native {
        rows.push(muted(&t("azworkspace-runner-native-reads")).with_id("workspace-runner-native-reads"));
    }
    match runner.native {
        Native::OffThere => rows.push(muted(&t("azworkspace-runner-native-off-there")).with_id("workspace-runner-native-off-there")),
        Native::Taken | Native::Off | Native::NotSaid => {}
    }

    rows.push(heading(&t("azworkspace-runner-secrets")));
    let known: BTreeSet<String> = model.runners.secrets.iter().map(|s| s.name.clone()).chain(rules.names.iter().flatten().cloned()).chain(runner.rules.names.iter().flatten().cloned()).collect();
    let every = rules.names.is_none();
    rows.push(line("secrets-every", &t("azworkspace-runner-secrets-every"), every, Rules { names: every.then(|| known.clone()), ..rules.clone() }, may));
    if let Some(names) = &rules.names {
        for (i, name) in known.iter().enumerate() {
            let on = names.contains(name);
            rows.push(line(&format!("secret-{i}"), name, on, Rules { names: Some(with(names, name, !on)), ..rules.clone() }, may));
        }
        if may {
            rows.push(controls(vec![button(app, "azworkspace-secrets-add", "workspace-runner-secret-add", act(RunnersAct::Sheet(RunnerSheet::Secret { rename: None })))]));
        }
    }

    rows.push(heading(&t("azworkspace-runner-senders")));
    // its own runs and the ones of the owner's machine are always taken
    let others: Vec<&Runner> = list.list.iter().filter(|other| other.id != runner.id && !other.keeper).collect();
    let every = rules.senders.is_none();
    rows.push(line("senders-every", &t("azworkspace-runner-senders-every"), every, Rules { senders: every.then(|| others.iter().map(|other| other.id.clone()).collect()), ..rules.clone() }, may));
    if let Some(senders) = &rules.senders {
        for (i, other) in others.iter().enumerate() {
            let on = senders.contains(&other.id);
            rows.push(line(&format!("sender-{i}"), &other.name, on, Rules { senders: Some(with(senders, &other.id, !on)), ..rules.clone() }, may));
        }
    }

    let reason = |fallback| why.unwrap_or(fallback);
    rows.push(controls(vec![
        gbutton(app, "azworkspace-runner-defaults", "workspace-runner-defaults", draft(Rules::default()), may && rules.changed() > 0, reason("azworkspace-runner-is-default")),
        if may && *rules != runner.rules && list.without_gone(rules) != runner.rules {
            primary(app, "azworkspace-save", "workspace-runner-save", act(RunnersAct::SaveRules))
        } else {
            idle_button(app, "azworkspace-save", "workspace-runner-save", act(RunnersAct::SaveRules), reason("azworkspace-runner-nothing-new"))
        },
    ]));
    rows
}

// ---- the secrets ----

/// The runners whose settings name this secret, in a line; none when no runner does.
pub(crate) fn seen_by(mesh: &MeshUi, secret: &str) -> Option<String> {
    let names = mesh.rules.as_ref().map(|rules| rules.naming(secret)).filter(|names| !names.is_empty())?;
    Some(t_args("azworkspace-secrets-seen-by", &[("runners", Arg::from(names.join(", ")))]))
}

fn secrets(mesh: &MeshUi, model: &Workspace, f: &Facts<'_>, app: &RefAny) -> Dom {
    let may = f.may_manage_servers(model);
    let add = if may {
        primary(app, "azworkspace-secrets-add", "workspace-secret-add", act(RunnersAct::Sheet(RunnerSheet::Secret { rename: None })))
    } else {
        idle_button(app, "azworkspace-secrets-add", "workspace-secret-add", act(RunnersAct::Sheet(RunnerSheet::Secret { rename: None })), "azworkspace-runners-not-allowed")
    };
    let mut children = vec![controls(vec![add])];
    if model.runners.secrets.is_empty() {
        children.push(muted(&t("azworkspace-secrets-empty")).with_id("workspace-secrets-empty"));
    }
    for (i, secret) in model.runners.secrets.iter().enumerate() {
        let mut lines = vec![pieces::block("font-weight: bold; font-size: 14px;", pieces::text(secret.name.as_str()))];
        lines.extend(seen_by(mesh, &secret.name).map(|line| muted(&line)));
        let mut cells = vec![icon_in("password", "#8a8a8a"), pieces::column("gap: 1px; flex-grow: 1; min-width: 150px;", lines)];
        if may {
            cells.push(controls(vec![
                button(app, "azworkspace-secrets-rename", &format!("workspace-secret-rename-{i}"), act(RunnersAct::Sheet(RunnerSheet::Secret { rename: Some(secret.id.clone()) }))),
                button(app, "azworkspace-secrets-remove", &format!("workspace-secret-remove-{i}"), act(RunnersAct::Sheet(RunnerSheet::RemoveSecret { id: secret.id.clone() }))),
            ]));
        }
        children.push(pieces::flex_row(ROW, cells).with_id(format!("workspace-secret-row-{i}").as_str()));
    }
    frame_page("workspace-page-secrets", children)
}

// ---- the agents ----

/// The machines of the network with the switch that makes one an agent: it sends runs and takes none.
fn agents(mesh: &MeshUi, model: &Workspace, f: &Facts<'_>, app: &RefAny) -> Dom {
    let Some(list) = &mesh.rules else {
        // nothing is said while nobody was asked yet
        let said = mesh.rules_error.as_ref().map(ws_look::say).or_else(|| (mesh.rules_at != 0).then(|| t("azworkspace-runner-no-network")));
        return frame_page("workspace-page-agents", said.map(|text| muted(&text).with_id("workspace-agents-empty")).into_iter().collect());
    };
    let why = why_not(list, model, f);
    let mut children: Vec<Dom> = why.map(|key| muted(&t(key)).with_id("workspace-runner-not-allowed")).into_iter().collect();
    children.extend(mesh.rules_error.as_ref().map(|words| muted(&ws_look::say(words)).with_id("workspace-runner-error")));
    for (i, runner) in list.list.iter().filter(|runner| !runner.keeper).enumerate() {
        let lines = vec![pieces::block("font-weight: bold; font-size: 14px;", pieces::text(runner.name.as_str())), muted(&follows_line(runner, list.version))];
        let agent = switch(app, &format!("workspace-agent-{i}"), &t("azworkspace-runner-is-agent"), runner.agent, Act::Mesh(MeshAct::SetAgent(runner.id.clone(), !runner.agent)), why.is_none());
        children.push(pieces::flex_row(ROW, vec![icon_in("smart_toy", "#8a8a8a"), pieces::column("gap: 1px; flex-grow: 1; min-width: 150px;", lines), agent]).with_id(format!("workspace-agent-row-{i}").as_str()));
    }
    frame_page("workspace-page-agents", children)
}

/// The names the sheets and the cards use for what is open.
pub(crate) fn title_of(model: &Workspace, sheet: &RunnerSheet) -> String {
    match sheet {
        RunnerSheet::RemoveSecret { id } => secret_name(model, id),
        RunnerSheet::Secret { rename } => rename.as_deref().map(|id| secret_name(model, id)).unwrap_or_default(),
        RunnerSheet::Runner { .. } => String::new(),
    }
}
