use super::*;

#[test]
fn the_disk_of_a_folder_has_a_size_and_free_space() {
    let (total, free) = disk_kb(&std::env::temp_dir()).expect("the disk of the temp folder");
    // a file system with a table of zero inodes (btrfs, some network and overlay mounts) says 0 and 0
    assert!(free <= total, "{total} {free}");
    assert!(disk_kb(Path::new("/this/folder/does/not/exist/at/all")).is_none() || cfg!(windows));
}

#[test]
fn this_machine_has_a_name() {
    let name = host_name().expect("a host name");
    assert!(!name.trim().is_empty() && !name.contains('\n'));
}

#[cfg(target_os = "macos")]
#[test]
fn a_mac_tells_its_memory() {
    assert!(memory_bytes().is_some_and(|bytes| bytes >= 1 << 30));
}

#[test]
fn a_signal_is_told_as_its_number_and_its_name() {
    assert_eq!(signal_text(9), "9 SIGKILL");
    assert_eq!(signal_text(15), "15 SIGTERM");
    assert_eq!(signal_text(11), "11 SIGSEGV");
    assert_eq!(signal_text(64), "64");
}

#[cfg(unix)]
mod unix {
    use std::{process::Command, time::Duration};

    use super::*;

    #[test]
    fn a_command_that_ends_by_itself_keeps_its_exit_code() {
        let mut command = Command::new(azul_testroom::child());
        command.args(["code", "7"]);
        assert_eq!(run_limited(&mut command, Duration::from_secs(20), Duration::from_secs(1)).unwrap(), Some(7));
    }

