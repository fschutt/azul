use std::{path::PathBuf, sync::Arc};

use azworkspace_core::{
    admin_model,
    limits::Limits,
    server_orders::drive::{Key, Order},
};

use super::*;
use crate::{
    has_id,
    ws::{Services, Sheet},
    ws_actions,
    ws_e2e::{made_key, press},
    ws_e2e_drive::{line_of_nobody, paste},
    ws_fakes::SampleDoor,
    ws_nav::Section,
};

/// The window on the Sync tab; `steps`: the four steps are done.
fn window(steps: bool) -> (Ws, Arc<SampleDoor>) {
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), admin_model::sample(), Limits::default(), Services::sample(), None);
    if let Some(server) = ws.workspace.servers.first_mut() {
        server.key = Some(made_key());
    }
    let door = Arc::new(SampleDoor::default());
    ws.services.door = door.clone();
    ws.open_section(Section::Mail);
    ws.tab = 3;
    paste(&mut ws, [0x00, 0x01]);
    if steps {
        ws.services.sample_dns = Some(ws.workspace.domains.iter().map(|d| d.records.len()).max().unwrap_or(0));
        press(&mut ws, act(DriveAct::Run));
        assert!(all_done(&ws));
    }
    (ws, door)
}

/// A new line for the same server, and the run after it.
fn paste_and_run(ws: &mut Ws, last: [u8; 2]) {
    paste(ws, last);
    press(ws, act(DriveAct::Run));
}

fn given(door: &SampleDoor) -> Vec<Key> {
    door.drive_orders().into_iter().filter_map(|order| if let Order::GiveKey { key } = order { Some(key) } else { None }).collect()
}

fn notice(ws: &Ws) -> Option<&str> {
    ws.notice.as_ref().map(|w| w.key.as_str())
}

#[test]
fn a_key_goes_to_the_server_at_the_end_of_the_run_and_only_four_digits_stay_here() {
    let line = line_of_nobody([0x00, 0x01]);
    let (_, key) = crate::ws_mail_copy::read(&line).expect("a line");
    let (mut ws, door) = window(false);
    assert!(given(&door).is_empty(), "saving sends nothing");
    assert_eq!(ws.drive_ui.held.as_ref(), Some(&key));
    // the DNS records are missing: the run stops before the server knows where the copies go, and the key goes on waiting
    press(&mut ws, act(DriveAct::Run));
    assert_eq!((given(&door).len(), ws.drive_ui.held.is_some()), (0, true));
    let (ws, door) = window(true);
    assert_eq!(notice(&ws), Some("azworkspace-drive-key-given"));
    assert_eq!(note_of(&ws).map(|note| note.tail.as_str()), Some("0001"));
    assert_eq!(given(&door), [key.clone()], "one order carries it");
    // nothing of the key is in what is kept or shown
    assert!(ws.drive_ui.held.is_none() && ws.drafts.drive.line.0.is_empty());
    let (kept, shown) = (serde_json::to_string(&ws.workspace).expect("the workspace"), crate::ws_e2e::state_json(&ws));
    for text in [&kept, &shown] {
        assert!(!text.contains(key.key.expose()) && !text.contains(&line) && !text.contains(key.member.as_str()), "{text}");
    }
}

#[test]
fn a_key_in_the_memory_is_not_in_what_is_kept_or_written_down() {
    let (ws, _door) = window(false);
    let key = ws.drive_ui.held.clone().expect("the key waits");
    let texts = [serde_json::to_string(&ws.workspace).expect("the workspace"), crate::ws_e2e::state_json(&ws), format!("{:?}", ws.drive_ui)];
    for text in &texts {
        assert!(!text.contains(key.key.expose()), "{text}");
    }
}

#[test]
fn a_locked_window_has_no_key_and_the_card_asks_for_a_line_again_after_the_run() {
    let (mut ws, door) = window(false);
    ws.lock();
    assert!(ws.drive_ui.held.is_none());
    ws.services.sample_dns = Some(ws.workspace.domains.iter().map(|d| d.records.len()).max().unwrap_or(0));
    press(&mut ws, act(DriveAct::Run));
    assert_eq!(notice(&ws), Some("azworkspace-drive-done-no-key"));
    assert!(given(&door).is_empty() && note_of(&ws).is_none());
}

#[test]
fn a_refused_key_changes_nothing_and_the_next_one_takes_the_place_of_the_first() {
    let (mut ws, _door) = window(true);
    paste_and_run(&mut ws, [0xde, 0xad]);
    assert_eq!(notice(&ws), Some("azworkspace-drive-key-denied"));
    assert_eq!(note_of(&ws).map(|note| note.tail.as_str()), Some("0001"), "the server goes on with the one from before");
    paste_and_run(&mut ws, [0x00, 0x03]);
    assert_eq!((notice(&ws), note_of(&ws).map(|note| note.tail.as_str())), (Some("azworkspace-drive-key-given"), Some("0003")));
    press(&mut ws, act(DriveAct::TakeKey));
    assert_eq!(notice(&ws), Some("azworkspace-drive-key-taken"));
    assert!(note_of(&ws).is_none());
}

#[test]
fn a_member_may_not_take_a_key() {
    let (mut ws, door) = window(true);
    let before = door.drive_orders().len();
    ws.groups_ui.actor = ws.workspace.people.iter().find(|p| p.mail.as_ref().is_some_and(|mail| mail.local_part == "ben")).map(|p| p.id.clone());
    ws.notice = None;
    assert!(ws_actions::reduce(&mut ws, act(DriveAct::TakeKey)).is_empty());
    assert_eq!(notice(&ws), Some("azworkspace-drive-not-allowed"));
    assert_eq!(door.drive_orders().len(), before);
}

#[test]
fn the_card_asks_for_the_key_after_the_steps_and_names_it_then() {
    let _words = crate::l10n::in_english();
    let app = RefAny::new(());
    let has = |ws: &Ws, id: &str| rows(ws, &app).iter().any(|dom| has_id(dom, id));
    let (mut ws, _door) = window(false);
    assert!(rows(&ws, &app).is_empty(), "the steps come first");
    ws.drive_ui.held = None;
    ws.services.sample_dns = Some(ws.workspace.domains.iter().map(|d| d.records.len()).max().unwrap_or(0));
    press(&mut ws, act(DriveAct::Run));
    assert!(has(&ws, "workspace-drive-key-missing") && has(&ws, "workspace-drive-key-add"));
    paste_and_run(&mut ws, [0x00, 0x01]);
    assert!(has(&ws, "workspace-drive-key-there") && has(&ws, "workspace-drive-key-take") && !has(&ws, "workspace-drive-key-missing"));
    // the inputs are forgotten, the key is still on the server: it can still be taken off
    let _removed = ws_actions::reduce(&mut ws, act(DriveAct::Remove));
    assert!(has(&ws, "workspace-drive-key-take"));
}
