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

use azlin_mesh::{
    fault::{Fault, Odd},
    peer::{Failed, Lease},
    record::{Kind, PIECE},
};
use azrun::{
    bridge::{self, Link, Relayed, Visit},
    forward::REFUSAL_HEADER,
    http::{self as raw, Framing, ReadError, Request},
    stands::Stands,
};

use super::{
    ahead::Heard,
    hub::{Hub, Step},
    peer::{patient, Peer},
    seat::Place,
    stay::{self, Marked},
};

/// The most bytes of a question, whatever the caps of the servers for the head of a visitor are: both sides know this one.
pub const MOST_QUESTION: usize = 128 * 1024;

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
    NoLink(Failed),
    /// The link broke.
    Broken { saw: Saw, why: Fault },
}

/// Whether the app on the other server may have seen the request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Saw {
    No,
    Maybe,
}

/// Whether a new link is worth a try.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Next {
    /// The link had waited, and may have ended with the server that was there before.
    NewLink,
    Stop,
}

/// How long a part of a body is held back at most: the other side waits for the next record no longer than for a visitor.
const HOLD_TIME: Duration = Duration::from_secs(2);

/// Writes a body as the records of a link.
struct Pieces<'a> {
    lease: &'a mut Lease,
    held: Vec<u8>,
    sent: Instant,
    /// The time each piece has to go out.
    each: Duration,
    /// The other side may have a piece: the app starts with the first one.
    began: bool,
}

impl Pieces<'_> {
    fn send(&mut self, piece: &[u8]) -> io::Result<()> {
        self.began = true;
        self.lease.link()?.send(Kind::Data, piece, Instant::now() + self.each)?;
        self.sent = Instant::now();
        Ok(())
    }
}

impl Write for Pieces<'_> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        self.held.extend_from_slice(buffer);
        while self.held.len() >= PIECE {
            let rest = self.held.split_off(PIECE);
            let piece = std::mem::replace(&mut self.held, rest);
            self.send(&piece)?;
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
            self.send(&piece)?;
        }
        Ok(())
    }
}

