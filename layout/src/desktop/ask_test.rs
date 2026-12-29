//! Who is asked for a file, and what the app gets.

use super::*;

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

#[test]
fn a_registered_picker_without_an_answer_hands_the_request_to_the_system() {
    let gone = PendingPick::answered(PickAnswer::Unusable("ended early".to_string()));
    let mut asking = Asking::new(request(PickOp::Open), Some(gone), system_answers);
    assert_eq!(asking.poll(), Some(chosen(&["/system/a"])));
}

#[test]
fn a_cancel_in_the_registered_picker_is_final() {
    let cancelled = PendingPick::answered(PickAnswer::Cancelled);
    let mut asking = Asking::new(request(PickOp::Open), Some(cancelled), system_answers);
    assert_eq!(asking.poll(), Some(DialogAnswer::Cancelled));
}

#[test]
fn without_a_registered_picker_the_system_is_asked() {
    assert_eq!(Asking::new(request(PickOp::Open), None, system_answers).poll(), Some(chosen(&["/system/a"])));
}
