//! The programs on a server as the Servers screen shows them: the card on the open server (what is on it, Install, Update,
//! Install both) and the sheet with the four counted steps of an install. A view takes the state of the screen, the model and
//! the facts of the world around it.
//!
//! The card says what the model says: the version a program reported, or that it is not there. A button is off, with its
//! reason, when the host key of the server was not confirmed yet, when another install runs, or when the person who acts
//! may not. The sheet shows each step as done, running, waiting or stopped, and the words of the stop; what the install
//! does on a terminal is one line under it.

use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    admin_model::{Server, Workspace},
    checks::Level,
    installs::{Program, ReachedBy, INSTALL_STAGES, INSTALL_STEPS},
};

use crate::{
    screen::Facts,
    ws_actions::Act,
    ws_cli,
    ws_group_sheets::said_words,
    ws_groups_ui::gbutton,
    ws_look::{self, button, card, controls, dot, grey_dot, heading, muted, plain, primary},
    ws_programs::{InstallRun, ProgramsAct, ProgramsUi, StepsIn},
};

/// A button of the programs as an `Act`.
pub(crate) fn act(a: ProgramsAct) -> Act {
    Act::Programs(a)
}

/// The words that say what a program is for.
fn purpose(program: Program) -> &'static str {
    match program {
        Program::Azproxy => "azworkspace-program-purpose-azproxy",
        Program::Azci => "azworkspace-program-purpose-azci",
    }
}

