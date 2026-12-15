//! The Runners section: the runners with what each may do and see (Runners), the names of the
//! secrets (Secrets), the agents (Agents), and the choice for confidential compute (Compute). On a
//! phone the list is the page and the open runner is a bottom sheet.
//!
//! Every switch is there only when the person who acts may change the runners; when they may not,
//! the switches are dim and one line says why. The model decides (`Facts::may_manage_servers` asks it
//! what a role may do); nothing here knows a rule of its own. No secret value is shown or asked
//! for: a secret is a name.

use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    admin_model::Workspace,
    networks::NetworkKind,
    runners::{Duty, RunnerRow},
};

use crate::{
    screen::Facts,
    ws_actions::Act,
    ws_groups::date_words,
    ws_groups_ui::{icon_in, tag, GREEN, GREY, PICKED, YELLOW},
    ws_look::{self, button, card, code, controls, dot, frame_page, heading, idle_button, muted, plain, pressable, primary},
    ws_mesh::MeshUi,
    ws_runners::{agent_name, open_runner, runner_name, secret_name, RunnerSheet, RunnersAct, RunnersPage, RunnersUi},
};

/// A button of the Runners section as an `Act`.
pub(crate) fn act(a: RunnersAct) -> Act {
    Act::Runners(a)
}

/// The page of the open view of the Runners section. `publish` is the card of the publish of the settings, which the Runners
/// tab shows after its first line.
pub(crate) fn page(st: &RunnersUi, mesh: &MeshUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, page: RunnersPage, publish: Option<Dom>) -> Dom {
    match page {
        RunnersPage::Secrets => secrets(model, f, app),
        RunnersPage::Agents => agents(model, f, app),
        RunnersPage::Compute => compute(model, f, app),
        RunnersPage::Runners => runners(st, mesh, model, f, app, publish),
    }
}

/// The id of a duty in the id of its switch.
fn duty_slug(duty: Duty) -> &'static str {
    match duty {
        Duty::Build => "build",
        Duty::Test => "test",
    }
}

/// A line with a box that is ticked or not, and what it says. Pressing it changes the switch.
/// A switch that may not be changed is dim and does nothing.
pub(crate) fn switch(app: &RefAny, id: &str, text: &str, on: bool, press: Act, enabled: bool) -> Dom {
    let mark = if on { icon_in("check_box", "#3a5aaa") } else { icon_in("check_box_outline_blank", "#8a8a8a") };
    let label = pieces::block("font-size: 14px; flex-grow: 1; min-width: 0px;", pieces::text(text));
    let dim = if enabled { "" } else { " opacity: 0.55;" };
    let inside = pieces::flex_row(&format!("gap: 8px; align-items: center; padding: 4px 2px; min-width: 0px;{dim}"), vec![mark, label]);
    if enabled { pressable(app, inside, text, press).with_id(id) } else { inside.with_id(id) }
}

/// The names of the runners a thing is given to, one text.
pub(crate) fn names(list: &[String]) -> String {
    list.join(", ")
}

// ---- the runners ----

fn runner_row(app: &RefAny, row: &RunnerRow, index: usize, selected: bool) -> Dom {
    let mut tags: Vec<Dom> = row
        .duties
        .iter()
        .map(|duty| tag(&t(if *duty == Duty::Build { "azworkspace-runners-tag-build" } else { "azworkspace-runners-tag-test" }), GREEN))
        .collect();
    if row.compute {
        tags.push(tag(&t("azworkspace-runners-tag-compute"), YELLOW));
    }
    let counts = format!(
        "{}, {}",
        t_args("azworkspace-runners-count-secrets", &[("count", Arg::from(row.secrets))]),
        t_args("azworkspace-runners-count-agents", &[("count", Arg::from(row.agents))])
    );
    let lines = vec![
        pieces::block("font-weight: bold; font-size: 14px;", pieces::text(row.name.as_str())),
        pieces::block("font-family: monospace; font-size: 11px; opacity: 0.7; word-break: break-all;", pieces::text(row.host.as_str())),
    ];
    let cells = vec![
        dot(row.level),
        pieces::column("gap: 1px; flex-grow: 1; min-width: 150px;", lines),
        pieces::flex_row("gap: 6px; flex-wrap: wrap;", tags),
        muted(&counts),
    ];
    let tint = if selected { PICKED } else { "" };
    let inside = pieces::flex_row(
        &format!("gap: 12px; align-items: center; flex-wrap: wrap; padding: 8px 12px; border: 1px solid rgba(127, 127, 127, 0.35); border-radius: 8px; min-width: 0px; {tint}"),
        cells,
    );
    pressable(app, inside, &row.name, act(RunnersAct::OpenRunner(row.id.clone()))).with_id(format!("workspace-runner-row-{index}").as_str())
}

