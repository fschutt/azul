//! A request of an app on its way: to the runner of this server, or to another server of the network, or to the next one when the first
//! could not take it.
//!
//! A request is asked at another place only when nothing of it can have happened twice: the first server refused it before its app saw it,
//! or the link broke and the method only reads. A body is read from the visitor once, so a request with a body is offered first (the other
//! server answers `go` or refuses) and its body follows. The app there starts when the record after `go` came, so a `go` that was lost is
//! a request that did not run.
//!
//! What a request brings about never counts against a server: only an address where nobody listens, or a health question without an answer,
//! does ([`super::hub::Hub::note`]). A visitor chooses what is in a request, and how many come at once.

use std::{
    io::{self, BufRead, Read, Write},
    sync::{atomic::Ordering, Arc},
    time::{Duration, Instant},
};

use azrun::{
    bridge::{self, Link, Relayed, Visit},
    forward::REFUSAL_HEADER,
    http::{self as raw, Framing, ReadError, Request},
    stands::Stands,
};

use super::{
    ahead::Heard,
    channel::{Kind, MOST_QUESTION, PIECE},
    hub::{Hub, Step},
    peer::{patient, Lease, NoLink, Peer},
};

/// The time another server has to say whether it takes a request with a body.
const GO_TIME: Duration = patient(5000);
/// How much longer than the app's own time the answer may take: the way between the servers.
pub const WAY_TIME: Duration = Duration::from_secs(5);
/// The servers a request is offered to at most.
const MOST_STEPS: usize = 8;
/// The most bytes of the words of a refusal.
const MOST_REFUSAL: usize = 4096;

/// The version that another server is asked for, and for whom: its preview runs on a copy of the files, and its mails go to nobody.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    /// The one that is live there, whatever its number is.
    Live,
    /// This one, for a visitor of the site.
    OnSite(u64),
    /// This one, for a browser with the link of its preview.
    Preview(u64),
}

impl Which {
    #[must_use]
    pub const fn number(self) -> Option<u64> {
        match self {
            Which::Live => None,
            Which::OnSite(version) | Which::Preview(version) => Some(version),
        }
    }
}

/// A request and what the visitor is shown.
pub struct Work<'a> {
    pub hub: &'a Arc<Hub>,
    pub app: &'a str,
    pub version: u64,
    /// How the version stands on this server.
    pub(crate) stands: crate::server::Stands,
    pub root: [u8; 32],
    pub request: &'a Request,
    /// The visitor has signed in here and may see the path ([`crate::app::reach`]).
    pub signed_in: bool,
    pub visit: &'a Visit<'a>,
}

/// Why a server did not run a request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused {
    pub status: u16,
    pub text: String,
    pub retry_after: Option<u64>,
    /// Whether another server may be asked: the app did not see the request.
    pub again: bool,
    /// How the app stood there: one that starts is good in a moment, and nobody is told that it is gone.
    pub app: Stands,
}

impl Refused {
    /// What the visitor hears after a server refused with `self` and the next one with `next`: the word of the last one, but an app that
    /// starts somewhere is not covered by a server that has none.
    fn or(self, next: Refused) -> Refused {
        match (self.app, next.app) {
            (Stands::Starting, Stands::Unset | Stands::Stopped | Stands::Failed | Stands::NotKnown) => self,
            (Stands::Starting, Stands::Started | Stands::Starting) | (Stands::Started | Stands::Unset | Stands::Stopped | Stands::Failed | Stands::NotKnown, _) => next,
        }
    }
}

/// Whether a request with this method may run twice.
#[must_use]
pub fn is_safe(method: &str) -> bool {
    matches!(method, "GET" | "HEAD" | "OPTIONS")
}

/// Whether a request that an app may have begun is asked of another server: only one that looks at a page. WordPress and its plugins put things into a
/// cart, vote and confirm with a `GET` too, and then the address has a query.
fn may_run_again(request: &Request) -> bool {
    is_safe(&request.method) && !request.target.contains('?')
}

/// A reader that knows whether anything was taken from it.
struct Once<'a, R> {
    inner: &'a mut R,
    used: bool,
}

