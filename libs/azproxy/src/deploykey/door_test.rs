use std::{
    io::Read,
    net::{SocketAddr, TcpStream},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    thread::JoinHandle,
};

use azul_crypto::rng::OsRng;

use super::*;
use crate::{
    clock::Clock,
    deploykey::{
        bed::{roomy, Bed, CLOSED, NOW, WIDER},
        list::May,
        owner::{Change, Wish},
        ticket::Ticket,
        Secret,
    },
    fixtures::HOST,
    server::{Server, Shared, Stop},
};

/// The listener of a proxy whose site is `HOST`, and a second site without keys.
struct Running {
    addr: SocketAddr,
    clock: Arc<AtomicU64>,
    sites: Arc<Sites>,
    stop: Stop,
    thread: Option<JoinHandle<()>>,
}

static OTHER: &str = "plain.example.org";

impl Running {
    fn start(bed: &Bed) -> Running {
        Running::start_with(bed, roomy())
    }

    fn start_with(bed: &Bed, limits: Limits) -> Running {
        bed.owner_puts_on(&bed.proxy.ensure_site(OTHER).unwrap(), 1, "");
        let sites = Arc::new(Sites::new());
        for host in [HOST, OTHER] {
            let live = crate::site::Site::load(&bed.proxy.site(host).unwrap().current().unwrap().unwrap()).unwrap();
            sites.add(host, Arc::new(Shared::new(Some(live))));
        }
        sites.uploads().open(bed.proxy.clone());
        let clock = Arc::new(AtomicU64::new(NOW));
        let time = Arc::clone(&clock);
        let told: Clock = Arc::new(move || time.load(Ordering::SeqCst));
        let limits = Limits { read_seconds: 1, write_seconds: 1, ..limits };
        let server = Server::bind("127.0.0.1", 0, Arc::clone(&sites), limits, told).unwrap();
        let (addr, stop) = (server.addr(), server.stop_handle());
        Running { addr, clock, sites, stop, thread: Some(std::thread::spawn(move || server.run())) }
    }

    /// The answer to raw bytes: the status, and all of it without its date.
    fn talk(&self, raw: &[u8]) -> (u16, String) {
        let mut stream = TcpStream::connect(self.addr).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        // A server that says no may close before all of it is read.
        let _ = stream.write_all(raw);
        let mut out = Vec::new();
        let _ = stream.read_to_end(&mut out);
        let text = String::from_utf8_lossy(&out).into_owned();
        let status = text.split(' ').nth(1).and_then(|code| code.parse().ok()).unwrap_or(0);
        (status, text.lines().filter(|line| !line.starts_with("Date:")).collect::<Vec<_>>().join("\n"))
    }

    fn post(&self, host: &str, ticket: &str, file: &[u8]) -> (u16, String) {
        self.talk(&[head(host, ticket.len() + 1 + file.len()).as_bytes(), ticket.as_bytes(), b"\n", file].concat())
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop.stop();
        let _ = self.thread.take().unwrap().join();
    }
}

fn head(host: &str, length: usize) -> String {
    format!("POST {PATH} HTTP/1.1\r\nHost: {host}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n")
}

fn incoming(bed: &Bed) -> usize {
    std::fs::read_dir(bed.site.incoming_dir()).map_or(0, |entries| entries.flatten().filter(|entry| entry.file_name().to_string_lossy().starts_with("upload-")).count())
}

#[test]
fn an_upload_goes_live_and_the_key_is_told_so() {
    let bed = Bed::new();
    let secret = bed.key("GitHub", May::Live);
    let running = Running::start(&bed);
    let look = ticket::sign(&Ticket::look(HOST, NOW, [1; 16]), &secret, &mut OsRng).unwrap();
    let (status, said) = running.post(HOST, &look, b"");
    assert!(status == 200 && said.contains("\"next\":2") && said.contains("\"may\":\"live\"") && said.contains(&"a1".repeat(16)), "{said}");
    let (path, signed) = bed.package(&secret, Do::Live, 2, CLOSED);
    let (status, said) = running.post(HOST, &signed.text, &std::fs::read(path).unwrap());
    assert!(status == 200 && said.contains("\"did\":\"live\"") && said.contains("\"version\":2"), "{said}");
    assert_eq!((bed.live(), incoming(&bed)), (2, 0));
    let used = take::uses(&bed.site);
    assert_eq!((used.len(), used[0].commit.as_str(), used[0].from), (1, "1f2e3d", Some("127.0.0.1".parse().unwrap())));
}

