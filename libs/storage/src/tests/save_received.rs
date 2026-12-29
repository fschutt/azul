use super::{is_marked, macos_value_by, save_received, supported};
use crate::{file_name::FileName, testing::TempDir};

#[test]
fn a_file_that_somebody_sent_is_saved_with_the_mark() {
    let folder = TempDir::new("received");
    let place = folder
        .path()
        .join(FileName::received("../invoice.pdf.exe", "file"));
    save_received(&place, b"MZ", "AzMail").unwrap();
    assert_eq!(std::fs::read(&place).unwrap(), b"MZ");
    assert_eq!(is_marked(&place), supported());
}

#[test]
fn a_file_that_was_there_gets_the_new_content_and_the_mark() {
    let folder = TempDir::new("received-over");
    let place = folder.path().join("plan.txt");
    std::fs::write(&place, b"a longer text of the person's own").unwrap();
    save_received(&place, b"short", "AzChat").unwrap();
    assert_eq!(std::fs::read(&place).unwrap(), b"short");
    assert_eq!(is_marked(&place), supported());
}

#[cfg(unix)]
#[test]
fn the_mark_goes_on_the_file_behind_a_link() {
    let folder = TempDir::new("received-link");
    let (file, link) = (folder.path().join("tool.sh"), folder.path().join("link"));
    std::fs::write(&file, b"").unwrap();
    std::os::unix::fs::symlink(&file, &link).unwrap();
    save_received(&link, b"#!/bin/sh", "AzMail").unwrap();
    assert_eq!(std::fs::read(&file).unwrap(), b"#!/bin/sh");
    assert_eq!(is_marked(&file), supported());
}

#[test]
fn a_folder_that_is_gone_is_an_error() {
    let folder = TempDir::new("received-gone");
    assert!(save_received(&folder.path().join("gone").join("a.pdf"), b"x", "AzMail").is_err());
}

#[test]
fn the_mark_names_the_program_that_saved_the_file() {
    assert_eq!(
        macos_value_by("AzMail", 0x68fa_0000, "ev"),
        "0081;68fa0000;AzMail;ev"
    );
}
