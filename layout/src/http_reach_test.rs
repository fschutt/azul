//! A picture's address sends the reader's computer to nobody in the reader's home: not by the address, not by a name that resolves
//! there, not by a redirect, and not through a proxy.

use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpListener},
    sync::mpsc::{channel, Receiver},
    thread,
    time::Duration,
};

use ureq::unversioned::{
    resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver},
    transport::NextTimeout,
};

use super::*;
use crate::http::{http_get_with_config, HttpError, HttpRequestConfig};

/// The router in the reader's home: whether somebody knocked is seen at the end.
struct Router(TcpListener);

impl Router {
    fn at_home() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        listener.set_nonblocking(true).expect("nonblocking");
        Self(listener)
    }

    fn port(&self) -> u16 {
        self.0.local_addr().expect("address").port()
    }

    fn was_asked(&self) -> bool {
        // a connection that was made stands in the queue, also when the other side has gone
        thread::sleep(Duration::from_millis(100));
        self.0.accept().is_ok()
    }
}

/// A resolver that gives every name the same addresses.
#[derive(Debug)]
struct Says(Vec<SocketAddr>);

impl Resolver for Says {
    fn resolve(&self, _: &Uri, _: &Config, _: NextTimeout) -> Result<ResolvedSocketAddrs, Error> {
        let mut out = self.empty();
        for address in &self.0 {
            out.push(*address);
        }
        Ok(out)
    }
}

/// An agent that reaches the public internet only, as `make_agent_trusting` builds it.
fn agent(proxy: Option<ureq::Proxy>, resolver: impl Resolver) -> ureq::Agent {
    let config = ureq::Agent::config_builder()
        .proxy(proxy)
        .timeout_global(Some(Duration::from_secs(20)))
        .build();
    let connector = crate::http_retry::connector().reaching(HttpReach::PublicInternet, &config);
    ureq::Agent::with_parts(config, connector, resolver)
}

/// A proxy on this computer that takes one connection. It sends the line or the address it was asked for, then answers as the server
/// behind it.
fn proxy(socks: bool, answer: &'static [u8]) -> (u16, Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("address").port();
    let (sender, receiver) = channel();
    thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else {
            return;
        };
        let mut buffer = [0u8; 4096];
        if socks {
            let mut greeting = [0u8; 3];
            let mut request = [0u8; 10];
            if stream.read_exact(&mut greeting).is_err() || stream.write_all(&[5, 0]).is_err() {
                return;
            }
            if stream.read_exact(&mut request).is_err() {
                return;
            }
            let _ = sender.send(format!("{}.{}.{}.{}", request[4], request[5], request[6], request[7]));
            let _ = stream.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]);
        } else {
            let read = stream.read(&mut buffer).unwrap_or(0);
            let asked = String::from_utf8_lossy(&buffer[..read]).lines().next().unwrap_or_default().to_owned();
            let _ = sender.send(asked);
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\n\r\n");
        }
        let _ = stream.read(&mut buffer);
        let _ = stream.write_all(answer);
    });
    (port, receiver)
}

#[test]
fn an_address_in_the_home_network_is_not_asked() {
    let router = Router::at_home();
    let port = router.port();
    let config = HttpRequestConfig::default().with_timeout(5).with_reach(HttpReach::PublicInternet);
    for host in ["127.0.0.1", "localhost", "[::ffff:127.0.0.1]", "2130706433"] {
        let answer = http_get_with_config(&format!("http://{host}:{port}/restart"), &config);
        assert!(answer.is_err(), "{host}: {answer:?}");
    }
    let why = http_get_with_config(&format!("http://127.0.0.1:{port}/restart"), &config);
    assert!(matches!(&why, Err(HttpError::ConnectionFailed(why)) if why.as_str().contains("private network")), "{why:?}");
    assert!(!router.was_asked());
}

/// Anybody can let a name of their own resolve to an address in the reader's home, also beside a public one.
#[test]
fn a_name_that_resolves_into_the_home_network_is_not_asked() {
    let router = Router::at_home();
    let home = SocketAddr::from(([127, 0, 0, 1], router.port()));
    let public = SocketAddr::from(([203, 0, 113, 7], 9));
    for addresses in [vec![home], vec![home, public], vec![public, home]] {
        let answer = agent(None, Says(addresses)).get("http://pictures.example/logo.png").call();
        assert!(answer.is_err_and(|e| e.to_string().contains("pictures.example is at 127.0.0.1")));
    }
    assert!(!router.was_asked());
}

/// The public server (the SOCKS5 proxy stands in for it) answers with an address in the reader's home.
#[test]
fn a_redirect_into_the_home_network_is_not_followed() {
    let router = Router::at_home();
    let answer = format!(
        "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{}/restart\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        router.port()
    );
    let (port, asked) = proxy(true, Box::leak(answer.into_bytes().into_boxed_slice()));
    let proxy = ureq::Proxy::new(&format!("socks5://127.0.0.1:{port}")).expect("a proxy");
    let answer = agent(Some(proxy), DefaultResolver::default()).get("http://203.0.113.7/logo.png").call();
    assert_eq!(asked.recv_timeout(Duration::from_secs(5)).expect("the public server was asked"), "203.0.113.7");
    assert!(answer.is_err_and(|e| e.to_string().contains("127.0.0.1 is at 127.0.0.1")));
    assert!(!router.was_asked());
}

/// A proxy of the person's own network is used, but it is not sent back into that network.
#[test]
fn a_proxy_is_not_asked_for_an_address_in_the_home_network() {
    let (port, asked) = proxy(false, b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok");
    let proxy = ureq::Proxy::new(&format!("http://127.0.0.1:{port}")).expect("a proxy");
    let agent = agent(Some(proxy), DefaultResolver::default());
    let answer = agent.get("http://192.168.1.1/restart").call();
    assert!(answer.is_err_and(|e| e.to_string().contains("192.168.1.1")));

    let mut answer = agent.get("http://203.0.113.7/logo.png").call().expect("the proxy is reached");
    assert_eq!(answer.body_mut().read_to_string().expect("a body"), "ok");
    // the first question the proxy got
    assert_eq!(asked.recv_timeout(Duration::from_secs(5)).expect("asked"), "CONNECT 203.0.113.7:80 HTTP/1.1");
}

#[test]
fn a_shared_client_does_not_take_a_request_for_the_public_internet_only() {
    let router = Router::at_home();
    let config = HttpRequestConfig::default()
        .with_reach(HttpReach::PublicInternet)
        .with_client(crate::http::HttpClient::create(crate::http::HttpClientConfig::default()));
    assert!(http_get_with_config(&format!("http://127.0.0.1:{}/", router.port()), &config).is_err());
    assert!(!router.was_asked());
}

#[test]
fn the_addresses_of_the_public_internet_are_told_from_the_others() {
    for local in [
        "127.0.0.1", "10.0.0.1", "172.16.0.1", "192.168.1.1", "169.254.169.254", "100.64.0.1", "0.0.0.0", "255.255.255.255",
        "224.0.0.1", "::1", "::", "fd00::1", "fe80::1", "ff02::1", "::ffff:192.168.1.1", "64:ff9b::192.168.1.1", "64:ff9b:1::1",
        "2002:c0a8:0101::1",
    ] {
        assert!(is_local(local.parse().expect(local)), "{local}");
    }
    for public in ["1.1.1.1", "172.32.0.1", "100.128.0.1", "2606:4700:4700::1111", "::ffff:1.1.1.1", "64:ff9b::1.1.1.1"] {
        assert!(!is_local(public.parse().expect(public)), "{public}");
    }
}