/// The question that offers a request to another server: what it needs to know, an empty line, and the head of the request. Headers that
/// only servers may send are taken out; the runner's side sets them from the lines above.
#[must_use]
pub fn question(app: &str, which: Which, request: &Request, signed_in: bool, visit: &Visit<'_>, offer: bool) -> String {
    let mut text = format!("pass {app}\naddress {}\nhttps {}\nbody {}\nwait {}\npause {}\n", visit.peer, u8::from(visit.https), visit.body_cap, visit.wait.as_secs(), visit.pause.as_secs());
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
/// [`Stopped::NoLink`] and [`Stopped::Broken`]. The answer goes to `writer` as it comes.
#[allow(clippy::too_many_arguments)]
fn try_there<R: BufRead>(hub: &Arc<Hub>, peer: &Arc<Peer>, app: &str, which: Which, request: &Request, signed_in: bool, reader: &mut Once<'_, R>, writer: &mut dyn Write, visit: &Visit<'_>, fresh: bool) -> Result<Relayed, (Stopped, Next)> {
    let framing = raw::framing(&request.headers).unwrap_or(Framing::None);
    let offer = framing != Framing::None || !is_safe(&request.method);
    let text = question(app, which, request, signed_in, visit, offer);
    if text.len() > MOST_QUESTION {
        peer.ended(app, None);
        return Err((Stopped::Refused(Refused { status: 431, text: "the headers of the request are too long to pass them to another server".to_string(), retry_after: None, again: true, app: Stands::NotKnown }), Next::Stop));
    }
    let mut lease = peer.lease(hub.me(), fresh).map_err(|why| (Stopped::NoLink(why), Next::Stop))?;
    let waited = if lease.reused { Next::NewLink } else { Next::Stop };
    let broken = |saw: Saw| move |why: Fault| Stopped::Broken { saw, why };
    let wait = visit.wait + WAY_TIME;
    lease.link().and_then(|link| link.send(Kind::Ask, text.as_bytes(), Instant::now() + visit.wait)).map_err(|why| (broken(Saw::No)(why), waited))?;
    if offer {
        let reply = lease.link().and_then(|link| link.receive(Instant::now() + GO_TIME)).map_err(|why| (broken(Saw::No)(why), waited))?;
        let word = String::from_utf8_lossy(&reply.1).to_string();
        if let Some(refused) = refusal_of(&word) {
            match lease.link().and_then(|link| link.receive(Instant::now() + GO_TIME)) {
                Ok((Kind::End, load)) => {
                    peer.ended(app, std::str::from_utf8(&load).ok());
                    lease.done();
                }
                _ => peer.ended(app, None),
            }
            return Err((Stopped::Refused(refused), Next::Stop));
        }
        if (reply.0, word.as_str()) != (Kind::Reply, "go") {
            return Err((broken(Saw::No)(Fault::Odd(Odd::Words)), Next::Stop));
        }
        send_body(&mut lease, framing, request, reader, writer, visit).map_err(|stopped| (stopped, Next::Stop))?;
    }
    // From the end of the request on the app there may have seen it.
    let (saw, next) = if offer { (Saw::Maybe, Next::Stop) } else { (Saw::No, waited) };
    lease.link().and_then(|link| link.send(Kind::End, b"", Instant::now() + visit.wait)).map_err(|why| (broken(saw)(why), next))?;
    let (kind, reply) = lease.link().and_then(|link| link.receive(Instant::now() + wait)).map_err(|why| (broken(Saw::Maybe)(why), next))?;
    let word = String::from_utf8_lossy(&reply).to_string();
    let refused = refusal_of(&word);
    let status = word.strip_prefix("answer ").and_then(|status| status.parse::<u16>().ok());
    if kind != Kind::Reply || (refused.is_none() && status.is_none()) {
        return Err((broken(Saw::Maybe)(Fault::Odd(Odd::Words)), Next::Stop));
    }
    let mut bytes = 0u64;
    let end = loop {
        match lease.link().and_then(|link| link.receive(Instant::now() + wait)) {
            Ok((Kind::Data, piece)) if refused.is_none() => {
                bytes += piece.len() as u64;
                if writer.write_all(&piece).and_then(|()| writer.flush()).is_err() {
                    // The link is closed, and the server there stops writing.
                    break End::VisitorGone;
                }
            }
            Ok((Kind::Data, _)) => {}
            Ok((Kind::End, load)) => {
                peer.ended(app, std::str::from_utf8(&load).ok());
                break End::Whole;
            }
            Ok((Kind::Ask | Kind::Reply, _)) => break End::Broken(Fault::Odd(Odd::NoAnswer)),
            Err(why) => break End::Broken(why),
        }
    };
    let whole = match end {
        End::Whole => {
            lease.done();
            true
        }
        // Nothing reached the visitor yet, so a request that only reads can be asked again.
        End::Broken(why) if refused.is_none() && bytes == 0 => return Err((broken(Saw::Maybe)(why), Next::Stop)),
        End::Broken(why) => {
            peer.ended(app, None);
            peer.count_failure(Failed::NoAnswer(why));
            false
        }
        End::VisitorGone => {
            peer.ended(app, None);
            false
        }
    };
    match refused {
        Some(refused) => Err((Stopped::Refused(refused), Next::Stop)),
        None => Ok(Relayed { status: status.unwrap_or(200), bytes, refused: false, content: bridge::Content::Made, body_read: true, whole, version: which.number() }),
    }
}

/// How the body of an answer ended.
enum End {
    Whole,
    VisitorGone,
    Broken(Fault),
}

/// Passes the body of the visitor on, in the framing it came with.
fn send_body<R: BufRead>(lease: &mut Lease, framing: Framing, request: &Request, reader: &mut Once<'_, R>, writer: &mut dyn Write, visit: &Visit<'_>) -> Result<(), Stopped> {
    if framing != Framing::None && request.header("Expect").is_some_and(|value| value.eq_ignore_ascii_case("100-continue")) {
        let _ = writer.write_all(b"HTTP/1.1 100 Continue\r\n\r\n");
        let _ = writer.flush();
    }
    let mut pieces = Pieces { lease, held: Vec::new(), sent: Instant::now(), each: visit.wait, began: false };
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
        Ok(()) => pieces.flush().map_err(|error| Stopped::Broken { saw: if pieces.began { Saw::Maybe } else { Saw::No }, why: error.into() }),
        Err(ReadError::BodyTooLarge) => Err(last(413, &format!("the body is over {} MiB, the limit of this site", visit.body_cap / (1024 * 1024)))),
        Err(ReadError::Bad(why)) => Err(last(400, why)),
        Err(error) if error.is_timeout() => Err(last(408, "the body of the request did not arrive in time")),
        Err(_) => Err(last(502, "the request was cut off on its way to the app")),
    }
}

