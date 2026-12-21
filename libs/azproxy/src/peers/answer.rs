//! The side of a link that answers: another server of the network asks how this one stands, says that a site was written to, or passes a
//! request of an app. What it passes runs here or is refused; it is never passed on.

use std::{
    cell::RefCell,
    io::{self, BufReader, Cursor, Read, Write},
    net::{IpAddr, Ipv4Addr, TcpStream},
    sync::{atomic::Ordering, Arc},
    time::{Duration, Instant},
};

use azrun::{
    bridge::Visit,
    http::{self as raw, Request},
};
use azlin_sdt::text::unhex;
use azul_crypto::rng::OsRng;

use super::{
    channel::{self, Channel, Kind, PIECE},
    files,
    hub::Hub,
    pass::{run_here, status_of, Refused},
    peer::HANDSHAKE_TIME,
};
use crate::{http, limits::Limits, server::Wire};

/// The seconds a link waits for the next question.
pub const IDLE_SECONDS: u64 = 60;
/// The handshakes that run at the same moment at most.
const MOST_HANDSHAKES: usize = 32;
/// The most seconds an app may be given.
const MOST_WAIT: u64 = 3600;
/// The bytes of a body that are read and dropped after a refusal, so that the link can be used again.
const MOST_DRAINED: u64 = 1024 * 1024;

/// The network a request asks a link of, when it is one.
#[must_use]
pub fn wanted(request: &http::Request, head: &[u8]) -> Option<String> {
    let network = request.path.strip_prefix(channel::PATH_PREFIX)?;
    let asks = std::str::from_utf8(head).ok()?.lines().any(|line| line.split_once(':').is_some_and(|(name, value)| name.eq_ignore_ascii_case("upgrade") && value.trim() == channel::PROTOCOL));
    (asks && crate::home::valid_name(network)).then(|| network.to_string())
}

/// Takes a link on `wire` and answers its questions until it ends. `rest` is what came after the request.
pub(crate) fn serve(hub: &Arc<Hub>, network: &str, wire: Wire, rest: Vec<u8>, limits: &Limits) {
    let Wire::Plain(mut stream) = wire else { return };
    let known = hub.roster().lists.iter().any(|list| list.network == network);
    let busy = hub.handshakes.fetch_add(1, Ordering::SeqCst) >= MOST_HANDSHAKES;
    let opened = if known && !busy { open(hub, network, stream, rest) } else { let _ = http::write_response(&mut stream, &http::plain(if known { 503 } else { 404 }, "no link", hub.now()), None); None };
    hub.handshakes.fetch_sub(1, Ordering::SeqCst);
    let Some(mut channel) = opened else { return };
    let _ = channel.set_write_time(Duration::from_secs(limits.write_seconds));
    let own = hub.own().to_string();
    while let Ok((Kind::Ask, question)) = channel.receive(Instant::now() + Duration::from_secs(IDLE_SECONDS)) {
        // A server that was taken off the list is heard no more, on a link that is open too.
        if !hub.roster().is_member(network, &channel.peer, &own) {
            return;
        }
        let Ok(question) = String::from_utf8(question) else { return };
        if answer(hub, &mut channel, &question, limits).is_err() {
            return;
        }
    }
}

fn open(hub: &Arc<Hub>, network: &str, mut stream: TcpStream, rest: Vec<u8>) -> Option<Channel> {
    stream.write_all(channel::accepted().as_bytes()).ok()?;
    let roster = hub.roster();
    channel::answer(stream, rest, network, hub.key(), &|id| roster.is_member(network, id, hub.own()), &mut OsRng, Instant::now() + HANDSHAKE_TIME).ok()
}

/// A short answer: its first record, its body, the end.
fn say(channel: &mut Channel, first: &str, body: &[u8], load: &str) -> io::Result<()> {
    channel.send(Kind::Reply, first.as_bytes())?;
    for piece in body.chunks(PIECE) {
        channel.send(Kind::Data, piece)?;
    }
    channel.send(Kind::End, load.as_bytes())
}

