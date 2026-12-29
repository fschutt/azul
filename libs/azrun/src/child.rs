//! A process of an app: started in a process group of its own, its output read line by line into the log of the site (with every
//! secret replaced), its memory read from `/proc`, and ended by a signal to the whole group.

use std::{
    cell::RefCell,
    io::{self, BufRead, BufReader, Read, Write},
    path::Path,
    process::{ExitStatus, Stdio},
    sync::Arc,
    thread::JoinHandle,
    time::{Duration, Instant},
};

use azlin_contain::Wall;

#[cfg(unix)]
use std::process::Child;
#[cfg(windows)]
use crate::walls_windows::Child;

use crate::{
    cap::{Caps, Group, Place},
    engine::Line,
    host_panic::Watch,
    leftover::Note,
    logs::{redact, Logs},
    refusals::Heard,
    setup::Talk,
    sys,
};

/// A running process and the threads that read its output.
pub struct Spawned {
    child: Child,
    readers: Vec<JoinHandle<()>>,
    /// The host panic of the engine, when the process is the engine.
    watch: Option<Watch>,
    /// The process as it is written down for the next runner.
    note: Option<Note>,
    /// The control group with its memory cap, or why there is none.
    place: Place,
    /// Counts what the kernel refuses the process, until this goes away.
    _refused: Option<sys::Watching>,
}

/// Counts for the site of `logs`; its log has the first one of each kind.
fn refusals_of(logs: &Arc<Logs>) -> impl FnMut(azlin_syscalls::Refused) + Send + 'static {
    let logs = Arc::clone(logs);
    move |refused| match logs.refusals.heard(refused) {
        Heard::First => logs.line("runner", &format!("the engine asked for {refused}, which it never needs, and was refused: somebody may have broken out of the app")),
        Heard::Again => {}
    }
}

/// Reads a stream into the log, line by line. With `watch`, each line is looked at from its first character for the host panic of
/// the engine; a line longer than `cap` is read in pieces, and only its first piece is looked at.
fn pump(stream: impl Read, logs: &Arc<Logs>, kind: &'static str, secrets: &[String], cap: usize, watch: Option<&Watch>, talk: Option<&Talk>) {
    let mut reader = BufReader::new(stream);
    let mut line = Vec::new();
    let mut fresh = true;
    loop {
        line.clear();
        match (&mut reader).take(cap as u64).read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let text = String::from_utf8_lossy(&line);
        let text = text.trim_end_matches(['\n', '\r']);
        if let (Some(watch), true) = (watch, fresh) {
            watch.look(text);
        }
        fresh = line.ends_with(b"\n");
        if !text.is_empty() {
            let text = redact(text, secrets);
            if let Some(talk) = talk {
                talk.hear(&text);
            }
            logs.line(kind, &text);
        }
    }
}

/// Starts the process of `line`. Its standard output and error go to `logs` as the kinds `app` and `app-err`. When the line is the
/// engine's (it has a panic tag), its error output is also looked at for the host panic of the engine ([`Spawned::host_panic`]). It begins in `place`;
/// when the system refuses that, it runs without its memory cap, and the log and the state of the runner say so.
///
/// # Errors
///
/// The error of the system when the program cannot be started, or when its walls cannot be set by a kernel that has them.
pub fn spawn(line: &Line, logs: &Arc<Logs>, secrets: &[String], line_bytes: usize, place: Place, caps: &Caps) -> io::Result<Spawned> {
    spawn_with(line, logs, secrets, line_bytes, place, caps, None)
}