/// The button that adds a computer as a runner: off, with the reason, when the person may not or
/// the list is full.
fn add_button(model: &Workspace, f: &Facts<'_>, app: &RefAny) -> Dom {
    if !f.may_manage_servers(model) {
        return idle_button(app, "azworkspace-runners-add", "workspace-runner-add", act(RunnersAct::AddRunner), "azworkspace-runners-not-allowed");
    }
    primary(app, "azworkspace-runners-add", "workspace-runner-add", act(RunnersAct::AddRunner))
}

fn runners(st: &RunnersUi, mesh: &MeshUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, publish: Option<Dom>) -> Dom {
    let mut children = vec![controls(vec![add_button(model, f, app)]), muted(&t("azworkspace-runners-intro"))];
    children.extend(publish);
    children.extend(crate::ws_mesh_ui::requests_card(mesh, app));
    children.extend(crate::ws_networks_ui::hint(model, f, app, NetworkKind::Runners));
    children.extend(crate::ws_mesh_ui::machines_card(mesh, model, f, app));
    let rows = model.runner_rows();
    if rows.is_empty() {
        children.push(muted(&t("azworkspace-runners-empty")).with_id("workspace-runners-empty"));
    }
    let open = open_runner(st, model);
    let list: Vec<Dom> = rows.iter().enumerate().map(|(i, row)| runner_row(app, row, i, !f.phone && open.as_deref() == Some(row.id.as_str()))).collect();
    let list = pieces::column("gap: 6px; flex-grow: 1; min-width: 0px;", list);
    match open {
        Some(id) if !f.phone => children.push(pieces::flex_row(
            "gap: 14px; align-items: flex-start; min-width: 0px;",
            vec![list, pieces::column("width: 380px; flex-shrink: 0;", vec![runner_card(model, f, app, &id)])],
        )),
        _ => children.push(list),
    }
    frame_page("workspace-page-runners", children)
}

