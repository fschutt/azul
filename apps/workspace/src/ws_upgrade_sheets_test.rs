//! The pages of the upgrade sheet and the card, as the window draws them.

use std::{path::PathBuf, sync::Arc};

use azworkspace_core::{
    admin_model::sample,
    limits::Limits,
    mail_setup_fake::{Newer, OLD},
    server_orders::{
        program::{Trouble, Version},
        Seen,
    },
    words::Words,
};

use super::*;
use crate::{
    ws::Services,
    ws_e2e::{made_key, press},
    ws_fakes::SampleDoor,
    ws_nav::Section,
};

const NEW: Version = Version { major: 1, minor: 4, patch: 0 };

/// The programs of a server that has the new version already. An upgrade to it turns out as `newer` says.
fn window(newer: Newer) -> (Ws, Arc<SampleDoor>, String) {
    let mut workspace = sample();
    if let Some(server) = workspace.servers.first_mut() {
        server.key = Some(made_key());
    }
    let id = workspace.servers.first().map(|server| server.id.clone()).unwrap_or_default();
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), workspace, Limits::default(), Services::sample(), None);
    let door = Arc::new(SampleDoor::default());
    door.mail_server().turns_out(newer);
    door.mail_server().change(|stand| stand.brought = Seen::Known([OLD, NEW].into()));
    ws.services.door = door.clone();
    ws.open_section(Section::Servers);
    ws.tab = 1;
    press(&mut ws, Act::LookVersions);
    (ws, door, id)
}

fn no_answer() -> Words {
    Words::new("azworkspace-ssh-unreachable").arg("host", "203.0.113.10")
}

/// The whole way to the button that starts the work, and that button.
fn go(ws: &mut Ws, id: &str) {
    for step in [UpAct::Open(id.to_string()), UpAct::Ask, UpAct::Tick, UpAct::Go] {
        press(ws, act(step));
    }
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
    let (ws, _door, _id) = window(Newer::Good);
    assert_eq!(name(&UpSheet::Run), "upgrade");
    assert_eq!(sheet(&ws, &RefAny::new(()), &UpSheet::Run).0, "azworkspace-upgrade-title");
}

#[test]
fn a_failed_look_says_nothing_was_changed_and_offers_to_look_again() {
    let _words = crate::l10n::in_english();
    let (mut ws, door, id) = window(Newer::Good);
    door.mail_server().refuse(Some(no_answer()));
    press(&mut ws, act(UpAct::Open(id)));
    let dom = dom_of(&ws);
    has(&dom, &["workspace-upgrade-failed", "workspace-upgrade-look", "workspace-upgrade-close"]);
    has_not(&dom, &["workspace-upgrade-continue", "workspace-upgrade-go"]);
}

#[test]
fn the_page_of_a_server_that_gives_no_answer_has_the_steps_so_far_and_one_way_on() {
    let _words = crate::l10n::in_english();
    let (mut ws, _door, id) = window(Newer::Unwatched(no_answer()));
    go(&mut ws, &id);
    let dom = dom_of(&ws);
    has(&dom, &["workspace-upgrade-lost", "workspace-upgrade-step-fetch", "workspace-upgrade-look", "workspace-upgrade-close"]);
    has_not(&dom, &["workspace-upgrade-go", "workspace-upgrade-step-opens"]);
}

#[test]
fn a_failed_step_shows_what_it_said_and_the_way_back_is_a_step_of_its_own() {
    let _words = crate::l10n::in_english();
    let (mut ws, _door, id) = window(Newer::Worse([Trouble::DoesNotStart].into()));
    go(&mut ws, &id);
    let dom = dom_of(&ws);
    has(&dom, &["workspace-upgrade-why-0", "workspace-upgrade-finish-0", "workspace-upgrade-finish-1", "workspace-upgrade-step-tests", "workspace-upgrade-step-goes-back"]);
    has_not(&dom, &["workspace-upgrade-step-opens", "workspace-upgrade-differs-0"]);
}

#[test]
fn the_end_names_what_is_worse_than_before_although_the_old_version_runs_again() {
    let _words = crate::l10n::in_english();
    let (mut ws, _door, id) = window(Newer::Worse([Trouble::DoesNotStart].into()));
    go(&mut ws, &id);
    match &mut ws.upgrade.finish {
        Some(Finish::WentBack { now, .. }) => assert!(now.insert(Trouble::PortClosed(993))),
        other => panic!("{other:?}"),
    }
    has(&dom_of(&ws), &["workspace-upgrade-finish-0", "workspace-upgrade-differs-0"]);
}

#[test]
fn the_running_page_lists_the_steps_that_are_still_to_come() {
    let _words = crate::l10n::in_english();
    let (mut ws, _door, id) = window(Newer::Good);
    press(&mut ws, act(UpAct::Open(id.clone())));
    press(&mut ws, act(UpAct::Ask));
    ws.upgrade.step = Step::Running;
    let mut heard = |step: UpStep, mark: Mark| {
        let _next = crate::ws_upgrade::apply(&mut ws, crate::ws_upgrade::Answer::Step { server: id.clone(), step, mark });
        dom_of(&ws)
    };
    let dom = heard(UpStep::Fetch, Mark::Done);
    has(&dom, &["workspace-upgrade-running", "workspace-upgrade-step-fetch", "workspace-upgrade-step-copies", "workspace-upgrade-step-opens", "workspace-upgrade-close"]);
    has_not(&dom, &["workspace-upgrade-step-goes-back", "workspace-upgrade-go"]);
    // after a step that failed only the way back is left
    let _dom = heard(UpStep::Copies, Mark::Failed(Words::new("azworkspace-upgrade-step-worse")));
    let dom = heard(UpStep::GoesBack, Mark::Running);
    has(&dom, &["workspace-upgrade-step-copies", "workspace-upgrade-step-goes-back"]);
    has_not(&dom, &["workspace-upgrade-step-tests", "workspace-upgrade-step-opens"]);
}

#[test]
fn the_card_of_a_current_server_only_offers_a_look() {
    let _words = crate::l10n::in_english();
    let (mut ws, _door, id) = window(Newer::Good);
    ws.releases.cache = None;
    let card_ = crate::ws_upgrade::card_of(&ws, &id).expect("the card");
    let dom = card(&ws, &RefAny::new(()), &id, &card_);
    has(&dom, &[&format!("workspace-upgrade-card-{id}"), &format!("workspace-upgrade-open-{id}")]);
}
