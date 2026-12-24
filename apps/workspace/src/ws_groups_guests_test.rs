//! The switch for guests on the Groups tab: who may turn it, what the window says and saves, and
//! what the people of a group are after it.

use std::path::PathBuf;

use azul::prelude::*;
use azworkspace_core::{
    groups::{day_of, Closure},
    groups_ops::sample_with_groups,
    limits::Limits,
};

use super::*;
use crate::{has_id, ws::Services};

fn window() -> Ws {
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), sample_with_groups(), Limits::default(), Services::sample(), None);
    ws.groups_ui.today = Some(day_of(1_800_000_000));
    ws
}

fn go(ws: &mut Ws, act: PeopleAct) -> Vec<Effect> {
    let mut out = Vec::new();
    reduce(ws, act, &mut out);
    out
}

fn notice_key(ws: &Ws) -> Option<&str> {
    ws.notice.as_ref().map(|words| words.key.as_str())
}

fn member(ws: &mut Ws, local: &str) {
    ws.groups_ui.actor = ws.workspace.people.iter().find(|p| p.mail.as_ref().is_some_and(|mail| mail.local_part == local)).map(|p| p.id.clone());
}

#[test]
fn the_owner_turns_the_switch_off_and_on_and_the_window_saves_each_time() {
    let mut ws = window();
    assert!(ws.workspace.groups.guest_membership_goes_up);
    let out = go(&mut ws, PeopleAct::GuestsUp(false));
    assert!(!ws.workspace.groups.guest_membership_goes_up);
    assert_eq!(notice_key(&ws), Some("azworkspace-groups-guests-set-stay"));
    assert!(out.iter().any(|effect| matches!(effect, Effect::Save)));
    let out = go(&mut ws, PeopleAct::GuestsUp(true));
    assert!(ws.workspace.groups.guest_membership_goes_up);
    assert_eq!(notice_key(&ws), Some("azworkspace-groups-guests-set-up"));
    assert!(out.iter().any(|effect| matches!(effect, Effect::Save)));
}

#[test]
fn a_person_who_is_no_owner_may_not_and_nothing_is_saved() {
    for local in ["ben", "clara", "emil"] {
        let mut ws = window();
        member(&mut ws, local);
        let out = go(&mut ws, PeopleAct::GuestsUp(false));
        assert!(ws.workspace.groups.guest_membership_goes_up, "{local}");
        assert_eq!(notice_key(&ws), Some("azworkspace-groups-not-allowed"), "{local}");
        assert!(!out.iter().any(|effect| matches!(effect, Effect::Save)), "{local}");
    }
}

#[test]
fn after_the_switch_the_people_of_the_team_do_not_list_the_guest_of_the_project() {
    let mut ws = window();
    let docs = ws.workspace.groups.groups.iter().find(|g| g.name == "Docs team").map(|g| g.id.clone()).expect("a group");
    let today = ws.today();
    let names = |ws: &Ws| -> Vec<String> { ws.workspace.members_of(&docs, Closure::Effective, today).into_iter().map(|m| m.person).collect() };
    let emil = ws.workspace.people.iter().find(|p| p.mail.as_ref().is_some_and(|mail| mail.local_part == "emil")).map(|p| p.id.clone()).expect("a guest");
    assert!(names(&ws).contains(&emil));
    let _out = go(&mut ws, PeopleAct::GuestsUp(false));
    assert!(!names(&ws).contains(&emil));
}

#[test]
fn the_card_is_on_the_groups_tab_with_the_switch_and_tells_a_member_why_it_is_dim() {
    let _words = crate::l10n::in_english();
    let app = RefAny::new(());
    let mut m = crate::Manager::for_test(PathBuf::from("/azworkspace-test-nothing-is-written-here/config.json"), azul_appkit::azlin_config::AzlinConfig::parse("{}").0.updates);
    m.ws = window();
    m.ws.open_section(crate::ws_nav::Section::People);
    m.ws.tab = 1;
    let dom = crate::ws_groups_ui::page(&m, &app);
    for id in ["workspace-guests", "workspace-guests-up", "workspace-guests-note"] {
        assert!(has_id(&dom, id), "{id}");
    }
    assert!(!has_id(&dom, "workspace-guests-not-allowed"), "an owner is not told");
    member(&mut m.ws, "clara");
    let dom = crate::ws_groups_ui::page(&m, &app);
    assert!(has_id(&dom, "workspace-guests-up") && has_id(&dom, "workspace-guests-not-allowed"));
}
