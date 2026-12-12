//! The DNS server answers what the zone says, over UDP and TCP, and misbehaves on request. The
//! questions are written by hand here (no resolver library): what the server writes is read back
//! byte by byte.

use std::{
    io::{Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpStream, UdpSocket},
    time::Duration,
};

use crate::dns_server::{Behaviour, DnsServer, Rdata, Zone};

fn query(id: u16, name: &str, qtype: u16, edns: Option<u16>) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&id.to_be_bytes());
    out.extend_from_slice(&0x0100u16.to_be_bytes());
    out.extend_from_slice(&[0, 1, 0, 0, 0, 0]);
    out.extend_from_slice(&[0, u8::from(edns.is_some())]);
    for label in name.split('.') {
        out.push(u8::try_from(label.len()).unwrap());
        out.extend_from_slice(label.as_bytes());
    }
    out.push(0);
    out.extend_from_slice(&qtype.to_be_bytes());
    out.extend_from_slice(&1u16.to_be_bytes());
    if let Some(size) = edns {
        out.extend_from_slice(&[0, 0, 41]);
        out.extend_from_slice(&size.to_be_bytes());
        out.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
    }
    out
}

fn udp(server: SocketAddr, packet: &[u8], wait: Duration) -> Option<Vec<u8>> {
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    socket.set_read_timeout(Some(wait)).unwrap();
    socket.send_to(packet, server).unwrap();
    let mut buffer = vec![0u8; 4096];
    let size = socket.recv(&mut buffer).ok()?;
    buffer.truncate(size);
    Some(buffer)
}

fn tcp(server: SocketAddr, packet: &[u8]) -> Vec<u8> {
    let mut stream = TcpStream::connect(server).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    stream.write_all(&u16::try_from(packet.len()).unwrap().to_be_bytes()).unwrap();
    stream.write_all(packet).unwrap();
    let mut size = [0u8; 2];
    stream.read_exact(&mut size).unwrap();
    let mut answer = vec![0u8; usize::from(u16::from_be_bytes(size))];
    stream.read_exact(&mut answer).unwrap();
    answer
}

fn rcode(packet: &[u8]) -> u8 {
    packet[3] & 0x0F
}

fn answers(packet: &[u8]) -> u16 {
    u16::from_be_bytes([packet[6], packet[7]])
}

fn truncated(packet: &[u8]) -> bool {
    packet[2] & 0x02 != 0
}

fn authoritative(packet: &[u8]) -> bool {
    packet[2] & 0x04 != 0
}

fn started() -> (DnsServer, Zone) {
    let zone = Zone::new(&["example.org"]);
    zone.add("mail.example.org", Rdata::A(Ipv4Addr::new(203, 0, 113, 7)));
    zone.add_txt("_dmarc.example.org", "v=DMARC1; p=none");
    zone.add("example.org", Rdata::Mx(10, "mail.example.org".to_string()));
    zone.add("www.example.org", Rdata::Cname("mail.example.org".to_string()));
    let server = DnsServer::start(zone.clone()).unwrap();
    (server, zone)
}

const WAIT: Duration = Duration::from_secs(3);

#[test]
fn a_record_that_is_there_is_answered_with_the_authority_bit_and_the_same_id() {
    let (server, _) = started();
    let reply = udp(server.address(), &query(0x1234, "mail.example.org", 1, None), WAIT).unwrap();
    assert_eq!(&reply[..2], &[0x12, 0x34]);
    assert_eq!((rcode(&reply), answers(&reply)), (0, 1));
    assert!(authoritative(&reply));
    assert_eq!(&reply[reply.len() - 4..], &[203, 0, 113, 7]);
}

#[test]
fn a_name_with_no_such_type_is_empty_and_a_name_that_is_not_there_is_nxdomain() {
    let (server, _) = started();
    let nodata = udp(server.address(), &query(1, "mail.example.org", 16, None), WAIT).unwrap();
    assert_eq!((rcode(&nodata), answers(&nodata)), (0, 0), "NODATA: the name exists, the type does not");
    let none = udp(server.address(), &query(2, "nothing.example.org", 1, None), WAIT).unwrap();
    assert_eq!((rcode(&none), answers(&none)), (3, 0), "NXDOMAIN");
    let other = udp(server.address(), &query(3, "example.net", 1, None), WAIT).unwrap();
    assert_eq!(rcode(&other), 5, "a name outside the zones is refused");
}

#[test]
fn a_cname_is_followed_inside_the_zone() {
    let (server, _) = started();
    let reply = udp(server.address(), &query(4, "www.example.org", 1, None), WAIT).unwrap();
    assert_eq!(answers(&reply), 2, "the CNAME and the address it points to");
}

#[test]
fn a_txt_value_over_255_bytes_is_sent_as_several_strings() {
    let (server, zone) = started();
    let long = "p=".to_string() + &"A".repeat(400);
    zone.add_txt("sel._domainkey.example.org", &long);
    let Rdata::Txt(parts) = Rdata::txt(&long) else { panic!("a TXT record") };
    assert_eq!(parts.iter().map(String::len).collect::<Vec<_>>(), vec![255, 147]);
    let reply = udp(server.address(), &query(5, "sel._domainkey.example.org", 16, Some(1232)), WAIT).unwrap();
    assert_eq!(answers(&reply), 1);
    assert!(reply.windows(255).any(|w| w.iter().all(|b| *b == b'A') || w.starts_with(b"p=")));
}

