use std::{
    fs,
    os::unix::fs::{symlink, PermissionsExt},
    path::Path,
};

use super::{check, open, path_for_root, there, NotRoots};
use crate::{
    testdir::TestDir,
    tools::platform::{Account, Os, Platform, RootIs},
};

/// A disk below a folder of the test. Its owner, the user that runs the test, stands for root.
fn disk(dir: &TestDir) -> Platform {
    let root_dir = dir.join("disk");
    for folder in ["usr/bin", "usr/local/bin", "home/ada/bin"] {
        fs::create_dir_all(root_dir.join(folder)).unwrap();
    }
    fs::write(root_dir.join("usr/bin/azdrive"), b"").unwrap();
    // the modes of a real disk, whatever the umask of the user is
    for path in ["", "usr", "usr/bin", "usr/bin/azdrive", "usr/local", "usr/local/bin", "home", "home/ada", "home/ada/bin"] {
        fs::set_permissions(root_dir.join(path), fs::Permissions::from_mode(0o755)).unwrap();
    }
    symlink("usr/bin", root_dir.join("bin")).unwrap();
    Platform { os: Os::Linux, root: RootIs::owner_of(&root_dir), account: Account::Root, root_dir, exe: Path::new("/usr/bin/azdrive").to_path_buf() }
}

fn chmod(platform: &Platform, path: &str, mode: u32) {
    fs::set_permissions(platform.physical(Path::new(path)), fs::Permissions::from_mode(mode)).unwrap();
}

#[test]
fn a_place_that_only_root_changes_is_taken_and_no_other() {
    let dir = TestDir::new("only-root");
    let platform = disk(&dir);
    for path in ["/usr/bin/azdrive", "/bin/azdrive", "/usr/local/bin", "/usr/bin/not-there", "/usr/bin/../bin/azdrive"] {
        check(&platform, Path::new(path), None).unwrap_or_else(|why| panic!("{path}: {why}"));
    }
    // everybody may put a file into the folder
    chmod(&platform, "/usr/local", 0o777);
    for path in ["/usr/local/bin", "/usr/local/bin/pg_dump", "/usr/local/not-there"] {
        let why = check(&platform, Path::new(path), None).unwrap_err();
        assert!(matches!(&why, NotRoots::Writable(at, _) if at == Path::new("/usr/local")), "{path}: {why}");
    }
    // the way over a link is judged where it leads
    symlink("/usr/local/bin", platform.physical(Path::new("/tools"))).unwrap();
    check(&platform, Path::new("/tools/pg_dump"), None).unwrap_err();
    // the program itself
    chmod(&platform, "/usr/bin/azdrive", 0o757);
    check(&platform, Path::new("/bin/azdrive"), None).unwrap_err();
}

/// ada makes a file tomorrow whose name stands in a job of today.
#[test]
fn a_name_that_is_not_there_is_no_place_for_a_program() {
    let dir = TestDir::new("only-root-missing");
    let platform = disk(&dir);
    let why = there(&platform, Path::new("/usr/bin/tomorrow"), None).unwrap_err();
    assert!(matches!(&why, NotRoots::Missing(at) if at == Path::new("/usr/bin/tomorrow")), "{why}");
    assert_eq!(there(&platform, Path::new("/bin/azdrive"), None).unwrap(), Path::new("/usr/bin/azdrive"), "with its links followed");
    open(&platform, Path::new("/bin/azdrive"), None).unwrap();
    chmod(&platform, "/usr/bin/azdrive", 0o666);
    open(&platform, Path::new("/bin/azdrive"), None).unwrap_err();
}

/// The files of this disk belong to one user. For a root with another number they are the files of a stranger.
#[test]
fn a_program_of_a_user_is_taken_for_a_job_of_that_user_only() {
    let dir = TestDir::new("only-root-owner");
    let mut platform = disk(&dir);
    let ada = platform.root.uid;
    platform.root = RootIs { uid: ada + 1, group: None };
    let exe = Path::new("/home/ada/bin/azdrive");
    let why = check(&platform, exe, None).unwrap_err();
    assert!(matches!(&why, NotRoots::Owner(_, owner) if owner.number == ada), "{why}");
    // the refusal says whose it is and what to do
    fs::create_dir_all(platform.physical(Path::new("/etc"))).unwrap();
    fs::write(platform.physical(Path::new("/etc/passwd")), format!("root:x:0:0::/root:/bin/sh\nada:x:{ada}:{ada}::/home/ada:/bin/sh\n")).unwrap();
    let why = check(&platform, exe, None).unwrap_err();
    assert!(why.to_string().contains("belongs to ada"), "{why}");
    assert!(why.way_out().contains("--run-as ada") && why.way_out().contains("belongs to root"), "{}", why.way_out());
    check(&platform, exe, Some(ada)).unwrap();
    check(&platform, exe, Some(ada + 2)).unwrap_err();
}

#[test]
fn a_folder_of_the_path_that_others_write_into_is_left_out_and_named() {
    let dir = TestDir::new("only-root-path");
    let platform = disk(&dir);
    chmod(&platform, "/home/ada/bin", 0o777);
    let kept = path_for_root(&platform, Some("/home/ada/bin:/usr/local/bin:.:/usr/bin"), None);
    assert_eq!(kept.path_var.as_deref(), Some("/usr/local/bin:/usr/bin"));
    assert_eq!(kept.left_out.len(), 1);
    assert_eq!(kept.left_out[0].0, "/home/ada/bin");
    assert_eq!(path_for_root(&platform, Some("/home/ada/bin"), None).path_var, None);
    assert_eq!(path_for_root(&platform, None, None).path_var, None);
}
