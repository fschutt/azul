use std::{fs, os::unix::fs::symlink};

use azul_testroom::Room;

use super::*;

fn process(name: &str, parent: u32, began: u64) -> Above {
    Above { number: 4711, name: name.to_string(), parent, began }
}

#[test]
fn the_numbers_of_a_process_stand_behind_the_last_bracket() {
    let stat = "4711 (a) S 1 (b) S 700 4711 4711 0 -1 4194560 1 2 3 4 5 6 7 8 20 0 1 0 98765 1 2 3";
    assert_eq!(above(stat), Some(process("a) S 1 (b", 700, 98765)));
    for bad in ["", "x (sshd) S 700 4711 4711 0 -1 4194560 1 2 3 4 5 6 7 8 20 0 1 0 98765 1 2 3", "4711 (sshd", "4711 (sshd) S", "4711 (sshd) S x 1", "4711 (sshd) S 700 1 2 3"] {
        assert_eq!(above(bad), None, "{bad}");
    }
}

#[test]
fn the_connection_is_below_the_one_that_listens() {
    let began = |row: &[Above]| connection(row).map(|process| process.began);
    let listens = process("sshd", 1, 10);
    // as root
    assert_eq!(began(&[process("sh", 9, 60), process("sshd", 7, 50), listens.clone()]), Some(50));
    // newer versions have another name for the process of a connection
    assert_eq!(began(&[process("sh", 9, 60), process("sshd-session", 7, 50), listens.clone()]), Some(50));
    // as another user: the nearest one began after the sign-in, which does not say that the connection is new
    assert_eq!(began(&[process("sh", 9, 60), process("sshd-session", 8, 55), process("sshd-session", 7, 50), listens]), Some(50));
    // systemd listens
    assert_eq!(began(&[process("sh", 9, 60), process("sshd", 1, 50)]), Some(50));
    // at the console
    assert_eq!(began(&[process("sh", 9, 60), process("login", 1, 50)]), None);
}

/// A machine with sshd (700), one connection (4711) and the program below it (4720).
fn machine(name: &str, tcp: &[&str], sockets_of_4711: &[u64]) -> Room {
    let room = Room::new(name);
    fs::create_dir(room.join("net")).unwrap();
    fs::write(room.join("net/tcp"), format!("head\n{}", tcp.concat())).unwrap();
    fs::write(room.join("net/udp"), "head\n").unwrap();
    for (number, program, parent) in [(700, "sshd", 1), (4711, "sshd-session", 700), (4720, "sh", 4711)] {
        fs::create_dir_all(room.join(format!("{number}/fd"))).unwrap();
        fs::write(room.join(format!("{number}/stat")), format!("{number} ({program}) S {parent} 1 1 0 -1 1 1 2 3 4 5 6 7 8 20 0 1 0 500 1 2\n")).unwrap();
    }
    for inode in sockets_of_4711 {
        symlink(format!("socket:[{inode}]"), room.join(format!("4711/fd/{inode}"))).unwrap();
    }
    room
}

const LISTENS_2222: &str = "0: 00000000:08AE 00000000:0000 0A 0:0 0:0 0 0 0 10 1\n";
const LISTENS_80: &str = "1: 00000000:0050 00000000:0000 0A 0:0 0:0 0 0 0 11 1\n";
const OURS: &str = "2: 7F12533E:08AE EEB6D402:4CAB 01 0:0 0:0 0 0 0 20 1\n";
const FORWARDED: &str = "3: 0100007F:9C40 0100007F:0050 01 0:0 0:0 0 0 0 21 1\n";
const OF_ANOTHER: &str = "4: 7F12533E:0050 EEB6D402:4CAC 01 0:0 0:0 0 0 0 22 1\n";

#[test]
fn the_port_of_the_connection_is_the_one_where_it_came_in() {
    let all = [LISTENS_2222, LISTENS_80, OURS, FORWARDED, OF_ANOTHER];
    assert_eq!(way_in_above(machine("session-port", &all, &[20, 21]).path(), 4720), Read::Known(BTreeSet::from([2222])));
}

#[test]
fn a_port_that_cannot_be_found_is_not_guessed() {
    // the table does not have the connection, the process shows no socket, and there is no sshd above
    assert_eq!(way_in_above(machine("session-no-row", &[LISTENS_2222], &[20]).path(), 4720), Read::NotKnown(Why::NoAnswer));
    assert_eq!(way_in_above(machine("session-no-socket", &[LISTENS_2222, OURS], &[]).path(), 4720), Read::NotKnown(Why::NoAnswer));
    assert_eq!(way_in_above(machine("session-console", &[], &[]).path(), 1), Read::NotThere);
}

#[test]
fn who_signed_in_is_the_user_of_the_nearest_process_of_sshd() {
    let room = machine("session-user", &[], &[]);
    let user = |number: u32, user: u32| fs::write(room.join(format!("{number}/status")), format!("State:\tS (sleeping)\nUid:\t{user}\t{user}\t{user}\t{user}\n")).unwrap();
    user(4711, 0);
    // root: sshd (700), the connection (4711), sh (4720)
    assert_eq!(came_by_above(room.path(), 4720), Read::Known(CameBy { process: 4711, user: 0 }));
    // ben, with sudo: the connection has a second process below it, which runs as ben
    for (number, program, parent) in [(4712, "sshd-session", 4711), (4720, "sudo", 4712)] {
        fs::create_dir_all(room.join(number.to_string())).unwrap();
        fs::write(room.join(format!("{number}/stat")), format!("{number} ({program}) S {parent} 1 1 0 -1 1 1 2 3 4 5 6 7 8 20 0 1 0 500 1 2\n")).unwrap();
    }
    user(4712, 1001);
    assert_eq!(came_by_above(room.path(), 4720), Read::Known(CameBy { process: 4711, user: 1001 }));
    // nobody guesses
    fs::remove_file(room.join("4712/status")).unwrap();
    assert_eq!(came_by_above(room.path(), 4720), Read::NotKnown(Why::NoAnswer));
    assert_eq!(came_by_above(room.path(), 1), Read::NotThere);
}