#[test]
fn a_full_disk_takes_no_upload_and_the_owner_reads_it_in_the_log() {
    let bed = Bed::new();
    let secret = bed.key("GitHub", May::Live);
    let running = Running::start_with(&bed, crate::deploykey::room::tests::full());
    let (path, signed) = bed.package(&secret, Do::Live, 2, CLOSED);
    let (status, said) = running.post(HOST, &signed.text, &std::fs::read(path).unwrap());
    assert!(status == 503 && said.contains("\"error\":\"deploy-no-room\"") && said.contains("free-disk-mb"), "{said}");
    assert_eq!((bed.live(), incoming(&bed), take::uses(&bed.site).len()), (1, 0, 0), "nothing is written, and it does not count for the day");
    let notes = running.sites.uploads().take_notes();
    assert!(notes.len() == 1 && notes[0].contains("too full"), "{notes:?}");
    // A stranger learns nothing of it.
    assert_eq!(running.post(HOST, "hello\n", b"").0, 404);
}

#[test]
fn a_stranger_hears_the_same_on_every_site_whatever_he_sends() {
    let bed = Bed::new();
    let secret = bed.key("GitHub", May::Live);
    let running = Running::start(&bed);
    let stranger = Secret::generate(HOST, &mut OsRng).unwrap();
    let (path, signed) = bed.package(&secret, Do::Live, 2, CLOSED);
    let file = std::fs::read(path).unwrap();
    let forged = signed.text.replace("\"version\":2", "\"version\":3");
    let own = ticket::sign(&Ticket::look(HOST, NOW, [1; 16]), &stranger, &mut OsRng).unwrap();
    let elsewhere = ticket::sign(&Ticket { site: OTHER.to_string(), ..Ticket::look(HOST, NOW, [1; 16]) }, &secret, &mut OsRng).unwrap();
    let none = running.post(OTHER, "hello\n", b"");
    assert_eq!(none.0, 404);
    let answers = [
        running.post(HOST, "hello\n", b""),
        running.post(HOST, &own, b""),
        running.post(OTHER, &own, b""),
        running.post(HOST, &forged, &file),
        // The key is on the list of the one site and says it is for the other.
        running.post(HOST, &elsewhere, b""),
        running.post(OTHER, &elsewhere, b""),
        running.post(HOST, &"x".repeat(ticket::MAX_BYTES + 10), b""),
        running.talk(format!("POST {PATH} HTTP/1.1\r\nHost: {HOST}\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n0\r\n\r\n").as_bytes()),
        running.talk(format!("POST {PATH} HTTP/1.1\r\nHost: {HOST}\r\nConnection: close\r\n\r\n").as_bytes()),
        running.talk(format!("GET {PATH} HTTP/1.1\r\nHost: {HOST}\r\nConnection: close\r\n\r\n").as_bytes()),
        running.talk(format!("PUT {PATH}?a=b HTTP/1.1\r\nHost: {OTHER}\r\nConnection: close\r\n\r\n").as_bytes()),
        // Half a ticket, and then nothing.
        running.talk(&[head(HOST, 9_000).as_bytes(), &signed.text.as_bytes()[..500]].concat()),
    ];
    for (at, answer) in answers.iter().enumerate() {
        assert_eq!(answer, &none, "{at}");
    }
    assert_eq!((bed.live(), incoming(&bed), take::uses(&bed.site).len(), take::tickets(&bed.site).len()), (1, 0, 0, 0), "nothing was written");
}

#[test]
fn the_door_is_shut_until_the_other_servers_were_heard() {
    let bed = Bed::new();
    let secret = bed.key("GitHub", May::Live);
    let running = Running::start(&bed);
    let look = ticket::sign(&Ticket::look(HOST, NOW, [1; 16]), &secret, &mut OsRng).unwrap();
    // Its keys are on this server alone: there is nobody to wait for.
    running.sites.uploads().wait_for_the_others(NOW);
    assert_eq!(running.post(HOST, &look, b"").0, 200);
    // With a second server on the list there is.
    let own = crate::serverlist::here(&bed.proxy).unwrap();
    let held = list::held(&bed.site, NOW).unwrap().unwrap();
    let both = crate::deploykey::owner::next(HOST, &[own, crate::records::ForServer::alone("0b".repeat(16))], Some(&held), &Change::Servers, NOW + 1).unwrap();
    list::accept(&bed.proxy, &list::sign(&both, &bed.owner, NOW, &mut OsRng).unwrap(), NOW).unwrap();
    running.sites.uploads().wait_for_the_others(NOW);
    let shut = running.post(HOST, &look, b"");
    assert_eq!((shut.0, &shut), (503, &running.post(OTHER, "hello\n", b"")));
    // A round in which nobody spoke of this site opens nothing.
    assert_eq!(running.sites.uploads().heard(&[OTHER.to_string()]), None);
    assert_eq!(running.post(HOST, &look, b"").0, 503);
    assert_eq!(running.sites.uploads().heard(&[HOST.to_string()]), None);
    assert_eq!(running.post(HOST, &look, b"").0, 200);
}

