//! A request of HTTP/2 that a thread answers: the thread reads and writes HTTP/1.1 as on a socket, and the connection takes what it wrote apart
//! into frames. Neither side waits for the other longer than its time, and neither holds more than a few hundred kilobytes.

use std::{
    io,
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use super::hpack;

/// An answer waits for the connection from this many bytes on: a request holds at most twice as many.
const MOST_WAITING: usize = 64 * 1024;
/// The bytes of a body that were read are let go of in pieces of this size.
const READ_PIECE: usize = 64 * 1024;
/// The most bytes of the head of an answer.
const MOST_HEAD: usize = 64 * 1024;

#[derive(Default)]
struct State {
    /// From the client to the thread.
    input: Vec<u8>,
    input_at: usize,
    input_over: bool,
    /// The bytes of the body itself that the thread took since [`Pipe::take_read`]; the head and the marks of chunks do not count.
    read: u32,
    /// How many of the bytes in `input` are no body.
    marks: usize,
    /// From the thread to the client.
    output: Vec<u8>,
    output_over: bool,
    /// The thread ended in the middle of its answer: what there is of it is no whole one.
    broken: bool,
    /// The connection found too little to go on with: it has to hear of the next byte.
    hungry: bool,
    /// The client is gone, or gave the request up.
    given_up: bool,
}

/// Both sides of a request.
pub struct Pipe {
    state: Mutex<State>,
    changed: Condvar,
    /// Called when the connection has something to take, outside the lock.
    wake: Box<dyn Fn() + Send + Sync>,
    /// Whatever the request holds on to for as long as anything of it is in memory: the place of its thread.
    holds: Mutex<Option<Box<dyn Send + Sync>>>,
}

impl std::fmt::Debug for Pipe {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Pipe")
    }
}

