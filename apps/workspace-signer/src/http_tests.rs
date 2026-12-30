//! The HTTP server: how a request is read (and every way it is refused), how an answer is written,
//! and a real connection on the loopback.

use std::{
    io::{Cursor, Read, Write},
    net::TcpStream,
    sync::Arc,
    time::{Duration, Instant},
};

use serde_json::json;

use crate::http::{read_request, write_response, Handler, ReadError, Request, Response, Server, ServerConfig};

fn read_with(bytes: &[u8], config: &ServerConfig) -> Result<Request, ReadError> {
    read_request(&mut Cursor::new(bytes.to_vec()), config, "10.0.0.1", Instant::now() + Duration::from_secs(5))
}

fn read(bytes: &[u8]) -> Result<Request, ReadError> {
    read_with(bytes, &ServerConfig::default())
}

#[test]
fn a_get_is_read_into_path_query_and_lower_case_headers() {
    let request = read(b"GET /a/b?x=1&y=2 HTTP/1.1\r\nHost: example.org\r\nX-Test:   padded value  \r\n\r\n").unwrap();
    assert_eq!((request.method.as_str(), request.path.as_str(), request.query.as_str()), ("GET", "/a/b", "x=1&y=2"));
    assert_eq!(request.header("x-test"), Some("padded value"));
    assert_eq!(request.header("HOST"), Some("example.org"));
    assert!(request.body.is_empty());
    assert_eq!(request.client, "10.0.0.1");
    assert_eq!(read(b"GET / HTTP/1.0\r\n\r\n").unwrap().path, "/");
}

#[test]
fn a_post_body_is_read_to_its_length_and_no_further() {
    let request = read(b"POST /s HTTP/1.1\r\nContent-Length: 5\r\n\r\nhello and more bytes").unwrap();
    assert_eq!(request.body, b"hello");
    assert_eq!(read(b"POST /s HTTP/1.1\r\nContent-Length: 0\r\n\r\n").unwrap().body, b"");
    // a body that stops early is a peer that went away
    assert_eq!(read(b"POST /s HTTP/1.1\r\nContent-Length: 10\r\n\r\nhello").unwrap_err(), ReadError::Closed);
}

/// A reader that gives one byte at a time, the way a slow link does.
struct OneByte(Cursor<Vec<u8>>);

impl Read for OneByte {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let end = buf.len().min(1);
        self.0.read(&mut buf[..end])
    }
}

#[test]
fn a_request_that_arrives_in_pieces_is_read_the_same() {
    let bytes = b"POST /domainconnect/sign HTTP/1.1\r\nContent-Type: application/json\r\nContent-Length: 11\r\n\r\n{\"a\":\"b\"}  ".to_vec();
    let mut reader = OneByte(Cursor::new(bytes));
    let request = read_request(&mut reader, &ServerConfig::default(), "p", Instant::now() + Duration::from_secs(5)).unwrap();
    assert_eq!(request.body, b"{\"a\":\"b\"}  ");
    assert_eq!(request.header("content-type"), Some("application/json"));
}

#[test]
fn a_request_that_is_not_one_is_refused_with_its_status() {
    let malformed: [&[u8]; 14] = [
        b"GET /x\r\n\r\n",
        b"GET /x HTTP/1.1 extra\r\n\r\n",
        b"get /x HTTP/1.1\r\n\r\n",
        b"GET x HTTP/1.1\r\n\r\n",
        b"GET /x HTTP/2\r\n\r\n",
        b"GET /x HTTP/1.1\r\nno colon here\r\n\r\n",
        b"GET /x HTTP/1.1\r\nbad name: v\r\n\r\n",
        b"GET /x HTTP/1.1\r\n: empty name\r\n\r\n",
        b"GET /a b HTTP/1.1\r\n\r\n",
        b"POST /x HTTP/1.1\r\nContent-Length: abc\r\n\r\n",
        b"POST /x HTTP/1.1\r\nContent-Length: -1\r\n\r\n",
        b"\r\n\r\n",
        b"GET /\xff HTTP/1.1\r\n\r\n",
        b"GET /x HTTP/1.1\r\nX: \xff\r\n\r\n",
    ];
    for bytes in malformed {
        assert_eq!(read(bytes).unwrap_err(), ReadError::Malformed, "{:?}", String::from_utf8_lossy(bytes));
    }
    assert_eq!(ReadError::Malformed.status(), Some(400));
    assert_eq!(read(b"POST /x HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n0\r\n\r\n").unwrap_err(), ReadError::NotSupported);
    assert_eq!(ReadError::NotSupported.status(), Some(501));
    assert_eq!(read(b"").unwrap_err(), ReadError::Closed);
    assert_eq!(read(b"GET / HTTP/1.1\r\nHost: x").unwrap_err(), ReadError::Closed, "no end of the head");
    assert_eq!(ReadError::Closed.status(), None);
}

