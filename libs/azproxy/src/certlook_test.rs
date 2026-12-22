use std::{
    io::Write,
    net::TcpListener,
    thread,
    time::Instant,
};

use azul_crypto::rng::OsRng;

use super::*;
use crate::{
    clock,
    limits::Limits,
    pki, selfsigned,
    tls::{self, Certificates, Loaded, Policy, TlsStream},
};

const HOST: &str = "example.test";

/// A server of this crate that shows `loaded` for [`HOST`], for `times` connections.
fn server(loaded: Option<Loaded>, times: usize) -> SocketAddr {
    let certificates = Arc::new(Certificates::new());
    if let Some(loaded) = loaded {
        certificates.set(HOST, loaded);
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let config = tls::server_config(Arc::clone(&certificates), Policy::Hybrid).unwrap();
    thread::spawn(move || {
        for socket in listener.incoming().take(times).flatten() {
            if let Ok(mut stream) = TlsStream::accept(&config, &certificates, socket, Instant::now() + Duration::from_secs(10)) {
                stream.finish();
            }
        }
    });
    address
}

fn of_authority(pki: &pki::Pki) -> Loaded {
    tls::load(&pki.chain_pem, &pki.key_pem, &Limits::default(), Policy::Hybrid, clock::now()).unwrap()
}

fn roots(pki: &pki::Pki) -> RootCertStore {
    let mut roots = RootCertStore::empty();
    roots.add(CertificateDer::from(pki.ca_der.clone())).unwrap();
    roots
}

#[test]
fn a_certificate_of_a_trusted_authority_is_trusted_and_the_same_one_without_that_root_is_not() {
    let pki = pki::make(&[HOST], pki::LONG, 1);
    let address = server(Some(of_authority(&pki)), 2);
    let good = shown(HOST, address, roots(&pki), WAIT).unwrap().unwrap();
    assert!(good.trusted && !good.own, "{good:?}");
    assert_eq!(good.not_after, pki::LONG.1);
    let unknown = shown(HOST, address, browser_roots(), WAIT).unwrap().unwrap();
    assert!(!unknown.trusted && !unknown.own, "{unknown:?}");
    assert_eq!(unknown.issuer, good.issuer);
}

#[test]
fn the_pair_a_server_makes_for_itself_is_its_own_issuer_and_never_trusted() {
    let bundle = selfsigned::make(HOST, clock::now(), &mut OsRng).unwrap();
    let loaded = crate::certs::check(&bundle, &Limits::default(), Policy::Hybrid, clock::now(), Some(HOST)).unwrap();
    let seen = shown(HOST, server(Some(loaded), 1), browser_roots(), WAIT).unwrap().unwrap();
    assert!(seen.own && !seen.trusted, "{seen:?}");
    assert_eq!(seen.issuer, HOST);
}

#[test]
fn a_server_that_has_a_certificate_for_another_host_only_shows_nothing_for_this_one() {
    let pki = pki::make(&["other.test"], pki::LONG, 1);
    let certificates = Arc::new(Certificates::new());
    certificates.set("other.test", of_authority(&pki));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let config = tls::server_config(Arc::clone(&certificates), Policy::Hybrid).unwrap();
    thread::spawn(move || {
        if let Ok((socket, _)) = listener.accept() {
            let _ = TlsStream::accept(&config, &certificates, socket, Instant::now() + Duration::from_secs(10));
        }
    });
    assert_eq!(shown(HOST, address, roots(&pki), WAIT).unwrap(), None);
}

#[test]
fn no_certificate_no_tls_and_no_server_are_told_apart() {
    assert_eq!(shown(HOST, server(None, 1), browser_roots(), WAIT).unwrap(), None);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let plain = listener.local_addr().unwrap();
    thread::spawn(move || {
        if let Ok((mut socket, _)) = listener.accept() {
            let _ = socket.write_all(b"HTTP/1.0 400 Bad Request\r\n\r\n");
        }
    });
    assert_eq!(shown(HOST, plain, browser_roots(), WAIT).unwrap(), None);
    let closed = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
    assert_eq!(shown(HOST, closed, browser_roots(), WAIT).unwrap_err().code, "no-answer");
    assert_eq!(shown("not a host", closed, browser_roots(), WAIT).unwrap_err().exit, 64);
}

#[test]
fn the_name_of_an_issuer_is_plain_text() {
    assert_eq!(der::issuer(b"no certificate"), None);
    let pki = pki::make(&[HOST], pki::LONG, 1);
    let leaf = CertificateDer::from(pki.ca_der.clone());
    let (name, own) = der::issuer(leaf.as_ref()).unwrap();
    assert!(own, "an authority is its own issuer");
    assert!(!name.is_empty() && name.chars().count() <= 64 && name.chars().all(|c| !c.is_control()));
}

/// `AZPROXY_LOOK="HOST ADDRESS:443"`: what a server on the net shows. It only looks.
#[test]
#[cfg_attr(not(feature = "real-network"), ignore = "asks a server on the net")]
fn a_server_on_the_net() {
    let asked = std::env::var("AZPROXY_LOOK").expect("AZPROXY_LOOK");
    let (host, address) = asked.split_once(' ').expect("HOST ADDRESS:PORT");
    println!("{:?}", shown(host, address.parse().expect("an address"), browser_roots(), WAIT));
}

/// Finding 16 of the review of 22 December: the wait was the one of a read, so a server that sent a byte now and then held the look.
#[test]
fn a_server_that_drips_does_not_hold_the_look() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let _ = socket.write_all(&[0x16, 0x03, 0x03, 0x40, 0x00]);
        for _ in 0..100 {
            thread::sleep(Duration::from_millis(100));
            if socket.write_all(&[2]).is_err() {
                break;
            }
        }
    });
    let start = Instant::now();
    assert_eq!(shown(HOST, address, browser_roots(), Duration::from_millis(500)).unwrap(), None);
    assert!(start.elapsed() < Duration::from_secs(3), "{:?}", start.elapsed());
}
