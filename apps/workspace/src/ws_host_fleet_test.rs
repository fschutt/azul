use std::path::PathBuf;

use azworkspace_core::{admin_model::Workspace, limits::Limits};

use super::*;
use crate::{ws::Services, ws_actions::{reduce as press, Act}};

fn window() -> Ws {
    let mut services = Services::sample();
    services.backends.fleet = std::sync::Arc::new(azworkspace_core::fleet_fake::FakeFleet::new());
    Ws::with(PathBuf::from("/nonexistent"), Workspace::default(), Limits::default(), services, None)
}

/// Runs every job of `effects` and what follows from its answers, as the window does.
fn settle(ws: &mut Ws, effects: Vec<Effect>) {
    let mut jobs: Vec<WsJob> = effects.into_iter().filter_map(|effect| if let Effect::Job(job) = effect { Some(*job) } else { None }).collect();
    while let Some(job) = jobs.pop() {
        let mut said = Vec::new();
        let answer = crate::ws_jobs::run_with(job, &Limits::default(), &mut |one| said.push(one));
        said.push(answer);
        ws.running = ws.running.saturating_sub(1);
        for one in said {
            let next = crate::ws_jobs::apply(ws, one);
            ws.running += next.jobs.len();
            jobs.extend(next.jobs);
        }
    }
}

#[test]
fn from_an_empty_window_to_an_updated_network_and_back() {
    let mut ws = window();
    let effects = press(&mut ws, Act::Fleet(FleetAct::PickFolder));
    assert!(effects.contains(&Effect::PickFolder), "a new workspace has an owner who may import");
    let effects = press(&mut ws, Act::Fleet(FleetAct::Import("/old/home".to_string())));
    settle(&mut ws, effects);
    assert!(matches!(&ws.sheet, Sheet::Fleet(FleetSheet::Keys { .. })));
    press(&mut ws, Act::CloseSheet);
    assert_eq!((ws.workspace.servers.len(), ws.running), (2, 0));
    assert_eq!(lines(&ws).len(), 1);
    let network = ws.workspace.networks.list[0].id.clone();
    let effects = press(&mut ws, Act::Fleet(FleetAct::Update(None)));
    settle(&mut ws, effects);
    assert!(lines(&ws).is_empty());
    press(&mut ws, Act::Fleet(FleetAct::AskBack(network.clone())));
    let effects = press(&mut ws, Act::Fleet(FleetAct::Back(network)));
    settle(&mut ws, effects);
    assert_eq!((lines(&ws).len(), ws.running, ws.sheet == Sheet::None), (1, 0, true));
}
