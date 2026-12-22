//! A connection to a database on another server: two proxies in one process, and a program that takes the place of the database.

use std::{
    net::{TcpListener, TcpStream},
    sync::atomic::AtomicUsize,
};

use azul_storage::testing::TempDir;

use super::*;
use crate::{
    fixtures::HOST,
    peers::hub_tests::{into_a_second_network, list, node, start, Node},
    relay::{
        backend::{BackendKind, ServerLink},
        store::{relay_dir_for, save_config, RelayConfig, RelayMode},
    },
};

/// Says hello, gives back in capitals what it hears, and hangs up after `quit`. It counts its connections.
struct Database {
    port: u16,
    seen: Arc<AtomicUsize>,
}

fn database() -> Database {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&seen);
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            count.fetch_add(1, Ordering::SeqCst);
            thread::spawn(move || talk(&mut stream));
        }
    });
    Database { port, seen }
}

fn talk(stream: &mut TcpStream) {
    let _ = stream.write_all(b"hello");
    let mut buffer = [0u8; 4096];
    while let Ok(count) = stream.read(&mut buffer) {
        if count == 0 || &buffer[..count] == b"quit" {
            return;
        }
        let _ = stream.write_all(&buffer[..count].to_ascii_uppercase());
    }
}

/// The site of `node` has its database at `port` of its own server.
fn bind(node: &Node, port: u16, change: impl FnOnce(&mut RelayConfig)) {
    let mut config = RelayConfig {
        site: HOST.to_string(),
        engine: BackendKind::MySql,
        mode: RelayMode::Text,
        address: Some(format!("mysql://app@127.0.0.1:{port}/app")),
        tls: TlsMode::Disabled,
        lend: true,
        ..RelayConfig::default()
    };
    change(&mut config);
    save_config(&relay_dir_for(node.store.root(), HOST), &config).unwrap();
}

fn two(dir: &TempDir) -> (Node, Node) {
    let (mut a, mut b) = (node(dir, "a", false, ""), node(dir, "b", false, ""));
    start(&mut [&mut a, &mut b]);
    (a, b)
}

fn read_exactly(pipe: &mut Pipe, count: usize) -> Vec<u8> {
    let mut bytes = vec![0u8; count];
    pipe.read_exact(&mut bytes).unwrap();
    bytes
}

#[test]
fn a_server_reaches_the_database_of_another_one_over_their_link() {
    let dir = TempDir::new("pipe");
    let (a, b) = two(&dir);
    let database = database();
    bind(&a, database.port, |_| {});
    let mut pipe = way(b.store.root(), "a").unwrap().open(HOST).unwrap();
    assert_eq!(read_exactly(&mut pipe, 5), b"hello");
    // More than one record in each direction.
    let text = vec![b'x'; 3 * PIECE + 7];
    let mut sent = 0;
    let mut heard = Vec::new();
    while sent < text.len() {
        let end = (sent + 20_000).min(text.len());
        pipe.write_all(&text[sent..end]).unwrap();
        heard.extend(read_exactly(&mut pipe, end - sent));
        sent = end;
    }
    assert_eq!(heard, vec![b'X'; text.len()]);
    pipe.write_all(b"quit").unwrap();
    assert_eq!(pipe.read(&mut [0u8; 10]).unwrap(), 0, "the database hung up");
}

#[test]
fn a_read_whose_time_is_over_loses_nothing() {
    let dir = TempDir::new("pipe");
    let (a, b) = two(&dir);
    let database = database();
    bind(&a, database.port, |_| {});
    let mut pipe = way(b.store.root(), "a").unwrap().open(HOST).unwrap();
    assert_eq!(read_exactly(&mut pipe, 5), b"hello");
    pipe.set_read_time(Duration::from_millis(30));
    for word in [b"one", b"two"] {
        assert_eq!(pipe.read(&mut [0u8; 10]).unwrap_err().kind(), io::ErrorKind::TimedOut);
        pipe.write_all(word).unwrap();
        pipe.set_read_time(Duration::from_secs(10));
        assert_eq!(read_exactly(&mut pipe, 3), word.to_ascii_uppercase());
        pipe.set_read_time(Duration::from_millis(30));
    }
}

