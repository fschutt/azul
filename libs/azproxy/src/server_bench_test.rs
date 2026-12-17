//! The speed of the edge on the loopback: requests a second and the time of the slowest one in a hundred, for a small site and a large one,
//! with the bodies kept in memory and read from the disk. A normal run skips it (the feature `loopback-bench` switches it on), and its numbers are
//! only worth what the line above them says about the machine and its load, which this test prints.
//!
//!     cargo test --release --locked --offline -p azlin-azproxy --lib --features loopback-bench -- --nocapture edge_bench

use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpStream},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use azul_storage::testing::TempDir;
use rustls::{pki_types::ServerName, ClientConfig, ClientConnection, StreamOwned};

use super::*;
use crate::{
    fixtures::{container, keyset, open, SITE},
    pki,
    tls::{self, Certificates, Policy},
};

/// The first line that a file of the machine has for `name` (the model of the CPU), or `unknown`.
fn first_line(file: &str, name: &str) -> String {
    std::fs::read_to_string(file).ok().and_then(|text| text.lines().find(|line| line.starts_with(name)).and_then(|line| line.split_once(':').map(|(_, value)| value.trim().to_string()))).unwrap_or_else(|| "unknown".to_string())
}

fn load_average() -> String {
    std::fs::read_to_string("/proc/loadavg").ok().map_or_else(|| "unknown".to_string(), |text| text.split_whitespace().take(3).collect::<Vec<_>>().join(" "))
}

struct Kind {
    name: &'static str,
    files: Vec<(String, Vec<u8>)>,
    /// The paths that the clients ask for, one after the other.
    paths: Vec<String>,
}

fn small_site_kind() -> Kind {
    let files = vec![("index.html".to_string(), b"<h1>front</h1>".to_vec()), ("style.css".to_string(), b"body{margin:0}".to_vec()), ("404.html".to_string(), b"<h1>not here</h1>".to_vec())];
    Kind { name: "small site (3 files of 14 bytes)", files, paths: vec!["/".to_string(), "/style.css".to_string()] }
}

fn large_site_kind() -> Kind {
    let mut files: Vec<(String, Vec<u8>)> = (0..2000).map(|n| (format!("pages/p{n}.html"), format!("<h1>page {n}</h1>{}", "x".repeat(4000)).into_bytes())).collect();
    files.push(("big.bin".to_string(), vec![b'z'; 768 * 1024]));
    files.push(("index.html".to_string(), b"<h1>front</h1>".to_vec()));
    let mut paths: Vec<String> = (0..2000).step_by(37).map(|n| format!("/pages/p{n}.html")).collect();
    paths.push("/big.bin".to_string());
    Kind { name: "large site (2000 files of 4 KB, one of 768 KB)", files, paths }
}

struct Outcome {
    requests: usize,
    seconds: f64,
    times: Vec<Duration>,
}

fn drive(addr: SocketAddr, paths: &[String], clients: usize, each: usize, conditional: Option<&str>) -> Outcome {
    let started = Instant::now();
    let handles: Vec<_> = (0..clients)
        .map(|client| {
            let paths = paths.to_vec();
            let tag = conditional.map(str::to_string);
            thread::spawn(move || {
                let mut times = Vec::with_capacity(each);
                for n in 0..each {
                    let path = &paths[(client + n) % paths.len()];
                    let extra = tag.as_ref().map_or_else(String::new, |tag| format!("If-None-Match: \"{tag}\"\r\n"));
                    let begun = Instant::now();
                    let mut stream = TcpStream::connect(addr).unwrap();
                    stream.write_all(format!("GET {path} HTTP/1.1\r\nHost: x\r\n{extra}Connection: close\r\n\r\n").as_bytes()).unwrap();
                    let mut out = Vec::new();
                    stream.read_to_end(&mut out).unwrap();
                    times.push(begun.elapsed());
                    let wanted = if tag.is_some() { b"HTTP/1.1 304 " } else { b"HTTP/1.1 200 " };
                    assert!(out.starts_with(wanted), "{path}: {}", String::from_utf8_lossy(&out[..out.len().min(80)]));
                }
                times
            })
        })
        .collect();
    let mut times: Vec<Duration> = handles.into_iter().flat_map(|handle| handle.join().unwrap()).collect();
    times.sort();
    Outcome { requests: clients * each, seconds: started.elapsed().as_secs_f64(), times }
}

