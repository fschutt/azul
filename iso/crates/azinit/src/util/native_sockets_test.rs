use super::*;

fn native(address: ListenAddress, port: u16) -> NativeToml {
    NativeToml {
        address,
        port,
        anchors: Default::default(),
    }
}

fn ports(all: &[UdpSocket]) -> Vec<u16> {
    let mut ports: Vec<u16> = all.iter().map(|s| s.local_addr().unwrap().port()).collect();
    ports.dedup();
    ports
}

#[test]
fn every_socket_is_on_the_port_that_the_first_one_got() {
    let all = open(&native(ListenAddress::Only(Ipv4Addr::LOCALHOST.into()), 0)).unwrap();
    let [port] = ports(&all)[..] else {
        panic!("{all:?}")
    };
    assert_ne!(port, 0);
    if cfg!(target_os = "linux") {
        let processors = std::thread::available_parallelism().unwrap().get();
        assert_eq!(
            all.len(),
            processors.min(crate::contract::started::SOCKETS_MAX)
        );
    } else {
        assert_eq!(all.len(), 1);
    }
    // a datagram arrives at one of them
    let client = UdpSocket::bind("127.0.0.1:0").unwrap();
    client.send_to(b"x", ("127.0.0.1", port)).unwrap();
    let begun = std::time::Instant::now();
    while !all.iter().any(|s| s.recv_from(&mut [0; 8]).is_ok()) {
        assert!(begun.elapsed() < std::time::Duration::from_secs(5));
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[test]
fn every_address_takes_clients_of_ipv4() {
    let all = open(&native(ListenAddress::Every, 0)).unwrap();
    let [port] = ports(&all)[..] else {
        panic!("{all:?}")
    };
    let client = UdpSocket::bind("127.0.0.1:0").unwrap();
    client.send_to(b"x", ("127.0.0.1", port)).unwrap();
    let begun = std::time::Instant::now();
    while !all.iter().any(|s| s.recv_from(&mut [0; 8]).is_ok()) {
        assert!(begun.elapsed() < std::time::Duration::from_secs(5));
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// A port that another program has is an error that says so, and no door on another port.
#[test]
fn a_port_that_is_taken_is_an_error() {
    let other = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = other.local_addr().unwrap().port();
    let e = open(&native(
        ListenAddress::Only(Ipv4Addr::LOCALHOST.into()),
        port,
    ))
    .unwrap_err();
    assert_eq!(e.kind(), io::ErrorKind::AddrInUse);
}
