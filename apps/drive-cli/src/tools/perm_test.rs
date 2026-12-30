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
    let of = |kind: std::io::ErrorKind| judged_file(Path::new("no-such-key"), Right::ReadOrChange, Err(kind.into()), "x");
    assert_eq!(of(std::io::ErrorKind::PermissionDenied).unwrap_err().exit, 74);
    assert!(of(std::io::ErrorKind::NotFound).is_ok(), "who reads it next says that it is not there");
    let folder = judged_folder(Path::new("keys"), 0o600, Err(std::io::ErrorKind::PermissionDenied.into()));
    assert_eq!(folder.unwrap_err().exit, 74);
}

/// Example: a relative name in a folder so deep that both together are longer than Windows takes without help. The question for the access list
/// finds nothing then, and the reading right after it finds the file.
#[test]
fn a_file_that_only_the_question_for_its_list_does_not_find_is_no_yes() {
    let room = azul_storage::testing::TempDir::new("perm-there");
    let key = room.path().join("key");
    fs::write(&key, b"secret").unwrap();
    let judged = judged_file(&key, Right::ReadOrChange, Err(std::io::ErrorKind::NotFound.into()), "it holds the secret key");
    assert_eq!(judged.unwrap_err().exit, 74);
}

/// On a USB stick there is no list to set, and the message must not send a person to a command that cannot work.
#[test]
fn the_message_names_a_way_that_works() {
    let said = |others| judged_file(Path::new("key"), Right::ReadOrChange, Ok(others), "x").unwrap_err().message;
    assert!(said(these(USERS)).contains("icacls") && said(these(USERS)).contains("\"*S-1-5-18:F\""), "a job of the system still reads it");
    assert!(said(these(USERS)).contains("/reset"), "what somebody was given by hand goes too");
    assert!(!said(Others::Everybody).contains("icacls") && said(Others::Everybody).contains("Copy it"));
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

/// Whoever can put a key of his own in the place of the public key reads every backup from then on.
#[cfg(unix)]
#[test]
fn a_public_key_that_others_can_change_is_refused_before_it_is_read() {
    use std::os::unix::fs::PermissionsExt;
    let room = azul_storage::testing::TempDir::new("perm-recipient");
    let key = room.path().join("backup.pub");
    fs::write(&key, b"no key at all").unwrap();
    for (mode, code) in [(0o666, "file-too-open"), (0o664, "file-too-open"), (0o644, "drop-file-bad:json")] {
        fs::set_permissions(&key, fs::Permissions::from_mode(mode)).unwrap();
        let failure = crate::tools::keys::load_recipient(&key).map(|_| ()).unwrap_err();
        assert_eq!((failure.exit, failure.code.as_str()), (78, code), "mode {mode:03o}");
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
