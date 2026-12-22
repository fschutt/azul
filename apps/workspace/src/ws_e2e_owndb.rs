//! The scenes of "On my servers" of the Databases page, with two invented servers (`SampleOwnDb`). Nothing here reaches a machine.

use std::sync::Arc;

use azproxy::database::owner::Ask;

use crate::{
    ws::Ws,
    ws_actions::{Act, Effect},
    ws_jobs::WsJob,
    ws_nav::Section,
    ws_owndb::{OwnDbAct, OwnDbUi},
    ws_owndb_backend::SampleOwnDb,
};

pub(crate) const SCENES: [&str; 9] = ["owndb-empty", "owndb-choose", "owndb-plan", "owndb-done", "owndb-failed", "owndb-list", "owndb-restore", "owndb-remove", "owndb-remove-sure"];

pub(crate) fn is_scene(name: &str) -> bool {
    SCENES.contains(&name)
}

/// Does what a button does and what its jobs bring, one after the other, at once: a picture shows the answer and not the waiting.
pub(crate) fn act(ws: &mut Ws, act: OwnDbAct) {
    let mut waiting: Vec<WsJob> = crate::ws_actions::reduce(ws, Act::OwnDb(act)).into_iter().filter_map(|effect| if let Effect::Job(job) = effect { Some(*job) } else { None }).collect();
    while let Some(job) = waiting.pop() {
        if let WsJob::OwnDb(job) = job {
            let mut steps = Vec::new();
            let end = crate::ws_owndb::run(*job, &mut |step| steps.push(step));
            for answer in steps.into_iter().chain([end]) {
                waiting.extend(crate::ws_host_owndb::apply(ws, answer).jobs);
            }
        }
    }
    (ws.running, ws.busy) = (0, None);
}

/// The first page of the sample company that a server of its own serves.
pub(crate) fn site(ws: &Ws) -> String {
    crate::ws_owndb::sites(&ws.workspace).first().cloned().unwrap_or_default()
}

pub(crate) fn start(ws: &mut Ws, has: bool, failing: &'static str) {
    crate::ws_e2e_net::scene(ws, "net-pages").unwrap_or_default();
    let now = azul_appkit::update::unix_now();
    let sample = if has { SampleOwnDb::with_site(now, &site(ws)) } else { SampleOwnDb::new(now) };
    ws.services.backends.own_databases = Arc::new(sample.failing(failing));
    ws.owndb_ui = OwnDbUi::default();
    ws.open_section(Section::Databases);
    act(ws, OwnDbAct::Look);
}

pub(crate) fn scene(ws: &mut Ws, name: &str) {
    start(ws, !matches!(name, "owndb-empty" | "owndb-choose" | "owndb-plan" | "owndb-done" | "owndb-failed"), if name == "owndb-failed" { "set-up" } else { "" });
    let site = site(ws);
    let ask = Ask { site: site.clone(), server: "vps1".to_string(), network: Some("main".to_string()) };
    match name {
        "owndb-choose" | "owndb-plan" | "owndb-done" | "owndb-failed" => {
            act(ws, OwnDbAct::New);
            act(ws, OwnDbAct::Site(site));
            if name != "owndb-choose" {
                act(ws, OwnDbAct::Plan);
            }
            if matches!(name, "owndb-done" | "owndb-failed") {
                act(ws, OwnDbAct::SetUp);
            }
        }
        "owndb-restore" => act(ws, OwnDbAct::Backups(ask)),
        "owndb-remove" => act(ws, OwnDbAct::Remove(ask)),
        "owndb-remove-sure" => {
            act(ws, OwnDbAct::Remove(ask));
            act(ws, OwnDbAct::Sure);
        }
        _ => {}
    }
}

/// The window of a sample run, for the tests.
#[cfg(test)]
pub(crate) fn fresh() -> Ws {
    Ws::with(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here"), azworkspace_core::admin_model::Workspace::default(), azworkspace_core::limits::Limits::default(), crate::ws::Services::sample(), None)
}
