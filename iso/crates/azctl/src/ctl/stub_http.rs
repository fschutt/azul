//! A stand-in HTTP server for the unit tests of azctl's API clients (GitHub, Cloudflare): it
//! records every request and answers each one from the test's own function, one connection at a
//! time, on a port of 127.0.0.1. Plain HTTP/1.1 with `Connection: close`, enough for reqwest.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

/// A port nobody listens on, for a test that needs a connection REFUSED at once: port 1. Never a
/// port a listener of the test process let go of (`bind` on port 0, take the number, drop it): on
/// macOS a socket made while another thread starts a program is inherited by that program (the
/// close-on-exec flag is set after `socket()`), so the "freed" port keeps listening in the child
/// until it ends, takes connections and resets them when it lets go (X-C5B-1: the test of a stop
/// during a wait, and the refund to a closed address, failed in some runs). Port 1 is below the
/// ephemeral range: no `bind` on port 0 holds it, and nothing a child inherited either. (The tests
/// that write `127.0.0.1:1` out say the same.)
pub(crate) fn closed_port() -> u16 {
    1
}

/// A request the server took.
#[derive(Debug, Clone)]
pub(crate) struct Seen {
    pub method: String,
    /// The path with its query (`/repos/a/b/actions/runs/7/artifacts?name=x`).
    pub path: String,
    /// The headers, names in lower case.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Seen {
    /// The value of the header `name` (lower case).
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }

    /// The body as JSON (null when it is none).
    pub fn json(&self) -> serde_json::Value {
        serde_json::from_slice(&self.body).unwrap_or(serde_json::Value::Null)
    }
}

/// An answer.
pub(crate) struct Reply {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Reply {
    pub fn json(status: u16, v: serde_json::Value) -> Reply {
        Reply {
            status,
            headers: vec![("content-type".into(), "application/json".into())],
            body: v.to_string().into_bytes(),
        }
    }

    pub fn text(status: u16, s: &str) -> Reply {
        Reply {
            status,
            headers: vec![("content-type".into(), "text/plain".into())],
            body: s.as_bytes().to_vec(),
        }
    }

    pub fn bytes(status: u16, b: Vec<u8>) -> Reply {
        Reply {
            status,
            headers: vec![("content-type".into(), "application/octet-stream".into())],
            body: b,
        }
    }

    /// A 302 to `location`, the way GitHub hands out an artifact's download.
    pub fn redirect(location: &str) -> Reply {
        Reply {
            status: 302,
            headers: vec![("location".into(), location.into())],
            body: Vec::new(),
        }
    }
}

/// A running stand-in server.
pub(crate) struct StubServer {
    /// `http://127.0.0.1:<port>`.
    pub base: String,
    seen: Arc<Mutex<Vec<Seen>>>,
}

impl StubServer {
    /// Starts a server that answers every request with `answer`; it runs until the test ends.
    pub fn start(answer: impl Fn(&Seen) -> Reply + Send + 'static) -> StubServer {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        let base = format!("http://{}", listener.local_addr().expect("its address"));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let Some(request) = read_request(&stream) else {
                    continue;
                };
                let reply = answer(&request);
                log.lock().expect("the log").push(request);
                let _ = write_reply(stream, reply);
            }
        });
        StubServer { base, seen }
    }

    /// Every request so far, in order.
    pub fn seen(&self) -> Vec<Seen> {
        self.seen.lock().expect("the log").clone()
    }
}

fn read_request(stream: &TcpStream) -> Option<Seen> {
    let mut r = BufReader::new(stream.try_clone().ok()?);
    let mut line = String::new();
    r.read_line(&mut line).ok()?;
    let mut parts = line.split_whitespace();
    let method = parts.next()?.to_string();
    let path = parts.next()?.to_string();
    let mut headers = Vec::new();
    loop {
        let mut h = String::new();
        r.read_line(&mut h).ok()?;
        let h = h.trim_end();
        if h.is_empty() {
            break;
        }
        if let Some((n, v)) = h.split_once(':') {
            headers.push((n.trim().to_ascii_lowercase(), v.trim().to_string()));
        }
    }
    let len = headers
        .iter()
        .find(|(n, _)| n == "content-length")
        .and_then(|(_, v)| v.parse::<usize>().ok())
        .unwrap_or(0);
    let mut body = vec![0u8; len];
    r.read_exact(&mut body).ok()?;
    Some(Seen {
        method,
        path,
        headers,
        body,
    })
}

fn write_reply(mut stream: TcpStream, reply: Reply) -> std::io::Result<()> {
    let mut head = format!(
        "HTTP/1.1 {} Stub\r\ncontent-length: {}\r\nconnection: close\r\n",
        reply.status,
        reply.body.len()
    );
    for (n, v) in &reply.headers {
        head.push_str(&format!("{n}: {v}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    stream.write_all(&reply.body)?;
    stream.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// X-EDGE-C-5: what makes [`closed_port`] closed is a property of the port, not of a lucky run. It
    /// was a freed listener's port, and a freed port is one a bind of port 0 hands to the next test's
    /// server (and, on macOS, one a program another test starts keeps listening on). The port is a
    /// privileged one, below every range the kernel draws a bind of port 0 from (32768 on Linux, 49152
    /// on macOS and in IANA's), so no server of a test run can be given it. RED on the freed-listener
    /// shape, every time: its port is an ephemeral one, above 1,024, and one of the listeners below
    /// may hold it.
    #[test]
    fn x_edge_c_5_the_closed_port_is_below_every_port_a_bind_of_port_zero_is_given() {
        let port = closed_port();
        assert!(
            port < 1024,
            "closed_port() is {port}: a port above the privileged ones is one a bind of port 0 may give another test"
        );
        // the draws of the kernel, kept bound so each is a different port: none is the closed port
        let held: Vec<TcpListener> = (0..64)
            .map(|_| TcpListener::bind("127.0.0.1:0").expect("a bind of port 0"))
            .collect();
        let given: Vec<u16> = held
            .iter()
            .map(|l| l.local_addr().expect("its address").port())
            .collect();
        assert!(
            given.iter().all(|p| *p > port),
            "a bind of port 0 gave {port}: {given:?}"
        );
    }
}
