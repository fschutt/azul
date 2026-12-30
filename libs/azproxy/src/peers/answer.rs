//! The side of a link that answers: another server of the network asks how this one stands, says what changed there, asks for a page, or passes
//! a request of an app. What it passes runs here or is refused; it is never passed on.

use std::{
    cell::RefCell,
    io::{self, BufReader, Cursor, Read, Write},
    net::{IpAddr, TcpStream},
    sync::{atomic::Ordering, Arc},
    time::{Duration, Instant},
};

use azlin_mesh::{
    door::Caller,
    fault::{Fault, Odd},
    link::Link,
    peer::ANSWERER_WAITS,
    record::{Kind, PIECE},
};
use azrun::{
    bridge::Visit,
    http::{self as raw, Request},
    stands::Stands,
};

use super::{
    health,
    hub::Hub,
    joined::Joined,
    neighbour,
    numbers::Word,
    pass::{run_here, status_of, Refused, Which, MOST_QUESTION},
    shares,
};
use crate::{answers::Hears, app::Reach, limits::Limits};

/// The most seconds an app may be given.
const MOST_WAIT: u64 = 3600;
/// The bytes of a body that are read and dropped after a refusal, so that the link can be used again.
const MOST_DRAINED: u64 = 1024 * 1024;
/// The first byte of a connection that speaks TLS, as a link does. No request of HTTP begins with it.
const TLS: u8 = 0x16;

/// Whether another server opens a link on `stream`, and nobody asks something over HTTP. It waits at most `wait` for the first byte and leaves it there.
pub(crate) fn is_link(stream: &TcpStream, wait: Duration) -> bool {
    let mut first = [0u8; 1];
    stream.set_read_timeout(Some(wait)).is_ok() && matches!(stream.peek(&mut first), Ok(1)) && first[0] == TLS
}

/// Another server that asks, over the link that it has opened.
pub(super) struct Asker {
    link: Link,
    /// The fingerprint of its key, which is its name inside azproxy.
    pub(super) id: String,
    /// The time each record has to go out.
    each: Duration,
}

impl Asker {
    pub(super) fn send(&mut self, kind: Kind, bytes: &[u8]) -> Result<(), Fault> {
        self.link.send(kind, bytes, Instant::now() + self.each)
    }

    fn receive(&mut self, wait: Duration) -> Result<(Kind, Vec<u8>), Fault> {
        self.link.receive(Instant::now() + wait)
    }

    /// A short answer: its first record, its body, the end.
    pub(super) fn say(&mut self, first: &str, body: &[u8], load: &str) -> Result<(), Fault> {
        self.send(Kind::Reply, first.as_bytes())?;
        for piece in body.chunks(PIECE) {
            self.send(Kind::Data, piece)?;
        }
        self.send(Kind::End, load.as_bytes())
    }
}

/// Takes a link on `stream` from the server at `from` (behind a balancer the address in its PROXY header) and answers its questions until it
/// ends. The caller has seen that an address of the signed list is there; who it is says the proof on the link.
pub(crate) fn serve(hub: &Arc<Hub>, stream: TcpStream, from: IpAddr, limits: &Limits) {
    // This link is one of the network that the server is in now. It ends when the server gets into another one.
    let Some(joined) = hub.joined() else { return };
    let ends = stream.try_clone();
    let fault = match open(hub, &joined, stream, from, limits) {
        Ok(mut asker) => match ends.and_then(|ends| joined.came(asker.link.peer(), &ends)) {
            Err(error) => Fault::Io(error),
            Ok(_coming) => loop {
                let answered = asker.link.question(Instant::now() + ANSWERER_WAITS).and_then(|question| {
                    // A newer list may give the key another name.
                    asker.id = hub.roster().server(asker.link.peer()).ok_or(Fault::NotMember)?;
                    match joined.net.answer(asker.link.peer(), &question) {
                        Some((first, body)) => asker.say(first, &body, ""),
                        None => answer(hub, &joined, &mut asker, &String::from_utf8(question).map_err(|_| Fault::Odd(Odd::Words))?, limits),
                    }
                });
                if let Err(fault) = answered {
                    break fault;
                }
            },
        },
        Err(NoAsker::NotYet) => return,
        Err(NoAsker::Full(full)) => return hub.say_of_caller(from, full.to_string()),
        Err(NoAsker::OtherAddress(id)) => return hub.say_of_caller(from, format!("it has the key of the server {id}, and the list names other addresses for that one")),
        Err(NoAsker::Fault(fault)) => fault,
    };
    match fault {
        // How links end: the other side closed it, or nothing was asked for a while, or it is an hour old, or the server was taken off the list.
        Fault::Closed | Fault::Late | Fault::TooOld | Fault::Broken | Fault::NotMember => {}
        Fault::MemberNotKnown | Fault::OtherServer | Fault::NoProof(_) | Fault::TurnedAway | Fault::OtherVersion | Fault::Tls(_) | Fault::OtherNetwork | Fault::Odd(_) | Fault::Own(_) | Fault::Io(_) => hub.say_of_caller(from, fault.to_string()),
    }
}

