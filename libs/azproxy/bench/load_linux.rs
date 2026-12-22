use std::{
    collections::HashMap,
    io::{self, Read, Write},
    mem::MaybeUninit,
    net::{SocketAddr, TcpStream},
    os::fd::OwnedFd,
    path::Path,
    sync::{Arc, Barrier},
    thread,
    time::{Duration, Instant},
};

use azproxy::{
    kept::{
        ask::Ask,
        disk,
        serve::Seat,
    },
    server::Shared,
    site::Site,
    sites::Sites,
    store::Store,
};
use rustix::event::epoll::{self, CreateFlags, Event, EventData, EventFlags};
use rustls::{
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    pki_types::{CertificateDer, ServerName, UnixTime},
    ClientConfig, ClientConnection, DigitallySignedStruct, SignatureScheme,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    /// One request after the other on open connections.
    Keep,
    /// The same with the tag of the page: the answer is a 304.
    Same,
    /// A connection for each request, with a whole handshake.
    New,
    /// A connection for each request, with the ticket of the one before.
    Resume,
}

#[derive(Clone, Debug)]
struct Plan {
    address: SocketAddr,
    host: String,
    path: String,
    tls: bool,
    mode: Mode,
    connections: usize,
    threads: usize,
    cores: Vec<usize>,
    seconds: u64,
    encoding: String,
    pid: Option<u32>,
}

/// The server of a bench has a certificate that nobody signed: who it is does not matter here.
#[derive(Debug)]
struct Anybody;

impl ServerCertVerifier for Anybody {
    fn verify_server_cert(&self, _: &CertificateDer<'_>, _: &[CertificateDer<'_>], _: &ServerName<'_>, _: &[u8], _: UnixTime) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(&self, _: &[u8], _: &CertificateDer<'_>, _: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(&self, _: &[u8], _: &CertificateDer<'_>, _: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![SignatureScheme::ED25519, SignatureScheme::ECDSA_NISTP256_SHA256, SignatureScheme::ECDSA_NISTP384_SHA384, SignatureScheme::RSA_PSS_SHA256]
    }
}

fn client(resumes: bool) -> Arc<ClientConfig> {
    let mut config = ClientConfig::builder_with_provider(Arc::new(rustls_rustcrypto::provider_hybrid()))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .expect("TLS 1.3")
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Anybody))
        .with_no_client_auth();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    if !resumes {
        config.resumption = rustls::client::Resumption::disabled();
    }
    Arc::new(config)
}

/// One connection: what it still has to send, and how much of the answer is to come.
struct Conn {
    sock: TcpStream,
    tls: Option<ClientConnection>,
    out: Vec<u8>,
    out_at: usize,
    head: Vec<u8>,
    left: Option<usize>,
    asked: Instant,
    writes: bool,
}

struct Worker<'a> {
    plan: &'a Plan,
    request: &'a [u8],
    config: Option<Arc<ClientConfig>>,
    epoll: OwnedFd,
    conns: HashMap<u64, Conn>,
    next: u64,
    done: u64,
    bytes: u64,
    times: Vec<u32>,
    resumed: u64,
}

fn blocked(error: &io::Error) -> bool {
    matches!(error.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted)
}