/// The same requests over TLS 1.3. `config` gives the configuration of the client for each request: one that keeps no session (every
/// request is a full handshake) or one that keeps the sessions the server gives it (a request may resume one).
fn drive_tls(addr: SocketAddr, config: &(dyn Fn() -> Arc<ClientConfig> + Sync), paths: &[String], clients: usize, each: usize) -> Outcome {
    let started = Instant::now();
    let times: Vec<Duration> = thread::scope(|scope| {
        let handles: Vec<_> = (0..clients)
            .map(|client| {
                scope.spawn(move || {
                    let mut times = Vec::with_capacity(each);
                    for n in 0..each {
                        let path = &paths[(client + n) % paths.len()];
                        let config = config();
                        let begun = Instant::now();
                        let sock = TcpStream::connect(addr).unwrap();
                        let mut stream = StreamOwned::new(ClientConnection::new(config, ServerName::try_from("example.test".to_string()).unwrap()).unwrap(), sock);
                        stream.write_all(format!("GET {path} HTTP/1.1\r\nHost: example.test\r\nConnection: close\r\n\r\n").as_bytes()).unwrap();
                        let mut out = Vec::new();
                        let _ = stream.read_to_end(&mut out);
                        times.push(begun.elapsed());
                        assert!(out.starts_with(b"HTTP/1.1 200 "), "{path}: {}", String::from_utf8_lossy(&out[..out.len().min(80)]));
                    }
                    times
                })
            })
            .collect();
        handles.into_iter().flat_map(|handle| handle.join().unwrap()).collect()
    });
    let mut times = times;
    times.sort();
    Outcome { requests: clients * each, seconds: started.elapsed().as_secs_f64(), times }
}

fn report(kind: &str, how: &str, outcome: &Outcome) {
    let at = |share: f64| outcome.times[((outcome.times.len() as f64 * share).ceil() as usize).saturating_sub(1).min(outcome.times.len() - 1)];
    println!("MEASURED  {kind:<46} {how:<24} {:>8.0} requests/s   p50 {:>7.2} ms   p99 {:>7.2} ms   ({} requests in {:.2} s)", outcome.requests as f64 / outcome.seconds, at(0.5).as_secs_f64() * 1000.0, at(0.99).as_secs_f64() * 1000.0, outcome.requests, outcome.seconds);
}

#[test]
#[cfg_attr(not(feature = "loopback-bench"), ignore = "a measurement: cargo test --release -p azlin-azproxy --lib --features loopback-bench -- --nocapture edge_bench")]
fn edge_bench() {
    let cpus = thread::available_parallelism().map_or(0, std::num::NonZero::get);
    println!("MACHINE   cpu: {}, logical cpus: {cpus}, load average before (1, 5, 15 min): {}", first_line("/proc/cpuinfo", "model name"), load_average());
    println!("MACHINE   one request for each connection (Connection: close), the client and the server on this machine, 127.0.0.1");
    let clients = 4;
    for kind in [small_site_kind(), large_site_kind()] {
        let dir = TempDir::new("azproxy-bench");
        let keys = keyset();
        let files: Vec<(&str, &[u8])> = kind.files.iter().map(|(path, bytes)| (path.as_str(), bytes.as_slice())).collect();
        let (bytes, _) = container(&keys, SITE, 1, &files);
        crate::fixtures::decode(&open(bytes, &keys), &dir.path().join("v")).unwrap();
        for (how, limits) in [("bodies in memory", Some(Limits::default())), ("bodies read from disk", None)] {
            let site = Site::load_with(&dir.path().join("v"), limits.as_ref()).unwrap();
            println!("MACHINE   {} / {how}: {} bytes kept in memory", kind.name, site.pinned_bytes());
            let tag = site.get("index.html").map(|file| file.etag.clone());
            let sites = Arc::new(Sites::new());
            sites.add("example.test", Arc::new(Shared::new(Some(site))));
            let server_limits = Limits { per_address: 4096, connections: 256, ..Limits::default() };
            let clock: Clock = Arc::new(|| 784_111_777);
            let server = Server::bind("127.0.0.1", 0, sites, server_limits, clock).unwrap();
            let (addr, stop) = (server.addr(), server.stop_handle());
            let listener = thread::spawn(move || server.run());
            // The first requests start the threads and fill the caches of the system: they are not counted.
            let _ = drive(addr, &kind.paths, clients, 20, None);
            let each = if kind.files.len() > 100 { 150 } else { 1500 };
            report(kind.name, how, &drive(addr, &kind.paths, clients, each, None));
            // The same page asked again with its tag: the 304 that a browser gets most.
            if let Some(tag) = tag.as_deref() {
                report(kind.name, &format!("{how}, 304 of /"), &drive(addr, &["/".to_string()], clients, each, Some(tag)));
            }
            stop.stop();
            listener.join().unwrap();
        }
    }
    println!("MACHINE   load average after (1, 5, 15 min): {}", load_average());
}