/// Why a caller becomes no [`Asker`].
enum NoAsker {
    /// This server has just started and has not asked the others for a newer list yet.
    NotYet,
    Full(azlin_mesh::door::Full),
    /// It proved that it is this server, and the list has other addresses for that one.
    OtherAddress(String),
    Fault(Fault),
}

fn open(hub: &Arc<Hub>, joined: &Joined, stream: TcpStream, from: IpAddr, limits: &Limits) -> Result<Asker, NoAsker> {
    let place = joined.door().ok_or(NoAsker::NotYet)?.enter(Caller::At(from)).map_err(NoAsker::Full)?;
    let link = azlin_mesh::link::answer(joined.net.me(), place, stream, Vec::new()).map_err(NoAsker::Fault)?;
    // It is on the list, or there was no link.
    let roster = hub.roster();
    let id = roster.server(link.peer()).ok_or(NoAsker::Fault(Fault::NotMember))?;
    if !roster.comes_from(link.peer(), from) {
        return Err(NoAsker::OtherAddress(id));
    }
    Ok(Asker { link, id, each: Duration::from_secs(limits.write_seconds) })
}

fn answer(hub: &Arc<Hub>, joined: &Joined, asker: &mut Asker, question: &str, limits: &Limits) -> Result<(), Fault> {
    let (first, rest) = question.split_once('\n').unwrap_or((question, ""));
    let words: Vec<&str> = first.split(' ').collect();
    match words.as_slice() {
        // [`shares`] looks itself whether the list is confirmed.
        [word, asked @ ..] if *word == shares::WORD => {
            let (first, body) = joined.shares.answer(&joined.net, asker.link.peer(), asked);
            asker.say(first, &body, "")
        }
        // The one that asks may have been taken out while this server was off.
        ["secret" | "files-digest" | "files-index" | "file", ..] if !joined.is_confirmed() => asker.say(shares::WAIT, b"", ""),
        // There is one form; a second one is chosen here.
        ["health", words @ ..] if health::form_for(words).is_some() => asker.say("ok", hub.report_for_others().to_text().as_bytes(), ""),
        ["changed", app, boot, writes] => {
            if let (Ok(boot), Ok(writes)) = (boot.parse(), writes.parse()) {
                hub.heard(&asker.id, app, boot, writes, Hears::All);
            }
            asker.say("ok", b"", "")
        }
        // Each server speaks for itself alone.
        ["changed", _, _, _, _] => match Word::parse(question).filter(|word| *word.origin == *asker.id) {
            Some(word) => {
                hub.hear(&word);
                asker.say("ok", b"", "")
            }
            None => asker.say("no", b"", ""),
        },
        ["missed", boot, first, last] => match (boot.parse(), first.parse(), last.parse()) {
            (Ok(boot), Ok(first), Ok(last)) => match hub.missed_by(boot, first, last) {
                Some(word) => asker.say("ok", word.text().as_bytes(), ""),
                None => asker.say("gone", b"", ""),
            },
            _ => asker.say("no", b"", ""),
        },
        ["page", host, words @ ..] => {
            let (first, body) = neighbour::words(hub.page_for(host, words, rest));
            asker.say(first, &body, "")
        }
        ["written", boot] => {
            if let Ok(boot) = boot.parse() {
                hub.tables_written(&asker.id, boot, rest);
            }
            asker.say("ok", b"", "")
        }
        ["secret", app, name] => match hub.secret_for_others(app, name) {
            Some(secret) => asker.say("ok", secret.to_text().as_bytes(), ""),
            None => asker.say("none", b"", ""),
        },
        ["files", app] => {
            let heard = hub.files_heard(&asker.id, app, rest);
            asker.say(if heard { "ok" } else { "no" }, b"", "")
        }
        ["files-digest", app] => match hub.files_digests(app) {
            Some(text) => asker.say("ok", text.as_bytes(), ""),
            None => asker.say("none", b"", ""),
        },
        ["files-index", app, folder] => match hub.files_index(app, folder) {
            Some(text) => asker.say("ok", text.as_bytes(), ""),
            None => asker.say("none", b"", ""),
        },
        ["file", app, folder, path] => {
            if !hub.gives_folder(app, folder) {
                return asker.say("none", b"", "");
            }
            super::files::send(hub, asker, app, folder, path)
        }
        #[cfg(target_os = "linux")]
        ["alert"] => {
            // Without a list nobody can say who is in the network.
            let Some(list) = &hub.roster().list else { return asker.say("no", b"", "") };
            let (first, body) = crate::alert::answer(&crate::store::Store::new(hub.store_root()), list, joined.net.me().id(), asker.link.peer(), rest);
            asker.say(first, &body, "")
        }
        ["pass", app] => pass(hub, asker, app, rest, limits),
        ["numbers", words @ ..] => {
            let (first, body) = crate::numbers::sync::answer(hub, &asker.id, words);
            asker.say(&first, &body, "")
        }
        _ => asker.say("unknown", b"", ""),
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
    /// The longest pause in the body, as the server says that the visitor is connected to. One that was not updated yet does not say it.
    pause: Option<Duration>,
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
    let mut passed = Passed { asked: Which::Live, version: None, address: azrun::bridge::UNKNOWN, https: false, body_cap: 0, wait: Duration::from_secs(60), pause: None, add: Vec::new(), signed_in: false, patient: false, request };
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
            ("pause", seconds) => passed.pause = Some(Duration::from_secs(seconds.parse::<u64>().ok()?.min(MOST_WAIT))),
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
    asker: &'a RefCell<&'b mut Asker>,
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
            match self.asker.borrow_mut().receive(self.wait)? {
                (Kind::Data, piece) => self.held = Cursor::new(piece),
                (Kind::End, _) => *self.ended.borrow_mut() = true,
                (Kind::Ask | Kind::Reply, _) => return Err(Fault::Odd(Odd::NoQuestion).into()),
            }
        }
    }
}