impl Worker<'_> {
    fn open(&mut self) -> io::Result<()> {
        let sock = TcpStream::connect(self.plan.address)?;
        sock.set_nodelay(true)?;
        sock.set_nonblocking(true)?;
        let tls = match &self.config {
            Some(config) => Some(ClientConnection::new(Arc::clone(config), ServerName::try_from(self.plan.host.clone()).map_err(io::Error::other)?).map_err(io::Error::other)?),
            None => None,
        };
        self.next += 1;
        epoll::add(&self.epoll, &sock, EventData::new_u64(self.next), EventFlags::IN | EventFlags::OUT)?;
        let mut conn = Conn { sock, tls, out: self.request.to_vec(), out_at: 0, head: Vec::new(), left: None, asked: Instant::now(), writes: true };
        if let Some(tls) = &mut conn.tls {
            tls.writer().write_all(self.request)?;
            conn.out.clear();
        }
        self.conns.insert(self.next, conn);
        Ok(())
    }

    /// Gives a connection its turn; `true` when it is over.
    fn turn(&mut self, key: u64, buffer: &mut [u8]) -> io::Result<bool> {
        let Some(conn) = self.conns.get_mut(&key) else { return Ok(false) };
        loop {
            // Everything that waits goes out first.
            let mut full = false;
            if let Some(tls) = &mut conn.tls {
                while tls.wants_write() {
                    match tls.write_tls(&mut conn.sock) {
                        Ok(_) => {}
                        Err(error) if blocked(&error) => {
                            full = true;
                            break;
                        }
                        Err(error) => return Err(error),
                    }
                }
            } else {
                while conn.out_at < conn.out.len() {
                    match conn.sock.write(&conn.out[conn.out_at..]) {
                        Ok(count) => conn.out_at += count,
                        Err(error) if blocked(&error) => {
                            full = true;
                            break;
                        }
                        Err(error) => return Err(error),
                    }
                }
            }
            if conn.writes != full {
                conn.writes = full;
                epoll::modify(&self.epoll, &conn.sock, EventData::new_u64(key), if full { EventFlags::IN | EventFlags::OUT } else { EventFlags::IN })?;
            }
            let count = match &mut conn.tls {
                None => match conn.sock.read(buffer) {
                    Ok(count) => count,
                    Err(error) if blocked(&error) => return Ok(false),
                    Err(error) => return Err(error),
                },
                Some(tls) => match tls.reader().read(buffer) {
                    Ok(count) => count,
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                        match tls.read_tls(&mut conn.sock) {
                            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                            Ok(_) => {}
                            Err(error) if blocked(&error) => return Ok(false),
                            Err(error) => return Err(error),
                        }
                        tls.process_new_packets().map_err(io::Error::other)?;
                        continue;
                    }
                    Err(error) => return Err(error),
                },
            };
            if count == 0 {
                return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "the server closed the connection"));
            }
            self.bytes += count as u64;
            let mut part = &buffer[..count];
            if conn.left.is_none() {
                conn.head.extend_from_slice(part);
                let Some(end) = conn.head.windows(4).position(|window| window == b"\r\n\r\n") else { continue };
                let wanted: &[u8] = if self.plan.mode == Mode::Same { b"HTTP/1.1 304" } else { b"HTTP/1.1 200" };
                if !conn.head.starts_with(wanted) {
                    return Err(io::Error::other(format!("another answer: {}", String::from_utf8_lossy(&conn.head[..conn.head.len().min(200)]))));
                }
                let length = std::str::from_utf8(&conn.head[..end]).ok().and_then(|head| head.split("\r\n").find_map(|line| line.strip_prefix("Content-Length: "))).and_then(|text| text.parse().ok()).unwrap_or(0usize);
                let came = conn.head.len() - end - 4;
                conn.head.clear();
                conn.left = Some(length.checked_sub(came).ok_or_else(|| io::Error::other("more bytes than announced"))?);
                part = &[];
            }
            let left = conn.left.unwrap_or(0).checked_sub(part.len()).ok_or_else(|| io::Error::other("more bytes than announced"))?;
            conn.left = Some(left);
            if left > 0 {
                continue;
            }
            self.done += 1;
            self.times.push(u32::try_from(conn.asked.elapsed().as_micros()).unwrap_or(u32::MAX));
            if matches!(self.plan.mode, Mode::New | Mode::Resume) {
                self.resumed += u64::from(conn.tls.as_ref().is_some_and(|tls| tls.handshake_kind() == Some(rustls::HandshakeKind::Resumed)));
                return Ok(true);
            }
            conn.left = None;
            conn.asked = Instant::now();
            match &mut conn.tls {
                Some(tls) => tls.writer().write_all(self.request)?,
                None => conn.out_at = 0,
            }
        }
    }

    fn run(&mut self, connections: usize, start: &Barrier) -> io::Result<()> {
        for _ in 0..connections {
            self.open()?;
        }
        let mut buffer = vec![0u8; 256 * 1024];
        // The first second fills the caches and does the handshakes: it does not count.
        let mut counts = false;
        start.wait();
        let began = Instant::now();
        let (warm, end) = (began + Duration::from_secs(1), began + Duration::from_secs(1 + self.plan.seconds));
        loop {
            let now = Instant::now();
            if !counts && now >= warm {
                counts = true;
                (self.done, self.bytes, self.resumed) = (0, 0, 0);
                self.times.clear();
            }
            if now >= end {
                return Ok(());
            }
            let mut room = [const { MaybeUninit::<Event>::uninit() }; 256];
            let wait = rustix::event::Timespec { tv_sec: 0, tv_nsec: 50_000_000 };
            let events = match epoll::wait(&self.epoll, &mut room[..], Some(&wait)) {
                Ok((events, _)) => events,
                Err(rustix::io::Errno::INTR) => continue,
                Err(error) => return Err(error.into()),
            };
            let keys: Vec<u64> = events.iter().map(|event| { let data = event.data; data.u64() }).collect();
            for key in keys {
                if self.turn(key, &mut buffer)? {
                    self.conns.remove(&key);
                    self.open()?;
                }
            }
        }
    }
}

