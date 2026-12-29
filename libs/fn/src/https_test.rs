use std::{
    io::{self, Write},
    net::TcpListener,
    sync::Arc,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use azlin_tls_server::{load, pki, server_config, Caps, Certificates, Policy, TlsStream};
use serde_json::{json, Value};

use super::*;

/// The code points of the two hybrid groups.
const HYBRID: [u16; 2] = [0x11ED, 0x11EC];

struct Served {
    url: String,
    /// The authority of its certificate.
    root: String,
    /// The group of the key exchange and the request, or why there was none.
    seen: JoinHandle<io::Result<(Option<u16>, String)>>,
}

/// A server on this computer that reads one request and answers with `reply`.
fn serve(reply: String) -> Served {
    let pki = pki::make(&["127.0.0.1"], pki::LONG, 7);
    let certificates = Arc::new(Certificates::new());
    certificates.set_only(load(&pki.chain_pem, &pki.key_pem, &Caps::default(), unix_now()).unwrap());
    let config = server_config(Arc::clone(&certificates), Policy::Hybrid).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("https://{}/v1/orders", listener.local_addr().unwrap());
    let seen = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut stream = TlsStream::accept(&config, &certificates, listener.accept()?.0, deadline)?;
        let (mut request, mut part) = (Vec::new(), [0u8; 4096]);
        while !is_whole(&request) {
            match stream.read_by(&mut part, deadline)? {
                0 => break,
                count => request.extend_from_slice(&part[..count]),
            }
        }
        stream.write_all(reply.as_bytes())?;
        stream.finish();
        Ok((stream.group(), String::from_utf8_lossy(&request).into_owned()))
    });
    let chain = String::from_utf8(pki.chain_pem).unwrap();
    Served { url, root: chain[chain.rfind("-----BEGIN").unwrap()..].to_string(), seen }
}

/// Whether the head of a request and as many bytes as it announces are there.
fn is_whole(request: &[u8]) -> bool {
    let text = String::from_utf8_lossy(request).to_ascii_lowercase();
    let Some((head, body)) = text.split_once("\r\n\r\n") else { return false };
    let length = head.lines().find_map(|line| line.strip_prefix("content-length:")).map_or(0, |length| length.trim().parse().unwrap());
    body.len() >= length
}

fn answer(status: &str, more: &str, body: &str) -> String {
    format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{more}Connection: close\r\n\r\n{body}", body.len())
}

#[test]
fn a_request_goes_out_with_its_key_over_a_hybrid_key_exchange_and_the_answer_comes_back() {
    let served = serve(answer("200 OK", "", r#"{"url":"https://pay.test/7"}"#));
    let web = Https::believing(&[served.root]).unwrap();
    let mut came = web.agent(&served.url).post(&served.url).header("Authorization", "Bearer sk-1").send_json(json!({ "cart": 7 })).unwrap();
    assert_eq!(came.body_mut().read_json::<Value>().unwrap()["url"], "https://pay.test/7");
    let (group, request) = served.seen.join().unwrap().unwrap();
    assert!(group.is_some_and(|group| HYBRID.contains(&group)), "{group:?}");
    let (head, body) = request.split_once("\r\n\r\n").unwrap();
    let head = head.to_ascii_lowercase();
    assert!(head.starts_with("post /v1/orders http/1.1\r\n") && head.lines().any(|line| line == "authorization: bearer sk-1"), "{request}");
    assert_eq!(serde_json::from_str::<Value>(body).unwrap(), json!({ "cart": 7 }));
}

#[test]
fn a_host_with_a_certificate_of_an_unknown_authority_gets_no_request() {
    let served = serve(answer("200 OK", "", "{}"));
    let web = Https::new();
    let error = web.agent(&served.url).get(&served.url).header("Authorization", "Bearer sk-1").call().unwrap_err();
    let Failed(why) = web.why(&served.url, &error) else { panic!("the visitor would see it") };
    assert!(why.starts_with(&served.url) && !why.contains("sk-1"), "{why}");
    assert!(served.seen.join().unwrap().is_err(), "the request was read");
}

#[test]
fn a_redirect_is_an_answer_and_an_error_status_is_an_error() {
    let elsewhere = TcpListener::bind("127.0.0.1:0").unwrap();
    elsewhere.set_nonblocking(true).unwrap();
    let served = serve(answer("302 Found", &format!("Location: https://{}/\r\n", elsewhere.local_addr().unwrap()), ""));
    let web = Https::believing(&[served.root]).unwrap();
    assert_eq!(web.agent(&served.url).get(&served.url).call().unwrap().status().as_u16(), 302);
    assert!(elsewhere.accept().is_err(), "the other host was asked");

    let served = serve(answer("402 Payment Required", "", r#"{"error":"declined"}"#));
    let web = Https::believing(&[served.root]).unwrap();
    assert!(matches!(web.agent(&served.url).get(&served.url).call(), Err(Error::StatusCode(402))));
}

#[test]
fn nothing_goes_out_without_tls() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    assert!(Https::new().agent(&url).get(&url).call().is_err());
    assert!(listener.accept().is_err(), "it connected");
}

#[test]
fn a_host_without_a_hybrid_key_exchange_is_named_with_a_reason() {
    assert!(matches!(Https::new().also_without_hybrid("old.example", ""), Err(Failed(why)) if why.contains("old.example")));
    let web = Https::new().also_without_hybrid("old.example", "it has none yet").unwrap();
    let now = unix_now();
    assert!(!web.tls.is_strict_for("old.example", now) && web.tls.is_strict_for("api.pay.example", now), "one host does not open the others");
    assert!(Https::believing(&["no certificate".to_string()]).is_err());
}