/// Review finding F7: every request is one connection with its own handshake and its own thread. The same small site over plain HTTP and
/// over TLS 1.3 (a full handshake for each request; and a client that keeps its sessions, which may resume), so that the share of
/// the handshake in the time of a request is a number before anything is changed for it.
#[test]
#[cfg_attr(not(feature = "loopback-bench"), ignore = "a measurement: cargo test --release -p azlin-azproxy --lib --features loopback-bench -- --nocapture edge_bench_tls")]
fn edge_bench_tls() {
    let cpus = thread::available_parallelism().map_or(0, std::num::NonZero::get);
    println!("MACHINE   cpu: {}, logical cpus: {cpus}, load average before (1, 5, 15 min): {}", first_line("/proc/cpuinfo", "model name"), load_average());
    println!("MACHINE   one request for each connection (Connection: close), TLS 1.3 with the hybrid policy, the client and the server on this machine, 127.0.0.1");
    let kind = small_site_kind();
    let dir = TempDir::new("azproxy-bench");
    let keys = keyset();
    let files: Vec<(&str, &[u8])> = kind.files.iter().map(|(path, bytes)| (path.as_str(), bytes.as_slice())).collect();
    let (bytes, _) = container(&keys, SITE, 1, &files);
    crate::fixtures::decode(&open(bytes, &keys), &dir.path().join("v")).unwrap();
    let site = Site::load_with(&dir.path().join("v"), Some(&Limits::default())).unwrap();
    let sites = Arc::new(Sites::new());
    sites.add("example.test", Arc::new(Shared::new(Some(site))));
    let made = pki::make(&["example.test"], pki::LONG, 1);
    let certificates = Arc::new(Certificates::new());
    certificates.set("example.test", tls::load(&made.chain_pem, &made.key_pem, &Limits::default(), Policy::Hybrid, 1_800_000_000).unwrap());
    let server_limits = Limits { per_address: 4096, connections: 256, ..Limits::default() };
    let clock: Clock = Arc::new(|| 1_800_000_000);
    let plain = Server::bind("127.0.0.1", 0, Arc::clone(&sites), server_limits.clone(), Arc::clone(&clock)).unwrap();
    let secure = Server::bind_mode("127.0.0.1", 0, Mode::Tls { config: tls::server_config(Arc::clone(&certificates), Policy::Hybrid).unwrap(), certificates: Arc::clone(&certificates) }, sites, server_limits, clock).unwrap();
    let (plain_addr, plain_stop) = (plain.addr(), plain.stop_handle());
    let (secure_addr, secure_stop) = (secure.addr(), secure.stop_handle());
    let plain_thread = thread::spawn(move || plain.run());
    let secure_thread = thread::spawn(move || secure.run());
    let clients = 4;
    let each = 300;
    let resuming = pki::client_config(&made, rustls_rustcrypto::provider_hybrid(), &[&rustls::version::TLS13]);
    let mut without_session = ClientConfig::clone(&resuming);
    without_session.resumption = rustls::client::Resumption::disabled();
    let without_session = Arc::new(without_session);
    let fresh = move || Arc::clone(&without_session);
    let same = move || Arc::clone(&resuming);
    let _ = drive(plain_addr, &kind.paths, clients, 20, None);
    let _ = drive_tls(secure_addr, &fresh, &kind.paths, clients, 5);
    report(kind.name, "plain HTTP", &drive(plain_addr, &kind.paths, clients, each * 5, None));
    report(kind.name, "TLS 1.3, full handshake", &drive_tls(secure_addr, &fresh, &kind.paths, clients, each));
    report(kind.name, "TLS 1.3, may resume", &drive_tls(secure_addr, &same, &kind.paths, clients, each));
    plain_stop.stop();
    secure_stop.stop();
    plain_thread.join().unwrap();
    secure_thread.join().unwrap();
    println!("MACHINE   load average after (1, 5, 15 min): {}", load_average());
}