/// The CPU time of a process so far: its own, and the one of the system for it, in seconds.
fn cpu(pid: u32) -> (f64, f64) {
    let text = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
    let fields: Vec<&str> = text.rsplit(')').next().unwrap_or("").split_whitespace().collect();
    let ticks = |at: usize| fields.get(at).and_then(|text| text.parse::<f64>().ok()).unwrap_or(0.0) / 100.0;
    (ticks(11), ticks(12))
}

fn pin(core: Option<&usize>) {
    if let Some(core) = core {
        let mut set = rustix::thread::CpuSet::new();
        set.set(*core);
        let _ = rustix::thread::sched_setaffinity(None, &set);
    }
}

fn request(plan: &Plan, tag: &str) -> Vec<u8> {
    let tag = if tag.is_empty() { String::new() } else { format!("If-None-Match: {tag}\r\n") };
    // What a browser sends, so that the server reads as much as in life.
    format!("GET {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Safari/537.36\r\nAccept: text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,*/*;q=0.8\r\nAccept-Language: de-DE,de;q=0.9,en;q=0.8\r\nAccept-Encoding: {}\r\nSec-Fetch-Dest: document\r\nSec-Fetch-Mode: navigate\r\n{tag}\r\n", plan.path, plan.host, plan.encoding).into_bytes()
}

/// The tag and the size of the page, asked for once.
fn first(plan: &Plan) -> io::Result<(String, usize)> {
    let mut sock = TcpStream::connect(plan.address)?;
    let ask = request(plan, "");
    let mut head = Vec::new();
    let mut read = |stream: &mut dyn Read| -> io::Result<()> {
        let mut byte = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            stream.read_exact(&mut byte)?;
            head.push(byte[0]);
        }
        Ok(())
    };
    if plan.tls {
        let mut conn = ClientConnection::new(client(false), ServerName::try_from(plan.host.clone()).map_err(io::Error::other)?).map_err(io::Error::other)?;
        let mut stream = rustls::Stream::new(&mut conn, &mut sock);
        stream.write_all(&ask)?;
        read(&mut stream)?;
    } else {
        sock.write_all(&ask)?;
        read(&mut sock)?;
    }
    let head = String::from_utf8_lossy(&head).into_owned();
    let value = |name: &str| head.split("\r\n").find_map(|line| line.strip_prefix(name)).unwrap_or("").to_string();
    Ok((value("ETag: "), value("Content-Length: ").parse().unwrap_or(0)))
}

fn load_average() -> String {
    std::fs::read_to_string("/proc/loadavg").unwrap_or_default().split_whitespace().next().unwrap_or("?").to_string()
}

fn ask(plan: &Plan) -> io::Result<()> {
    let (tag, size) = first(plan)?;
    let request = request(plan, if plan.mode == Mode::Same { &tag } else { "" });
    let start = Barrier::new(plan.threads + 1);
    let before_load = load_average();
    let (results, (user, system), took) = thread::scope(|scope| {
        let handles: Vec<_> = (0..plan.threads)
            .map(|at| {
                let (request, start) = (&request, &start);
                scope.spawn(move || {
                    pin(plan.cores.get(at % plan.cores.len().max(1)));
                    let share = plan.connections / plan.threads + usize::from(at < plan.connections % plan.threads);
                    let mut worker = Worker { plan, request, config: plan.tls.then(|| client(plan.mode == Mode::Resume)), epoll: epoll::create(CreateFlags::CLOEXEC)?, conns: HashMap::new(), next: 0, done: 0, bytes: 0, times: Vec::new(), resumed: 0 };
                    worker.run(share, start)?;
                    Ok((worker.done, worker.bytes, worker.times, worker.resumed))
                })
            })
            .collect();
        start.wait();
        thread::sleep(Duration::from_secs(1));
        let (began, first) = (Instant::now(), plan.pid.map(cpu));
        thread::sleep(Duration::from_secs(plan.seconds));
        let (took, last) = (began.elapsed().as_secs_f64(), plan.pid.map(cpu));
        let results: Vec<io::Result<(u64, u64, Vec<u32>, u64)>> = handles.into_iter().map(|handle| handle.join().expect("a thread of the client")).collect();
        let used = first.zip(last).map(|(first, last)| (last.0 - first.0, last.1 - first.1)).unwrap_or((0.0, 0.0));
        (results, used, took)
    });
    let (mut done, mut bytes, mut times, mut resumed) = (0, 0, Vec::new(), 0);
    for result in results {
        let (one, two, three, four) = result?;
        (done, bytes, resumed) = (done + one, bytes + two, resumed + four);
        times.extend(three);
    }
    times.sort_unstable();
    let at = |share: f64| times.get(((times.len() as f64 * share) as usize).min(times.len().saturating_sub(1))).copied().unwrap_or(0);
    let each = |seconds: f64| if done == 0 { 0.0 } else { seconds * 1e6 / done as f64 };
    println!(
        "{}",
        serde_json::json!({
            "path": plan.path, "bytes": size, "tls": plan.tls, "mode": format!("{:?}", plan.mode), "connections": plan.connections, "client_threads": plan.threads,
            "requests": done, "per_second": (done as f64 / plan.seconds as f64).round(), "mbit_per_second": (bytes as f64 * 8.0 / 1e6 / plan.seconds as f64).round(),
            "p50_us": at(0.5), "p99_us": at(0.99), "resumed": resumed, "server_cores_used": ((user + system) / took * 100.0).round() / 100.0,
            "user_us_each": (each(user) * 100.0).round() / 100.0, "system_us_each": (each(system) * 100.0).round() / 100.0, "load_before": before_load, "load_after": load_average(),
        })
    );
    Ok(())
}

