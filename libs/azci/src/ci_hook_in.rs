//! The call of a server that something was pushed: `azci run ci:push --on-push --hook PORT`.
//!
//! The listener is on this machine only (127.0.0.1); the way in from outside is a route of the person's own azproxy. A call says one thing: look
//! now. What it says about commits is not read, so a forged call could at worst cause a look, and it is refused before that: the call carries the
//! HMAC of its body under a secret (GitHub, Forgejo, Gitea) or the secret itself (GitLab). A call that came before is not heard again. The looks at
//! the set time go on beside it, for a call that is lost.

use std::{
    collections::VecDeque,
    io::{Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream},
    sync::{Arc, Condvar, Mutex, PoisonError},
    time::{Duration, Instant},
};

use azlin_secrets::Zeroizing;
use azul_crypto::{ct::ct_eq, kdf};

/// The name of the secret in the store of this machine.
pub static SECRET: &str = "AZCI_HOOK_SECRET";
/// A shorter secret can be guessed.
const LEAST_SECRET: usize = 16;
const MOST_HEAD: usize = 16 << 10;
/// GitHub sends at most 25 MiB; a push of a few commits is some KiB. A larger call is refused, and the look at the set time finds the commit.
const MOST_BODY: usize = 4 << 20;
/// How long a caller may take for the whole call.
const PATIENCE: Duration = Duration::from_secs(10);
const MOST_AT_ONCE: usize = 8;
/// How many calls are remembered.
const MOST_KNOWN: usize = 1_000;
/// Two looks are at least this far apart, however many calls come.
pub const LEAST_GAP: Duration = Duration::from_secs(3);

/// Wakes the watcher.
#[derive(Debug, Default)]
pub struct Bell {
    rung: Mutex<bool>,
    wake: Condvar,
}

impl Bell {
    pub fn ring(&self) {
        *self.rung.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.wake.notify_all();
    }

    /// Waits until it rings, at most `limit`. Whether it rang; a ring between two waits is not lost.
    pub fn wait(&self, limit: Duration) -> bool {
        let until = Instant::now() + limit;
        let mut rung = self.rung.lock().unwrap_or_else(PoisonError::into_inner);
        while !*rung {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            rung = self.wake.wait_timeout(rung, left).unwrap_or_else(PoisonError::into_inner).0;
        }
        *rung = false;
        true
    }
}

/// The calls that were heard, by the digest of what they carried.
#[derive(Default)]
struct Known(VecDeque<[u8; 32]>);

impl Known {
    /// Whether the call is new; then it is remembered.
    fn take(&mut self, mark: [u8; 32]) -> bool {
        if self.0.contains(&mark) {
            return false;
        }
        if self.0.len() >= MOST_KNOWN {
            self.0.pop_front();
        }
        self.0.push_back(mark);
        true
    }
}

/// What came in: the headers in lower case, and the body.
struct Request {
    line: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(there, _)| there == name).map(|(_, value)| value.as_str())
    }
}

/// The answer to a call, by its number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// Heard: a look follows.
    Heard,
    /// The same call came before.
    Again,
    Unknown,
    Refused(u16),
}

impl Answer {
    fn status(self) -> &'static str {
        match self {
            Answer::Heard | Answer::Again => "204 No Content",
            Answer::Unknown => "401 Unauthorized",
            Answer::Refused(405) => "405 Method Not Allowed",
            Answer::Refused(411) => "411 Length Required",
            Answer::Refused(413) => "413 Content Too Large",
            Answer::Refused(_) => "400 Bad Request",
        }
    }
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if text.len() % 2 != 0 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..text.len()).step_by(2).map(|at| u8::from_str_radix(&text[at..at + 2], 16).ok()).collect()
}

/// Whether the caller knows the secret, and the mark by which the call is known again.
fn vouched(request: &Request, secret: &[u8]) -> Option<[u8; 32]> {
    let of_body = kdf::mac_sha256(secret, &request.body).ok()?;
    let signature = request.header("x-hub-signature-256").map(|text| text.strip_prefix("sha256=").unwrap_or("")).or_else(|| request.header("x-forgejo-signature")).or_else(|| request.header("x-gitea-signature"));
    if let Some(signature) = signature {
        let given = unhex(signature.trim())?;
        return ct_eq(&given, &of_body).then_some(of_body);
    }
    // GitLab sends the secret itself; its calls differ by their id, which nothing vouches for but the secret beside it
    let token = request.header("x-gitlab-token")?;
    if !ct_eq(token.as_bytes(), secret) {
        return None;
    }
    let mut marked = request.body.clone();
    marked.extend_from_slice(request.header("x-gitlab-event-uuid").unwrap_or("").as_bytes());
    kdf::mac_sha256(secret, &marked).ok()
}

