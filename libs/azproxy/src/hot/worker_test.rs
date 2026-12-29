//! The connections that the hot threads hold, from the outside: a proxy with one site on the loopback.

use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpStream},
    sync::Arc,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use azul_storage::testing::TempDir;

use crate::{
    clock::Clock,
    fixtures::HOST,
    kept::{
        ask::{Class, Door},
        bed::{app_version, at, id, rules, told},
        render::{page, Haste},
        rules::Again,
    },
    kept::Id,
    limits::Limits,
    pki,
    server::{Mode, Server, Shared, Stop, Watch},
    sites::Sites,
    tls::{self, Certificates, Policy},
};

const NOW: u64 = 1_800_000_000;

/// Bytes of a visitor over which the worker panics, in the middle of his turn.
pub(super) const FAULT: &[u8] = b"a fault for the test";

struct Bed {
    addr: SocketAddr,
    stop: Stop,
    watch: Watch,
    thread: Option<JoinHandle<()>>,
    shared: Arc<Shared>,
    _dir: TempDir,
}

/// A proxy whose site has the page `/a` ("small") and the page `/large` (8 MiB) in memory.
fn bed(limits: Limits) -> Bed {
    start(limits, None)
}

fn start(limits: Limits, pki: Option<&pki::Pki>) -> Bed {
    let dir = TempDir::new("hot");
    let site = app_version(&dir, 1);
    let shared = Arc::new(Shared::new(None));
    shared.set_arc(Arc::clone(&site));
    let sites = Arc::new(Sites::new());
    sites.add(HOST, Arc::clone(&shared));
    let mut own = rules(Again::Every(1000));
    own.most_entry = 16 << 20;
    shared.kept.set_rules(&site.root, own);
    let app = told(|request, _| {
        let head = &b"HTTP/1.1 200 OK\r\nContent-Type: image/x\r\n\r\n"[..];
        if request.target == "/large" { [head, &vec![b'z'; 8 << 20]].concat() } else { [head, b"small"].concat() }
    });
    for name in ["/a", "/large"] {
        let door = Door { secure: pki.is_some(), port: 0 };
        page(&shared.kept, &app, &Id { door, ..id(&site, name) }, Class::default(), Haste::Nobody, at(NOW));
    }
    assert_eq!(shared.kept.size().0, 2);
    let clock: Clock = Arc::new(|| NOW);
    let mode = pki.map_or(Mode::Plain, |pki| {
        let certificates = Arc::new(Certificates::new());
        certificates.set(HOST, tls::load(&pki.chain_pem, &pki.key_pem, &Limits::default(), Policy::Hybrid, NOW).unwrap());
        Mode::Tls { config: tls::server_config(Arc::clone(&certificates), Policy::Hybrid).unwrap(), certificates }
    });
    let server = Server::bind_mode("127.0.0.1", 0, mode, sites, limits, clock).unwrap();
    let (addr, stop, watch) = (server.addr(), server.stop_handle(), server.watch());
    Bed { addr, stop, watch, thread: Some(thread::spawn(move || server.run())), shared, _dir: dir }
}

impl Bed {
    fn connect(&self) -> TcpStream {
        let stream = TcpStream::connect(self.addr).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        stream
    }

    fn finish(mut self) {
        self.stop.stop();
        self.thread.take().unwrap().join().unwrap();
    }
}

/// Reads one answer over any stream.
fn read_answer(stream: &mut impl Read) -> (String, Vec<u8>) {
    let (mut head, mut byte) = (Vec::new(), [0u8; 1]);
    while !head.ends_with(b"\r\n\r\n") {
        stream.read_exact(&mut byte).unwrap();
        head.push(byte[0]);
    }
    let head = String::from_utf8(head).unwrap();
    let length: usize = head.lines().find_map(|line| line.strip_prefix("Content-Length: ")).map_or(0, |text| text.parse().unwrap());
    let mut body = vec![0u8; length];
    stream.read_exact(&mut body).unwrap();
    (head, body)
}

fn request(path: &str) -> Vec<u8> {
    format!("GET {path} HTTP/1.1\r\nHost: {HOST}\r\n\r\n").into_bytes()
}

/// Reads one answer with a length.
fn answer(stream: &mut TcpStream) -> (String, usize) {
    let (head, body) = read_answer(stream);
    (head, body.len())
}

