//! The scenes of the Runners section: the sample workspace with runners in it (`sample_with_runners`) and the stand-in mesh
//! (`FakeMesh::sample`), with the day fixed to the one they were made on. The scenes of the other sections are in `ws_e2e`.
//!
//! The text of a secret the scenes type is a name, and the one that is refused is made up: no real token is in a scene.

use std::sync::Arc;

use azworkspace_core::{
    admin_model::Workspace,
    groups::day_of,
    mesh::MeshBackend,
    mesh_fake::FakeMesh,
    runner_rules::{Follows, Rules, RunnerList},
    runners_sample::sample_with_runners,
};

use crate::{
    ws::{Sheet, Ws},
    ws_actions::Act,
    ws_e2e::{press, reset},
    ws_mesh::{Draft, MeshAct},
    ws_nav::Section,
    ws_runners::{RunnerSheet, RunnersAct},
    ws_times::TimesAct,
};

/// The moment of the sample, and its machine with changed settings.
const NOW: u64 = 1_800_000_000;
const BUILD: &str = "build-server";

/// The scenes this file makes.
const SCENES: [&str; 18] = [
    "runners",
    "runners-empty",
    "runners-limited",
    "runner-detail",
    "runner-advanced",
    "runner-changed",
    "runner-saved",
    "runner-not-reached",
    "runner-no-owner-key",
    "runs",
    "secrets",
    "agents",
    "times",
    "times-quarter",
    "sheet-secret-new",
    "sheet-secret-refused",
    "sheet-secret-remove",
    "sheet-add-runner",
];

/// Whether `name` is one of them.
pub(crate) fn is_scene(name: &str) -> bool {
    SCENES.contains(&name)
}

/// The window on the sample with runners, on the tab `tab` of the Runners section.
fn start(ws: &mut Ws, tab: usize) {
    reset(ws, sample_with_runners());
    ws.groups_ui.today = Some(day_of(NOW));
    ws.open_section(Section::Runners);
    ws.tab = tab;
}

/// The window on the Runners tab with the machines asked, and the card of the build server open.
fn start_with(ws: &mut Ws, mesh: FakeMesh) {
    start(ws, 0);
    ws.services.backends.mesh = Arc::new(mesh);
    press(ws, Act::Mesh(MeshAct::Check));
    press(ws, Act::Runners(RunnersAct::OpenRunner(BUILD.to_string())));
}

/// Changes a switch of the build server, not saved.
fn change(ws: &mut Ws, to: impl FnOnce(&mut Rules)) {
    let saved = ws.mesh_ui.rules.as_ref().and_then(|list| list.get(BUILD)).map(|r| r.rules.clone()).unwrap_or_default();
    let mut rules = crate::ws_runners::shown_rules(&ws.runners_ui, BUILD, &saved).clone();
    to(&mut rules);
    press(ws, Act::Runners(RunnersAct::Draft(Box::new(Draft { id: BUILD.to_string(), was: saved, rules }))));
}

/// The sample mesh with its settings changed.
fn mesh_with(to: impl FnOnce(&mut RunnerList)) -> FakeMesh {
    let mesh = FakeMesh::sample(NOW);
    let mut rules = mesh.rules().ok().flatten().unwrap_or_default();
    to(&mut rules);
    mesh.with_rules(rules)
}

/// The id of the secret with this name.
fn secret(ws: &Ws, name: &str) -> String {
    ws.workspace.runners.secrets.iter().find(|s| s.name == name).map(|s| s.id.clone()).unwrap_or_default()
}

/// Opens a sheet as its button does.
fn open(ws: &mut Ws, sheet: RunnerSheet) {
    press(ws, Act::Runners(RunnersAct::Sheet(sheet)));
}

/// Does what the button of the Time page does, with its job run at once: a picture shows the answer and not the waiting.
fn times(ws: &mut Ws, act: TimesAct) {
    for effect in crate::ws_actions::reduce(ws, Act::Times(act)) {
        if let crate::ws_actions::Effect::Job(job) = effect {
            if let crate::ws_jobs::WsJob::Times(job) = *job {
                let _next = crate::ws_host_times::apply(ws, crate::ws_times::run(*job));
            }
        }
    }
    let _none = ws.recount(&[]);
}

