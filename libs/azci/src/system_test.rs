use super::*;

#[test]
fn the_disk_of_a_folder_has_a_size_and_free_space() {
    let (total, free) = disk_kb(&std::env::temp_dir()).expect("the disk of the temp folder");
    assert!(total > 0 && free <= total, "{total} {free}");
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
        let mut command = Command::new("sh");
        command.args(["-c", "exit 7"]);
        assert_eq!(run_limited(&mut command, Duration::from_secs(20), Duration::from_secs(1)).unwrap(), Some(7));
    }

    #[test]
    fn a_command_over_its_limit_is_ended_with_its_group_and_says_124() {
        let mut command = Command::new("sh");
        command.args(["-c", "sleep 30 & sleep 30"]);
        let began = std::time::Instant::now();
        let code = run_limited(&mut command, Duration::from_millis(300), Duration::from_secs(5)).unwrap();
        assert_eq!(code, Some(LIMIT_EXIT));
        assert!(began.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn a_command_that_ignores_the_first_signal_is_killed_after_the_grace() {
        let mut command = Command::new("sh");
        command.args(["-c", "trap '' TERM; sleep 30"]);
        let began = std::time::Instant::now();
        let code = run_limited(&mut command, Duration::from_millis(200), Duration::from_millis(500)).unwrap();
        assert_eq!(code, Some(LIMIT_EXIT));
        assert!(began.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn the_end_of_a_command_is_its_code_the_limit_or_the_signal() {
        let run = |script: &str, limit_ms: u64| {
            let mut command = Command::new("sh");
            command.args(["-c", script]);
            run_limited_how(&mut command, Duration::from_millis(limit_ms), Duration::from_secs(5)).unwrap()
        };
        assert_eq!(run("exit 7", 20_000), Ended::Code(7));
        assert_eq!(run("kill -9 $$", 20_000), Ended::Signal(9));
        assert_eq!(run("kill -15 $$", 20_000), Ended::Signal(15));
        assert_eq!(run("sleep 30", 300), Ended::Limit);
    }

    #[test]
    fn a_command_that_a_signal_ends_answers_none_in_run_limited() {
        let mut command = Command::new("sh");
        command.args(["-c", "kill -9 $$"]);
        assert_eq!(run_limited(&mut command, Duration::from_secs(20), Duration::from_secs(1)).unwrap(), None);
    }
}

#[cfg(windows)]
#[test]
fn a_command_over_its_limit_ends_with_the_exit_code_of_the_limit_on_windows() {
    use std::{process::Command, time::{Duration, Instant}};
    let began = Instant::now();
    let mut command = Command::new("ping");
    command.args(["-n", "30", "127.0.0.1"]);
    let code = run_limited(&mut command, Duration::from_secs(1), Duration::from_secs(1)).unwrap();
    assert_eq!(code, Some(LIMIT_EXIT));
    assert!(began.elapsed() < Duration::from_secs(10), "{:?}", began.elapsed());
    let mut quick = Command::new("cmd");
    quick.args(["/C", "exit 7"]);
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
