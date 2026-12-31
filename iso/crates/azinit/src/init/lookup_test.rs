use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread::JoinHandle,
};

use super::*;
use crate::init::net_reader::names::Found;

/// What a name server of a test does with a question.
#[derive(Clone)]
enum Does {
    Gives(Vec<IpAddr>),
    HasNoSuchName,
    /// It answers something else first: a packet with another number, and one that is no answer at all.
    LiesFirst(Vec<IpAddr>),
    IsSilent,
}

/// A name server on this computer.
struct Server {
    at: SocketAddr,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<u32>>,
}

impl Server {
    fn new(v4: Does, v6: Does) -> Server {
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        let slice = Duration::from_millis(20);
        socket.set_read_timeout(Some(slice)).unwrap();
        let at = socket.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let done = stop.clone();
        let thread = std::thread::spawn(move || {
            let mut questions = 0;
            let mut packet = [0u8; 512];
            while !done.load(Ordering::Relaxed) {
                let Ok((length, from)) = socket.recv_from(&mut packet) else {
                    continue;
                };
                questions += 1;
                let asked = &packet[..length];
                // the type stands before the class, at the end of the question
                let does = if asked[length - 3] == 28 { &v6 } else { &v4 };
                for answer in answers(asked, does) {
                    socket.send_to(&answer, from).unwrap();
                }
            }
            questions
        });
        Server {
            at,
            stop,
            thread: Some(thread),
        }
    }

