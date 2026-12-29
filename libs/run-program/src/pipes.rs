//! The outputs of a program are read, and its input is written, each on a thread of its own.

use std::{
    collections::VecDeque,
    io::{self, BufRead, Read, Write},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc, Arc, Mutex, OnceLock, PoisonError,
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
    /// How the reading ended. The lock makes a [`Running`](crate::Running) that a program keeps in a shared place possible; nobody waits for it.
    ended: Mutex<mpsc::Receiver<Option<io::ErrorKind>>>,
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
            // drop: whoever waited may have given up
            let _ = say.send(end);
        })?;
        Ok(Reader { kept, ended: Mutex::new(ended) })
    }

    /// Whether an output over the cap is of no use to the caller.
    pub fn ends_over(&self) -> bool {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner).cap.over == OverCap::Ends
    }

    /// Whether the program has to end, because it printed more than its cap.
    pub fn has_enough(&self) -> bool {
        let kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        kept.cap.over == OverCap::Ends && kept.dropped > 0
    }

    /// What was printed. Waits until `until` for the end of the output.
    pub fn take(self, until: Instant) -> Printed {
        let ended = self.ended.into_inner().unwrap_or_else(PoisonError::into_inner);
        let end = ended.recv_timeout(until.saturating_duration_since(Instant::now()));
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

/// How much of an output waits for a reader that is busy. When it is full the program waits too, so a long output takes no more memory than this.
const PIECES: usize = 8;

/// The end that puts pieces of an output into [`Pieces`]. An empty piece is the end of the output.
pub type Give = mpsc::SyncSender<io::Result<Vec<u8>>>;

/// An output that the caller reads while it is printed.
pub struct Pieces {
    from: mpsc::Receiver<io::Result<Vec<u8>>>,
    piece: Vec<u8>,
    read: usize,
    at_end: bool,
    drain: Duration,
    /// When the program was gone.
    gone: Arc<OnceLock<Instant>>,
    /// The caller has read as much as it wants, and there is more.
    left: Arc<AtomicBool>,
}

impl Pieces {
    pub fn new(drain: Duration) -> (Give, Pieces) {
        let (give, from) = mpsc::sync_channel(PIECES);
        (give, Pieces { from, piece: Vec::new(), read: 0, at_end: false, drain, gone: Arc::default(), left: Arc::default() })
    }

    pub fn gone(&self) -> Arc<OnceLock<Instant>> {
        Arc::clone(&self.gone)
    }

    pub fn left(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.left)
    }

    fn next(&mut self) -> io::Result<Vec<u8>> {
        let asked = Instant::now();
        loop {
            match self.from.recv_timeout(Duration::from_millis(20)) {
                Ok(piece) => return piece,
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err(io::ErrorKind::BrokenPipe.into()),
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if self.gone.get().is_some_and(|gone| (*gone).max(asked).elapsed() >= self.drain) {
                        return Err(io::Error::new(io::ErrorKind::TimedOut, "the program has ended, and a process that it left behind has its output open"));
                    }
                }
            }
        }
    }
}

impl BufRead for Pieces {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        if self.read >= self.piece.len() && !self.at_end {
            self.piece = self.next()?;
            self.read = 0;
            self.at_end = self.piece.is_empty();
        }
        Ok(self.piece.get(self.read..).unwrap_or_default())
    }

    fn consume(&mut self, count: usize) {
        self.read = self.read.saturating_add(count).min(self.piece.len());
    }
}

impl Read for Pieces {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        let count = self.fill_buf()?.read(into)?;
        self.consume(count);
        Ok(count)
    }
}

impl Drop for Pieces {
    fn drop(&mut self) {
        self.left.store(!self.at_end, Ordering::Relaxed);
    }
}

/// Hands an output on, piece by piece, until its end or until nobody reads it any more.
///
/// # Errors
///
/// The system gives no more threads.
pub fn hand_on(mut from: impl Read + Send + 'static, give: Give, last_word: LastWord) -> io::Result<()> {
    thread("program output").spawn(move || loop {
        let mut piece = vec![0u8; 32 * 1024];
        let said = match from.read(&mut piece) {
            Ok(count) => {
                piece.truncate(count);
                Ok(piece)
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => Err(e),
        };
        last_word.now();
        let is_last = said.as_ref().map_or(true, Vec::is_empty);
        let mut waits = Some(said);
        while let Some(said) = waits.take() {
            match give.try_send(said) {
                Ok(()) => {}
                Err(mpsc::TrySendError::Full(said)) => {
                    // the reader takes its time, and the program cannot print meanwhile: that is no silence of the program
                    last_word.now();
                    std::thread::sleep(Duration::from_millis(2));
                    waits = Some(said);
                }
                Err(mpsc::TrySendError::Disconnected(_)) => return,
            }
        }
        if is_last {
            return;
        }
    })?;
    Ok(())
}

/// Writes `bytes` and closes the input.
///
/// # Errors
///
/// The system gives no more threads.
pub fn feed(mut into: impl Write + Send + 'static, bytes: Zeroizing<Vec<u8>>) -> io::Result<()> {
    thread("program input").spawn(move || {
        // drop: a program that ends before it has read everything closes the pipe, and how it ended says whether that was right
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
