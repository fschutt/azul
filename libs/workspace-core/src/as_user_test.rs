use std::process::Command;

use azul_storage::testing::TempDir;

use super::AS_USER;

/// Runs `text` after the functions, as this very user (`ALL=0`) and with nobody to ask for more rights.
fn sh(home: &TempDir, text: &str) -> String {
    let bin = home.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    // a Mac has none
    std::fs::write(bin.join("timeout"), "#!/bin/sh\nif [ \"$1\" = -k ]; then shift 2; fi\nshift\nexec \"$@\"\n").unwrap();
    std::fs::set_permissions(bin.join("timeout"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let script = format!("set -eu\nSUDO=''\nALL=0\n{AS_USER}ME=$(id -un); N=$(id -u)\n{text}");
    let out = Command::new("sh").args(["-c", &script]).current_dir(home.path()).env("PATH", format!("{}:/usr/bin:/bin", bin.display())).env("H", home.path()).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap()
}

fn read(home: &TempDir, file: &str) -> String {
    sh(home, &format!("user_reads \"$ME\" \"$N\" \"$H/{file}\" \"$H/copy\"\necho \"$ANSWER\"\ncat \"$H/copy\"\n"))
}

#[test]
fn a_file_is_known_not_there_or_not_known() {
    let home = TempDir::new("as-user-read");
    let at = |name: &str| home.path().join(name);
    std::fs::write(at("whole"), "one\n\ntwo\n").unwrap();
    std::fs::write(at("no-end"), "one\nknown").unwrap();
    std::fs::write(at("empty"), "").unwrap();
    std::fs::create_dir(at("folder")).unwrap();
    std::os::unix::fs::symlink(at("nowhere"), at("lost")).unwrap();
    std::os::unix::fs::symlink(at("whole"), at("link")).unwrap();
    assert_eq!(read(&home, "whole"), "known\none\n\ntwo\n");
    assert_eq!(read(&home, "no-end"), "known\none\nknown\n");
    assert_eq!(read(&home, "link"), "known\none\n\ntwo\n");
    assert_eq!(read(&home, "empty"), "known\n");
    assert_eq!(read(&home, "none/at/all"), "not-there\n");
    assert_eq!(read(&home, "folder"), "not-there\n", "sshd reads no folder");
    assert_eq!(read(&home, "lost"), "not-known\n", "it can lead somewhere tomorrow");
    assert_eq!(read(&home, "lost/further"), "not-known\n");
}

#[test]
fn a_file_that_is_too_long_is_not_known() {
    let home = TempDir::new("as-user-long");
    std::fs::write(home.path().join("long"), "x\n".repeat(3 * 1024 * 1024)).unwrap();
    assert_eq!(read(&home, "long"), "not-known\n");
}

#[test]
fn a_file_is_changed_whole_and_keeps_its_mode() {
    use std::os::unix::fs::PermissionsExt;
    let home = TempDir::new("as-user-write");
    let file = home.path().join("file");
    std::fs::write(&file, "old\n").unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o440)).unwrap();
    std::fs::write(home.path().join("new"), "new\n").unwrap();
    sh(&home, "user_writes \"$ME\" \"$N\" \"$H/file\" \"$H/new\"\n");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "new\n");
    assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o440);
    assert_eq!(std::fs::read_dir(home.path()).unwrap().filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().contains("azlin-")).count(), 0);
    assert_eq!(sh(&home, "if user_writes \"$ME\" \"$N\" \"$H/none\" \"$H/new\"; then echo done; else echo refused; fi\n"), "refused\n");
}

#[test]
fn another_user_is_refused_without_the_rights_for_it() {
    let home = TempDir::new("as-user-other");
    assert_eq!(sh(&home, "if as_user somebody-else true; then echo ran; else echo \"$?\"; fi\n"), "97\n");
}

#[test]
#[cfg(target_os = "linux")]
fn only_what_is_of_root_all_the_way_down_is_touched_as_root() {
    let home = TempDir::new("as-user-root");
    std::fs::write(home.path().join("file"), "").unwrap();
    std::os::unix::fs::symlink("/etc/passwd", home.path().join("link")).unwrap();
    let ask = |path: &str, kinds: &str| sh(&home, &format!("if only_root \"{path}\" {kinds}; then echo yes; else echo no; fi\n"));
    assert_eq!(ask("/etc/passwd", "files"), "yes\n");
    assert_eq!(ask("/etc/not-there-at-all/file", "files"), "yes\n", "only root can make it");
    assert_eq!(ask("$H/file", "files"), "no\n");
    assert_eq!(ask("$H/not-there", "files"), "no\n");
    assert_eq!(ask("$H/link", "links"), "no\n", "a link that somebody else made");
    assert_eq!(ask("/tmp/not-there", "files"), "no\n", "everybody can write there");
    assert_eq!(ask("etc/passwd", "files"), "no\n");
}
