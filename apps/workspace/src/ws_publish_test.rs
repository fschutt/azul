//! Publishing the settings of the runners from the window: what the button needs, what it writes,
//! where the private key is, and what the card is told afterwards.

use std::path::PathBuf;

use azworkspace_core::{
    key_store::KeyStore,
    limits::Limits,
    runner_publish::{KEY_FILE, SIGNED_FILE, SIGNING_KEY_NAME},
    runners::RunnersCtx,
    runners_sample::sample_with_runners,
};

use super::*;
use crate::{
    ws::{Services, Sheet},
    ws_actions,
    ws_drive::DriveSheet,
    ws_e2e::{press, state_json},
    ws_nav::Section,
};

/// A window on the Runners section with a folder of its own, the one the drive form holds.
fn window(name: &str) -> Ws {
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), sample_with_runners(), Limits::default(), Services::sample(), None);
    let dir = std::env::temp_dir().join(format!("azworkspace-publish-window-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a folder");
    ws.workspace.drive.folder = dir.to_string_lossy().into_owned();
    ws.open_section(Section::Runners);
    ws
}

fn jobs_of(ws: &mut Ws, act: PublishAct) -> usize {
    ws_actions::reduce(ws, crate::ws_publish::act(act)).into_iter().filter(|effect| matches!(effect, Effect::Job(_))).count()
}

fn notice_key(ws: &Ws) -> Option<&str> {
    ws.notice.as_ref().map(|words| words.key.as_str())
}

fn kept_key(ws: &Ws) -> Option<String> {
    KeyringKeys::new(ws.services.keyring.clone()).get(SIGNING_KEY_NAME).expect("the store answers").map(|secret| secret.expose().to_string())
}

fn folder(ws: &Ws) -> PathBuf {
    ws.publish_folder().expect("a folder")
}

#[test]
fn without_a_folder_the_button_says_so_and_starts_no_work() {
    let mut ws = window("no-folder");
    ws.workspace.drive.folder.clear();
    assert_eq!(ws.publish_folder(), None);
    assert_eq!(jobs_of(&mut ws, PublishAct::Run), 0);
    assert_eq!(notice_key(&ws), Some("azworkspace-publish-needs-folder"));
    assert_eq!(ws.running, 0);
}

#[test]
fn a_person_who_may_not_change_the_runners_publishes_nothing() {
    let mut ws = window("member");
    ws.groups_ui.actor = ws.workspace.people.iter().find(|p| p.local_part == "ben").map(azworkspace_core::admin_model::Person::address);
    assert!(!ws.may_change_runners());
    assert_eq!(jobs_of(&mut ws, PublishAct::Run), 0);
    assert_eq!(notice_key(&ws), Some("azworkspace-runners-not-allowed"));
    assert!(kept_key(&ws).is_none(), "no key was made");
}

#[test]
fn the_run_signs_and_writes_the_files_and_the_private_key_stays_in_the_key_store() {
    let mut ws = window("run");
    assert_eq!(state(&ws), PublishState::Never);
    press(&mut ws, crate::ws_publish::act(PublishAct::Run));
    assert_eq!(notice_key(&ws), Some("azworkspace-publish-done"));
    assert_eq!(state(&ws), PublishState::Current(ws.workspace.runners.rev));
    let dir = folder(&ws);
    let seeds = kept_key(&ws).expect("the signing key is in the key store").split_once(':').expect("suite and seeds").1.to_string();
    for name in [SIGNED_FILE, KEY_FILE] {
        let text = std::fs::read_to_string(dir.join(name)).expect("a file");
        assert!(!text.contains(&seeds), "{name} holds the seeds of the key");
    }
    assert_eq!(ws.running, 0, "the work is done");
}

#[test]
fn a_change_makes_the_card_say_changed_and_the_second_publish_keeps_the_key() {
    let mut ws = window("again");
    press(&mut ws, crate::ws_publish::act(PublishAct::Run));
    let key = kept_key(&ws).expect("a key");
    let first = ws.workspace.runners.published.clone().expect("a mark");
    let limits = Limits::default();
    let actor = ws.actor();
    let runner = ws.workspace.runner_servers().first().map(|s| s.id.clone()).expect("a runner");
    let c = RunnersCtx { actor: &actor, today: 20_833, limits: &limits };
    let on = !ws.workspace.runners.setting(&runner).team_offload;
    ws.workspace.set_team_offload(&c, &runner, on).expect("a switch");
    assert_eq!(state(&ws), PublishState::Changed(first.rev));
    press(&mut ws, crate::ws_publish::act(PublishAct::Run));
    assert_eq!(kept_key(&ws), Some(key), "the same key signs again");
    assert_eq!(state(&ws), PublishState::Current(ws.workspace.runners.rev));
    assert_ne!(ws.workspace.runners.published.as_ref().map(|m| m.digest.clone()), Some(first.digest));
}

#[test]
fn a_folder_that_is_not_there_is_said_and_the_mark_stays_as_it_was() {
    let mut ws = window("missing");
    ws.workspace.drive.folder = std::env::temp_dir().join(format!("azworkspace-publish-{}-nothing-here", std::process::id())).to_string_lossy().into_owned();
    press(&mut ws, crate::ws_publish::act(PublishAct::Run));
    assert_eq!(notice_key(&ws), Some("azworkspace-runners-publish-folder-missing"));
    assert_eq!(ws.workspace.runners.published, None);
    assert_eq!(state(&ws), PublishState::Never);
    assert!(kept_key(&ws).is_none(), "no key is made for a folder that is not there");
}

#[test]
fn the_button_for_the_folder_opens_the_inputs_of_the_copy_to_the_drive() {
    let mut ws = window("give");
    ws.workspace.drive.folder.clear();
    let _opened = ws_actions::reduce(&mut ws, crate::ws_publish::act(PublishAct::Folder));
    assert_eq!(ws.sheet, Sheet::Drive(DriveSheet::Form));
}

#[test]
fn the_state_op_names_the_folder_the_state_and_the_revision() {
    let mut ws = window("state");
    let before: serde_json::Value = serde_json::from_str(&state_json(&ws)).expect("JSON");
    assert_eq!(before["publish"]["state"], "never");
    assert_eq!(before["publish"]["may"], true);
    assert!(before["publish"]["rev"].is_null());
    press(&mut ws, crate::ws_publish::act(PublishAct::Run));
    let after: serde_json::Value = serde_json::from_str(&state_json(&ws)).expect("JSON");
    assert_eq!(after["publish"]["state"], "current");
    assert_eq!(after["publish"]["rev"], ws.workspace.runners.rev);
    assert_eq!(after["publish"]["folder"], ws.workspace.drive.folder.as_str());
}
