//! The process above: it starts the service, waits for its end, and decides what comes next.

use std::{
    io::Write,
    process::{Child, Command, ExitStatus},
    time::{Duration, Instant},
};

use crate::{
    signals::{self, Got, Signals},
    Service, VARIABLE,
};

/// The pauses before the first, the second and each later new start in a row. The last one is for all that follow.
pub static PAUSES: [Duration; 8] = [secs(0), secs(1), secs(2), secs(4), secs(8), secs(16), secs(32), secs(60)];
/// After so many crashes in a row the process above gives up a service that never stood ([`STOOD`]): what is broken needs a person. One that has stood
/// is started again for ever, once in the last of the [`PAUSES`]: whoever can crash it must not be able to switch it off.
pub const MOST_IN_A_ROW: usize = 10;
/// A service that ran for so long begins again with a clean list.
pub const QUIET: Duration = secs(60);
/// A service that ran for so long once has found its settings, its folder and its port. Before that an error is the answer to the person who
/// typed the command.
pub const STOOD: Duration = secs(10);
/// How long the service has to end after a signal. azrun takes the longest: its apps have 30 s.
const MOST_ENDING: Duration = secs(40);

const fn secs(seconds: u64) -> Duration {
    Duration::from_secs(seconds)
}

/// How the service came to its end.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    Code(i32),
    Signal(i32),
    /// The system could not start it: the file is being replaced, or there is no memory for a process.
    NotStarted,
    NotKnown,
}

impl Ended {
    fn of(status: ExitStatus) -> Ended {
        #[cfg(unix)]
        if let Some(signal) = std::os::unix::process::ExitStatusExt::signal(&status) {
            return Ended::Signal(signal);
        }
        status.code().map_or(Ended::NotKnown, Ended::Code)
    }

    /// Whether the program did not end by itself.
    #[must_use]
    pub const fn is_a_crash(self) -> bool {
        match self {
            Ended::Signal(_) | Ended::NotStarted | Ended::NotKnown => true,
            // A panic of Rust in the main thread; an abort that a shell in between has put into a code.
            Ended::Code(101 | 134) => true,
            // An abort of Windows, and the errors of its kernel (0xC0000005: a wrong address). A console that is closed is none of them.
            #[allow(clippy::cast_sign_loss)]
            Ended::Code(code) => cfg!(windows) && (code == 3 || (code as u32 >= 0xC000_0000 && code as u32 != CONSOLE_CLOSED)),
        }
    }

    /// A signal by which a person or the system asks a program to end, sent to the service itself. systemd counts the same ones as an end in order.
    const fn is_asked_for(self) -> bool {
        // SIGHUP, SIGINT, SIGPIPE, SIGTERM: these have the same number everywhere.
        matches!(self, Ended::Signal(1 | 2 | 13 | 15))
    }

    /// The code that says the same to who waits for the process above, as a shell says it.
    #[must_use]
    pub const fn code(self) -> i32 {
        match self {
            Ended::Code(code) => code,
            Ended::Signal(signal) => 128 + signal,
            Ended::NotStarted | Ended::NotKnown => 71,
        }
    }

    fn text(self) -> String {
        match self {
            Ended::Code(code) => format!("ended with code {code}"),
            Ended::Signal(signal) => format!("was ended by signal {}", signals::signal_text(signal)),
            Ended::NotStarted => "could not be started".to_string(),
            Ended::NotKnown => "ended, and the system does not say how".to_string(),
        }
    }
}

/// Ctrl+C in the console of Windows, which every process of the console gets.
#[allow(dead_code)]
const CONSOLE_CLOSED: u32 = 0xC000_013A;

/// Whether somebody asked for the end.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asked {
    Nobody,
    ToEnd,
}

/// What comes after an end of the service.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    /// The process above ends as well, with this code.
    Over(i32),
    /// It crashed too often in a row.
    GiveUp(i32),
    /// It is started again after this pause.
    Again(Duration),
}

/// What is known of the ends before.
#[derive(Clone, Copy, Debug, Default)]
pub struct Keeping {
    in_a_row: usize,
    stood: bool,
}