#[test]
fn a_service_record_is_sent_with_its_priority_weight_port_and_target() {
    let (server, zone) = started();
    zone.add("_imaps._tcp.example.org", Rdata::Srv(0, 1, 993, "mail.example.org".to_string()));
    assert_eq!(zone.texts("_imaps._tcp.example.org", 33), vec!["0 1 993 mail.example.org".to_string()]);
    let reply = udp(server.address(), &query(7, "_imaps._tcp.example.org", 33, None), WAIT).unwrap();
    assert_eq!((rcode(&reply), answers(&reply)), (0, 1));
    assert!(authoritative(&reply));
    // the data ends the packet: priority, weight, port, then the target as labels
    let mut expected = vec![0, 0, 0, 1, 0x03, 0xE1];
    for label in ["mail", "example", "org"] {
        expected.push(u8::try_from(label.len()).unwrap());
        expected.extend_from_slice(label.as_bytes());
    }
    expected.push(0);
    assert!(reply.ends_with(&expected), "{reply:?}");
    // the same record over TCP
    let over_tcp = tcp(server.address(), &query(8, "_imaps._tcp.example.org", 33, None));
    assert!(over_tcp.ends_with(&expected));
    // a name that has an address and no service record is NODATA for the service question
    let nodata = udp(server.address(), &query(9, "mail.example.org", 33, None), WAIT).unwrap();
    assert_eq!((rcode(&nodata), answers(&nodata)), (0, 0));
}

#[test]
fn edns_is_answered_with_an_opt_record_and_a_cut_answer_asks_for_tcp() {
    let (server, zone) = started();
    let reply = udp(server.address(), &query(6, "mail.example.org", 1, Some(1232)), WAIT).unwrap();
    assert_eq!(u16::from_be_bytes([reply[10], reply[11]]), 1, "one record in the additional section: the OPT");
    // forty TXT records do not fit 512 bytes
    for index in 0..40 {
        zone.add_txt("big.example.org", &format!("v=spf1 include:host{index:03}.example.net {}", "x".repeat(40)));
    }
    let cut = udp(server.address(), &query(7, "big.example.org", 16, None), WAIT).unwrap();
    assert!(truncated(&cut) && answers(&cut) == 0, "the TC bit and no records");
    let whole = tcp(server.address(), &query(7, "big.example.org", 16, None));
    assert!(!truncated(&whole) && answers(&whole) == 40);
}

#[test]
fn a_record_that_has_not_arrived_shows_after_the_questions_or_the_time_it_was_given() {
    let (server, zone) = started();
    zone.add_after_questions("new.example.org", Rdata::A(Ipv4Addr::new(203, 0, 113, 9)), 2);
    let counts: Vec<u16> = (0..4).map(|n| answers(&udp(server.address(), &query(10 + n, "new.example.org", 1, None), WAIT).unwrap())).collect();
    assert_eq!(counts, vec![0, 0, 1, 1]);
    zone.add_after("late.example.org", Rdata::A(Ipv4Addr::new(203, 0, 113, 10)), Duration::from_millis(300));
    assert_eq!(answers(&udp(server.address(), &query(20, "late.example.org", 1, None), WAIT).unwrap()), 0);
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(answers(&udp(server.address(), &query(21, "late.example.org", 1, None), WAIT).unwrap()), 1);
}

#[test]
fn the_zone_changes_while_the_server_runs() {
    let (server, zone) = started();
    assert_eq!(zone.texts("_dmarc.example.org", 16), vec!["v=DMARC1; p=none".to_string()]);
    assert_eq!(zone.remove("_dmarc.example.org", 16), 1);
    let gone = udp(server.address(), &query(30, "_dmarc.example.org", 16, None), WAIT).unwrap();
    assert_eq!((rcode(&gone), answers(&gone)), (3, 0));
    zone.add_txt("_dmarc.example.org", "v=DMARC1; p=reject");
    let back = udp(server.address(), &query(31, "_dmarc.example.org", 16, None), WAIT).unwrap();
    assert_eq!(answers(&back), 1);
    assert!(zone.questions() >= 2);
}

#[test]
fn a_server_that_misbehaves_does_so_on_request() {
    let (server, zone) = started();
    zone.set_behaviour(Behaviour::Silent);
    assert!(udp(server.address(), &query(40, "mail.example.org", 1, None), Duration::from_millis(300)).is_none());
    zone.set_behaviour(Behaviour::ServFail);
    assert_eq!(rcode(&udp(server.address(), &query(41, "mail.example.org", 1, None), WAIT).unwrap()), 2);
    zone.set_behaviour(Behaviour::WrongId);
    let wrong = udp(server.address(), &query(42, "mail.example.org", 1, None), WAIT).unwrap();
    assert_eq!(&wrong[..2], &43u16.to_be_bytes());
    zone.set_behaviour(Behaviour::Slow(300));
    let started_at = std::time::Instant::now();
    assert!(udp(server.address(), &query(43, "mail.example.org", 1, None), WAIT).is_some());
    assert!(started_at.elapsed() >= Duration::from_millis(300));
    zone.set_behaviour(Behaviour::AlwaysTruncate);
    assert!(truncated(&udp(server.address(), &query(44, "mail.example.org", 1, None), WAIT).unwrap()));
    assert!(!truncated(&tcp(server.address(), &query(44, "mail.example.org", 1, None))), "TCP is never cut");
}

#[test]
fn garbage_is_not_answered_and_does_not_stop_the_server() {
    let (server, _) = started();
    assert!(udp(server.address(), &[1, 2, 3], Duration::from_millis(200)).is_none());
    assert!(udp(server.address(), &[0xFF; 40], Duration::from_millis(200)).is_none());
    assert!(udp(server.address(), &query(50, "mail.example.org", 1, None), WAIT).is_some());
}