/// One runner: what it may do, which secret names it may see, which agents may send it runs, and
/// how it stands with confidential compute.
pub(crate) fn runner_card(model: &Workspace, f: &Facts<'_>, app: &RefAny, id: &str) -> Dom {
    let Some(row) = model.runner_rows().into_iter().find(|r| r.id == id) else {
        return card("workspace-runner-detail", vec![muted(&t("azworkspace-runners-none-open"))]);
    };
    let may = f.may_manage_servers(model);
    let setting = model.runners.setting(id);
    let mut rows = vec![
        pieces::block("font-weight: bold; font-size: 18px;", pieces::text(row.name.as_str())),
        code(&row.host),
        pieces::flex_row("gap: 8px; align-items: center;", vec![dot(row.level), plain(&ws_look::say(&row.state))]),
    ];
    if !may {
        rows.push(muted(&t("azworkspace-runners-not-allowed")).with_id("workspace-runner-not-allowed"));
    }
    rows.push(heading(&t("azworkspace-runners-detail-may")));
    for duty in Duty::ALL {
        let on = setting.duties.contains(&duty);
        let press = act(RunnersAct::Duty { runner: id.to_string(), duty, on: !on });
        rows.push(switch(app, &format!("workspace-runner-duty-{}", duty_slug(duty)), &ws_look::say(&duty.label()), on, press, may));
    }
    rows.push(switch(
        app,
        "workspace-runner-offload",
        &t("azworkspace-runners-offload"),
        setting.team_offload,
        act(RunnersAct::Offload { runner: id.to_string(), on: !setting.team_offload }),
        may,
    ));
    rows.push(muted(&t("azworkspace-runners-offload-note")));
    // the secrets
    rows.push(heading(&t("azworkspace-runners-secrets-title")));
    rows.push(muted(&t("azworkspace-runners-secrets-note")));
    if model.runners.secrets.is_empty() {
        rows.push(muted(&t("azworkspace-runners-secrets-none")));
        if may {
            rows.push(controls(vec![button(app, "azworkspace-secrets-add", "workspace-runner-secret-add", act(RunnersAct::Sheet(RunnerSheet::Secret { rename: None })))]));
        }
    }
    for (i, secret) in model.runners.secrets.iter().enumerate() {
        let on = setting.secrets.contains(&secret.id);
        let press = act(RunnersAct::Secret { runner: id.to_string(), secret: secret.id.clone(), on: !on });
        rows.push(switch(app, &format!("workspace-runner-secret-{i}"), &secret.name, on, press, may));
    }
    // the agents
    rows.push(heading(&t("azworkspace-runners-agents-title")));
    if model.runners.agents.is_empty() {
        rows.push(muted(&t("azworkspace-runners-agents-none")));
        if may {
            rows.push(controls(vec![button(app, "azworkspace-agents-add", "workspace-runner-agent-add", act(RunnersAct::Sheet(RunnerSheet::Agent)))]));
        }
    }
    for (i, agent) in model.runners.agents.iter().enumerate() {
        let on = setting.agents.contains(&agent.id);
        let press = act(RunnersAct::Agent { runner: id.to_string(), agent: agent.id.clone(), on: !on });
        let label = pieces::flex_row(
            "gap: 8px; align-items: center; flex-wrap: wrap; min-width: 0px;",
            if agent.confirmed {
                vec![switch(app, &format!("workspace-runner-agent-{i}"), &agent.name, on, press, may)]
            } else {
                vec![
                    switch(app, &format!("workspace-runner-agent-{i}"), &agent.name, false, press, false),
                    tag(&t("azworkspace-runners-agent-waiting"), YELLOW),
                ]
            },
        );
        rows.push(label);
    }
    // the compute choice
    rows.push(heading(&t("azworkspace-compute-title")));
    rows.push(plain(&compute_line(model, id)).with_id("workspace-runner-compute"));
    card("workspace-runner-detail", rows)
}

/// What is decided about confidential compute for a runner, in one sentence.
pub(crate) fn compute_line(model: &Workspace, id: &str) -> String {
    let compute = model.runners.setting(id).compute;
    if !compute.on {
        t("azworkspace-runners-compute-line-off")
    } else if compute.idle_only {
        t("azworkspace-runners-compute-line-idle")
    } else {
        t("azworkspace-runners-compute-line-always")
    }
}

// ---- the secrets ----

