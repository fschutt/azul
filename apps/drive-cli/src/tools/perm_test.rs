//! What the access list of Windows means here. The list itself is read by libs/beneath; the decision is the same on every system, so it is tested on all.

use azul_storage::beneath::win::Others;

use super::*;

const USERS: &str = "S-1-5-32-545";
const COLLEAGUE: &str = "S-1-5-21-1-2-3-1007";

fn these(sid: &str) -> Others {
    Others::These(vec![sid.to_string()])
}

#[test]
fn a_file_that_others_can_read_is_refused() {
    let key = Path::new(r"C:\keys\backup.key");
    let judged = |others| judged_file(key, Right::ReadOrChange, Ok(others), "it holds the secret key");
    assert!(judged(Others::Nobody).is_ok());
    for others in [these(USERS), these(COLLEAGUE), Others::Everybody] {
        let failure = judged(others.clone()).unwrap_err();
        assert_eq!((failure.exit, failure.code.as_str()), (78, "file-too-open"), "{others:?}");
        assert!(failure.message.contains("it holds the secret key"), "{}", failure.message);
    }
}

/// "I could not look" is not "nobody else can read it".
#[test]
fn a_list_that_cannot_be_read_is_no_yes() {
    let of = |kind: std::io::ErrorKind| judged_file(Path::new("key"), Right::ReadOrChange, Err(kind.into()), "x");
    assert_eq!(of(std::io::ErrorKind::PermissionDenied).unwrap_err().exit, 74);
    assert!(of(std::io::ErrorKind::NotFound).is_ok(), "who reads it next says that it is not there");
    let folder = judged_folder(Path::new("keys"), 0o600, Err(std::io::ErrorKind::PermissionDenied.into()));
    assert_eq!(folder.unwrap_err().exit, 74);
}

/// Example: the folder of the numbers for a monitoring program may be open to the user of that program, whom a person has named.
#[test]
fn a_folder_for_a_secret_is_open_to_nobody_and_one_for_a_public_file_not_to_everybody() {
    let judged = |mode, others| judged_folder(Path::new("made"), mode, Ok(others)).map_err(|failure| failure.code);
    assert_eq!(judged(0o644, these(COLLEAGUE)), Ok(()));
    assert_eq!(judged(0o600, Others::Nobody), Ok(()));
    for (mode, others) in [(0o600, these(COLLEAGUE)), (0o644, these(USERS)), (0o644, Others::Everybody)] {
        assert_eq!(judged(mode, others), Err(String::from("dir-too-open")));
    }
}

/// The real list: what `write_file` made is for this user alone, and the same file with every user in its list is refused.
#[cfg(windows)]
#[test]
fn what_is_made_here_passes_and_what_everybody_can_read_does_not() {
    let room = azul_storage::testing::TempDir::new("perm-windows");
    let key = room.path().join("made").join("key");
    write_file(&key, b"secret", 0o600, false).unwrap();
    check_private(&key, "it holds the secret key").unwrap();
    check_not_writable(&key, "it holds the secret key").unwrap();
    let mut icacls = std::process::Command::new(r"C:\Windows\System32\icacls.exe");
    assert!(icacls.arg(&key).args(["/grant", "*S-1-1-0:R"]).output().unwrap().status.success());
    assert_eq!(check_private(&key, "it holds the secret key").unwrap_err().code, "file-too-open");
    check_not_writable(&key, "everybody may only read it").unwrap();
}
