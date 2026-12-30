//! The start of the process that handles files, seen from both sides: [`run`] is azci, [`inside`] is that process.

use std::{
    io::{self, BufRead, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd, RawFd},
        unix::{net::UnixStream, process::CommandExt},
    },
    process::{Child, Command, Stdio},
    sync::mpsc::{channel, RecvTimeoutError, Sender},
    thread,
    time::Instant,
};

use super::*;

/// So long the process may take until its lock is closed.
const LOCKED_WITHIN: Duration = Duration::from_secs(10);
/// The longest line that is read from it, and the length of all lines.
const MOST_LINE: u64 = 64 << 10;
const MOST_SAID: u64 = 256 << 20;
/// So much of its errors is shown when it ends without an answer.
const MOST_ERRORS: u64 = 4 << 10;

/// The most names that come in, and their length together. A tar stream has the same limit for its entries.
const MOST_NAMES: usize = safe_tar::MAX_ENTRIES;
const MOST_NAME_BYTES: u64 = 256 << 20;
/// The most notes that one task prints. The rest is counted.
pub(super) const MOST_NOTES: usize = 100;

/// One line that the process says.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Said {
    /// The lock is closed and was tried.
    Locked,
    /// The lock is not closed, and why. The process ends.
    NoLock(String),
    /// So many entries were begun.
    Entries(u64),
    Note(String),
    Missing(String),
    Found(Found),
    Name(String),
    Done(Made),
    /// One of the files cannot go along.
    File(String),
    /// Nobody takes the stream any more.
    Stream(String),
}

/// What stands on the command line: the order, and the numbers of the open files that the process gets.
#[derive(Debug, Serialize, Deserialize)]
struct Begin {
    order: Order,
    /// The rules for its files, which azci made, and the version of Landlock. macOS has the lock around the process from its start.
    rules: Option<(RawFd, u32)>,
    said: RawFd,
    out: Option<RawFd>,
}

