use std::{
    fs,
    net::TcpListener,
    path::PathBuf,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex,
    },
};

use super::*;

/// The first message of TLS of a program that wants to go to `name`.
pub(crate) fn hello(name: Option<&str>) -> Vec<u8> {
    let sized = |bytes: &[u8]| [&u16::try_from(bytes.len()).unwrap().to_be_bytes()[..], bytes].concat();
    let entry = |name: &str| sized(&[&[0][..], &sized(name.as_bytes())].concat());
    let server_name = name.map_or_else(Vec::new, |name| [&[0, 0][..], &sized(&entry(name))].concat());
    let signatures = [0, 13, 0, 4, 0, 2, 4, 3];
    let body = [&[3, 3][..], &[7; 32], &[0], &[0, 2, 19, 1], &[1, 0], &sized(&[&server_name[..], &signatures].concat())].concat();
    let message = [&[1, 0][..], &sized(&body)].concat();
    [&[22, 3, 1][..], &sized(&message)].concat()
}

struct Rig {
    door: Door,
    said: Arc<Mutex<Vec<String>>>,
    asked: Arc<Mutex<Vec<(String, u16)>>>,
}

fn dir() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    // Short: a path of a socket has at most 104 bytes on macOS.
    let dir = std::env::temp_dir().join(format!("azl-r-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::SeqCst)));
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// A door that lets the functions `pay` (over TLS) and `raw` (with what it likes) go to `host.test:443`, which is the listener at `port` of this
/// machine.
fn rig(port: u16) -> Rig {
    let (said, asked) = (Arc::new(Mutex::new(Vec::new())), Arc::new(Mutex::new(Vec::new())));
    let (lines, hosts) = (Arc::clone(&said), Arc::clone(&asked));
    let may: May = Arc::new(|asked: &Asked| match (asked.function.as_str(), asked.host.as_str(), asked.port) {
        ("pay", "host.test", 443) => Ok(Speaks::Tls),
        ("raw", "host.test", 443) => Ok(Speaks::Anything),
        _ => Err(format!("{}:{} is not in reach", asked.host, asked.port)),
    });
    let connect: Connect = Arc::new(move |host: &str, to: u16, wait: Duration| {
        hosts.lock().unwrap().push((host.to_string(), to));
        TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), wait).map_err(|_| NoWay::Silent { host: host.to_string(), port: to })
    });
    let door = open(&dir().join("r.sock"), None, may, connect, Arc::new(move |line: &str| lines.lock().unwrap().push(line.to_string()))).unwrap();
    Rig { door, said, asked }
}

fn ask(rig: &Rig, line: &str) -> (UnixStream, String) {
    let mut stream = UnixStream::connect(rig.door.socket()).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    stream.write_all(line.as_bytes()).unwrap();
    let mut answer = Vec::new();
    let mut byte = [0u8; 1];
    while stream.read(&mut byte).unwrap_or(0) == 1 {
        answer.push(byte[0]);
        if byte[0] == b'\n' {
            break;
        }
    }
    (stream, String::from_utf8(answer).unwrap())
}

fn line(function: &str, host: &str, port: u16) -> String {
    format!("{}\n", serde_json::json!({ "site": "shop.test", "version": 1, "function": function, "host": host, "port": port }))
}

#[test]
fn bytes_go_both_ways_to_a_host_of_the_list() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let rig = rig(listener.local_addr().unwrap().port());
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut got = Vec::new();
        stream.read_to_end(&mut got).unwrap();
        stream.write_all(b"thanks for ").unwrap();
        stream.write_all(&got).unwrap();
    });
    let (mut stream, answer) = ask(&rig, &line("raw", "host.test", 443));
    assert_eq!(answer, "ok\n");
    stream.write_all(&vec![b'x'; 100_000]).unwrap();
    stream.shutdown(Shutdown::Write).unwrap();
    let mut got = Vec::new();
    stream.read_to_end(&mut got).unwrap();
    assert_eq!(got.len(), 100_011);
    server.join().unwrap();
}

