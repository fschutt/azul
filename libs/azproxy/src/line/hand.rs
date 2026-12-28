//! The threads that hold the sockets of the line. One thread waits for thousands of them (epoll or kqueue, through `mio`): a quiet socket is
//! a few kilobytes and no thread. What has to wait for something else (a statement, a name, a call, a mail) runs on the threads of
//! [`super::jobs`], and its answer comes back as a [`Note`].
//!
//! The system tells a change once ("edge"), so what is there is remembered (`readable`, `writable`) until the socket itself says that there
//! is no more. A socket works for a bounded piece of its bytes, then it is the turn of the next one.
//!
//! What a client can make the proxy hold is bounded at each place: a frame by its longest size, what comes on a stream by its credit, what
//! goes out by the credit of the page and [`super::sql::MOST_ANSWER`]; and its sum for an address, a site and the proxy ([`super::Core::share`]).
//! The sum is of the memory that is taken, not of the bytes that came: a byte that is kept alone takes fifty.

use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    io,
    net::{Shutdown, TcpStream, UdpSocket},
    sync::{
        atomic::{AtomicU32, AtomicUsize, Ordering},
        Arc, Mutex, PoisonError,
    },
    thread,
    time::{Duration, Instant},
};

use azul_crypto::{rng::OsRng, Rng};
use mio::{Events, Poll, Token, Waker};
use serde_json::{json, Map, Value};
use zeroize::Zeroizing;

use crate::{
    relay::{
        audit::Decision,
        backend::{QueryResult, RelayError},
        Relay, RelayRequest, VisitorClaims, VisitorTransaction,
    },
    server::{Shared, Wire},
    tls::Came,
};

use super::{
    callsql::Call,
    counts::{Hold, Part, Use, Who},
    mail,
    mux::{Asked, Kind, Mux, Refusal, HEAD, MOST_BODY, MOST_STREAMS, PIECE as PIECE_TAKES, TURN as JOINED},
    plan::{self, Named, Target},
    reach::Away,
    relay_of, session_of,
    sql::{self, Names, Step, Turn},
    watch::{Watch, Watchable},
    wire, ws,
    ws::{Event, Fault},
    Admitted, Core,
};

/// The bytes that are read at once, and the ones that one socket may read before it is the turn of the next.
const PIECE: usize = 16 * 1024;
const TURN_BYTES: usize = 128 * 1024;
/// How often one socket goes through reading, working and writing before it is the turn of the next.
const TURN_ROUNDS: usize = 8;
/// The bytes that are made ready for a socket at once: a small answer waits behind no more than these.
const READY_BYTES: usize = 64 * 1024;
/// What waits for the page on one stream before its source is read no further.
const AHEAD: usize = 64 * 1024;
/// The statements of one socket at the gate at the same moment: one less than the gate lets one visitor have.
const MOST_STATEMENTS: usize = 3;
/// The frames of a page in one second. A download of 1 GBit/s gives back credit 4,000 times a second.
const MOST_FRAMES: u32 = 20_000;
/// The longest datagram, both ways, how many wait on a stream, and how many go out on it in one second: more are lost, as on any way of them.
const MOST_DATAGRAM: usize = 1_400;
const MOST_DATAGRAMS: usize = 256;
const DATAGRAMS_A_SECOND: u32 = 200;
/// What a packet takes on the way beside its bytes: the limits of the bytes count it, so many small packets are not cheaper than few large ones.
const PACKET: usize = 40;
/// The commands of one SQL stream before it is the turn of the next ([`sql::Session::next`]).
const TURN_COMMANDS: usize = 256;
/// The input of a call.
const MOST_INPUT: usize = 1024 * 1024;
const WAKE: Token = Token(0);
const TICK: Duration = Duration::from_secs(1);

/// A socket that comes in.
pub struct Entry {
    pub(crate) wire: Wire,
    /// What the client sent after the head of the request.
    pub rest: Vec<u8>,
    pub shared: Arc<Shared>,
    pub admitted: Admitted,
}

/// How something ended that ran on another thread.
enum Answer {
    Sql(Result<QueryResult, RelayError>),
    Turned(Turn, Result<Option<Arc<VisitorTransaction>>, RelayError>),
    /// The place of the connection is held while it is made, whatever the page does meanwhile.
    Tcp(Result<TcpStream, Away>, Hold),
    Udp(Result<UdpSocket, Away>, Hold),
    Call(Result<Vec<u8>, Refusal>),
    Mailed(Result<(), Refusal>),
    /// The job ended without an answer.
    Lost,
}

enum Note {
    New(Box<Entry>),
    Answer { socket: usize, stream: u32, statement: bool, answer: Answer },
    Stop,
}

/// The way to a thread of the line.
struct Inbox {
    notes: Mutex<VecDeque<Note>>,
    waker: Waker,
}

impl Inbox {
    fn put(&self, note: Note) {
        self.notes.lock().unwrap_or_else(PoisonError::into_inner).push_back(note);
        let _ = self.waker.wake();
    }
}

/// Carries the answer of a job back. When the job ends without one (it panicked, or it never ran), that is the answer.
struct Reply {
    inbox: Arc<Inbox>,
    socket: usize,
    stream: u32,
    statement: bool,
    sent: bool,
}

impl Reply {
    fn send(mut self, answer: Answer) {
        self.sent = true;
        self.inbox.put(Note::Answer { socket: self.socket, stream: self.stream, statement: self.statement, answer });
    }
}

impl Drop for Reply {
    fn drop(&mut self) {
        if !self.sent {
            self.inbox.put(Note::Answer { socket: self.socket, stream: self.stream, statement: self.statement, answer: Answer::Lost });
        }
    }
}

/// One thread of the line.
pub struct Hand {
    inbox: Arc<Inbox>,
    count: Arc<AtomicUsize>,
}

impl Drop for Hand {
    fn drop(&mut self) {
        self.inbox.put(Note::Stop);
    }
}

impl Hand {
    /// # Errors
    ///
    /// The error of the system: no thread, or nothing to wait with.
    pub fn start(core: &Arc<Core>, number: usize) -> io::Result<Hand> {
        let poll = Poll::new()?;
        let inbox = Arc::new(Inbox { notes: Mutex::default(), waker: Waker::new(poll.registry(), WAKE)? });
        let count = Arc::new(AtomicUsize::new(0));
        let mut work = Work { poll, watch: Watch::default(), inbox: Arc::clone(&inbox), core: Arc::clone(core), count: Arc::clone(&count), sockets: HashMap::new(), far: HashMap::new(), last: WAKE.0, again: Vec::new(), buffer: vec![0; PIECE], connections: AtomicU32::new(0), wall: azlin_contain::Wall::new() };
        thread::Builder::new().name(format!("azl-line-{number}")).spawn(move || crate::fault::again("the WebSockets of one thread", &|| false, &mut || work.run()))?;
        Ok(Hand { inbox, count })
    }

    /// The sockets of this thread.
    #[must_use]
    pub fn sockets(&self) -> usize {
        self.count.load(Ordering::SeqCst)
    }

    pub(super) fn take(&self, entry: Entry) {
        // Counted here, so that the next one that comes at the same moment sees it.
        self.count.fetch_add(1, Ordering::SeqCst);
        self.inbox.put(Note::New(Box::new(entry)));
    }
}

/// The far side of a TCP or UDP stream.
struct Far<S> {
    link: S,
    token: usize,
    readable: bool,
    writable: bool,
    /// What the page sent and the far side has not taken.
    out: VecDeque<Vec<u8>>,
    sent: usize,
    /// The page has ended its side, and the far side was told.
    page_ended: bool,
    told: bool,
    far_ended: bool,
    /// The datagrams that went out in this second.
    sent_now: u32,
    /// The entry of the file: whoever may not use it any more loses the stream.
    name: String,
    began: Instant,
    moved: Instant,
    _hold: Hold,
}

/// Puts bytes behind the ones that wait. Small ones are joined where their borders mean nothing.
fn queue(pieces: &mut VecDeque<Vec<u8>>, bytes: Vec<u8>, datagrams: bool) {
    match pieces.back_mut().filter(|last| !datagrams && last.len() + bytes.len() <= JOINED) {
        Some(last) => last.extend_from_slice(&bytes),
        None => pieces.push_back(bytes),
    }
}

