use std::{
    fs,
    net::UdpSocket,
    path::Path,
    sync::{atomic::AtomicUsize, Arc, Mutex},
};

use super::*;
use crate::scratch::Scratch;

const FP: &str = "SHA256:HIZtEQv3FVtQqcVb6wfrN+Z6jPBZCB3ypH9AcjZ0KtU";

fn store(name: &str) -> (Scratch, Store) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-lan-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("nodes")).unwrap();
    (Scratch::new(root.clone()), Store { root })
}

fn found(name: &str, address: &str, port: u16) -> Found {
    Found { address: address.parse().unwrap(), announcement: Announcement { version: "0.2.0".to_string(), ..me(name, port) } }
}

#[test]
fn the_variable_and_the_file_turn_the_lan_off() {
    let (_held, store) = store("off");
    assert!(enabled(&store, None));
    for off in ["off", "0", "false"] {
        assert!(!enabled(&store, Some(off)), "{off}");
    }
    fs::write(store.root.join("ci.toml"), "[lan]\noff = true\n").unwrap();
    assert!(!enabled(&store, None));
    assert!(!enabled(&store, Some("")));
    // the variable is the stronger
    assert!(enabled(&store, Some("on")));
    fs::write(store.root.join("ci.toml"), "[lan]\noff = false\n").unwrap();
    assert!(enabled(&store, None));
    assert_eq!(ssh_port(&store), 22);
    fs::write(store.root.join("ci.toml"), "[lan]\nssh_port = 2222\n").unwrap();
    assert_eq!(ssh_port(&store), 2222);
    fs::write(store.root.join("ci.toml"), "[lan]\nssh_port = 700000\n").unwrap();
    assert_eq!(ssh_port(&store), 22);
    // a file that cannot be read may say that it is off
    for broken in ["this is = not [toml".as_bytes(), b"[lan]\noff = true # \xfc\n"] {
        fs::write(store.root.join("ci.toml"), broken).unwrap();
        assert!(!enabled(&store, None) && enabled(&store, Some("on")));
    }
}

#[test]
fn the_service_answers_with_its_name_and_only_while_an_sshd_runs() {
    let asks = |to: SocketAddr| azlin_lan::discover(&DiscoverSettings { targets: vec![to], bind: SocketAddr::from((Ipv4Addr::LOCALHOST, 0)), wait: Duration::from_millis(500) }).unwrap();
    // The test opens the socket and hands it over. It has only this one, so a service that opened a new one for each round would go silent.
    let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let at = socket.local_addr().unwrap();
    let only = Mutex::new(Some(socket));
    let settings = AnnounceSettings { bind: at, join_group: false, seconds: 1 };
    let (stop, looked) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicUsize::new(0)));
    let serving = {
        let (stop, looked) = (stop.clone(), looked.clone());
        let once = move || only.lock().unwrap().take().ok_or_else(|| io::Error::from(io::ErrorKind::AddrInUse));
        thread::spawn(move || answer("box", SSH_PORT, &settings, &once, &|port| port == SSH_PORT && looked.fetch_add(1, Ordering::Relaxed) < 1_000, &stop))
    };
    // a busy machine may answer after the half second of one question
    let asks_again = || (0..10).map(|_| asks(at)).find(|seen| !seen.is_empty()).unwrap_or_default();
    let seen = asks_again();
    assert_eq!(seen.len(), 1);
    let said = &seen[0].announcement;
    assert_eq!((said.program.as_str(), said.name.as_str(), said.ssh_port, said.version.as_str()), ("azci", "box", 22, crate::update::build().as_str()));
    // it looks again whether an sshd is there: the second round has begun, on a busy machine a little later than after its one second
    let from = std::time::Instant::now();
    while looked.load(Ordering::Relaxed) < 2 {
        assert!(from.elapsed() < Duration::from_secs(60), "it never looked again");
        thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(asks_again().len(), 1, "and goes on answering");
    stop.store(true, Ordering::Relaxed);
    serving.join().unwrap();
    assert!(asks(at).is_empty());
}