impl<R: BufRead> Read for Once<'_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let count = self.inner.read(buffer)?;
        self.used |= count > 0;
        Ok(count)
    }
}

impl<R: BufRead> BufRead for Once<'_, R> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        self.inner.fill_buf()
    }

    fn consume(&mut self, count: usize) {
        self.used |= count > 0;
        self.inner.consume(count);
    }
}

/// The way of an answer from the runner of this server. An answer that the runner made itself is held back, so another server can be
/// asked; before the head of an answer to a request that changed something goes out, every server knows that the kept pages are old.
pub struct Outlet<'a> {
    inner: &'a mut dyn Write,
    hub: &'a Arc<Hub>,
    app: &'a str,
    changes: bool,
    started: bool,
    held: Option<Vec<u8>>,
}

/// The status in the first line of an answer.
#[must_use]
pub fn status_of(head: &[u8]) -> Option<u16> {
    let text = std::str::from_utf8(head.get(..12)?).ok()?;
    text.strip_prefix("HTTP/1.1 ").or_else(|| text.strip_prefix("HTTP/1.0 "))?.parse().ok()
}

/// How the app stood, when `head` is of an answer that the runner made itself; `None` for an answer of the app.
fn refusal_in(head: &[u8]) -> Option<Stands> {
    let end = head.windows(4).position(|four| four == b"\r\n\r\n").unwrap_or(head.len());
    String::from_utf8_lossy(&head[..end]).lines().filter_map(|line| line.split_once(':')).find(|(name, _)| name.eq_ignore_ascii_case(REFUSAL_HEADER)).map(|(_, word)| Stands::of_word(word))
}

impl<'a> Outlet<'a> {
    pub fn new(inner: &'a mut dyn Write, hub: &'a Arc<Hub>, app: &'a str, method: &str) -> Outlet<'a> {
        Outlet { inner, hub, app, changes: crate::kept::changes(method), started: false, held: None }
    }

    /// What the runner refused with, when it did.
    #[must_use]
    pub fn refused(&self, relayed: &Relayed, request: &Request, body_used: bool) -> Option<Refused> {
        let held = self.held.as_ref()?;
        let text = String::from_utf8_lossy(held);
        let (head, words) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
        let retry_after = head.lines().filter_map(|line| line.split_once(':')).find(|(name, _)| name.eq_ignore_ascii_case("retry-after")).and_then(|(_, value)| value.trim().parse().ok());
        // 503 and 404: the app was not asked. 502: it was, and it broke off.
        let again = !body_used && (matches!(relayed.status, 404 | 503) || (relayed.status == 502 && may_run_again(request)));
        Some(Refused { status: relayed.status, text: words.trim().to_string(), retry_after, again, app: refusal_in(held).unwrap_or(Stands::NotKnown) })
    }
}

impl Write for Outlet<'_> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        if let Some(held) = &mut self.held {
            let room = MOST_REFUSAL.saturating_sub(held.len());
            held.extend_from_slice(&buffer[..buffer.len().min(room)]);
            return Ok(buffer.len());
        }
        if !self.started && !buffer.is_empty() && !buffer.starts_with(b"HTTP/1.1 100 ") {
            if refusal_in(buffer).is_some() {
                self.held = Some(buffer[..buffer.len().min(MOST_REFUSAL)].to_vec());
                return Ok(buffer.len());
            }
            self.started = true;
            if self.changes && status_of(buffer).is_some_and(|status| status < 400) {
                self.hub.wrote(self.app);
            }
        }
        // The whole head goes on in one piece: what reads it behind this looks at its first line too.
        self.inner.write_all(buffer)?;
        Ok(buffer.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.held.is_some() {
            return Ok(());
        }
        self.inner.flush()
    }
}

