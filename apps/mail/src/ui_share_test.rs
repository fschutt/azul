//! What is handed to the share sheet: the names, the sizes, the staged place, what the status bar says.

use super::*;

/// A message with one attachment, `note.txt` ("hello").
const WITH_ATTACHMENT: &[u8] = b"From: a@example.org\r\nTo: b@example.org\r\nSubject: Report\r\n\
MIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"b\"\r\n\r\n\
--b\r\nContent-Type: text/plain\r\n\r\nSee the note.\r\n\
--b\r\nContent-Type: text/plain; name=\"note.txt\"\r\nContent-Disposition: attachment; filename=\"note.txt\"\r\n\r\nhello\r\n--b--\r\n";

#[test]
fn a_message_is_an_eml_file_named_after_its_subject() {
    let offer = message_offer(b"Subject: Hi\r\n\r\nbody".to_vec(), "Hi: there/you").unwrap();
    assert_eq!(offer.name.as_str(), "Hi_ there_you.eml");
    assert_eq!(offer.mime, "message/rfc822");
    assert_eq!(offer.title, "Hi_ there_you");
    let nameless = message_offer(b"x".to_vec(), "").unwrap();
    assert_eq!(nameless.name.as_str(), "message.eml");
}

#[test]
fn nothing_and_too_much_are_refused() {
    assert_eq!(message_offer(Vec::new(), "s"), Err(Refusal::Nothing));
    assert_eq!(check_size(MAX_SHARED_BYTES), Ok(()));
    assert_eq!(check_size(MAX_SHARED_BYTES + 1), Err(Refusal::TooBig(MAX_SHARED_BYTES + 1)));
}

#[test]
fn an_attachment_is_the_file_it_is_with_its_own_name_and_type() {
    let offer = attachment_offer(WITH_ATTACHMENT, 0).unwrap();
    assert_eq!(offer.name.as_str(), "note.txt");
    assert_eq!(offer.mime, "text/plain");
    assert_eq!(offer.title, "note.txt");
    assert_eq!(offer.bytes, b"hello".to_vec());
}

#[test]
fn an_attachment_that_is_not_there_is_nothing() {
    assert_eq!(attachment_offer(WITH_ATTACHMENT, 1), Err(Refusal::Nothing));
    assert_eq!(attachment_offer(b"not a message", 0), Err(Refusal::Nothing));
}

#[test]
fn a_share_is_staged_under_the_data_root_by_the_uid_and_the_place_of_the_part() {
    let root = Path::new("/data");
    assert_eq!(staged_path(root, 7, None), Path::new("/data/staged-shares/7.eml"));
    assert_eq!(staged_path(root, 7, Some(2)), Path::new("/data/staged-shares/7-2.part"));
    assert_ne!(staged_path(root, 7, Some(1)), staged_path(root, 7, Some(2)));
}

/// Also when a file of an earlier share is still there with the rights that everybody has.
#[cfg(unix)]
#[test]
fn what_is_shared_lies_there_for_this_account_alone() {
    use azul_storage::testing::{mode_bits, TempDir};
    let root = TempDir::new("azmail-staged-share");
    let path = staged_path(root.path(), 7, Some(0));
    stage(&path, b"one").unwrap();
    assert_eq!(mode_bits(path.parent().unwrap()), 0o700);
    std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o644)).unwrap();
    stage(&path, b"two").unwrap();
    assert_eq!(mode_bits(&path), 0o600);
    assert_eq!(std::fs::read(&path).unwrap(), b"two");
}

#[test]
fn the_status_bar_says_nothing_where_the_sheet_is_up_and_the_reason_where_it_is_not() {
    let _words = crate::l10n::in_english();
    assert_eq!(notice_of(&Handed::Shown), "");
    let unsupported = notice_of(&Handed::Unsupported(String::from("no share sheet")));
    assert!(unsupported.starts_with("Sharing is not available here"), "{unsupported}");
    assert!(unsupported.contains("no share sheet"), "{unsupported}");
    assert!(notice_of(&Handed::Failed(String::from("boom"))).contains("boom"));
    assert!(notice_of(&Handed::Refused(String::from("too many"))).contains("too many"));
    assert_eq!(refusal_notice(&Refusal::Nothing), "Select an item to share first.");
    assert!(refusal_notice(&Refusal::TooBig(300 * 1024 * 1024)).contains("too big"));
}
