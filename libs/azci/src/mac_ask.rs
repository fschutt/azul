//! Whether one process of a Mac can read the environment of another. The kernel answers that question to every program of the same user, with the words and
//! the variables of the other one. In a sandbox it answers when the profile opens one of two things: what is told of other processes
//! (`process-info-pidinfo`), or the number of the question (`sysctl-read` of `kern.procargs2`). The profile of a job opens neither, and this is the try of it.
//!
//! azci tries it with a program of its own that has a known word among its words and another in its environment ([`Planted`]). The words decide: of a
//! program that is signed with the flag `restrict`, as azci is in a release, and of those of Apple the kernel leaves the environment out, and never the
//! words.

use std::{
    io::Read,
    time::{Duration, Instant},
};

use azlin_run_program::{Env, Input, Output, Program, Run, Running, Time};

/// `azci __mac-ask wait TEXT`: waits until its input ends. `azci __mac-ask PID`: asks for the words of that process.
pub const WORD: &str = "__mac-ask";
static NAME: &str = "PLANTED_BY_AZCI";
static VALUE: &str = "azci-planted-for-a-try";
static WAIT: &str = "wait";
const READY_WAIT: Duration = Duration::from_secs(10);

/// Where the planted text stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Where {
    Words,
    Environment,
}

impl Where {
    fn text(self) -> String {
        match self {
            Where::Words => VALUE.to_string(),
            Where::Environment => format!("{NAME}={VALUE}"),
        }
    }
}

/// What the kernel gave.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum Seen {
    /// The text that was planted.
    Planted,
    /// No answer, or one without the text.
    Closed,
}

impl Seen {
    /// The code of `azci __mac-ask PID`. Every other code says that it was not tried.
    pub const fn code(self) -> u8 {
        match self {
            Seen::Planted => 0,
            Seen::Closed => 3,
        }
    }
}

/// Asks the kernel by the number of the process.
#[cfg(target_os = "macos")]
pub fn sees(pid: u32, place: Where) -> Seen {
    let Ok(pid) = libc::c_int::try_from(pid) else { return Seen::Closed };
    let mut question = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    // as much as the words and the variables of a program may take together
    let mut answer = vec![0u8; 1 << 20];
    let mut size = answer.len();
    // SAFETY: the question has the three numbers that its length says, and the call writes at most `size` bytes into the buffer.
    let got = unsafe { libc::sysctl(question.as_mut_ptr(), 3, answer.as_mut_ptr().cast(), &mut size, std::ptr::null_mut(), 0) };
    if got == 0 { found(&answer[..size.min(answer.len())], place) } else { Seen::Closed }
}

#[cfg(not(target_os = "macos"))]
pub fn sees(_: u32, _: Where) -> Seen {
    Seen::Closed
}

/// Whether the texts, each with a zero at its end, hold the planted one.
#[cfg(any(target_os = "macos", test))]
fn found(answer: &[u8], place: Where) -> Seen {
    let planted = place.text();
    if answer.split(|byte| *byte == 0).any(|text| text == planted.as_bytes()) { Seen::Planted } else { Seen::Closed }
}

/// A program of azci, run as this user, with a known text among its words and in its environment. It ends with this value.
pub struct Planted {
    pid: u32,
    /// Held for its end: dropping it ends the program.
    _running: Running,
}

impl Planted {
    /// It is there when this process, which has the same user, reads its words. This is the control of the try:
    /// if even this process could not read them, a refusal in the box could have a cause that is not the box.
    pub fn start() -> Result<Planted, String> {
        let program = std::env::current_exe().map_err(|e| format!("the program of azci is not known: {e}"))?;
        let lives = Time::NoLimit { because: "it ends with the value that holds it, and when azci is gone, because its input ends then" };
        let run = Run::new(Program::file(program), [WORD, WAIT, VALUE], Env::Empty, lives).variable(NAME, VALUE).folder("/").input(Input::Written).out(Output::Dropped).err(Output::Dropped);
        let running = run.start().map_err(|why| format!("the program with the planted word: {why}"))?;
        // an answer about a number that is not known would read as "closed"
        let pid = running.number().ok_or("the program with the planted word has no number")?;
        let planted = Planted { pid, _running: running };
        let until = Instant::now() + READY_WAIT;
        while sees(planted.pid, Where::Words) == Seen::Closed {
            if Instant::now() > until {
                return Err("it cannot be tried whether a job reads the environment of other programs: azci does not see the words of its own".to_string());
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(planted)
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// Whether the environment of this azci can be read by other programs of its user. Asked of the planted one, which is the same file.
    pub fn environment(&self) -> Seen {
        sees(self.pid, Where::Environment)
    }
}

/// `azci __mac-ask wait TEXT | PID`.
pub fn command(args: &[String]) -> Result<u8, String> {
    match args {
        [wait, _] if wait == WAIT => std::io::stdin().read_to_end(&mut Vec::new()).map(|_| 0).map_err(|e| e.to_string()),
        [pid] => Ok(sees(pid.parse().map_err(|_| "no number of a process".to_string())?, Where::Words).code()),
        _ => Err(format!("{WORD} PID")),
    }
}

#[cfg(test)]
#[path = "mac_ask_test.rs"]
mod tests;