fn answer(hub: &Arc<Hub>, channel: &mut Channel, question: &str, limits: &Limits) -> io::Result<()> {
    let (first, rest) = question.split_once('\n').unwrap_or((question, ""));
    let words: Vec<&str> = first.split(' ').collect();
    match words.as_slice() {
        ["health"] => say(channel, "ok", hub.report().to_text().as_bytes(), ""),
        ["changed", app, boot, writes, files] => {
            let peer = channel.peer.clone();
            if let (Ok(boot), Ok(writes)) = (boot.parse(), writes.parse()) {
                hub.heard(&peer, app, boot, writes);
            }
            if let Some(digest) = unhex::<16>(files) {
                hub.heard_files(&peer, app, digest);
            }
            say(channel, "ok", b"", "")
        }
        ["index", app, folder] => match hub.index_text(app, folder) {
            Some(text) => say(channel, "ok", text.as_bytes(), ""),
            None => say(channel, "none", b"", ""),
        },
        ["file", app, folder, path] if hub.shares(app, folder) => files::send(hub, channel, app, folder, path),
        ["secrets", app] => match hub.held_secrets(app) {
            Some(held) => say(channel, "ok", held.to_text().as_bytes(), ""),
            None => say(channel, "none", b"", ""),
        },
        ["pass", app] => pass(hub, channel, app, rest, limits),
        _ => say(channel, "unknown", b"", ""),
    }
}

/// What the other server says about a request it passes.
#[derive(Debug, PartialEq, Eq)]
struct Passed {
    version: Option<u64>,
    address: IpAddr,
    https: bool,
    body_cap: u64,
    wait: Duration,
    offer: bool,
    add: Vec<(String, String)>,
    request: Request,
}

fn read_pass(text: &str, head_bytes: usize) -> Option<Passed> {
    let (lines, head) = text.split_once("\n\n")?;
    let request = raw::read_request(&mut Cursor::new(head), head_bytes.saturating_add(4096)).ok()?;
    let mut passed = Passed { version: None, address: IpAddr::V4(Ipv4Addr::LOCALHOST), https: false, body_cap: 0, wait: Duration::from_secs(60), offer: false, add: Vec::new(), request };
    for line in lines.lines() {
        match line.split_once(' ').unwrap_or((line, "")) {
            ("version", number) => passed.version = Some(number.parse().ok()?),
            ("address", address) => passed.address = address.parse().ok()?,
            ("https", word) => passed.https = word == "1",
            ("body", bytes) => passed.body_cap = bytes.parse().ok()?,
            ("wait", seconds) => passed.wait = Duration::from_secs(seconds.parse::<u64>().ok()?.min(MOST_WAIT)),
            ("offer", _) => passed.offer = true,
            ("add", header) if passed.add.len() < raw::MAX_HEADERS => {
                let (name, value) = header.split_once(": ")?;
                passed.add.push((name.to_string(), value.to_string()));
            }
            _ => {}
        }
    }
    Some(passed)
}

/// The body of a request as it comes over the link.
struct Body<'a, 'b> {
    channel: &'a RefCell<&'b mut Channel>,
    held: Cursor<Vec<u8>>,
    ended: &'a RefCell<bool>,
    wait: Duration,
}

impl Read for Body<'_, '_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        loop {
            let count = self.held.read(buffer)?;
            if count > 0 || buffer.is_empty() || *self.ended.borrow() {
                return Ok(count);
            }
            match self.channel.borrow_mut().receive(Instant::now() + self.wait)? {
                (Kind::Data, piece) => self.held = Cursor::new(piece),
                (Kind::End, _) => *self.ended.borrow_mut() = true,
                _ => return Err(io::ErrorKind::InvalidData.into()),
            }
        }
    }
}