fn secrets(model: &Workspace, f: &Facts<'_>, app: &RefAny) -> Dom {
    let may = f.may_manage_servers(model);
    let add = if may {
        primary(app, "azworkspace-secrets-add", "workspace-secret-add", act(RunnersAct::Sheet(RunnerSheet::Secret { rename: None })))
    } else {
        idle_button(app, "azworkspace-secrets-add", "workspace-secret-add", act(RunnersAct::Sheet(RunnerSheet::Secret { rename: None })), "azworkspace-runners-not-allowed")
    };
    let mut children = vec![controls(vec![add]), card("workspace-secrets-note", vec![plain(&t("azworkspace-secrets-intro"))])];
    if model.runners.secrets.is_empty() {
        children.push(muted(&t("azworkspace-secrets-empty")).with_id("workspace-secrets-empty"));
    }
    let runners = model.runner_servers();
    for (i, secret) in model.runners.secrets.iter().enumerate() {
        let seen: Vec<String> = runners.iter().filter(|s| model.runners.setting(&s.id).secrets.contains(&secret.id)).map(|s| s.name.clone()).collect();
        let seen_by = if seen.is_empty() { t("azworkspace-secrets-seen-by-none") } else { t_args("azworkspace-secrets-seen-by", &[("runners", Arg::from(names(&seen)))]) };
        let lines = vec![pieces::block("font-weight: bold; font-size: 14px;", pieces::text(secret.name.as_str())), muted(&seen_by)];
        let mut cells = vec![icon_in("password", "#8a8a8a"), pieces::column("gap: 1px; flex-grow: 1; min-width: 150px;", lines)];
        if may {
            cells.push(controls(vec![
                button(app, "azworkspace-secrets-rename", &format!("workspace-secret-rename-{i}"), act(RunnersAct::Sheet(RunnerSheet::Secret { rename: Some(secret.id.clone()) }))),
                button(app, "azworkspace-secrets-remove", &format!("workspace-secret-remove-{i}"), act(RunnersAct::Sheet(RunnerSheet::RemoveSecret { id: secret.id.clone() }))),
            ]));
        }
        children.push(
            pieces::flex_row(
                "gap: 12px; align-items: center; flex-wrap: wrap; padding: 8px 12px; border: 1px solid rgba(127, 127, 127, 0.35); border-radius: 8px; min-width: 0px;",
                cells,
            )
            .with_id(format!("workspace-secret-row-{i}").as_str()),
        );
    }
    frame_page("workspace-page-secrets", children)
}

// ---- the agents ----

fn agents(model: &Workspace, f: &Facts<'_>, app: &RefAny) -> Dom {
    let may = f.may_manage_servers(model);
    let add = if may {
        primary(app, "azworkspace-agents-add", "workspace-agent-add", act(RunnersAct::Sheet(RunnerSheet::Agent)))
    } else {
        idle_button(app, "azworkspace-agents-add", "workspace-agent-add", act(RunnersAct::Sheet(RunnerSheet::Agent)), "azworkspace-runners-not-allowed")
    };
    let mut children = vec![controls(vec![add]), card("workspace-agents-note", vec![plain(&t("azworkspace-agents-intro"))])];
    if model.runners.agents.is_empty() {
        children.push(muted(&t("azworkspace-agents-empty")).with_id("workspace-agents-empty"));
    }
    let runners = model.runner_servers();
    for (i, agent) in model.runners.agents.iter().enumerate() {
        let sends: Vec<String> = runners.iter().filter(|s| model.runners.setting(&s.id).agents.contains(&agent.id)).map(|s| s.name.clone()).collect();
        let sends_to = if sends.is_empty() { t("azworkspace-agents-sends-to-none") } else { t_args("azworkspace-agents-sends-to", &[("runners", Arg::from(names(&sends)))]) };
        let state = if agent.confirmed { tag(&t("azworkspace-agents-confirmed"), GREEN) } else { tag(&t("azworkspace-agents-waiting"), YELLOW) };
        let lines = vec![pieces::block("font-weight: bold; font-size: 14px;", pieces::text(agent.name.as_str())), muted(&sends_to)];
        let mut cells = vec![icon_in("smart_toy", "#8a8a8a"), pieces::column("gap: 1px; flex-grow: 1; min-width: 150px;", lines), state];
        if may {
            let mut buttons = Vec::new();
            if !agent.confirmed {
                buttons.push(primary(app, "azworkspace-agents-confirm", &format!("workspace-agent-confirm-{i}"), act(RunnersAct::ConfirmAgent(agent.id.clone()))));
            }
            buttons.push(button(app, "azworkspace-agents-remove", &format!("workspace-agent-remove-{i}"), act(RunnersAct::Sheet(RunnerSheet::RemoveAgent { id: agent.id.clone() }))));
            cells.push(controls(buttons));
        }
        children.push(
            pieces::flex_row(
                "gap: 12px; align-items: center; flex-wrap: wrap; padding: 8px 12px; border: 1px solid rgba(127, 127, 127, 0.35); border-radius: 8px; min-width: 0px;",
                cells,
            )
            .with_id(format!("workspace-agent-row-{i}").as_str()),
        );
    }
    frame_page("workspace-page-agents", children)
}

// ---- compute ----