/// Starts the process, gives it the names or the stream, and waits for its end.
#[allow(clippy::too_many_arguments, reason = "the two streams, the folders and the names are what a task is made of")]
pub fn run(lock: Lock, order: Order, places: &[Place<'_>], names: &[String], stream: Option<File>, out: Option<File>, patience: Patience, tell: &mut dyn FnMut(Tell)) -> Result<Made, NotPacked> {
    let wrong = |why: String| NotPacked::File(why);
    let (ours, theirs) = UnixStream::pair().map_err(|e| wrong(format!("the process for the files: {e}")))?;
    let ready = system::ready(lock, places).map_err(wrong)?;
    let begin = Begin { order, rules: ready.rules(), said: theirs.as_raw_fd(), out: out.as_ref().map(File::as_raw_fd) };
    let word = serde_json::to_string(&begin).map_err(|e| wrong(e.to_string()))?;
    let mut words = vec![OsString::from(word)];
    words.extend(places.iter().map(|place| place.folder.as_os_str().to_os_string()));

    let mut command = ready.command(&words).map_err(wrong)?;
    let has_names = stream.is_none();
    command.stdin(stream.map_or_else(Stdio::piped, Stdio::from)).stdout(Stdio::null()).stderr(Stdio::piped());
    crate::system::ends_with_us(&mut command);
    let given: Vec<RawFd> = [Some(begin.said), begin.out, begin.rules.map(|(rules, _)| rules)].into_iter().flatten().collect();
    // SAFETY: the closure runs between fork and exec and makes calls of the system only; `given` was made before the fork.
    unsafe {
        command.pre_exec(move || {
            // a library can have opened a file without the mark that closes it in a new program
            system::close_the_rest()?;
            for file in &given {
                if libc::fcntl(*file, libc::F_SETFD, 0) != 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
    let mut child = command.spawn().map_err(|e| wrong(format!("the process for the files does not start: {e}")))?;
    drop((theirs, out, ready, command));
    let done = thread::scope(|scope| {
        let (said, heard) = channel();
        scope.spawn(move || hear(ours, &said));
        let mut talk = || -> Result<Made, NotPacked> {
            match heard.recv_timeout(LOCKED_WITHIN) {
                Ok(Said::Locked) => {}
                Ok(Said::NoLock(why)) => return Err(wrong(format!("the process for the files has no lock, so no file was copied: {why}"))),
                Err(RecvTimeoutError::Disconnected) => return Err(wrong(ended(&mut child))),
                Ok(_) | Err(RecvTimeoutError::Timeout) => return Err(wrong("the process for the files did not say that its lock is closed, so no file was copied".to_string())),
            }
            if let Some(input) = child.stdin.take().filter(|_| has_names) {
                scope.spawn(move || give(names, input));
            }
            let mut notes = 0;
            loop {
                let next = match patience {
                    Patience::AtMost(silent) => heard.recv_timeout(silent),
                    Patience::AsLongAsTheStream => heard.recv().map_err(|_| RecvTimeoutError::Disconnected),
                };
                match next {
                    Ok(Said::Entries(_)) => {}
                    Ok(Said::Note(line)) => {
                        notes += 1;
                        // one more than the process itself allows: the line with the number of the others
                        if notes <= MOST_NOTES + 1 {
                            tell(Tell::Note(line));
                        }
                    }
                    Ok(Said::Missing(line)) => tell(Tell::Missing(line)),
                    Ok(Said::Found(found)) => tell(Tell::Found(found)),
                    Ok(Said::Name(name)) => tell(Tell::Name(name)),
                    Ok(Said::Done(done)) => return Ok(done),
                    Ok(Said::File(why)) => return Err(NotPacked::File(why)),
                    Ok(Said::Stream(why)) => return Err(NotPacked::Stream(why)),
                    Ok(Said::Locked | Said::NoLock(_)) => return Err(wrong("the process for the files gave an answer that does not fit".to_string())),
                    Err(RecvTimeoutError::Timeout) => return Err(wrong("the process for the files said nothing for 10 minutes and was ended".to_string())),
                    Err(RecvTimeoutError::Disconnected) => return Err(wrong(ended(&mut child))),
                }
            }
        };
        let done = talk();
        // its last word was said. Both threads end with it: one reads what it says, and one writes the names.
        // drop: it has ended by itself
        let _ = child.kill();
        done
    });
    // drop: this only collects the exit code of the process that was just ended
    let _ = child.wait();
    done
}

/// Writes the names, with a zero byte behind each.
fn give(names: &[String], to: impl Write) {
    let mut to = io::BufWriter::with_capacity(1 << 16, to);
    // drop: the process has ended, and the other thread knows why
    let _ = names.iter().try_for_each(|name| to.write_all(name.as_bytes()).and_then(|()| to.write_all(&[0]))).and_then(|()| to.flush());
}

/// Reads the lines of the process. The first one that is no answer ends it, as its end does.
pub(super) fn hear(from: impl Read, to: &Sender<Said>) {
    let mut from = BufReader::new(from.take(MOST_SAID));
    loop {
        let mut line = Vec::new();
        match from.by_ref().take(MOST_LINE).read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        let Ok(said) = serde_json::from_slice(&line) else { return };
        if to.send(said).is_err() {
            return;
        }
    }
}

/// What a person reads when the process is gone without an answer.
fn ended(child: &mut Child) -> String {
    // it closed its line, or said something that is no answer
    // drop: it has ended by itself
    let _ = child.kill();
    let how = child.wait().map_or_else(|e| e.to_string(), |status| status.to_string());
    let mut errors = Vec::new();
    if let Some(from) = child.stderr.take() {
        // drop: the errors are only a help
        let _ = from.take(MOST_ERRORS).read_to_end(&mut errors);
    }
    let errors = String::from_utf8_lossy(&errors);
    let line = errors.trim();
    format!("the process for the files ended without an answer ({how}){}{line}", if line.is_empty() { "" } else { ": " })
}

/// The process that handles the files. The numbers in the first word are its open files, and the words behind it are the folders.
pub fn inside(words: &[OsString]) -> ExitCode {
    let Some((begin, folders)) = words.split_first() else { return ExitCode::FAILURE };
    let Some(begin) = begin.to_str().and_then(|word| serde_json::from_str::<Begin>(word).ok()) else { return ExitCode::FAILURE };
    // SAFETY: azci left these files open for this process and names each once; nothing else here has them.
    let (said, out) = unsafe { (File::from_raw_fd(begin.said), begin.out.map(|out| File::from_raw_fd(out))) };
    let mut teller = Teller::new(said);
    if let Err(why) = system::shut(begin.rules).and_then(|()| try_it()) {
        // drop: azci reads the end of the line as an end without an answer, and nothing was copied
        let _ = teller.say(&Said::NoLock(why.to_string()));
        return ExitCode::FAILURE;
    }
    if teller.say(&Said::Locked).is_err() {
        return ExitCode::FAILURE;
    }
    // folders are 0700 and files are what their source says, as in azci
    crate::private::close_umask();
    let folders: Vec<PathBuf> = folders.iter().map(PathBuf::from).collect();
    let input = io::stdin();
    let order = begin.order;
    let done = match order {
        Order::Unpack { .. } | Order::Tree => handle(&input).map_err(NotPacked::File).and_then(|stream| act(order, &folders, &[], Some(stream), None, &mut |tell| teller.hear(tell))),
        Order::CopyIn | Order::CopyBack(_) | Order::Pack { .. } | Order::Take { .. } | Order::MoveInto { .. } | Order::Give | Order::Keep { .. } | Order::Bring { .. } | Order::HandOver | Order::Look { .. } | Order::Walk { .. } | Order::Holds { .. } | Order::Names | Order::HashFiles | Order::Texts { .. } | Order::Archive | Order::Unarchive => {
            read_names(input.lock()).map_err(NotPacked::File).and_then(|names| act(order, &folders, &names, None, out, &mut |tell| teller.hear(tell)))
        }
    };
    if teller.end(done).is_ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

/// Opens a place that every machine has and no task gets. That has to fail.
fn try_it() -> io::Result<()> {
    match File::open(system::OUTSIDE) {
        Err(why) if why.kind() == io::ErrorKind::PermissionDenied => Ok(()),
        Err(why) => Err(io::Error::other(format!("{} was to be refused: {why}", system::OUTSIDE))),
        Ok(_) => Err(io::Error::other(format!("{} can be opened", system::OUTSIDE))),
    }
}

/// azci once more. In a test this program is the test itself, and the words go to it in a variable.
pub(super) fn words_of(command: &mut Command, words: &[OsString]) {
    command.env_clear();
    #[cfg(not(test))]
    command.arg(WORD).args(words);
    #[cfg(test)]
    command.args(super::tests::ARGS).env(super::tests::WORDS, words.join(std::ffi::OsStr::new("\u{1f}")));
}

/// The names that come in, with a zero byte behind each.
pub(super) fn read_names(from: impl Read) -> Result<Vec<String>, String> {
    let mut from = BufReader::with_capacity(1 << 16, from.take(MOST_NAME_BYTES + 1));
    let (mut names, mut length) = (Vec::new(), 0);
    loop {
        let mut name = Vec::new();
        length += from.read_until(0, &mut name).map_err(|e| format!("the names of the files: {e}"))? as u64;
        if length > MOST_NAME_BYTES || names.len() > MOST_NAMES {
            return Err(format!("these are more files than azci copies: at most {MOST_NAMES}, with names of {} MiB together", MOST_NAME_BYTES >> 20));
        }
        match name.pop() {
            None => return Ok(names),
            Some(0) => names.push(String::from_utf8(name).map_err(|_| "the name of a file is not UTF-8".to_string())?),
            Some(_) => return Err("the names of the files break off".to_string()),
        }
    }
}

/// Writes the lines of the process: at most one a second with the number of the entries, and the notes up to their limit.
pub(super) struct Teller<W> {
    to: W,
    entries: u64,
    last: Instant,
    notes: usize,
}

impl<W: Write> Teller<W> {
    pub(super) fn new(to: W) -> Teller<W> {
        Teller { to, entries: 0, last: Instant::now(), notes: 0 }
    }

    fn say(&mut self, said: &Said) -> io::Result<()> {
        let mut line = serde_json::to_vec(said)?;
        line.push(b'\n');
        self.to.write_all(&line)
    }

    pub(super) fn hear(&mut self, tell: Tell) {
        let said = match tell {
            Tell::Entry => {
                self.entries += 1;
                if self.last.elapsed() < Duration::from_secs(1) {
                    return;
                }
                self.last = Instant::now();
                Said::Entries(self.entries)
            }
            Tell::Note(line) => {
                self.notes += 1;
                if self.notes > MOST_NOTES {
                    return;
                }
                Said::Note(line)
            }
            // each one counts: azci keeps the list
            Tell::Missing(line) => Said::Missing(line),
            Tell::Found(found) => Said::Found(found),
            Tell::Name(name) => Said::Name(name),
        };
        // drop: azci has ended, and the end of this process follows
        let _ = self.say(&said);
    }

    pub(super) fn end(&mut self, done: Result<Made, NotPacked>) -> io::Result<()> {
        if self.notes > MOST_NOTES {
            self.say(&Said::Note(format!("and {} more lines like these", self.notes - MOST_NOTES)))?;
        }
        self.say(&match done {
            Ok(done) => Said::Done(done),
            Err(NotPacked::File(why)) => Said::File(why),
            Err(NotPacked::Stream(why)) => Said::Stream(why),
        })
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// A process that closes its lock and then does something else than its work. It tells what `act` gives.
    pub fn taken_over(words: &[OsString], act: impl FnOnce() -> Vec<Tell>) {
        let begin: Begin = serde_json::from_str(words[0].to_str().unwrap()).unwrap();
        // SAFETY: azci left this file open for this process, and nothing else here has it.
        let mut teller = Teller::new(unsafe { File::from_raw_fd(begin.said) });
        system::shut(begin.rules).unwrap();
        teller.say(&Said::Locked).unwrap();
        act().into_iter().for_each(|tell| teller.hear(tell));
        teller.end(Ok(Made::Files(Unpacked::default()))).unwrap();
    }
}