fn judge(request: &Request, secret: &[u8], known: &Mutex<Known>) -> Answer {
    if !request.line.starts_with("POST ") {
        return Answer::Refused(405);
    }
    match vouched(request, secret) {
        None => Answer::Unknown,
        Some(mark) if known.lock().unwrap_or_else(PoisonError::into_inner).take(mark) => Answer::Heard,
        Some(_) => Answer::Again,
    }
}

/// Reads one call. The time is counted for all of it, so a caller that sends a byte now and then does not hold a place.
fn read(stream: &mut TcpStream, patience: Duration) -> Result<Request, Answer> {
    let until = Instant::now() + patience;
    let mut bytes = Vec::new();
    let mut part = [0u8; 8192];
    let mut more = |bytes: &mut Vec<u8>, most: usize| -> Result<usize, Answer> {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() || stream.set_read_timeout(Some(left)).is_err() {
            return Err(Answer::Refused(400));
        }
        let room = most.saturating_sub(bytes.len()).min(part.len());
        let got = stream.read(&mut part[..room]).map_err(|_| Answer::Refused(400))?;
        bytes.extend_from_slice(&part[..got]);
        Ok(got)
    };
    let end = loop {
        if let Some(at) = bytes.windows(4).position(|four| four == b"\r\n\r\n") {
            break at;
        }
        if bytes.len() >= MOST_HEAD || more(&mut bytes, MOST_HEAD)? == 0 {
            return Err(Answer::Refused(400));
        }
    };
    let head = String::from_utf8_lossy(&bytes[..end]).into_owned();
    let mut lines = head.split("\r\n");
    let line = lines.next().unwrap_or("").to_string();
    let headers: Vec<(String, String)> = lines.filter_map(|line| line.split_once(':')).map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim().to_string())).collect();
    let mut request = Request { line, headers, body: bytes.split_off(end + 4) };
    if !request.line.starts_with("POST ") {
        return Ok(request);
    }
    let lengths: Vec<&(String, String)> = request.headers.iter().filter(|(name, _)| name == "content-length").collect();
    let [(_, length)] = lengths.as_slice() else { return Err(Answer::Refused(411)) };
    let length: usize = length.parse().map_err(|_| Answer::Refused(400))?;
    if length > MOST_BODY {
        return Err(Answer::Refused(413));
    }
    while request.body.len() < length {
        if more(&mut request.body, length)? == 0 {
            return Err(Answer::Refused(400));
        }
    }
    request.body.truncate(length);
    Ok(request)
}

fn serve_one(mut stream: TcpStream, secret: &[u8], known: &Mutex<Known>, bell: &Bell) {
    let answer = match read(&mut stream, PATIENCE) {
        Ok(request) => judge(&request, secret, known),
        Err(answer) => answer,
    };
    if answer == Answer::Heard {
        bell.ring();
    }
    let _ = stream.set_write_timeout(Some(PATIENCE));
    let _ = stream.write_all(format!("HTTP/1.1 {}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n", answer.status()).as_bytes());
}

/// Starts the listener on 127.0.0.1. The address it is on: port 0 takes a free one.
pub fn listen(port: u16, secret: Zeroizing<String>, bell: Arc<Bell>) -> Result<SocketAddr, String> {
    if secret.len() < LEAST_SECRET {
        return Err(format!("the secret {SECRET} is shorter than {LEAST_SECRET} letters: azci secret rotate {SECRET} makes one"));
    }
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).map_err(|e| format!("--hook {port}: {e}"))?;
    let address = listener.local_addr().map_err(|e| e.to_string())?;
    let secret = Arc::new(secret);
    let known = Arc::new(Mutex::new(Known::default()));
    let places = Arc::new(());
    let spawned = std::thread::Builder::new().name("hook".to_string()).spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else {
                // no file is left for a connection: the next one may find one
                std::thread::sleep(Duration::from_millis(100));
                continue;
            };
            // each call that is served holds one of the places
            if Arc::strong_count(&places) > MOST_AT_ONCE {
                continue;
            }
            let (secret, known, bell, place) = (secret.clone(), known.clone(), bell.clone(), places.clone());
            let _ = std::thread::Builder::new().name("hook-call".to_string()).spawn(move || {
                serve_one(stream, secret.as_bytes(), &known, &bell);
                drop(place);
            });
        }
    });
    spawned.map_err(|e| format!("--hook {port}: {e}"))?;
    Ok(address)
}

#[cfg(test)]
#[path = "ci_hook_in_test.rs"]
mod tests;
