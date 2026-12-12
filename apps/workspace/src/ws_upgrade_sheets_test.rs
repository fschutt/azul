//! The pages of the upgrade sheet and the card, as the window draws them.

use std::{path::PathBuf, sync::Arc};

use azworkspace_core::{admin_model::sample, limits::Limits};

use super::*;
use crate::{
    ws::Services,
    ws_e2e::{made_key, press},
    ws_fakes::SampleSsh,
    ws_nav::Section,
    ws_upgrade_fakes::{Trouble, UpgradeServer},
};

fn window(trouble: Trouble) -> (Ws, String) {
    let mut workspace = sample();
    if let Some(server) = workspace.servers.first_mut() {
        server.key = Some(made_key());
    }
    let id = workspace.servers.first().map(|server| server.id.clone()).unwrap_or_default();
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), workspace, Limits::default(), Services::sample(), None);
    ws.services.ssh = Arc::new(SampleSsh::with_upgrade(Arc::new(UpgradeServer::new(trouble))));
    ws.open_section(Section::Servers);
    ws.tab = 1;
    press(&mut ws, Act::LookVersions);
    (ws, id)
}

fn dom_of(ws: &Ws) -> Dom {
    sheet(ws, &RefAny::new(()), &UpSheet::Run).1
}

fn has(dom: &Dom, ids: &[&str]) {
    for id in ids {
        assert!(crate::has_id(dom, id), "{id}");
    }
}

fn has_not(dom: &Dom, ids: &[&str]) {
    for id in ids {
        assert!(!crate::has_id(dom, id), "{id}");
    }
}

#[test]
fn the_name_and_the_title_of_the_sheet() {
    let (ws, _id) = window(Trouble::None);
    assert_eq!(name(&UpSheet::Run), "upgrade");
    assert_eq!(sheet(&ws, &RefAny::new(()), &UpSheet::Run).0, "azworkspace-upgrade-title");
}

#[test]
fn a_failed_look_says_nothing_was_changed_and_offers_to_look_again() {
    let _words = crate::l10n::in_english();
    let (mut ws, id) = window(Trouble::Unreachable);
    press(&mut ws, act(UpAct::Open(id)));
    let dom = dom_of(&ws);
    has(&dom, &["workspace-upgrade-failed", "workspace-upgrade-look", "workspace-upgrade-close"]);
    has_not(&dom, &["workspace-upgrade-continue", "workspace-upgrade-go"]);
}

#[test]
fn a_lost_connection_page_has_the_steps_and_one_way_on() {
    let _words = crate::l10n::in_english();
    let (mut ws, id) = window(Trouble::LoseAfterBackup);
    press(&mut ws, act(UpAct::Open(id)));
    press(&mut ws, act(UpAct::Ask(Plan::Upgrade)));
    press(&mut ws, act(UpAct::Tick));
    press(&mut ws, act(UpAct::Go));
    let dom = dom_of(&ws);
    has(&dom, &["workspace-upgrade-lost", "workspace-upgrade-step-backup", "workspace-upgrade-look", "workspace-upgrade-close"]);
    has_not(&dom, &["workspace-upgrade-go", "workspace-upgrade-step-replace"]);
}

#[test]
fn a_failed_step_shows_what_it_said_and_the_way_back_is_a_step_of_its_own() {
    let _words = crate::l10n::in_english();
    let (mut ws, id) = window(Trouble::NewDoesNotStart);
    press(&mut ws, act(UpAct::Open(id)));
    press(&mut ws, act(UpAct::Ask(Plan::Upgrade)));
    press(&mut ws, act(UpAct::Tick));
    press(&mut ws, act(UpAct::Go));
    let dom = dom_of(&ws);
    has(&dom, &["workspace-upgrade-why-0", "workspace-upgrade-finish-0", "workspace-upgrade-finish-1", "workspace-upgrade-step-health", "workspace-upgrade-step-rollback"]);
}

#[test]
fn the_running_page_lists_the_steps_that_are_still_to_come() {
    let _words = crate::l10n::in_english();
    let (mut ws, id) = window(Trouble::None);
    press(&mut ws, act(UpAct::Open(id.clone())));
    press(&mut ws, act(UpAct::Ask(Plan::Upgrade)));
    ws.upgrade.step = crate::ws_upgrade::Step::Running(Plan::Upgrade);
    let _next = crate::ws_upgrade::apply(&mut ws, crate::ws_upgrade::Answer::Step { server: id, step: UpStep::Preflight, mark: Mark::Done });
    let dom = dom_of(&ws);
    has(&dom, &["workspace-upgrade-running", "workspace-upgrade-step-preflight", "workspace-upgrade-step-hold", "workspace-upgrade-step-open", "workspace-upgrade-close"]);
    has_not(&dom, &["workspace-upgrade-step-rollback", "workspace-upgrade-go"]);
}

#[test]
fn the_way_back_has_a_red_button_of_its_own_and_no_tick() {
    let _words = crate::l10n::in_english();
    let (mut ws, id) = window(Trouble::Unfinished);
    press(&mut ws, act(UpAct::Open(id)));
    press(&mut ws, act(UpAct::Ask(Plan::Back)));
    let dom = dom_of(&ws);
    has(&dom, &["workspace-upgrade-go", "workspace-upgrade-cancel", "workspace-upgrade-change-0", "workspace-upgrade-change-3"]);
    has_not(&dom, &["workspace-upgrade-tick", "workspace-upgrade-notes"]);
}

#[test]
fn the_card_of_a_current_server_only_offers_a_look() {
    let _words = crate::l10n::in_english();
    let (mut ws, id) = window(Trouble::None);
    ws.releases.cache = None;
    let card_ = crate::ws_upgrade::card_of(&ws, &id).expect("the card");
    let dom = card(&ws, &RefAny::new(()), &id, &card_);
    has(&dom, &[&format!("workspace-upgrade-card-{id}"), &format!("workspace-upgrade-open-{id}")]);
}