#[test]
fn a_head_or_a_body_over_its_cap_is_refused_before_it_is_read() {
    let long_target = format!("GET /{} HTTP/1.1\r\n\r\n", "a".repeat(2100));
    assert_eq!(read(long_target.as_bytes()).unwrap_err(), ReadError::Malformed);
    let mut huge_head = b"GET / HTTP/1.1\r\nX: ".to_vec();
    huge_head.extend(vec![b'a'; 9000]);
    assert_eq!(read(&huge_head).unwrap_err(), ReadError::HeadTooLarge, "no end in sight");
    huge_head.extend(b"\r\n\r\n");
    assert_eq!(read(&huge_head).unwrap_err(), ReadError::HeadTooLarge, "an end, but too late");
    let mut many = b"GET / HTTP/1.1\r\n".to_vec();
    for n in 0..65 {
        many.extend(format!("X-{n}: v\r\n").as_bytes());
    }
    many.extend(b"\r\n");
    assert_eq!(read(&many).unwrap_err(), ReadError::HeadTooLarge);
    assert_eq!(ReadError::HeadTooLarge.status(), Some(431));
    let config = ServerConfig { max_body: 100, ..ServerConfig::default() };
    assert!(read_with(b"POST /x HTTP/1.1\r\nContent-Length: 100\r\n\r\n", &config).is_err(), "100 bytes announced and none sent is a closed peer, not a big body");
    assert_eq!(read_with(b"POST /x HTTP/1.1\r\nContent-Length: 101\r\n\r\n", &config).unwrap_err(), ReadError::BodyTooLarge);
    assert_eq!(ReadError::BodyTooLarge.status(), Some(413));
}

#[test]
fn a_deadline_that_has_passed_ends_the_read() {
    let mut reader = Cursor::new(b"GET / HTTP/1.1\r\n".to_vec());
    let past = Instant::now().checked_sub(Duration::from_secs(1)).unwrap_or_else(Instant::now);
    assert_eq!(read_request(&mut reader, &ServerConfig::default(), "p", past).unwrap_err(), ReadError::Closed);
}

#[test]
fn the_client_is_the_peer_or_what_the_proxy_in_front_says() {
    let config = ServerConfig { client_header: Some("Fly-Client-IP".to_string()), ..ServerConfig::default() };
    assert_eq!(read_with(b"GET / HTTP/1.1\r\nfly-client-ip: 198.51.100.4\r\n\r\n", &config).unwrap().client, "198.51.100.4");
    assert_eq!(read_with(b"GET / HTTP/1.1\r\n\r\n", &config).unwrap().client, "10.0.0.1", "no header: the peer");
    assert_eq!(read_with(b"GET / HTTP/1.1\r\nFly-Client-IP:\r\n\r\n", &config).unwrap().client, "10.0.0.1", "an empty header: the peer");
    let long = format!("GET / HTTP/1.1\r\nFly-Client-IP: {}\r\n\r\n", "9".repeat(200));
    assert_eq!(read_with(long.as_bytes(), &config).unwrap().client, "10.0.0.1", "no address: the peer");
    // without the setting the header means nothing
    assert_eq!(read(b"GET / HTTP/1.1\r\nFly-Client-IP: 198.51.100.4\r\n\r\n").unwrap().client, "10.0.0.1");
}

/// A client that writes the header itself, through a proxy that adds its own, does not choose the name its signatures are counted by.
#[test]
fn s0256_a_client_does_not_choose_the_name_it_is_counted_by() {
    let config = ServerConfig { client_header: Some("X-Client".to_string()), ..ServerConfig::default() };
    let client = |lines: &str| read_with(format!("GET / HTTP/1.1\r\n{lines}\r\n").as_bytes(), &config).unwrap().client;
    for chosen in ["X-Client: made-up-1\r\n", "X-Client: made-up-2, 198.51.100.4\r\n", "X-Client: 192.0.2.1\r\nX-Client: 198.51.100.4\r\n"] {
        assert_eq!(client(chosen), "10.0.0.1", "{chosen:?}");
    }
    assert_eq!(client("X-Client: 2001:db8:1:2:aaaa::1\r\n"), client("X-Client: 2001:db8:1:2:bbbb::9\r\n"), "one connection has all addresses of a /64");
    assert_eq!(client("X-Client: ::ffff:198.51.100.4\r\n"), "198.51.100.4");
}

