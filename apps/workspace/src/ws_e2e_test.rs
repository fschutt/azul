use azworkspace_core::{
    admin_model::{Page, Workspace},
    limits::Limits,
};

use super::*;

fn window() -> Ws {
    Ws::with(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here"), Workspace::default(), Limits::default(), Services::sample(), None)
}

#[test]
fn every_scene_of_the_list_can_be_shown_and_a_made_up_one_cannot() {
    for &name in SCENES {
        let mut ws = window();
        assert_eq!(scene(&mut ws, name), Ok(()), "{name}");
    }
    assert!(scene(&mut window(), "no-such-scene").is_err());
    assert!(scene(&mut window(), "onboarding-14").is_err());
}

#[test]
fn a_scene_never_writes_to_the_folder_of_the_user() {
    let mut ws = window();
    scene(&mut ws, "overview").expect("a scene");
    assert!(ws.dir.to_string_lossy().contains("azworkspace-scene-"));
}

#[test]
fn the_five_cases_of_the_names_page_are_the_five_scenes() {
    let mut ws = window();
    scene(&mut ws, "names-connect").expect("a scene");
    assert!(ws.domain_view_of(CASE_CONNECT).expect("a view").connect_offered());
    for (name, domain) in [("names-checklist", CASE_NO_TEMPLATE), ("names-checklist-unknown", CASE_UNKNOWN), ("names-own-servers", CASE_OWN_NS)] {
        scene(&mut ws, name).expect("a scene");
        assert!(!ws.domain_view_of(domain).expect("a view").connect_offered(), "{name}");
        assert_eq!(ws.domain_open.as_deref(), Some(domain));
    }
    assert!(ws.domain_view(CASE_OWN_NS).advanced);
}

#[test]
fn every_page_of_the_first_setup_has_its_scene() {
    for (i, page) in Page::ALL.iter().enumerate() {
        let mut ws = window();
        scene(&mut ws, &format!("onboarding-{}", i + 1)).expect("a scene");
        assert!(ws.onboarding_open);
        assert_eq!(ws.workspace.onboarding.page, *page);
    }
    let mut ws = window();
    scene(&mut ws, "onboarding-welcome-back").expect("a scene");
    assert!(ws.workspace.onboarding.stopped);
    assert!(ws.workspace.onboarding.resume_page().is_some());
}

#[test]
fn the_overview_scene_has_things_to_look_at_and_the_empty_one_has_none() {
    let mut ws = window();
    scene(&mut ws, "overview").expect("a scene");
    assert!(crate::ws_lines::to_look_at(&ws.lines()) >= 3);
    scene(&mut ws, "empty").expect("a scene");
    assert_eq!(crate::ws_lines::to_look_at(&ws.lines()), 0);
    assert!(!ws.onboarding_open);
}

#[test]
fn the_state_op_answers_json_with_the_keys_a_scenario_reads() {
    let mut ws = window();
    scene(&mut ws, "sheet-host-key-changed").expect("a scene");
    let state: serde_json::Value = serde_json::from_str(&state_json(&ws)).expect("the state is JSON");
    assert_eq!(state["section"], "servers");
    assert_eq!(state["sheet"], "host-key-changed");
    assert_eq!(state["onboarding_open"], false);
    assert_eq!(state["phone"], false);
    assert!(state["domains"].is_array());
}

#[test]
fn the_pictures_have_every_server_page_and_every_sheet() {
    for needed in ["servers", "server-detail", "versions", "versions-offline", "keys", "activity", "sheet-add-server", "sheet-key", "sheet-host-key", "sheet-password"] {
        assert!(SCENES.contains(&needed), "{needed}");
    }
}

#[test]
fn the_versions_scenes_show_a_look_and_an_old_answer_when_the_web_is_gone() {
    let mut ws = window();
    scene(&mut ws, "versions").expect("a scene");
    assert_eq!(ws.view(), crate::ws_nav::View::Versions);
    assert_eq!(ws.versions.len(), 1);
    assert_eq!(ws.releases.cache.as_ref().and_then(|c| c.newest.as_ref()).map(|n| n.tag.as_str()), Some(crate::ws_fakes::SAMPLE_NEWEST));
    scene(&mut ws, "versions-offline").expect("a scene");
    assert!(matches!(ws.releases.last, Some(azworkspace_core::upgrade::RefreshState::Offline(_))));
    assert!(ws.releases.cache.is_some(), "the last answer stays");
    let state: serde_json::Value = serde_json::from_str(&state_json(&ws)).expect("the state is JSON");
    assert_eq!(state["versions_looked"], 1);
    assert_eq!(state["newest_known"], crate::ws_fakes::SAMPLE_NEWEST);
}

#[test]
fn the_certificate_scenes_show_the_button_then_the_wait_then_a_real_certificate() {
    use crate::ws_certificate::{state, State};
    let mut ws = window();
    for (name, wanted) in [("names-certificate", State::Ready), ("names-certificate-asked", State::Asked), ("names-certificate-done", State::Valid)] {
        scene(&mut ws, name).expect("a scene");
        assert_eq!(state(&ws, CASE_CONNECT), wanted, "{name}");
    }
}

#[test]
fn the_pages_of_the_first_address_and_of_the_end_show_the_address_and_how_to_sign_in() {
    let mut ws = window();
    scene(&mut ws, "onboarding-13").expect("a scene");
    assert_eq!(ws.workspace.onboarding.first_address, "anna");
    assert!(ws.workspace.people.iter().any(|p| p.has_mailbox() && p.mail.as_ref().is_some_and(|mail| mail.local_part == "anna")));
}

#[test]
fn the_sync_scenes_show_the_four_states_of_the_copy() {
    use crate::ws_sync::{linked, look_of, Program};
    let mut ws = window();
    scene(&mut ws, "mail-sync-none").expect("a scene");
    assert!(!linked(&ws));
    assert_eq!(ws.view(), crate::ws_nav::View::Sync);
    for (name, missing) in [("mail-sync", false), ("mail-sync-backlog", false), ("mail-sync-missing", true)] {
        scene(&mut ws, name).expect("a scene");
        assert!(linked(&ws), "{name}");
        let server = ws.workspace.servers[0].id.clone();
        let found = look_of(&ws, &server).and_then(|l| l.result.as_ref().ok()).expect("a look");
        assert_eq!(found.program == Program::Missing, missing, "{name}");
    }
    scene(&mut ws, "mail-sync-backlog").expect("a scene");
    assert!(ws.sync.settings.is_empty(), "the old mail is not decided yet");
    scene(&mut ws, "mail-sync").expect("a scene");
    assert_eq!(ws.sync.settings.len(), 1, "the old mail of the first mailbox was decided");
}

#[test]
fn the_question_scenes_show_the_answer_that_was_pressed() {
    for (name, page, answer) in [("onboarding-3-answered", Page::Storage, 0), ("onboarding-4-answered", Page::WebAddress, 0), ("onboarding-6-answered", Page::Key, 1)] {
        let mut ws = window();
        scene(&mut ws, name).expect("a scene");
        assert_eq!(ws.workspace.onboarding.page, page, "{name}");
        assert_eq!(ws.onboard.picked, Some(answer), "{name}");
    }
}

#[test]
fn the_people_scenes_open_the_tab_and_the_thing_their_names_say() {
    use crate::ws_nav::{Section, View};
    let mut ws = window();
    for (name, view) in [("people", View::People), ("people-role-ask", View::People), ("groups", View::Groups), ("groups-release", View::Groups), ("groups-everyone", View::Groups), ("groups-limited", View::Groups), ("permissions", View::Permissions)] {
        scene(&mut ws, name).expect("a scene");
        assert_eq!(ws.section, Section::People, "{name}");
        assert_eq!(ws.view(), view, "{name}");
        assert_eq!(ws.workspace.groups.groups.len(), 7, "{name}: everyone and six groups");
    }
    scene(&mut ws, "people-role-ask").expect("a scene");
    assert_eq!(ws.groups_ui.role_ask.as_ref().map(|(_, role)| *role), Some(azworkspace_core::admin_model::Role::Admin), "Ben is a member: the question is about the next role up");
    scene(&mut ws, "groups").expect("a scene");
    let open = ws.groups_ui.group.clone();
    let owner = ws.allowed(open.as_deref());
    scene(&mut ws, "groups-limited").expect("a scene");
    assert_eq!(ws.actor_role(), Some(azworkspace_core::admin_model::Role::Member));
    assert!(ws.allowed(open.as_deref()).len() < owner.len(), "the buttons the person may not press show as off");
}

#[test]
fn the_people_scenes_with_a_sheet_open_the_sheet_the_state_op_names() {
    let mut ws = window();
    for (scene_name, sheet) in [
        ("group-detail", "group"),
        ("person-detail", "person"),
        ("sheet-group-add", "group-add"),
        ("sheet-group-new", "group-new"),
        ("sheet-group-move", "group-move"),
        ("sheet-group-rules", "group-rules"),
        ("sheet-group-rules-edit", "group-rules-edit"),
        ("sheet-offboard", "offboard"),
        ("sheet-access", "access"),
        ("sheet-access-owner", "access-owner"),
        ("sheet-access-lost", "access-lost"),
        ("sheet-access-change", "access-change"),
    ] {
        scene(&mut ws, scene_name).expect("a scene");
        let state: serde_json::Value = serde_json::from_str(&state_json(&ws)).expect("the state is JSON");
        assert_eq!(state["sheet"], sheet, "{scene_name}");
        assert_eq!(state["section"], "people", "{scene_name}");
    }
}

#[test]
fn the_people_scenes_show_the_forms_filled_the_way_the_pictures_need_them() {
    let mut ws = window();
    scene(&mut ws, "sheet-group-add").expect("a scene");
    assert_eq!(ws.drafts.group_query, "dora");
    let dora = ws.workspace.people.iter().find(|p| p.mail.as_ref().is_some_and(|mail| mail.local_part == "dora")).map(|p| p.id.clone()).unwrap_or_default();
    assert_eq!(ws.groups_ui.pick.as_deref(), Some(dora.as_str()));
    scene(&mut ws, "sheet-group-new").expect("a scene");
    assert_eq!(ws.drafts.group_name, "Handbook");
    scene(&mut ws, "sheet-group-move").expect("a scene");
    assert!(matches!(&ws.groups_ui.target, Some(Some(_))));
    scene(&mut ws, "sheet-group-rules-edit").expect("a scene");
    assert_eq!(ws.groups_ui.rules.max_devices, Some(8));
}

#[test]
fn the_people_scenes_fix_the_day_so_that_the_dates_of_the_pictures_stay() {
    let mut ws = window();
    scene(&mut ws, "groups-release").expect("a scene");
    assert_eq!(ws.today(), azworkspace_core::groups::day_of(1_800_000_000));
}

#[test]
fn the_empty_people_scene_is_a_finished_workspace_with_nobody_in_it() {
    let mut ws = window();
    scene(&mut ws, "people-empty").expect("a scene");
    assert!(ws.workspace.people.is_empty());
    assert!(!ws.onboarding_open);
    assert_eq!(ws.view(), crate::ws_nav::View::People);
}
