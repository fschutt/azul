use super::*;

use std::path::PathBuf;

const DRIVE: &str = "/home/ada/AzDrive";

#[test]
fn a_file_inside_the_drive_folder_is_shared_by_its_link_whatever_its_size() {
    let dir = PathBuf::from(DRIVE);
    let small = Path::new("/home/ada/AzDrive/plans/q3.pdf");
    assert_eq!(plan(small, 10, Some(&dir)), Plan::Link(String::from("plans/q3.pdf")));
    assert_eq!(plan(small, 900_000_000, Some(&dir)), Plan::Link(String::from("plans/q3.pdf")));
}

#[test]
fn a_file_outside_goes_inside_the_message_when_it_fits_and_is_refused_when_it_does_not() {
    let dir = PathBuf::from(DRIVE);
    let outside = Path::new("/home/ada/Downloads/photo.png");
    assert_eq!(plan(outside, 1_000, Some(&dir)), Plan::Inline);
    assert_eq!(plan(outside, 1_000, None), Plan::Inline);
    assert_eq!(plan(outside, (limits::MAX_INLINE_BYTES as u64) + 1, Some(&dir)), Plan::TooBig);
    assert_eq!(plan(outside, (limits::MAX_INLINE_BYTES as u64) + 1, None), Plan::TooBig);
}

#[test]
fn the_folder_itself_a_sibling_with_the_same_prefix_and_a_parent_part_are_no_places_in_the_drive() {
    let dir = Path::new(DRIVE);
    assert_eq!(key_in(dir, Path::new(DRIVE)), None, "the folder itself");
    assert_eq!(key_in(dir, Path::new("/home/ada/AzDrive-old/a.txt")), None, "a folder whose name starts the same");
    assert_eq!(key_in(dir, Path::new("/home/ada/AzDrive/../secret.txt")), None);
    assert_eq!(key_in(dir, Path::new("/home/ada/AzDrive/a/b/c.txt")), Some(String::from("a/b/c.txt")));
}

#[test]
fn a_link_attachment_names_the_last_part_and_holds_no_bytes() {
    let a = link_attachment("plans/q3.pdf", 2_048);
    assert_eq!((a.name.as_str(), a.link.as_str(), a.size), ("q3.pdf", "plans/q3.pdf", 2_048));
    assert!(a.data.is_empty());
    assert_eq!(link_attachment("flat.txt", 1).name, "flat.txt");
}

#[test]
fn a_received_file_is_saved_under_a_plain_name_whatever_the_sender_called_it() {
    assert_eq!(save_name("report.pdf"), "report.pdf");
    assert_eq!(save_name("../../.ssh/authorized_keys"), "authorized_keys");
    assert_eq!(save_name("C:\\Users\\ada\\plan?.txt"), "plan_.txt");
    assert_eq!(save_name(".bashrc"), "bashrc");
    assert_eq!(save_name(" / "), "file");
}