    #[test]
    fn a_command_over_its_limit_is_ended_with_its_group_and_says_124() {
        let mut command = Command::new(azul_testroom::child());
        command.args(["leave", "30000", "wait", "30000"]);
        let began = std::time::Instant::now();
        let code = run_limited(&mut command, Duration::from_millis(300), Duration::from_secs(5)).unwrap();
        assert_eq!(code, Some(LIMIT_EXIT));
        assert!(began.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn a_command_that_ignores_the_first_signal_is_killed_after_the_grace() {
        let mut command = Command::new(azul_testroom::child());
        command.args(["deaf", "wait", "30000"]);
        let began = std::time::Instant::now();
        let code = run_limited(&mut command, Duration::from_millis(200), Duration::from_millis(500)).unwrap();
        assert_eq!(code, Some(LIMIT_EXIT));
        assert!(began.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn the_end_of_a_command_is_its_code_the_limit_or_the_signal() {
        let run = |words: &[&str], limit_ms: u64| {
            let mut command = Command::new(azul_testroom::child());
            command.args(words);
            run_limited_how(&mut command, Duration::from_millis(limit_ms), Duration::from_secs(5)).unwrap()
        };
        assert_eq!(run(&["code", "7"], 20_000), Ended::Code(7));
        assert_eq!(run(&["signal", "9"], 20_000), Ended::Signal(9));
        assert_eq!(run(&["signal", "15"], 20_000), Ended::Signal(15));
        assert_eq!(run(&["wait", "30000"], 300), Ended::Limit);
    }

    #[test]
    fn a_command_that_a_signal_ends_answers_none_in_run_limited() {
        let mut command = Command::new(azul_testroom::child());
        command.args(["signal", "9"]);
        assert_eq!(run_limited(&mut command, Duration::from_secs(20), Duration::from_secs(1)).unwrap(), None);
    }
}

#[cfg(unix)]
#[test]
fn a_group_is_signalled_only_when_its_pid_leads_it_and_is_not_one_of_azci() {
    use std::os::unix::process::CommandExt;
    assert!(!kill_group(0), "pid 0 is the group of azci itself");
    assert!(!kill_group(1), "pid 1 would be kill(-1), every process of the user");
    assert!(!kill_group(std::process::id()), "the group of azci is left alone");
    assert!(!kill_group(u32::MAX), "a number above every pid");
    // a child inside the group of the test: left alone
    let mut plain = std::process::Command::new(azul_testroom::child()).args(["wait", "30000"]).spawn().unwrap();
    assert!(!kill_group(plain.id()));
    assert!(plain.try_wait().unwrap().is_none(), "the child still runs");
    plain.kill().unwrap();
    plain.wait().unwrap();
    // a child that leads its own group: ended with the process it started
    let mut leader = std::process::Command::new(azul_testroom::child()).args(["leave", "30000", "reap"]).process_group(0).spawn().unwrap();
    assert!(kill_group(leader.id()));
    let status = leader.wait().unwrap();
    assert!(!status.success(), "{status}");
    assert!(!kill_group(leader.id()), "a group that is gone is left alone");
}

#[cfg(unix)]
#[test]
fn a_group_that_azci_made_is_ended_after_its_leader_exited_and_was_reaped() {
    use std::io::Read;
    use std::os::unix::process::CommandExt;
    use std::process::Stdio;
    use std::sync::mpsc;
    use std::time::Duration;
    let mut leader = std::process::Command::new(azul_testroom::child()).args(["leave", "31000"]).stdout(Stdio::piped()).process_group(0).spawn().unwrap();
    let pid = leader.id();
    let mut pipe = leader.stdout.take().unwrap();
    assert!(leader.wait().unwrap().success());
    // the child that is left keeps the end of the pipe open until it is gone
    let (done, ended) = mpsc::channel();
    std::thread::spawn(move || {
        let mut sink = Vec::new();
        let _ = pipe.read_to_end(&mut sink);
        let _ = done.send(());
    });
    assert!(ended.recv_timeout(Duration::from_millis(300)).is_err(), "what the leader started runs");
    assert!(!kill_group(pid), "the guarded form leaves the number of a process that is gone alone");
    assert!(kill_own_group(pid));
    assert!(ended.recv_timeout(Duration::from_secs(10)).is_ok(), "it ended with its group");
    assert!(!kill_own_group(0) && !kill_own_group(1) && !kill_own_group(std::process::id()));
}

#[cfg(windows)]
#[test]
fn a_command_over_its_limit_ends_with_the_exit_code_of_the_limit_on_windows() {
    use std::{process::Command, time::{Duration, Instant}};
    let began = Instant::now();
    let mut command = Command::new(azul_testroom::child());
    command.args(["wait", "30000"]);
    let code = run_limited(&mut command, Duration::from_secs(1), Duration::from_secs(1)).unwrap();
    assert_eq!(code, Some(LIMIT_EXIT));
    assert!(began.elapsed() < Duration::from_secs(10), "{:?}", began.elapsed());
    let mut quick = Command::new(azul_testroom::child());
    quick.args(["code", "7"]);
    assert_eq!(run_limited(&mut quick, Duration::from_secs(20), Duration::from_secs(1)).unwrap(), Some(7));
}

#[cfg(unix)]
#[test]
fn the_system_tells_the_load_the_inodes_the_clock_ticks_and_the_kernel() {
    assert!(load_average().is_some_and(|load| load >= 0.0));
    let (total, free) = inodes(&std::env::temp_dir()).expect("the inodes of the temp folder");
    assert!(total > 0 && free <= total, "{total} {free}");
    assert!(inodes(Path::new("/this/folder/is/missing/at/all")).is_none());
    assert!(clock_ticks().is_some_and(|n| n >= 1));
    let kernel = kernel().expect("a kernel name");
    let name = if cfg!(target_os = "macos") { "Darwin " } else { "Linux " };
    assert!(kernel.starts_with(name) && kernel.len() > name.len() + 1, "{kernel}");
}

#[cfg(target_os = "macos")]
#[test]
fn sysctl_gives_a_text_and_a_number_on_macos() {
    assert!(sysctl_text("machdep.cpu.brand_string").is_some_and(|text| !text.is_empty()));
    assert!(sysctl_number("hw.physicalcpu").is_some_and(|n| n >= 1));
    assert!(sysctl_number("hw.memsize").is_some_and(|n| n >= 1 << 30));
    assert!(sysctl_text("hw.no_such_name").is_none() && sysctl_number("hw.no_such_name").is_none());
}

#[test]
fn a_start_is_tried_again_while_the_system_answers_busy_and_ends_at_once_on_another_error() {
    use std::io::{Error, ErrorKind};
    let mut calls = 0;
    let got = when_free(|| {
        calls += 1;
        if calls < 3 { Err(Error::from(ErrorKind::ExecutableFileBusy)) } else { Ok(calls) }
    });
    assert_eq!(got.unwrap(), 3);
    let mut calls = 0;
    let got: std::io::Result<u32> = when_free(|| {
        calls += 1;
        Err(Error::from(ErrorKind::NotFound))
    });
    assert_eq!((got.unwrap_err().kind(), calls), (ErrorKind::NotFound, 1));
    let mut calls = 0;
    let got: std::io::Result<u32> = when_free(|| {
        calls += 1;
        Err(Error::from(ErrorKind::ExecutableFileBusy))
    });
    assert_eq!((got.unwrap_err().kind(), calls), (ErrorKind::ExecutableFileBusy, MOST_BUSY_TRIES + 1));
}

#[cfg(target_os = "linux")]
#[test]
fn a_program_that_is_open_for_writing_is_run_when_the_writer_is_done() {
    let folder = crate::scratch::Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-busy-{}", std::process::id())));
    std::fs::create_dir_all(&folder).unwrap();
    let program = azul_testroom::stand_in(&folder, "busy", &["code", "7"]);
    let writer = std::fs::OpenOptions::new().append(true).open(&program).unwrap();
    let release = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(200));
        drop(writer);
    });
    let mut command = std::process::Command::new(&program);
    let ended = run_limited_how(&mut command, std::time::Duration::from_secs(20), std::time::Duration::from_secs(1));
    release.join().unwrap();
    assert!(matches!(ended, Ok(Ended::Code(7))), "{ended:?}");
}

/// A process that is killed takes its guest along. The thread that starts the program stands for the process here: Linux counts the thread.
#[cfg(target_os = "linux")]
#[test]
fn a_program_ends_with_the_one_that_started_it() {
    use std::os::unix::process::ExitStatusExt;
    let mut child = std::thread::spawn(|| {
        let mut command = std::process::Command::new(azul_testroom::child());
        ends_with_us(command.args(["wait", "120000"]));
        command.spawn().unwrap()
    })
    .join()
    .unwrap();
    assert_eq!(child.wait().unwrap().signal(), Some(libc::SIGKILL));
}

/// A program for musl drops `O_PATH` from `custom_flags`, and no test of a program for glibc sees it: `place_of` asks the kernel itself.
#[test]
fn nobody_asks_the_library_for_a_handle_without_a_right() {
    for entry in std::fs::read_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src")).unwrap().flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|kind| kind != "rs") || path.ends_with("system_test.rs") {
            continue;
        }
        for (number, line) in std::fs::read_to_string(&path).unwrap().lines().enumerate() {
            assert!(!(line.contains("custom_flags(") && line.contains("O_PATH")), "{}:{}: take system::place_of", path.display(), number + 1);
        }
    }
}

/// The right to read is taken away: the handle says all the same which folder it is, and a link is the link.
#[cfg(target_os = "linux")]
#[test]
fn a_place_is_named_without_a_right_on_it() {
    use std::os::{fd::AsRawFd, unix::fs::PermissionsExt};
    let base = crate::scratch::Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-place-{}", std::process::id())));
    let closed = base.join("closed");
    std::fs::create_dir_all(closed.join("below")).unwrap();
    std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0)).unwrap();
    let place = place_of(&closed, libc::O_DIRECTORY).unwrap();
    std::fs::set_permissions(format!("/proc/self/fd/{}", place.as_raw_fd()), std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(closed.join("below").is_dir());
    std::os::unix::fs::symlink(&closed, base.join("link")).unwrap();
    assert!(place_of(&base.join("link"), libc::O_DIRECTORY).is_err());
    assert!(place_of(&base.join("link"), 0).unwrap().metadata().unwrap().file_type().is_symlink());
}
