use std::{path::PathBuf, sync::Arc};

use azworkspace_core::{admin_model, limits::Limits, server_orders::drive::Order};

use super::*;
use crate::{
    has_id,
    ws_actions,
    ws_drive::DriveSheet,
    ws_e2e::{made_key, press},
    ws_e2e_drive::line_of_nobody,
    ws_fakes::SampleDoor,
};

/// The sample workspace with a server whose orders are written down, and the form open.
fn window() -> (Ws, Arc<SampleDoor>) {
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), admin_model::sample(), Limits::default(), Services::sample(), None);
    if let Some(server) = ws.workspace.servers.first_mut() {
        server.key = Some(made_key());
    }
    let door = Arc::new(SampleDoor::default());
    ws.services.door = door.clone();
    let _opened = ws_actions::reduce(&mut ws, act(DriveAct::Sheet(DriveSheet::Form)));
    (ws, door)
}

fn why(line: &str) -> String {
    let words = read(line).expect_err("no line");
    assert_eq!(words.key, "azworkspace-drive-line-bad");
    words.get("why").unwrap_or_default().to_string()
}

#[test]
fn a_line_says_where_the_copies_go_and_carries_the_key() {
    let line = line_of_nobody([0xab, 0xcd]);
    let (drive, key) = read(&format!("  {line}\n")).expect("a line, with what a terminal puts around it");
    assert_eq!((drive.cluster.as_str(), drive.space.as_str(), drive.request.as_str()), ("eu1", "22".repeat(16).as_str(), "33".repeat(16).as_str()));
    assert!(drive.storage.as_str().starts_with("azlin://"));
    assert_eq!((key.account.as_str(), key.member.as_str()), ("11".repeat(16).as_str(), format!("{}abcd", "44".repeat(14)).as_str()));
}

#[test]
fn a_text_that_is_no_line_is_refused_with_the_reason() {
    let line = line_of_nobody([0, 1]);
    assert_eq!(why("hello"), "other");
    assert_eq!(why(&line[..line.len() / 2]), "damaged", "half of it was copied");
    assert_eq!(why(&line.replacen("azlin-mail-copy-1:", "azlin-mail-copy-2:", 1)), "newer");
}

#[test]
fn the_words_of_a_refusal_do_not_repeat_what_was_pasted() {
    let line = line_of_nobody([0, 1]);
    let words = read(&line[..line.len() - 8]).expect_err("cut off");
    assert!(!format!("{words:?}").contains(&line[30..60]));
}

#[test]
fn the_command_has_the_key_of_the_server_that_was_asked() {
    let _words = crate::l10n::in_english();
    let app = RefAny::new(());
    let has = |ws: &Ws, id: &str| form(ws, &app).iter().any(|dom| has_id(dom, id));
    let (mut ws, door) = window();
    assert!(has(&ws, "workspace-drive-sender-ask") && !has(&ws, "workspace-drive-command"));
    press(&mut ws, act(DriveAct::AskSender));
    assert!(matches!(&door.drive_orders()[..], [Order::Bring { .. }, Order::ShowSender]), "the program that makes the key goes first: {:?}", door.drive_orders());
    assert!(has(&ws, "workspace-drive-command") && !has(&ws, "workspace-drive-sender-ask"));
    let effects = ws_actions::reduce(&mut ws, act(DriveAct::CopyCommand));
    let command = "echo SENDER=AzlinSampleServerKey | azdrive cloud mail-server - --out mail-copy.txt --domain example.org".to_string();
    assert_eq!(effects, [Effect::CopySays(command, Words::new("azworkspace-drive-command-copied"))]);
    // the key is of one server: with another mail server the command would let in the wrong one
    if let Some(sender) = &mut ws.drive_ui.sender {
        sender.server = "another".to_string();
    }
    assert!(has(&ws, "workspace-drive-sender-ask"));
    assert!(ws_actions::reduce(&mut ws, act(DriveAct::CopyCommand)).is_empty());
}

#[test]
fn the_server_is_asked_only_when_the_mail_is_set_up_and_by_who_may() {
    use azworkspace_core::{admin_model::StepStatus, stalwart_plan::StepId};
    let (mut ws, door) = window();
    if let Some(server) = ws.workspace.servers.first_mut() {
        server.install.set(StepId::Verify, StepStatus::Pending);
    }
    press(&mut ws, act(DriveAct::AskSender));
    assert_eq!(ws.notice.as_ref().map(|words| words.key.as_str()), Some("azworkspace-drive-needs-mail"));
    let (mut member, other) = window();
    member.groups_ui.actor = member.workspace.people.iter().find(|p| p.mail.as_ref().is_some_and(|mail| mail.local_part == "ben")).map(|p| p.id.clone());
    press(&mut member, act(DriveAct::AskSender));
    assert_eq!(member.notice.as_ref().map(|words| words.key.as_str()), Some("azworkspace-drive-not-allowed"));
    assert!(door.drive_orders().is_empty() && other.drive_orders().is_empty());
}

#[test]
fn each_code_of_the_request_and_the_storage_has_a_sentence() {
    let _words = crate::l10n::in_english();
    for code in ["storage-other", "request-missing", "request-over", "request-full", "other-sender", "request-key-changed", "key-missing", "key-unreadable", "key-bad", "program-too-old", "map-needs-update", "map-not-signed", "map-old", "map-two-with-one-number"] {
        let key = code_key(code).expect(code);
        assert!(!crate::ws_look::say(&Words::new(key)).starts_with("azworkspace-"), "{code}: {key}");
    }
    assert_eq!(code_key("map-file-write"), None, "the page shows the code itself");
}
