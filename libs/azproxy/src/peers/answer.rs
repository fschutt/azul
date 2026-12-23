//! The side of a link that answers: another server of the network asks how this one stands, says what changed there, asks for a page, or passes
//! a request of an app. What it passes runs here or is refused; it is never passed on.

use std::{
    cell::{Cell, RefCell},
    io::{self, BufReader, Cursor, Read, Write},
    net::{IpAddr, Ipv4Addr, TcpStream},
    sync::{atomic::Ordering, Arc, Condvar, Mutex, PoisonError},
    time::{Duration, Instant},
};

use azrun::{
    bridge::Visit,
    http::{self as raw, Request},
    stands::Stands,
};
use azul_crypto::rng::OsRng;

use super::{
    channel::{self, Channel, Kind, MOST_QUESTION, PIECE},
    health,
    hub::Hub,
    neighbour,
    numbers::Word,
    pass::{run_here, status_of, Refused, Which},
    peer::{lock, HANDSHAKE_TIME},
};
use crate::{app::Reach, http, limits::Limits, server::Wire};

/// The seconds a link waits for the next question.
pub const IDLE_SECONDS: u64 = 60;
/// The handshakes that run at the same moment at most. The next one waits for its place as long as a handshake may take.
const MOST_HANDSHAKES: usize = 32;
/// Places that callers take and give back; one that finds none waits.
#[derive(Debug, Default)]
pub struct Places {
    taken: Mutex<usize>,
    bell: Condvar,
}

impl Places {
    /// Takes one of `most` places, waiting at most `wait`. Returns whether it has one.
    fn take(&self, most: usize, wait: Duration) -> bool {
        let taken = lock(&self.taken);
        let (mut taken, _) = self.bell.wait_timeout_while(taken, wait, |taken| *taken >= most).unwrap_or_else(PoisonError::into_inner);
        let free = *taken < most;
        *taken += usize::from(free);
        free
    }

    fn give_back(&self) {
        let mut taken = lock(&self.taken);
        *taken = taken.saturating_sub(1);
        drop(taken);
        self.bell.notify_one();
    }
}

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