/// What a stream is.
enum Body {
    Sql {
        session: Box<sql::Session>,
        ended: bool,
        transaction: Option<Arc<VisitorTransaction>>,
        /// The commands so far, whether one has begun, and since when it is so.
        progress: ((u64, bool), Instant),
    },
    /// The JSON of a call or a mail until its END; then a job has it, and `running` is its size.
    Call { name: String, input: Vec<u8>, running: Option<usize>, hold: Option<Hold> },
    Mail { input: Vec<u8>, running: Option<usize>, hold: Option<Hold> },
    /// The connection is made; what the page sends meanwhile waits here.
    Connecting { early: VecDeque<Vec<u8>>, ended: bool, name: String, datagrams: bool },
    Tcp(Far<TcpStream>),
    Udp(Far<UdpSocket>),
}

impl Body {
    /// The memory of what came from the page and is held here, or by a job of this stream.
    fn size(&self) -> usize {
        let of = |pieces: &VecDeque<Vec<u8>>| pieces.iter().map(|piece| piece.capacity() + PIECE_TAKES).sum();
        match self {
            Body::Sql { session, .. } => session.size(),
            Body::Call { input, running, .. } | Body::Mail { input, running, .. } => running.unwrap_or(input.capacity()),
            Body::Connecting { early, .. } => of(early),
            Body::Tcp(far) => of(&far.out),
            Body::Udp(far) => of(&far.out),
        }
    }
}

struct Stream {
    body: Body,
    since: Instant,
}

/// One socket of a page.
struct Socket {
    wire: Wire,
    readable: bool,
    writable: bool,
    reader: ws::Reader,
    mux: Mux,
    streams: BTreeMap<u32, Stream>,
    /// The streams that have bytes for the page and no credit, and since when.
    stuck: BTreeMap<u32, Instant>,
    out: Vec<u8>,
    out_at: usize,
    shared: Arc<Shared>,
    is: Admitted,
    /// Whose parts of the memory it uses.
    parts: Vec<Part>,
    /// The statements that run at the gate.
    statements: usize,
    frames: u32,
    heard: Instant,
    asked: bool,
    moved: Instant,
    inside: Option<Instant>,
    busy: Instant,
    checked: Instant,
    /// A LEAVE was sent: the socket closes at this time.
    leaving: Option<Instant>,
    /// The close frame was written: the connection ends when the other side answered, or at this time.
    ending: Option<Instant>,
    /// The other side said its close, so nothing is waited for once ours is out.
    done: bool,
    /// What comes is no protocol any more: it is thrown away.
    deaf: bool,
    /// What this socket has in [`Core::held`].
    held: usize,
    /// Counts everything that was done. Levels do not tell: a round that takes in as much as it gives out looks like none.
    work: u64,
}

/// The relay as the list of the approved texts.
struct Door<'a>(Option<&'a Arc<Relay>>, &'a VisitorClaims);

impl Names for Door<'_> {
    fn named(&self, text: &str) -> Result<Call, RelayError> {
        let relay = self.0.ok_or(RelayError::Denied { code: "AZ_DENIED_BROWSER", message: "this site takes no statements of visitors".to_string() })?;
        relay.named(text, self.1).map(|(handle, values)| Call { handle, values })
    }
}

/// Whether the connection stays.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stay {
    Yes,
    Gone,
}

struct Work {
    poll: Poll,
    watch: Watch,
    inbox: Arc<Inbox>,
    core: Arc<Core>,
    count: Arc<AtomicUsize>,
    sockets: HashMap<usize, Socket>,
    /// The far sides: which stream of which socket.
    far: HashMap<usize, (usize, u32)>,
    /// The last number that was given to something the system watches. It counts up, so an old answer never meets a new socket.
    last: usize,
    /// The sockets that have more to do without a word of the system.
    again: Vec<usize>,
    buffer: Vec<u8>,
    connections: AtomicU32,
    wall: azlin_contain::Wall,
}

impl Socket {
    /// Ends the socket with a close frame; what waits on its streams is thrown away.
    fn end(&mut self, fault: Fault) {
        if self.ending.is_none() {
            ws::write_close(&mut self.out, fault.code, fault.reason);
            self.ending = Some(Instant::now() + Duration::from_secs(2));
            self.mux = Mux::default();
        }
    }

    fn pending(&self) -> usize {
        self.out.len() - self.out_at
    }

    fn holds(&self) -> usize {
        self.mux.held() + self.out.capacity() + self.reader.held() + self.streams.values().map(|stream| stream.body.size()).sum::<usize>()
    }
}

/// The JSON that opens a stream.
struct Opening {
    kind: String,
    name: Option<String>,
    to: Option<String>,
    alias: Option<String>,
}

fn read_opening(text: &[u8]) -> Option<Opening> {
    let fields: Map<String, Value> = serde_json::from_slice(text).ok()?;
    let mut opening = Opening { kind: String::new(), name: None, to: None, alias: None };
    for (key, value) in fields {
        let value = value.as_str()?.to_string();
        match key.as_str() {
            "kind" => opening.kind = value,
            "name" => opening.name = Some(value),
            "to" => opening.to = Some(value),
            "alias" => opening.alias = Some(value),
            _ => return None,
        }
    }
    Some(opening)
}

impl Work {
    fn run(&mut self) {
        let mut events = Events::with_capacity(1024);
        let mut ticked = Instant::now();
        loop {
            let wait = if !self.again.is_empty() {
                Some(Duration::ZERO)
            } else if self.sockets.is_empty() {
                None
            } else {
                Some(TICK.saturating_sub(ticked.elapsed()))
            };
            if let Err(error) = self.poll.poll(&mut events, wait) {
                if error.kind() != io::ErrorKind::Interrupted {
                    thread::sleep(Duration::from_millis(10));
                }
            }
            let mut due = std::mem::take(&mut self.again);
            for event in &events {
                let token = event.token().0;
                let (read, write) = (event.is_readable() || event.is_read_closed() || event.is_error(), event.is_writable() || event.is_write_closed() || event.is_error());
                if let Some(&(id, stream)) = self.far.get(&token) {
                    match self.sockets.get_mut(&id).and_then(|socket| socket.streams.get_mut(&stream)).map(|stream| &mut stream.body) {
                        Some(Body::Tcp(far)) => (far.readable, far.writable) = (far.readable | read, far.writable | write),
                        Some(Body::Udp(far)) => (far.readable, far.writable) = (far.readable | read, far.writable | write),
                        _ => {}
                    }
                    due.push(id);
                } else if let Some(socket) = self.sockets.get_mut(&token) {
                    (socket.readable, socket.writable) = (socket.readable | read, socket.writable | write);
                    due.push(token);
                }
            }
            let notes = std::mem::take(&mut *self.inbox.notes.lock().unwrap_or_else(PoisonError::into_inner));
            for note in notes {
                match note {
                    Note::New(entry) => match self.wall.clone().hold(|| self.add(*entry)) {
                        Ok(added) => due.extend(added),
                        Err(fault) => {
                            crate::fault::say(&"one new WebSocket", &fault);
                            self.count.fetch_sub(1, Ordering::SeqCst);
                        }
                    },
                    Note::Answer { socket: id, stream, statement, answer } => {
                        // A socket that is gone meanwhile: the connection or the rows are dropped here.
                        if let Some(mut socket) = self.sockets.remove(&id) {
                            socket.statements -= usize::from(statement);
                            if let Err(fault) = self.wall.clone().hold(|| self.answer(id, &mut socket, stream, answer)) {
                                crate::fault::say(&"one WebSocket", &fault);
                                self.gone(id, socket);
                                continue;
                            }
                            self.sockets.insert(id, socket);
                            due.push(id);
                        }
                    }
                    Note::Stop => {
                        for (id, socket) in std::mem::take(&mut self.sockets) {
                            self.gone(id, socket);
                        }
                        return;
                    }
                }
            }
            due.sort_unstable();
            due.dedup();
            for id in due {
                self.with(id, Work::turn);
            }
            if ticked.elapsed() >= TICK {
                ticked = Instant::now();
                for id in self.sockets.keys().copied().collect::<Vec<_>>() {
                    self.with(id, Work::tick);
                }
            }
        }
    }