/// Why the install buttons of a server are off now; none when they work.
pub(crate) fn why_off(st: &ProgramsUi, model: &Workspace, f: &Facts<'_>, server: &Server) -> Option<&'static str> {
    if !f.may_manage_servers(model) {
        return Some("azworkspace-networks-not-allowed");
    }
    if server.host_key.is_none() {
        return Some("azworkspace-program-host-key-first");
    }
    if st.install_running() {
        return Some("azworkspace-program-busy");
    }
    None
}

/// One program: its name, what it is for, what is on the server, and the button.
fn program_row(st: &ProgramsUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, server: &Server, program: Program, looked: bool) -> Dom {
    let record = model.program_record(&server.id, program);
    let state = match record {
        Some(record) => t_args("azworkspace-program-installed", &[("version", Arg::from(record.version.as_str()))]),
        None if looked => t("azworkspace-program-absent"),
        None => t("azworkspace-server-not-looked"),
    };
    let off = why_off(st, model, f, server);
    let id = format!("workspace-program-{}-{}", server.id, program.bin());
    let (label, press) = (if record.is_some() { "azworkspace-program-update" } else { "azworkspace-program-install" }, act(ProgramsAct::Install { server: server.id.clone(), program }));
    let go = match (off, record.is_some()) {
        (Some(reason), _) => gbutton(app, label, &id, press, false, reason),
        (None, true) => button(app, label, &id, press),
        // what may be there already is not offered as the next step
        (None, false) if !looked => button(app, label, &id, press),
        (None, false) => primary(app, label, &id, press),
    };
    pieces::flex_row(
        "gap: 10px; align-items: center; flex-wrap: wrap; padding: 6px 4px; min-width: 0px;",
        vec![
            pieces::column(
                "gap: 1px; flex-grow: 1; min-width: 150px;",
                vec![pieces::block("font-weight: bold; font-size: 14px;", pieces::text(program.bin())), muted(&t(purpose(program))), muted(&state)],
            ),
            controls(vec![go]),
        ],
    )
    .with_id(format!("{id}-row").as_str())
}

/// The card of the programs on the open server. `bare`: it was looked at, and neither program runs there.
pub(crate) fn card_of(st: &ProgramsUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, server: &Server, bare: bool) -> Dom {
    let mut rows = vec![heading(&t("azworkspace-programs-title"))];
    let neither = Program::ALL.iter().all(|p| !model.has_program(&server.id, *p));
    for program in Program::ALL {
        rows.push(program_row(st, model, f, app, server, program, bare || !neither));
    }
    if neither {
        let id = format!("workspace-program-{}-both", server.id);
        let press = act(ProgramsAct::InstallMany { server: server.id.clone(), programs: Program::ALL.to_vec(), steps: StepsIn::Sheet });
        let off = why_off(st, model, f, server);
        // a server that runs them already is taken over as it is
        let adopt = gbutton(app, "azworkspace-fleet-adopt", &format!("workspace-program-{}-adopt", server.id), Act::Fleet(crate::ws_fleet::FleetAct::Adopt(server.id.clone())), off.is_none(), off.unwrap_or("azworkspace-networks-not-allowed"));
        rows.push(controls(vec![
            match off {
                Some(reason) => gbutton(app, "azworkspace-program-both", &id, press, false, reason),
                None => button(app, "azworkspace-program-both", &id, press),
            },
            adopt,
        ]));
    }
    if let Some(run) = st.run.as_ref().filter(|r| r.server == server.id && r.running()) {
        rows.push(muted(&t_args("azworkspace-program-running", &[("program", Arg::from(run.plan.program.bin()))])));
        rows.push(controls(vec![button(app, "azworkspace-program-show-steps", "workspace-program-steps", act(ProgramsAct::Show))]));
    }
    card(&format!("workspace-programs-{}", server.id), rows)
}

// ---- the sheet ----

/// One counted step of the install.
fn step_row(run: &InstallRun, number: u8, label: &str) -> Dom {
    let failed = run.failed_at == Some(number);
    let ended_well = matches!(run.ended, Some(Ok(_)));
    let (level_dot, tail) = if failed {
        (dot(Level::Fail), t("azworkspace-program-step-failed"))
    } else if ended_well || number < run.stage || (number == run.stage && run.ended.is_some() && run.failed_at.is_none()) {
        (dot(Level::Ok), t("azworkspace-program-step-done"))
    } else if number == run.stage.max(1) && run.running() {
        (dot(Level::Warn), t("azworkspace-program-step-running"))
    } else {
        (grey_dot(), t("azworkspace-program-step-waiting"))
    };
    let text = t_args("azworkspace-program-step-line", &[("n", Arg::from(usize::from(number))), ("of", Arg::from(usize::from(INSTALL_STEPS))), ("what", Arg::from(label))]);
    pieces::flex_row(
        "gap: 10px; align-items: center; padding: 3px 4px; min-width: 0px;",
        vec![level_dot, pieces::column("gap: 1px; flex-grow: 1; min-width: 0px;", vec![plain(&text), muted(&tail)])],
    )
    .with_id(format!("workspace-program-step-{number}").as_str())
}

/// How far the install is, and what came of it. The second is the button of what is left to do then.
fn run_rows(run: &InstallRun, model: &Workspace, app: &RefAny) -> (Vec<Dom>, Option<Dom>) {
    let program = run.plan.program;
    let mut rows: Vec<Dom> = INSTALL_STAGES.iter().map(|stage| step_row(run, stage.number(), &ws_look::say(&stage.label()))).collect();
    let mut left = None;
    match &run.ended {
        None => rows.push(muted(&t("azworkspace-program-wait"))),
        Some(Ok(installed)) => {
            rows.push(plain(&t_args("azworkspace-program-done", &[("program", Arg::from(program.bin())), ("version", Arg::from(installed.version.as_str())), ("server", Arg::from(run.server_name.as_str()))])).with_id("workspace-program-done"));
            match installed.reached_by {
                ReachedBy::Browsers { https } => rows.push(muted(&t_args("azworkspace-program-port", &[("port", Arg::from(usize::from(https)))]))),
                ReachedBy::Machines { .. } => {}
            }
            if let Some(why) = &installed.in_the_way {
                rows.push(plain(why).with_id("workspace-program-in-the-way"));
            }
            match &run.joined {
                Some(name) if model.networks_shown(program.network_kind()) => rows.push(muted(&t_args("azworkspace-program-joined", &[("name", Arg::from(name.as_str()))]))),
                Some(_) => rows.push(muted(&t(if program == Program::Azproxy { "azworkspace-program-ready-azproxy" } else { "azworkspace-program-ready-azci" }))),
                None => {
                    if model.networks_shown(program.network_kind()) && model.networks_of_server(&run.server).iter().all(|n| n.kind != program.network_kind()) {
                        rows.push(muted(&t("azworkspace-program-pick-network")));
                        left = Some(primary(app, "azworkspace-program-to-networks", "workspace-program-networks", act(ProgramsAct::OpenNetworks)));
                    }
                }
            }
        }
        Some(Err(words)) => rows.push(plain(&ws_look::say(words)).with_id("workspace-program-failed")),
    }
    (rows, left)
}

/// The install on `server` on a page that has the button for it.
pub(crate) fn steps_on_page(st: &ProgramsUi, model: &Workspace, app: &RefAny, server: &str) -> Vec<Dom> {
    let Some(run) = st.run.as_ref().filter(|run| run.server == server) else { return Vec::new() };
    let (rows, left) = run_rows(run, model, app);
    std::iter::once(heading(run.plan.program.bin())).chain(rows).chain(left.map(|left| controls(vec![left]))).collect()
}

/// The title (a key) and the content of the sheet of an install.
pub(crate) fn sheet(st: &ProgramsUi, model: &Workspace, f: &Facts<'_>, app: &RefAny) -> (&'static str, Dom) {
    let Some(run) = st.run.as_ref() else {
        return ("azworkspace-program-sheet", pieces::column("gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;", vec![muted(&t("azworkspace-program-none")), controls(vec![button(app, "azworkspace-close", "workspace-sheet-close", act(ProgramsAct::Done))])]));
    };
    let program = run.plan.program;
    let mut rows = vec![heading(&t_args("azworkspace-program-sheet-head", &[("program", Arg::from(program.bin())), ("server", Arg::from(run.server_name.as_str()))]))];
    if run.total > 1 {
        rows.push(muted(&t_args("azworkspace-program-of-total", &[("index", Arg::from(run.index)), ("total", Arg::from(run.total))])));
    }
    rows.extend(said_words(f.notice));
    let (steps, left) = run_rows(run, model, app);
    rows.extend(steps);
    let mut buttons: Vec<Dom> = left.into_iter().collect();
    if matches!(run.ended, Some(Err(_))) {
        buttons.push(primary(app, "azworkspace-program-again", "workspace-program-again", act(ProgramsAct::Install { server: run.server.clone(), program })));
    }
    rows.extend(ws_cli::command(app, "workspace-program-command", &run.plan.command()));
    buttons.push(button(app, "azworkspace-close", "workspace-sheet-close", act(ProgramsAct::Done)));
    rows.push(controls(buttons));
    ("azworkspace-program-sheet", pieces::column("gap: 8px; padding: 4px 4px 12px 4px; min-width: 0px;", rows))
}
