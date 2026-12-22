use std::{
    io::{Read, Write},
    net::TcpListener,
    sync::atomic::{AtomicUsize, Ordering},
    thread,
};

use super::*;

/// Addresses that a name must never lead to, each with the reason, and public ones next to their borders.
#[test]
fn only_addresses_of_the_public_internet_are_reached() {
    let inside = [
        // This computer and this network.
        "127.0.0.1", "127.255.255.254", "0.0.0.0", "0.1.2.3", "::1", "::",
        // Private networks.
        "10.0.0.1", "10.255.255.255", "172.16.0.1", "172.31.255.255", "192.168.0.1", "192.168.255.255", "100.64.0.1", "100.127.255.255", "fc00::1", "fd12:3456::1", "fec0::1",
        // The metadata of clouds: AWS and most others, its IPv6 form, Alibaba, Oracle, Azure's host, AWS through NAT64.
        "169.254.169.254", "169.254.170.2", "fd00:ec2::254", "100.100.100.200", "192.0.0.192", "168.63.129.16", "64:ff9b::a9fe:a9fe",
        // Link-local, multicast, broadcast, not given out.
        "169.254.0.1", "fe80::1", "224.0.0.1", "239.255.255.250", "255.255.255.255", "240.0.0.1", "ff02::1", "ff0e::1",
        // Examples and measurements.
        "192.0.2.1", "198.51.100.7", "203.0.113.9", "198.18.0.1", "198.19.255.255", "192.88.99.1", "2001:db8::1", "3fff::1", "3fff:fff::1",
        // Another way to write an IPv4 address.
        "::ffff:127.0.0.1", "::ffff:10.0.0.1", "::ffff:8.8.8.8", "::127.0.0.1", "::7f00:1", "::ffff:0:127.0.0.1", "64:ff9b::127.0.0.1", "64:ff9b::10.0.0.1", "64:ff9b:1::10.0.0.1",
        // Tunnels: 6to4 of 127.0.0.1 and of 10.0.0.1, Teredo, ORCHID.
        "2002:7f00:1::", "2002:a00:1::1", "2002:808:808::1", "2001::1", "2001:0:4136:e378:8000:63bf:3fff:fdd2", "2001:20::1", "2001:1ff::1",
        // Beside 2000::/3.
        "1fff::1", "4000::1", "100::1", "5f00::1",
    ];
    for text in inside {
        assert!(!is_public(text.parse().unwrap()), "{text} is not public");
    }
    let public = ["8.8.8.8", "1.1.1.1", "9.255.255.255", "11.0.0.0", "100.63.255.255", "100.128.0.0", "126.255.255.255", "128.0.0.1", "169.253.255.255", "169.255.0.0", "172.15.255.255", "172.32.0.0", "192.0.1.1", "192.167.255.255", "192.169.0.0", "198.17.255.255", "198.20.0.0", "203.0.112.1", "223.255.255.255", "2606:4700::1111", "2a01:4f8::1", "2001:200::1", "2001:4860:4860::8888", "3fff:1000::1", "64:ff9b::8.8.8.8"];
    for text in public {
        assert!(is_public(text.parse().unwrap()), "{text} is public");
    }
}

fn answers(list: &'static [&'static str]) -> Resolve {
    Arc::new(move |_, _| Ok(list.iter().map(|text| SocketAddr::new(text.parse().unwrap(), 1)).collect()))
}

#[test]
fn a_name_with_one_address_inside_is_refused_as_a_whole() {
    let reach = |list| Reach { resolve: answers(list), not_here: false, ..Reach::default() };
    assert_eq!(reach(&["8.8.8.8", "10.0.0.1"]).addresses("x", 43), Err(Away::Inside));
    assert_eq!(reach(&["2606:4700::1111", "::1"]).addresses("x", 43), Err(Away::Inside));
    assert_eq!(reach(&[]).addresses("x", 43), Err(Away::Silent));
    // The port of the answer means nothing.
    assert_eq!(reach(&["8.8.8.8"]).addresses("x", 43), Ok(vec!["8.8.8.8:43".parse().unwrap()]));
    let nobody = Reach { resolve: Arc::new(|_, _| Err(io::ErrorKind::NotFound.into())), ..Reach::default() };
    assert_eq!(nobody.addresses("x", 43), Err(Away::Silent));
}

#[test]
fn names_that_the_system_reads_as_addresses_inside_are_refused() {
    // The resolver of the system itself: other ways to write 127.0.0.1 that it may take.
    for name in ["localhost", "127.0.0.1", "127.1", "2130706433", "0x7f000001", "0177.0.0.1", "0", "::1", "[::1]"] {
        assert!(Reach::default().tcp(name, 9, Duration::from_secs(2)).is_err(), "{name}");
        assert!(!matches!(Reach::default().addresses(name, 9), Ok(found) if !found.is_empty()), "{name}");
    }
}

#[test]
fn this_computer_is_refused_by_its_own_address_too() {
    // On a host with a public address of its own that address is refused by asking for the way; here the loopback stands for it.
    assert!(is_here("127.0.0.1:9".parse().unwrap()));
    let reach = Reach { resolve: answers(&["127.0.0.1"]), allowed: |_| true, not_here: true };
    assert_eq!(reach.addresses("x", 9), Err(Away::Inside));
}

/// A name that says a public address first and an inner one afterwards: what was judged is what is connected, and the name is asked once.
#[test]
fn a_name_that_changes_its_address_is_asked_once() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    static ASKED: AtomicUsize = AtomicUsize::new(0);
    // 127.0.0.1 stands for the public address and 127.0.0.2 for the inner one.
    let resolve: Resolve = Arc::new(move |_, _| Ok(vec![SocketAddr::new(if ASKED.fetch_add(1, Ordering::SeqCst) == 0 { "127.0.0.1" } else { "127.0.0.2" }.parse().unwrap(), 1)]));
    let reach = Reach { resolve, allowed: |ip| ip == IpAddr::from([127, 0, 0, 1]), not_here: false };
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream.write_all(b"hello").unwrap();
    });
    let mut stream = reach.tcp("rebind.example", port, Duration::from_secs(5)).unwrap();
    assert_eq!((stream.peer_addr().unwrap(), ASKED.load(Ordering::SeqCst)), (SocketAddr::from(([127, 0, 0, 1], port)), 1));
    stream.set_nonblocking(false).unwrap();
    let mut text = String::new();
    stream.read_to_string(&mut text).unwrap();
    server.join().unwrap();
    assert_eq!(text, "hello");
    // Asked again it is another address, and that one is refused.
    assert_eq!(reach.tcp("rebind.example", port, Duration::from_secs(5)).unwrap_err(), Away::Inside);
}

#[test]
fn a_datagram_of_somebody_else_is_not_taken() {
    let server = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = server.local_addr().unwrap().port();
    let reach = Reach { resolve: answers(&["127.0.0.1"]), allowed: |_| true, not_here: false };
    let socket = reach.udp("x", port).unwrap();
    socket.set_nonblocking(false).unwrap();
    socket.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let stranger = UdpSocket::bind("127.0.0.1:0").unwrap();
    stranger.send_to(b"stranger", socket.local_addr().unwrap()).unwrap();
    server.send_to(b"server", socket.local_addr().unwrap()).unwrap();
    let mut buffer = [0u8; 64];
    let count = socket.recv(&mut buffer).unwrap();
    assert_eq!(&buffer[..count], b"server");
}
