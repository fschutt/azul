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
}
