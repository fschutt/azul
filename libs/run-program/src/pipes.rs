//! The outputs of a program are read, and its input is written, each on a thread of its own.

use std::{
    collections::VecDeque,
    io::{self, Read, Write},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc, Arc, Mutex, PoisonError,
    },
    time::{Duration, Instant},
};

use zeroize::Zeroizing;

use crate::{Cap, Heard, Keep, OverCap, Printed, Rest, Stream};

/// When a program printed last, in milliseconds since its start.
#[derive(Clone)]
pub struct LastWord {
    began: Instant,
    at: Arc<AtomicU64>,
}

impl LastWord {
    pub fn new() -> LastWord {
        LastWord { began: Instant::now(), at: Arc::new(AtomicU64::new(0)) }
    }

    fn now(&self) {
        self.at.store(u64::try_from(self.began.elapsed().as_millis()).unwrap_or(u64::MAX), Ordering::Relaxed);
    }

    pub fn since_start(&self) -> Duration {
        self.began.elapsed()
    }

    pub fn silence(&self) -> Duration {
        self.began.elapsed().saturating_sub(Duration::from_millis(self.at.load(Ordering::Relaxed)))
    }
}

struct Kept {
    cap: Cap,
    bytes: VecDeque<u8>,
    dropped: u64,
}

impl Kept {
    fn add(&mut self, piece: &[u8]) {
        match self.cap.keep {
            Keep::First => {
                let room = self.cap.bytes.saturating_sub(self.bytes.len()).min(piece.len());
                self.bytes.extend(&piece[..room]);
                self.dropped += (piece.len() - room) as u64;
            }
            Keep::Last => {
                self.bytes.extend(piece);
                let over = self.bytes.len().saturating_sub(self.cap.bytes);
                self.bytes.drain(..over);
                self.dropped += over as u64;
            }
        }
    }
}

/// The room for an output at the start. A buffer that grows leaves copies of what it held behind, and an output can be a secret.
const ROOM: usize = 64 * 1024;

/// One output that is being read.
pub struct Reader {
    kept: Arc<Mutex<Kept>>,
    /// How the reading ended.
    ended: mpsc::Receiver<Option<io::ErrorKind>>,
}

impl Reader {
    /// # Errors
    ///
    /// The system gives no more threads.
    pub fn start(mut from: impl Read + Send + 'static, which: Stream, cap: Cap, last_word: LastWord, heard: Option<Heard>) -> io::Result<Reader> {
        let kept = Arc::new(Mutex::new(Kept { cap, bytes: VecDeque::with_capacity(cap.bytes.min(ROOM)), dropped: 0 }));
        let (say, ended) = mpsc::channel();
        let shared = Arc::clone(&kept);
        thread("program output").spawn(move || {
            let mut piece = [0u8; 32 * 1024];
            let end = loop {
                match from.read(&mut piece) {
                    Ok(0) => break None,
                    Ok(count) => {
                        last_word.now();
                        shared.lock().unwrap_or_else(PoisonError::into_inner).add(&piece[..count]);
                        if let Some(heard) = &heard {
                            heard(which, &piece[..count]);
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    Err(e) => break Some(e.kind()),
                }
            };
            zeroize::Zeroize::zeroize(&mut piece[..]);
            // whoever waited may have given up
            let _ = say.send(end);
        })?;
        Ok(Reader { kept, ended })
    }

    /// Whether the program has to end, because it printed more than its cap.
    pub fn has_enough(&self) -> bool {
        let kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        kept.cap.over == OverCap::Ends && kept.dropped > 0
    }

    /// What was printed. Waits until `until` for the end of the output.
    pub fn take(self, until: Instant) -> Printed {
        let end = self.ended.recv_timeout(until.saturating_duration_since(Instant::now()));
        let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        let rest = match end {
            Ok(None) if kept.dropped == 0 => Rest::Complete,
            Ok(None) => Rest::Dropped(kept.dropped),
            Ok(Some(error)) => Rest::Broken(error),
            Err(mpsc::RecvTimeoutError::Timeout) => Rest::StillOpen { dropped: kept.dropped },
            // the caller's `heard` panicked
            Err(mpsc::RecvTimeoutError::Disconnected) => Rest::Broken(io::ErrorKind::Other),
        };
        let bytes = std::mem::take(&mut kept.bytes).into();
        // a process that was left behind may go on printing: it is read, so that it does not stop, and dropped
        kept.cap.bytes = 0;
        Printed { bytes, rest }
    }
}

/// Writes `bytes` and closes the input.
///
/// # Errors
///
/// The system gives no more threads.
pub fn feed(mut into: impl Write + Send + 'static, bytes: Zeroizing<Vec<u8>>) -> io::Result<()> {
    thread("program input").spawn(move || {
        // a program that ends before it has read everything closes the pipe: how it ended says whether that was right
        let _ = into.write_all(&bytes);
    })?;
    Ok(())
}

pub fn thread(name: &str) -> std::thread::Builder {
    std::thread::Builder::new().name(name.to_string()).stack_size(256 * 1024)
}

#[cfg(test)]
#[path = "pipes_test.rs"]
mod tests;