impl Keeping {
    /// The service ended, `lived` after its start.
    pub fn next(&mut self, ended: Ended, lived: Duration, asked: Asked, again: &[i32]) -> Next {
        self.stood |= lived >= STOOD;
        match (asked, ended) {
            (Asked::ToEnd, _) | (Asked::Nobody, Ended::Code(0)) => return Next::Over(ended.code()),
            (Asked::Nobody, Ended::Signal(_)) if ended.is_asked_for() => return Next::Over(ended.code()),
            #[allow(clippy::cast_sign_loss)]
            (Asked::Nobody, Ended::Code(code)) if cfg!(windows) && code as u32 == CONSOLE_CLOSED => return Next::Over(code),
            (Asked::Nobody, Ended::Code(code)) if !self.stood && !ended.is_a_crash() && !again.contains(&code) => return Next::Over(code),
            (Asked::Nobody, Ended::Code(_) | Ended::Signal(_) | Ended::NotStarted | Ended::NotKnown) => {}
        }
        self.in_a_row = if lived >= QUIET { 1 } else { self.in_a_row + 1 };
        if self.in_a_row > MOST_IN_A_ROW && !self.stood {
            return Next::GiveUp(ended.code());
        }
        Next::Again(PAUSES[(self.in_a_row - 1).min(PAUSES.len() - 1)])
    }
}

/// Keeps the service running until it ends for good. The code for the end of this process.
pub(crate) fn keep(service: &Service) -> i32 {
    let signals = Signals::take();
    let mut keeping = Keeping::default();
    loop {
        let began = Instant::now();
        let (ended, asked) = match start(service) {
            Ok(mut child) => wait(&mut child, &signals),
            Err(error) => {
                say(service.name, &format!("{}: {error}", service.program.display()));
                (Ended::NotStarted, Asked::Nobody)
            }
        };
        match keeping.next(ended, began.elapsed(), asked, service.again) {
            Next::Over(code) => return code,
            Next::GiveUp(code) => {
                say(service.name, &format!("the service {}, {MOST_IN_A_ROW} times in a row without a quiet minute: it is not started again", ended.text()));
                return code;
            }
            Next::Again(pause) => {
                let when = if pause.is_zero() { "now".to_string() } else { format!("in {} s", pause.as_secs()) };
                say(service.name, &format!("the service {} and starts again {when}", ended.text()));
                if let Got::Stop(signal) = signals.stop_within(pause) {
                    return Ended::Signal(signal).code();
                }
            }
        }
    }
}

fn start(service: &Service) -> std::io::Result<Child> {
    let mut command = Command::new(&service.program);
    #[cfg(unix)]
    if let Some(name) = service.args.first() {
        std::os::unix::process::CommandExt::arg0(&mut command, name);
    }
    command.args(service.args.iter().skip(1)).env(VARIABLE, std::process::id().to_string()).spawn()
}

/// Waits for the end of the service and passes the signals on.
fn wait(child: &mut Child, signals: &Signals) -> (Ended, Asked) {
    let mut asked = Asked::Nobody;
    let mut until = None;
    loop {
        match signals.next(until) {
            Got::Child => match child.try_wait() {
                Ok(Some(status)) => return (Ended::of(status), asked),
                Ok(None) => {}
                Err(_) => return (Ended::NotKnown, asked),
            },
            Got::Stop(signal) => {
                asked = Asked::ToEnd;
                until.get_or_insert_with(|| Instant::now() + MOST_ENDING);
                signals::send(child, signal);
            }
            Got::Other(signal) => signals::send(child, signal),
            Got::TimeOver => {
                // drop: it has ended by itself in the meantime
                let _ = child.kill();
                return (child.wait().map_or(Ended::NotKnown, Ended::of), asked);
            }
            Got::Wait => return (child.wait().map_or(Ended::NotKnown, Ended::of), asked),
        }
    }
}

/// One line for the log. Not `eprintln!`: it panics when nobody reads the standard error any more.
pub(crate) fn say(name: &str, text: &str) {
    // drop: nobody reads the log, and the service goes on all the same
    let _ = writeln!(std::io::stderr(), "{name}: {text}");
}

#[cfg(test)]
#[path = "keep_test.rs"]
mod tests;
