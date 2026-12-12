use std::{cell::RefCell, path::Path, sync::Mutex};

use azul_storage::{HttpCall, HttpReply, Transport};

use crate::{
    catalog::FileSpec,
    fetch::{Fetch, FetchError},
    testdir::TestDir,
    transport_fetch::{content_range, TransportFetch},
};

fn bytes_of(n: usize) -> Vec<u8> {
    (0..n).map(|i| (i % 251) as u8).collect()
}

fn spec(n: u64) -> FileSpec {
    FileSpec { name: "m.bin", url: "https://example.org/m.bin", bytes: n, pin: "33:x", upstream_sha256: "" }
}

/// How the fake server misbehaves.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Honest,
    /// Ignores Range and sends the whole file.
    NoRange,
    /// Starts every answer one byte late.
    WrongStart,
    /// Names another total size.
    WrongTotal,
    /// Sends more bytes than the range.
    TooMuch,
    /// The first N calls fail on the wire.
    Flaky(usize),
    /// Always answers 404.
    NotFound,
    /// Always answers 503.
    Down,
}

struct Server {
    data: Vec<u8>,
    mode: Mode,
    log: Mutex<Vec<String>>,
}

impl Server {
    fn new(data: Vec<u8>, mode: Mode) -> Self {
        Self { data, mode, log: Mutex::new(Vec::new()) }
    }

    fn ranges(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }
}

impl Transport for Server {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        let range = call.headers.iter().find(|(k, _)| k == "Range").map(|(_, v)| v.clone()).unwrap_or_default();
        let calls = {
            let mut log = self.log.lock().unwrap();
            log.push(range.clone());
            log.len()
        };
        let reply = |status: u16, headers: Vec<(&str, String)>, body: Vec<u8>| {
            Ok(HttpReply { status, headers: headers.into_iter().map(|(k, v)| (k.to_string(), v)).collect(), body })
        };
        match self.mode {
            Mode::NotFound => return reply(404, vec![], b"no".to_vec()),
            Mode::Down => return reply(503, vec![], vec![]),
            Mode::Flaky(n) if calls <= n => return Err("the connection was reset".to_string()),
            Mode::NoRange => return reply(200, vec![], self.data.clone()),
            _ => {}
        }
        let spec = range.strip_prefix("bytes=").unwrap_or("0-");
        let (a, b) = spec.split_once('-').unwrap_or(("0", ""));
        let start: usize = a.parse().unwrap_or(0);
        let end: usize = b.parse().unwrap_or(self.data.len() - 1).min(self.data.len() - 1);
        let mut body = self.data[start..=end].to_vec();
        let mut shown_start = start;
        let mut total = self.data.len();
        match self.mode {
            Mode::WrongStart => shown_start += 1,
            Mode::WrongTotal => total += 1,
            Mode::TooMuch => body.extend_from_slice(b"extra"),
            _ => {}
        }
        reply(206, vec![("Content-Range", format!("bytes {shown_start}-{}/{total}", shown_start + body.len() - 1))], body)
    }
}

fn fetcher(server: &Server, window: u64) -> TransportFetch<'_> {
    TransportFetch { transport: server, window, first_pause_ms: 0 }
}

fn run(server: &Server, window: u64, n: u64, partial: &Path, cancel: &dyn Fn() -> bool) -> (Result<(), FetchError>, Vec<u64>) {
    let seen = RefCell::new(Vec::new());
    let result = fetcher(server, window).fetch(&spec(n), partial, &|done| seen.borrow_mut().push(done), cancel);
    (result, seen.into_inner())
}

#[test]
fn the_file_comes_in_windows_and_progress_counts_the_bytes_on_disk() {
    let dir = TestDir::new("tf-windows");
    let data = bytes_of(10_000);
    let server = Server::new(data.clone(), Mode::Honest);
    let partial = dir.path().join("m.bin.part");
    let (result, seen) = run(&server, 4096, 10_000, &partial, &|| false);
    assert_eq!(result, Ok(()));
    assert_eq!(std::fs::read(&partial).unwrap(), data);
    assert_eq!(server.ranges(), vec!["bytes=0-4095", "bytes=4096-8191", "bytes=8192-9999"]);
    assert_eq!(seen, vec![0, 4096, 8192, 10_000]);
}

#[test]
fn a_partial_file_is_resumed_from_its_length() {
    let dir = TestDir::new("tf-resume");
    let data = bytes_of(10_000);
    let partial = dir.path().join("m.bin.part");
    std::fs::write(&partial, &data[..5000]).unwrap();
    let server = Server::new(data.clone(), Mode::Honest);
    let (result, seen) = run(&server, 4096, 10_000, &partial, &|| false);
    assert_eq!(result, Ok(()));
    assert_eq!(std::fs::read(&partial).unwrap(), data);
    assert_eq!(server.ranges(), vec!["bytes=5000-9095", "bytes=9096-9999"]);
    assert_eq!(seen.first(), Some(&5000));
}