/// Puts the window into the scene `name`.
pub(crate) fn scene(ws: &mut Ws, name: &str) -> Result<(), String> {
    match name {
        "runners" => start_with(ws, FakeMesh::sample(NOW)),
        "runners-empty" => {
            reset(ws, Workspace::default());
            ws.workspace.onboarding.finished = true;
            ws.open_section(Section::Runners);
        }
        "runners-limited" => {
            // a member of the workspace: every switch is there and off, and one line says why
            start_with(ws, FakeMesh::sample(NOW));
            ws.groups_ui.actor = ws.workspace.people.iter().find(|p| p.local_part == "clara").map(azworkspace_core::admin_model::Person::address);
            press(ws, Act::Runners(RunnersAct::Advanced));
        }
        "runner-detail" => {
            start_with(ws, FakeMesh::sample(NOW));
            ws.sheet = Sheet::Runners(RunnerSheet::Runner { id: BUILD.to_string() });
        }
        "runner-advanced" => {
            start_with(ws, FakeMesh::sample(NOW));
            press(ws, Act::Runners(RunnersAct::Advanced));
        }
        "runner-changed" => {
            start_with(ws, FakeMesh::sample(NOW));
            press(ws, Act::Runners(RunnersAct::Advanced));
            change(ws, |rules| rules.senders = Some(["studio-mac".to_string()].into()));
        }
        "runner-saved" => {
            start_with(ws, FakeMesh::sample(NOW));
            press(ws, Act::Runners(RunnersAct::Advanced));
            change(ws, |rules| rules.tests = true);
            press(ws, Act::Runners(RunnersAct::SaveRules));
        }
        "runner-not-reached" => start_with(ws, mesh_with(|rules| rules.list.iter_mut().filter(|r| r.id == BUILD).for_each(|r| r.follows = Follows::Silent))),
        "runner-no-owner-key" => {
            start_with(ws, mesh_with(|rules| rules.may_sign = false));
            press(ws, Act::Runners(RunnersAct::Advanced));
        }
        "times" | "times-quarter" => {
            start(ws, 5);
            ws.services.backends.times = std::sync::Arc::new(crate::ws_times::SampleTimes(azul_appkit::update::unix_now()));
            ws.times_ui = crate::ws_times::TimesUi::default();
            times(ws, if name == "times" { TimesAct::Look } else { TimesAct::Range(90) });
        }
        "runs" => {
            start(ws, 1);
            crate::ws_runs::look_now(ws);
        }
        "secrets" => start(ws, 2),
        "agents" => {
            start_with(ws, FakeMesh::sample(NOW));
            ws.tab = 3;
            ws.sheet = Sheet::None;
        }
        "sheet-secret-new" => {
            start(ws, 2);
            open(ws, RunnerSheet::Secret { rename: None });
            ws.runners_ui.drafts.secret = "RELEASE_SIGNING_KEY".to_string();
        }
        "sheet-secret-refused" => {
            start(ws, 2);
            open(ws, RunnerSheet::Secret { rename: None });
            // a made-up token: the model refuses it and the draft is cleared at once
            ws.runners_ui.drafts.secret = "ghp_ExampleOnlyNotARealToken0123456789".to_string();
            press(ws, Act::Runners(RunnersAct::SaveSecret));
        }
        "sheet-secret-remove" => {
            start(ws, 2);
            let id = secret(ws, "REGISTRY_TOKEN");
            open(ws, RunnerSheet::RemoveSecret { id });
        }
        "sheet-add-runner" => {
            start(ws, 0);
            press(ws, Act::Runners(RunnersAct::AddRunner));
            ws.drafts.server_name = "Build runner 4".to_string();
            ws.drafts.server_host = "198.51.100.24".to_string();
        }
        other => return Err(format!("no scene named {other} in the Runners section")),
    }
    Ok(())
}

#[cfg(test)]
#[path = "ws_e2e_runners_test.rs"]
mod ws_e2e_runners_test;
