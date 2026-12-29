//! Folders and files that only this user opens.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;

use super::*;
use crate::scratch::Scratch;
use crate::job::{Spec, Store};

fn folder(name: &str) -> Scratch {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-private-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    Scratch::new(folder)
}

fn mode_of(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o7777
}

fn set_mode(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

#[test]
fn a_new_store_folder_has_mode_0700_and_so_have_the_folders_made_above_it() {
    let held = folder("new");
    let root = held.join("above/store");
    open_root(&root).unwrap();
    assert_eq!(mode_of(&root), 0o700);
    assert_eq!(mode_of(root.parent().unwrap()), 0o700);
}

#[test]
fn a_folder_that_others_can_read_keeps_its_mode_and_its_files() {
    let root = folder("readable");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("kept"), "text").unwrap();
    set_mode(&root, 0o755);
    open_root(&root).unwrap();
    assert_eq!(mode_of(&root), 0o755, "the mode of a folder that is checked stays as it is");
    assert_eq!(fs::read_to_string(root.join("kept")).unwrap(), "text");
}

#[test]
fn a_folder_that_others_can_write_in_is_refused_with_its_name_and_mode() {
    for mode in [0o777, 0o775, 0o757, 0o722] {
        let root = folder(&format!("writable{mode:o}"));
        fs::create_dir_all(&root).unwrap();
        set_mode(&root, mode);
        let why = open_root(&root).unwrap_err();
        assert!(why.starts_with(&format!("{}: the folder has mode {mode:04o}", root.display())), "{why}");
        assert!(why.ends_with(&format!("chmod 700 {}", root.display())), "{why}");
        assert_eq!(mode_of(&root), mode, "a refused folder is left as it is");
    }
}

#[test]
fn a_file_is_made_with_mode_0600_and_an_existing_file_keeps_its_mode() {
    let root = folder("files");
    fs::create_dir_all(&root).unwrap();
    write(&root.join("written"), "a").unwrap();
    create(&root.join("created")).unwrap();
    append(&root.join("appended")).unwrap();
    for name in ["written", "created", "appended"] {
        assert_eq!(mode_of(&root.join(name)), 0o600, "{name}");
    }
    fs::write(root.join("old"), "x").unwrap();
    set_mode(&root.join("old"), 0o640);
    write(&root.join("old"), "y").unwrap();
    assert_eq!(mode_of(&root.join("old")), 0o640);
    assert_eq!(fs::read_to_string(root.join("old")).unwrap(), "y");
}

#[test]
fn a_job_of_a_new_store_is_made_with_mode_0700_for_the_folders_and_0600_for_the_files() {
    let root = folder("job");
    let store = Store::open_at(root.clone()).unwrap();
    assert_eq!(mode_of(&root), 0o700);
    let job = store.create(&Spec::default()).unwrap();
    assert_eq!(mode_of(&root.join("jobs")), 0o700);
    for name in ["spec", "queued", "made", "log", "state"] {
        assert_eq!(mode_of(&job.dir.join(name)), 0o600, "{name}");
    }
    assert_eq!(mode_of(&job.log_path()), 0o600);
}

#[test]
fn a_store_with_mode_0777_gives_a_named_refusal() {
    let root = folder("refusal");
    fs::create_dir_all(&root).unwrap();
    set_mode(&root, 0o777);
    let why = Store::open_at(root.clone()).unwrap_err();
    assert!(why.contains(&root.display().to_string()) && why.contains("mode 0777"), "{why}");
}

#[test]
fn every_refusal_is_one_line_with_its_own_chmod_command() {
    let (first, second, fine) = (folder("lines-a"), folder("lines-b"), folder("lines-c"));
    for (path, mode) in [(&first, 0o775), (&second, 0o777), (&fine, 0o700)] {
        fs::create_dir_all(path).unwrap();
        set_mode(path, mode);
    }
    for told in [open_all(&[&first, &fine, &second], &[]).unwrap_err(), check_all(&[&first, &fine, &second], &[]).unwrap_err()] {
        println!("{told}");
        let lines: Vec<&str> = told.lines().collect();
        assert_eq!(lines.len(), 2, "{told}");
        assert!(lines[0].starts_with(&first.display().to_string()) && lines[0].ends_with(&format!("chmod 700 {}", first.display())), "{told}");
        assert!(lines[1].starts_with(&second.display().to_string()) && lines[1].ends_with(&format!("chmod 700 {}", second.display())), "{told}");
    }
    assert!(open_all(&[&fine], &[]).is_ok());
}