#[test]
fn a_database_that_is_not_lent_is_reached_by_nobody() {
    let dir = TempDir::new("pipe");
    let (a, b) = two(&dir);
    let database = database();
    let refused = |site: &str| way(b.store.root(), "a").unwrap().open(site).map(|_| ()).unwrap_err().to_string();
    assert!(refused(HOST).contains("lends no database"), "nothing is bound");
    bind(&a, database.port, |config| config.lend = false);
    assert!(refused(HOST).contains("lends no database"));
    bind(&a, database.port, |config| config.tls = TlsMode::Link(ServerLink { server: "b".to_string(), place: None }));
    assert!(refused(HOST).contains("lends no database"), "it is on its way elsewhere");
    bind(&a, database.port, |config| config.address = Some(format!("mysql://app@192.0.2.1:{}/app", database.port)));
    assert!(refused(HOST).contains("lends no database"), "an address of another machine");
    for site in ["other.example", "../a", "", "a b"] {
        assert!(refused(site).contains("lends no database"), "{site:?}");
    }
    assert_eq!(database.seen.load(Ordering::SeqCst), 0);
    // The answer names what is wrong and not where the database is.
    bind(&a, 1, |_| {});
    let why = refused(HOST);
    assert!(why.contains("does not answer") && !why.contains("127.0.0.1"), "{why}");
}

#[test]
fn a_server_that_leaves_the_network_loses_the_connections_it_has() {
    let dir = TempDir::new("pipe");
    let (a, b) = two(&dir);
    let database = database();
    bind(&a, database.port, |_| {});
    let mut pipe = way(b.store.root(), "a").unwrap().open(HOST).unwrap();
    assert_eq!(read_exactly(&mut pipe, 5), b"hello");
    list(&[&a], &[&a], 2);
    a.hub().look_at_lists();
    // It goes on asking; the server that lends looks at the list between two of its words.
    let end = Instant::now() + Duration::from_secs(20);
    let mut buffer = [0u8; 10];
    while Instant::now() < end && pipe.write_all(b"ping").is_ok() && pipe.read(&mut buffer).is_ok_and(|count| count > 0) {
        thread::sleep(Duration::from_millis(20));
    }
    assert!(Instant::now() < end, "the connection goes on");
    assert!(way(b.store.root(), "a").unwrap().open(HOST).is_err());
}

/// The removal of a database unbinds it on its own server first and makes the last backup after this: nobody writes any more then, also a server
/// that could not be told.
#[test]
fn a_connection_ends_when_the_database_is_lent_no_more() {
    let dir = TempDir::new("pipe");
    let (a, b) = two(&dir);
    let database = database();
    bind(&a, database.port, |_| {});
    let mut pipe = way(b.store.root(), "a").unwrap().open(HOST).unwrap();
    assert_eq!(read_exactly(&mut pipe, 5), b"hello");
    std::fs::remove_file(relay_dir_for(a.store.root(), HOST).join("config.toml")).unwrap();
    let end = Instant::now() + Duration::from_secs(20);
    let mut buffer = [0u8; 10];
    while Instant::now() < end && pipe.write_all(b"ping").is_ok() && pipe.read(&mut buffer).is_ok_and(|count| count > 0) {
        thread::sleep(Duration::from_millis(20));
    }
    assert!(Instant::now() < end, "the connection goes on");
}

#[test]
fn only_the_servers_of_the_one_network_share_a_database() {
    let dir = TempDir::new("pipe");
    let (a, b) = two(&dir);
    bind(&a, database().port, |_| {});
    assert!(way(b.store.root(), "c").unwrap_err().contains("no other server"));
    assert!(way(a.store.root(), "a").unwrap_err().contains("no other server"), "itself");
    into_a_second_network(&a);
    let why = way(b.store.root(), "a").unwrap().open(HOST).map(|_| ()).unwrap_err().to_string();
    assert!(why.contains("more than one network"), "{why}");
    assert!(way(a.store.root(), "b").unwrap_err().contains("more than one network"));
}