/// The time of `work`, in nanoseconds for one turn: the best of ten, so that a busy machine says the least wrong.
fn time(turns: u32, mut work: impl FnMut()) -> f64 {
    (0..10)
        .map(|_| {
            let began = Instant::now();
            (0..turns).for_each(|_| work());
            began.elapsed().as_nanos() as f64 / f64::from(turns)
        })
        .fold(f64::INFINITY, f64::min)
}

/// Two ends of TLS 1.3 in memory, after their handshake.
fn pair(host: &str) -> (ClientConnection, rustls::ServerConnection) {
    use azproxy::{certs, limits::Limits, selfsigned, tls};
    let bundle = selfsigned::make(host, azproxy::clock::now(), &mut azul_crypto::rng::OsRng).expect("a certificate");
    let (chain, key) = certs::split_bundle(&bundle, &Limits::default()).expect("a certificate and its key");
    let loaded = tls::load(&chain, &key, &Limits::default(), tls::Policy::Hybrid, azproxy::clock::now()).expect("a certificate");
    let mut config = rustls::ServerConfig::builder_with_provider(Arc::new(rustls_rustcrypto::provider_hybrid())).with_protocol_versions(&[&rustls::version::TLS13]).expect("TLS 1.3").with_no_client_auth().with_cert_resolver(Arc::new(rustls::sign::SingleCertAndKey::from((*loaded.key).clone())));
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    let mut server = rustls::ServerConnection::new(Arc::new(config)).expect("a server");
    let mut client = ClientConnection::new(client(false), ServerName::try_from(host.to_string()).expect("a name")).expect("a client");
    let mut wire = Vec::new();
    for _ in 0..10 {
        wire.clear();
        while client.wants_write() {
            client.write_tls(&mut wire).expect("memory");
        }
        let mut left = &wire[..];
        while !left.is_empty() {
            server.read_tls(&mut left).expect("memory");
            server.process_new_packets().expect("the handshake");
        }
        wire.clear();
        while server.wants_write() {
            server.write_tls(&mut wire).expect("memory");
        }
        let mut left = &wire[..];
        while !left.is_empty() {
            client.read_tls(&mut left).expect("memory");
            client.process_new_packets().expect("the handshake");
        }
    }
    assert!(!client.is_handshaking() && !server.is_handshaking());
    (client, server)
}