#[test]
fn a_check_leaves_every_folder_as_it_is_and_a_missing_folder_passes_it() {
    let missing = folder("missing");
    check_root(&missing).unwrap();
    check_all(&[&missing], &[&missing]).unwrap();
    assert!(!missing.exists(), "a check leaves a missing folder missing");
    let readable = folder("check-readable");
    fs::create_dir_all(&readable).unwrap();
    set_mode(&readable, 0o755);
    check_root(&readable).unwrap();
    assert_eq!(mode_of(&readable), 0o755);
}

#[test]
fn a_link_where_the_folder_belongs_is_refused_by_its_name() {
    let real = folder("link-real");
    fs::create_dir_all(&real).unwrap();
    set_mode(&real, 0o700);
    let link = folder("link-name");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    for why in [check_root(&link).unwrap_err(), open_root(&link).unwrap_err()] {
        assert!(why.starts_with(&format!("{}: a link stands where the folder belongs", link.display())), "{why}");
        assert!(why.ends_with(&format!("; name the folder itself: {}", fs::canonicalize(&real).unwrap().display())), "{why}");
    }
    assert!(check_root(&real).is_ok());
    let file = folder("link-file");
    fs::write(&file, "a file").unwrap();
    assert!(check_root(&file).unwrap_err().starts_with(&file.display().to_string()));
}

#[test]
fn the_mode_that_is_read_is_the_mode_of_the_open_folder() {
    // a folder that is opened is the one that is judged, so a later change of the name leaves what was read as it was
    let root = folder("handle");
    fs::create_dir_all(&root).unwrap();
    set_mode(&root, 0o770);
    let why = check_root(&root).unwrap_err();
    assert!(why.contains("mode 0770"), "{why}");
    set_mode(&root, 0o700);
    assert!(check_root(&root).is_ok());
}

#[test]
fn files_and_folders_are_made_with_0600_and_0700_whatever_the_umask_of_the_user_was() {
    let root = folder("umask");
    fs::create_dir_all(&root).unwrap();
    for original in [0o000, 0o077, 0o022, 0o002] {
        // SAFETY: umask sets the mask of this process; the old mask is put back below.
        let saved = unsafe { libc::umask(original) };
        let was = close_umask();
        assert_eq!(was, u32::from(original), "close_umask answers the mask the user had");
        let (file, dir, mine) = (root.join(format!("file{original:o}")), root.join(format!("dir{original:o}")), root.join(format!("mine{original:o}")));
        fs::write(&file, "plain std").unwrap();
        fs::create_dir(&dir).unwrap();
        write(&mine, "private").unwrap();
        // SAFETY: as above.
        unsafe { libc::umask(saved) };
        assert_eq!(mode_of(&file), 0o600, "umask {original:03o}: a file of std");
        assert_eq!(mode_of(&dir), 0o700, "umask {original:03o}: a folder of std");
        assert_eq!(mode_of(&mine), 0o600, "umask {original:03o}: a file of private");
    }
}

#[test]
fn the_umask_of_the_user_is_the_variable_of_an_azci_that_started_this_one_else_the_umask_the_process_had() {
    assert_eq!(user_umask(Some("027"), 0o077), 0o027);
    assert_eq!(user_umask(Some(" 022\n"), 0o077), 0o022);
    assert_eq!(user_umask(Some("1777"), 0o002), 0o002);
    assert_eq!(user_umask(Some("words"), 0o002), 0o002);
    assert_eq!(user_umask(None, 0o022), 0o022);
}

#[test]
fn a_program_that_does_the_work_of_the_user_gets_the_umask_of_the_user_back() {
    for (text, shows) in [("027", "0027"), ("000", "0000"), ("077", "0077")] {
        let mut command = std::process::Command::new("sh");
        command.arg("-c").arg("umask");
        like_the_user_from(&mut command, Some(text));
        let out = command.output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), shows, "the umask in the program for {text}");
    }
}

