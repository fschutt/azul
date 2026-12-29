//! The local environment's processes by pid, with system calls instead of `kill`, `ps` and
//! `sysctl`: a stopped child, a signal to a whole process group, this machine's memory.

use super::*;

#[cfg(unix)]
#[test]
fn a_child_that_exited_and_was_not_reaped_is_not_alive_and_this_process_is() {
    let child = std::process::Command::new("/bin/sh")
        .args(["-c", "exit 0"])
        .spawn()
        .expect("spawns");
    let pid = child.id();
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(!alive(pid), "a zombie is not a running process");
    std::mem::forget(child);
    assert!(alive(std::process::id()), "this test runs");
    assert!(!alive(0), "no pid 0");
    assert!(!alive(u32::MAX), "no pid past the range");
}

/// The keeper of the local nodes waits for the end of a node that another process started. That process
/// may collect its child much later, and until then the kernel keeps the number.
#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn another_process_child_that_ended_is_not_alive() {
    // the shell starts a child, prints its number and never collects it
    let mut shell = std::process::Command::new("/bin/sh")
        .args(["-c", "/usr/bin/true & echo $!; exec /bin/sleep 20"])
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("spawns");
    let mut line = String::new();
    std::io::BufRead::read_line(
        &mut std::io::BufReader::new(shell.stdout.take().expect("piped")),
        &mut line,
    )
    .expect("the shell says the number");
    let grandchild: u32 = line.trim().parse().expect("a number");
    let mut ended = false;
    for _ in 0..50 {
        ended = !alive(grandchild);
        if ended {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let shell_runs = alive(shell.id());
    let _ = shell.kill();
    let _ = shell.wait();
    assert!(ended, "a zombie of another process is not a running one");
    assert!(shell_runs, "its parent ran all the time");
}

#[test]
fn the_state_of_a_process_is_read_after_its_name() {
    assert!(ended_in("7 (azctl) Z 1 7 7 0"));
    assert!(!ended_in("7 (a (Z) b) S 1 7 7 0"));
    assert!(!ended_in("7 (azctl) T 1 7 7 0"), "a frozen process runs");
    assert!(!ended_in(""));
}

/// A Worker runs as wrangler and the workerd it starts: a stop ends the whole group, so no
/// workerd is left holding the port.
#[cfg(unix)]
#[test]
fn a_signal_to_a_process_group_ends_its_children_too() {
    use std::os::unix::process::CommandExt;
    let dir = tempfile::tempdir().unwrap();
    let grandchild_file = dir.path().join("grandchild");
    let mut cmd = std::process::Command::new("/bin/sh");
    cmd.arg("-c")
        .arg(format!(
            "sleep 30 & echo $! > '{}'; wait",
            grandchild_file.display()
        ))
        .process_group(0);
    let child = cmd.spawn().expect("spawns");
    let pid = child.id();
    let mut grandchild = None;
    for _ in 0..50 {
        grandchild = std::fs::read_to_string(&grandchild_file)
            .ok()
            .and_then(|s| s.trim().parse::<u32>().ok());
        if grandchild.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let grandchild = grandchild.expect("the shell started its child");
    assert!(alive(pid) && alive(grandchild));
    assert!(signal_group(pid, Sig::Term), "the group takes the signal");
    std::mem::forget(child);
    let mut gone = false;
    for _ in 0..50 {
        if !alive(pid) && !alive(grandchild) {
            gone = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(gone, "the shell and its sleep ended");
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn this_machines_memory_is_read_without_a_program() {
    let mb = host_memory_mb().expect("this machine's memory reads");
    assert!(mb >= 512, "{mb} MB");
}

/// A pid file older than the boot names a process of an earlier run: the boot is read without a
/// program, and it lies in the past.
#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn this_machines_boot_is_read_without_a_program_and_lies_in_the_past() {
    let boot = boot_time().expect("the boot reads");
    let now = azinit::util::now();
    assert!(
        boot > 1_500_000_000 && boot <= now,
        "boot {boot}, now {now}"
    );
}

#[test]
fn the_boot_is_the_btime_line_of_proc_stat() {
    let stat = "cpu  1 2 3\nintr 5\nbtime 1761400000\nprocesses 42\n";
    assert_eq!(btime_of(stat), Some(1_761_400_000));
    assert_eq!(btime_of("cpu 1\n"), None);
}

/// K4-13: the start time of a process is read from /proc/<pid>/stat's 22nd field, counted after the
/// command name, which may hold spaces and parentheses.
#[test]
fn the_start_of_a_process_is_field_22_after_its_command_name() {
    let stat = "4242 (a (weird) name) S 1 4242 4242 0 -1 4194560 100 0 0 0 1 2 0 0 20 0 1 0 98765 1000 10 18446744073709551615";
    assert_eq!(start_ticks_of(stat), Some(98765));
    assert_eq!(start_ticks_of("4242 (short) S 1"), None);
}

/// This process's start is known, in the past, and the same at each look.
#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn this_process_has_a_start_time() {
    let me = std::process::id();
    let a = process_start(me).expect("reads");
    assert!(a <= azinit::util::now() + 1 && a > 1_600_000_000, "{a}");
    assert_eq!(process_start(me), Some(a));
    assert_eq!(process_start(u32::MAX), None);
}
