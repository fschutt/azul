use std::net::{SocketAddr, TcpListener, TcpStream};

use super::{
    record,
    rule::{self, Account, Service},
    table, Owner, Unknown,
};

fn at(text: &str) -> SocketAddr {
    text.parse().unwrap()
}

/// An address as Linux writes it into its table on this computer.
fn in_table(address: &str) -> String {
    let address = at(address);
    let bytes: Vec<u8> = match address.ip() {
        std::net::IpAddr::V4(ip) => ip.octets().to_vec(),
        std::net::IpAddr::V6(ip) => ip.octets().to_vec(),
    };
    let groups: String =
        bytes.chunks(4).map(|four| format!("{:08X}", u32::from_ne_bytes(four.try_into().unwrap()))).collect();
    format!("{groups}:{:04X}", address.port())
}

fn row(local: &str, remote: &str, uid: u32, inode: u64) -> String {
    format!(
        "   3: {} {} 01 00000000:00000000 00:00000000 00000000 {uid:5}        0 {inode} 1 0000000000000000 20 4 30 10 -1",
        in_table(local),
        in_table(remote)
    )
}

const HEAD: &str = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode";

/// The account in Linux' table is that of the client's end; the bridge's own end stands there too, and is not it.
#[test]
fn the_table_of_linux_names_the_account_of_the_other_end() {
    let (client, bridge) = ("127.0.0.1:53210", "127.0.0.1:1143");
    let text = [
        HEAD.to_string(),
        row("127.0.0.1:1143", "0.0.0.0:0", 1000, 11),
        row(bridge, client, 1000, 12),
        row("127.0.0.1:53211", bridge, 1000, 13),
        row(client, bridge, 1001, 14),
    ]
    .join("\n");
    assert_eq!(table::account(&text, at(client), at(bridge)), Some(1001));
    assert_eq!(table::account(&text, at("127.0.0.1:53211"), at(bridge)), Some(1000));
    assert_eq!(table::account(&text, at("127.0.0.1:53212"), at(bridge)), None, "not in it");
    // a closed one: Linux writes 0 for its account, and that is not root's
    let closed = [HEAD.to_string(), row(client, bridge, 0, 0)].join("\n");
    assert_eq!(table::account(&closed, at(client), at(bridge)), None);
    // a program that speaks IPv6 only
    let six = [HEAD.to_string(), row("[::ffff:127.0.0.1]:53210", "[::ffff:127.0.0.1]:1143", 1002, 15)].join("\n");
    assert_eq!(table::account(&six, at(client), at(bridge)), Some(1002));
    assert_eq!(table::account("no table\nx y z\n", at(client), at(bridge)), None);
}

/// The places of the fields in macOS' record of a socket.
#[test]
fn the_record_of_macos_gives_both_addresses() {
    let mut one = [0u8; record::SIZE];
    assert_eq!(record::addresses(&one), None, "no TCP socket");
    one[256..260].copy_from_slice(&2i32.to_ne_bytes());
    one[264..266].copy_from_slice(&1143u16.to_be_bytes());
    one[268..270].copy_from_slice(&53210u16.to_be_bytes());
    one[288] = 1;
    one[344..348].copy_from_slice(&4i32.to_ne_bytes());
    one[308..312].copy_from_slice(&[127, 0, 0, 1]);
    one[324..328].copy_from_slice(&[127, 0, 0, 1]);
    assert_eq!(record::addresses(&one), Some((at("127.0.0.1:53210"), at("127.0.0.1:1143"))));
    for over in [0i32, 10] {
        let mut gone = one;
        gone[344..348].copy_from_slice(&over.to_ne_bytes());
        assert_eq!(record::addresses(&gone), None, "a connection that is over");
    }
    one[288] = 2;
    assert_ne!(record::addresses(&one), Some((at("127.0.0.1:53210"), at("127.0.0.1:1143"))), "an address of IPv6");
}

/// What Windows says of a process, and what comes of it: one line for each end.
#[test]
fn only_the_process_of_the_running_webclient_service_is_the_files_service() {
    let never = || -> Service { panic!("a program of this person needs no service") };
    assert_eq!(rule::owner(7, Account::Own, never), Owner::Same);
    assert_eq!(rule::owner(7, Account::Another, || Service::Runs(7)), Owner::FilesService);
    assert_eq!(rule::owner(7, Account::NotKnown(6), || Service::Runs(7)), Owner::FilesService);
    assert_eq!(rule::owner(7, Account::Another, || Service::Runs(8)), Owner::Other);
    assert_eq!(rule::owner(7, Account::Another, || Service::Off), Owner::Other);
    assert_eq!(rule::owner(0, Account::Another, || Service::Runs(0)), Owner::Other, "0 is no process");
    let silent = rule::owner(7, Account::Another, || Service::NotKnown(1722));
    assert_eq!(silent, Owner::Unknown(Unknown::Services(1722)));
    let nameless = rule::owner(7, Account::NotKnown(87), || Service::Off);
    assert_eq!(nameless, Owner::Unknown(Unknown::Program(87)));
}

/// The system itself is asked: a connection of this very program is this person's, and one that its program has closed is
/// not known.
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
#[test]
fn a_connection_of_this_program_is_this_persons() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (server, _) = listener.accept().unwrap();
    assert_eq!(super::owner_of(&server), Owner::Same);
    assert_eq!(super::owner_of(&client), Owner::Same, "the other way round too");
    drop(client);
    // Windows and Linux may need a moment to take it off their lists; it never becomes a stranger's.
    assert_ne!(super::owner_of(&server), Owner::Other);
}
