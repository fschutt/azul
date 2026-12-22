use super::*;

const KEY: &str = "a-secret-of-the-hook";

fn start() -> (SocketAddr, Arc<Bell>) {
    let bell = Arc::new(Bell::default());
    (listen(0, Zeroizing::new(KEY.to_string()), bell.clone()).unwrap(), bell)
}

/// Sends the bytes and gives the number of the answer; 0 for none.
fn call(address: SocketAddr, bytes: &[u8]) -> u16 {
    let mut stream = TcpStream::connect(address).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    let _ = stream.write_all(bytes);
    let mut text = String::new();
    let _ = stream.read_to_string(&mut text);
    text.split(' ').nth(1).and_then(|code| code.parse().ok()).unwrap_or(0)
}

fn post(headers: &str, body: &str) -> Vec<u8> {
    format!("POST /hook HTTP/1.1\r\nHost: x\r\n{headers}Content-Length: {}\r\n\r\n{body}", body.len()).into_bytes()
}

fn signed(key: &str, body: &str) -> String {
    azul_crypto::vectors::encode_hex(&kdf::mac_sha256(key.as_bytes(), body.as_bytes()).unwrap())
}

const SOON: Duration = Duration::from_millis(10);
const LONG: Duration = Duration::from_secs(20);

#[test]
fn a_signed_call_wakes_the_watcher_once() {
    let (address, bell) = start();
    let body = r#"{"ref": "refs/heads/main"}"#;
    let whole = post(&format!("X-Hub-Signature-256: sha256={}\r\n", signed(KEY, body)), body);
    assert_eq!(call(address, &whole), 204);
    assert!(bell.wait(LONG) && !bell.wait(SOON));
    // the same call again is answered and not heard, also under another id
    assert_eq!(call(address, &whole), 204);
    assert_eq!(call(address, &post(&format!("X-GitHub-Delivery: other\r\nX-Hub-Signature-256: sha256={}\r\n", signed(KEY, body)), body)), 204);
    assert!(!bell.wait(SOON));
    // Forgejo and Gitea name the header in their own way
    let other = r#"{"ref": "refs/heads/two"}"#;
    assert_eq!(call(address, &post(&format!("X-Gitea-Signature: {}\r\n", signed(KEY, other)), other)), 204);
    assert!(bell.wait(LONG));
}

#[test]
fn a_call_that_is_not_vouched_for_is_not_heard() {
    let (address, bell) = start();
    let body = "{}";
    for headers in [
        String::new(),
        format!("X-Hub-Signature-256: sha256={}\r\n", signed("another-secret-of-16", body)),
        format!("X-Hub-Signature-256: sha256={}\r\n", signed(KEY, "{} ")),
        format!("X-Hub-Signature-256: {}\r\n", signed(KEY, body)),
        "X-Hub-Signature-256: sha256=\r\n".to_string(),
        "X-Hub-Signature-256: sha256=zz\r\n".to_string(),
        // SHA-1 is not taken
        "X-Hub-Signature: sha1=da39a3ee5e6b4b0d3255bfef95601890afd80709\r\n".to_string(),
        // a wrong signature is not mended by a token beside it
        format!("X-Hub-Signature-256: sha256=00\r\nX-Gitlab-Token: {KEY}\r\n"),
        "X-Gitlab-Token: a-secret-of-the-hooK\r\n".to_string(),
        "X-Gitlab-Token: \r\n".to_string(),
    ] {
        assert_eq!(call(address, &post(&headers, body)), 401, "{headers:?}");
    }
    assert!(!bell.wait(SOON));
}

#[test]
fn gitlab_sends_the_secret_itself() {
    let (address, bell) = start();
    let of = |id: &str| post(&format!("X-Gitlab-Token: {KEY}\r\nX-Gitlab-Event-UUID: {id}\r\n"), "{}");
    assert_eq!(call(address, &of("1")), 204);
    assert!(bell.wait(LONG));
    assert_eq!(call(address, &of("1")), 204);
    assert!(!bell.wait(SOON));
    assert_eq!(call(address, &of("2")), 204);
    assert!(bell.wait(LONG));
}

#[test]
fn a_call_that_is_too_large_or_damaged_is_refused_and_the_next_one_is_heard() {
    let (address, bell) = start();
    assert_eq!(call(address, b"GET / HTTP/1.1\r\nHost: x\r\n\r\n"), 405);
    assert_eq!(call(address, b"POST / HTTP/1.1\r\nHost: x\r\n\r\n"), 411);
    assert_eq!(call(address, b"POST / HTTP/1.1\r\nContent-Length: 2\r\nContent-Length: 3\r\n\r\nabc"), 411);
    assert_eq!(call(address, b"POST / HTTP/1.1\r\nContent-Length: -1\r\n\r\n"), 400);
    assert_eq!(call(address, format!("POST / HTTP/1.1\r\nContent-Length: {}\r\n\r\n", MOST_BODY + 1).as_bytes()), 413);
    let head = format!("POST / HTTP/1.1\r\nX: {}\r\n\r\n", "y".repeat(MOST_HEAD));
    assert!(matches!(call(address, head.as_bytes()), 400 | 0));
    // a caller that goes away in the middle
    let mut half = TcpStream::connect(address).unwrap();
    half.write_all(b"POST / HTTP/1.1\r\nContent-Length: 100\r\n\r\nabc").unwrap();
    drop(half);
    assert!(!bell.wait(SOON));
    let body = "{\"n\": 1}";
    assert_eq!(call(address, &post(&format!("X-Hub-Signature-256: sha256={}\r\n", signed(KEY, body)), body)), 204);
    assert!(bell.wait(LONG));
}

#[test]
fn a_slow_caller_does_not_hold_its_place() {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let mut caller = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (mut stream, _) = listener.accept().unwrap();
    caller.write_all(b"POST / HTTP/1.1\r\n").unwrap();
    let began = Instant::now();
    assert!(matches!(read(&mut stream, Duration::from_millis(200)), Err(Answer::Refused(400))));
    assert!(began.elapsed() < Duration::from_secs(5));
}

#[test]
fn a_short_secret_starts_no_listener() {
    let why = listen(0, Zeroizing::new("short".to_string()), Arc::new(Bell::default())).unwrap_err();
    assert!(why.contains(SECRET) && !why.contains("short\""), "{why}");
}

#[test]
fn a_ring_between_two_waits_is_not_lost() {
    let bell = Bell::default();
    bell.ring();
    bell.ring();
    assert!(bell.wait(Duration::ZERO) && !bell.wait(Duration::ZERO));
}

#[test]
fn the_oldest_call_is_forgotten_first() {
    let mut known = Known::default();
    let mark = |n: usize| {
        let mut mark = [0u8; 32];
        mark[..8].copy_from_slice(&(n as u64).to_le_bytes());
        mark
    };
    assert!((0..=MOST_KNOWN).all(|n| known.take(mark(n))));
    assert!(!known.take(mark(MOST_KNOWN)) && known.take(mark(0)));
    assert_eq!(known.0.len(), MOST_KNOWN);
}
