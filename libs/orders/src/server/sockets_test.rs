use std::os::unix::fs::symlink;

use azul_testroom::Room;

use super::*;

const HEAD: &str = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n";
const LISTENS: &str = "   0: 00000000:0016 00000000:0000 0A 00000000:00000000 00:00000000 00000000     0        0 12398 1 0000000019a353a6 100 0 0 10 0\n";
const TALKS: &str = "   1: 7F12533E:0016 EEB6D402:4CAB 01 000005A0:00000000 01:00000009 00000000     0        0 1896597 3 000000002dcb8d5b 26 4 13 10 -1\n";
const CLOSES: &str = "   2: 7F12533E:0016 EEB6D402:4CAC 06 00000000:00000000 03:00000F00 00000000     0        0 0 3 0000000000000000\n";
const LOCAL_6: &str = "   0: 00000000000000000000000001000000:0277 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000     0        0 77 1 0 100 0 0 10 0\n";
const MAPPED: &str = "   1: 0000000000000000FFFF00000100007F:1F90 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000     0        0 78 1 0 100 0 0 10 0\n";
const UDP: &str = "  42: 00000000:0044 00000000:0000 07 00000000:00000000 00:00000000 00000000   998        0 16001 2 0000000000000000 0\n";
const UDP_TALKS: &str = "  43: 0100007F:A000 3500007F:0035 01 00000000:00000000 00:00000000 00000000   998        0 16002 2 0000000000000000 0\n";

fn proc(name: &str, tables: &[(&str, &[&str])]) -> Room {
    let room = Room::new(name);
    fs::create_dir(room.join("net")).unwrap();
    for (file, lines) in tables {
        fs::write(room.join("net").join(file), format!("{HEAD}{}", lines.concat())).unwrap();
    }
    room
}

#[test]
fn a_table_of_the_kernel_is_read_as_addresses_and_ports() {
    let room = proc("sockets-table", &[("tcp", &[LISTENS, TALKS, CLOSES]), ("tcp6", &[LOCAL_6, MAPPED]), ("udp", &[UDP, UDP_TALKS])]);
    let Read::Known(all) = sockets(room.path()) else { panic!() };
    let short: Vec<_> = all.iter().map(|socket| (socket.protocol, socket.address.to_string(), socket.port, socket.does, socket.inode)).collect();
    let row = |protocol, address: &str, port, does, inode| (protocol, address.to_string(), port, does, inode);
    assert_eq!(
        short,
        [
            row(Protocol::Tcp, "0.0.0.0", 22, Use::Listens, 12398),
            row(Protocol::Tcp, "62.83.18.127", 22, Use::Connected, 1_896_597),
            row(Protocol::Tcp, "62.83.18.127", 22, Use::Between, 0),
            row(Protocol::Tcp, "::1", 631, Use::Listens, 77),
            row(Protocol::Tcp, "127.0.0.1", 8080, Use::Listens, 78),
            row(Protocol::Udp, "0.0.0.0", 68, Use::Listens, 16001),
            row(Protocol::Udp, "127.0.0.1", 40960, Use::Connected, 16002),
        ]
    );
}

#[test]
fn the_other_end_of_a_connection_belongs_to_a_user_once_a_process_has_it() {
    let (here, there): (SocketAddr, SocketAddr) = ("127.0.0.1:40000".parse().unwrap(), "127.0.0.1:8080".parse().unwrap());
    let end = |from: &str, to: &str, user: u32, inode: u64| format!("1: {from} {to} 01 0:0 0:0 0 {user} 0 {inode} 1\n");
    let (us, server) = ("0100007F:9C40", "0100007F:1F90");
    let ours = end(us, server, 0, 11);
    let ask = |name: &str, lines: &[&str]| other_end(proc(name, &[("tcp", lines), ("udp", &[])]).path(), here, there);
    assert_eq!(ask("end-held", &[&ours, &end(server, us, 998, 12)]), Read::Known(OtherEnd::User(998)));
    assert_eq!(ask("end-waits", &[&end(server, us, 0, 0), &ours]), Read::Known(OtherEnd::Waits), "the kernel writes user 0 here, and that is not root");
    // another connection of the same server, and the one that listens, say nothing about ours
    assert_eq!(ask("end-gone", &[&ours, &end(server, "0100007F:9C41", 998, 13), &end("0100007F:1F90", "00000000:0000", 998, 14)]), Read::NotThere);
    assert_eq!(ask("end-nonsense", &["nonsense\n"]), Read::NotKnown(Why::Unreadable));
}

/// The same with the table of this kernel.
#[cfg(target_os = "linux")]
#[test]
fn the_kernel_names_the_user_of_the_other_end() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let ours = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let ask = || other_end(Path::new("/proc"), ours.local_addr().unwrap(), ours.peer_addr().unwrap());
    assert_eq!(ask(), Read::Known(OtherEnd::Waits));
    let taken = listener.accept().unwrap();
    assert_eq!(ask(), Read::Known(OtherEnd::User(super::super::kernel::user())));
    drop(taken);
}

#[test]
fn a_table_that_cannot_be_read_is_not_an_empty_one() {
    assert_eq!(sockets(proc("sockets-none", &[]).path()), Read::NotKnown(Why::NoAnswer));
    assert_eq!(sockets(proc("sockets-no-udp", &[("tcp", &[])]).path()), Read::NotKnown(Why::NoAnswer));
    assert_eq!(sockets(proc("sockets-empty", &[("tcp", &[]), ("udp", &[])]).path()), Read::Known(Vec::new()));
    for bad in ["nonsense\n", "0: 00000000:0016 00000000:0000 0A\n", "0: 000:0016 00000000:0000 0A 0 0 0 0 0 1\n", "0: 00000000:X 00000000:0000 0A 0 0 0 0 0 1\n"] {
        assert_eq!(sockets(proc("sockets-bad", &[("tcp", &[LISTENS, bad]), ("udp", &[])]).path()), Read::NotKnown(Why::Unreadable), "{bad}");
    }
}

#[test]
fn a_socket_has_the_name_of_the_program_that_holds_it() {
    let room = proc("sockets-holders", &[]);
    for (process, name, links) in [("700", "sshd\n", &["socket:[12398]", "/dev/null", "pipe:[9]"][..]), ("701", "a b)\n", &["socket:[77]"])] {
        fs::create_dir_all(room.join(process).join("fd")).unwrap();
        fs::write(room.join(process).join("comm"), name).unwrap();
        for (at, link) in links.iter().enumerate() {
            symlink(link, room.join(process).join("fd").join(at.to_string())).unwrap();
        }
    }
    // it ended while we looked
    fs::create_dir(room.join("702")).unwrap();
    assert_eq!(holders(room.path()), Read::Known(BTreeMap::from([(12398, "sshd".to_string()), (77, "a b)".to_string())])));
    assert_eq!(held_by(room.path(), 700), Read::Known(BTreeSet::from([12398])));
    assert_eq!(held_by(room.path(), 999), Read::NotThere);
}

#[cfg(target_os = "linux")]
#[test]
fn this_machine_can_be_read() {
    let (port, _listener) = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        (listener.local_addr().unwrap().port(), listener)
    };
    let proc = Path::new("/proc");
    let Read::Known(all) = sockets(proc) else { panic!() };
    let mine = all.iter().find(|socket| socket.port == port && socket.does == Use::Listens).unwrap();
    assert!(mine.address.is_loopback());
    let Read::Known(held) = held_by(proc, std::process::id()) else { panic!() };
    assert!(held.contains(&mine.inode));
}