    /// Does something with a socket and puts it back, or takes it out for good. A panic over the bytes of one visitor ends his socket, and the others of
    /// this thread stay.
    fn with(&mut self, id: usize, what: fn(&mut Work, usize, &mut Socket) -> Stay) {
        let Some(mut socket) = self.sockets.remove(&id) else { return };
        let wall = self.wall.clone();
        let stay = wall.hold(|| what(self, id, &mut socket)).unwrap_or_else(|fault| {
            crate::fault::say(&"one WebSocket", &fault);
            // It may have been taken out while the panic came.
            self.buffer = vec![0; PIECE];
            Stay::Gone
        });
        if stay == Stay::Gone {
            self.gone(id, socket);
            return;
        }
        // In steps, so that a frame here and there asks nobody.
        let held = socket.holds().next_multiple_of(4096);
        if held != socket.held {
            self.core.shares.change(&socket.parts, socket.held, held);
            if held >= socket.held {
                self.core.held.fetch_add(held - socket.held, Ordering::Relaxed);
            } else {
                self.core.held.fetch_sub(socket.held - held, Ordering::Relaxed);
            }
            let grew = held > socket.held;
            socket.held = held;
            if grew && socket.ending.is_none() && self.holds_too_much(&socket) {
                socket.end(Fault { code: 1013, reason: "AZ_BUSY" });
                self.again.push(id);
            }
        }
        #[cfg(windows)]
        if self.ask(id, &socket).is_err() {
            self.gone(id, socket);
            return;
        }
        self.sockets.insert(id, socket);
    }

    /// Asks the system for the next change of a socket and of the far sides of its streams ([`Watch::ask`]).
    #[cfg(windows)]
    fn ask(&mut self, id: usize, socket: &Socket) -> io::Result<()> {
        let registry = self.poll.registry();
        self.watch.ask(registry, id, socket.readable, socket.writable)?;
        for stream in socket.streams.values() {
            match &stream.body {
                Body::Tcp(far) => self.watch.ask(registry, far.token, far.readable || far.far_ended, far.writable)?,
                Body::Udp(far) => self.watch.ask(registry, far.token, far.readable, far.writable)?,
                _ => {}
            }
        }
        Ok(())
    }

    fn gone(&mut self, id: usize, mut socket: Socket) {
        self.drop_streams(&mut socket);
        self.watch.end(self.poll.registry(), id);
        self.again.retain(|again| *again != id);
        self.core.held.fetch_sub(socket.held, Ordering::Relaxed);
        self.core.shares.leave(&socket.parts, socket.held);
        self.core.sockets.fetch_sub(1, Ordering::SeqCst);
        self.count.fetch_sub(1, Ordering::SeqCst);
        socket.is.site.numbers.sockets.fetch_sub(1, Ordering::Relaxed);
        socket.wire.finish();
    }

    fn drop_streams(&mut self, socket: &mut Socket) {
        for (_, stream) in std::mem::take(&mut socket.streams) {
            self.drop_body(&socket.is.site.name, stream.body);
        }
    }

    /// Lets a transaction go. Its connection says goodbye to the database, which may take a while, so another thread does it.
    fn let_go(&self, site: &Arc<str>, transaction: Option<Arc<VisitorTransaction>>) {
        if transaction.is_some() {
            let _ = self.core.jobs.run(site, Box::new(move || drop(transaction)));
        }
    }

    fn drop_body(&mut self, site: &Arc<str>, body: Body) {
        let token = match &body {
            Body::Tcp(far) => far.token,
            Body::Udp(far) => far.token,
            _ => {
                if let Body::Sql { transaction, .. } = body {
                    self.let_go(site, transaction);
                }
                return;
            }
        };
        self.far.remove(&token);
        self.watch.end(self.poll.registry(), token);
    }

    /// Takes a stream away on the side of the server.
    fn remove(&mut self, socket: &mut Socket, id: u32) {
        if let Some(stream) = socket.streams.remove(&id) {
            self.drop_body(&socket.is.site.name, stream.body);
        }
    }

    /// A new number for something that the system watches, both ways.
    fn watched(&mut self, socket: &impl Watchable) -> io::Result<usize> {
        self.last += 1;
        self.watch.begin(self.poll.registry(), socket, self.last)?;
        Ok(self.last)
    }

    fn add(&mut self, entry: Entry) -> Option<usize> {
        let Entry { wire, rest, shared, admitted } = entry;
        let now = Instant::now();
        let Some(id) = wire.socket().and_then(|socket| self.watched(socket).ok()) else {
            self.count.fetch_sub(1, Ordering::SeqCst);
            return None;
        };
        self.core.sockets.fetch_add(1, Ordering::SeqCst);
        let parts = admitted.whose.parts(&admitted.site.name);
        self.core.shares.enter(&parts);
        admitted.site.numbers.sockets.fetch_add(1, Ordering::Relaxed);
        admitted.site.numbers.opened.fetch_add(1, Ordering::Relaxed);
        let mut socket = Socket {
            wire,
            readable: true,
            writable: true,
            reader: ws::Reader::new(HEAD + MOST_BODY),
            mux: Mux::default(),
            streams: BTreeMap::new(),
            stuck: BTreeMap::new(),
            out: Vec::new(),
            out_at: 0,
            shared,
            is: admitted,
            parts,
            statements: 0,
            frames: 0,
            heard: now,
            asked: false,
            moved: now,
            inside: None,
            busy: now,
            checked: now,
            leaving: None,
            ending: None,
            done: false,
            deaf: false,
            held: 0,
            work: 0,
        };
        self.hello(&mut socket);
        socket.reader.push(&rest);
        self.sockets.insert(id, socket);
        Some(id)
    }

    /// The first frame of the server, and the answer to a new token.
    fn hello(&self, socket: &mut Socket) {
        let mut kinds = Vec::new();
        if relay_of(&socket.shared).is_some() {
            kinds.push("sql");
        }
        if (self.core.outside.functions)(&socket.shared).is_some() {
            kinds.push("call");
        }
        let may = |targets: &[Target]| targets.iter().any(|target| plan::is_one_of(&target.who, &socket.is.visitor));
        if may(&socket.is.plan.tcp) {
            kinds.push("tcp");
        }
        if may(&socket.is.plan.udp) {
            kinds.push("udp");
        }
        if socket.is.plan.mail.is_some() && (self.core.outside.mailer)(&socket.shared).is_some() {
            kinds.push("mail");
        }
        socket.mux.tell(Kind::Hello, &json!({ "signed_in": socket.is.visitor.signed_in, "token_s": null, "kinds": kinds, "streams": MOST_STREAMS }));
    }

    /// Looks at the token again. A socket whose token has ended ends.
    fn is_known(&self, socket: &mut Socket) -> bool {
        socket.checked = Instant::now();
        let token = socket.is.token.as_deref().map(String::as_str);
        match (self.core.outside.claims)(&socket.shared, token, socket.is.address, crate::clock::now()) {
            // Another person under the same token cannot be; it is asked all the same, because the limits go by it.
            Ok(mut visitor) if session_of(&visitor) == session_of(&socket.is.visitor) => {
                visitor.address = socket.is.address;
                socket.is.visitor = visitor;
                true
            }
            _ => {
                socket.end(Fault { code: 4401, reason: "AZ_TOKEN" });
                false
            }
        }
    }

    /// Everything that a socket can do now: read, work, write, for a bounded time.
    fn turn(&mut self, id: usize, socket: &mut Socket) -> Stay {
        self.core.turns.fetch_add(1, Ordering::Relaxed);
        let (mut left, mut more, mut rounds) = (TURN_BYTES, false, 0);
        loop {
            rounds += 1;
            let before = socket.work;
            if self.read(id, socket, &mut left) == Stay::Gone {
                return Stay::Gone;
            }
            if socket.ending.is_none() {
                for stream in socket.streams.keys().copied().collect::<Vec<_>>() {
                    more |= self.pump(id, socket, stream);
                }
            } else {
                self.drop_streams(socket);
            }
            if self.write(socket) == Stay::Gone {
                return Stay::Gone;
            }
            if socket.done && socket.pending() == 0 {
                return Stay::Gone;
            }
            if more || rounds >= TURN_ROUNDS || (socket.readable && left == 0) || (socket.writable && (socket.mux.is_ready() || socket.pending() > 0)) {
                self.again.push(id);
                return Stay::Yes;
            }
            if before == socket.work {
                return Stay::Yes;
            }
        }
    }