#[test]
fn an_answer_has_its_length_and_closes_and_a_header_cannot_split_it() {
    let mut out = Vec::new();
    let response = Response::bytes(200, "text/plain", b"hi".to_vec()).with_header("X-Fine", "yes").with_header("X-Bad", "a\r\nSet-Cookie: x=1").with_header("Bad\nName", "v");
    write_response(&mut out, &response, false).unwrap();
    let text = String::from_utf8(out).unwrap();
    assert_eq!(text, "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nX-Fine: yes\r\nContent-Length: 2\r\nConnection: close\r\n\r\nhi");
    let mut head = Vec::new();
    write_response(&mut head, &response, true).unwrap();
    let head = String::from_utf8(head).unwrap();
    assert!(head.contains("Content-Length: 2") && !head.ends_with("hi"), "{head}");
    let mut odd = Vec::new();
    write_response(&mut odd, &Response::bytes(299, "text/plain", Vec::new()), false).unwrap();
    assert!(String::from_utf8(odd).unwrap().starts_with("HTTP/1.1 299 Status\r\n"));
    let json = Response::json(429, &json!({ "a": 1 }));
    assert_eq!((json.status, json.body.as_slice()), (429, &b"{\"a\":1}"[..]));
}

struct Echo;

impl Handler for Echo {
    fn handle(&self, request: &Request, now_secs: u64) -> Response {
        Response::json(200, &json!({ "method": request.method, "path": request.path, "query": request.query, "client": request.client, "body": request.body.len(), "now_is_set": now_secs > 1_600_000_000 }))
    }
}

fn exchange(address: std::net::SocketAddr, request: &[u8]) -> String {
    let mut stream = TcpStream::connect(address).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    stream.write_all(request).unwrap();
    let mut out = Vec::new();
    let _ = stream.read_to_end(&mut out);
    String::from_utf8_lossy(&out).into_owned()
}

#[test]
fn a_real_connection_on_the_loopback_gets_the_answer_of_the_handler() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let server = Server::start(listener, Arc::new(Echo), ServerConfig::default()).unwrap();
    let reply = exchange(server.address(), b"POST /x?y=1 HTTP/1.1\r\nHost: a\r\nContent-Length: 3\r\n\r\nabc");
    assert!(reply.starts_with("HTTP/1.1 200 OK\r\n"), "{reply}");
    assert!(reply.contains("Connection: close"));
    let body = reply.split("\r\n\r\n").nth(1).unwrap();
    let value: serde_json::Value = serde_json::from_str(body).unwrap();
    assert_eq!(value, json!({ "method": "POST", "path": "/x", "query": "y=1", "client": "127.0.0.1", "body": 3, "now_is_set": true }));
    // a HEAD request gets the head and no body
    let head = exchange(server.address(), b"HEAD /x HTTP/1.1\r\n\r\n");
    assert!(head.starts_with("HTTP/1.1 200 OK") && head.ends_with("\r\n\r\n"), "{head}");
    // garbage gets a 400 and the server goes on
    assert!(exchange(server.address(), b"nonsense\r\n\r\n").starts_with("HTTP/1.1 400 Bad Request"));
    assert!(exchange(server.address(), b"GET /again HTTP/1.1\r\n\r\n").starts_with("HTTP/1.1 200 OK"));
}

#[test]
fn a_server_that_is_stopped_does_not_answer_and_a_slow_client_is_dropped() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let config = ServerConfig { io_timeout: Duration::from_millis(100), ..ServerConfig::default() };
    let mut server = Server::start(listener, Arc::new(Echo), config).unwrap();
    let address = server.address();
    // half a request, then silence: the server gives up and closes without an answer
    let mut slow = TcpStream::connect(address).unwrap();
    slow.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    slow.write_all(b"GET / HTTP/1.1\r\nHost: ").unwrap();
    let mut out = Vec::new();
    assert_eq!(slow.read_to_end(&mut out).unwrap_or(0), 0);
    server.stop();
    server.stop();
    assert!(TcpStream::connect_timeout(&address, Duration::from_millis(500)).is_err(), "nobody listens after the stop");
}

#[test]
fn more_connections_than_the_cap_get_a_503_and_the_ones_served_are_not_harmed() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let config = ServerConfig { max_connections: 1, io_timeout: Duration::from_secs(2), ..ServerConfig::default() };
    let server = Server::start(listener, Arc::new(Echo), config).unwrap();
    // the first connection is open and silent; it holds the only place
    let first = TcpStream::connect(server.address()).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    let second = exchange(server.address(), b"GET / HTTP/1.1\r\n\r\n");
    assert!(second.starts_with("HTTP/1.1 503 Service Unavailable"), "{second}");
    assert!(second.contains("Retry-After: 1"));
    drop(first);
    // once the first one is given up (timeout) a request is served again
    std::thread::sleep(Duration::from_millis(500));
    let mut third = String::new();
    for _ in 0..40 {
        third = exchange(server.address(), b"GET / HTTP/1.1\r\n\r\n");
        if third.starts_with("HTTP/1.1 200") {
            break;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    assert!(third.starts_with("HTTP/1.1 200 OK"), "{third}");
}