    /// How many questions it got.
    fn ends(mut self) -> u32 {
        self.stop.store(true, Ordering::Relaxed);
        self.thread.take().unwrap().join().unwrap()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn answers(asked: &[u8], does: &Does) -> Vec<Vec<u8>> {
    let with = |addresses: &[IpAddr]| {
        let mut packet = asked.to_vec();
        packet[2..4].copy_from_slice(&[0x81, 0x80]);
        packet[7] = u8::try_from(addresses.len()).unwrap();
        for address in addresses {
            packet.extend_from_slice(&[0xC0, 12, 0]);
            let (kind, bytes) = match address {
                IpAddr::V4(a) => (1, a.octets().to_vec()),
                IpAddr::V6(a) => (28, a.octets().to_vec()),
            };
            packet.extend_from_slice(&[kind, 0, 1, 0, 0, 0, 60, 0]);
            packet.push(u8::try_from(bytes.len()).unwrap());
            packet.extend_from_slice(&bytes);
        }
        packet
    };
    match does {
        Does::Gives(addresses) => vec![with(addresses)],
        Does::HasNoSuchName => {
            let mut none = with(&[]);
            none[3] = 0x83;
            vec![none]
        }
        Does::LiesFirst(addresses) => {
            let mut other = with(&[ip("203.0.113.66")]);
            other[0] ^= 0xFF;
            vec![other, b"no answer".to_vec(), with(addresses)]
        }
        Does::IsSilent => vec![],
    }
}

fn ip(text: &str) -> IpAddr {
    text.parse().unwrap()
}

fn ips(texts: &[&str]) -> Vec<IpAddr> {
    texts.iter().map(|text| ip(text)).collect()
}

/// Reads in this process. That a program does it on a server is a matter of `tests/locks.rs`.
fn read_here(packet: &[u8], asked: &Asked) -> Result<Known, String> {
    match asked.answer_in(packet) {
        Found::Addresses(all) => Ok(Known::Addresses(all)),
        Found::NoSuchName => Ok(Known::NoSuchName),
        Found::NotThis(why) => Err(why.into()),
    }
}

fn look_up(servers: &[&Server], name: &str) -> (Result<Vec<IpAddr>, String>, Duration) {
    let lookup = Lookup {
        servers: servers.iter().map(|server| server.at).collect(),
        read: &read_here,
        tries: 2,
        wait: Duration::from_millis(700),
        other_family: Duration::from_millis(50),
    };
    let since = Instant::now();
    let found = lookup.addresses(name);
    (found, since.elapsed())
}

#[test]
fn a_name_gives_addresses_of_both_kinds_in_turn() {
    let v4 = ips(&["192.0.2.1", "192.0.2.2", "192.0.2.3"]);
    let v6 = ips(&["2001:db8::1"]);
    let server = Server::new(Does::Gives(v4), Does::Gives(v6));
    let (found, _) = look_up(&[&server], "pool.example.net");
    let wanted = ips(&["192.0.2.1", "2001:db8::1", "192.0.2.2", "192.0.2.3"]);
    assert_eq!(found, Ok(wanted));
    assert_eq!(server.ends(), 2, "one question for each kind");
}

/// RED when one dead name server, one that knows the name less well, or one that never answers for IPv6 costs the time server its address.
#[test]
fn the_other_name_servers_are_enough() {
    let address = ips(&["192.0.2.1"]);
    let dead = Server::new(Does::IsSilent, Does::IsSilent);
    let without = Server::new(Does::HasNoSuchName, Does::HasNoSuchName);
    let good = Server::new(Does::Gives(address.clone()), Does::IsSilent);
    let (found, took) = look_up(&[&dead, &without, &good], "time.example.net");
    assert_eq!(found, Ok(address));
    assert!(
        took < Duration::from_millis(700),
        "it waited for the dead ones"
    );
}

/// RED when a packet that is not the answer ends the wait for the answer, or when what stands in it is believed.
#[test]
fn a_wrong_packet_before_the_answer_changes_nothing() {
    let v4 = ips(&["192.0.2.1"]);
    let server = Server::new(Does::LiesFirst(v4.clone()), Does::Gives(vec![]));
    let (found, _) = look_up(&[&server], "time.example.net");
    assert_eq!(found, Ok(v4));
}

/// The words say which name it was. Before, a server without name servers asked nobody for the time and said nothing about it.
#[test]
fn a_name_without_an_address_is_said_with_its_reasons() {
    let none = Server::new(Does::HasNoSuchName, Does::HasNoSuchName);
    let name = "no-such-time-server.invalid";
    let (found, took) = look_up(&[&none], name);
    let why = found.unwrap_err();
    assert!(
        why.starts_with("no-such-time-server.invalid: 127.0.0.1:"),
        "{why}"
    );
    assert!(why.ends_with("there is no such name"), "{why}");
    assert!(took < Duration::from_millis(700), "everybody answered");
    assert_eq!(none.ends(), 2, "and nobody was asked twice");

    let silent = Server::new(Does::IsSilent, Does::IsSilent);
    let why = look_up(&[&silent], name).0.unwrap_err();
    assert_eq!(why, format!("{name}: no name server gives an address"));
    assert_eq!(silent.ends(), 4, "two tries for each kind");
    assert_eq!(
        look_up(&[], name).0.unwrap_err(),
        format!("{name}: no name server gives an address")
    );
    for bad in ["", "a..b", "a b", "-n; reboot"] {
        let why = look_up(&[], bad).0.unwrap_err();
        assert_eq!(why, format!("{bad}: this is no name"));
    }
}

#[test]
fn the_name_servers_are_those_of_the_file_that_init_writes() {
    let file = "nameserver 10.0.0.2\nnameserver 2001:db8::53\nnameserver x\noptions timeout:2 attempts:3\n";
    let wanted: Vec<SocketAddr> = ["10.0.0.2:53", "[2001:db8::53]:53"]
        .iter()
        .map(|at| at.parse().unwrap())
        .collect();
    assert_eq!(servers_in(file), wanted);
}

#[test]
fn nobody_can_make_the_list_of_reasons_long() {
    let mut whys = Whys::default();
    let server = SocketAddr::new(ip("127.0.0.1"), 53);
    for _ in 0..1_000 {
        whys.add(server, &"another number");
    }
    assert_eq!(whys.0.len(), 1);
    for number in 0..1_000 {
        whys.add(server, &number);
    }
    assert_eq!(whys.0.len(), WHYS_MOST);
}