/// Takes a link on `wire` from the server at `from` (behind a balancer the address in its PROXY header) and answers its questions until it
/// ends. `rest` is what came after the request.
pub(crate) fn serve(hub: &Arc<Hub>, network: &str, wire: Wire, from: Option<IpAddr>, rest: Vec<u8>, limits: &Limits) {
    let Wire::Plain(mut stream) = wire else { return };
    // Only an address of the signed list gets as far as the handshake, as with the other questions of servers. The same words for a network
    // that is not here: a stranger learns nothing from them.
    let expected = from.map(|from| hub.roster().at(Some(network), from, hub.own())).unwrap_or_default();
    if expected.is_empty() {
        let words = format!("no link: {} is no other server of that network", from.map_or_else(|| "this address".to_string(), |from| from.to_canonical().to_string()));
        let _ = http::write_response(&mut stream, &http::plain(403, &words, hub.now()), None);
        return;
    }
    let place = Cell::new(false);
    let opened = open(hub, &expected, stream, network, rest, &place);
    if place.get() {
        hub.handshakes.give_back();
    }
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

/// The handshake with a caller whose key is one of `expected`. A place among the handshakes that run is taken once the caller has named
/// such a key (`place` says so), so connections that say nothing keep nobody out.
fn open(hub: &Arc<Hub>, expected: &[String], mut stream: TcpStream, network: &str, rest: Vec<u8>, place: &Cell<bool>) -> Option<Channel> {
    stream.write_all(channel::accepted().as_bytes()).ok()?;
    let mut admit = |id: &str| {
        if !expected.iter().any(|have| have == id) {
            return false;
        }
        place.set(hub.handshakes.take(MOST_HANDSHAKES, HANDSHAKE_TIME));
        place.get()
    };
    channel::answer(stream, rest, network, hub.key(), &mut admit, &mut OsRng, Instant::now() + HANDSHAKE_TIME).ok()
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
        // There is one form; a second one is chosen here.
        ["health", words @ ..] if health::form_for(words).is_some() => say(channel, "ok", hub.report().to_text().as_bytes(), ""),
        ["changed", app, boot, writes] => {
            let peer = channel.peer.clone();
            if let (Ok(boot), Ok(writes)) = (boot.parse(), writes.parse()) {
                hub.heard(&peer, app, boot, writes);
            }
            say(channel, "ok", b"", "")
        }
        // Each server speaks for itself alone.
        ["changed", _, _, _, _] => match Word::parse(question).filter(|word| *word.origin == *channel.peer) {
            Some(word) => {
                hub.hear(&word);
                say(channel, "ok", b"", "")
            }
            None => say(channel, "no", b"", ""),
        },
        ["missed", boot, first, last] => match (boot.parse(), first.parse(), last.parse()) {
            (Ok(boot), Ok(first), Ok(last)) => match hub.missed_by(boot, first, last).filter(|_| hub.shares_apps()) {
                Some(word) => say(channel, "ok", word.text().as_bytes(), ""),
                None => say(channel, "gone", b"", ""),
            },
            _ => say(channel, "no", b"", ""),
        },
        ["page", host, words @ ..] => {
            let (first, body) = neighbour::words(hub.page_for(host, words, rest));
            say(channel, first, &body, "")
        }
        ["written", boot] => {
            if let Ok(boot) = boot.parse() {
                hub.tables_written(&channel.peer.clone(), boot, rest);
            }
            say(channel, "ok", b"", "")
        }
        ["secret", app, name] => match hub.secret_for_others(app, name) {
            Some(secret) => say(channel, "ok", secret.to_text().as_bytes(), ""),
            None => say(channel, "none", b"", ""),
        },
        ["files", app] => {
            let peer = channel.peer.clone();
            say(channel, if hub.files_heard(&peer, app, rest) { "ok" } else { "no" }, b"", "")
        }
        ["files-digest", app] => match hub.files_digests(app) {
            Some(text) => say(channel, "ok", text.as_bytes(), ""),
            None => say(channel, "none", b"", ""),
        },
        ["files-index", app, folder] => match hub.files_index(app, folder) {
            Some(text) => say(channel, "ok", text.as_bytes(), ""),
            None => say(channel, "none", b"", ""),
        },
        ["file", app, folder, path] => {
            // Only a folder that every server has: the others hold what no other server may read.
            let folder = if hub.shared_folders(app).iter().any(|shared| shared.name == *folder) { folder } else { return say(channel, "none", b"", "") };
            super::files::send(hub, channel, app, folder, path)
        }
        ["pass", app] => pass(hub, channel, app, rest, limits),
        ["numbers", words @ ..] => {
            let (first, body) = crate::numbers::sync::answer(hub, &channel.peer.clone(), words);
            say(channel, &first, &body, "")
        }
        _ => say(channel, "unknown", b"", ""),
    }
}

/// What the other server says about a request it passes.
#[derive(Debug, PartialEq, Eq)]
struct Passed {
    asked: Which,
    /// The number that the runner here is asked for; `None` is the one that it has live.
    version: Option<u64>,
    address: IpAddr,
    https: bool,
    body_cap: u64,
    wait: Duration,
    add: Vec<(String, String)>,
    signed_in: bool,
    /// Nobody else is asked after this server: the request may wait here for an app that starts.
    patient: bool,
    request: Request,
}

/// Whether the question offers the request and waits for `go`. Asked first and by itself: the other side goes on by it whatever the rest is.
fn is_offer(text: &str) -> bool {
    text.lines().take_while(|line| !line.is_empty()).any(|line| line == "offer")
}