#[test]
fn over_tls_the_pages_come_on_one_connection_and_a_client_that_never_shakes_hands_is_dropped() {
    let made = pki::make(&[HOST], pki::LONG, 1);
    let bed = start(Limits { read_seconds: 2, ..Limits::default() }, Some(&made));
    let config = pki::client_config(&made, rustls_rustcrypto::provider_hybrid(), &[&rustls::version::TLS13]);
    let name = rustls::pki_types::ServerName::try_from(HOST.to_string()).unwrap();
    let mut still = bed.connect();
    let mut stream = rustls::StreamOwned::new(rustls::ClientConnection::new(config, name).unwrap(), bed.connect());
    for turn in 0..3 {
        stream.write_all(&request("/a")).unwrap();
        let (head, body) = read_answer(&mut stream);
        assert!(head.starts_with("HTTP/1.1 200") && head.contains("Strict-Transport-Security") && body == b"small", "{turn}: {head}");
        stream.write_all(&request("/large")).unwrap();
        let (_, body) = read_answer(&mut stream);
        assert!(body.len() == 8 << 20 && body.iter().all(|byte| *byte == b'z'));
        stream.write_all(&request("/static/a.css")).unwrap();
        assert_eq!(read_answer(&mut stream).1, b"body{}");
    }
    stream.write_all(format!("GET /a HTTP/1.1\r\nHost: {HOST}\r\nConnection: close\r\n\r\n").as_bytes()).unwrap();
    let mut rest = Vec::new();
    stream.read_to_end(&mut rest).expect("the closing message of TLS came");
    assert!(rest.ends_with(b"small"));
    let mut out = Vec::new();
    let _ = still.read_to_end(&mut out);
    assert!(out.is_empty());
    bed.finish();
}

#[test]
fn many_requests_on_one_connection_are_answered_in_order_also_when_they_come_at_once() {
    let bed = bed(Limits::default());
    bed.shared.traffic.sample(NOW, 0);
    let mut stream = bed.connect();
    for _ in 0..3 {
        stream.write_all(&request("/a")).unwrap();
        let (head, length) = answer(&mut stream);
        assert!(head.starts_with("HTTP/1.1 200 OK") && head.contains("Connection: keep-alive") && length == 5, "{head}");
    }
    // Two hundred at once, in one write that ends in the middle of the last head.
    let many: Vec<u8> = (0..200).flat_map(|_| request("/a")).collect();
    let (first, last) = many.split_at(many.len() - 10);
    stream.write_all(first).unwrap();
    thread::sleep(Duration::from_millis(50));
    stream.write_all(last).unwrap();
    for _ in 0..200 {
        assert_eq!(answer(&mut stream).1, 5);
    }
    thread::sleep(Duration::from_millis(600));
    bed.shared.traffic.sample(NOW + 5, 0);
    assert_eq!(bed.shared.traffic.window(1, 0, NOW + 5).requests, 203, "the counters hear of them");
    stream.write_all(b"GET /a HTTP/1.1\r\nHost: site.example.org\r\nConnection: close\r\n\r\n").unwrap();
    let mut rest = Vec::new();
    stream.read_to_end(&mut rest).unwrap();
    assert!(rest.ends_with(b"small"));
    bed.finish();
}

