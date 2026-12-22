use std::{
    io::{Read, Write},
    net::TcpListener,
};

use super::{Net, Trust};
use crate::{
    http::{Http, NetError, Request},
    url::Url,
};

/// Answers one request with `reply` and hands back what came.
fn server(reply: &'static [u8]) -> (Url, std::thread::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = Url::parse(&format!("http://{}/dav/", listener.local_addr().unwrap())).unwrap();
    let thread = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut got = Vec::new();
        let mut buf = [0; 4096];
        while !String::from_utf8_lossy(&got).contains("</x>") {
            let n = stream.read(&mut buf).unwrap();
            if n == 0 {
                break;
            }
            got.extend_from_slice(&buf[..n]);
        }
        stream.write_all(reply).unwrap();
        String::from_utf8_lossy(&got).into_owned()
    });
    (url, thread)
}

fn report(url: &Url, max: u64) -> Request {
    Request {
        method: "REPORT",
        url: url.clone(),
        headers: vec![("Depth", "0".into())],
        body: b"<x>1</x>".to_vec(),
        content_type: "application/xml; charset=utf-8",
        max_answer: max,
    }
}

#[test]
fn a_report_goes_out_as_it_is_and_a_redirect_is_an_answer() {
    let (url, thread) = server(b"HTTP/1.1 301 Moved\r\nLocation: https://evil.example/\r\nContent-Length: 2\r\n\r\nhi");
    let got = Net::new(&Trust::default()).unwrap().send(&report(&url, 100)).unwrap();
    assert_eq!((got.status, got.header("location"), got.body.as_slice()), (301, Some("https://evil.example/"), &b"hi"[..]));
    let sent = thread.join().unwrap();
    assert!(sent.starts_with("REPORT /dav/ HTTP/1.1\r\n"), "{sent}");
    let lower = sent.to_ascii_lowercase();
    assert!(lower.contains("depth: 0\r\n") && lower.contains("accept-encoding: identity\r\n") && sent.ends_with("<x>1</x>"), "{sent}");
}

#[test]
fn an_answer_that_is_too_large_is_refused() {
    let (url, thread) = server(b"HTTP/1.1 207 Multi\r\nContent-Length: 20\r\n\r\n01234567890123456789");
    assert_eq!(Net::new(&Trust::default()).unwrap().send(&report(&url, 10)), Err(NetError::TooLarge));
    thread.join().unwrap();
}

#[test]
fn nobody_there_is_no_connection_and_a_broken_root_connects_nowhere() {
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let url = Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap();
    assert!(matches!(Net::new(&Trust::default()).unwrap().send(&report(&url, 10)), Err(NetError::Offline(_))));
    let trust = Trust { roots: Some(vec!["no certificate".into()]), ..Trust::default() };
    assert!(matches!(Net::new(&trust), Err(NetError::Certificate(_))));
}

/// The roots come from the app; this client itself has to ask what the person has blocked.
#[test]
fn it_follows_what_the_person_has_blocked() {
    use azul_core::tls_testing::{serve_tls, TestCa};
    azlin_trust::testing::follows_the_shared_config(module_path!(), "it_follows_what_the_person_has_blocked", || {
        let ca = TestCa::new("azlin test dav");
        let (port, _seen) = serve_tls(ca.server_for_loopback());
        let trust = Trust { roots: Some(vec![ca.cert_pem.clone()]), ..Trust::default() };
        let url = Url::parse(&format!("https://127.0.0.1:{port}/dav/")).unwrap();
        Net::new(&trust).unwrap().send(&report(&url, 100)).is_ok()
    });
}