fn read_pass(text: &str) -> Option<Passed> {
    let (lines, head) = text.split_once("\n\n")?;
    let request = raw::read_request(&mut Cursor::new(head), MOST_QUESTION).ok()?;
    let mut passed = Passed { asked: Which::Live, version: None, address: IpAddr::V4(Ipv4Addr::LOCALHOST), https: false, body_cap: 0, wait: Duration::from_secs(60), add: Vec::new(), signed_in: false, patient: false, request };
    for line in lines.lines() {
        match line.split_once(' ').unwrap_or((line, "")) {
            ("version", number) => passed.asked = Which::OnSite(number.parse().ok()?),
            ("preview", number) => passed.asked = Which::Preview(number.parse().ok()?),
            ("address", address) => passed.address = address.parse().ok()?,
            ("signed-in", "") => passed.signed_in = true,
            ("patient", "") => passed.patient = true,
            ("https", word) => passed.https = word == "1",
            ("body", bytes) => passed.body_cap = bytes.parse().ok()?,
            ("wait", seconds) => passed.wait = Duration::from_secs(seconds.parse::<u64>().ok()?.min(MOST_WAIT)),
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
    say(channel, &format!("refused {} {retry} {} {}\n{}", refused.status, u8::from(refused.again), refused.app.word(), refused.text), b"", load)
}

/// Whether this server runs the request, or with what it refuses it. The caps are the lower ones of both sides: the site here has its own.
fn admit(hub: &Arc<Hub>, app: &str, text: &str) -> Result<Passed, Refused> {
    let refused = |status: u16, text: &str, again: bool| Refused { status, text: text.to_string(), retry_after: again.then_some(5), again, app: Stands::NotKnown };
    let Some(mut passed) = read_pass(text) else { return Err(refused(431, "the request cannot be read on the other server", true)) };
    let not_here = || refused(503, "the app is not ready here", true);
    let shared = hub.site(app).filter(|_| hub.shares_apps()).ok_or_else(not_here)?;
    // The server that asks may not have heard of the pause. The owner sees the site through a preview link, as there.
    let query = passed.request.target.split('#').next().and_then(|target| target.split_once('?')).map(|(_, query)| query);
    let sees = |shared: &crate::server::Shared| crate::rollout::has_open_preview(shared, query, passed.request.header("Cookie"), hub.now());
    // A preview link is one of the name in the address, which may be another one than the app has.
    let named = || passed.request.header("Host").and_then(|host| hub.site(&host.split(':').next().unwrap_or("").to_ascii_lowercase()));
    if shared.is_paused() && !sees(&shared) && !named().is_some_and(|other| sees(&other)) {
        return Err(refused(503, "the site is paused", false));
    }
    // Without its database the app has no page for another server: that one would take it for a new one.
    if hub.is_away_here(app) {
        return Err(not_here());
    }
    let (state, runs_here) = (hub.app(app).state(), hub.app(app).runs_here());
    let asked = passed.asked.number();
    let version = match state.stands(asked) {
        Stands::Started => asked.or(state.live),
        // The one who asks has nobody else: the runner lets the request wait for the app, as one of a visitor of this server. It may also know
        // more than the last look at it.
        Stands::Starting | Stands::NotKnown if passed.patient => asked,
        Stands::Starting => return Err(Refused { app: Stands::Starting, ..refused(503, "the app is starting: try again in a moment", true) }),
        gone @ (Stands::Unset | Stands::Stopped | Stands::Failed | Stands::NotKnown) => return Err(Refused { app: gone, ..not_here() }),
    };
    // An app that keeps files runs on one server. The one that asks may not have heard that this one is it no more.
    if !runs_here {
        return Err(not_here());
    }
    match crate::app::reach(&shared, passed.asked, &passed.request, passed.signed_in, hub.now()) {
        Reach::Open => {}
        Reach::Denied => return Err(refused(403, "this path is not public", false)),
        // It went live with another version a moment ago, or has this one for others: the one who asks tries the next server, or asks for whatever is
        // live.
        Reach::NoVersion => return Err(not_here()),
    }
    if let Some(limits) = shared.get().and_then(|live| live.meta.as_ref().and_then(|meta| meta.run.as_ref().map(|run| run.limits.clone()))) {
        passed.body_cap = passed.body_cap.min(limits.body_mb.saturating_mul(1024 * 1024));
        passed.wait = passed.wait.min(Duration::from_secs(limits.request_seconds.saturating_add(5)));
    }
    // The live version is asked for by no number, as for a visitor of this server.
    passed.version = version.filter(|version| state.live != Some(*version));
    Ok(passed)
}

/// Runs a request that another server passed, or refuses it.
fn pass(hub: &Arc<Hub>, channel: &mut Channel, app: &str, text: &str, limits: &Limits) -> io::Result<()> {
    let time = || Instant::now() + Duration::from_secs(limits.read_seconds.saturating_add(5));
    let mut admitted = admit(hub, app, text);
    let offer = is_offer(text);
    if offer {
        if let Err(refused) = &admitted {
            return refuse(channel, refused, &hub.load_words(app));
        }
        channel.send(Kind::Reply, b"go")?;
    }
    // The app starts when the other side has the `go`: the first piece of the body, or the end, says so. Until then it may ask elsewhere.
    let (first, only) = match channel.receive(time())? {
        (Kind::Data, piece) => (piece, false),
        (Kind::End, _) => (Vec::new(), true),
        _ => return Err(io::ErrorKind::InvalidData.into()),
    };
    let link = RefCell::new(channel);
    let ended = RefCell::new(only);
    let mut reader = BufReader::new(Body { channel: &link, held: Cursor::new(first), ended: &ended, wait: Duration::from_secs(limits.read_seconds.saturating_add(5)) });
    let mut back = Back { channel: &link, started: false, failed: false };
    let outcome = match &mut admitted {
        Ok(passed) => {
            let visit = Visit { site: app, version: passed.version, peer: passed.address, https: passed.https, body_cap: passed.body_cap, wait: passed.wait, add_headers: &passed.add, error_page: None, ahead: None, patient: passed.patient };
            hub.app(app).taken.fetch_add(1, Ordering::Relaxed);
            let missed = hub.missed(app);
            let mut outlet = crate::outage::Outlet::new(&mut back, &passed.request, &passed.add, || hub.missed(app));
            let ran = run_here(hub, app, &passed.request, &mut reader, &mut outlet, &visit).map(|relayed| outlet.end(relayed)).map_err(|(refused, _)| refused);
            // A page for everybody that lacks an answer of the database is none: the other server hears that it broke off.
            back.failed |= passed.address == azrun::bridge::RENDERER && hub.missed(app) != missed;
            ran
        }
        Err(refused) => Err(refused.clone()),
    };
    if back.failed {
        return Err(io::ErrorKind::BrokenPipe.into());
    }
    let started = back.started;
    // An answer that broke off gets no end: the other side sees the link break and knows that it has a part.
    if outcome.as_ref().is_ok_and(|relayed| started && !relayed.whole) {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    // What is left of the body: the end alone, or the body of a request that was refused before it was read.
    let mut left = MOST_DRAINED;
    while !*ended.borrow() {
        let received = link.borrow_mut().receive(time())?;
        match received {
            (Kind::End, _) => *ended.borrow_mut() = true,
            (Kind::Data, piece) if piece.len() as u64 <= left => left -= piece.len() as u64,
            _ => return Err(io::ErrorKind::InvalidData.into()),
        }
    }
    let channel = link.into_inner();
    let load = hub.load_words(app);
    match outcome {
        Err(refused) => refuse(channel, &refused, &load),
        Ok(_) if started => channel.send(Kind::End, load.as_bytes()),
        // The app gave no byte at all.
        Ok(_) => refuse(channel, &Refused { status: 502, text: "the app gave no answer".to_string(), retry_after: Some(5), again: false, app: Stands::NotKnown }, &load),
    }
}

#[cfg(test)]
#[path = "answer_test.rs"]
mod tests;