/// The answer on its way back over the link: its status first, then its bytes as they come.
struct Back<'a, 'b> {
    channel: &'a RefCell<&'b mut Channel>,
    started: bool,
    failed: bool,
}

impl Write for Back<'_, '_> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        if buffer.is_empty() || buffer.starts_with(b"HTTP/1.1 100 ") && !self.started {
            return Ok(buffer.len());
        }
        let mut channel = self.channel.borrow_mut();
        let sent = (|| {
            if !self.started {
                channel.send(Kind::Reply, format!("answer {}", status_of(buffer).unwrap_or(200)).as_bytes())?;
                self.started = true;
            }
            buffer.chunks(PIECE).try_for_each(|piece| channel.send(Kind::Data, piece))
        })();
        self.failed |= sent.is_err();
        sent.map(|()| buffer.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn refuse(channel: &mut Channel, refused: &Refused, load: &str) -> io::Result<()> {
    let retry = refused.retry_after.map_or_else(|| "-".to_string(), |seconds| seconds.to_string());
    say(channel, &format!("refused {} {retry} {}\n{}", refused.status, u8::from(refused.again), refused.text), b"", load)
}

/// Runs a request that another server passed, or refuses it.
fn pass(hub: &Arc<Hub>, channel: &mut Channel, app: &str, text: &str, limits: &Limits) -> io::Result<()> {
    let refused = |status: u16, text: &str| Refused { status, text: text.to_string(), retry_after: Some(5), again: status == 503 };
    let Some(passed) = read_pass(text, limits.header_bytes) else { return Err(io::ErrorKind::InvalidData.into()) };
    let state = hub.app(app).state();
    let version = passed.version.or(state.live);
    let ready = version.is_some_and(|version| state.is_ready(version)) && hub.waits_for_database(app).is_none();
    if passed.offer {
        if !ready {
            return refuse(channel, &refused(503, "the app is not ready here"), &hub.load_words(app));
        }
        channel.send(Kind::Reply, b"go")?;
    }
    let link = RefCell::new(channel);
    let ended = RefCell::new(false);
    let mut reader = BufReader::new(Body { channel: &link, held: Cursor::new(Vec::new()), ended: &ended, wait: Duration::from_secs(limits.read_seconds.saturating_add(5)) });
    let mut back = Back { channel: &link, started: false, failed: false };
    let outcome = if ready {
        let visit = Visit { site: app, version: passed.version.filter(|version| state.live != Some(*version)), peer: passed.address, https: passed.https, body_cap: passed.body_cap, wait: passed.wait, add_headers: &passed.add, error_page: None };
        hub.app(app).taken.fetch_add(1, Ordering::Relaxed);
        run_here(hub, app, &passed.request, &mut reader, &mut back, &visit)
    } else {
        Err(refused(503, "the app is not ready here"))
    };
    if back.failed {
        return Err(io::ErrorKind::BrokenPipe.into());
    }
    // What is left of the body: the end alone, or the body of a request that was refused before it was read.
    let mut left = MOST_DRAINED;
    while !*ended.borrow() {
        let received = link.borrow_mut().receive(Instant::now() + Duration::from_secs(limits.read_seconds.saturating_add(5)))?;
        match received {
            (Kind::End, _) => *ended.borrow_mut() = true,
            (Kind::Data, piece) if piece.len() as u64 <= left => left -= piece.len() as u64,
            _ => return Err(io::ErrorKind::InvalidData.into()),
        }
    }
    let started = back.started;
    let channel = link.into_inner();
    let load = hub.load_words(app);
    match outcome {
        Err(refused) => refuse(channel, &refused, &load),
        Ok(_) if started => channel.send(Kind::End, load.as_bytes()),
        // The app gave no byte at all.
        Ok(_) => refuse(channel, &Refused { again: false, ..refused(502, "the app gave no answer") }, &load),
    }
}

#[cfg(test)]
#[path = "answer_test.rs"]
mod tests;
