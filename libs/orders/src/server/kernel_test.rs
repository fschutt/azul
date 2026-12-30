use std::fs;

use azul_testroom::Room;

use super::*;

#[test]
fn nobody_works_as_root_by_mistake() {
    assert_eq!(as_account(Account { user: 0, group: 0 }, || 1), Read::NotKnown(Why::Refused));
}

/// A test asks no DNS, so only what comes before it is looked at here.
#[test]
fn a_name_that_the_system_cannot_take_is_not_known() {
    assert_eq!(addresses_of("one\0two.example"), Read::NotKnown(Why::Unreadable));
}

/// As root the kernel lets the thread become the other user. As anybody else it refuses, and then nothing is done.
#[test]
fn work_for_an_account_has_the_rights_of_that_account_or_is_not_done() {
    let other = Account { user: 54_321, group: 54_322 };
    let room = Room::new("kernel-as-account");
    let of_root = room.join("of-root");
    fs::write(&of_root, "a secret of root").unwrap();
    fs::set_permissions(&of_root, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
    // SAFETY: the call reads one number of this thread.
    let user_of_the_thread = || unsafe { libc::syscall(libc::SYS_geteuid) };
    let before = user_of_the_thread();
    let ran = as_account(other, || (user_of_the_thread(), fs::read(&of_root).map_err(|error| error.kind())));
    if user() == 0 {
        assert_eq!(ran, Read::Known((54_321, Err(io::ErrorKind::PermissionDenied))));
    } else {
        assert_eq!(ran, Read::NotKnown(Why::Refused));
    }
    // the other threads are who they were
    assert_eq!(user_of_the_thread(), before);
}
