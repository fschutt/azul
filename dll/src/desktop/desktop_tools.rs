//! Asks a small program of the desktop (`gsettings`, `xfconf-query`, `pactl`) a question, and gives up after a while.
//!
//! These programs ask a service over D-Bus. When it hangs they wait for it, for 25 seconds each, and an app that waited for them
//! at its start showed no window for minutes. A [`Patience`] is the time for all questions of one reading together: the start of an app
//! has half a second. What was not answered by then is unknown, and [`Patience::ran_out`] says so.

use std::{
    cell::Cell,
    io::Read,
    process::{Child, Command, Stdio},
    rc::Rc,
    sync::mpsc,
    time::{Duration, Instant},
};

/// The most an answer may be long. A schema of GSettings has some kilobytes.
const MAX_ANSWER: u64 = 1024 * 1024;

/// How long the questions of one reading may take together.
#[derive(Debug, Clone)]
pub(crate) struct Patience {
    until: Instant,
    /// Shared with the parts of this patience.
    ran_out: Rc<Cell<bool>>,
}

impl Patience {
    pub(crate) fn of(time: Duration) -> Self {
        Self { until: Instant::now() + time, ran_out: Rc::new(Cell::new(false)) }
    }

    /// For what a window waits for.
    pub(crate) fn for_a_window() -> Self {
        Self::of(Duration::from_millis(500))
    }

    /// For a thread that no window waits for: more than the 25 seconds of a D-Bus call.
    pub(crate) fn in_background() -> Self {
        Self::of(Duration::from_secs(40))
    }

    /// At most `time` of this patience, for one service that may be the one that hangs.
    pub(crate) fn part(&self, time: Duration) -> Self {
        Self { until: self.until.min(Instant::now() + time), ran_out: Rc::clone(&self.ran_out) }
    }

    /// The time that is left. `None` when it is over: the question is not asked, and the reading is not whole.
    pub(crate) fn left(&self) -> Option<Duration> {
        let left = self.until.checked_duration_since(Instant::now()).filter(|left| !left.is_zero());
        if left.is_none() {
            self.give_up();
        }
        left
    }

    /// A question was not answered in time.
    pub(crate) fn give_up(&self) {
        self.ran_out.set(true);
    }

    /// Whether a question was given up.
    pub(crate) fn ran_out(&self) -> bool {
        self.ran_out.get()
    }
}

/// What `program` prints for `args`, without the white space around it. `None` when it is not installed, ends with an error, or takes
/// longer than `patience`: then it is ended.
pub(crate) fn answer(program: &str, args: &[&str], patience: &Patience) -> Option<String> {
    patience.left()?;
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let printed = child.stdout.take()?;
    let (sent, text) = mpsc::channel();
    // A thread of its own reads: a pipe that is full would stop the program.
    let reads = std::thread::Builder::new().name("azul-desktop-tool".into()).spawn(move || {
        let mut bytes = Vec::new();
        let read = printed.take(MAX_ANSWER).read_to_end(&mut bytes);
        drop(sent.send(read.map(|_| bytes)));
    });
    let text = match (reads, patience.left()) {
        (Ok(_), Some(left)) => text.recv_timeout(left).ok(),
        _ => None,
    };
    let Some(Ok(bytes)) = text else {
        patience.give_up();
        end(&mut child);
        return None;
    };
    // The output is closed, so the program is about to end.
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Some(String::from_utf8_lossy(&bytes).trim().to_string()),
            Ok(None) if patience.left().is_some() => std::thread::sleep(Duration::from_millis(2)),
            Ok(Some(_)) => return None,
            Ok(None) | Err(_) => {
                end(&mut child);
                return None;
            }
        }
    }
}

/// Ends the program and takes it out of the list of processes.
fn end(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(test)]
#[path = "desktop_tools_test.rs"]
mod desktop_tools_test;
