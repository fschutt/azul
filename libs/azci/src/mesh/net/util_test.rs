use super::*;

#[test]
fn hex_round_trips_and_is_capped() {
    assert_eq!(hex(&[0, 255, 16]), "00ff10");
    assert_eq!(unhex("00ff10", 3).unwrap(), vec![0, 255, 16]);
    assert!(unhex("00ff10", 2).is_err(), "over the cap of bytes");
    assert!(unhex("zz", 4).is_err(), "not hex");
    assert!(unhex32("00").is_err(), "not 32 bytes");
    assert_eq!(unhex32(&"ab".repeat(32)).unwrap(), [0xab; 32]);
}

#[test]
fn only_plain_relative_paths_pass() {
    assert!(plain_relative("src/main.rs"));
    assert!(plain_relative("a"));
    for bad in ["", "/etc/passwd", "../x", "a/../b", "a//b", "./a", "a/./b", "a\0b"] {
        assert!(!plain_relative(bad), "{bad:?} must not pass");
    }
    assert!(!plain_relative(&"a/".repeat(crate::mesh::net::limits::MAX_PATH_BYTES)), "a path over the cap does not pass");
}

#[test]
fn a_private_file_is_whole_and_closed_to_others() {
    let dir = crate::mesh::net::scratch("util-private");
    let file = dir.join("deep").join("secret");
    write_private(&file, b"one").unwrap();
    write_private(&file, b"two").unwrap();
    assert_eq!(read_capped(&file, 16).unwrap(), b"two");
    assert!(read_capped(&file, 2).is_err(), "a file over the cap is an error, not a truncation");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    }
}

#[test]
fn threads_that_write_one_private_file_at_once_all_succeed_and_leave_one_whole_file() {
    let dir = crate::mesh::net::scratch("util-private-race");
    let file = dir.join("members.json");
    let writers: Vec<_> = (0..8u8)
        .map(|n| {
            let file = file.clone();
            std::thread::spawn(move || (0..60).try_for_each(|_| write_private(&file, &[b'a' + n; 4096])))
        })
        .collect();
    for writer in writers {
        writer.join().unwrap().unwrap();
    }
    let kept = read_capped(&file, 8192).unwrap();
    assert_eq!(kept.len(), 4096);
    assert!(kept.iter().all(|byte| *byte == kept[0]), "the file is one write, not a mix");
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1, "no part is left behind");
}

#[test]
fn the_home_is_the_variable_or_below_the_user() {
    let home = Home::at(std::path::PathBuf::from("/x"));
    assert_eq!(home.key_file(), std::path::PathBuf::from("/x/node.key"));
    assert_eq!(home.members_file(), std::path::PathBuf::from("/x/members.json"));
    assert_eq!(home.requests_dir(), std::path::PathBuf::from("/x/requests"));
}