fn copy_body<R: BufRead>(reader: &mut Once<'_, R>, length: u64, sink: &mut dyn Write) -> Result<(), ReadError> {
    raw::copy_fixed(reader, length, sink)
}

/// Why another server did not run a request, after all tries.
enum There {
    Refused(Refused),
    NoLink,
    /// The link broke.
    Broken(Saw),
}

/// Has `peer` run the request; a link that waited too long is replaced by a new one once.
#[allow(clippy::too_many_arguments)]
fn run_there<R: BufRead>(hub: &Arc<Hub>, peer: &Arc<Peer>, app: &str, which: Which, request: &Request, signed_in: bool, reader: &mut Once<'_, R>, writer: &mut dyn Write, visit: &Visit<'_>) -> Result<Relayed, There> {
    peer.passed.fetch_add(1, Ordering::Relaxed);
    let mut fresh = false;
    loop {
        peer.sent(app);
        let (stopped, next) = match try_there(hub, peer, app, which, request, signed_in, reader, writer, visit, fresh) {
            Ok(relayed) => return Ok(relayed),
            Err(stopped) => stopped,
        };
        return Err(match stopped {
            Stopped::Refused(refused) => There::Refused(refused),
            // Nobody listens there: that counts against the server.
            Stopped::NoLink(why @ (Failed::Unreachable(_) | Failed::NoAddress)) => {
                peer.ended(app, None);
                peer.failed.fetch_add(1, Ordering::Relaxed);
                hub.note(peer, Err(why));
                There::NoLink
            }
            Stopped::NoLink(why @ (Failed::Removed | Failed::Busy | Failed::LongQuestion | Failed::NoSocket(_) | Failed::NoLink(_) | Failed::NoAnswer(_) | Failed::Cut { .. })) => {
                peer.ended(app, None);
                peer.count_failure(why);
                peer.look_soon();
                There::NoLink
            }
            Stopped::Broken { saw, why } => {
                peer.ended(app, None);
                if next == Next::NewLink && !fresh && !reader.used && !peer.is_gone() {
                    fresh = true;
                    continue;
                }
                peer.count_failure(Failed::NoAnswer(why));
                peer.look_soon();
                There::Broken(saw)
            }
        });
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
    let mut steps = hub.steps(app, work.version, &work.root, visit.version.is_some(), stay::mark_in(request)).into_iter().take(MOST_STEPS).peekable();
    // Where one server alone runs the app, every visitor comes to it.
    let is_anywhere = hub.place(app) == Place::Any;
    while let Some(step) = steps.next() {
        if matches!(&step, Step::There { peer, .. } if broke.iter().any(|have| Arc::ptr_eq(have, peer))) {
            continue;
        }
        // Nobody is asked after this server, so the request waits there for an app that starts. A page that is made ahead of the visitors comes
        // again by itself.
        let visit = &Visit { patient: steps.peek().is_none() && visit.peer != bridge::RENDERER, ..**visit };
        let server = match &step {
            Step::Here => hub.own().to_string(),
            Step::There { peer, .. } => peer.id.clone(),
        };
        let mut writer = Marked::new(&mut *writer, is_anywhere.then_some(server.as_str()), visit.https);
        let again = match step {
            Step::Here => match run_here(hub, app, request, &mut reader, &mut writer, visit) {
                Ok(relayed) => return Ran { relayed, same: true },
                Err((refused, whole)) => {
                    let again = refused.again;
                    last_whole = whole;
                    last = last.or(refused);
                    again
                }
            },
            Step::There { peer, exact } => match run_there(hub, &peer, app, if exact { this } else { Which::Live }, request, work.signed_in, &mut reader, &mut writer, visit) {
                Ok(relayed) => return Ran { relayed, same: exact },
                Err(There::Refused(refused)) => {
                    let again = refused.again;
                    last_whole = false;
                    last = last.or(refused);
                    again
                }
                Err(There::NoLink) => {
                    broke.push(peer);
                    !reader.used
                }
                Err(There::Broken(saw)) => {
                    broke.push(peer);
                    last_whole = false;
                    last = Refused { status: 502, text: "the server that ran the app broke off: try again in a moment".to_string(), retry_after: Some(5), again: false, app: Stands::NotKnown };
                    !reader.used && (saw == Saw::No || may_run_again(request))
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