impl Pipe {
    /// A pipe whose thread reads `head` first. `body` says whether a body follows. `holds` is let go of when both sides are done with it ([`Pipe::is_over`]).
    #[must_use]
    pub fn new(head: Vec<u8>, body: bool, wake: Box<dyn Fn() + Send + Sync>, holds: Box<dyn Send + Sync>) -> Arc<Pipe> {
        Arc::new(Pipe { state: Mutex::new(State { marks: head.len(), input: head, input_over: !body, ..State::default() }), changed: Condvar::new(), wake, holds: Mutex::new(Some(holds)) })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Bytes of the body came. In `chunks` when the request did not say how long it is.
    pub(super) fn body(&self, bytes: &[u8], chunks: bool) {
        if bytes.is_empty() {
            return;
        }
        let mut state = self.lock();
        if state.given_up {
            return;
        }
        if chunks {
            let size = format!("{:x}\r\n", bytes.len());
            state.marks += size.len() + 2;
            state.input.extend_from_slice(size.as_bytes());
        }
        state.input.extend_from_slice(bytes);
        if chunks {
            state.input.extend_from_slice(b"\r\n");
        }
        drop(state);
        self.changed.notify_all();
    }

    pub(super) fn body_over(&self, chunks: bool) {
        let mut state = self.lock();
        if chunks {
            state.input.extend_from_slice(b"0\r\n\r\n");
            state.marks += 5;
        }
        state.input_over = true;
        drop(state);
        self.changed.notify_all();
    }

    /// The bytes of the body that the thread took since the last call.
    pub(super) fn take_read(&self) -> u32 {
        std::mem::take(&mut self.lock().read)
    }

    /// The client is gone: the thread hears of it at its next word.
    pub(super) fn give_up(&self) {
        let mut state = self.lock();
        state.given_up = true;
        state.input = Vec::new();
        state.input_at = 0;
        state.output = Vec::new();
        drop(state);
        self.changed.notify_all();
    }

    /// For a request that the connection is done with: whether the thread has said everything too. Then the place is free at once, and not when the
    /// thread comes to drop its end of the pipe: the connection gives the place to the next request in the same moment.
    pub(super) fn is_over(&self) -> bool {
        let over = self.lock().output_over;
        if over {
            drop(self.holds.lock().unwrap_or_else(PoisonError::into_inner).take());
        }
        over
    }

    pub(super) fn has_output(&self) -> bool {
        !self.lock().output.is_empty()
    }

    /// Reads as the thread does from a socket, at the latest until `deadline`.
    ///
    /// # Errors
    ///
    /// A timeout, or the end of a client that is gone.
    pub fn read_by(&self, buf: &mut [u8], deadline: Instant) -> io::Result<usize> {
        let mut state = self.lock();
        loop {
            if state.given_up {
                return Err(io::ErrorKind::ConnectionReset.into());
            }
            let left = state.input.len() - state.input_at;
            if left > 0 {
                let count = left.min(buf.len());
                buf[..count].copy_from_slice(&state.input[state.input_at..state.input_at + count]);
                state.input_at += count;
                let marks = state.marks.min(count);
                state.marks -= marks;
                state.read += u32::try_from(count - marks).unwrap_or(0);
                if state.input_at == state.input.len() {
                    state.input.clear();
                    state.input_at = 0;
                } else if state.input_at >= READ_PIECE {
                    // An app that is slower than its client: the body goes through and does not pile up.
                    let at = std::mem::take(&mut state.input_at);
                    state.input.drain(..at);
                }
                let tell = state.read > 0;
                drop(state);
                if tell {
                    (self.wake)();
                }
                return Ok(count);
            }
            if state.input_over {
                return Ok(0);
            }
            let Some(time) = deadline.checked_duration_since(Instant::now()).filter(|time| !time.is_zero()) else { return Err(io::ErrorKind::TimedOut.into()) };
            state = self.changed.wait_timeout(state, time).unwrap_or_else(PoisonError::into_inner).0;
        }
    }

    /// Writes as the thread does to a socket, and waits at most `wait` while the client takes nothing.
    ///
    /// # Errors
    ///
    /// A timeout, or the end of a client that is gone.
    pub fn write(&self, buf: &[u8], wait: Duration) -> io::Result<usize> {
        let deadline = Instant::now() + wait;
        let mut state = self.lock();
        while !state.given_up && state.output.len() >= MOST_WAITING {
            let Some(time) = deadline.checked_duration_since(Instant::now()).filter(|time| !time.is_zero()) else {
                // The rest of the answer is lost, whatever the thread says at its end.
                state.broken = true;
                return Err(io::ErrorKind::TimedOut.into());
            };
            state = self.changed.wait_timeout(state, time).unwrap_or_else(PoisonError::into_inner).0;
        }
        if state.given_up {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        let count = buf.len().min(MOST_WAITING);
        let tell = std::mem::take(&mut state.hungry) || state.output.is_empty();
        state.output.extend_from_slice(&buf[..count]);
        drop(state);
        if tell && count > 0 {
            (self.wake)();
        }
        Ok(count)
    }

    /// The thread has said everything.
    pub fn finish(&self) {
        self.end(false);
    }

    /// The thread is gone. An answer that it had not finished is no whole one, also when it does not say how long it would have been.
    pub fn break_off(&self) {
        self.end(true);
    }

    fn end(&self, broken: bool) {
        let mut state = self.lock();
        if !state.output_over {
            state.output_over = true;
            state.broken |= broken;
            drop(state);
            (self.wake)();
        }
    }
}

/// How the body of an answer of HTTP/1.1 ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ends {
    Length(u64),
    /// With the connection.
    Close,
    /// In chunks: the bytes that are left of this one, with the two that end it.
    Chunks(u64),
}

/// How far the answer of a thread is taken apart.
#[derive(Debug)]
pub struct Parsed {
    head_only: bool,
    ends: Option<Ends>,
}

/// The next part of an answer.
#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    Nothing,
    Head { block: Vec<u8>, ends: bool },
    Body { bytes: Vec<u8>, ends: bool },
    /// The thread ended in the middle of its answer, or wrote none.
    Broken,
}

impl Parsed {
    #[must_use]
    pub fn new(head_only: bool) -> Parsed {
        Parsed { head_only, ends: None }
    }

    /// The next part of what the thread wrote, with at most `room` bytes of a body.
    pub fn step(&mut self, pipe: &Pipe, room: usize) -> Step {
        let mut state = pipe.lock();
        let before = state.output.len();
        let step = match self.ends {
            None => self.head(&mut state),
            Some(ends) => self.body(&mut state, ends, room),
        };
        let less = state.output.len() < before;
        state.hungry = step == Step::Nothing;
        drop(state);
        if less {
            pipe.changed.notify_all();
        }
        step
    }