fn above_with(name: &str, mode: u32) -> Scratch {
    let above = folder(name);
    fs::create_dir_all(&above).unwrap();
    set_mode(&above, mode);
    above
}

#[test]
fn a_folder_above_that_group_or_others_can_write_in_is_refused_with_its_own_chmod_command() {
    for mode in [0o775, 0o777, 0o770, 0o757, 0o722, 0o720] {
        let above = above_with(&format!("above-bad{mode:o}"), mode);
        let why = check_above(&above).unwrap_err();
        println!("{why}");
        assert!(why.starts_with(&format!("{}: the folder above the folder of AzCI has mode {mode:04o}", above.display())), "{why}");
        assert!(why.ends_with(&format!("chmod go-w {}", above.display())), "{why}");
        assert_eq!(mode_of(&above), mode, "a refused folder is left as it is");
        assert_eq!(why.lines().count(), 1, "{why}");
    }
}

#[test]
fn a_folder_of_ones_own_is_new_and_lies_where_nobody_can_swap_it() {
    // the folders above count too, and those of a checkout can be open to a group
    let bed = Scratch::new(std::env::temp_dir().join(format!("azp-own-{}", std::process::id())));
    make_folder(&bed).unwrap();
    let above = bed.canonicalize().unwrap();
    let made = make_own_folder(&above, "net").unwrap();
    assert_eq!(mode_of(&made), 0o700);
    assert!(check_own(&made).is_ok());
    // somebody was faster, with a folder or with a link
    assert!(make_own_folder(&above, "net").is_err());
    std::os::unix::fs::symlink(&made, above.join("link")).unwrap();
    assert!(make_own_folder(&above, "link").is_err() && check_own(&above.join("link")).is_err());
    set_mode(&above, 0o770);
    assert!(make_own_folder(&above, "other").unwrap_err().contains("0770") && !above.join("other").exists());
    let judged = |owner, mode| swap_verdict(Path::new("/tmp"), owner, mode, 1000);
    assert!(judged(0, 0o1777).is_ok() && judged(0, 0o755).is_ok() && judged(1000, 0o700).is_ok() && judged(1000, 0o1777).is_ok());
    assert!(judged(1001, 0o700).unwrap_err().contains("1001") && judged(1001, 0o1777).is_err());
    assert!(judged(0, 0o777).is_err() && judged(1000, 0o775).is_err());
    // root trusts no folder of another account here
    assert!(swap_verdict(Path::new("/home/ada"), 1000, 0o700, 0).is_err());
}

#[test]
fn a_folder_above_that_only_the_user_writes_in_is_accepted_whoever_can_read_it() {
    for mode in [0o700, 0o750, 0o755, 0o711, 0o500] {
        let above = above_with(&format!("above-good{mode:o}"), mode);
        assert!(check_above(&above).is_ok(), "mode {mode:04o}");
        assert_eq!(mode_of(&above), mode, "a checked folder keeps its mode");
    }
}

#[test]
fn a_folder_above_with_the_sticky_bit_is_accepted_when_others_can_write_in_it() {
    for mode in [0o1777, 0o1775, 0o1770, 0o1755] {
        let above = above_with(&format!("above-sticky{mode:o}"), mode);
        assert!(check_above(&above).is_ok(), "mode {mode:04o}");
    }
    let plain = above_with("above-plain-777", 0o777);
    assert!(check_above(&plain).is_err(), "the same write bits on a folder that lacks the sticky bit are refused");
}