#[test]
fn slow_strangers_do_not_take_the_places_of_the_visitors() {
    let bed = Bed::new();
    let secret = bed.key("GitHub", May::Live);
    let running = Running::start(&bed);
    let uploads = Arc::clone(running.sites.uploads());
    let here: Option<IpAddr> = Some("127.0.0.1".parse().unwrap());
    let mine: Vec<_> = (0..MOST_OF_ADDRESS).map(|_| uploads.read(here).unwrap()).collect();
    let look = ticket::sign(&Ticket::look(HOST, NOW, [1; 16]), &secret, &mut OsRng).unwrap();
    let (status, said) = running.post(HOST, &look, b"");
    assert!(status == 503 && said.contains("Retry-After") && !said.contains("deploy"), "{said}");
    assert_eq!(running.post(OTHER, &look, b""), (status, said), "the same on every site");
    drop(mine);
    let many: Vec<_> = (0..MOST_UNPROVEN).map(|at| uploads.read(Some(IpAddr::from([203, 0, 113, (at % 256) as u8]))).unwrap()).collect();
    assert_eq!(running.post(HOST, &look, b"").0, 503);
    drop(many);
    assert_eq!(running.post(HOST, &look, b"").0, 200);
    assert!(locked(&uploads.unproven).is_empty());
}

#[test]
fn the_time_of_the_answer_says_no_more_than_its_words() {
    let bed = Bed::new();
    let secret = bed.key("GitHub", May::Live);
    let running = Running::start(&bed);
    let look = ticket::sign(&Ticket::look(HOST, NOW, [1; 16]), &secret, &mut OsRng).unwrap();
    // A key that is listed with a signature that is not good is the most work; a site without keys the least.
    let forged = look.replace("\"nonce\":\"0101", "\"nonce\":\"0202");
    for (host, ticket) in [(HOST, &forged), (OTHER, &look)] {
        let started = Instant::now();
        assert_eq!(running.post(host, ticket, b"").0, 404);
        assert!(started.elapsed() >= QUIET, "{host}");
    }
    let (list, signature) = (std::hint::black_box(ticket::read(&forged).unwrap()), Instant::now());
    assert!(!is_listed(&bed.proxy.site(OTHER).unwrap(), &list, NOW) && is_listed(&bed.site, &list, NOW) && !list.holds());
    assert!(signature.elapsed() < QUIET * 20, "the work is far under the wait on a machine that is not busy: {:?}", signature.elapsed());
}

#[test]
fn who_tries_too_often_hears_the_same_and_a_good_key_is_not_counted() {
    let bed = Bed::new();
    let secret = bed.key("GitHub", May::Live);
    let running = Running::start(&bed);
    let look = |nonce: u8| ticket::sign(&Ticket::look(HOST, running.clock.load(Ordering::SeqCst), [nonce; 16]), &secret, &mut OsRng).unwrap();
    for nonce in 0..40 {
        assert_eq!(running.post(HOST, &look(nonce), b"").0, 200, "{nonce}: a good ticket is no try");
    }
    // Noise costs nothing and counts for nothing: the job behind the same address goes on.
    for _ in 0..UPLOAD.pair + 5 {
        assert_eq!(running.post(HOST, "hello\n", b"").0, 404);
    }
    assert_eq!(running.post(HOST, &look(98), b"").0, 200);
    // Whoever knows the id of a listed key and signs badly makes the server work, so often and no more.
    let forged = look(97).replace("\"nonce\":\"6161", "\"nonce\":\"6262");
    assert!(ticket::read(&forged).is_ok_and(|signed| !signed.holds()));
    for _ in 0..UPLOAD.pair {
        assert_eq!(running.post(HOST, &forged, b"").0, 404);
    }
    assert_eq!(running.post(HOST, &look(99), b"").0, 404, "the address has had its tries");
    running.clock.fetch_add(crate::visitor::throttle::WINDOW_SECONDS + 1, Ordering::SeqCst);
    assert_eq!(running.post(HOST, &look(100), b"").0, 200);
}