/// Runs a request on this server. `Err` holds the refusal of the runner, and whether the runner had the whole request; nothing was written
/// then.
///
/// # Errors
///
/// The refusal.
pub fn run_here<R: BufRead>(hub: &Arc<Hub>, app: &str, request: &Request, reader: &mut R, writer: &mut dyn Write, visit: &Visit<'_>) -> Result<Relayed, (Refused, bool)> {
    let _running = hub.begin(app);
    let mut reader = Once { inner: reader, used: false };
    let whose = hub.whose(app, request, visit.peer);
    let mut heard = Heard::new(writer, Some(&whose));
    let mut outlet = Outlet::new(&mut heard, hub, app, &request.method);
    let visit = Visit { ahead: whose.name(), ..*visit };
    let relayed = bridge::relay_marked(&Link::new(hub.runner().to_path_buf()), request, &mut reader, &mut outlet, &visit);
    match outlet.refused(&relayed, request, reader.used) {
        Some(refused) => Err((refused, relayed.body_read)),
        None => Ok(relayed),
    }
}

/// How the way to another server ended, when it brought no answer.
enum Stopped {
    Refused(Refused),
    /// There was no link to be had.
    NoLink(NoLink),
    /// The link broke; `ran` says that the app there may have seen the request.
    Broken { ran: bool },
}

/// How long a part of a body is held back at most: the other side waits for the next record no longer than for a visitor.
const HOLD_TIME: Duration = Duration::from_secs(2);

/// Writes a body as the records of a link.
struct Pieces<'a> {
    lease: &'a mut Lease,
    held: Vec<u8>,
    sent: Instant,
}

impl Write for Pieces<'_> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        self.held.extend_from_slice(buffer);
        while self.held.len() >= PIECE {
            let rest = self.held.split_off(PIECE);
            let piece = std::mem::replace(&mut self.held, rest);
            self.lease.channel()?.send(Kind::Data, &piece)?;
            self.sent = Instant::now();
        }
        // A visitor with a slow line fills no piece for a long time.
        if self.sent.elapsed() >= HOLD_TIME {
            self.flush()?;
        }
        Ok(buffer.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        if !self.held.is_empty() {
            let piece = std::mem::take(&mut self.held);
            self.lease.channel()?.send(Kind::Data, &piece)?;
            self.sent = Instant::now();
        }
        Ok(())
    }
}

/// The question that offers a request to another server: what it needs to know, an empty line, and the head of the request. Headers that
/// only servers may send are taken out; the runner's side sets them from the lines above.
#[must_use]
pub fn question(app: &str, which: Which, request: &Request, signed_in: bool, visit: &Visit<'_>, offer: bool) -> String {
    let mut text = format!("pass {app}\naddress {}\nhttps {}\nbody {}\nwait {}\n", visit.peer, u8::from(visit.https), visit.body_cap, visit.wait.as_secs());
    match which {
        Which::Live => {}
        Which::OnSite(version) => text.push_str(&format!("version {version}\n")),
        Which::Preview(version) => text.push_str(&format!("preview {version}\n")),
    }
    if offer {
        text.push_str("offer\n");
    }
    if signed_in {
        text.push_str("signed-in\n");
    }
    if visit.patient {
        text.push_str("patient\n");
    }
    for (name, value) in visit.add_headers.iter().filter(|(name, value)| !name.contains(['\r', '\n', ':']) && !value.contains(['\r', '\n'])) {
        text.push_str(&format!("add {name}: {value}\n"));
    }
    text.push_str(&format!("\n{} {} HTTP/1.1\r\n", request.method, request.target));
    for (name, value) in request.headers.iter().filter(|(name, _)| !name.eq_ignore_ascii_case("expect")) {
        let lower = name.to_ascii_lowercase();
        if !lower.starts_with("x-azproxy-") && !lower.starts_with("x-azrun-") && !lower.starts_with("x-forwarded-") {
            text.push_str(&format!("{name}: {value}\r\n"));
        }
    }
    text.push_str("\r\n");
    text
}

/// The refusal in `refused STATUS RETRY-AFTER AGAIN APP` ([`Stands::word`]) and its words on the next line.
fn refusal_of(reply: &str) -> Option<Refused> {
    let (first, words) = reply.split_once('\n').unwrap_or((reply, ""));
    let mut parts = first.strip_prefix("refused ")?.split(' ');
    let (status, retry, again) = (parts.next()?.parse().ok()?, parts.next()?, parts.next()?);
    let app = parts.next().map_or(Stands::NotKnown, Stands::of_word);
    Some(Refused { status, text: words.to_string(), retry_after: retry.parse().ok(), again: again == "1", app })
}