#[test]
fn a_folder_above_that_belongs_to_another_account_is_refused_with_its_owner_and_a_chown_command() {
    let above = Path::new("/users/me/.azlin");
    let why = above_verdict(above, 1001, 0o755, 1000).unwrap_err();
    assert!(why.starts_with("/users/me/.azlin: the folder above the folder of AzCI belongs to another account (user id 1001)"), "{why}");
    assert!(why.ends_with("sudo chown $(id -u) /users/me/.azlin"), "{why}");
    assert_eq!(why.lines().count(), 1, "{why}");
    // the owner and the mode are read together: the folder of the user with a bad mode names the mode, a sticky folder of another account is refused
    assert!(above_verdict(above, 1000, 0o775, 1000).unwrap_err().contains("mode 0775"));
    assert!(above_verdict(above, 1001, 0o1777, 1000).is_err());
    assert!(above_verdict(above, 1000, 0o1777, 1000).is_ok());
    assert!(above_verdict(above, 1000, 0o755, 1000).is_ok());
    assert!(above_verdict(above, 1001, 0o755, 0).is_ok(), "root runs in a folder of any owner");
}

#[test]
fn a_folder_above_of_the_real_owner_is_judged_by_the_user_that_runs_the_test() {
    let above = above_with("above-real-owner", 0o755);
    let owner = fs::metadata(&above).unwrap().uid();
    // SAFETY: geteuid reads the user id of this process and always succeeds.
    assert_eq!(owner, unsafe { libc::geteuid() });
    assert!(check_above(&above).is_ok());
}

#[test]
fn a_missing_folder_above_passes_and_a_link_to_a_folder_is_judged_by_the_folder_it_leads_to() {
    let missing = folder("above-missing");
    check_above(&missing).unwrap();
    assert!(!missing.exists(), "a check leaves a missing folder missing");
    let (good, bad) = (above_with("above-link-good", 0o755), above_with("above-link-bad", 0o775));
    let (to_good, to_bad) = (folder("above-link-to-good"), folder("above-link-to-bad"));
    std::os::unix::fs::symlink(&good, &to_good).unwrap();
    std::os::unix::fs::symlink(&bad, &to_bad).unwrap();
    assert!(check_above(&to_good).is_ok());
    assert!(check_above(&to_bad).unwrap_err().contains("mode 0775"));
    let file = folder("above-file");
    fs::write(&file, "a file").unwrap();
    assert!(check_above(&file).unwrap_err().starts_with(&file.display().to_string()));
}

#[test]
fn the_folder_above_is_told_together_with_the_folders_of_azci_each_with_its_own_command() {
    let (store, node) = (folder("together-store"), folder("together-node"));
    let (fine, above) = (folder("together-fine"), above_with("together-above", 0o775));
    for (path, mode) in [(&store, 0o777), (&node, 0o700), (&fine, 0o700)] {
        fs::create_dir_all(path).unwrap();
        set_mode(path, mode);
    }
    for told in [open_all(&[&store, &node], &[&above]).unwrap_err(), check_all(&[&store, &node], &[&above]).unwrap_err()] {
        println!("{told}");
        let lines: Vec<&str> = told.lines().collect();
        assert_eq!(lines.len(), 2, "{told}");
        assert!(lines[0].ends_with(&format!("chmod 700 {}", store.display())), "{told}");
        assert!(lines[1].ends_with(&format!("chmod go-w {}", above.display())), "{told}");
    }
    assert!(open_all(&[&fine], &[&above]).is_err(), "the folder above is refused when the folders of azci are fine");
    set_mode(&above, 0o755);
    assert!(open_all(&[&fine], &[&above]).is_ok());
    assert!(check_all(&[&fine], &[&above]).is_ok());
}

#[test]
fn a_list_file_with_a_bit_of_group_or_others_is_refused_with_its_chmod_line() {
    let base = folder("list-mode");
    fs::create_dir_all(&base).unwrap();
    let file = base.join("native-allow");
    fs::write(&file, "linux qemu-img /usr/bin/qemu-img 1 2 3\n").unwrap();
    for (mode, ok) in [(0o600, true), (0o400, true), (0o660, false), (0o640, false), (0o606, false), (0o644, false), (0o700, false), (0o4600, false)] {
        set_mode(&file, mode);
        let found = open_checked(&file);
        assert_eq!(found.is_ok(), ok, "{mode:o}");
        if !ok {
            let told = found.unwrap_err();
            assert!(told.starts_with(&format!("{}: the file has mode {mode:04o}", file.display())), "{told}");
            assert!(told.ends_with(&format!("chmod 600 {}", file.display())), "{told}");
            assert_eq!(check_file(&file).unwrap_err(), told);
        }
    }
}

