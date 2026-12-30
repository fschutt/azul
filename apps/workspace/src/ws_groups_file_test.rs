//! The groups file from the window: who may press the buttons, what the write puts into the folder,
//! the sheet a read opens, and that nothing is replaced before the person says so.

use std::path::PathBuf;

use azul::prelude::*;
use azworkspace_core::{
    groups::{day_of, Groups},
    groups_ops::sample_with_groups,
    groups_settings::GROUPS_FILE,
    key_store::KeyStore,
    limits::Limits,
    signed_doc::{KEY_FILE, SIGNING_KEY_NAME},
};

use super::*;
use crate::{has_id, ws::Services, ws_actions, ws_e2e::press, ws_nav::Section};

fn app() -> RefAny {
    RefAny::new(())
}

/// The sample with groups, with a folder of its own, on the Groups tab. Each window has its own key store.
fn window(name: &str) -> Ws {
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), sample_with_groups(), Limits::default(), Services::sample(), None);
    ws.groups_ui.today = Some(day_of(1_800_000_000));
    let dir = std::env::temp_dir().join(format!("azworkspace-groups-file-window-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a folder");
    ws.workspace.folder = dir.to_string_lossy().into_owned();
    ws.open_section(Section::People);
    ws.tab = 1;
    ws
}

fn notice_key(ws: &Ws) -> Option<&str> {
    ws.notice.as_ref().map(|words| words.key.as_str())
}

fn jobs_of(ws: &mut Ws, act: FileAct) -> usize {
    ws_actions::reduce(ws, super::act(act)).into_iter().filter(|effect| matches!(effect, Effect::Job(_))).count()
}

fn kept_key(ws: &Ws) -> Option<String> {
    KeyringKeys::new(ws.services.keyring.clone()).get(SIGNING_KEY_NAME).expect("the store answers").map(|secret| secret.expose().to_string())
}

fn ben(ws: &mut Ws) {
    ws.groups_ui.actor = ws.workspace.people.iter().find(|p| p.mail.as_ref().is_some_and(|mail| mail.local_part == "ben")).map(|p| p.id.clone());
}

/// A second computer of the same workspace: the same people, no groups, the folder of `first`, a key store of its own.
fn second_computer(first: &Ws, name: &str) -> Ws {
    let mut ws = window(name);
    ws.workspace.groups = Groups::default();
    ws.workspace.folder = first.workspace.folder.clone();
    ws
}

// ---- who may, and what is needed ----

#[test]
fn without_a_folder_the_buttons_say_so_and_start_no_work() {
    let mut ws = window("no-folder");
    ws.workspace.folder.clear();
    assert_eq!(jobs_of(&mut ws, FileAct::Write), 0);
    assert_eq!(notice_key(&ws), Some("azworkspace-publish-needs-folder"));
    assert_eq!(jobs_of(&mut ws, FileAct::Read), 0);
    assert_eq!(ws.running, 0);
}

#[test]
fn a_member_of_the_workspace_writes_and_reads_nothing_and_no_key_is_made() {
    let mut ws = window("member");
    ben(&mut ws);
    assert!(!may(&ws));
    assert_eq!(jobs_of(&mut ws, FileAct::Write), 0);
    assert_eq!(notice_key(&ws), Some("azworkspace-groups-not-allowed"));
    assert_eq!(jobs_of(&mut ws, FileAct::Read), 0);
    assert!(kept_key(&ws).is_none());
}

#[test]
fn an_owner_may() {
    assert!(may(&window("owner")));
}

// ---- the write ----

#[test]
fn the_write_signs_the_groups_into_the_folder_and_the_private_key_stays_in_the_key_store() {
    let mut ws = window("write");
    press(&mut ws, act(FileAct::Write));
    assert_eq!(notice_key(&ws), Some("azworkspace-groups-file-written"));
    let dir = ws.publish_folder().expect("a folder");
    let seeds = kept_key(&ws).expect("the signing key is in the key store").split_once(':').expect("suite and seeds").1.to_string();
    for name in [GROUPS_FILE, KEY_FILE] {
        let text = std::fs::read_to_string(dir.join(name)).expect("a file");
        assert!(!text.contains(&seeds), "{name} holds the seeds of the key");
    }
    assert_eq!(ws.running, 0, "the work is done");
    assert_eq!(ws.workspace.groups, sample_with_groups().groups, "a write changes no group");
}