    fn read(&mut self, id: usize, socket: &mut Socket, left: &mut usize) -> Stay {
        loop {
            // The frames that are here already come first: what is held stays one frame and one read.
            loop {
                let event = match socket.reader.next() {
                    Ok(Some(event)) => event,
                    Ok(None) => break,
                    Err(fault) => {
                        socket.end(fault);
                        socket.deaf = true;
                        socket.reader = ws::Reader::new(0);
                        break;
                    }
                };
                if socket.ending.is_some() {
                    // Only the answer to our close frame is waited for.
                    socket.done |= matches!(event, Event::Close(_));
                    continue;
                }
                socket.frames += 1;
                let done = if socket.frames > MOST_FRAMES { Err(Fault { code: 1008, reason: "too many frames" }) } else { self.event(id, socket, event) };
                if let Err(fault) = done {
                    socket.end(fault);
                }
            }
            socket.inside = if socket.reader.is_inside() { socket.inside.or_else(|| Some(Instant::now())) } else { None };
            if !socket.readable || *left == 0 {
                return Stay::Yes;
            }
            let most = PIECE.min(*left);
            match wire::pull(&mut socket.wire, &mut self.buffer[..most]) {
                Ok(Came::Nothing) => {
                    socket.readable = false;
                    return Stay::Yes;
                }
                Ok(Came::End) | Err(_) => return Stay::Gone,
                // Records without a text in them cost work as others do: they use up the turn.
                Ok(Came::NoText) => {
                    *left = left.saturating_sub(PIECE);
                    socket.work += 1;
                }
                // Whether more is there or not: the system says it once, so this goes on until a read says `Nothing`.
                Ok(Came::Text(count, _)) => {
                    *left -= count;
                    socket.work += 1;
                    socket.heard = Instant::now();
                    socket.asked = false;
                    socket.is.site.numbers.bytes_in.fetch_add(count as u64, Ordering::Relaxed);
                    if !socket.deaf {
                        socket.reader.push(&self.buffer[..count]);
                    }
                }
            }
        }
    }

    fn write(&mut self, socket: &mut Socket) -> Stay {
        loop {
            while socket.pending() < READY_BYTES && socket.mux.next(&mut socket.out).is_some() {
                socket.work += 1;
            }
            if socket.mux.is_stuffed() {
                socket.end(Fault { code: 1008, reason: "the page does not read" });
            }
            if !socket.writable {
                return Stay::Yes;
            }
            if socket.pending() == 0 {
                socket.out.clear();
                socket.out_at = 0;
                if socket.out.capacity() > PIECE && socket.streams.is_empty() {
                    socket.out = Vec::new();
                }
                match wire::drain(&mut socket.wire) {
                    Ok(done) => socket.writable = done,
                    Err(_) => return Stay::Gone,
                }
                return Stay::Yes;
            }
            match wire::push(&mut socket.wire, &socket.out[socket.out_at..]) {
                Ok(0) => socket.writable = false,
                Ok(count) => {
                    socket.out_at += count;
                    socket.work += 1;
                    socket.moved = Instant::now();
                    socket.is.site.numbers.bytes_out.fetch_add(count as u64, Ordering::Relaxed);
                    if socket.out_at > READY_BYTES {
                        socket.out.drain(..socket.out_at);
                        socket.out_at = 0;
                    }
                }
                Err(_) => return Stay::Gone,
            }
        }
    }

    fn event(&mut self, id: usize, socket: &mut Socket, event: Event) -> Result<(), Fault> {
        let message = match event {
            Event::Message(message) => message,
            Event::Ping(bytes) => {
                // Only while the client reads: it asked, and an answer to an older question is not needed.
                if socket.pending() < READY_BYTES {
                    ws::write_head(&mut socket.out, ws::PONG, bytes.len());
                    socket.out.extend_from_slice(&bytes);
                }
                return Ok(());
            }
            Event::Pong => return Ok(()),
            Event::Close(code) => {
                socket.done = true;
                return Err(Fault { code: code.filter(|code| matches!(code, 1000 | 1001 | 3000..=4999)).unwrap_or(1000), reason: "" });
            }
        };
        socket.busy = Instant::now();
        match socket.mux.take(message)? {
            Asked::Token(token) => self.renew(socket, token)?,
            Asked::Open { id: stream, text } => self.open(id, socket, stream, &text),
            Asked::Data { id: stream, bytes } => self.data(socket, stream, bytes),
            Asked::End { id: stream } => self.ended(id, socket, stream),
            Asked::Close { id: stream } => self.remove(socket, stream),
            Asked::Room { .. } | Asked::Nothing => {}
        }
        Ok(())
    }

    /// A newer token of the same visitor takes the place of the one before.
    fn renew(&self, socket: &mut Socket, token: Vec<u8>) -> Result<(), Fault> {
        let ended = Fault { code: 4401, reason: "AZ_TOKEN" };
        let token = Zeroizing::new(String::from_utf8(token).map_err(|_| ended)?);
        let visitor = (self.core.outside.claims)(&socket.shared, Some(token.as_str()), socket.is.address, crate::clock::now()).map_err(|()| ended)?;
        if !socket.is.visitor.signed_in || session_of(&visitor) != session_of(&socket.is.visitor) {
            return Err(ended);
        }
        socket.is.token = Some(token);
        socket.is.visitor = visitor;
        socket.is.visitor.address = socket.is.address;
        self.hello(socket);
        Ok(())
    }

    /// Refuses a stream: one count, one line in the audit log of the site, and the reason for the page.
    fn refuse(&self, socket: &mut Socket, stream: u32, kind: &'static str, why: &Refusal) {
        socket.is.site.numbers.refused.fetch_add(1, Ordering::Relaxed);
        if let Some(relay) = relay_of(&socket.shared) {
            relay.refused(&format!("line-{kind}"), kind, Decision::Deny, why.code);
        }
        socket.mux.cut(stream, why);
    }

