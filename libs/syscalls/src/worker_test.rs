use std::{
    fs,
    os::unix::fs::PermissionsExt as _,
    process::Command,
};

use super::*;

/// Tells the test program that it is the process behind the filter, and in which folder it works.
static INSIDE: &str = "AZLIN_SYSCALLS_WORKER_INSIDE";

#[test]
fn every_name_of_the_short_list_is_a_call() {
    for name in CLOSED {
        assert!(number_of(name, Machine::X86_64).is_some(), "{name}");
        // ARM64 never had these
        assert_eq!(number_of(name, Machine::Arm64).is_none(), ["chmod", "fork", "vfork"].contains(&name), "{name}");
    }
}

/// The process behind the filter. It prints what it could do.
#[test]
fn the_worker_inside() {
    let Some(folder) = std::env::var_os(INSIDE).map(std::path::PathBuf::from) else { return };
    // SAFETY: plain numbers.
    assert_eq!(unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1 as libc::c_ulong, 0 as libc::c_ulong, 0 as libc::c_ulong, 0 as libc::c_ulong) }, 0);
    // this kernel may have no Landlock: the filter for the signals is a part of the test
    shut(Signals::ByFilter).unwrap();
    for name in CLOSED {
        let Some(number) = number_of(name, here().unwrap()) else { continue };
        // SAFETY: every argument is zero: `fork` and `clone` are the only ones that would do something, and the parent of the test counts on the answer.
        let done = unsafe { libc::syscall(number.into(), 0_i64, 0_i64, 0_i64, 0_i64, 0_i64, 0_i64) };
        println!("CLOSED {name} {}", done == -1 && io::Error::last_os_error().raw_os_error() == Some(libc::ENOSYS));
        if done == 0 && matches!(name, "fork" | "vfork" | "clone") {
            // SAFETY: a process that should not be there ends at once.
            unsafe { libc::_exit(0) };
        }
    }
    let (file, moved) = (folder.join("file"), folder.join("moved"));
    let open = fs::File::create(&file).unwrap();
    println!("BY THE PATH {}", fs::set_permissions(&file, fs::Permissions::from_mode(0o777)).is_err());
    println!("BY THE OPEN FILE {}", open.set_permissions(fs::Permissions::from_mode(0o750)).is_ok());
    println!("A COPY {}", fs::write(folder.join("from"), vec![7; 200_000]).is_ok() && io::copy(&mut fs::File::open(folder.join("from")).unwrap(), &mut fs::File::create(folder.join("to")).unwrap()).is_ok());
    println!("A MOVE {}", fs::rename(&file, &moved).is_ok() && fs::read_dir(&folder).unwrap().count() == 3);
    println!("A LINK {}", std::os::unix::fs::symlink("moved", folder.join("link")).is_ok() && fs::hard_link(&moved, folder.join("second")).is_ok());
    println!("A FOLDER {}", fs::create_dir(folder.join("made")).is_ok() && fs::remove_dir(folder.join("made")).is_ok());
}

#[test]
fn a_worker_works_with_files_and_has_no_program_no_process_and_no_socket() {
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("syscalls-worker-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    let args = ["worker::tests::the_worker_inside", "--exact", "--nocapture", "--test-threads", "1"];
    let out = Command::new(std::env::current_exe().unwrap()).args(args).env(INSIDE, &folder).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    // the name of the test stands before the first line
    let lines: Vec<&str> = text.lines().filter_map(|line| ["CLOSED ", "BY THE ", "A "].iter().filter_map(|word| line.find(word)).min().map(|at| &line[at..])).collect();
    let there = CLOSED.iter().filter(|name| number_of(name, here().unwrap()).is_some()).count();
    assert_eq!(lines.len(), there + 6, "{text}\n{}", String::from_utf8_lossy(&out.stderr));
    let wrong: Vec<&&str> = lines.iter().filter(|line| !line.ends_with(" true")).collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
    assert_eq!(fs::metadata(folder.join("moved")).unwrap().permissions().mode() & 0o777, 0o750);
    fs::remove_dir_all(&folder).unwrap();
}