/// The answer on its way back over the link: its status first, then its bytes as they come.
struct Back<'a, 'b> {
    asker: &'a RefCell<&'b mut Asker>,
    started: bool,
    /// Why the way back ended before the answer did.
    lost: Option<Fault>,
}

impl Write for Back<'_, '_> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        if buffer.is_empty() || buffer.starts_with(b"HTTP/1.1 100 ") && !self.started {
            return Ok(buffer.len());
        }
        if self.lost.is_some() {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        let mut asker = self.asker.borrow_mut();
        let sent = (|| {
            if !self.started {
                asker.send(Kind::Reply, format!("answer {}", status_of(buffer).unwrap_or(200)).as_bytes())?;
                self.started = true;
            }
            buffer.chunks(PIECE).try_for_each(|piece| asker.send(Kind::Data, piece))
        })();
        match sent {
            Ok(()) => Ok(buffer.len()),
            Err(fault) => {
                self.lost = Some(fault);
                Err(io::ErrorKind::BrokenPipe.into())
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn refuse(asker: &mut Asker, refused: &Refused, load: &str) -> Result<(), Fault> {
    let retry = refused.retry_after.map_or_else(|| "-".to_string(), |seconds| seconds.to_string());
    asker.say(&format!("refused {} {retry} {} {}\n{}", refused.status, u8::from(refused.again), refused.app.word(), refused.text), b"", load)
}

/// Whether this server runs the request, or with what it refuses it. The caps are the lower ones of both sides: the site here has its own.
fn admit(hub: &Arc<Hub>, app: &str, text: &str) -> Result<Passed, Refused> {
    let refused = |status: u16, text: &str, again: bool| Refused { status, text: text.to_string(), retry_after: again.then_some(5), again, app: Stands::NotKnown };
    let Some(mut passed) = read_pass(text) else { return Err(refused(431, "the request cannot be read on the other server", true)) };
    let not_here = || refused(503, "the app is not ready here", true);
    let shared = hub.site_for_others(app).ok_or_else(not_here)?;
    // The server that asks may not have heard of the pause. The owner sees the site through a preview link, as there.
    let query = passed.request.target.split('#').next().and_then(|target| target.split_once('?')).map(|(_, query)| query);
    let sees = |shared: &crate::server::Shared| crate::rollout::has_open_preview(shared, query, passed.request.header("Cookie"), hub.now());
    // A preview link is one of the name in the address, which may be another one than the app has.
    let named = || passed.request.header("Host").and_then(|host| hub.site_for_others(&host.split(':').next().unwrap_or("").to_ascii_lowercase()));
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
fn pass(hub: &Arc<Hub>, asker: &mut Asker, app: &str, text: &str, limits: &Limits) -> Result<(), Fault> {
    let mut admitted = admit(hub, app, text);
    // The visitor is connected to the other server, so its `read-seconds` counts, not the one of this server.
    let pause = admitted.as_ref().ok().and_then(|passed| passed.pause).unwrap_or(Duration::from_secs(limits.read_seconds));
    let wait = pause.saturating_add(Duration::from_secs(5));
    let offer = is_offer(text);
    if offer {
        if let Err(refused) = &admitted {
            return refuse(asker, refused, &hub.load_words(app));
        }
        asker.send(Kind::Reply, b"go")?;
    }
    // The app starts when the other side has the `go`: the first piece of the body, or the end, says so. Until then it may ask elsewhere.
    let (first, only) = match asker.receive(wait)? {
        (Kind::Data, piece) => (piece, false),
        (Kind::End, _) => (Vec::new(), true),
        (Kind::Ask | Kind::Reply, _) => return Err(Fault::Odd(Odd::NoQuestion)),
    };
    let asker = RefCell::new(asker);
    let ended = RefCell::new(only);
    let mut reader = BufReader::new(Body { asker: &asker, held: Cursor::new(first), ended: &ended, wait });
    let mut back = Back { asker: &asker, started: false, lost: None };
    let outcome = match &mut admitted {
        Ok(passed) => {
            let visit = Visit { site: app, version: passed.version, peer: passed.address, https: passed.https, body_cap: passed.body_cap, wait: passed.wait, pause, add_headers: &passed.add, error_page: None, ahead: None, patient: passed.patient };
            hub.app(app).taken.fetch_add(1, Ordering::Relaxed);
            let missed = hub.missed(app);
            let mut outlet = crate::outage::Outlet::new(&mut back, &passed.request, &passed.add, || hub.missed(app));
            let ran = run_here(hub, app, &passed.request, &mut reader, &mut outlet, &visit).map(|relayed| outlet.end(relayed)).map_err(|(refused, _)| refused);
            // A page for everybody that lacks an answer of the database is none: the other server hears that it broke off.
            if passed.address == azrun::bridge::RENDERER && hub.missed(app) != missed {
                back.lost.get_or_insert(Fault::Broken);
            }
            ran
        }
        Err(refused) => Err(refused.clone()),
    };
    if let Some(fault) = back.lost {
        return Err(fault);
    }
    let started = back.started;
    // An answer that broke off gets no end: the other side sees the link break and knows that it has a part.
    if outcome.as_ref().is_ok_and(|relayed| started && !relayed.whole) {
        return Err(Fault::Broken);
    }
    // What is left of the body: the end alone, or the body of a request that was refused before it was read.
    let mut left = MOST_DRAINED;
    while !*ended.borrow() {
        let received = asker.borrow_mut().receive(wait)?;
        match received {
            (Kind::End, _) => *ended.borrow_mut() = true,
            (Kind::Data, piece) if piece.len() as u64 <= left => left -= piece.len() as u64,
            (Kind::Data | Kind::Ask | Kind::Reply, _) => return Err(Fault::Odd(Odd::NoQuestion)),
        }
    }
    let asker = asker.into_inner();
    let load = hub.load_words(app);
    match outcome {
        Err(refused) => refuse(asker, &refused, &load),
        Ok(_) if started => asker.send(Kind::End, load.as_bytes()),
        // The app gave no byte at all.
        Ok(_) => refuse(asker, &Refused { status: 502, text: "the app gave no answer".to_string(), retry_after: Some(5), again: false, app: Stands::NotKnown }, &load),
    }
}

#[cfg(test)]
#[path = "answer_test.rs"]
mod tests;