#[test]
fn a_new_signing_key_signs_the_file_again() {
    let mut ws = window("again");
    press(&mut ws, act(FileAct::Write));
    let keys = KeyringKeys::new(ws.services.keyring.clone());
    azworkspace_core::signing_change::change(&keys, &mut azul_crypto::rng::OsRng).unwrap();
    let own = |ws: &Ws| read_groups_file_now(&ws.publish_folder().unwrap(), &KeyringKeys::new(ws.services.keyring.clone())).unwrap().own_key;
    assert!(!own(&ws));
    ws.notice = None;
    let next = crate::ws_new_key::apply(&mut ws, crate::ws_new_key::NewKeyAnswer::Made(Ok(())));
    let of_the_file = next.jobs.into_iter().filter_map(|job| if let WsJob::GroupsFile(job) = job { Some(*job) } else { None });
    for job in of_the_file.collect::<Vec<_>>() {
        let _next = apply(&mut ws, run(job));
    }
    assert!(own(&ws) && ws.notice.is_none(), "{:?}", ws.notice);

    // a member does not publish the groups, and without a folder nobody does
    ben(&mut ws);
    assert!(again(&ws).is_none());
    let mut ws = window("again-no-folder");
    ws.workspace.folder.clear();
    assert!(again(&ws).is_none());
}

// ---- the read and the import ----

#[test]
fn a_read_opens_the_sheet_and_replaces_nothing() {
    let mut first = window("read-a");
    press(&mut first, act(FileAct::Write));
    let mut ws = second_computer(&first, "read-b");
    press(&mut ws, act(FileAct::Read));
    assert!(matches!(ws.sheet, Sheet::Groups(GroupSheet::Import)));
    let file = ws.groups_ui.file.clone().expect("the file that was read");
    assert!(!file.own_key, "the key came from the folder");
    assert_eq!(file.doc.groups, first.workspace.groups);
    assert_eq!(ws.workspace.groups, Groups::default(), "reading changes nothing");
}

#[test]
fn the_import_replaces_the_groups_and_closes_the_sheet() {
    let mut first = window("import-a");
    press(&mut first, act(FileAct::Write));
    let mut ws = second_computer(&first, "import-b");
    press(&mut ws, act(FileAct::Read));
    let effects = ws_actions::reduce(&mut ws, act(FileAct::Import));
    assert!(effects.iter().any(|e| matches!(e, Effect::Save)), "the workspace is saved");
    assert_eq!(ws.workspace.groups, first.workspace.groups);
    assert_eq!(notice_key(&ws), Some("azworkspace-groups-file-imported"));
    assert!(ws.groups_ui.file.is_none());
    assert!(matches!(ws.sheet, Sheet::None));
}

#[test]
fn the_import_says_what_it_repaired() {
    let mut first = window("repair-a");
    press(&mut first, act(FileAct::Write));
    let mut ws = second_computer(&first, "repair-b");
    let emil = ws.workspace.key_of("emil@example.org");
    ws.workspace.remove_person(&emil).expect("a person goes");
    press(&mut ws, act(FileAct::Read));
    ws_actions::reduce(&mut ws, act(FileAct::Import));
    assert_eq!(notice_key(&ws), Some("azworkspace-groups-file-imported-repaired"));
    assert!(ws.workspace.groups.memberships.iter().all(|m| m.person != emil));
}

#[test]
fn a_file_that_is_not_newer_opens_its_sheet_with_the_button_off_and_the_import_is_refused() {
    let _words = crate::l10n::in_english();
    let mut ws = window("old");
    press(&mut ws, act(FileAct::Write));
    press(&mut ws, act(FileAct::Read));
    let file = ws.groups_ui.file.clone().expect("the file");
    assert!(file.own_key, "this computer wrote it");
    assert!(!is_newer(&ws, &file));
    let (_title, dom) = crate::ws_group_sheets::sheet(&ws, &app(), &GroupSheet::Import);
    for id in ["workspace-import-lead", "workspace-import-key-own", "workspace-import-key-id", "workspace-import-not-newer", "workspace-import-go", "workspace-sheet-cancel"] {
        assert!(has_id(&dom, id), "{id}");
    }
    assert!(!has_id(&dom, "workspace-import-warning"));
    let before = ws.workspace.groups.clone();
    ws_actions::reduce(&mut ws, act(FileAct::Import));
    assert_eq!(notice_key(&ws), Some("azworkspace-groups-import-not-newer"));
    assert_eq!(ws.workspace.groups, before);
    assert!(matches!(ws.sheet, Sheet::Groups(GroupSheet::Import)), "the sheet stays, with the words in it");
}

