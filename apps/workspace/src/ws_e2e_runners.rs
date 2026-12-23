//! The scenes of the Runners section: the sample workspace with runners in it
//! (`sample_with_runners`), with the day fixed to the one it was made on, so that "On since 15 Jan"
//! stays where the pictures were drawn. The scenes of the other sections are in `ws_e2e`.
//!
//! The text of a secret the scenes type is a name, and the one that is refused is made up: no real
//! token is in a scene.

use azworkspace_core::{
    admin_model::Workspace,
    groups::day_of,
    runners_sample::sample_with_runners,
};

use crate::{
    ws::{Sheet, Ws},
    ws_actions::Act,
    ws_e2e::{press, reset, scratch},
    ws_publish::PublishAct,
    ws_nav::Section,
    ws_runners::{RunnerSheet, RunnersAct},
    ws_times::TimesAct,
};

/// The scenes this file makes.
const SCENES: [&str; 24] = [
    "runners",
    "runners-empty",
    "runners-limited",
    "runner-detail",
    "runs",
    "secrets",
    "agents",
    "compute",
    "times",
    "times-quarter",
    "sheet-secret-new",
    "sheet-secret-refused",
    "sheet-secret-remove",
    "sheet-agent-new",
    "sheet-agent-remove",
    "sheet-compute-on",
    "sheet-compute-understood",
    "sheet-add-runner",
    "runners-publish-folder",
    "runners-publish",
    "runners-published",
    "runners-publish-changed",
    "runners-publish-failed",
    "runners-publish-limited",
];

/// Whether `name` is one of them.
pub(crate) fn is_scene(name: &str) -> bool {
    SCENES.contains(&name)
}

/// The window on the sample with runners, on the tab `tab` of the Runners section.
fn start(ws: &mut Ws, tab: usize) {
    reset(ws, sample_with_runners());
    ws.groups_ui.today = Some(day_of(1_800_000_000));
    ws.open_section(Section::Runners);
    ws.tab = tab;
}

/// The id of the runner with this name.
fn runner(ws: &Ws, name: &str) -> String {
    ws.workspace.runner_servers().iter().find(|s| s.name == name).map(|s| s.id.clone()).unwrap_or_default()
}

/// The id of the secret or the agent with this name.
fn secret(ws: &Ws, name: &str) -> String {
    ws.workspace.runners.secrets.iter().find(|s| s.name == name).map(|s| s.id.clone()).unwrap_or_default()
}

fn agent(ws: &Ws, name: &str) -> String {
    ws.workspace.runners.agents.iter().find(|a| a.name == name).map(|a| a.id.clone()).unwrap_or_default()
}

/// The drive has a folder of the scene's own, made now (a scene writes nothing anywhere else).
fn give_folder(ws: &mut Ws, name: &str) {
    let folder = scratch().join(name);
    let _made = std::fs::create_dir_all(&folder);
    ws.workspace.drive.folder = folder.to_string_lossy().into_owned();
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
        "runners" => {
            start(ws, 0);
            ws.runners_ui.runner = Some(runner(ws, "Build runner 1"));
        }
        "runners-empty" => {
            reset(ws, Workspace::default());
            ws.workspace.onboarding.finished = true;
            ws.open_section(Section::Runners);
        }
        "runners-limited" => {
            // a member of the workspace: every switch is there and off, and one line says why
            start(ws, 0);
            ws.groups_ui.actor = ws.workspace.people.iter().find(|p| p.local_part == "clara").map(azworkspace_core::admin_model::Person::address);
            ws.runners_ui.runner = Some(runner(ws, "Build runner 1"));
        }
        "runner-detail" => {
            start(ws, 0);
            let first = runner(ws, "Build runner 1");
            ws.runners_ui.runner = Some(first.clone());
            ws.sheet = Sheet::Runners(RunnerSheet::Runner { id: first });
        }
        "times" | "times-quarter" => {
            start(ws, 6);
            ws.services.backends.times = std::sync::Arc::new(crate::ws_times::SampleTimes(azul_appkit::update::unix_now()));
            ws.times_ui = crate::ws_times::TimesUi::default();
            times(ws, if name == "times" { TimesAct::Look } else { TimesAct::Range(90) });
        }
        "runs" => {
            start(ws, 1);
            crate::ws_runs::look_now(ws);
        }
        "secrets" => start(ws, 2),
        "agents" => start(ws, 3),
        "compute" => start(ws, 4),
        "sheet-secret-new" => {
            start(ws, 2);
            open(ws, RunnerSheet::Secret { rename: None });
            ws.runners_ui.drafts.secret = "Release signing key".to_string();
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
            let id = secret(ws, "Package registry token");
            open(ws, RunnerSheet::RemoveSecret { id });
        }
        "sheet-agent-new" => {
            start(ws, 3);
            open(ws, RunnerSheet::Agent);
            ws.runners_ui.drafts.agent = "Changelog agent".to_string();
        }
        "sheet-agent-remove" => {
            start(ws, 3);
            let id = agent(ws, "Release agent");
            open(ws, RunnerSheet::RemoveAgent { id });
        }
        "sheet-compute-on" => {
            start(ws, 4);
            let id = runner(ws, "Build runner 1");
            open(ws, RunnerSheet::Compute { runner: id });
        }
        "sheet-compute-understood" => {
            start(ws, 4);
            let id = runner(ws, "Build runner 1");
            open(ws, RunnerSheet::Compute { runner: id });
            press(ws, Act::Runners(RunnersAct::Understood(true)));
        }
        "sheet-add-runner" => {
            start(ws, 0);
            press(ws, Act::Runners(RunnersAct::AddRunner));
            ws.drafts.server_name = "Build runner 4".to_string();
            ws.drafts.server_host = "198.51.100.24".to_string();
        }
        "runners-publish-folder" => start(ws, 0),
        "runners-publish" => {
            start(ws, 0);
            give_folder(ws, name);
        }
        "runners-published" => {
            start(ws, 0);
            give_folder(ws, name);
            press(ws, Act::Publish(PublishAct::Run));
        }
        "runners-publish-changed" => {
            // published, and then a switch of a runner was changed (the first runner takes heavy runs from the team: it is
            // turned off): the file in the folder is the old one
            start(ws, 0);
            give_folder(ws, name);
            press(ws, Act::Publish(PublishAct::Run));
            let id = runner(ws, "Build runner 1");
            press(ws, Act::Runners(RunnersAct::Offload { runner: id, on: false }));
        }
        "runners-publish-failed" => {
            // the folder of the drive was moved away: the settings are not written and the words say where
            start(ws, 0);
            ws.workspace.drive.folder = scratch().join("publish-moved-away").to_string_lossy().into_owned();
            press(ws, Act::Publish(PublishAct::Run));
        }
        "runners-publish-limited" => {
            // a member of the workspace: the button is there and off, and one line says why
            start(ws, 0);
            give_folder(ws, name);
            ws.groups_ui.actor = ws.workspace.people.iter().find(|p| p.local_part == "clara").map(azworkspace_core::admin_model::Person::address);
        }
        other => return Err(format!("no scene named {other} in the Runners section")),
    }
    Ok(())
}

#[cfg(test)]
#[path = "ws_e2e_runners_test.rs"]
mod ws_e2e_runners_test;