#[test]
fn connections_that_wait_hold_no_thread_and_no_request_up() {
    let bed = bed(Limits::default());
    let threads = || std::fs::read_dir("/proc/self/task").unwrap().count();
    // A process of the tests may open a thousand files, and each connection has two here.
    let mut held: Vec<TcpStream> = (0..150).map(|_| bed.connect()).collect();
    for stream in &mut held {
        stream.write_all(&request("/a")).unwrap();
    }
    held.iter_mut().for_each(|stream| assert_eq!(answer(stream).1, 5));
    let before = threads();
    held.extend((0..150).map(|_| bed.connect()));
    let mut stream = bed.connect();
    stream.write_all(&request("/a")).unwrap();
    assert_eq!(answer(&mut stream).1, 5);
    // The tests beside this one start threads too, but no hundreds.
    assert!(threads() < before + 100, "{before} threads, then {}", threads());
    assert!(bed.watch.open() >= 300);
    drop(held);
    for _ in 0..100 {
        if bed.watch.open() <= 1 {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    assert!(bed.watch.open() <= 1, "a closed connection gives its place back: {}", bed.watch.open());
    bed.finish();
}

#[test]
fn a_reader_that_is_slow_gets_the_whole_page_and_holds_nobody_up() {
    let bed = bed(Limits::default());
    let mut slow = bed.connect();
    slow.write_all(&request("/large")).unwrap();
    slow.write_all(&request("/a")).unwrap();
    thread::sleep(Duration::from_millis(100));
    let began = Instant::now();
    for _ in 0..50 {
        let mut stream = bed.connect();
        stream.write_all(&request("/a")).unwrap();
        assert_eq!(answer(&mut stream).1, 5);
    }
    assert!(began.elapsed() < Duration::from_secs(10));
    let (head, length) = answer(&mut slow);
    assert!(length == 8 << 20 && head.starts_with("HTTP/1.1 200"), "{head}");
    assert_eq!(answer(&mut slow).1, 5, "and the answer to what it asked meanwhile");
    bed.finish();
}

#[test]
fn a_reader_that_takes_nothing_is_dropped() {
    let bed = bed(Limits { write_seconds: 1, ..Limits::default() });
    let mut stream = bed.connect();
    // More than the buffers of the system hold for a reader that takes nothing.
    (0..8).for_each(|_| stream.write_all(&request("/large")).unwrap());
    let began = Instant::now();
    while bed.watch.open() == 0 && began.elapsed() < Duration::from_secs(10) {
        thread::sleep(Duration::from_millis(1));
    }
    for _ in 0..200 {
        if bed.watch.open() == 0 {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(bed.watch.open(), 0);
    let mut out = Vec::new();
    let _ = stream.read_to_end(&mut out);
    assert!(out.len() < 8 * (8 << 20), "{} bytes", out.len());
    bed.finish();
}

#[test]
fn a_head_that_comes_byte_by_byte_is_answered_and_one_that_never_ends_is_dropped() {
    let bed = bed(Limits { read_seconds: 1, ..Limits::default() });
    let mut stream = bed.connect();
    for byte in request("/a") {
        stream.write_all(&[byte]).unwrap();
        thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(answer(&mut stream).1, 5);
    let mut never = bed.connect();
    let began = Instant::now();
    never.write_all(b"GET /a HTTP/1.1\r\nHost:").unwrap();
    for _ in 0..200 {
        // One byte in a while does not make the time longer.
        if never.write_all(b"x").is_err() {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    let mut out = Vec::new();
    let _ = never.read_to_end(&mut out);
    assert!(out.is_empty() && began.elapsed() < Duration::from_secs(8));
    bed.finish();
}

#[test]
fn a_request_that_the_memory_does_not_answer_has_a_thread_and_the_connection_comes_back() {
    let bed = bed(Limits::default());
    let mut stream = bed.connect();
    for _ in 0..3 {
        stream.write_all(&request("/static/a.css")).unwrap();
        let (head, length) = answer(&mut stream);
        assert!(head.starts_with("HTTP/1.1 200") && head.contains("keep-alive") && length == 6, "{head}");
        stream.write_all(&request("/a")).unwrap();
        assert_eq!(answer(&mut stream).1, 5);
    }
    stream.write_all(b"NONSENSE\r\n\r\n").unwrap();
    let mut out = String::new();
    stream.read_to_string(&mut out).unwrap();
    assert!(out.starts_with("HTTP/1.1 400"), "{out}");
    bed.finish();
}

#[test]
fn more_requests_that_need_a_thread_than_allowed_get_a_503_and_pages_from_memory_go_on() {
    let bed = bed(Limits { requests: 1, ..Limits::default() });
    // A request with a body that does not come holds the one thread: it is answered, and its thread reads for a second what else comes. On a machine with
    // much to do that second can be over before the next request is looked at, so both are asked again until they meet.
    let mut refused = String::new();
    let until = Instant::now() + Duration::from_secs(30);
    while !refused.starts_with("HTTP/1.1 503") && Instant::now() < until {
        let mut holder = bed.connect();
        holder.write_all(format!("GET /static/a.css HTTP/1.1\r\nHost: {HOST}\r\nContent-Length: 5\r\n\r\n").as_bytes()).unwrap();
        let _ = holder.read(&mut [0u8; 12]);
        let mut stream = bed.connect();
        stream.write_all(format!("GET /static/b.js HTTP/1.1\r\nHost: {HOST}\r\nConnection: close\r\n\r\n").as_bytes()).unwrap();
        refused.clear();
        let _ = stream.read_to_string(&mut refused);
    }
    assert!(refused.starts_with("HTTP/1.1 503") && refused.contains("its setting busy-requests"), "{refused}");
    let mut stream = bed.connect();
    stream.write_all(&request("/a")).unwrap();
    assert_eq!(answer(&mut stream).1, 5);
    bed.finish();
}

/// A client that seals its own records: what a program that wants to do harm sends and no TLS library does.
struct Sealer {
    sock: TcpStream,
    key: Vec<u8>,
    iv: Vec<u8>,
    sequence: u64,
}

impl Sealer {
    /// Does a handshake and takes the keys of the connection.
    fn connect(bed: &Bed, pki: &pki::Pki) -> Sealer {
        Sealer::speaking(bed, pki, b"http/1.1")
    }

    fn speaking(bed: &Bed, pki: &pki::Pki, protocol: &[u8]) -> Sealer {
        let mut provider = rustls_rustcrypto::provider_hybrid();
        provider.cipher_suites.retain(|suite| suite.suite() == rustls::CipherSuite::TLS13_AES_256_GCM_SHA384);
        let mut config = (*pki::client_config(pki, provider, &[&rustls::version::TLS13])).clone();
        config.enable_secret_extraction = true;
        config.alpn_protocols = vec![protocol.to_vec()];
        let mut conn = rustls::ClientConnection::new(Arc::new(config), HOST.to_string().try_into().unwrap()).unwrap();
        let mut sock = bed.connect();
        while conn.is_handshaking() || conn.wants_write() {
            conn.complete_io(&mut sock).unwrap();
        }
        let (sequence, secrets) = conn.dangerous_extract_secrets().unwrap().tx;
        let rustls::ConnectionTrafficSecrets::Aes256Gcm { key, iv } = secrets else { panic!("another cipher") };
        Sealer { sock, key: key.as_ref().to_vec(), iv: iv.as_ref().to_vec(), sequence }
    }

    /// One record of application data with this content, which may be nothing.
    fn seal(&mut self, content: &[u8]) -> Vec<u8> {
        let mut nonce = self.iv.clone();
        nonce[4..].iter_mut().zip(self.sequence.to_be_bytes()).for_each(|(byte, part)| *byte ^= part);
        self.sequence += 1;
        let length = u16::try_from(content.len() + 17).unwrap().to_be_bytes();
        let head = [0x17, 3, 3, length[0], length[1]];
        let sealed = azul_crypto::aead::aead_seal_with_nonce(azul_crypto::aead::AeadAlg::Aes256Gcm, &self.key, &nonce, &head, &[content, &[0x17]].concat()).unwrap();
        [&head[..], &sealed].concat()
    }
}

fn fetch_over_tls(bed: &Bed, pki: &pki::Pki, path: &str) -> String {
    let config = pki::client_config(pki, rustls_rustcrypto::provider_hybrid(), &[&rustls::version::TLS13]);
    let mut stream = rustls::StreamOwned::new(rustls::ClientConnection::new(config, HOST.to_string().try_into().unwrap()).unwrap(), bed.connect());
    stream.write_all(&request(path)).unwrap();
    read_answer(&mut stream).0
}

/// A record without content is allowed, and so are a million of them: they carry no text, so a loop that reads until there is some never ends.
/// One such client for each core stood in the way of everybody else.
#[test]
fn a_client_that_sends_records_with_nothing_in_them_holds_up_nobody_and_is_gone() {
    let pki = pki::make(&[HOST], pki::LONG, 1);
    let bed = start(Limits { read_seconds: 600, ..Limits::default() }, Some(&pki));
    // The sealed records are one with a text in them, too: the server reads what this client writes.
    let mut good = Sealer::connect(&bed, &pki);
    let sealed = [good.seal(b""), good.seal(&request("/a")[..10]), good.seal(b""), good.seal(&request("/a")[10..])].concat();
    good.sock.write_all(&sealed).unwrap();
    let mut byte = [0u8; 1];
    good.sock.read_exact(&mut byte).unwrap();
    let cores = thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
    let mut bad: Vec<Sealer> = (0..cores * 2).map(|_| Sealer::connect(&bed, &pki)).collect();
    // Far more than a server reads before it has seen enough, all of it made before the first byte is sent.
    let floods: Vec<Vec<u8>> = bad.iter_mut().map(|one| (0..20_000).flat_map(|_| one.seal(b"")).collect()).collect();
    let threads: Vec<_> = bad
        .into_iter()
        .zip(floods)
        .map(|(mut one, flood)| {
            thread::spawn(move || {
                let _ = one.sock.write_all(&flood);
                // The end, or a broken connection: not the silence of a server that goes on waiting for a request.
                let mut rest = Vec::new();
                match one.sock.read_to_end(&mut rest) {
                    Ok(_) => true,
                    Err(error) => !matches!(error.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut),
                }
            })
        })
        .collect();
    for _ in 0..5 {
        assert!(fetch_over_tls(&bed, &pki, "/a").starts_with("HTTP/1.1 200"));
    }
    assert!(threads.into_iter().all(|one| one.join().unwrap()), "each of them is closed, long before the time of a request is over");
    bed.finish();
}

/// The last request and the goodbye of the TLS layer in one packet, on a socket that stays open: nothing more comes that would wake the thread.
#[test]
fn a_client_that_says_goodbye_with_its_last_request_gets_the_answer_and_the_end() {
    let pki = pki::make(&[HOST], pki::LONG, 1);
    let bed = start(Limits { read_seconds: 600, ..Limits::default() }, Some(&pki));
    let config = pki::client_config(&pki, rustls_rustcrypto::provider_hybrid(), &[&rustls::version::TLS13]);
    let mut stream = rustls::StreamOwned::new(rustls::ClientConnection::new(config, HOST.to_string().try_into().unwrap()).unwrap(), bed.connect());
    stream.write_all(&request("/a")).unwrap();
    assert_eq!(read_answer(&mut stream).1, b"small");
    let mut packet = Vec::new();
    stream.conn.writer().write_all(&request("/a")).unwrap();
    stream.conn.send_close_notify();
    while stream.conn.wants_write() {
        stream.conn.write_tls(&mut packet).unwrap();
    }
    stream.sock.write_all(&packet).unwrap();
    let mut rest = Vec::new();
    while stream.conn.read_tls(&mut stream.sock).expect("the end, and not the silence of a server that waits") > 0 {
        stream.conn.process_new_packets().unwrap();
        let _ = stream.conn.reader().read_to_end(&mut rest);
    }
    assert!(rest.ends_with(b"small"));
    bed.finish();
}

/// The same without the TLS layer: the last request and the end of the client come together.
#[test]
fn a_client_that_closes_its_side_behind_its_last_request_gets_the_answer_and_the_end() {
    let bed = bed(Limits { read_seconds: 600, ..Limits::default() });
    let mut stream = bed.connect();
    stream.write_all(&[request("/a"), request("/a")].concat()).unwrap();
    stream.shutdown(std::net::Shutdown::Write).unwrap();
    let mut all = Vec::new();
    stream.read_to_end(&mut all).expect("the end, and not the silence of a server that waits");
    assert_eq!(String::from_utf8_lossy(&all).matches("HTTP/1.1 200").count(), 2);
    bed.finish();
}

/// A client of HTTP/2 that has shaken hands and said nothing yet.
fn speaker(bed: &Bed, made: &pki::Pki) -> rustls::StreamOwned<rustls::ClientConnection, TcpStream> {
    let mut config = (*pki::client_config(made, rustls_rustcrypto::provider_hybrid(), &[&rustls::version::TLS13])).clone();
    config.alpn_protocols = vec![b"h2".to_vec()];
    let name = rustls::pki_types::ServerName::try_from(HOST.to_string()).unwrap();
    let mut stream = rustls::StreamOwned::new(rustls::ClientConnection::new(Arc::new(config), name).unwrap(), bed.connect());
    while stream.conn.is_handshaking() || stream.conn.wants_write() {
        stream.conn.complete_io(&mut stream.sock).unwrap();
    }
    stream
}

/// Everything that the TLS layer of a client has to send, as one packet.
fn packet(stream: &mut rustls::StreamOwned<rustls::ClientConnection, TcpStream>) -> Vec<u8> {
    let mut packet = Vec::new();
    while stream.conn.wants_write() {
        stream.conn.write_tls(&mut packet).unwrap();
    }
    packet
}

#[test]
fn a_client_of_http_2_that_says_goodbye_with_its_last_request_gets_the_answer_and_the_end() {
    let made = pki::make(&[HOST], pki::LONG, 1);
    let bed = start(Limits { read_seconds: 600, ..Limits::default() }, Some(&made));
    let mut stream = speaker(&bed, &made);
    stream.conn.writer().write_all(&[crate::h2::PREFACE.to_vec(), frame(4, 0, 0, &[]), frame(1, 4 | 1, 1, &asking("GET", "/a", &[]))].concat()).unwrap();
    stream.conn.send_close_notify();
    let bytes = packet(&mut stream);
    stream.sock.write_all(&bytes).unwrap();
    let mut rest = Vec::new();
    while stream.conn.read_tls(&mut stream.sock).expect("the end, and not the silence of a server that waits") > 0 {
        stream.conn.process_new_packets().unwrap();
        let _ = stream.conn.reader().read_to_end(&mut rest);
    }
    assert!(rest.windows(5).any(|part| part == b"small"));
    bed.finish();
}

/// More text than one read takes lies in the TLS layer, and nothing more comes that would wake the thread: the rest of it is read all the same.
#[test]
fn the_requests_behind_a_full_read_are_answered_without_a_further_word_of_the_client() {
    let made = pki::make(&[HOST], pki::LONG, 1);
    let bed = start(Limits::default(), Some(&made));
    let mut stream = speaker(&bed, &made);
    let pad = "x".repeat(300);
    let mut said = [crate::h2::PREFACE.to_vec(), frame(4, 0, 0, &[])].concat();
    let mut streams = Vec::new();
    while said.len() < super::READ_BYTES + 1_500 {
        let stream = u32::try_from(streams.len() * 2 + 1).unwrap();
        said.extend(frame(1, 4 | 1, stream, &asking("GET", "/a", &[("x-pad", &pad)])));
        streams.push(stream);
    }
    // The TLS layer takes 4 KiB at a time: the second record has to come with the end of the first.
    assert!(streams.len() < crate::h2::MOST_STREAMS && said.len() < super::READ_BYTES + 4_000, "{} requests, {} bytes", streams.len(), said.len());
    stream.conn.writer().write_all(&said).unwrap();
    let bytes = packet(&mut stream);
    stream.sock.write_all(&bytes).unwrap();
    let all = answers(&mut stream, &mut crate::h2::hpack::Reader::default(), &streams);
    assert!(all.len() == streams.len() && all.values().all(|(_, body)| body == b"small"));
    bed.finish();
}

/// Whoever has more to do is in two lists, and has one turn in a round all the same.
#[test]
fn a_client_that_asks_without_end_leaves_the_others_their_turn_and_gets_every_answer() {
    let bed = bed(Limits::default());
    let mut busy = bed.connect();
    let mut writer = busy.try_clone().unwrap();
    let count = 5_000;
    let writing = thread::spawn(move || writer.write_all(&request("/a").repeat(count)).unwrap());
    let others = {
        let mut other = bed.connect();
        thread::spawn(move || {
            for _ in 0..50 {
                other.write_all(&request("/a")).unwrap();
                assert_eq!(answer(&mut other).1, 5);
            }
        })
    };
    for number in 0..count {
        let (head, length) = answer(&mut busy);
        assert!(head.starts_with("HTTP/1.1 200") && length == 5, "{number}: {head}");
    }
    writing.join().unwrap();
    others.join().unwrap();
    bed.finish();
}

/// One byte behind an answer is the start of a request, whose time runs: it does not hold the place for as long as a connection that says nothing.
#[test]
fn the_start_of_a_request_behind_an_answer_has_the_time_of_a_request() {
    let bed = bed(Limits { read_seconds: 1, keep_alive_seconds: 600, ..Limits::default() });
    let mut stream = bed.connect();
    stream.write_all(&[&request("/a")[..], b"G"].concat()).unwrap();
    assert_eq!(answer(&mut stream).1, 5);
    let began = Instant::now();
    let mut rest = Vec::new();
    let _ = stream.read_to_end(&mut rest);
    assert!(began.elapsed() < Duration::from_secs(15), "{:?}", began.elapsed());
    bed.finish();
}

/// One frame of HTTP/2.
fn frame(kind: u8, flags: u8, stream: u32, payload: &[u8]) -> Vec<u8> {
    let length = u32::try_from(payload.len()).unwrap().to_be_bytes();
    [&length[1..], &[kind, flags], &stream.to_be_bytes(), payload].concat()
}

/// Reads until every one of `streams` has ended: the status and the headers of each, and its body.
fn answers(stream: &mut impl Read, reader: &mut crate::h2::hpack::Reader, streams: &[u32]) -> std::collections::BTreeMap<u32, (String, Vec<u8>)> {
    let mut found: std::collections::BTreeMap<u32, (String, Vec<u8>)> = std::collections::BTreeMap::new();
    let mut left = streams.to_vec();
    while !left.is_empty() {
        let mut head = [0u8; 9];
        stream.read_exact(&mut head).unwrap();
        let mut payload = vec![0u8; u32::from_be_bytes([0, head[0], head[1], head[2]]) as usize];
        stream.read_exact(&mut payload).unwrap();
        let of = u32::from_be_bytes([head[5], head[6], head[7], head[8]]);
        match head[3] {
            0 => found.get_mut(&of).unwrap().1.extend_from_slice(&payload),
            1 => {
                let fields = reader.read(&payload, 1 << 20).unwrap().unwrap();
                let lines = fields.iter().map(|(name, value)| format!("{}: {}\n", String::from_utf8_lossy(name), String::from_utf8_lossy(value))).collect();
                found.insert(of, (lines, Vec::new()));
            }
            4 | 8 => continue,
            kind => panic!("a frame of the kind {kind} for {of}: {payload:?}"),
        }
        if head[4] & 1 != 0 {
            left.retain(|one| *one != of);
        }
    }
    found
}

/// What a browser does: HTTP/2 chosen in the handshake, several requests at once, pages from memory and files from the disk, and a second
/// connection for which its ticket spares the certificate.
#[test]
fn a_browser_gets_everything_over_one_connection_of_http_2_and_comes_back_with_a_ticket() {
    let made = pki::make(&[HOST], pki::LONG, 1);
    let bed = start(Limits::default(), Some(&made));
    let mut config = (*pki::client_config(&made, rustls_rustcrypto::provider_hybrid(), &[&rustls::version::TLS13])).clone();
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    let config = Arc::new(config);
    let get = |stream: u32, path: &str| {
        let mut block = Vec::new();
        for (name, value) in [(":method", "GET"), (":scheme", "https"), (":path", path), (":authority", HOST), ("accept-encoding", "gzip, br")] {
            crate::h2::hpack::field(&mut block, name, value.as_bytes());
        }
        frame(1, 4 | 1, stream, &block)
    };
    for (turn, kind) in [rustls::HandshakeKind::Full, rustls::HandshakeKind::Resumed].into_iter().enumerate() {
        let name = rustls::pki_types::ServerName::try_from(HOST.to_string()).unwrap();
        let mut stream = rustls::StreamOwned::new(rustls::ClientConnection::new(Arc::clone(&config), name).unwrap(), bed.connect());
        let mut reader = crate::h2::hpack::Reader::default();
        // Room for the large page: 16 MiB for each answer and for the connection.
        let room = (16u32 << 20).to_be_bytes();
        let mut first = crate::h2::PREFACE.to_vec();
        first.extend(frame(4, 0, 0, &[&[0, 4][..], &room].concat()));
        first.extend(frame(8, 0, 0, &room));
        first.extend([get(1, "/a"), get(3, "/large"), get(5, "/static/a.css"), get(7, "/nothing-here.css")].concat());
        stream.write_all(&first).unwrap();
        let all = answers(&mut stream, &mut reader, &[1, 3, 5, 7]);
        assert_eq!(stream.conn.alpn_protocol(), Some(&b"h2"[..]));
        assert_eq!(stream.conn.handshake_kind(), Some(kind), "connection {turn}");
        assert!(all[&1].0.starts_with(":status: 200\n") && all[&1].0.contains("strict-transport-security: ") && all[&1].0.contains("\nage: ") && all[&1].1 == b"small", "{:?}", all[&1]);
        assert!(all[&3].1.len() == 8 << 20 && all[&3].1.iter().all(|byte| *byte == b'z'));
        assert_eq!(all[&5].1, b"body{}");
        assert!(!all[&7].0.starts_with(":status: 200"), "{}", all[&7].0);
        // The connection is there for the next one, also after a thread has answered on it.
        stream.write_all(&get(9, "/a")).unwrap();
        assert_eq!(answers(&mut stream, &mut reader, &[9])[&9].1, b"small");
    }
    bed.finish();
}

/// The start of a request that never comes whole holds its place no longer than a connection that says nothing.
#[test]
fn a_client_of_http_2_that_goes_silent_in_the_middle_of_its_headers_is_dropped() {
    let made = pki::make(&[HOST], pki::LONG, 1);
    let bed = start(Limits { read_seconds: 1, keep_alive_seconds: 1, ..Limits::default() }, Some(&made));
    let mut config = (*pki::client_config(&made, rustls_rustcrypto::provider_hybrid(), &[&rustls::version::TLS13])).clone();
    config.alpn_protocols = vec![b"h2".to_vec()];
    let name = rustls::pki_types::ServerName::try_from(HOST.to_string()).unwrap();
    let mut stream = rustls::StreamOwned::new(rustls::ClientConnection::new(Arc::new(config), name).unwrap(), bed.connect());
    // The headers of a request without their end, and nothing more.
    stream.write_all(&[crate::h2::PREFACE.to_vec(), frame(4, 0, 0, &[]), frame(1, 0, 1, b"\x82")].concat()).unwrap();
    let mut rest = Vec::new();
    let began = Instant::now();
    let _ = stream.read_to_end(&mut rest);
    assert!(began.elapsed() < Duration::from_secs(15), "{:?}", began.elapsed());
    bed.finish();
}

/// No room for an answer at first, and then one byte of it now and then: each byte is progress, and the page would be held for weeks.
#[test]
fn a_client_of_http_2_that_makes_room_byte_by_byte_is_dropped() {
    let made = pki::make(&[HOST], pki::LONG, 1);
    let bed = start(Limits { write_seconds: 1, read_seconds: 600, keep_alive_seconds: 600, ..Limits::default() }, Some(&made));
    let mut client = Sealer::speaking(&bed, &made, b"h2");
    let first = [crate::h2::PREFACE.to_vec(), frame(4, 0, 0, &[0, 4, 0, 0, 0, 0]), frame(1, 4 | 1, 1, &asking("GET", "/large", &[]))].concat();
    let sealed = client.seal(&first);
    client.sock.write_all(&sealed).unwrap();
    let began = Instant::now();
    while bed.watch.open() > 0 && began.elapsed() < Duration::from_secs(15) {
        let more = client.seal(&frame(8, 0, 1, &1u32.to_be_bytes()));
        let _ = client.sock.write_all(&more);
        thread::sleep(Duration::from_millis(100));
    }
    assert!(began.elapsed() < Duration::from_secs(10), "{:?}", began.elapsed());
    bed.finish();
}

/// The headers of a request of HTTP/2.
fn asking(method: &str, path: &str, more: &[(&str, &str)]) -> Vec<u8> {
    let mut block = Vec::new();
    for (name, value) in [(":method", method), (":scheme", "https"), (":path", path), (":authority", HOST)].iter().chain(more) {
        crate::h2::hpack::field(&mut block, name, value.as_bytes());
    }
    block
}

/// A browser asks for all pictures of a page at once. Few of them have a thread at the same moment, and none is refused for it.
#[test]
fn many_files_at_once_over_one_connection_wait_for_each_other_and_all_come() {
    let made = pki::make(&[HOST], pki::LONG, 1);
    let bed = start(Limits { requests: 8, ..Limits::default() }, Some(&made));
    let mut config = (*pki::client_config(&made, rustls_rustcrypto::provider_hybrid(), &[&rustls::version::TLS13])).clone();
    config.alpn_protocols = vec![b"h2".to_vec()];
    let name = rustls::pki_types::ServerName::try_from(HOST.to_string()).unwrap();
    let mut stream = rustls::StreamOwned::new(rustls::ClientConnection::new(Arc::new(config), name).unwrap(), bed.connect());
    let streams: Vec<u32> = (0..60).map(|n| n * 2 + 1).collect();
    let mut first = [crate::h2::PREFACE.to_vec(), frame(4, 0, 0, &[])].concat();
    // A range is answered by a thread, never from memory.
    streams.iter().for_each(|stream| first.extend(frame(1, 4 | 1, *stream, &asking("GET", "/static/a.css", &[("range", "bytes=0-")]))));
    stream.write_all(&first).unwrap();
    let all = answers(&mut stream, &mut crate::h2::hpack::Reader::default(), &streams);
    assert!(all.values().all(|(head, body)| head.starts_with(":status: 206") && body == b"body{}"), "{all:?}");
    bed.finish();
}

/// An upload in whole records with a pause behind each, as a client sends it that waits for room: a record is larger than one look at the socket.
#[test]
fn an_upload_in_bursts_does_not_look_like_a_client_that_says_nothing() {
    let made = pki::make(&[HOST], pki::LONG, 1);
    let bed = start(Limits::default(), Some(&made));
    let mut client = Sealer::speaking(&bed, &made, b"h2");
    let first = [crate::h2::PREFACE.to_vec(), frame(4, 0, 0, &[]), frame(1, 4, 1, &asking("POST", "/upload", &[("content-length", "819200")]))].concat();
    let sealed = client.seal(&first);
    client.sock.write_all(&sealed).unwrap();
    // 800 KiB: less than the room of the connection, so nothing has to be read for it.
    for _ in 0..50 {
        let record = client.seal(&frame(0, 0, 1, &[7u8; 16_375]));
        client.sock.write_all(&record).unwrap();
        thread::sleep(Duration::from_millis(5));
    }
    client.sock.set_read_timeout(Some(Duration::from_millis(500))).unwrap();
    let mut buffer = vec![0u8; 65_536];
    let end = loop {
        match client.sock.read(&mut buffer) {
            Ok(0) => break "closed".to_string(),
            Ok(_) => {}
            Err(error) => break format!("{:?}", error.kind()),
        }
    };
    assert_eq!(end, "WouldBlock", "the connection is there still");
    bed.finish();
}

#[test]
fn a_fault_over_one_visitor_closes_his_connection_and_the_others_of_the_thread_stay() {
    let bed = bed(Limits::default());
    // More than there are threads, so that some are on the thread that has the fault, and fewer than one address may have.
    let mut others: Vec<TcpStream> = (0..24).map(|_| bed.connect()).collect();
    for stream in &mut others {
        stream.write_all(&request("/a")).unwrap();
        assert_eq!(answer(stream).1, 5);
    }
    let mut one = bed.connect();
    one.write_all(FAULT).unwrap();
    let (mut rest, asked) = (Vec::new(), Instant::now());
    // A connection that is reset is closed too.
    let _ = one.read_to_end(&mut rest);
    assert!(rest.is_empty() && asked.elapsed() < Duration::from_secs(5), "it is closed at once: {rest:?}, {:?}", asked.elapsed());
    for (at, stream) in others.iter_mut().enumerate() {
        stream.write_all(&request("/a")).unwrap();
        assert_eq!(stream.peek(&mut [0]).ok(), Some(1), "connection {at} is open");
        assert_eq!(answer(stream).1, 5);
    }
    drop(others);
    bed.finish();
}
