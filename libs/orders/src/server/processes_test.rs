use std::fs;

use azul_testroom::Room;

use super::*;

fn put(proc: &Room, number: u32, name: &[u8], parent: u32, users: &str, state: &str) {
    let folder = proc.join(number.to_string());
    fs::create_dir_all(&folder).unwrap();
    let stat = [format!("{number} (").as_bytes(), name, format!(") {state} {parent} 1 1 0 -1 1 1 2 3 4 5 6 7 8 20 0 1 0 500 1 2\n").as_bytes()].concat();
    fs::write(folder.join("stat"), stat).unwrap();
    fs::write(folder.join("status"), format!("Name:\tUid:\\n0\nState:\t{state} (what it does)\nPid:\t{number}\nUid:\t{users}\nGid:\t0\t0\t0\t0\n")).unwrap();
}

#[test]
fn the_processes_are_listed_with_their_users() {
    let proc = Room::new("processes");
    put(&proc, 1, b"systemd", 0, "0\t0\t0\t0", "S");
    // ben typed `passwd`, which has the rights of root
    put(&proc, 20, b"passwd", 1, "1001\t0\t0\t0", "S");
    put(&proc, 21, b"\xff\xfe) Z 1", 1, "1002\t1002\t1002\t1002", "Z");
    fs::create_dir(proc.join("sys")).unwrap();
    let Read::Known(mut found) = all(proc.path()) else { panic!("not read") };
    found.sort_by_key(|process| process.number);
    let seen: Vec<_> = found.iter().map(|process| (process.number, process.parent, process.started_by, process.user, process.state, process.began)).collect();
    assert_eq!(seen, [(1, 0, 0, 0, State::Runs, 500), (20, 1, 1001, 0, State::Runs, 500), (21, 1, 1002, 1002, State::Ended, 500)]);
    assert!(found[1].is_of(1001) && found[1].is_of(0) && !found[1].is_of(1002));
}

#[test]
fn a_list_with_a_gap_is_no_list() {
    let proc = Room::new("processes-gap");
    put(&proc, 20, b"sh", 1, "0\t0\t0\t0", "S");
    // the first process of the machine is not there: this system hides the processes of others
    assert_eq!(all(proc.path()), Read::NotKnown(Why::Refused));
    put(&proc, 1, b"systemd", 0, "0\t0\t0\t0", "S");
    assert!(matches!(all(proc.path()), Read::Known(_)));
    fs::write(proc.join("20/status"), "Name:\tsh\n").unwrap();
    assert_eq!(all(proc.path()), Read::NotKnown(Why::Unreadable));
    // one that ended between the list and the look
    fs::remove_file(proc.join("20/status")).unwrap();
    assert!(matches!(all(proc.path()), Read::Known(found) if found.len() == 1));
}

#[cfg(target_os = "linux")]
#[test]
fn only_the_process_that_was_seen_is_ended() {
    use std::{
        os::unix::process::ExitStatusExt as _,
        process::{Command, Stdio},
    };
    let real = Path::new("/proc");
    let mut child = Command::new(azul_testroom::child()).args(["wait", "600000"]).stdin(Stdio::null()).spawn().unwrap();
    let Read::Known(seen) = process(real, child.id()) else { panic!("not read") };
    assert_eq!((seen.parent, seen.state), (std::process::id(), State::Runs));

    // the same number, and another beginning: that one ended, and its number went to another process
    let earlier = Process { began: seen.began.wrapping_sub(1), ..seen.clone() };
    assert_eq!(end(real, &earlier, Signal::Kill), Read::NotThere);
    assert!(child.try_wait().unwrap().is_none());

    assert_eq!(end(real, &seen, Signal::End), Read::Known(()));
    assert_eq!(child.wait().unwrap().signal(), Some(15));
    assert_eq!(end(real, &seen, Signal::Kill), Read::NotThere);
}