/// [`spawn`] for a process that is told something on its standard input and says a sentence back. What it is told is in no argument, no
/// variable and no file, and the log has the secrets of it replaced.
///
/// # Errors
///
/// As [`spawn`].
pub fn spawn_with(line: &Line, logs: &Arc<Logs>, secrets: &[String], line_bytes: usize, place: Place, caps: &Caps, talk: Option<&Talk>) -> io::Result<Spawned> {
    let (program, args) = line.argv.split_first().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "an empty command"))?;
    let heard: RefCell<Option<sys::Ear>> = RefCell::new(None);
    #[cfg(windows)]
    let cap_mib = place.cap_mib();
    let start = |group: Option<&Group>| -> io::Result<Child> {
        #[cfg(windows)]
        if let Some(walls) = &line.walls {
            let stdin = if talk.is_some() { azlin_walls::Io::Pipe } else { azlin_walls::Io::Nothing };
            return crate::walls_windows::begin(line, walls, cap_mib, stdin).map(Child::from);
        }
        let mut command = crate::walls::command(program, args, line.walls.as_ref())?;
        let stdin = if talk.is_some() { Stdio::piped() } else { Stdio::null() };
        command.env_clear().envs(line.env.iter().map(|(name, value)| (name, value))).stdin(stdin).stdout(Stdio::piped()).stderr(Stdio::piped());
        if let Some(cwd) = &line.cwd {
            if cwd.is_dir() {
                command.current_dir(cwd);
            }
        }
        if let Some(group) = group {
            group.enter(&mut command)?;
        }
        let (rules, ear) = line.walls.as_ref().map(|walls| sys::rules(walls, azlin_syscalls::Who::Engine)).transpose()?.unzip();
        sys::own_group(&mut command, rules);
        #[cfg(unix)]
        let child = command.spawn()?;
        #[cfg(windows)]
        let child = Child::plain(&mut command)?;
        *heard.borrow_mut() = ear;
        Ok(child)
    };
    let (mut child, place) = place.start(caps, start, &|refused| logs.line("runner", refused))?;
    let refused = match heard.take().map(|ear| ear.count(child.id(), refusals_of(logs))) {
        None => None,
        Some(Ok(watching)) => Some(watching),
        // Without the watch the app gets no port, so its start ends here, with the reason.
        Some(Err(error)) => {
            sys::signal_group(child.id(), true);
            child.wait()?;
            return Err(io::Error::new(error.kind(), format!("the walls of the app: {error}")));
        }
    };
    if let Err(error) = crate::room::ends_first(child.id(), crate::room::Mark::OfAnApp) {
        logs.line("runner", &format!("process {} is not marked as the first that ends when the memory of the server runs out: {error}", child.id()));
    }
    let mut readers = Vec::new();
    let all: Vec<String> = secrets.iter().chain(talk.iter().flat_map(|talk| &talk.hide)).cloned().collect();
    let watch = line.panic_tag.clone().map(Watch::new);
    if let Some(out) = child.stdout.take() {
        let (logs, secrets, talk) = (Arc::clone(logs), all.clone(), talk.cloned());
        readers.push(std::thread::spawn(move || crate::fault::hold("azrun", &Wall::new(), "the log of one process", || pump(out, &logs, "app", &secrets, line_bytes, None, talk.as_ref()))));
    }
    if let Some(err) = child.stderr.take() {
        let (logs, secrets, watch) = (Arc::clone(logs), all, watch.clone());
        readers.push(std::thread::spawn(move || crate::fault::hold("azrun", &Wall::new(), "the log of one process", || pump(err, &logs, "app-err", &secrets, line_bytes, watch.as_ref(), None))));
    }
    // At most 16 KiB and a few names: it fits into the pipe, so a process that does not read it holds nobody up. One that ended already
    // is judged by its code.
    if let (Some(mut stdin), Some(talk)) = (child.stdin.take(), talk) {
        // drop: a step that ended before it read its input is judged by the code it ended with
        let _ = stdin.write_all(&talk.input);
    }
    Ok(Spawned { child, readers, watch, note: None, place, _refused: refused })
}

impl Spawned {
    /// Writes the process down in the folder of its version, so that the next runner ends it when this one goes without doing so.
    #[must_use]
    pub fn noted_in(mut self, run_dir: &Path) -> Spawned {
        self.note = Note::write(run_dir, self.pid());
        self
    }

    #[must_use]
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// The control group of the process: its memory cap, and how it ended.
    #[must_use]
    pub fn place(&self) -> &Place {
        &self.place
    }

