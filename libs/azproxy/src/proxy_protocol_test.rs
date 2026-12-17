use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    thread,
};

use super::*;

fn v2(command: u8, family_protocol: u8, body: &[u8]) -> Vec<u8> {
    let mut out = SIGNATURE.to_vec();
    out.push(0x20 | command);
    out.push(family_protocol);
    out.extend_from_slice(&u16::try_from(body.len()).unwrap().to_be_bytes());
    out.extend_from_slice(body);
    out
}

fn inet(source: [u8; 4], destination: [u8; 4]) -> Vec<u8> {
    let mut body = source.to_vec();
    body.extend_from_slice(&destination);
    body.extend_from_slice(&[0x30, 0x39, 0x01, 0xbb]);
    v2(1, 0x11, &body)
}

fn inet6(source: Ipv6Addr, destination: Ipv6Addr) -> Vec<u8> {
    let mut body = source.octets().to_vec();
    body.extend_from_slice(&destination.octets());
    body.extend_from_slice(&[0x30, 0x39, 0x01, 0xbb]);
    v2(1, 0x21, &body)
}

fn split(bytes: &[u8]) -> ([u8; 16], Vec<u8>) {
    let mut fixed = [0u8; 16];
    fixed.copy_from_slice(&bytes[..16]);
    (fixed, bytes[16..].to_vec())
}

/// A connection whose server side is handed to `read_header` after `sent` was written by the client, in the pieces given.
fn read_after(pieces: &[&[u8]], wait: Duration) -> Result<Option<IpAddr>, Fault> {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let owned: Vec<Vec<u8>> = pieces.iter().map(|piece| piece.to_vec()).collect();
    let writer = thread::spawn(move || {
        let mut client = TcpStream::connect(addr).unwrap();
        for piece in owned {
            client.write_all(&piece).unwrap();
            client.flush().unwrap();
            thread::sleep(Duration::from_millis(30));
        }
        // The client keeps the connection open until the server side has read: a closed one would be a fault of its own.
        let mut sink = [0u8; 16];
        let _ = client.set_read_timeout(Some(Duration::from_secs(5)));
        let _ = client.read(&mut sink);
    });
    let (server, _) = listener.accept().unwrap();
    let outcome = read_header(&server, Instant::now() + wait);
    drop(server);
    writer.join().unwrap();
    outcome
}

#[test]
fn a_header_of_a_stream_names_the_address_of_the_visitor_for_both_families() {
    let (fixed, rest) = split(&inet([203, 0, 113, 7], [192, 0, 2, 1]));
    assert_eq!(address_of(&fixed, &rest), Ok(Some(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 7)))));
    let source: Ipv6Addr = "2001:db8::17".parse().unwrap();
    let (fixed, rest) = split(&inet6(source, "2001:db8::1".parse().unwrap()));
    assert_eq!(address_of(&fixed, &rest), Ok(Some(IpAddr::V6(source))));
}

#[test]
fn a_mapped_ipv4_address_in_a_header_is_the_ipv4_address() {
    let mapped: Ipv6Addr = "::ffff:203.0.113.7".parse().unwrap();
    let (fixed, rest) = split(&inet6(mapped, "::1".parse().unwrap()));
    assert_eq!(address_of(&fixed, &rest), Ok(Some(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 7)))));
}

#[test]
fn fields_after_the_address_are_read_over() {
    let mut body = vec![198, 51, 100, 9, 10, 0, 0, 1, 0, 80, 1, 187];
    body.extend_from_slice(&[0x04, 0x00, 0x04, 1, 2, 3, 4]);
    let (fixed, rest) = split(&v2(1, 0x11, &body));
    assert_eq!(address_of(&fixed, &rest), Ok(Some(IpAddr::V4(Ipv4Addr::new(198, 51, 100, 9)))));
}

#[test]
fn a_check_of_the_balancer_and_a_family_without_an_address_keep_the_address_of_the_connection() {
    let (fixed, rest) = split(&v2(0, 0x00, &[]));
    assert_eq!(address_of(&fixed, &rest), Ok(None), "LOCAL");
    let (fixed, rest) = split(&v2(0, 0x11, &[1, 2, 3]));
    assert_eq!(address_of(&fixed, &rest), Ok(None), "LOCAL ignores what follows");
    let (fixed, rest) = split(&v2(1, 0x00, &[]));
    assert_eq!(address_of(&fixed, &rest), Ok(None), "UNSPEC");
    let (fixed, rest) = split(&v2(1, 0x31, &[0; 216]));
    assert_eq!(address_of(&fixed, &rest), Ok(None), "a unix socket has no IP address");
}

#[test]
fn a_header_of_another_version_command_or_transport_is_refused() {
    let (mut fixed, rest) = split(&inet([1, 2, 3, 4], [5, 6, 7, 8]));
    fixed[12] = 0x11;
    assert_eq!(address_of(&fixed, &rest), Err(Fault::Unsupported), "version 1 in the byte of version 2");
    fixed[12] = 0x22;
    assert_eq!(address_of(&fixed, &rest), Err(Fault::Unsupported), "a command that is none");
    fixed[12] = 0x21;
    fixed[13] = 0x12;
    assert_eq!(address_of(&fixed, &rest), Err(Fault::Unsupported), "datagrams");
    fixed[0] = b'G';
    assert_eq!(address_of(&fixed, &rest), Err(Fault::Missing));
}

#[test]
fn a_header_shorter_than_its_family_needs_is_refused() {
    let (fixed, rest) = split(&v2(1, 0x11, &[1, 2, 3, 4, 5, 6, 7, 8, 0, 80]));
    assert_eq!(address_of(&fixed, &rest), Err(Fault::Length));
    let (fixed, rest) = split(&v2(1, 0x21, &[0; 20]));
    assert_eq!(address_of(&fixed, &rest), Err(Fault::Length));
}

