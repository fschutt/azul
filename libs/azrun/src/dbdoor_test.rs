use std::os::unix::net::UnixListener;

use super::*;
use crate::testkit::Scratch;

#[test]
fn a_connection_of_the_app_reaches_the_socket_of_the_relay_and_ends_with_it() {
    let scratch = Scratch::new("door");
    let socket = scratch.path().join("r.sock");
    let ports = PortPool::new(39_310, 39_330);
    let door = DbDoor::open(&ports, &socket, scratch.path()).unwrap();
    let mut buffer = [0u8; 64];
    // No relay yet: the connection ends at once and the door stays open.
    let mut early = TcpStream::connect(("127.0.0.1", door.port())).unwrap();
    assert!(matches!(early.read(&mut buffer), Ok(0) | Err(_)));

    let listener = UnixListener::bind(&socket).unwrap();
    let relay = thread::spawn(move || {
        // The server speaks first, as MySQL does.
        let (mut stream, _) = listener.accept().unwrap();
        stream.write_all(b"hello").unwrap();
        let mut big = vec![0u8; 200_000];
        stream.read_exact(&mut big).unwrap();
        stream.write_all(&big).unwrap();
    });
    let mut app = TcpStream::connect(("127.0.0.1", door.port())).unwrap();
    app.read_exact(&mut buffer[..5]).unwrap();
    assert_eq!(&buffer[..5], b"hello");
    let big: Vec<u8> = (0..200_000u32).map(|n| n as u8).collect();
    app.write_all(&big).unwrap();
    let mut back = Vec::new();
    app.read_to_end(&mut back).unwrap();
    assert!(back == big, "the bytes come back whole, then the end");
    relay.join().unwrap();

    let port = door.port();
    drop(door);
    for _ in 0..100 {
        if TcpStream::connect(("127.0.0.1", port)).is_err() {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    assert!(TcpStream::connect(("127.0.0.1", port)).is_err(), "a closed door is no port");
    assert_eq!(ports.leased(), 0);
}