/// Many hosts can stand behind one server: the name in the TLS says which of them answers.
#[test]
fn nothing_goes_to_a_host_before_the_tls_names_it() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let rig = rig(listener.local_addr().unwrap().port());
    let through = |said: &[u8]| {
        let (mut stream, answer) = ask(&rig, &line("pay", "host.test", 443));
        assert_eq!(answer, "ok\n");
        let (mut host, _) = listener.accept().unwrap();
        // The door may have closed by then.
        let _ = (stream.write_all(said), stream.shutdown(Shutdown::Write));
        let mut got = Vec::new();
        host.read_to_end(&mut got).unwrap();
        got
    };
    let good = [hello(Some("host.test")), b"and more".to_vec()].concat();
    assert_eq!(through(&good), good);
    assert!(rig.said.lock().unwrap().is_empty());
    for said in [hello(Some("evil.test")), hello(None), b"GET / HTTP/1.1\r\nHost: evil.test\r\n\r\n".to_vec()] {
        assert!(through(&said).is_empty());
    }
    assert_eq!(*rig.said.lock().unwrap(), ["function pay: host.test: the TLS is for evil.test", "function pay: host.test: the TLS names no host", "function pay: host.test: what was said is not TLS"]);
}

#[test]
fn a_first_message_in_pieces_is_put_together() {
    let good = hello(Some("Host.Test"));
    let (inside, mut program) = UnixStream::pair().unwrap();
    let (ahead, rest) = good.split_at(3);
    let rest = rest.to_vec();
    let writer = thread::spawn(move || {
        for part in rest.chunks(10) {
            program.write_all(part).unwrap();
            thread::sleep(Duration::from_millis(5));
        }
        program
    });
    assert_eq!(hello_for(&inside, ahead, "host.test"), Ok(good));
    drop(writer.join().unwrap());
    assert_eq!(hello_for(&inside, &[22, 3], "host.test"), Err(NoHello::Gone));
    // TLS to an address names nobody.
    for address in ["93.184.216.34", "2606:2800:21f::1"] {
        assert_eq!(hello_for(&inside, &hello(None), address), Ok(hello(None)));
        assert_eq!(hello_for(&inside, &hello(Some("evil.test")), address), Err(NoHello::OtherName { name: Some("evil.test".to_string()) }));
    }
    // A record that promises more than one can have.
    assert_eq!(hello_for(&inside, &[22, 3, 1, 255, 255, 1], "host.test"), Err(NoHello::NotTls));
}

#[test]
fn nothing_is_connected_for_a_host_that_is_not_on_the_list() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let rig = rig(listener.local_addr().unwrap().port());
    for (function, host, port) in [("pay", "evil.test", 443), ("pay", "host.test", 80), ("other", "host.test", 443), ("pay", "127.0.0.1", 443)] {
        let (_, answer) = ask(&rig, &line(function, host, port));
        assert!(answer.starts_with("no: "), "{answer}");
    }
    for odd in ["\n", "{}\n", "GET / HTTP/1.1\r\n", "{\"version\":1,\"function\":\"pay\",\"host\":\"host.test\",\"port\":99999}\n"] {
        assert_eq!(ask(&rig, odd).1, "no: not understood\n", "{odd:?}");
    }
    // The listener would have noticed a connection.
    assert!(listener.accept().is_err());
    assert!(rig.asked.lock().unwrap().is_empty(), "not even a name was looked up");
    assert_eq!(rig.said.lock().unwrap().len(), 4);
}

#[test]
fn a_name_that_leads_inside_is_refused_after_it_was_resolved() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    // `localhost` is a name that every machine resolves to an address that is not public: what an attacker's name server would answer.
    for host in ["localhost", "127.0.0.1", "::1", "0.0.0.0", "169.254.169.254", "10.0.0.1", "192.168.1.1", "::ffff:127.0.0.1"] {
        let why = connect_public(host, port, Duration::from_secs(1)).unwrap_err().to_string();
        assert!(why.contains("leads to"), "{host}: {why}");
    }
    assert!(listener.accept().is_err());
}

#[test]
fn a_connection_to_this_computer_is_known_by_its_two_ends() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    assert!(leads_here(&TcpStream::connect(listener.local_addr().unwrap()).unwrap()));
}

#[test]
fn a_connection_ends_when_the_sandbox_is_gone() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let rig = rig(listener.local_addr().unwrap().port());
    let (stream, answer) = ask(&rig, &line("raw", "host.test", 443));
    assert_eq!(answer, "ok\n");
    let (mut host, _) = listener.accept().unwrap();
    drop(stream);
    host.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    assert_eq!(host.read(&mut [0u8; 8]).unwrap(), 0, "the host sees the end");
}

#[test]
fn a_door_that_is_dropped_is_closed() {
    let rig = rig(1);
    let path = rig.door.socket().to_path_buf();
    drop(rig);
    assert!(UnixStream::connect(&path).is_err() && !path.exists());
}