    fn head(&mut self, state: &mut State) -> Step {
        loop {
            let Some((end, after)) = crate::http::head_end(&state.output) else {
                return if state.output_over || state.output.len() > MOST_HEAD { Step::Broken } else { Step::Nothing };
            };
            let head: Vec<u8> = state.output.drain(..after).take(end).collect();
            let line = head.split(|byte| *byte == b'\n').next().unwrap_or(&[]);
            let status = std::str::from_utf8(line).ok().and_then(|line| line.split(' ').nth(1)).and_then(|status| status.trim().parse::<u16>().ok());
            let Some(status) = status.filter(|status| (100..=999).contains(status)) else { return Step::Broken };
            // "Go on" is nothing that a client of HTTP/2 waits for here.
            if status < 200 {
                continue;
            }
            let lines = &head[(line.len() + 1).min(head.len())..];
            let value = |name: &str| lines.split(|byte| *byte == b'\n').find_map(|line| {
                let (have, value) = line.split_at_checked(name.len())?;
                have.eq_ignore_ascii_case(name.as_bytes()).then_some(value.strip_prefix(b":")?.trim_ascii())
            });
            let ends = if value("Transfer-Encoding").is_some_and(|value| value.eq_ignore_ascii_case(b"chunked")) {
                Ends::Chunks(0)
            } else {
                match value("Content-Length") {
                    Some(length) => match std::str::from_utf8(length).ok().and_then(|text| text.parse().ok()) {
                        Some(length) => Ends::Length(length),
                        None => return Step::Broken,
                    },
                    None => Ends::Close,
                }
            };
            let nothing = self.head_only || matches!(status, 204 | 304) || ends == Ends::Length(0);
            self.ends = Some(ends);
            let mut block = Vec::with_capacity(lines.len() + 8);
            hpack::status(&mut block, status);
            block.extend_from_slice(&hpack::block_of(lines));
            return Step::Head { block, ends: nothing };
        }
    }

    fn body(&mut self, state: &mut State, ends: Ends, room: usize) -> Step {
        let there = state.output.len();
        match ends {
            Ends::Length(left) => {
                let count = there.min(room).min(usize::try_from(left).unwrap_or(usize::MAX));
                if count == 0 {
                    return if state.output_over && there == 0 { Step::Broken } else { Step::Nothing };
                }
                let left = left - count as u64;
                self.ends = Some(Ends::Length(left));
                Step::Body { bytes: state.output.drain(..count).collect(), ends: left == 0 }
            }
            Ends::Close => {
                let count = there.min(room);
                if state.broken && there == 0 {
                    return Step::Broken;
                }
                let over = state.output_over && !state.broken && count == there;
                if count == 0 && !over {
                    return Step::Nothing;
                }
                Step::Body { bytes: state.output.drain(..count).collect(), ends: over }
            }
            Ends::Chunks(left) => self.chunk(state, left, room),
        }
    }

    fn chunk(&mut self, state: &mut State, mut left: u64, room: usize) -> Step {
        loop {
            let cut = || if state.output_over { Step::Broken } else { Step::Nothing };
            if left > 2 {
                let count = state.output.len().min(room).min(usize::try_from(left - 2).unwrap_or(usize::MAX));
                if count == 0 {
                    return if state.output.is_empty() { cut() } else { Step::Nothing };
                }
                self.ends = Some(Ends::Chunks(left - count as u64));
                return Step::Body { bytes: state.output.drain(..count).collect(), ends: false };
            }
            // The line end behind the bytes of a chunk, then the size of the next one.
            let skip = usize::try_from(left).unwrap_or(0);
            let Some(line) = state.output.get(skip..) else { return cut() };
            let Some(end) = line.iter().position(|byte| *byte == b'\n') else {
                return if line.len() > 1_024 { Step::Broken } else { cut() };
            };
            let size = std::str::from_utf8(&line[..end]).ok().and_then(|line| u64::from_str_radix(line.split(';').next().unwrap_or("").trim(), 16).ok());
            let Some(size) = size.filter(|size| *size < u64::MAX - 2) else { return Step::Broken };
            state.output.drain(..skip + end + 1);
            if size == 0 {
                self.ends = Some(Ends::Length(0));
                return Step::Body { bytes: Vec::new(), ends: true };
            }
            left = size + 2;
            self.ends = Some(Ends::Chunks(left));
        }
    }
}

#[cfg(test)]
#[path = "pipe_test.rs"]
mod tests;