#[test]
fn a_list_file_is_read_from_the_handle_that_was_checked_and_a_missing_one_passes() {
    let base = folder("list-handle");
    fs::create_dir_all(&base).unwrap();
    let file = base.join("native-allow");
    assert!(open_checked(&file).unwrap().is_none());
    assert!(check_file(&file).is_ok());
    write(&file, "text of the list").unwrap();
    assert_eq!(mode_of(&file), 0o600);
    let mut handle = open_checked(&file).unwrap().expect("the file is there");
    // after a changed mode and a new file in its place the open handle keeps reading the old file
    set_mode(&file, 0o666);
    fs::remove_file(&file).unwrap();
    fs::write(&file, "another text").unwrap();
    let mut text = String::new();
    std::io::Read::read_to_string(&mut handle, &mut text).unwrap();
    assert_eq!(text, "text of the list");
}

#[test]
fn a_pipe_in_place_of_the_list_is_refused_at_once() {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let base = folder("list-pipe");
    fs::create_dir_all(&base).unwrap();
    let pipe = base.join("native-allow");
    let name = CString::new(pipe.as_os_str().as_bytes()).unwrap();
    // SAFETY: the name ends with a zero; the call makes one file.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    let (done, answer) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = done.send(open_checked(&pipe).map(|_| ()));
    });
    let found = answer.recv_timeout(std::time::Duration::from_secs(10)).expect("the open returned");
    assert!(found.unwrap_err().contains("not a regular file"));
}

#[test]
fn a_link_a_folder_or_a_file_of_another_account_stands_in_place_of_the_list_and_is_refused() {
    let base = folder("list-kinds");
    fs::create_dir_all(&base).unwrap();
    let target = base.join("target");
    write(&target, "x").unwrap();
    let link = base.join("link");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    assert!(open_checked(&link).unwrap_err().contains("a link stands where the file belongs"));
    let dir = base.join("dir");
    fs::create_dir(&dir).unwrap();
    assert!(open_checked(&dir).unwrap_err().contains("not a regular file"));
    let path = Path::new("/x/native-allow");
    assert!(file_verdict(path, true, 1000, 0o600, 1000).is_ok());
    assert!(file_verdict(path, true, 0, 0o600, 1000).unwrap_err().contains("belongs to another account (user id 0)"));
    assert!(file_verdict(path, true, 1001, 0o600, 1000).unwrap_err().ends_with("sudo chown $(id -u) /x/native-allow"));
    assert!(file_verdict(path, false, 1000, 0o600, 1000).unwrap_err().contains("not a regular file"));
    assert!(file_verdict(path, true, 1000, 0o600 | 0o020, 1000).unwrap_err().ends_with("chmod 600 /x/native-allow"));
}

#[test]
fn the_files_of_the_native_lane_are_told_together_each_with_its_own_command() {
    let base = folder("list-together");
    fs::create_dir_all(&base).unwrap();
    let (list, audit, old) = (base.join("native-allow"), base.join("native-audit"), base.join("native-audit.1"));
    write(&list, "").unwrap();
    write(&audit, "").unwrap();
    assert!(check_files(&[list.clone(), audit.clone(), old.clone()]).is_ok());
    set_mode(&list, 0o664);
    set_mode(&audit, 0o666);
    let told = check_files(&[list.clone(), audit.clone(), old]).unwrap_err();
    let lines: Vec<&str> = told.lines().collect();
    assert_eq!(lines.len(), 2, "{told}");
    assert!(lines[0].ends_with(&format!("chmod 600 {}", list.display())), "{told}");
    assert!(lines[1].ends_with(&format!("chmod 600 {}", audit.display())), "{told}");
}

/// The variable that tells the child of the umask test the folder it works in.
const UMASK_CHILD_FOLDER: &str = "AZCI_TEST_UMASK_002_FOLDER";
/// The name of the test that the child runs.
const UMASK_TEST: &str = "private::tests::the_store_the_node_folder_the_list_and_the_audit_file_are_private_when_the_umask_is_002";