/// The price of each part of an answer, without a socket.
fn parts(root: &str, host: &str, path: &str) {
    let store = Store::new(Path::new(root)).site(host).expect("a site");
    let folder = store.current().expect("a version").expect("a live version");
    let site = Arc::new(Site::load(&folder).expect("the version loads"));
    let (shared, sites, now) = (Arc::new(Shared::new(None)), Sites::new(), azproxy::clock::now());
    shared.set_arc(Arc::clone(&site));
    sites.add(host, Arc::clone(&shared));
    assert!(disk::load(&shared.kept, store.root(), &site.root, now) > 0, "no page on the disk of {root}");
    let secure = shared.kept.view().pages.iter().any(|(_, page)| page.copies.iter().any(|copy| copy.class.door.secure));
    let plan = Plan { address: ([127, 0, 0, 1], 1).into(), host: host.to_string(), path: path.to_string(), tls: secure, mode: Mode::Keep, connections: 1, threads: 1, cores: Vec::new(), seconds: 1, encoding: "gzip, deflate, br, zstd".to_string(), pid: None };
    let ask = request(&plan, "");
    let head = &ask[..ask.len() - 4];
    let (mut seat, mut out) = (Seat::default(), Vec::with_capacity(4096));
    let mut body = Vec::new();
    if let Some(given) = seat.give(&sites, head, secure.then_some(host), secure, secure, now, true, &mut out) {
        body = given.body.map(|body| body.to_vec()).unwrap_or_default();
    }
    assert!(!out.is_empty(), "the page is not given from memory");
    let answer = [&out[..], &body].concat();
    let end = time(100_000, || {
        std::hint::black_box(azproxy::http::head_end(std::hint::black_box(&ask)));
    });
    let read = time(100_000, || {
        std::hint::black_box(Ask::read(std::hint::black_box(head)));
    });
    let give = time(100_000, || {
        out.clear();
        std::hint::black_box(seat.give(&sites, std::hint::black_box(head), secure.then_some(host), secure, secure, now, true, &mut out));
    });
    let (mut client, mut server) = pair(host);
    let mut wire = Vec::with_capacity(64 * 1024);
    let seal = time(2_000, || {
        wire.clear();
        server.writer().write_all(&answer).expect("room");
        while server.wants_write() {
            server.write_tls(&mut wire).expect("memory");
        }
    });
    let requests: Vec<Vec<u8>> = (0..20_000)
        .map(|_| {
            let mut sealed = Vec::new();
            client.writer().write_all(&ask).expect("room");
            while client.wants_write() {
                client.write_tls(&mut sealed).expect("memory");
            }
            sealed
        })
        .collect();
    let mut next = requests.iter();
    let mut plain = [0u8; 4096];
    let open = time(2_000, || {
        let mut left = &next.next().expect("enough requests")[..];
        server.read_tls(&mut left).expect("memory");
        server.process_new_packets().expect("a request");
        let _ = server.reader().read(&mut plain).expect("a request");
    });
    println!(
        "{}",
        serde_json::json!({
            "path": path, "answer_bytes": answer.len(), "tls_seal_us": (seal / 10.0).round() / 100.0, "tls_open_us": (open / 10.0).round() / 100.0,
            "http_us": ((end + read) / 10.0).round() / 100.0, "lookup_and_head_us": ((give - read).max(0.0) / 10.0).round() / 100.0,
        })
    );
}

fn number(text: &str) -> usize {
    text.parse().unwrap_or_else(|_| panic!("{text:?} is no number"))
}

/// `8-15` or `0,2,4`.
fn list(text: &str) -> Vec<usize> {
    text.split(',').filter(|part| !part.is_empty()).flat_map(|part| part.split_once('-').map_or_else(|| number(part)..=number(part), |(from, to)| number(from)..=number(to))).collect()
}

pub fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["parts", root, host, path] => parts(root, host, path),
        ["ask", address, host, path, rest @ ..] => {
            let mut plan = Plan { address: address.parse().expect("ADDRESS is IP:PORT"), host: (*host).to_string(), path: (*path).to_string(), tls: true, mode: Mode::Keep, connections: 100, threads: 4, cores: Vec::new(), seconds: 5, encoding: "gzip, deflate, br, zstd".to_string(), pid: None };
            for word in rest {
                let (name, value) = word.split_once('=').expect("name=value");
                match name {
                    "tls" => plan.tls = value == "1",
                    "mode" => plan.mode = match value { "keep" => Mode::Keep, "304" => Mode::Same, "new" => Mode::New, "resume" => Mode::Resume, _ => panic!("mode is keep, 304, new or resume") },
                    "connections" => plan.connections = number(value),
                    "threads" => plan.threads = number(value).max(1),
                    "cores" => plan.cores = list(value),
                    "seconds" => plan.seconds = number(value) as u64,
                    "encoding" => plan.encoding = value.to_string(),
                    "pid" => plan.pid = value.parse().ok(),
                    _ => panic!("{name} is no setting"),
                }
            }
            if let Err(error) = ask(&plan) {
                eprintln!("the run ended: {error}");
                std::process::exit(1);
            }
        }
        _ => {
            eprintln!("load ask ADDRESS HOST PATH [name=value ...] | load parts ROOT HOST PATH");
            std::process::exit(2);
        }
    }
}
