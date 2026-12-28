//! A thread that holds connections: it waits for all of them at once, answers from memory what is there, and hands every other request to a
//! thread that may wait for a disk or an app.

use std::{
    io::{self, IoSlice, Read, Write},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

use azlin_contain::Wall;

use super::{
    poll::{For, Poll},
    Desk,
};
use crate::{
    h2::{self, hpack, out::MOST_PARTS, pipe::Pipe},
    http,
    kept::serve::{Batch, Seat},
    numbers,
    server::{response_seconds, Lane, Line, Wire},
    tls::{self, Came, Left},
};

/// The bytes that are read at once.
const READ_BYTES: usize = 16 * 1024;
/// The requests of one connection that are answered in a row while others wait, and the bytes that are sent in a row.
const MOST_IN_A_ROW: usize = 16;
/// The reads of one connection in a row: a head may come byte by byte with nothing in between that is one.
const MOST_READS_IN_A_ROW: usize = 32;
/// How often a client may send what is no text before its request is whole. It ends then: no client that asks for something does that.
const MOST_WITHOUT_TEXT: u32 = 16;
const MOST_BYTES_IN_A_ROW: usize = 1024 * 1024;
/// The requests of one connection of HTTP/2 that have a thread at the same moment; the others wait in the connection. A browser asks for all
/// pictures of a page at once, and an app that takes one after the other lets a few wait and refuses the rest.
const MOST_THREADS: usize = 8;
/// The requests that one connection carries at most.
const MOST_REQUESTS: usize = 100_000;
/// The time between two looks for connections that wait too long.
const SWEEP: Duration = Duration::from_millis(250);
/// What is read and thrown away after the last answer, so that closing does not break it off, and for how long.
const DRAIN_BYTES: usize = 64 * 1024;
const DRAIN: Duration = Duration::from_secs(1);

/// An answer that did not go out whole.
struct Sending {
    head: Vec<u8>,
    at: usize,
    body: Option<Arc<[u8]>>,
    body_at: usize,
    keep: bool,
}

enum State {
    /// The next request, or the rest of its head, has not come.
    Reading,
    Sending(Sending),
    /// Many requests at once, over HTTP/2.
    Two(Box<Two>),
    /// Everything is said; the other side has so many bytes and so much time to end.
    Ending(usize),
}

/// A connection of HTTP/2.
struct Two {
    talk: h2::Connection,
    /// Whether the TLS layer holds bytes for a client that does not take them.
    sealed: Sealed,
    /// The bytes of answers that were made when the client began to have less room than there was to say, and when that was.
    made: (u64, Instant),
    /// Since when no request is on.
    idle: Option<Instant>,
    /// The requests that need a thread and have none yet.
    waiting: Vec<h2::Asked>,
}

struct Conn {
    line: Line,
    state: State,
    /// What the set waits for on its behalf.
    waits: For,
    /// When it is given up.
    until: Instant,
    /// When something moved last.
    moved: Instant,
    /// The bytes of `line.rest` that hold no end of a head: they are not looked at again.
    seen: usize,
    /// Whether somebody vouches for the certificate that it was shown.
    hsts: bool,
    /// It is in [`Worker::again`], once.
    again: bool,
    /// The reads since the last whole request that gave no text.
    empty: u32,
    /// Tells it from another connection that had its key before.
    serial: u64,
}

/// How far a connection is after its turn.
enum Turn {
    /// It waits for this.
    Waits(For),
    /// It has more to do at once, after the others.
    Again,
    /// A thread takes it.
    Handed,
    Gone,
}

pub(super) struct Worker {
    poll: Poll,
    desk: Arc<Desk<Line>>,
    lane: Arc<Lane>,
    held: Vec<Option<Box<Conn>>>,
    free: Vec<usize>,
    again: Vec<u64>,
    seat: Seat,
    batch: Batch,
    buffer: Vec<u8>,
    out: Vec<u8>,
    now: u64,
    serial: u64,
    /// A panic over the bytes of one visitor closes his connection, and the others of this thread stay.
    wall: Wall,
    /// Which of the workers it is: each adds to counters of its own ([`crate::numbers::lane`]).
    number: usize,
}

impl Worker {
    pub fn new(poll: Poll, desk: Arc<Desk<Line>>, lane: Arc<Lane>, number: usize) -> Worker {
        Worker { wall: Wall::new(), number, poll, desk, lane, held: Vec::new(), free: Vec::new(), again: Vec::new(), seat: Seat::default(), batch: Batch::default(), buffer: vec![0; READ_BYTES], out: Vec::with_capacity(READ_BYTES * 2), now: 0, serial: 0 }
    }

    pub fn run(&mut self, stop: &AtomicBool) {
        let (mut ready, mut swept) = (Vec::new(), Instant::now());
        while !stop.load(Ordering::SeqCst) {
            let wait = if self.again.is_empty() { SWEEP } else { Duration::ZERO };
            let rang = self.poll.wait(wait, &mut ready).unwrap_or_else(|_| {
                std::thread::sleep(Duration::from_millis(10));
                false
            });
            self.now = self.lane.now();
            // One turn for each in a round: a connection that has more to do is mostly also one of the ready ones.
            let (again, now) = (std::mem::take(&mut self.again), std::mem::take(&mut ready));
            for key in &now {
                if !self.waits_for_its_turn(*key) {
                    self.turn(*key);
                }
            }
            for key in again {
                if let Some(conn) = usize::try_from(key).ok().and_then(|at| self.held.get_mut(at)).and_then(Option::as_mut).filter(|conn| conn.again) {
                    conn.again = false;
                    self.turn(key);
                }
            }
            ready = now;
            if rang {
                for line in self.desk.take() {
                    self.sit(line);
                }
                for (key, serial) in self.desk.take_pokes() {
                    // One that has more to do comes to its turn in the next round.
                    if usize::try_from(key).ok().and_then(|at| self.held.get(at)).and_then(Option::as_ref).is_some_and(|conn| conn.serial == serial && !conn.again) {
                        self.turn(key);
                    }
                }
            }
            if swept.elapsed() >= SWEEP {
                swept = Instant::now();
                self.sweep(swept);
                self.batch.flush();
            }
        }
        self.batch.flush();
    }

    fn waits_for_its_turn(&self, key: u64) -> bool {
        usize::try_from(key).ok().and_then(|at| self.held.get(at)).and_then(Option::as_ref).is_some_and(|conn| conn.again)
    }

    /// Takes a connection in. Its next request may be there already.
    fn sit(&mut self, line: Line) {
        let Some(socket) = line.socket().filter(|socket| socket.set_nonblocking(true).is_ok()) else { return self.desk.gone() };
        let at = self.free.pop().unwrap_or(self.held.len());
        let key = at as u64;
        if self.poll.add(socket, key, For::Reading).is_err() {
            self.free.push(at);
            return self.desk.gone();
        }
        let now = Instant::now();
        self.serial += 1;
        let state = match &line.wire {
            Wire::Tls(stream) if tls::is_h2(stream) => State::Two(Box::new(Two { talk: h2::Connection::new(self.lane.limits().header_bytes), sealed: Sealed::Nothing, made: (0, now), idle: Some(now), waiting: Vec::new() })),
            _ => State::Reading,
        };
        // What came behind the request that a thread has answered is the start of the next one: its time runs.
        let wait = self.lane.wait(if line.rest.is_empty() { line.served } else { 0 });
        let conn = Box::new(Conn { until: now + wait, hsts: self.lane.vouched(line.server_name.as_deref()), line, state, waits: For::Reading, moved: now, seen: 0, again: false, empty: 0, serial: self.serial });
        if at == self.held.len() {
            self.held.push(Some(conn));
        } else {
            self.held[at] = Some(conn);
        }
        self.turn(key);
    }

    /// Gives a connection its turn.
    fn turn(&mut self, key: u64) {
        let Ok(at) = usize::try_from(key) else { return };
        let Some(mut conn) = self.held.get_mut(at).and_then(Option::take) else { return };
        let wall = self.wall.clone();
        let turn = match wall.hold(|| self.go_on(&mut conn, key)) {
            Ok(turn) => turn.unwrap_or(Turn::Gone),
            Err(fault) => {
                crate::fault::say(&"one connection", &fault);
                // It may have been taken out while the panic came.
                self.buffer = vec![0; READ_BYTES];
                self.seat = Seat::default();
                Turn::Gone
            }
        };
        match turn {
            Turn::Waits(what) => {
                if conn.waits != what {
                    if conn.line.socket().is_none_or(|socket| self.poll.change(socket, key, what).is_err()) {
                        return self.gone(at);
                    }
                    conn.waits = what;
                }
                self.held[at] = Some(conn);
            }
            Turn::Again => {
                if !std::mem::replace(&mut conn.again, true) {
                    self.again.push(key);
                }
                self.held[at] = Some(conn);
            }
            Turn::Handed => {
                if let Some(socket) = conn.line.socket() {
                    self.poll.remove(socket);
                }
                self.gone(at);
                self.lane.hand_over(conn.line);
            }
            Turn::Gone => self.gone(at),
        }
    }

    fn gone(&mut self, at: usize) {
        self.held[at] = None;
        self.free.push(at);
        self.desk.gone();
    }

    fn go_on(&mut self, conn: &mut Conn, key: u64) -> io::Result<Turn> {
        if let State::Two(two) = &mut conn.state {
            let turn = self.go_on_two((&mut conn.line, &mut conn.empty), two, (key, conn.serial), conn.hsts)?;
            if let Some(turn) = turn {
                return Ok(turn);
            }
            self.answered(conn, false)?;
        }
        let (mut budget, mut reads) = (MOST_IN_A_ROW, MOST_READS_IN_A_ROW);
        // After a read that left nothing the set says when more has come: to ask the socket costs as much as an answer.
        let mut left_there = Left::Perhaps;
        loop {
            match &mut conn.state {
                State::Sending(sending) => {
                    let (done, sent) = send(&mut conn.line.wire, sending)?;
                    if sent > 0 {
                        conn.moved = Instant::now();
                    }
                    match done {
                        Sent::Blocked => return Ok(Turn::Waits(For::Writing)),
                        Sent::Enough => return Ok(Turn::Again),
                        Sent::All => {
                            let keep = sending.keep;
                            self.answered(conn, keep)?;
                        }
                    }
                }
                State::Ending(_) | State::Reading if reads == 0 => return Ok(Turn::Again),
                // It is handled above, and ends in `Ending`.
                State::Two(_) => return Ok(Turn::Gone),
                State::Ending(left) => {
                    reads -= 1;
                    let mut buffer = std::mem::take(&mut self.buffer);
                    let read = read_now(&mut conn.line.wire, &mut buffer);
                    self.buffer = buffer;
                    match read {
                        Ok(Came::Text(count, _)) if count < *left => *left -= count,
                        Ok(Came::Nothing) => return Ok(Turn::Waits(For::Reading)),
                        _ => return Ok(Turn::Gone),
                    }
                }
                State::Reading => {
                    if budget == 0 {
                        return Ok(Turn::Again);
                    }
                    if !conn.line.rest.is_empty() {
                        // What came with the request before, or with a part of this one.
                        let rest = std::mem::take(&mut conn.line.rest);
                        let (used, handed) = self.answer(conn, &rest, &mut budget)?;
                        conn.line.rest = if used == 0 { rest } else { rest[used..].to_vec() };
                        if used > 0 && !conn.line.rest.is_empty() && matches!(conn.state, State::Reading) {
                            // The start of the next head: its time begins, and it is shorter than the one of a connection that says nothing.
                            conn.until = Instant::now() + self.lane.wait(0);
                        }
                        if handed {
                            return Ok(Turn::Handed);
                        }
                        if used > 0 {
                            continue;
                        }
                    }
                    if left_there == Left::Nothing {
                        return Ok(Turn::Waits(For::Reading));
                    }
                    let mut buffer = std::mem::take(&mut self.buffer);
                    let read = read_now(&mut conn.line.wire, &mut buffer);
                    reads -= 1;
                    let result = match read {
                        Ok(Came::End) => Ok(Some(Turn::Gone)),
                        Ok(Came::Text(count, left)) => {
                            left_there = left;
                            conn.moved = Instant::now();
                            self.came(conn, &buffer[..count], &mut budget)
                        }
                        Ok(Came::Nothing) => Ok(Some(Turn::Waits(For::Reading))),
                        Ok(Came::NoText) => {
                            conn.empty += 1;
                            Ok(Some(if conn.empty > MOST_WITHOUT_TEXT { Turn::Gone } else { Turn::Again }))
                        }
                        Err(error) => Err(error),
                    };
                    self.buffer = buffer;
                    if let Some(turn) = result? {
                        return Ok(turn);
                    }
                }
            }
        }
    }

    /// Goes on with a connection of HTTP/2. `None` when it is over and everything is sent.
    fn go_on_two(&mut self, (line, empty): (&mut Line, &mut u32), two: &mut Two, name: (u64, u64), hsts: bool) -> io::Result<Option<Turn>> {
        let (mut sent_now, mut left_there) = (0, Left::Perhaps);
        for _ in 0..MOST_IN_A_ROW {
            // What can be said is said, as far as the client and the socket have room.
            loop {
                two.sealed = flush(&mut line.wire)?;
                if two.sealed == Sealed::Some {
                    break;
                }
                if sent_now >= MOST_BYTES_IN_A_ROW {
                    return Ok(Some(Turn::Again));
                }
                self.give_threads(line, two, name);
                // Topped up before each write: the end of a piece goes out with the next one, and every record but the last is full.
                two.talk.fill();
                let is_idle = two.talk.is_idle();
                let out = two.talk.out();
                if out.is_empty() {
                    if is_idle {
                        out.rest();
                    }
                    break;
                }
                let mut parts = [IoSlice::new(&[]); MOST_PARTS];
                let count = out.parts(&mut parts);
                let taken = seal(&mut line.wire, &parts[..count])?;
                if taken == 0 {
                    // It holds nothing and takes nothing: to ask it again would never end.
                    return Err(io::ErrorKind::WriteZero.into());
                }
                out.sent(taken);
                sent_now += taken;
            }
            let blocked = two.sealed == Sealed::Some;
            if two.talk.is_over() && !blocked {
                return Ok(None);
            }
            let now = Instant::now();
            two.idle = if two.talk.is_idle() { two.idle.or(Some(now)) } else { None };
            if !two.talk.wants_input() {
                return Ok(Some(Turn::Waits(For::Writing)));
            }
            if left_there == Left::Nothing {
                return Ok(Some(Turn::Waits(if blocked { For::Both } else { For::Reading })));
            }
            let mut buffer = std::mem::take(&mut self.buffer);
            let read = read_now(&mut line.wire, &mut buffer);
            let asked = match read {
                Ok(Came::Text(count, left)) => {
                    left_there = left;
                    // The frames that carry nothing are counted by the connection itself.
                    *empty = 0;
                    Ok(two.talk.feed(&buffer[..count]))
                }
                Ok(Came::End) => Err(Turn::Gone),
                Ok(Came::Nothing) => Err(Turn::Waits(if blocked { For::Both } else { For::Reading })),
                Ok(Came::NoText) => {
                    *empty += 1;
                    Err(if *empty > MOST_WITHOUT_TEXT { Turn::Gone } else { Turn::Again })
                }
                Err(error) => {
                    self.buffer = buffer;
                    return Err(error);
                }
            };
            self.buffer = buffer;
            match asked {
                Ok(asked) => {
                    if !asked.is_empty() {
                        two.idle = None;
                    }
                    for asked in asked {
                        self.answer_two(line, two, asked, hsts);
                    }
                }
                Err(turn) => return Ok(Some(turn)),
            }
        }
        Ok(Some(Turn::Again))
    }

    /// Answers one request of HTTP/2 from memory, or has a thread do it.
    fn answer_two(&mut self, line: &mut Line, two: &mut Two, asked: h2::Asked, hsts: bool) {
        line.served += 1;
        if line.served >= MOST_REQUESTS {
            two.talk.close();
        }
        let began = Instant::now();
        self.out.clear();
        let head = asked.head.strip_suffix(b"\r\n\r\n").unwrap_or(&asked.head);
        if !asked.body {
            if let Some(given) = self.seat.give_in_blocks(self.lane.sites(), head, line.address(), line.server_name.as_deref(), hsts, self.now, &mut self.out) {
                two.talk.answer(asked.stream, &self.out, given.body);
                self.batch.count(&given, began.elapsed());
                numbers::of_memory(self.number, &given, line.address(), began.elapsed());
                return;
            }
        }
        two.waiting.push(asked);
    }

    /// Gives the requests that wait a thread, the urgent ones first, as long as their connection has fewer than it may.
    fn give_threads(&mut self, line: &Line, two: &mut Two, name: (u64, u64)) {
        if two.waiting.is_empty() {
            return;
        }
        // The client may have given some of them up.
        two.waiting.retain(|asked| two.talk.urgency(asked.stream).is_some());
        while two.talk.threads() < MOST_THREADS {
            let Some(at) = (0..two.waiting.len()).min_by_key(|at| (two.talk.urgency(two.waiting[*at].stream), two.waiting[*at].stream)) else { return };
            let asked = two.waiting.swap_remove(at);
            self.give_thread(line, two, asked, name);
        }
    }

    fn give_thread(&mut self, line: &Line, two: &mut Two, asked: h2::Asked, (key, serial): (u64, u64)) {
        let head_only = asked.head.starts_with(b"HEAD ");
        let desk = Arc::clone(&self.desk);
        let made = self.lane.hand_over_one(line, |place| Pipe::new(asked.head, asked.body, Box::new(move || desk.poke(key, serial)), Box::new(place)));
        if let Some(pipe) = made {
            two.talk.answer_by(asked.stream, pipe, head_only);
        } else {
            self.out.clear();
            let text: Arc<[u8]> = Arc::from(self.lane.limits().requests_sentence().into_bytes());
            hpack::status(&mut self.out, 503);
            for (name, value) in [("content-type", "text/plain; charset=utf-8"), ("cache-control", "no-store"), ("retry-after", "1"), ("content-length", &text.len().to_string())] {
                hpack::field(&mut self.out, name, value.as_bytes());
            }
            two.talk.answer(asked.stream, &self.out, Some(&text).filter(|_| !head_only));
        }
    }

    /// Bytes of a client came. `None` when the connection goes on at once.
    fn came(&mut self, conn: &mut Conn, bytes: &[u8], budget: &mut usize) -> io::Result<Option<Turn>> {
        #[cfg(test)]
        assert!(!bytes.starts_with(tests::FAULT), "a fault for the test");
        if !conn.line.rest.is_empty() {
            conn.line.rest.extend_from_slice(bytes);
            return Ok(None);
        }
        let (used, handed) = self.answer(conn, bytes, budget)?;
        if used < bytes.len() {
            if matches!(conn.state, State::Reading) {
                // The first part of a head: its time begins.
                conn.until = Instant::now() + Duration::from_secs(self.lane.limits().read_seconds);
            }
            conn.line.rest = bytes[used..].to_vec();
        }
        Ok(handed.then_some(Turn::Handed))
    }

    /// Answers the requests that are whole in `bytes`, as far as the memory can. Returns how many bytes were used, and whether a thread has to
    /// go on with the rest.
    fn answer(&mut self, conn: &mut Conn, bytes: &[u8], budget: &mut usize) -> io::Result<(usize, bool)> {
        let mut used = 0;
        while *budget > 0 && matches!(conn.state, State::Reading) {
            let left = &bytes[used..];
            let Some((end, after)) = http::head_end_from(left, std::mem::take(&mut conn.seen).saturating_sub(3)) else {
                conn.seen = left.len();
                // A head that is too long, or no request at all: the thread says what is wrong with it.
                return Ok((used, left.len() > self.lane.limits().header_bytes));
            };
            if end > self.lane.limits().header_bytes {
                return Ok((used, true));
            }
            let began = Instant::now();
            self.out.clear();
            let may_keep = conn.line.served + 1 < MOST_REQUESTS;
            let Some(given) = self.seat.give(self.lane.sites(), &left[..end], conn.line.address(), conn.line.server_name.as_deref(), self.lane.is_tls(), conn.hsts, self.now, may_keep, &mut self.out) else {
                return Ok((used, true));
            };
            used += after;
            *budget -= 1;
            conn.empty = 0;
            let (keep, body) = (given.keep, given.body);
            let len = body.map_or(0, |body| body.len());
            // The first try sends from the buffer of the thread and from the page itself; what is left is held by the connection.
            let mut first = First { head: &self.out, body: body.map_or(&[][..], |body| body), sent: 0 };
            let done = first.send(&mut conn.line.wire)?;
            let sent = first.sent;
            self.batch.count(&given, began.elapsed());
            numbers::of_memory(self.number, &given, conn.line.address(), began.elapsed());
            conn.moved = began;
            if done {
                self.answered(conn, keep)?;
            } else {
                let at = sent.min(self.out.len());
                conn.until = began + Duration::from_secs(response_seconds(self.lane.limits().write_seconds, len as u64));
                conn.state = State::Sending(Sending { head: self.out[at..].to_vec(), at: 0, body: body.map(Arc::clone), body_at: sent - at, keep });
            }
        }
        Ok((used, false))
    }

    /// An answer is out: the connection waits for the next request, or ends.
    fn answered(&self, conn: &mut Conn, keep: bool) -> io::Result<()> {
        conn.line.served += 1;
        let now = Instant::now();
        if keep {
            conn.state = State::Reading;
            // What came while the answer went out is the start of a head.
            conn.until = now + self.lane.wait(if conn.line.rest.is_empty() { conn.line.served } else { 0 });
            return Ok(());
        }
        if let Wire::Tls(stream) = &mut conn.line.wire {
            stream.say_goodbye();
            // The buffer of the socket has room for thirty bytes, or the client is one that does not read.
            stream.send_now()?;
        }
        conn.line.socket().map_or(Ok(()), |socket| socket.shutdown(std::net::Shutdown::Write))?;
        conn.state = State::Ending(DRAIN_BYTES);
        conn.until = now + DRAIN;
        Ok(())
    }

    /// Closes the connections whose time is over, and the ones that take nothing of their answer.
    fn sweep(&mut self, now: Instant) {
        let still = Duration::from_secs(self.lane.limits().write_seconds);
        // When most places are taken, a connection that only waits is given up earlier.
        let patience = self.lane.patience();
        for at in 0..self.held.len() {
            let Some(conn) = &mut self.held[at] else { continue };
            let over = match &mut conn.state {
                State::Two(two) => {
                    if two.sealed == Sealed::Nothing && !two.talk.is_stuck() {
                        two.made = (two.talk.made(), now);
                    }
                    if two.idle.is_some_and(|since| now.duration_since(since) >= patience.min(self.lane.wait(conn.line.served))) {
                        // The client hears that no further request is taken, so it sends none that is lost.
                        two.talk.close();
                        if !std::mem::replace(&mut conn.again, true) {
                            self.again.push(at as u64);
                        }
                    }
                    // Answers that wait for a client that takes nothing, or next to nothing: 16 KiB a second are asked of it.
                    let taken = two.talk.made().saturating_sub(two.made.0);
                    now.duration_since(two.made.1) >= Duration::from_secs(response_seconds(self.lane.limits().write_seconds, taken.saturating_mul(4)))
                }
                State::Reading if conn.line.rest.is_empty() => now >= conn.until || (conn.line.served > 0 && now.duration_since(conn.moved) >= patience),
                State::Sending(_) => now >= conn.until || now.duration_since(conn.moved) >= still,
                _ => now >= conn.until,
            };
            if over {
                self.gone(at);
            }
        }
        while self.held.last().is_some_and(Option::is_none) {
            self.held.pop();
        }
        self.free.retain(|at| *at < self.held.len());
        if self.held.capacity() > 1_024 && self.held.capacity() / 4 > self.held.len() {
            self.held.shrink_to(self.held.len() * 2);
        }
    }
}

/// Reads what is there without waiting.
fn read_now(wire: &mut Wire, buffer: &mut [u8]) -> io::Result<Came> {
    match wire {
        Wire::Pipe(_) => Err(io::ErrorKind::Unsupported.into()),
        Wire::Plain(stream) => loop {
            match stream.read(buffer) {
                Ok(0) => return Ok(Came::End),
                Ok(count) => return Ok(Came::Text(count, if count < buffer.len() { Left::Nothing } else { Left::Perhaps })),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Ok(Came::Nothing),
                Err(error) => return Err(error),
            }
        },
        Wire::Tls(stream) => {
            let read = stream.read_now(buffer);
            // The TLS layer may have an answer of its own (a change of the keys): it goes out with the next page, or now.
            if !matches!(read, Ok(Came::Text(..))) {
                stream.send_now()?;
            }
            read
        }
    }
}

/// What the TLS layer holds after everything was sent that the socket took.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
enum Sealed {
    Nothing,
    Some,
}

/// Sends what the TLS layer holds.
fn flush(wire: &mut Wire) -> io::Result<Sealed> {
    match wire {
        Wire::Tls(stream) => Ok(if stream.send_now()? { Sealed::Nothing } else { Sealed::Some }),
        // HTTP/2 is spoken over TLS only.
        Wire::Plain(_) | Wire::Pipe(_) => Err(io::ErrorKind::Unsupported.into()),
    }
}

/// Hands as much of `parts` to the TLS layer as makes one write, and says how much that was.
fn seal(wire: &mut Wire, parts: &[IoSlice<'_>]) -> io::Result<usize> {
    match wire {
        Wire::Tls(stream) => stream.take(parts),
        Wire::Plain(_) | Wire::Pipe(_) => Err(io::ErrorKind::Unsupported.into()),
    }
}

enum Sent {
    All,
    Blocked,
    /// More would go, and others wait.
    Enough,
}

/// The first try to send an answer, from buffers that belong to somebody else.
struct First<'a> {
    head: &'a [u8],
    body: &'a [u8],
    /// The bytes of both that are sent, or held by the TLS layer.
    sent: usize,
}

impl First<'_> {
    fn parts(&self) -> [IoSlice<'_>; 2] {
        let at = self.sent.min(self.head.len());
        [IoSlice::new(&self.head[at..]), IoSlice::new(&self.body[self.sent - at..])]
    }

    /// Returns whether everything went out.
    fn send(&mut self, wire: &mut Wire) -> io::Result<bool> {
        let all = self.head.len() + self.body.len();
        loop {
            match wire {
                Wire::Pipe(_) => return Err(io::ErrorKind::Unsupported.into()),
                Wire::Plain(stream) => {
                    if self.sent == all {
                        return Ok(true);
                    }
                    match stream.write_vectored(&self.parts()) {
                        Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                        Ok(count) => self.sent += count,
                        Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                        Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Ok(false),
                        Err(error) => return Err(error),
                    }
                }
                Wire::Tls(stream) => {
                    if self.sent < all {
                        self.sent += stream.take(&self.parts())?;
                    }
                    if !stream.send_now()? {
                        return Ok(false);
                    }
                    if self.sent == all {
                        return Ok(true);
                    }
                }
            }
            if self.sent >= MOST_BYTES_IN_A_ROW {
                return Ok(false);
            }
        }
    }
}

/// Goes on with an answer that did not go out whole. Returns how it stands and how many bytes went on their way.
fn send(wire: &mut Wire, sending: &mut Sending) -> io::Result<(Sent, usize)> {
    let empty: &[u8] = &[];
    let body = sending.body.as_deref().unwrap_or(empty);
    let mut first = First { head: &sending.head[sending.at..], body: &body[sending.body_at..], sent: 0 };
    let done = first.send(wire)?;
    let sent = first.sent;
    let of_head = sent.min(sending.head.len() - sending.at);
    sending.at += of_head;
    sending.body_at += sent - of_head;
    Ok((if done { Sent::All } else if sent >= MOST_BYTES_IN_A_ROW { Sent::Enough } else { Sent::Blocked }, sent))
}

#[cfg(test)]
#[path = "worker_test.rs"]
mod tests;