#[test]
fn a_list_of_addresses_and_networks_is_read_and_matches_by_prefix() {
    let trusted = Trusted::parse("10.0.0.1, 192.168.4.0/24,2001:db8:1::/48").unwrap();
    for inside in ["10.0.0.1", "192.168.4.0", "192.168.4.255", "2001:db8:1::1", "2001:db8:1:ffff::9"] {
        assert!(trusted.contains(inside.parse().unwrap()), "{inside}");
    }
    for outside in ["10.0.0.2", "192.168.5.1", "192.168.3.255", "2001:db8:2::1", "::1", "127.0.0.1"] {
        assert!(!trusted.contains(outside.parse().unwrap()), "{outside}");
    }
    assert_eq!(trusted.to_text(), "10.0.0.1,192.168.4.0/24,2001:db8:1::/48");
    assert_eq!(Trusted::parse(&trusted.to_text()).unwrap(), trusted);
    assert!(Trusted::default().is_empty() && !Trusted::default().contains("10.0.0.1".parse().unwrap()));
}

#[test]
fn an_ipv4_address_that_arrives_mapped_into_ipv6_is_matched_as_ipv4() {
    let trusted = Trusted::parse("10.1.2.3").unwrap();
    assert!(trusted.contains("::ffff:10.1.2.3".parse().unwrap()));
    assert!(!trusted.contains("::ffff:10.1.2.4".parse().unwrap()));
}

#[test]
fn a_list_that_is_none_is_refused_with_what_is_wrong() {
    for (text, word) in [
        ("", "empty entry"),
        ("10.0.0.1,", "empty entry"),
        ("balancer.example.org", "not an IP address"),
        ("10.0.0.0/33", "prefix length from 0 to 32"),
        ("10.0.0.0/x", "prefix length"),
        ("2001:db8::/129", "prefix length from 0 to 128"),
        ("0.0.0.0/0", "every address of the internet"),
        ("::/0", "every address of the internet"),
    ] {
        let why = Trusted::parse(text).unwrap_err();
        assert!(why.contains(word), "{text}: {why}");
    }
    let many = (0..=MOST_LISTED).map(|at| format!("10.0.{at}.1")).collect::<Vec<_>>().join(",");
    assert!(Trusted::parse(&many).unwrap_err().contains("at most 64"));
    assert!(Trusted::parse(&many[..many.rfind(',').unwrap()]).is_ok(), "64 entries are read");
}

#[test]
fn a_header_is_read_from_a_connection_in_pieces_and_no_byte_after_it_is_taken() {
    let header = inet([203, 0, 113, 7], [192, 0, 2, 1]);
    let request = b"GET / HTTP/1.1\r\n\r\n";
    let mut all = header.clone();
    all.extend_from_slice(request);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let writer = thread::spawn(move || {
        let mut client = TcpStream::connect(addr).unwrap();
        client.write_all(&all[..5]).unwrap();
        thread::sleep(Duration::from_millis(40));
        client.write_all(&all[5..20]).unwrap();
        thread::sleep(Duration::from_millis(40));
        client.write_all(&all[20..]).unwrap();
        let mut sink = [0u8; 4];
        let _ = client.set_read_timeout(Some(Duration::from_secs(5)));
        let _ = client.read(&mut sink);
    });
    let (server, _) = listener.accept().unwrap();
    let got = read_header(&server, Instant::now() + Duration::from_secs(10));
    assert_eq!(got, Ok(Some(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 7)))));
    let mut rest = vec![0u8; request.len()];
    server.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    (&server).read_exact(&mut rest).unwrap();
    assert_eq!(rest, request, "what follows the header is the request, whole");
    (&server).write_all(b"ok").unwrap();
    writer.join().unwrap();
}

#[test]
fn a_connection_that_starts_with_something_else_is_told_at_once_and_one_that_stops_is_gone() {
    assert_eq!(read_after(&[b"GET / HTTP/1.1\r\n\r\n"], Duration::from_secs(10)), Err(Fault::Missing));
    assert_eq!(read_after(&[b"GET"], Duration::from_secs(10)), Err(Fault::Missing), "three bytes are enough to see it is no header");
    let header = inet([1, 2, 3, 4], [5, 6, 7, 8]);
    assert_eq!(read_after(&[&header[..10]], Duration::from_millis(300)), Err(Fault::Gone), "the header never ends");
    assert_eq!(read_after(&[&header[..20]], Duration::from_millis(300)), Err(Fault::Gone), "the body of the header never ends");
    let mut long = SIGNATURE.to_vec();
    long.extend_from_slice(&[0x21, 0x11, 0x04, 0x01]);
    assert_eq!(read_after(&[&long], Duration::from_secs(10)), Err(Fault::Length), "1025 bytes are over the most");
    assert_eq!(read_after(&[&header], Duration::from_secs(10)), Ok(Some(IpAddr::V4(Ipv4Addr::new(1, 2, 3, 4)))));
}

#[test]
fn a_head_that_starts_with_the_signature_is_known_for_what_it_is() {
    let mut text = SIGNATURE.to_vec();
    text.extend_from_slice(b"more");
    assert!(is_header(&text) && is_header(&SIGNATURE));
    assert!(!is_header(&SIGNATURE[..11]) && !is_header(b"GET / HTTP/1.1\r\n\r\n") && !is_header(b""));
}

#[test]
fn every_fault_says_what_to_change() {
    assert!(Fault::Missing.sentence().contains("proxy-from"));
    for fault in [Fault::Unsupported, Fault::Length, Fault::Gone] {
        assert!(!fault.sentence().is_empty());
    }
    assert!(Fault::Unsupported.sentence().contains("version 2"));
}