    fn open(&mut self, id: usize, socket: &mut Socket, stream: u32, text: &[u8]) {
        let core = Arc::clone(&self.core);
        let limit = |seconds| Refusal::after("AZ_LIMIT", "too much at once: try again later", seconds);
        if socket.leaving.is_some() {
            return socket.mux.cut(stream, &Refusal::after("AZ_LEAVE", "a new version of the site is live: connect again", 1));
        }
        let Some(opening) = read_opening(text) else { return self.refuse(socket, stream, "open", &Refusal::new("AZ_BAD_REQUEST", "the stream says what it is as JSON: {\"kind\": ...}")) };
        if socket.mux.len() > MOST_STREAMS {
            return self.refuse(socket, stream, "open", &limit(1));
        }
        if let Err(seconds) = socket.is.site.counts.spend("open", 1, &socket.is.whose.rates(core.most.opens), core.now_ms()) {
            return self.refuse(socket, stream, "open", &limit(seconds));
        }
        if !self.is_known(socket) {
            return;
        }
        let denied = Refusal::new("AZ_DENIED", "this site does not allow it to this page");
        let busy = Refusal::after("AZ_BUSY", "too much at once: try again", 1);
        // The place counts from the first byte of the input on: what is collected is bounded with it.
        let work = |socket: &Socket| socket.is.site.counts.hold("work", &socket.is.whose.places(core.most.work));
        let body = match opening.kind.as_str() {
            "sql" => {
                let Some(relay) = relay_of(&socket.shared) else { return self.refuse(socket, stream, "sql", &denied) };
                if opening.alias.is_some_and(|alias| alias != relay.config().alias) || opening.name.is_some() || opening.to.is_some() {
                    return self.refuse(socket, stream, "sql", &denied);
                }
                let mut salt = [0u8; 20];
                if OsRng.fill(&mut salt).is_err() {
                    return self.refuse(socket, stream, "sql", &Refusal::after("AZ_BUSY", "try again", 1));
                }
                // The client reads the salt as a text that ends with a zero.
                salt.iter_mut().for_each(|byte| *byte = *byte % 94 + 33);
                let (session, greeting) = sql::Session::new(&relay.config().alias, self.connections.fetch_add(1, Ordering::Relaxed).wrapping_add(1), salt);
                socket.mux.opened(stream, false, &json!({}));
                socket.mux.send(stream, greeting);
                Body::Sql { session: Box::new(session), ended: false, transaction: None, progress: ((0, false), Instant::now()) }
            }
            "call" => {
                let (Some(_), Some(name)) = ((core.outside.functions)(&socket.shared), opening.name) else { return self.refuse(socket, stream, "call", &denied) };
                let Some(hold) = work(socket) else { return self.refuse(socket, stream, "call", &busy) };
                socket.mux.opened(stream, false, &json!({}));
                Body::Call { name, input: Vec::new(), running: None, hold: Some(hold) }
            }
            "mail" => {
                if socket.is.plan.mail.is_none() || (core.outside.mailer)(&socket.shared).is_none() {
                    return self.refuse(socket, stream, "mail", &denied);
                }
                let Some(hold) = work(socket) else { return self.refuse(socket, stream, "mail", &busy) };
                socket.mux.opened(stream, false, &json!({}));
                Body::Mail { input: Vec::new(), running: None, hold: Some(hold) }
            }
            kind @ ("tcp" | "udp") => {
                let (word, targets) = if kind == "tcp" { ("tcp", &socket.is.plan.tcp) } else { ("udp", &socket.is.plan.udp) };
                let named = match (&opening.name, &opening.to) {
                    (Some(name), None) => Some(Named::Name(name)),
                    (None, Some(to)) => Some(Named::To(to)),
                    _ => None,
                };
                let Some(target) = named.and_then(|named| plan::find(targets, named, &socket.is.visitor)).cloned() else { return self.refuse(socket, stream, word, &denied) };
                if let Err(seconds) = socket.is.site.counts.spend("reach", 1, &socket.is.whose.rates(core.most.reaches), core.now_ms()) {
                    return self.refuse(socket, stream, word, &limit(seconds));
                }
                let Some(hold) = socket.is.site.counts.hold("reach", &socket.is.whose.places(core.most.reach)) else { return self.refuse(socket, stream, word, &limit(5)) };
                if self.is_over(socket) {
                    return self.refuse(socket, stream, word, &limit(60));
                }
                let (reach, time, name) = (core.outside.reach.clone(), core.most.times.connect, target.name.clone());
                let started = self.job(id, socket, stream, false, move |reply| {
                    reply.send(if word == "tcp" { Answer::Tcp(reach.tcp(&target.host, target.port, time), hold) } else { Answer::Udp(reach.udp(&target.host, target.port), hold) });
                });
                if !started {
                    return self.refuse(socket, stream, word, &Refusal::after("AZ_BUSY", "try again", 2));
                }
                Body::Connecting { early: VecDeque::new(), ended: false, name, datagrams: word == "udp" }
            }
            _ => return self.refuse(socket, stream, "open", &Refusal::new("AZ_BAD_REQUEST", "the kind is sql, call, tcp, udp or mail")),
        };
        socket.streams.insert(stream, Stream { body, since: Instant::now() });
    }

    /// Runs `work` on a thread for what waits. `false`: too much waits already.
    fn job(&self, socket_id: usize, socket: &Socket, stream: u32, statement: bool, work: impl FnOnce(Reply) + Send + 'static) -> bool {
        // The reply is kept here as well, so that a job that is refused at once sends no answer.
        let slot = Arc::new(Mutex::new(Some(Reply { inbox: Arc::clone(&self.inbox), socket: socket_id, stream, statement, sent: false })));
        let own = Arc::clone(&slot);
        let taken = self.core.jobs.run(
            &socket.is.site.name,
            Box::new(move || {
                let reply = own.lock().unwrap_or_else(PoisonError::into_inner).take();
                if let Some(reply) = reply {
                    work(reply);
                }
            }),
        );
        if !taken {
            if let Some(mut reply) = slot.lock().unwrap_or_else(PoisonError::into_inner).take() {
                reply.sent = true;
            }
        }
        taken
    }

    fn is_over(&self, socket: &Socket) -> bool {
        let now = self.core.now_ms();
        socket.is.whose.rates(self.core.most.reach_bytes).into_iter().any(|(who, rate)| socket.is.site.counts.is_over("bytes", &who, rate, now))
    }

    fn data(&mut self, socket: &mut Socket, id: u32, bytes: Vec<u8>) {
        let Some(stream) = socket.streams.get_mut(&id) else { return };
        let size = bytes.len();
        let too_large = Refusal::new("AZ_TOO_LARGE", "it is too large");
        match &mut stream.body {
            Body::Sql { session, .. } => return session.feed(&bytes),
            Body::Call { input, running: None, .. } if input.len() + size <= MOST_INPUT => input.extend_from_slice(&bytes),
            Body::Mail { input, running: None, .. } if input.len() + size <= mail::MOST_MAIL => input.extend_from_slice(&bytes),
            Body::Call { .. } => {
                self.refuse(socket, id, "call", &too_large);
                return self.remove(socket, id);
            }
            Body::Mail { .. } => {
                self.refuse(socket, id, "mail", &too_large);
                return self.remove(socket, id);
            }
            Body::Udp(_) | Body::Connecting { datagrams: true, .. } if size > MOST_DATAGRAM => {
                self.refuse(socket, id, "udp", &too_large);
                return self.remove(socket, id);
            }
            // Too many at once: this one is lost.
            Body::Udp(far) if far.out.len() >= MOST_DATAGRAMS => {}
            Body::Connecting { early, datagrams: true, .. } if early.len() >= MOST_DATAGRAMS => {}
            // The credit goes back when the far side has them.
            Body::Connecting { early, datagrams, .. } => return queue(early, bytes, *datagrams),
            Body::Tcp(far) => return queue(&mut far.out, bytes, false),
            Body::Udp(far) => return queue(&mut far.out, bytes, true),
        }
        socket.mux.used(id, size);
    }

    /// The page ended its side of a stream.
    fn ended(&mut self, id: usize, socket: &mut Socket, stream: u32) {
        let work = match socket.streams.get_mut(&stream).map(|stream| &mut stream.body) {
            Some(Body::Sql { ended, .. } | Body::Connecting { ended, .. }) => {
                *ended = true;
                return;
            }
            Some(Body::Tcp(far)) => {
                far.page_ended = true;
                return;
            }
            Some(Body::Udp(_)) => {
                socket.mux.close(stream, None);
                return self.remove(socket, stream);
            }
            Some(Body::Call { name, input, running, hold }) => {
                *running = Some(input.capacity());
                Some((Some(std::mem::take(name)), std::mem::take(input), hold.take()))
            }
            Some(Body::Mail { input, running, hold }) => {
                *running = Some(input.capacity());
                Some((None, std::mem::take(input), hold.take()))
            }
            None => None,
        };
        let Some((name, input, hold)) = work else { return };
        if !self.is_known(socket) {
            return;
        }
        let kind = if name.is_some() { "call" } else { "mail" };
        let busy = Refusal::after("AZ_BUSY", "too much at once: try again", 1);
        let core = Arc::clone(&self.core);
        let until = Instant::now() + core.most.times.work;
        let started = if let Some(name) = name {
            let Some(functions) = (core.outside.functions)(&socket.shared) else {
                self.refuse(socket, stream, kind, &Refusal::new("AZ_DENIED", "this site does not allow it to this page"));
                return self.remove(socket, stream);
            };
            let (root, visitor) = (socket.is.root, socket.is.visitor.clone());
            socket.is.site.numbers.calls.fetch_add(1, Ordering::Relaxed);
            self.job(id, socket, stream, false, move |reply| {
                let answer = functions(root, &name, &input, &visitor, until);
                drop(hold);
                reply.send(Answer::Call(answer));
            })
        } else {
            match self.letter(socket, &input) {
                Ok(send) => self.job(id, socket, stream, false, move |reply| {
                    let answer = send();
                    drop(hold);
                    reply.send(Answer::Mailed(answer));
                }),
                Err(why) => {
                    self.refuse(socket, stream, kind, &why);
                    return self.remove(socket, stream);
                }
            }
        };
        if !started {
            self.refuse(socket, stream, kind, &busy);
            self.remove(socket, stream);
        }
    }

