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