#[test]
fn a_newer_file_shows_the_warning_with_the_numbers_here_and_the_key_of_the_folder() {
    let _words = crate::l10n::in_english();
    let mut first = window("warn-a");
    press(&mut first, act(FileAct::Write));
    let mut ws = second_computer(&first, "warn-b");
    press(&mut ws, act(FileAct::Read));
    let (_title, dom) = crate::ws_group_sheets::sheet(&ws, &app(), &GroupSheet::Import);
    for id in ["workspace-import-lead", "workspace-import-key-other", "workspace-import-key-id", "workspace-import-warning", "workspace-import-go"] {
        assert!(has_id(&dom, id), "{id}");
    }
    assert!(!has_id(&dom, "workspace-import-key-own") && !has_id(&dom, "workspace-import-not-newer"));
}

#[test]
fn cancel_leaves_the_sheet_and_forgets_the_file() {
    let mut first = window("cancel-a");
    press(&mut first, act(FileAct::Write));
    let mut ws = second_computer(&first, "cancel-b");
    press(&mut ws, act(FileAct::Read));
    ws_actions::reduce(&mut ws, act(FileAct::Cancel));
    assert!(ws.groups_ui.file.is_none());
    assert!(matches!(ws.sheet, Sheet::None));
    assert_eq!(ws.workspace.groups, Groups::default());
}

#[test]
fn a_folder_without_the_file_says_so_and_opens_no_sheet() {
    let mut ws = window("empty-folder");
    press(&mut ws, act(FileAct::Read));
    assert_eq!(notice_key(&ws), Some("azworkspace-groups-file-missing"));
    assert!(matches!(ws.sheet, Sheet::None));
    assert!(ws.groups_ui.file.is_none());
}

#[test]
fn a_file_changed_by_hand_is_refused_before_anything_is_shown() {
    let mut first = window("forged-a");
    press(&mut first, act(FileAct::Write));
    let dir = first.publish_folder().expect("a folder");
    let text = std::fs::read_to_string(dir.join(GROUPS_FILE)).expect("the file");
    let mut signed: azworkspace_core::signed_doc::SignedSettings = serde_json::from_str(&text).expect("a signed file");
    // another document under the old signature
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    let mut doc = STANDARD.decode(&signed.document).expect("base64");
    let at = doc.windows(5).position(|w| w == b"Sales").expect("a name");
    doc[at] = b'P';
    signed.document = STANDARD.encode(&doc);
    std::fs::write(dir.join(GROUPS_FILE), serde_json::to_vec(&signed).expect("json")).expect("write");
    let mut ws = second_computer(&first, "forged-b");
    press(&mut ws, act(FileAct::Read));
    assert_eq!(notice_key(&ws), Some("azworkspace-runners-settings-unverified"));
    assert!(ws.groups_ui.file.is_none() && matches!(ws.sheet, Sheet::None));
}

// ---- the card ----

#[test]
fn the_card_is_on_the_groups_tab_with_its_buttons_and_the_key_note() {
    let _words = crate::l10n::in_english();
    let mut m = crate::Manager::for_test(PathBuf::from("/azworkspace-test-nothing-is-written-here/config.json"), azul_appkit::azlin_config::AzlinConfig::parse("{}").0.updates);
    m.ws = window("card");
    let page = crate::ws_groups_ui::page(&m, &app());
    for id in ["workspace-groups-file", "workspace-groups-file-title", "workspace-groups-file-folder", "workspace-groups-file-write", "workspace-groups-file-read"] {
        assert!(has_id(&page, id), "{id}");
    }
    assert!(!has_id(&page, "workspace-groups-file-folder-field") && !has_id(&page, "workspace-groups-file-not-allowed"));
}

#[test]
fn without_a_folder_the_card_asks_for_one_and_a_member_is_told_why_the_buttons_are_off() {
    let _words = crate::l10n::in_english();
    let mut m = crate::Manager::for_test(PathBuf::from("/azworkspace-test-nothing-is-written-here/config.json"), azul_appkit::azlin_config::AzlinConfig::parse("{}").0.updates);
    m.ws = window("card-no-folder");
    m.ws.workspace.folder.clear();
    let page = crate::ws_groups_ui::page(&m, &app());
    assert!(has_id(&page, "workspace-groups-file-folder-field") && has_id(&page, "workspace-groups-file-give-folder"));
    ben(&mut m.ws);
    let page = crate::ws_groups_ui::page(&m, &app());
    assert!(has_id(&page, "workspace-groups-file-not-allowed") && !has_id(&page, "workspace-groups-file-folder-field"));
    m.ws.workspace.folder = "/srv/company".to_string();
    let page = crate::ws_groups_ui::page(&m, &app());
    assert!(has_id(&page, "workspace-groups-file-not-allowed"));
    assert!(has_id(&page, "workspace-groups-file-write"), "the buttons are there, off");
}