#[test]
fn whoever_has_the_key_is_told_what_is_wrong() {
    let bed = Bed::new();
    let secret = bed.key("GitHub", May::Live);
    let previews = bed.key("previews", May::Preview);
    let running = Running::start(&bed);
    let send = |secret: &Secret, what: Do, version: u64, more: &str, cut: usize| {
        let (path, signed) = bed.package(secret, what, version, more);
        let file = std::fs::read(path).unwrap();
        running.post(HOST, &signed.text, &file[..file.len() - cut])
    };
    for ((status, said), code) in [
        (send(&secret, Do::Live, 2, WIDER, 0), "asks for something new"),
        (send(&previews, Do::Live, 2, CLOSED, 0), "deploy-may-not"),
        (send(&secret, Do::Live, 2 + NUMBER_ROOM + 1, CLOSED, 0), "deploy-number"),
        (send(&secret, Do::Live, 2, CLOSED, 1), "deploy-length"),
        (send(&secret, Do::Live, 1, CLOSED, 0), "a version number is used once"),
    ] {
        assert!(status == 403 && said.contains(code), "{code}: {said}");
    }
    // A key that has ended is told so by its code: it is the holder who asks.
    let short = bed.key_with(Wish { days: 1, ..Wish::new("short", May::Live) });
    running.clock.store(NOW + 86_400, Ordering::SeqCst);
    let late = ticket::sign(&Ticket::look(HOST, NOW + 86_400, [5; 16]), &short, &mut OsRng).unwrap();
    let (status, said) = running.post(HOST, &late, b"");
    assert!(status == 403 && said.contains("deploy-ended"), "{said}");
    let (_, signed) = bed.package(&secret, Do::Live, 2, CLOSED);
    running.clock.store(NOW + FRESH_SECONDS + 1, Ordering::SeqCst);
    let (status, said) = running.post(HOST, &signed.text, b"");
    assert!(status == 403 && said.contains("deploy-clock"), "{said}");
    assert_eq!((bed.live(), incoming(&bed)), (1, 0));
}

#[test]
fn a_ticket_is_good_once_and_a_package_that_breaks_off_leaves_nothing() {
    let bed = Bed::new();
    let secret = bed.key_with(Wish { mb_day: 1, ..Wish::new("GitHub", May::Live) });
    let running = Running::start(&bed);
    let (path, signed) = bed.package(&secret, Do::Live, 2, CLOSED);
    let file = std::fs::read(path).unwrap();
    let cut = running.talk(&[head(HOST, signed.text.len() + 1 + file.len()).as_bytes(), signed.text.as_bytes(), b"\n", &file[..file.len() / 2]].concat());
    assert!(cut.0 == 408 && cut.1.contains("deploy-cut"), "{}", cut.1);
    assert_eq!((bed.live(), incoming(&bed)), (1, 0));
    let again = running.post(HOST, &signed.text, &file);
    assert!(again.0 == 429 && again.1.contains("deploy-again"), "{}", again.1);
    // More than the day of the key: refused before a byte of it is read.
    let mut big = signed.ticket.clone();
    (big.bytes, big.nonce) = (1024 * 1024, [8; 16]);
    let text = ticket::sign(&big, &secret, &mut OsRng).unwrap();
    let said = running.talk(&[head(HOST, text.len() + 1 + 1024 * 1024).as_bytes(), text.as_bytes(), b"\n"].concat());
    assert!(said.0 == 429 && said.1.contains("deploy-day"), "{}", said.1);
}

#[test]
fn one_upload_of_a_key_runs_at_a_time_and_a_key_does_not_block_another() {
    let bed = Bed::new();
    let secret = bed.key("GitHub", May::Live);
    let running = Running::start(&bed);
    let (path, signed) = bed.package(&secret, Do::Live, 2, CLOSED);
    let file = std::fs::read(path).unwrap();
    let uploads = Arc::clone(running.sites.uploads());
    let place = uploads.start(HOST, &signed.key).unwrap();
    let (status, said) = running.post(HOST, &signed.text, &file);
    assert!(status == 503 && said.contains("deploy-busy") && said.contains("Retry-After"), "{said}");
    drop(place);
    let of_another_key = uploads.start(HOST, &[7; 32]).unwrap();
    assert_eq!(running.post(HOST, &signed.text, &file).0, 200, "the ticket was not used up, and another key is no hindrance");
    let more: Vec<_> = (1..MOST_OF_SITE as u8).map(|at| uploads.start(HOST, &[at; 32]).unwrap()).collect();
    assert!(uploads.start(HOST, &[99; 32]).is_none(), "a site has its share");
    let last = uploads.start("other.example.org", &[1; 32]).unwrap();
    assert!(uploads.start("one-more.example.org", &[1; 32]).is_none(), "and the proxy");
    drop((of_another_key, more, last));
    assert!(uploads.start(HOST, &signed.key).is_some());
}

#[test]
fn a_key_that_was_stopped_is_a_stranger() {
    let bed = Bed::new();
    let secret = bed.key("GitHub", May::Live);
    bed.key("Forgejo", May::Live);
    let running = Running::start(&bed);
    let look = ticket::sign(&Ticket::look(HOST, NOW, [1; 16]), &secret, &mut OsRng).unwrap();
    assert_eq!(running.post(HOST, &look, b"").0, 200);
    bed.change(&Change::Stop("GitHub".to_string()), NOW).unwrap();
    assert_eq!(running.post(HOST, &look, b""), running.post(OTHER, "hello\n", b""));
}
