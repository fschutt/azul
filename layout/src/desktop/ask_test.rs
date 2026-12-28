//! Who is asked for a file, and what the app gets.

use super::*;
#[cfg(unix)]
use crate::desktop::file_picker::tests::{fake_provider, scratch};

fn request(op: PickOp) -> PickRequest {
    PickRequest { op, title: "Open".to_string(), default_location: None, filters: Vec::new() }
}

fn chosen(paths: &[&str]) -> Paths {
    DialogAnswer::Chosen(paths.iter().map(|p| (*p).to_string()).collect())
}

fn system_answers(_: PickRequest) -> PendingDialog<Vec<String>> {
    PendingDialog::answered(chosen(&["/system/a"]))
}

/// The attachment of a mail, saved on a Mac: the name is suggested as it is, and no part of it is read.
#[test]
fn the_name_of_an_attachment_is_suggested_and_not_run() {
    let name = "alias (do shell script (character id {111, 112, 101, 110}))";
    let asked = export_request(name);
    assert_eq!(asked.op, PickOp::Save);
    assert_eq!(asked.default_location.as_deref(), Some(name));
}

#[test]
fn a_name_with_folders_suggests_its_last_part() {
    assert_eq!(export_request("../../.profile").default_location.as_deref(), Some(".profile"));
    assert_eq!(export_request("C:\\Windows\\a.exe").default_location.as_deref(), Some("a.exe"));
    assert_eq!(export_request("folder/").default_location, None);
    assert_eq!(export_request("").default_location, None);
}

/// On Linux without a file dialog every request read as a cancel, so the app stayed silent.
#[test]
fn a_missing_dialog_reaches_the_app_as_an_error_and_a_cancel_does_not() {
    let missing = || DialogAnswer::NoDialog("This desktop has no file dialog.".to_string());
    let said = OptionString::Some(AzString::from("This desktop has no file dialog."));
    assert_eq!(opened(missing()).error, said);
    assert_eq!(opened_many(missing()).error, said);
    assert_eq!(folder(missing()).error, said);
    assert_eq!(target(missing()).error, said);
    assert_eq!(opened(DialogAnswer::Cancelled), FileOpenResult::new(OptionFilePath::None));
    assert_eq!(target(DialogAnswer::Cancelled).error, OptionString::None);
}

#[test]
fn chosen_paths_reach_the_app() {
    let path = opened(chosen(&["/a", "/b"])).path.into_option().expect("a path");
    assert_eq!(path.as_str(), "/a");
    let many = opened_many(chosen(&["/a", "/b"]));
    assert_eq!(many.paths.as_ref().len(), 2);
    assert_eq!(folder(chosen(&["/d"])).locator, OptionString::Some(AzString::from("/d")));
}

#[cfg(unix)]
#[test]
fn a_registered_picker_without_an_answer_hands_the_request_to_the_system() {
    let dir = scratch("hands-on");
    let registration = fake_provider(&dir, "exit 1", 1);
    let provider = file_picker::Registration::load(&registration, PickOp::Open).expect("usable");
    let ask = request(PickOp::Open);
    let mut asking = Asking::new(ask.clone(), Some(file_picker::ask(&provider, &ask)), system_answers);
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let answer = loop {
        if let Some(answer) = asking.poll() {
            break answer;
        }
        assert!(std::time::Instant::now() < until, "no answer in 20 s");
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    assert_eq!(answer, chosen(&["/system/a"]));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn without_a_registered_picker_the_system_is_asked() {
    assert_eq!(Asking::new(request(PickOp::Open), None, system_answers).poll(), Some(chosen(&["/system/a"])));
}