/// What the child does with the umask 002 that a user of Ubuntu or Linux Mint has: azci makes its folders and files itself, and the checks of
/// the start accept every one of them.
fn made_under_umask_002(base: &Path) {
    // a plain folder shows the umask of this process: the group can write in it
    let plain = base.join("plain");
    fs::create_dir(&plain).unwrap();
    assert_ne!(mode_of(&plain) & 0o020, 0, "the umask of the child is 002, so a plain folder is open to the group");
    // the store, with the folder above it that is missing
    let store = Store::open_at(base.join("up/store")).unwrap();
    assert_eq!(mode_of(&store.root), 0o700);
    assert_eq!(mode_of(&base.join("up")), 0o700);
    check_above(&base.join("up")).unwrap();
    // the node folder
    open_root(&base.join("node")).unwrap();
    assert_eq!(mode_of(&base.join("node")), 0o700);
    // the list of native programs and the audit file
    crate::native_linux::write(&store.root, &crate::native_linux::List::default()).unwrap();
    let files = crate::native_linux::files_of(&store.root);
    drop(append(&files[1]).unwrap());
    assert_eq!(mode_of(&files[0]), 0o600);
    assert_eq!(mode_of(&files[1]), 0o600);
    // the checks of the start: the third file (the rotated audit file) is missing and passes
    check_files(&files).unwrap();
    check_all(&[store.root.as_path(), base.join("node").as_path()], &[base.join("up").as_path()]).unwrap();
    // the folders and the lock file of a counter that processes take turns on
    crate::fsio::locked(&base.join("counters/deep/count"), || Ok(())).unwrap();
    assert_eq!(mode_of(&base.join("counters")), 0o700);
    assert_eq!(mode_of(&base.join("counters/deep")), 0o700);
    assert_eq!(mode_of(&base.join("counters/deep/count.lock")), 0o600);
    // the copy of a file of a mirror on the disk is a file of this user alone, whatever the mode of its source
    let source = base.join("mirror-file");
    fs::write(&source, "Release text").unwrap();
    assert_ne!(mode_of(&source) & 0o020, 0, "the source is open to the group under the umask 002");
    let copy = base.join("copy");
    crate::apt_index::download_with("curl", &format!("file://{}", source.display()), &copy, 1000, 5).unwrap();
    assert_eq!(fs::read_to_string(&copy).unwrap(), "Release text");
    assert_eq!(mode_of(&copy), 0o600);
    assert!(!base.join("copy.part").exists());
}

#[test]
fn the_store_the_node_folder_the_list_and_the_audit_file_are_private_when_the_umask_is_002() {
    use std::os::unix::process::CommandExt;
    if let Some(base) = std::env::var_os(UMASK_CHILD_FOLDER) {
        made_under_umask_002(Path::new(&base));
        return;
    }
    let base = folder("umask-002");
    fs::create_dir_all(&base).unwrap();
    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
    command.args(["--exact", UMASK_TEST, "--test-threads=1", "--nocapture"]).env(UMASK_CHILD_FOLDER, &base);
    // SAFETY: the closure runs in the child ahead of the test binary and calls umask only.
    unsafe {
        command.pre_exec(|| {
            libc::umask(0o002);
            Ok(())
        });
    }
    let out = command.output().unwrap();
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success() && text.contains("1 passed"), "{text}");
}

#[test]
fn icacls_is_asked_to_leave_a_folder_to_one_user() {
    let args = icacls_arguments(Path::new("C:\\Users\\me\\.azlin"), "HOST\\me");
    assert_eq!(args, ["C:\\Users\\me\\.azlin", "/inheritance:r", "/grant:r", "HOST\\me:(OI)(CI)F"]);
}

#[test]
fn the_folder_that_is_restricted_is_the_top_of_what_is_new() {
    let base = folder("topmost");
    fs::create_dir_all(&base).unwrap();
    assert_eq!(topmost_missing(&base.join("a/b/c")), Some(base.join("a")));
    assert_eq!(topmost_missing(&base.join("a")), Some(base.join("a")));
    assert_eq!(topmost_missing(&base), None);
    fs::create_dir_all(base.join("a")).unwrap();
    assert_eq!(topmost_missing(&base.join("a/b/c")), Some(base.join("a/b")));
}
