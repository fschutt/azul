use azworkspace_core::{fleet::{Newest, Node}, words::Words};

use super::*;
use crate::{has_id, screen::Stage};

fn app() -> RefAny {
    RefAny::new(0u8)
}

fn seen(standing: Standing, kept: bool) -> ServerSeen {
    ServerSeen { nodes: vec![NodeSeen { node: Node::Azproxy, version: "0.2.0".to_string(), standing, active: true }], kept: kept.then(|| "0.1.0".to_string()), lists: Vec::new(), sites: vec!["wp.example.org".to_string()] }
}

/// A network `mesh` with two servers, looked at.
fn world(standing: Standing, kept: bool, needs_newer: bool) -> (Workspace, FleetUi) {
    let mut model = Workspace::made_by("me");
    let limits = azworkspace_core::limits::Limits::default();
    let c = azworkspace_core::pages::PagesCtx { actor: "account:me", today: 1, limits: &limits };
    let taken = azworkspace_core::fleet::FleetBackend::import(&azworkspace_core::fleet_fake::FakeFleet::new(), "/x").unwrap();
    model.take_over(&c, None, &taken, 1).unwrap();
    let mut st = FleetUi { newest: Some(Ok(Newest { version: "0.3.0".to_string(), serial: "3".to_string(), needs_newer, workspace: None })), ..FleetUi::default() };
    for name in ["vps1", "vps2"] {
        st.seen.insert(name.to_string(), Ok(seen(standing, kept)));
    }
    (model, st)
}

#[test]
fn an_old_network_has_the_update_and_a_kept_one_the_way_back() {
    let _words = crate::l10n::in_english();
    let stage = Stage::new("account:me");
    let (model, st) = world(Standing::Outdated, false, false);
    let dom = page(&st, &MeshUi::default(), &model, &stage.facts(), &app());
    assert!(has_id(&dom, "workspace-fleet-0-server-1") && has_id(&dom, "workspace-fleet-0-update") && !has_id(&dom, "workspace-fleet-0-back"));
    let (model, st) = world(Standing::Current, true, false);
    let dom = page(&st, &MeshUi::default(), &model, &stage.facts(), &app());
    assert!(!has_id(&dom, "workspace-fleet-0-update") && has_id(&dom, "workspace-fleet-0-back") && has_id(&dom, "workspace-fleet-0-auto"));
}

#[test]
fn a_release_for_a_newer_app_says_so_before_the_servers() {
    let _words = crate::l10n::in_english();
    let stage = Stage::new("account:me");
    let (model, st) = world(Standing::Outdated, true, true);
    let dom = page(&st, &MeshUi::default(), &model, &stage.facts(), &app());
    assert!(has_id(&dom, "workspace-fleet-needs-newer"));
    assert_eq!(why_off(&st, &model, &stage.facts()), Some("azworkspace-fleet-needs-newer"));
}

#[test]
fn a_silent_server_is_red_and_a_step_of_the_run_goes_before_the_last_look() {
    let _words = crate::l10n::in_english();
    let silent = Err(Words::new("azworkspace-fleet-unreachable"));
    assert_eq!(standing(Some(&silent), None).0, Some(Level::Fail));
    assert_eq!(standing(Some(&silent), Some(&Step::Updating)).0, None);
    assert_eq!(standing(Some(&Ok(seen(Standing::Unknown, false))), None).0, None);
}

#[test]
fn an_empty_workspace_can_import() {
    let _words = crate::l10n::in_english();
    let stage = Stage::new("account:me");
    let dom = page(&FleetUi::default(), &MeshUi::default(), &Workspace::made_by("me"), &stage.facts(), &app());
    assert!(has_id(&dom, "workspace-fleet-empty") && has_id(&dom, "workspace-fleet-import"));
}

#[test]
fn a_server_without_the_app_runner_has_the_button_and_the_other_says_that_it_runs_apps() {
    let _words = crate::l10n::in_english();
    let stage = Stage::new("account:me");
    let (model, mut st) = world(Standing::Current, false, false);
    if let Some(Ok(seen)) = st.seen.get_mut("vps1") {
        seen.nodes.push(NodeSeen { node: Node::Azrun, version: "0.1.0".to_string(), standing: Standing::Current, active: true });
    }
    let dom = page(&st, &MeshUi::default(), &model, &stage.facts(), &app());
    assert!(has_id(&dom, "workspace-fleet-0-server-0-apps") && !has_id(&dom, "workspace-fleet-0-server-0-runner"));
    assert!(has_id(&dom, "workspace-fleet-0-server-1-runner") && !has_id(&dom, "workspace-fleet-0-server-1-apps"));
    // One that is there and stopped does not run apps: the button starts it again.
    if let Some(Ok(seen)) = st.seen.get_mut("vps1") {
        seen.nodes.last_mut().unwrap().active = false;
    }
    let dom = page(&st, &MeshUi::default(), &model, &stage.facts(), &app());
    assert!(has_id(&dom, "workspace-fleet-0-server-0-runner") && !has_id(&dom, "workspace-fleet-0-server-0-apps"));
}

#[test]
fn a_change_that_no_server_knows_has_a_row_with_a_button_on_both_pages() {
    use azworkspace_core::networks::{NetworkKind, NotYet, Sent};
    let _words = crate::l10n::in_english();
    let stage = Stage::new("account:me");
    let (mut model, st) = world(Standing::Current, false, false);
    let id = model.networks_of_kind(NetworkKind::Pages)[0].id.clone();
    for (sent, waits) in [(Sent::NotKnown, false), (Sent::NotYet(NotYet::Silent), true), (Sent::NotYet(NotYet::Other), true), (Sent::Yes, false)] {
        model.note_sent(NetworkKind::Pages, "mesh", sent);
        let dom = page(&st, &MeshUi::default(), &model, &stage.facts(), &app());
        assert_eq!((has_id(&dom, "workspace-fleet-0-unsent-again"), has_id(&dom, "workspace-fleet-0-list")), (waits, !waits), "{sent:?}");
        let dom = crate::ws_networks_ui::network_card(&model, &stage.facts(), &app(), &id);
        assert_eq!(has_id(&dom, "workspace-network-unsent-again"), waits, "{sent:?}");
    }
}
