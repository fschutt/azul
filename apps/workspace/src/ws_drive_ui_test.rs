use std::path::PathBuf;

use azworkspace_core::{
    admin_model::{self, StorageAnswer},
    limits::Limits,
};

use super::*;
use crate::{
    has_id,
    ws::Services,
    ws_actions::{self, Act},
    ws_e2e::{made_key, press},
    ws_e2e_drive::MADE_UP_KEY,
    ws_nav::Section,
};

fn app() -> RefAny {
    RefAny::new(())
}

/// The sample workspace with a drive chosen and a key for the server, on the Sync tab.
fn window() -> Ws {
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), admin_model::sample(), Limits::default(), Services::sample(), None);
    if let Some(server) = ws.workspace.servers.first_mut() {
        server.key = Some(made_key());
    }
    ws.workspace.onboarding.storage = StorageAnswer { skipped: false, server: "storage.example.org".to_string(), drive: "team-drive".to_string() };
    ws.open_section(Section::Mail);
    ws.tab = 3;
    ws
}

fn save(ws: &mut Ws) {
    let _opened = ws_actions::reduce(ws, act(DriveAct::Sheet(DriveSheet::Form)));
    ws.drafts.drive.bucket = "mail-drops".to_string();
    ws.drafts.drive.key = MADE_UP_KEY.to_string();
    let _saved = ws_actions::reduce(ws, act(DriveAct::Save));
}

#[test]
fn the_card_before_anything_is_given_says_what_is_needed_and_has_the_one_button() {
    let _words = crate::l10n::in_english();
    let ws = window();
    let dom = card_of(&ws, &app());
    for id in ["workspace-drive", "workspace-drive-title", "workspace-drive-open"] {
        assert!(has_id(&dom, id), "{id}");
    }
    for id in ["workspace-drive-summary", "workspace-drive-run", "workspace-drive-change", "workspace-drive-remove", "workspace-drive-step-deliver"] {
        assert!(!has_id(&dom, id), "{id}");
    }
}

#[test]
fn the_card_after_the_inputs_shows_them_the_four_steps_and_the_buttons() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    save(&mut ws);
    let dom = card_of(&ws, &app());
    for id in ["workspace-drive-title", "workspace-drive-summary", "workspace-drive-step-deliver", "workspace-drive-step-names", "workspace-drive-step-drive", "workspace-drive-step-sync-rule", "workspace-drive-run", "workspace-drive-change", "workspace-drive-remove"] {
        assert!(has_id(&dom, id), "{id}");
    }
    for id in ["workspace-drive-waiting", "workspace-drive-open-names"] {
        assert!(!has_id(&dom, id), "{id}");
    }
}

#[test]
fn a_run_that_waits_for_the_names_shows_the_wait_and_the_button_to_the_names_page() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    save(&mut ws);
    press(&mut ws, act(DriveAct::Run));
    let dom = card_of(&ws, &app());
    assert!(has_id(&dom, "workspace-drive-waiting"));
    assert!(has_id(&dom, "workspace-drive-open-names"));
    // once the lines are there and the steps are run again, the wait is gone
    ws.services.sample_dns = Some(ws.workspace.domains.iter().map(|d| d.records.len()).max().unwrap_or(0));
    press(&mut ws, act(DriveAct::Run));
    let dom = card_of(&ws, &app());
    assert!(!has_id(&dom, "workspace-drive-waiting") && !has_id(&dom, "workspace-drive-open-names"));
    assert!(has_id(&dom, "workspace-drive-run"), "the steps can be run again");
}