    /// The exit status when the process has ended.
    ///
    /// # Errors
    ///
    /// The error of the system.
    pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        self.child.try_wait()
    }

    /// TERM to the whole group.
    pub fn terminate(&self) {
        #[cfg(unix)]
        sys::signal_group(self.pid(), false);
        #[cfg(windows)]
        self.child.end();
    }

    /// KILL to the whole group.
    pub fn kill(&self) {
        #[cfg(unix)]
        sys::signal_group(self.pid(), true);
        #[cfg(windows)]
        self.child.end();
    }

    /// Ends the group: TERM, then KILL after `grace`, then waits for the process. Returns how it ended.
    pub fn end(&mut self, grace: Duration) -> Option<ExitStatus> {
        if let Ok(Some(status)) = self.child.try_wait() {
            // The process is gone; what it started may not be.
            self.kill();
            self.join_readers();
            return Some(status);
        }
        self.terminate();
        let deadline = Instant::now() + grace;
        let mut status = None;
        while Instant::now() < deadline {
            if let Ok(Some(done)) = self.child.try_wait() {
                status = Some(done);
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        self.kill();
        let status = status.or_else(|| self.child.wait().ok());
        self.join_readers();
        status
    }

    /// Waits at most `limit` for the process to end; past it the group gets TERM, and KILL after `grace`. `Err(status)` is the end
    /// by the limit.
    pub fn wait_for(&mut self, limit: Duration, grace: Duration) -> Result<ExitStatus, Option<ExitStatus>> {
        let deadline = Instant::now() + limit;
        loop {
            match self.child.try_wait() {
                Ok(Some(status)) => {
                    self.kill();
                    self.join_readers();
                    return Ok(status);
                }
                Ok(None) => {}
                Err(_) => return Err(self.end(grace)),
            }
            if Instant::now() >= deadline {
                return Err(self.end(grace));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// For a process that has ended: KILL to what it left of its group, and the wait for the readers, so that its whole output is
    /// read (and [`Spawned::host_panic`] has seen every line).
    pub fn settle(&mut self) {
        self.kill();
        self.join_readers();
    }

    /// The reason of the host panic of the engine, when its error output had the line of the tag of this process. Whole only after
    /// the readers ended ([`Spawned::settle`], [`Spawned::end`], [`Spawned::wait_for`]).
    #[must_use]
    pub fn host_panic(&self) -> Option<String> {
        self.watch.as_ref().and_then(Watch::found)
    }

    fn join_readers(&mut self) {
        for reader in self.readers.drain(..) {
            let _ = reader.join();
        }
    }

    /// The resident memory of the process in KiB (Linux; `None` elsewhere or when the process is gone).
    #[must_use]
    pub fn rss_kib(&self) -> Option<u64> {
        rss_kib(self.pid())
    }
}

impl Drop for Spawned {
    fn drop(&mut self) {
        // A process that is still there when its value goes away is ended; the readers end with its output.
        if let Ok(None) = self.child.try_wait() {
            self.kill();
            let _ = self.child.wait();
        }
        self.note = None;
    }
}

/// What a process holds in KiB; `None` for one that is gone.
#[cfg(windows)]
#[must_use]
pub fn rss_kib(pid: u32) -> Option<u64> {
    crate::sys_windows::holds(pid).map(|bytes| bytes / 1024)
}

/// The resident memory of a process in KiB, read from `/proc/PID/status`.
#[cfg(not(windows))]
#[must_use]
pub fn rss_kib(pid: u32) -> Option<u64> {
    let text = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let line = text.lines().find(|line| line.starts_with("VmRSS:"))?;
    line.split_whitespace().nth(1)?.parse().ok()
}

/// A sentence for how a process ended.
#[must_use]
pub fn describe(status: Option<ExitStatus>) -> String {
    match status {
        None => "the end of the process is not known".to_string(),
        Some(status) => match status.code() {
            // Windows names the ways to end by a fault with such numbers
            Some(code) if cfg!(windows) && code < 0 => format!("exit code {code:#x}"),
            Some(code) => format!("exit code {code}"),
            None => match crate::sys::ended_by(status) {
                Some(signal) => format!("ended by signal {}", azlin_service_parent::signal_text(signal)),
                None => "ended".to_string(),
            },
        },
    }
}

// Its processes are lines of `/bin/sh`.
#[cfg(all(test, unix))]
#[path = "child_test.rs"]
mod tests;