#[test]
fn a_complete_file_asks_for_nothing() {
    let dir = TestDir::new("tf-complete");
    let data = bytes_of(300);
    let partial = dir.path().join("m.bin.part");
    std::fs::write(&partial, &data).unwrap();
    let server = Server::new(data, Mode::Honest);
    let (result, _) = run(&server, 4096, 300, &partial, &|| false);
    assert_eq!(result, Ok(()));
    assert!(server.ranges().is_empty());
}

#[test]
fn a_partial_file_longer_than_the_file_starts_again() {
    let dir = TestDir::new("tf-long");
    let data = bytes_of(300);
    let partial = dir.path().join("m.bin.part");
    std::fs::write(&partial, bytes_of(900)).unwrap();
    let server = Server::new(data.clone(), Mode::Honest);
    let (result, _) = run(&server, 4096, 300, &partial, &|| false);
    assert_eq!(result, Ok(()));
    assert_eq!(std::fs::read(&partial).unwrap(), data);
}

#[test]
fn a_cancel_stops_between_windows_and_keeps_the_partial_file() {
    let dir = TestDir::new("tf-cancel");
    let data = bytes_of(10_000);
    let server = Server::new(data.clone(), Mode::Honest);
    let partial = dir.path().join("m.bin.part");
    let asked = std::cell::Cell::new(0);
    let (result, _) = run(&server, 4096, 10_000, &partial, &|| {
        asked.set(asked.get() + 1);
        asked.get() > 2
    });
    assert_eq!(result, Err(FetchError::Cancelled));
    assert_eq!(std::fs::read(&partial).unwrap(), data[..8192].to_vec());
}

#[test]
fn a_server_that_ignores_range_is_taken_only_for_a_small_file() {
    let dir = TestDir::new("tf-norange");
    let data = bytes_of(2_000);
    let partial = dir.path().join("small.part");
    let server = Server::new(data.clone(), Mode::NoRange);
    let (result, _) = run(&server, 512, 2_000, &partial, &|| false);
    assert_eq!(result, Ok(()));
    assert_eq!(std::fs::read(&partial).unwrap(), data);

    let big = bytes_of(5 * 1024 * 1024);
    let partial = dir.path().join("big.part");
    let server = Server::new(big, Mode::NoRange);
    let (result, _) = run(&server, 1024 * 1024, 5 * 1024 * 1024, &partial, &|| false);
    assert!(matches!(result, Err(FetchError::Refused(_))), "{result:?}");
    assert!(!partial.exists(), "a refused download leaves no partial file");
}

#[test]
fn an_answer_that_does_not_fit_is_refused_and_leaves_nothing() {
    for mode in [Mode::WrongStart, Mode::WrongTotal, Mode::TooMuch] {
        let dir = TestDir::new("tf-lies");
        let server = Server::new(bytes_of(10_000), mode);
        let partial = dir.path().join("m.bin.part");
        let (result, _) = run(&server, 4096, 10_000, &partial, &|| false);
        assert!(matches!(result, Err(FetchError::Refused(_))), "{result:?}");
        assert!(!partial.exists());
        assert_eq!(server.ranges().len(), 1, "no second try after a lie");
    }
}

#[test]
fn a_bad_moment_is_tried_again_and_a_long_one_stops_with_the_file_kept() {
    let dir = TestDir::new("tf-flaky");
    let data = bytes_of(6_000);
    let server = Server::new(data.clone(), Mode::Flaky(2));
    let partial = dir.path().join("m.bin.part");
    let (result, _) = run(&server, 4096, 6_000, &partial, &|| false);
    assert_eq!(result, Ok(()));
    assert_eq!(std::fs::read(&partial).unwrap(), data);

    let dir = TestDir::new("tf-down");
    let server = Server::new(data, Mode::Down);
    let partial = dir.path().join("m.bin.part");
    let (result, _) = run(&server, 4096, 6_000, &partial, &|| false);
    assert!(matches!(result, Err(FetchError::Failed(_))), "{result:?}");
    assert_eq!(server.ranges().len(), 3, "three tries of the first window");
}

#[test]
fn a_missing_file_is_refused() {
    let dir = TestDir::new("tf-404");
    let server = Server::new(bytes_of(10), Mode::NotFound);
    let partial = dir.path().join("m.bin.part");
    let (result, _) = run(&server, 4096, 10, &partial, &|| false);
    assert!(matches!(result, Err(FetchError::Refused(_))), "{result:?}");
}

#[test]
fn a_content_range_is_read_or_refused() {
    assert_eq!(content_range("bytes 0-99/1000"), Some((0, 99, Some(1000))));
    assert_eq!(content_range("bytes 100-199/*"), Some((100, 199, None)));
    assert_eq!(content_range("  bytes  5-6 / 7 "), Some((5, 6, Some(7))));
    for bad in ["", "bytes", "bytes 1-2", "items 1-2/3", "bytes a-b/c", "bytes 1/2"] {
        assert_eq!(content_range(bad), None, "{bad}");
    }
}
