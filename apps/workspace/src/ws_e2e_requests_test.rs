use azul::prelude::*;
use azworkspace_core::{admin_model::Workspace, limits::Limits};

use super::*;
use crate::{has_id, ws::Services};

fn window(name: &str) -> Ws {
    let mut ws = Ws::with(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here"), Workspace::default(), Limits::default(), Services::sample(), None);
    assert_eq!(crate::ws_e2e::scene(&mut ws, name), Ok(()), "{name}");
    ws
}

fn sheet(ws: &Ws) -> Dom {
    crate::ws_host_requests::sheet(ws, &RefAny::new(())).1
}

#[test]
fn every_scene_is_in_the_list_of_all_scenes_and_opens_the_requests() {
    let _words = crate::l10n::in_english();
    for &name in SCENES {
        assert!(crate::ws_e2e::SCENES.contains(&name), "{name} is in the list of the scenes");
        assert_eq!(window(name).view(), View::Requests, "{name}");
    }
    assert!(!is_scene("pages"));
}

#[test]
fn the_page_has_the_folder_first_and_then_the_list() {
    let _words = crate::l10n::in_english();
    let app = RefAny::new(());
    let off = crate::ws_host_requests::page(&window("requests-off"), &app);
    assert!(has_id(&off, "workspace-requests-take") && !has_id(&off, "workspace-requests-list"));
    let on = crate::ws_host_requests::page(&window("requests"), &app);
    for id in ["workspace-requests-folder", "workspace-requests-me", "workspace-request-open-0", "workspace-request-open-1", "workspace-request-2", "workspace-request-put-0", "workspace-request-ask-again-0"] {
        assert!(has_id(&on, id), "{id}");
    }
    assert!(has_id(&on, "workspace-request-open-2"), "one of a removed person can be looked at");
    assert!(!has_id(&on, "workspace-request-open-3"), "an answered request has no button");
}

#[test]
fn a_new_sender_has_a_code_and_a_known_one_has_not() {
    let _words = crate::l10n::in_english();
    let first = sheet(&window("sheet-request-first"));
    for id in ["workspace-request-code", "workspace-request-compared", "workspace-request-later", "workspace-request-approve", "workspace-request-refuse-open", "workspace-request-group-app", "workspace-request-group-secret", "workspace-request-group-database", "workspace-request-group-statement", "workspace-request-group-outgoing", "workspace-request-absent"] {
        assert!(has_id(&first, id), "{id}");
    }
    let update = sheet(&window("sheet-request-update"));
    assert!(!has_id(&update, "workspace-request-code") && !has_id(&update, "workspace-request-compared"));
    assert!(has_id(&update, "workspace-request-base") && has_id(&update, "workspace-request-packages") && has_id(&update, "workspace-request-opened"));
}

#[test]
fn a_page_that_did_not_hold_shows_nothing_of_itself() {
    let _words = crate::l10n::in_english();
    let failed = sheet(&window("sheet-request-failed"));
    assert!(has_id(&failed, "workspace-request-failed") && has_id(&failed, "workspace-request-refuse-open"));
    for id in ["workspace-request-files", "workspace-request-group-host", "workspace-request-later", "workspace-request-compared"] {
        assert!(!has_id(&failed, id), "{id}");
    }
    let refuse = sheet(&window("sheet-request-refuse"));
    assert!(has_id(&refuse, "workspace-request-reason") && has_id(&refuse, "workspace-request-refuse") && !has_id(&refuse, "workspace-request-approve"));
}

#[test]
fn a_list_that_is_cut_has_to_be_opened_before_the_page_is_approved() {
    let _words = crate::l10n::in_english();
    let mut ws = window("sheet-request-update");
    let Some(open) = &mut ws.requests_ui.open else { panic!("a request") };
    let Check::Ready(shown) = &mut open.check else { panic!("a page") };
    for n in 0..300 {
        shown.review.rows.push(Row { ask: ask(Group::Outgoing, &["load", &format!("h{n}.example.org")], None), new: true });
    }
    assert_eq!(open.why_not(), Some("azworkspace-requests-err-more"));
    assert!(has_id(&sheet(&ws), "workspace-request-all-outgoing"));
    crate::ws_e2e::press(&mut ws, crate::ws_requests_ui::act(crate::ws_requests::RequestsAct::ShowAll));
    assert_eq!(ws.requests_ui.open.as_ref().and_then(Opened::why_not), None);
    assert!(!has_id(&sheet(&ws), "workspace-request-all-outgoing"));
}
