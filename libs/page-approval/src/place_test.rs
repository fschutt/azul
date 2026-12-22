use azul_storage::{ctl::Quiet, testing::TempDir, LocalDrive};

use super::*;

#[test]
fn a_drive_without_the_folder_has_no_admins_and_no_requests() {
    let dir = TempDir::new("page-approval-place");
    let drive = LocalDrive::new(dir.path());
    assert!(admins(&drive, 1).unwrap().is_empty());
    assert_eq!(numbers(&drive).unwrap(), (Vec::new(), false));
    assert_eq!(read_text(&drive, &key(&[1; 16], Part::Request)).unwrap(), None);
}

#[test]
fn a_long_text_is_refused_and_a_strange_folder_is_no_request() {
    let dir = TempDir::new("page-approval-place");
    let drive = LocalDrive::new(dir.path());
    put_text(&drive, &[1; 16], Part::Request, &"x".repeat(MAX_TEXT_BYTES + 1)).unwrap();
    assert_eq!(read_text(&drive, &key(&[1; 16], Part::Request)).unwrap_err().code, "malformed");
    drive.put(&format!("{}not-a-number/request.txt", requests()), b"x").unwrap();
    assert_eq!(numbers(&drive).unwrap().0, [[1; 16]]);
}

#[test]
fn a_put_that_fails_leaves_no_request() {
    let dir = TempDir::new("page-approval-place");
    let drive = LocalDrive::new(dir.path().join("drive"));
    let refused = put_request(&drive, &[1; 16], "text", &dir.path().join("missing.sdt"), None, &Quiet).unwrap_err();
    assert_eq!(refused.code, "drive");
    assert_eq!(read_text(&drive, &key(&[1; 16], Part::Request)).unwrap(), None);
}

#[cfg(unix)]
#[test]
fn the_private_files_are_read_by_this_user_only() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new("page-approval-place");
    let path = dir.path().join("own").join("list.json");
    replace_private(&path, "one").unwrap();
    replace_private(&path, "two").unwrap();
    assert_eq!(read_private(&path, 10).unwrap().as_deref(), Some("two"));
    assert!(read_private(&path, 2).is_err());
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!((mode(&path), mode(path.parent().unwrap())), (0o600, 0o700));
}