/// One try to have `peer` run the request, which [`Peer::sent`] has counted: it is counted off here ([`Peer::ended`]), and by the caller for
/// [`Stopped::NoLink`] and [`Stopped::Broken`]. The answer goes to `writer` as it comes. The second value of an error says that the link had
/// waited in the pool and may have ended with the server that was there before: a new one is worth a try.
#[allow(clippy::too_many_arguments)]
fn try_there<R: BufRead>(hub: &Arc<Hub>, peer: &Arc<Peer>, app: &str, which: Which, request: &Request, signed_in: bool, reader: &mut Once<'_, R>, writer: &mut dyn Write, visit: &Visit<'_>, fresh: bool) -> Result<Relayed, (Stopped, bool)> {
    let framing = raw::framing(&request.headers).unwrap_or(Framing::None);
    let offer = framing != Framing::None || !is_safe(&request.method);
    let text = question(app, which, request, signed_in, visit, offer);
    if text.len() > MOST_QUESTION {
        peer.ended(app, None);
        return Err((Stopped::Refused(Refused { status: 431, text: "the headers of the request are too long to pass them to another server".to_string(), retry_after: None, again: true, app: Stands::NotKnown }), false));
    }
    let mut lease = peer.lease(hub.key(), fresh).map_err(|why| (Stopped::NoLink(why), false))?;
    let reused = lease.reused;
    let wait = visit.wait + WAY_TIME;
    let sent = lease.channel().and_then(|channel| {
        channel.set_write_time(visit.wait)?;
        channel.send(Kind::Ask, text.as_bytes())
    });
    sent.map_err(|_| (Stopped::Broken { ran: false }, reused))?;
    if offer {
        let reply = lease.channel().and_then(|channel| channel.receive(Instant::now() + GO_TIME)).map_err(|_| (Stopped::Broken { ran: false }, reused))?;
        let word = String::from_utf8_lossy(&reply.1).to_string();
        if let Some(refused) = refusal_of(&word) {
            match lease.channel().and_then(|channel| channel.receive(Instant::now() + GO_TIME)) {
                Ok((Kind::End, load)) => {
                    peer.ended(app, std::str::from_utf8(&load).ok());
                    lease.done();
                }
                _ => peer.ended(app, None),
            }
            return Err((Stopped::Refused(refused), false));
        }
        if (reply.0, word.as_str()) != (Kind::Reply, "go") {
            return Err((Stopped::Broken { ran: false }, false));
        }
        send_body(&mut lease, framing, request, reader, writer, visit).map_err(|stopped| (stopped, false))?;
    }
    // From the end of the request on the app there may have seen it.
    lease.channel().and_then(|channel| channel.send(Kind::End, b"")).map_err(|_| (Stopped::Broken { ran: offer }, reused && !offer))?;
    let (kind, reply) = lease.channel().and_then(|channel| channel.receive(Instant::now() + wait)).map_err(|_| (Stopped::Broken { ran: true }, reused && !offer))?;
    let word = String::from_utf8_lossy(&reply).to_string();
    let refused = refusal_of(&word);
    let status = word.strip_prefix("answer ").and_then(|status| status.parse::<u16>().ok());
    if kind != Kind::Reply || (refused.is_none() && status.is_none()) {
        return Err((Stopped::Broken { ran: true }, false));
    }
    let mut bytes = 0u64;
    let mut visitor_gone = false;
    let whole = loop {
        match lease.channel().and_then(|channel| channel.receive(Instant::now() + wait)) {
            Ok((Kind::Data, piece)) if refused.is_none() => {
                bytes += piece.len() as u64;
                if writer.write_all(&piece).and_then(|()| writer.flush()).is_err() {
                    // The visitor went away: the link is closed, and the server there stops writing.
                    visitor_gone = true;
                    break false;
                }
            }
            Ok((Kind::Data, _)) => {}
            Ok((Kind::End, load)) => {
                peer.ended(app, std::str::from_utf8(&load).ok());
                break true;
            }
            Ok(_) | Err(_) => break false,
        }
    };
    // Nothing reached the visitor yet, so a request that only reads can be asked again.
    let nothing_came = !whole && refused.is_none() && bytes == 0 && !visitor_gone;
    if whole {
        lease.done();
    } else if !nothing_came {
        peer.ended(app, None);
    }
    match refused {
        Some(refused) => Err((Stopped::Refused(refused), false)),
        None if nothing_came => Err((Stopped::Broken { ran: true }, false)),
        None => Ok(Relayed { status: status.unwrap_or(200), bytes, refused: false, content: bridge::Content::Made, body_read: true, whole, version: which.number() }),
    }
}

