use std::net::{Ipv4Addr, SocketAddrV4, TcpListener, TcpStream};

use super::{in_tables, look_up, of, read, Caller, Table};

fn end(port: u16) -> SocketAddrV4 {
    SocketAddrV4::new(Ipv4Addr::LOCALHOST, port)
}

/// An address as the table of this computer writes it.
fn written(port: u16) -> String {
    format!("{:08X}:{port:04X}", u32::from_ne_bytes([127, 0, 0, 1]))
}

/// The table with the server on port 41000 of account `own`, and the program on port 50000 in `state`, of `account`, with its end at `inode`. A
/// second program of the server's own account talks to it from port 50001.
fn table_of(own: u32, state: &str, account: u32, inode: u32) -> String {
    let line = |at: u32, from: String, to: String, state: &str, account: u32, inode: u32| {
        format!("   {at}: {from} {to} {state} 00000000:00000000 00:00000000 00000000  {account:>4}        0 {inode} 1 0000000000000000 20 4 30 10 -1\n")
    };
    [
        "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n".to_string(),
        line(0, written(41000), format!("{:08X}:0000", 0), "0A", own, 41210),
        line(1, written(50001), written(41000), "01", own, 41211),
        line(2, written(41000), written(50001), "01", own, 41212),
        line(3, written(50000), written(41000), state, account, inode),
        line(4, written(41000), written(50000), "01", own, 41214),
    ]
    .concat()
}

/// [`table_of`] with a server of account 1000, and a program that holds its end.
fn table(state: &str, account: u32) -> String {
    table_of(1000, state, account, 41213)
}

#[test]
fn the_account_of_the_other_end_is_read_and_no_other_line() {
    let who = |table: &str| look_up(&[table], end(50000), end(41000));
    assert_eq!(who(&table("01", 1000)), Caller::OwnAccount);
    assert_eq!(who(&table("01", 1001)), Caller::OtherAccount);
    assert_eq!(who(&table("01", 0)), Caller::OwnAccount, "root");
}

/// The program of the other account has let go of its end, and the system lists it under account 0, whatever state the connection is in. That is
/// not root, and not the app's own account either when the app runs as root.
#[test]
fn an_end_that_nobody_holds_is_not_of_root() {
    for state in ["01", "05"] {
        for own in [1000, 0] {
            assert_eq!(look_up(&[&table_of(own, state, 0, 0)], end(50000), end(41000)), Caller::OtherAccount, "{state}, own account {own}");
        }
    }
}

/// A browser of Windows that asks a program in WSL: the server's end stands in the table, the other end does not.
#[test]
fn a_connection_without_a_program_here_is_not_told() {
    let line_of_the_program = format!(" {} {} ", written(50000), written(41000));
    let table: String = table("01", 1001).lines().filter(|line| !line.contains(&line_of_the_program)).map(|line| format!("{line}\n")).collect();
    assert_eq!(look_up(&[&table], end(50000), end(41000)), Caller::NotTold);
}

/// The program of another account resets its connection before the tables are read: neither end has a line then. The link is not used up for it.
#[test]
fn a_connection_that_is_gone_from_the_table_was_not_read() {
    assert_eq!(look_up(&[&table("01", 1001)], end(50002), end(41000)), Caller::NotRead);
    assert_eq!(look_up(&["", ""], end(50000), end(41000)), Caller::NotRead);
    assert_eq!(look_up(&["a table of another kind\n1: 2 3\n"], end(50000), end(41000)), Caller::NotRead);
}

/// A program that asks 127.0.0.1 over a socket of IPv6 stands in the other table.
#[test]
fn a_socket_of_ipv6_is_found_too() {
    let mapped = format!("{:016X}{:08X}", 0, u32::from_ne_bytes([0, 0, 0xff, 0xff]));
    let table = table("01", 1001).replace(&format!("3: {} {}", written(50000), written(41000)), &format!("3: {mapped}{} {mapped}{}", written(50000), written(41000)));
    assert!(table.contains(&mapped));
    assert_eq!(look_up(&["", &table], end(50000), end(41000)), Caller::OtherAccount);
}

/// Another account can make a read fail, for example with so many connections that the app has no file handle left. The table that is
/// missing then could be the one with its line.
#[test]
fn a_table_that_could_not_be_read_is_no_empty_table() {
    let who = |first: Table, second: Table| in_tables([first, second], end(50000), end(41000));
    let full = || Table::Text(table("01", 1001));
    let empty = || Table::Text(String::new());
    assert_eq!(who(empty(), Table::NotRead), Caller::NotRead);
    assert_eq!(who(Table::NotRead, full()), Caller::NotRead);
    assert_eq!(who(full(), Table::Missing), Caller::OtherAccount, "a system without IPv6");
    assert_eq!(who(Table::Forbidden, Table::Forbidden), Caller::NotTold);
}

/// A sandbox shows the table of IPv4 and forbids the other one: the program that asks over a socket of IPv6 stands in the one that is forbidden.
#[test]
fn a_forbidden_table_beside_one_that_is_shown_may_have_the_line() {
    let who = |shown: String| in_tables([Table::Text(shown), Table::Forbidden], end(50000), end(41000));
    let line_of_the_program = format!(" {} {} ", written(50000), written(41000));
    let without: String = table("01", 1001).lines().filter(|line| !line.contains(&line_of_the_program)).map(|line| format!("{line}\n")).collect();
    assert_eq!(who(without), Caller::NotRead);
    assert_eq!(who(table("01", 1000)), Caller::OwnAccount);
    assert_eq!(who(table("01", 1001)), Caller::OtherAccount);
}

#[test]
fn a_missing_table_and_one_that_could_not_be_read_are_two_answers() {
    // the test only reads, so it needs no folder of its own
    let folder = std::path::Path::new("/");
    assert_eq!(read(&folder.join("azul-there-is-no-such-table")), Table::Missing);
    // A folder is there and has no text. (Windows says that it may not be opened.)
    if cfg!(unix) {
        assert_eq!(read(folder), Table::NotRead);
    }
}

/// The real tables of this system: this test holds both ends itself.
#[test]
fn a_program_of_this_account_is_known() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("a free port");
    let asking = TcpStream::connect(listener.local_addr().expect("bound")).expect("the server listens");
    let (stream, _) = listener.accept().expect("a connection");
    let told = cfg!(target_os = "linux") && std::fs::read_to_string("/proc/net/tcp").is_ok();
    let expected = if told { Caller::OwnAccount } else { Caller::NotTold };
    assert_eq!(of(&stream), expected);
    drop(asking);
}