#[test]
fn the_card_is_shown_when_something_was_given_or_the_program_is_not_on_the_server() {
    let mut ws = window();
    assert!(!shown(&ws), "no look yet and nothing given");
    press(&mut ws, Act::Sync(crate::ws_sync::SyncAct::Look));
    assert!(!shown(&ws), "the program runs, set up another way: no question");
    ws.services.door = std::sync::Arc::new(crate::ws_fakes::SampleDoor::with_sync(crate::ws_fakes::SyncSample::Missing));
    press(&mut ws, Act::Sync(crate::ws_sync::SyncAct::Look));
    assert!(shown(&ws), "the program is not there");
    let mut ws = window();
    save(&mut ws);
    assert!(shown(&ws), "something was given");
}

#[test]
fn the_sync_tab_has_the_card_where_the_program_is_missing() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    ws.services.door = std::sync::Arc::new(crate::ws_fakes::SampleDoor::with_sync(crate::ws_fakes::SyncSample::Missing));
    press(&mut ws, Act::Sync(crate::ws_sync::SyncAct::Look));
    let mut m = crate::Manager::for_test(PathBuf::from("/azworkspace-test-nothing-is-written-here/config.json"), azul_appkit::azlin_config::AzlinConfig::parse("{}").0.updates);
    m.ws = ws;
    let dom = crate::ws_sync::page(&m, &app());
    assert!(has_id(&dom, "workspace-drive") && has_id(&dom, "workspace-sync-missing"));
}

#[test]
fn the_form_has_every_field_and_the_note_about_a_key_that_is_kept() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    let _opened = ws_actions::reduce(&mut ws, act(DriveAct::Sheet(DriveSheet::Form)));
    let (title, dom) = sheet(&ws, &app(), DriveSheet::Form);
    assert_eq!(title, "azworkspace-drive-sheet-form");
    for id in ["workspace-drive-bucket", "workspace-drive-region", "workspace-drive-key", "workspace-drive-folder", "workspace-drive-save", "workspace-sheet-cancel"] {
        assert!(has_id(&dom, id), "{id}");
    }
    assert!(!has_id(&dom, "workspace-drive-key-kept"), "no key is kept yet");
    save(&mut ws);
    let _again = ws_actions::reduce(&mut ws, act(DriveAct::Sheet(DriveSheet::Form)));
    let (_, dom) = sheet(&ws, &app(), DriveSheet::Form);
    assert!(has_id(&dom, "workspace-drive-key-kept"));
}

#[test]
fn the_question_before_the_inputs_are_forgotten_has_cancel_and_the_danger_button() {
    let _words = crate::l10n::in_english();
    let ws = window();
    let (title, dom) = sheet(&ws, &app(), DriveSheet::Remove);
    assert_eq!(title, "azworkspace-drive-sheet-remove");
    assert!(has_id(&dom, "workspace-drive-remove-go") && has_id(&dom, "workspace-sheet-cancel"));
    assert!(!has_id(&dom, "workspace-drive-save"));
}

#[test]
fn a_refusal_shows_inside_the_sheet() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    let _opened = ws_actions::reduce(&mut ws, act(DriveAct::Sheet(DriveSheet::Form)));
    ws.drafts.drive.key = "hello".to_string();
    let _refused = ws_actions::reduce(&mut ws, act(DriveAct::Save));
    let (_, dom) = sheet(&ws, &app(), DriveSheet::Form);
    assert!(has_id(&dom, "workspace-sheet-notice"));
}

#[test]
fn a_person_who_may_not_set_up_the_copy_sees_one_line_that_says_why() {
    let _words = crate::l10n::in_english();
    let mut ws = window();
    save(&mut ws);
    assert!(!has_id(&card_of(&ws, &app()), "workspace-drive-not-allowed"), "an owner is not told");
    ws.groups_ui.actor = ws.workspace.people.iter().find(|p| p.mail.as_ref().is_some_and(|mail| mail.local_part == "ben")).map(|p| p.id.clone());
    assert!(!ws.may_change_drive());
    let dom = card_of(&ws, &app());
    for id in ["workspace-drive-run", "workspace-drive-change", "workspace-drive-remove", "workspace-drive-not-allowed"] {
        assert!(has_id(&dom, id), "{id}");
    }
}