/// Passes the body of the visitor on, in the framing it came with.
fn send_body<R: BufRead>(lease: &mut Lease, framing: Framing, request: &Request, reader: &mut Once<'_, R>, writer: &mut dyn Write, visit: &Visit<'_>) -> Result<(), Stopped> {
    if framing != Framing::None && request.header("Expect").is_some_and(|value| value.eq_ignore_ascii_case("100-continue")) {
        let _ = writer.write_all(b"HTTP/1.1 100 Continue\r\n\r\n");
        let _ = writer.flush();
    }
    let mut pieces = Pieces { lease, held: Vec::new(), sent: Instant::now() };
    let sent = match framing {
        Framing::None => Ok(()),
        Framing::Fixed(length) => copy_body(reader, length, &mut pieces),
        Framing::Chunked => {
            let mut chunks = raw::Chunks::new(&mut pieces);
            raw::read_chunked(reader, visit.body_cap, &mut chunks).and_then(|_| chunks.end().map_err(ReadError::Io))
        },
    };
    let last = |status: u16, text: &str| Stopped::Refused(Refused { status, text: text.to_string(), retry_after: None, again: false, app: Stands::NotKnown });
    match sent {
        Ok(()) => pieces.flush().map_err(|_| Stopped::Broken { ran: false }),
        Err(ReadError::BodyTooLarge) => Err(last(413, &format!("the body is over {} MiB, the limit of this site", visit.body_cap / (1024 * 1024)))),
        Err(ReadError::Bad(why)) => Err(last(400, why)),
        Err(error) if error.is_timeout() => Err(last(408, "the body of the request did not arrive in time")),
        Err(_) => Err(last(502, "the request was cut off on its way to the app")),
    }
}

fn copy_body<R: BufRead>(reader: &mut Once<'_, R>, length: u64, sink: &mut dyn Write) -> Result<(), ReadError> {
    raw::copy_fixed(reader, length, sink)
}

/// Has `peer` run the request; a link that waited too long is replaced by a new one once.
#[allow(clippy::too_many_arguments)]
fn run_there<R: BufRead>(hub: &Arc<Hub>, peer: &Arc<Peer>, app: &str, which: Which, request: &Request, signed_in: bool, reader: &mut Once<'_, R>, writer: &mut dyn Write, visit: &Visit<'_>) -> Result<Relayed, Stopped> {
    peer.passed.fetch_add(1, Ordering::Relaxed);
    let mut fresh = false;
    loop {
        peer.sent(app);
        let (stopped, waited) = match try_there(hub, peer, app, which, request, signed_in, reader, writer, visit, fresh) {
            Ok(relayed) => {
                if !relayed.whole {
                    peer.failed.fetch_add(1, Ordering::Relaxed);
                }
                return Ok(relayed);
            }
            Err(stopped) => stopped,
        };
        match &stopped {
            Stopped::Refused(_) => {}
            Stopped::NoLink(why) => {
                peer.ended(app, None);
                peer.failed.fetch_add(1, Ordering::Relaxed);
                match why {
                    NoLink::Unreachable(words) => hub.note(peer, Err(words.clone())),
                    NoLink::NotNow(_) => peer.look_soon(),
                }
            }
            Stopped::Broken { .. } => {
                peer.ended(app, None);
                if waited && !fresh && !reader.used && !peer.is_gone() {
                    fresh = true;
                    continue;
                }
                peer.failed.fetch_add(1, Ordering::Relaxed);
                peer.look_soon();
            }
        }
        return Err(stopped);
    }
}