fn compute(model: &Workspace, f: &Facts<'_>, app: &RefAny) -> Dom {
    let may = f.may_manage_servers(model);
    let note = card(
        "workspace-compute-note",
        vec![
            heading(&t("azworkspace-compute-title")),
            plain(&t("azworkspace-compute-what-1")),
            plain(&t("azworkspace-compute-what-2")),
            plain(&t("azworkspace-compute-what-3")),
            muted(&t("azworkspace-compute-note")),
        ],
    );
    let mut children = vec![pieces::column(&format!("background: {YELLOW}; border-radius: 8px;"), vec![note])];
    let rows = model.runner_rows();
    if rows.is_empty() {
        children.push(muted(&t("azworkspace-compute-empty")).with_id("workspace-compute-empty"));
    }
    for (i, row) in rows.iter().enumerate() {
        children.push(compute_row(model, app, row, i, may));
    }
    frame_page("workspace-page-compute", children)
}

fn compute_row(model: &Workspace, app: &RefAny, row: &RunnerRow, index: usize, may: bool) -> Dom {
    let setting = model.runners.setting(&row.id);
    let state = match setting.compute.since {
        Some(day) if setting.compute.on => tag(&t_args("azworkspace-compute-on-since", &[("date", Arg::from(date_words(day)))]), GREEN),
        _ if setting.compute.on => tag(&t("azworkspace-compute-on"), GREEN),
        _ => tag(&t("azworkspace-compute-off"), GREY),
    };
    let lines = vec![
        pieces::block("font-weight: bold; font-size: 14px;", pieces::text(row.name.as_str())),
        pieces::block("font-family: monospace; font-size: 11px; opacity: 0.7; word-break: break-all;", pieces::text(row.host.as_str())),
    ];
    let mut cells = vec![dot(row.level), pieces::column("gap: 1px; flex-grow: 1; min-width: 150px;", lines), state];
    let runner = row.id.clone();
    let mut buttons = Vec::new();
    if setting.compute.on {
        let off = act(RunnersAct::ComputeOff(runner.clone()));
        buttons.push(if may {
            button(app, "azworkspace-compute-turn-off", &format!("workspace-compute-off-{index}"), off)
        } else {
            idle_button(app, "azworkspace-compute-turn-off", &format!("workspace-compute-off-{index}"), off, "azworkspace-runners-not-allowed")
        });
    } else {
        let on = act(RunnersAct::Sheet(RunnerSheet::Compute { runner: runner.clone() }));
        buttons.push(if may {
            primary(app, "azworkspace-compute-turn-on", &format!("workspace-compute-on-{index}"), on)
        } else {
            idle_button(app, "azworkspace-compute-turn-on", &format!("workspace-compute-on-{index}"), on, "azworkspace-runners-not-allowed")
        });
    }
    cells.push(controls(buttons));
    let mut rows = vec![pieces::flex_row("gap: 12px; align-items: center; flex-wrap: wrap; min-width: 0px;", cells)];
    if setting.compute.on {
        rows.push(switch(
            app,
            &format!("workspace-compute-idle-{index}"),
            &t("azworkspace-compute-idle-only"),
            setting.compute.idle_only,
            act(RunnersAct::ComputeIdle { runner, idle_only: !setting.compute.idle_only }),
            may,
        ));
    }
    pieces::column(
        "gap: 4px; padding: 8px 12px; border: 1px solid rgba(127, 127, 127, 0.35); border-radius: 8px; min-width: 0px;",
        rows,
    )
    .with_id(format!("workspace-compute-row-{index}").as_str())
}

/// The names the sheets and the cards use for what is open.
pub(crate) fn title_of(model: &Workspace, sheet: &RunnerSheet) -> String {
    match sheet {
        RunnerSheet::Runner { id } | RunnerSheet::Compute { runner: id } => runner_name(model, id),
        RunnerSheet::RemoveSecret { id } => secret_name(model, id),
        RunnerSheet::RemoveAgent { id } => agent_name(model, id),
        RunnerSheet::Secret { rename } => rename.as_deref().map(|id| secret_name(model, id)).unwrap_or_default(),
        RunnerSheet::Agent => String::new(),
    }
}