/// Without an sshd nobody could add the machine, so the service opens no socket and the port stays free for others.
#[test]
fn a_machine_without_an_sshd_opens_no_socket() {
    let settings = AnnounceSettings { bind: SocketAddr::from((Ipv4Addr::LOCALHOST, 0)), join_group: false, seconds: 1 };
    let (stop, looked) = (AtomicBool::new(false), AtomicUsize::new(0));
    let no_sshd = |_| {
        // one look is enough: the service ends after it
        looked.fetch_add(1, Ordering::Relaxed);
        stop.store(true, Ordering::Relaxed);
        false
    };
    answer("box", SSH_PORT, &settings, &|| panic!("a socket was opened"), &no_sshd, &stop);
    assert_eq!(looked.load(Ordering::Relaxed), 1);
}

#[test]
fn what_answered_is_a_table_that_names_the_nodes_among_them() {
    let (_held, store) = store("table");
    fs::write(store.root.join("nodes/nuc"), "login=me@192.168.1.21\nport=22\nkey=/k\n").unwrap();
    let nodes = [Node::parse("nuc", &fs::read_to_string(store.root.join("nodes/nuc")).unwrap()).unwrap()];
    let list = [found("box", "192.168.1.20", 2222), found("nuc-host", "192.168.1.21", 22)];
    let text = discover_text(&list, &nodes, false, 3);
    let lines: Vec<&str> = text.lines().collect();
    assert!(lines[1].starts_with("box ") && lines[1].contains("192.168.1.20") && lines[1].contains("2222") && lines[1].ends_with(" -"), "{text}");
    assert!(lines[2].starts_with("nuc-host") && lines[2].ends_with(" nuc"), "{text}");
    let json: Value = serde_json::from_str(&discover_text(&list, &nodes, true, 3)).unwrap();
    assert_eq!((json[0]["ssh"].as_u64(), json[0]["node"].is_null(), json[1]["node"].as_str()), (Some(2222), true, Some("nuc")));
    assert!(discover_text(&[], &nodes, false, 3).contains("azci node announce"));
}

#[test]
fn a_name_is_taken_from_the_one_machine_that_announced_it() {
    let two = vec![found("box", "192.168.1.20", 2222), found("nuc", "192.168.1.21", 22)];
    assert_eq!(named(two.clone(), "BOX").unwrap().address.to_string(), "192.168.1.20");
    assert!(named(two.clone(), "pi").unwrap_err().contains("no machine called"));
    let mut same = two;
    same.push(found("box", "192.168.1.66", 22));
    let why = named(same, "box").unwrap_err();
    assert!(why.contains("192.168.1.20") && why.contains("192.168.1.66"), "a name proves nothing: {why}");
}

#[test]
fn a_name_needs_a_host_key_before_anything_is_asked() {
    let (_held, store) = store("target");
    // no key, or none that is one: the error comes before any packet (this test has no network)
    assert!(target("me@box", 22, true, None, &store).unwrap_err().contains("--lan needs --host-key"));
    assert!(target("me@box", 22, true, Some("SHA256:x"), &store).unwrap_err().contains("is not SHA256:"));
    fs::write(store.root.join("ci.toml"), "[lan]\noff = true\n").unwrap();
    assert!(target("me@box", 22, true, Some(FP), &store).unwrap_err().contains("the LAN is off here"));
    // without --lan the address stays what it was
    assert_eq!(target("me@10.0.0.2", 2222, false, Some(FP), &store), Ok(("me@10.0.0.2".to_string(), 2222, None)));
}

#[test]
fn a_wrong_number_of_seconds_is_refused() {
    assert_eq!(seconds(Some(&"5".to_string()), 30, "--wait"), Ok(5));
    for bad in ["0", "31", "x", ""] {
        assert!(seconds(Some(&bad.to_string()), 30, "--wait").unwrap_err().contains("from 1 to 30"), "{bad}");
    }
    assert!(seconds(None, 30, "--wait").is_err());
}