/// How a request ended.
pub struct Ran {
    pub relayed: Relayed,
    /// The version that was asked for answered it, and not another one that is live on the server that ran it: only then the page may be
    /// kept for the next visitor of this version.
    pub same: bool,
}

/// Runs a request of a visitor on the best server, and on the next one when it could not. The answer is written to `writer`; when no
/// server could, the page of the site for that.
pub fn run<R: BufRead>(work: &Work<'_>, reader: &mut R, writer: &mut dyn Write) -> Ran {
    let refuse = |writer: &mut dyn Write, status: u16, text: &str, retry_after: Option<u64>| Ran { relayed: bridge::refuse_visitor(writer, status, text, retry_after, work.visit), same: true };
    let Work { hub, app, request, visit, .. } = work;
    if let Err(why) = raw::framing(&request.headers) {
        return refuse(writer, 400, why, None);
    }
    if matches!(raw::framing(&request.headers), Ok(Framing::Fixed(length)) if length > visit.body_cap) {
        return refuse(writer, 413, &format!("the body is over {} MiB, the limit of this site", visit.body_cap / (1024 * 1024)), None);
    }
    let why = if hub.waits_for_seat(app) { "the server that keeps the files of this site does not answer: try again in a moment" } else { "no server can run the app now: try again in a moment" };
    let mut last = Refused { status: 503, text: why.to_string(), retry_after: Some(5), again: false, app: Stands::NotKnown };
    // Whether the last refusal is one of the runner of this server, which had the whole request: that counts against the version here.
    let mut last_whole = false;
    let mut reader = Once { inner: reader, used: false };
    let this = match work.stands {
        crate::server::Stands::OnSite => Which::OnSite(work.version),
        crate::server::Stands::Preview => Which::Preview(work.version),
    };
    // The servers that broke off are not asked for the same request again: whatever broke them would do it once more.
    let mut broke: Vec<Arc<Peer>> = Vec::new();
    let mut steps = hub.steps(app, work.version, &work.root, visit.version.is_some()).into_iter().take(MOST_STEPS).peekable();
    while let Some(step) = steps.next() {
        if matches!(&step, Step::There { peer, .. } if broke.iter().any(|have| Arc::ptr_eq(have, peer))) {
            continue;
        }
        // Nobody is asked after this server, so the request waits there for an app that starts. A page that is made ahead of the visitors comes
        // again by itself.
        let visit = &Visit { patient: steps.peek().is_none() && visit.peer != bridge::RENDERER, ..**visit };
        let again = match step {
            Step::Here => match run_here(hub, app, request, &mut reader, writer, visit) {
                Ok(relayed) => return Ran { relayed, same: true },
                Err((refused, whole)) => {
                    let again = refused.again;
                    last_whole = whole;
                    last = last.or(refused);
                    again
                }
            },
            Step::There { peer, exact } => match run_there(hub, &peer, app, if exact { this } else { Which::Live }, request, work.signed_in, &mut reader, writer, visit) {
                Ok(relayed) => return Ran { relayed, same: exact },
                Err(Stopped::Refused(refused)) => {
                    let again = refused.again;
                    last_whole = false;
                    last = last.or(refused);
                    again
                }
                Err(Stopped::NoLink(_)) => {
                    broke.push(peer);
                    !reader.used
                }
                Err(Stopped::Broken { ran }) => {
                    broke.push(peer);
                    last_whole = false;
                    last = Refused { status: 502, text: "the server that ran the app broke off: try again in a moment".to_string(), retry_after: Some(5), again: false, app: Stands::NotKnown };
                    !reader.used && (!ran || may_run_again(request))
                }
            },
        };
        if !again || reader.used {
            break;
        }
    }
    let mut ran = refuse(writer, last.status, &last.text, last.retry_after);
    ran.relayed.body_read = last_whole;
    ran
}

#[cfg(test)]
#[path = "pass_test.rs"]
mod tests;