    /// Checks and counts a mail; what is left is to hand it over, which waits for the mail server.
    fn letter(&self, socket: &Socket, input: &[u8]) -> Result<impl FnOnce() -> Result<(), Refusal> + Send + 'static, Refusal> {
        use crate::edge::Rate;
        let denied = || Refusal::new("AZ_DENIED", "this site does not allow it to this page");
        let rules = socket.is.plan.mail.as_ref().ok_or_else(denied)?;
        let mailer = (self.core.outside.mailer)(&socket.shared).ok_or_else(denied)?;
        let letter = mail::read(input, rules, &socket.is.visitor)?;
        let (count, now) = (letter.to.len() as u64, self.core.now_ms());
        let full = |seconds| Refusal::after("AZ_LIMIT", "too many mails: try again later", seconds);
        let mut limits: Vec<(&str, u64, Who, Rate)> = socket.is.whose.visitor.iter().map(|who| ("mail", count, who.clone(), rules.per_visitor)).collect();
        // Without a sign-in the address is the visitor; with one it may be that of several people.
        let of_address = if limits.is_empty() { rules.per_visitor } else { Rate { most: rules.per_visitor.most.saturating_mul(5), ..rules.per_visitor } };
        limits.extend(socket.is.whose.address.iter().map(|who| ("mail", count, who.clone(), of_address)));
        // One line at home has many addresses of IPv6: twice what one of them gets, so that nobody fills the day of the site alone.
        limits.extend(socket.is.whose.network.iter().map(|who| ("mail", count, who.clone(), Rate { most: of_address.most.saturating_mul(2), ..of_address })));
        limits.push(("mail", count, Who::Site, rules.per_site));
        // One receiver gets no more than one visitor may send, whoever sends: many sign-ins do not make it more.
        for to in &letter.to {
            let digest = azul_crypto::hash::sha256_parts(&[b"azl-line-receiver", to.as_bytes()]);
            let mut key = [0; 16];
            key.copy_from_slice(&digest[..16]);
            // An address of the file is the site's own: it gets what the site may send.
            let own = rules.to.iter().any(|allowed| matches!(allowed, plan::MailTo::Address(address) if address == to));
            let rate = if own { rules.per_site } else { rules.per_visitor };
            limits.push(("mail-to", 1, Who::Receiver(key), rate));
        }
        socket.is.site.counts.spend_all(&limits, now).map_err(full)?;
        let mut id = [0u8; 16];
        OsRng.fill(&mut id).map_err(|_| Refusal::after("AZ_BUSY", "try again", 1))?;
        socket.is.site.numbers.mails.fetch_add(count, Ordering::Relaxed);
        let (site, id) = (Arc::clone(&socket.is.site.name), azlin_sdt::text::hex(&id));
        Ok(move || {
            for to in &letter.to {
                let text = crate::visitor::letter::write(&letter, to, &mailer.from, &site, &id, crate::clock::now());
                (mailer.send)(to, &text).map_err(|_| Refusal::after("AZ_AWAY", "the mail server did not take the mail", 60))?;
            }
            Ok(())
        })
    }

    /// An answer that came back from another thread.
    fn answer(&mut self, id: usize, socket: &mut Socket, stream: u32, answer: Answer) {
        let away = |inside: Away| match inside {
            Away::Silent => Refusal::new("AZ_AWAY", "the other side does not answer"),
            Away::Inside => Refusal::new("AZ_DENIED", "this site does not allow it to this page"),
        };
        let Some(one) = socket.streams.get_mut(&stream) else { return };
        socket.busy = Instant::now();
        match (&mut one.body, answer) {
            (Body::Sql { session, .. }, Answer::Sql(result)) => {
                let bytes = session.answered(result);
                socket.mux.send(stream, bytes);
            }
            (Body::Sql { session, transaction, .. }, Answer::Turned(turn, result)) => {
                // An end is an end, also one that failed: the connection is gone.
                let before = std::mem::replace(transaction, result.as_ref().ok().and_then(Option::clone));
                let bytes = session.settled(turn, result.map(|_| ()));
                socket.mux.send(stream, bytes);
                self.let_go(&socket.is.site.name, before);
            }
            // It is not known whether the statement ran, so nothing is said on this connection any more.
            (Body::Sql { session, .. }, _) => {
                let bytes = session.broke(&RelayError::Io("the statement was not run to its end".to_string()));
                socket.mux.send(stream, bytes);
                socket.mux.close(stream, None);
                self.remove(socket, stream);
            }
            (Body::Connecting { early, ended, name, .. }, Answer::Tcp(Ok(link), hold)) => {
                let before = (std::mem::take(early), *ended, std::mem::take(name));
                self.connected(id, socket, stream, before, link, hold, Body::Tcp);
            }
            (Body::Connecting { early, name, .. }, Answer::Udp(Ok(link), hold)) => {
                let before = (std::mem::take(early), false, std::mem::take(name));
                self.connected(id, socket, stream, before, link, hold, Body::Udp);
            }
            (Body::Connecting { .. }, Answer::Tcp(Err(why), _) | Answer::Udp(Err(why), _)) => {
                self.refuse(socket, stream, "reach", &away(why));
                self.remove(socket, stream);
            }
            (Body::Call { .. }, Answer::Call(Ok(output))) => {
                socket.mux.send(stream, output);
                socket.mux.close(stream, None);
                self.remove(socket, stream);
            }
            (Body::Mail { .. }, Answer::Mailed(Ok(()))) => {
                socket.mux.close(stream, None);
                self.remove(socket, stream);
            }
            (_, Answer::Call(Err(why)) | Answer::Mailed(Err(why))) => {
                self.refuse(socket, stream, "work", &why);
                self.remove(socket, stream);
            }
            // It is not known how far the work came, so nobody is told to do it again.
            (body, _) => {
                let code = if matches!(body, Body::Call { .. }) { "AZ_FN_FAILED" } else { "AZ_AWAY" };
                self.refuse(socket, stream, "work", &Refusal::new(code, "it ended without an answer"));
                self.remove(socket, stream);
            }
        }
    }

    /// The far side of a stream is there.
    #[allow(clippy::too_many_arguments)]
    fn connected<S: Watchable>(&mut self, id: usize, socket: &mut Socket, stream: u32, (early, ended, name): (VecDeque<Vec<u8>>, bool, String), link: S, hold: Hold, make: fn(Far<S>) -> Body) {
        let Ok(token) = self.watched(&link) else {
            self.refuse(socket, stream, "reach", &Refusal::after("AZ_BUSY", "try again", 1));
            return self.remove(socket, stream);
        };
        self.far.insert(token, (id, stream));
        let now = Instant::now();
        let body = make(Far { link, token, readable: true, writable: true, out: early, sent: 0, page_ended: ended, told: false, far_ended: false, sent_now: 0, name, began: now, moved: now, _hold: hold });
        let is_udp = matches!(body, Body::Udp(_));
        let count = if is_udp { &socket.is.site.numbers.udp } else { &socket.is.site.numbers.tcp };
        count.fetch_add(1, Ordering::Relaxed);
        if let Some(one) = socket.streams.get_mut(&stream) {
            one.body = body;
        }
        socket.mux.opened(stream, is_udp, &json!({}));
    }

    /// Moves what a stream can move now. `true`: there is more to do, and the system will not say so again.
    fn pump(&mut self, id: usize, socket: &mut Socket, stream: u32) -> bool {
        match socket.streams.get(&stream).map(|stream| &stream.body) {
            Some(Body::Sql { .. }) => return self.pump_sql(id, socket, stream),
            Some(Body::Tcp(_) | Body::Udp(_)) => return self.pump_far(socket, stream),
            _ => {}
        }
        false
    }

    fn pump_sql(&mut self, id: usize, socket: &mut Socket, stream: u32) -> bool {
        let mut left = TURN_COMMANDS;
        loop {
            // The next statement waits until the page has read the answer before, and for its place at the gate.
            // Answers that nobody reads stop the next statement on every stream of the socket.
            if socket.mux.waiting(stream) >= AHEAD || socket.mux.held() >= sql::MOST_ANSWER || socket.statements >= MOST_STATEMENTS || socket.ending.is_some() {
                return false;
            }
            let relay = relay_of(&socket.shared);
            let Some(Stream { body: Body::Sql { session, ended, transaction, .. }, .. }) = socket.streams.get_mut(&stream) else { return false };
            let transaction = transaction.clone();
            let step = session.next(&Door(relay.as_ref(), &socket.is.visitor), &mut left);
            // Used up: the next socket has its turn, and this one goes on after it.
            let more = left == 0 && step.is_none() && !session.is_busy();
            let used = session.take_used();
            // The page has said everything and has its answers, or an error ended the connection.
            let over = session.is_over() || (step.is_none() && *ended && !session.is_busy() && !more);
            socket.mux.used(stream, used);
            socket.work += u64::from(step.is_some());
            match step {
                Some(Step::Send(bytes)) => {
                    socket.mux.send(stream, bytes);
                    if over {
                        socket.mux.close(stream, None);
                        self.remove(socket, stream);
                        return false;
                    }
                }
                Some(Step::Run { handle, args }) => {
                    let request = RelayRequest { handle, args, alias: None };
                    self.at_gate(id, socket, stream, relay, move |relay, visitor| Answer::Sql(relay.execute_with(transaction.as_deref(), &request, visitor).map(|(result, _)| result)));
                }
                Some(Step::Turn(turn)) => {
                    let (counts, limits, now) = (Arc::clone(&socket.is.site.counts), socket.is.whose.rates(self.core.most.transactions), self.core.now_ms());
                    self.at_gate(id, socket, stream, relay, move |relay, visitor| {
                        let count = || counts.spend("transaction", 1, &limits, now).map_err(|seconds| RelayError::RateLimited { retry_after_s: seconds });
                        let begin = || relay.begin(visitor, count).map(|begun| Some(Arc::new(begun)));
                        let done = match (turn, transaction) {
                            (Turn::Begin, None) => begin(),
                            // As MySQL: a new one saves the one before.
                            (Turn::Begin, Some(before)) => relay.end(&before, true).and_then(|()| begin()),
                            (_, None) => Ok(None),
                            (turn, Some(held)) => relay.end(&held, turn == Turn::Commit).map(|()| None),
                        };
                        Answer::Turned(turn, done)
                    });
                }
                Some(Step::Over) => {
                    socket.mux.close(stream, None);
                    self.remove(socket, stream);
                    return false;
                }
                None if over => {
                    socket.mux.close(stream, None);
                    self.remove(socket, stream);
                    return false;
                }
                None => return more,
            }
        }
    }

    /// Asks the gate for something, on a thread for what waits.
    fn at_gate(&mut self, id: usize, socket: &mut Socket, stream: u32, relay: Option<Arc<Relay>>, work: impl FnOnce(&Arc<Relay>, &VisitorClaims) -> Answer + Send + 'static) {
        // What costs nothing comes first: a token takes a while to open.
        let is_full = self.is_full(socket);
        if !is_full && !self.is_known(socket) {
            return;
        }
        socket.is.site.numbers.sql.fetch_add(1, Ordering::Relaxed);
        let refused = if is_full {
            Some(RelayError::Busy { retry_after_s: 2 })
        } else if let Some(relay) = relay {
            let visitor = socket.is.visitor.clone();
            let started = self.job(id, socket, stream, true, move |reply| reply.send(work(&relay, &visitor)));
            socket.statements += usize::from(started);
            (!started).then_some(RelayError::Busy { retry_after_s: 2 })
        } else {
            Some(RelayError::Denied { code: "AZ_DENIED_BROWSER", message: "this site takes no statements of visitors".to_string() })
        };
        if let (Some(why), Some(Stream { body: Body::Sql { session, .. }, .. })) = (refused, socket.streams.get_mut(&stream)) {
            let bytes = session.answered(Err(why));
            socket.mux.send(stream, bytes);
        }
    }

    fn pump_far(&mut self, socket: &mut Socket, stream: u32) -> bool {
        let (mut more, mut news) = (false, false);
        let (waiting, pending) = (socket.mux.waiting(stream), socket.mux.pieces(stream));
        let (mut used, mut got, mut broken, mut packets) = (0usize, 0usize, false, 0usize);
        let mut pieces = Vec::new();
        let (ended, over) = match socket.streams.get_mut(&stream).map(|stream| &mut stream.body) {
            Some(Body::Tcp(far)) => {
                while far.writable && !far.out.is_empty() {
                    let Some(front) = far.out.front() else { break };
                    match wire::push_plain(&mut far.link, &front[far.sent..]) {
                        Ok(0) => far.writable = false,
                        Ok(count) => {
                            used += count;
                            packets += 1;
                            far.sent += count;
                            if far.sent == front.len() {
                                far.out.pop_front();
                                far.sent = 0;
                            }
                        }
                        Err(_) => {
                            broken = true;
                            break;
                        }
                    }
                }
                if far.page_ended && far.out.is_empty() && !far.told {
                    far.told = true;
                    let _ = far.link.shutdown(Shutdown::Write);
                }
                while far.readable && !far.far_ended && !broken && waiting + got < AHEAD {
                    match wire::pull_plain(&mut far.link, &mut self.buffer) {
                        Ok(None) => far.readable = false,
                        Ok(Some(0)) => (far.far_ended, news) = (true, true),
                        Ok(Some(count)) => {
                            got += count;
                            packets += 1;
                            pieces.push(self.buffer[..count].to_vec());
                        }
                        Err(_) => broken = true,
                    }
                }
                if used + got > 0 {
                    far.moved = Instant::now();
                }
                (far.far_ended, far.far_ended && far.told)
            }
            Some(Body::Udp(far)) => {
                while far.writable {
                    let Some(front) = far.out.front() else { break };
                    if far.sent_now >= DATAGRAMS_A_SECOND {
                        // The far side is not ours: what is too fast for it is lost here.
                        used += front.len();
                        far.out.pop_front();
                        continue;
                    }
                    match far.link.send(front) {
                        Err(error) if error.kind() == io::ErrorKind::WouldBlock => far.writable = false,
                        // Nobody listens there, or the way is broken: datagrams may be lost, and the page finds out by itself.
                        _ => {
                            used += front.len();
                            packets += 1;
                            far.sent_now += 1;
                            far.out.pop_front();
                        }
                    }
                }
                // A far side that floods gets its turn as everybody else.
                let mut errors = 0;
                for _ in 0..64 {
                    if !far.readable || errors > 2 {
                        break;
                    }
                    match far.link.recv(&mut self.buffer) {
                        // What the page does not take in time is lost, as on any way of datagrams.
                        Ok(count) if waiting + got + count <= AHEAD && pending + pieces.len() < MOST_DATAGRAMS && (1..=MOST_DATAGRAM).contains(&count) => {
                            got += count;
                            packets += 1;
                            pieces.push(self.buffer[..count].to_vec());
                        }
                        Ok(_) => {}
                        Err(error) if error.kind() == io::ErrorKind::WouldBlock => far.readable = false,
                        // A refusal of the far side is told once, on the next call; it does not end the stream.
                        Err(_) => errors += 1,
                    }
                }
                far.readable &= errors <= 2;
                more = far.readable;
                if used + got > 0 {
                    far.moved = Instant::now();
                }
                (false, false)
            }
            _ => return false,
        };
        socket.work += u64::from(used + got > 0 || news);
        pieces.into_iter().for_each(|piece| socket.mux.send(stream, piece));
        socket.mux.used(stream, used);
        if packets > 0 && !socket.is.site.counts.add("bytes", (used + got + packets * PACKET) as u64, &socket.is.whose.rates(self.core.most.reach_bytes), self.core.now_ms()) {
            self.refuse(socket, stream, "reach", &Refusal::after("AZ_LIMIT", "too many bytes: try again later", 60));
            self.remove(socket, stream);
            return false;
        }
        if broken {
            socket.mux.close(stream, Some(&Refusal::new("AZ_AWAY", "the other side closed the connection")));
            self.remove(socket, stream);
            return false;
        }
        if ended {
            socket.mux.end(stream);
        }
        if over {
            socket.mux.close(stream, None);
            self.remove(socket, stream);
            return false;
        }
        more
    }

    /// Once a second: what has taken too long.
    fn tick(&mut self, id: usize, socket: &mut Socket) -> Stay {
        let (now, times) = (Instant::now(), self.core.most.times);
        socket.frames = 0;
        if let Some(until) = socket.ending {
            return if now >= until { Stay::Gone } else { Stay::Yes };
        }
        let quiet = now - socket.heard;
        if (quiet >= times.ping + times.pong) || (socket.pending() > 0 && now - socket.moved >= times.stall) {
            return Stay::Gone;
        }
        if quiet >= times.ping && !socket.asked {
            socket.asked = true;
            ws::write_head(&mut socket.out, ws::PING, 0);
        }
        if socket.inside.is_some_and(|since| now - since >= times.frame) {
            socket.end(Fault { code: 1008, reason: "the frame does not end" });
        } else if socket.is.site.off.load(Ordering::SeqCst) {
            socket.end(Fault { code: 4403, reason: "AZ_OFF" });
        } else if self.holds_too_much(socket) {
            socket.end(Fault { code: 1013, reason: "AZ_BUSY" });
        } else if now - socket.checked >= times.token && !self.is_known(socket) {
            // It says so to the page itself.
        } else if socket.leaving.is_some_and(|until| now >= until || socket.mux.is_empty()) {
            socket.end(Fault { code: 1001, reason: "AZ_LEAVE" });
        } else if socket.leaving.is_none() && !self.is_shown(socket) {
            // Many pages hear this at the same moment, so each gets a time of its own to come back.
            let mut random = [0u8; 4];
            let _ = OsRng.fill(&mut random);
            let spread = (self.sockets.len() as u64 * 4).clamp(500, 30_000);
            let retry = u64::from(u32::from_le_bytes(random)) % spread;
            socket.mux.tell(Kind::Leave, &json!({ "why": "deploy", "grace_ms": times.grace.as_millis() as u64, "retry_ms": retry }));
            socket.leaving = Some(now + times.grace);
        } else if socket.mux.is_empty() && now - socket.busy >= times.idle {
            socket.end(Fault { code: 4408, reason: "AZ_IDLE" });
        }
        if socket.ending.is_none() {
            self.tick_streams(socket, now);
        }
        self.turn(id, socket)
    }

    /// What the address of a socket has, when it is one of those that fill a site. The part of a site is a soft one: four addresses can fill it,
    /// and the pages of everybody else are not the ones that pay for that.
    fn fills(&self, socket: &Socket) -> Option<Use> {
        let near = socket.parts.iter().find(|part| matches!(part, Part::From(Who::Address(_))));
        let used = near.map_or_else(|| Use { bytes: usize::MAX, sockets: 1 }, |part| self.core.shares.of(part));
        (used.bytes > self.core.most.held / 64).then_some(used)
    }

    /// Whether a socket gets no statement now: its address or its network has its part of the memory, the proxy all of it, or the site its part
    /// and this address much of that.
    fn is_full(&self, socket: &Socket) -> bool {
        let has_part = |part: &Part| self.core.shares.of(part).bytes >= self.core.share(part) && (!matches!(part, Part::Site(_)) || self.fills(socket).is_some());
        socket.parts.iter().any(has_part) || self.core.held.load(Ordering::Relaxed) >= self.core.most.held
    }

    /// Whether a part that this socket belongs to is over its share, and this socket has at least as much of it as the others of that part on
    /// average (for a site: as the others of its address). Each that ends gives its bytes back at once, so no more of them end than have to, and
    /// none of another address or site.
    fn holds_too_much(&self, socket: &Socket) -> bool {
        let heavy = |used: Use| socket.held >= used.bytes / used.sockets.max(1);
        let over = |part: &Part| {
            let used = self.core.shares.of(part);
            used.bytes > self.core.share(part) && if matches!(part, Part::Site(_)) { self.fills(socket).is_some_and(heavy) } else { heavy(used) }
        };
        let all = Use { bytes: self.core.held.load(Ordering::Relaxed), sockets: self.core.sockets.load(Ordering::SeqCst) };
        socket.parts.iter().any(over) || (all.bytes > self.core.most.held && heavy(all))
    }

    /// Whether the version that the page came from is one that visitors are shown.
    fn is_shown(&self, socket: &Socket) -> bool {
        let live = socket.shared.get().map(|site| site.root);
        if socket.is.root == live {
            return true;
        }
        let picture = socket.shared.picture();
        let in_split = picture.split.as_ref().is_some_and(|split| [split.new.root, split.old.root].contains(&socket.is.root.unwrap_or_default()));
        in_split || picture.previews.iter().any(|preview| Some(preview.site.root) == socket.is.root)
    }

    fn tick_streams(&mut self, socket: &mut Socket, now: Instant) {
        let times = self.core.most.times;
        let stuck: BTreeMap<u32, Instant> = socket.mux.stuck().map(|id| (id, socket.stuck.get(&id).copied().unwrap_or(now))).collect();
        socket.stuck = stuck;
        // A stream whose last bytes wait for the page has no source any more, so it is found here and not below.
        let mut late: Vec<u32> = socket.stuck.iter().filter(|(_, since)| now - **since >= times.stall * 2).map(|(id, _)| *id).collect();
        let (mut over, mut gone, mut denied) = (Vec::new(), Vec::new(), Vec::new());
        let may = |targets: &[Target], name: &str| plan::find(targets, Named::Name(name), &socket.is.visitor).is_some();
        for (id, stream) in &mut socket.streams {
            let is_late = match &mut stream.body {
                Body::Call { running, .. } | Body::Mail { running, .. } => now - stream.since >= if running.is_some() { times.work + times.input } else { times.input },
                Body::Connecting { .. } => now - stream.since >= times.connect * 4,
                Body::Tcp(far) => {
                    if !may(&socket.is.plan.tcp, &far.name) {
                        denied.push(*id);
                    }
                    now - far.moved >= times.quiet || now - far.began >= times.life
                }
                Body::Udp(far) => {
                    far.sent_now = 0;
                    if !may(&socket.is.plan.udp, &far.name) {
                        denied.push(*id);
                    }
                    now - far.moved >= times.quiet || now - far.began >= times.life
                }
                Body::Sql { session, transaction, progress, .. } => {
                    // The page is silent from its last command on, or from the last byte of the answer when that took longer.
                    if progress.0 != session.progress() || session.is_waited_for() || socket.mux.waiting(*id) > 0 {
                        *progress = (session.progress(), now);
                    }
                    // Whatever the page sends meanwhile: its rows are free again now, or when the statement that runs has ended, which has a time of
                    // its own. The program is told, and the connection ends, because its next statement would be saved by itself.
                    if transaction.as_ref().is_some_and(|held| held.is_late()) {
                        gone.push(transaction.take());
                        socket.mux.send(*id, session.broke(&RelayError::Timeout("the transaction took too long and nothing was saved".to_string())));
                        socket.mux.close(*id, None);
                        over.push(*id);
                    }
                    let quiet = now - progress.1;
                    let most = if transaction.is_some() {
                        Duration::MAX
                    } else if session.is_new() {
                        times.login
                    } else if progress.0.1 {
                        // A command that began and does not end.
                        times.input
                    } else {
                        times.quiet
                    };
                    quiet >= most && !over.contains(id)
                }
            };
            if is_late {
                late.push(*id);
            }
        }
        for id in denied {
            self.refuse(socket, id, "reach", &Refusal::new("AZ_DENIED", "this site does not allow it to this page any more"));
            self.remove(socket, id);
        }
        for id in over {
            self.remove(socket, id);
        }
        for transaction in gone {
            self.let_go(&socket.is.site.name, transaction);
        }
        for id in late {
            self.refuse(socket, id, "time", &Refusal::new("AZ_TIMEOUT", "it took too long"));
            self.remove(socket, id);
        }
    }
}

#[cfg(test)]
#[path = "hand_test.rs"]
mod tests;
