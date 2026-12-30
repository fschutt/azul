//! One bridge per user: `serve` holds a lock in the state folder for as long as it runs
//! (azlin-cloud-kit's [`LockDir`]: the OS's own file lock, dropped with its process, so a crash
//! leaves nothing to clear) and writes who it is and on which ports into `running.json`; a
//! second `serve` of the same state folder - a login item and a hand-started one, two terminals
//! - is refused and names the process that serves.

use std::{
    path::{Path, PathBuf},
    sync::mpsc::{channel, TryRecvError},
    time::Duration,
};

use azcloud_kit::{lock::HeldLock, LockDir};
use azlin_run_program::{
    process::{Ended, Process, What},
    Env, Output, Program, Run, Time,
};
use serde::{Deserialize, Serialize};

/// The folder of the bridge's locks in its state folder, the lock `serve` holds, and who serves.
pub use azcloud_kit::bridge::{LOCKS_DIR, LOCK_NAME, RUNNING_FILE};

/// The bridge that serves: its process and ports, since when (seconds since 1970).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Running {
    pub pid: u32,
    pub imap: u16,
    pub smtp: u16,
    pub dav: u16,
    pub pim: u16,
    pub started: u64,
}

impl Running {
    /// The sentence a second `serve` says.
    #[must_use]
    pub fn sentence(&self) -> String {
        format!(
            "azul-bridge already serves this user: process {} (IMAP {}, SMTP {}, WebDAV {}, \
             CalDAV / CardDAV {}); stop it first, or use another --state-dir",
            self.pid, self.imap, self.smtp, self.dav, self.pim
        )
    }
}

/// The lock of a `serve`: released when dropped (or when the process ends).
#[derive(Debug)]
pub struct Instance {
    _lock: HeldLock,
    state: PathBuf,
}

impl Instance {
    /// Writes who serves on which ports, for a second `serve`, `status` and the windows.
    ///
    /// # Errors
    ///
    /// It cannot be written: the windows would show a bridge that never gets ready.
    pub fn announce(&self, running: &Running) -> Result<(), String> {
        azcloud_kit::state::write_json(&self.state.join(RUNNING_FILE), running, false).map_err(|e| e.to_string())
    }

    /// Takes the word of the bridge before away: a process number of then may be another program now.
    fn nobody_serves_yet(&self) -> Result<(), String> {
        let file = self.state.join(RUNNING_FILE);
        match std::fs::remove_file(&file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("{}: {e}", file.display())),
            Ok(()) | Err(_) => Ok(()),
        }
    }

    /// Whether `folder` is the state folder this lock protects, or one below it: no other `serve` runs on it while
    /// this lock is held, so whatever another process left there is a dead process's (the records of a replacing COPY
    /// or MOVE, [`crate::dav::SwapRecords::guarded_by`]).
    #[must_use]
    pub fn guards(&self, folder: &Path) -> bool {
        folder.starts_with(&self.state)
    }
}

/// Takes the bridge's lock of the state folder `state`.
///
/// # Errors
///
/// Another `serve` holds it: the sentence naming it (its process and ports when it said them).
pub fn claim(state: &Path) -> Result<Instance, String> {
    claim_within(state, Duration::ZERO)
}

/// [`claim`] for `serve`: a window that looks whether a bridge runs has the lock for a moment.
///
/// # Errors
///
/// As [`claim`], or what the bridge before wrote cannot be taken away.
pub fn claim_to_serve(state: &Path) -> Result<Instance, String> {
    let instance = claim_within(state, Duration::from_secs(3))?;
    instance.nobody_serves_yet()?;
    Ok(instance)
}

fn claim_within(state: &Path, wait: Duration) -> Result<Instance, String> {
    match LockDir::new(state.join(LOCKS_DIR)).lock(LOCK_NAME, wait) {
        Ok(lock) => Ok(Instance {
            _lock: lock,
            state: state.to_path_buf(),
        }),
        Err(_) => Err(match read_running(state) {
            Some(running) => running.sentence(),
            None => String::from(
                "azul-bridge already serves this user (another process holds its lock); stop it \
                 first, or use another --state-dir",
            ),
        }),
    }
}

fn read_running(state: &Path) -> Option<Running> {
    azcloud_kit::state::read_json(&state.join(RUNNING_FILE)).ok().flatten()
}

/// Who has the state folder.
#[must_use]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Now {
    /// No bridge runs.
    Free,
    Serves(Running),
    /// A bridge has the folder and does not serve yet: it starts, or a login started it and something is in its way.
    Starting,
}

/// Who has the state folder `state` now.
pub fn now(state: &Path) -> Now {
    match claim(state) {
        Ok(_free) => Now::Free,
        Err(_) => read_running(state).map_or(Now::Starting, Now::Serves),
    }
}

/// A file in the state folder that asks the bridge which serves it to end.
const STOP_FILE: &str = "stop";
/// How long a bridge may take to end, and to say that it serves.
const WAIT: Duration = Duration::from_secs(15);
const LOOK: Duration = Duration::from_millis(200);

/// What stands in the stop file when the mail that waits is to be sent first.
const SEND_FIRST: &[u8] = b"send first";
/// What stands in the stop file when the person has taken "send first" back.
const GO_ON: &[u8] = b"go on";
/// The bridge's answer to that question when mail stays: it goes on.
const LEFT_FILE: &str = "stop-left.json";

/// What the bridge was asked.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asked {
    Nothing,
    Stop,
    /// Send what waits; end when nothing is left.
    SendThenStop,
    /// Not to end after all ([`go_on`]).
    GoOn,
}

/// What the bridge of `state` was asked; the question is taken with it.
///
/// # Errors
///
/// The question is there and cannot be taken: every bridge that starts would end at it.
pub fn take_stop(state: &Path) -> Result<Asked, String> {
    let file = state.join(STOP_FILE);
    let gone = |e: &std::io::Error| e.kind() == std::io::ErrorKind::NotFound;
    let asked = match std::fs::read(&file) {
        Ok(text) if text == SEND_FIRST => Asked::SendThenStop,
        Ok(text) if text == GO_ON => Asked::GoOn,
        Err(e) if gone(&e) => return Ok(Asked::Nothing),
        Ok(_) | Err(_) => Asked::Stop,
    };
    match std::fs::remove_file(&file) {
        Ok(()) => Ok(asked),
        Err(e) if gone(&e) => Ok(asked),
        Err(e) => Err(format!("{} cannot be removed: {e}", file.display())),
    }
}

/// The mail that waits to be sent, and the last reason one of them got.
#[must_use]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Waiting {
    pub mails: usize,
    #[serde(default)]
    pub why: String,
}

/// The bridge's answer to [`Asked::SendThenStop`] when it goes on because `left` is not sent.
///
/// # Errors
///
/// It cannot be written: whoever asked waits until the time is up.
pub fn say_left(state: &Path, left: &Waiting) -> Result<(), String> {
    azcloud_kit::state::write_json(&state.join(LEFT_FILE), left, false).map_err(|e| e.to_string())
}

/// Takes [`send_then_stop`] back: a bridge that is still sending goes on when it is through.
///
/// # Errors
///
/// It cannot be told.
pub fn go_on(state: &Path) -> Result<(), String> {
    if claim(state).is_ok() {
        return Ok(()); // it has ended already
    }
    std::fs::write(state.join(STOP_FILE), GO_ON).map_err(|e| format!("the bridge could not be told to go on: {e}"))
}

/// What a bridge does that was to send first, and has sent everything.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AllSent {
    End,
    /// The person took it back while it was sending.
    GoOn,
}

/// Looks whether "send first" was taken back while the mail went out.
pub fn all_sent(state: &Path) -> AllSent {
    match take_stop(state) {
        Ok(Asked::GoOn) => AllSent::GoOn,
        Ok(Asked::Nothing | Asked::Stop | Asked::SendThenStop) => AllSent::End,
        // asked all the same; the next start says it too
        Err(why) => {
            eprintln!("azul-bridge: {why}");
            AllSent::End
        }
    }
}

/// How [`send_then_stop`] ended.
#[must_use]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sent {
    /// Everything went out, and the bridge ended.
    AllAndStopped,
    /// This is left, and the bridge goes on.
    Left(Waiting),
    /// It is still at it.
    StillSending,
}

/// Asks the bridge that serves `state` to send the mail that waits and to end then. Waits two minutes.
///
/// # Errors
///
/// It cannot be asked.
pub fn send_then_stop(state: &Path) -> Result<Sent, String> {
    let answer = state.join(LEFT_FILE);
    match std::fs::remove_file(&answer) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(format!("{}: {e}", answer.display())),
        // drop: there is no answer of an earlier question
        Ok(()) | Err(_) => {}
    }
    std::fs::write(state.join(STOP_FILE), SEND_FIRST).map_err(|e| format!("the bridge could not be asked to end: {e}"))?;
    let mut left = None;
    let ended = until_within(Duration::from_secs(120), || {
        left = azcloud_kit::state::read_json::<Waiting>(&answer).ok().flatten();
        left.is_some() || claim(state).is_ok()
    });
    Ok(match (ended, left) {
        (_, Some(left)) => Sent::Left(left),
        (true, None) => Sent::AllAndStopped,
        (false, None) => Sent::StillSending,
    })
}

pub(crate) fn until(done: impl FnMut() -> bool) -> bool {
    until_within(WAIT, done)
}

fn until_within(wait: Duration, mut done: impl FnMut() -> bool) -> bool {
    let end = std::time::Instant::now() + wait;
    while !done() {
        if std::time::Instant::now() > end {
            return false;
        }
        std::thread::sleep(LOOK);
    }
    true
}

/// Ends the bridge that serves `state`, if one does.
///
/// # Errors
///
/// It cannot be asked, or it goes on.
pub fn stop(state: &Path) -> Result<(), String> {
    if claim(state).is_ok() {
        return Ok(());
    }
    std::fs::write(state.join(STOP_FILE), b"").map_err(|e| format!("the bridge could not be asked to end: {e}"))?;
    if until(|| claim(state).is_ok()) {
        return Ok(());
    }
    // drop: the question is taken back, nobody has read it
    let _: Asked = take_stop(state)?;
    // one of before: it knows no such question
    Err(match read_running(state) {
        Some(one) => format!("an older azul-bridge serves: end the process {} first", one.pid),
        None => String::from("the bridge does not end"),
    })
}

/// Starts `program` serving `state`, apart from this one, and waits until it serves.
///
/// # Errors
///
/// It cannot be started, or it ended or was silent: the last line it wrote.
pub fn start(program: &crate::autostart::Program, state: &Path) -> Result<(), String> {
    // drop: the question was for a bridge that has ended
    let _: Asked = take_stop(state)?;
    let path = state.join("bridge.log");
    let log = std::fs::File::create(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let env = Env::WholeOfThePerson { because: "it is this program again, and it reads the same variables" };
    let run = Run::new(Program::file(&program.file), program.args(state), env, Time::NoLimit { because: "it serves until the person ends it" });
    let (tell, end) = channel();
    // drop: nobody waits for its end any more
    let number = run.err(Output::File(log)).leave(move |how| drop(tell.send(how))).map_err(|e| e.to_string())?;
    let mut ended = false;
    let serves = until(|| {
        ended = ended || !matches!(end.try_recv(), Err(TryRecvError::Empty));
        // Not `running`: it takes the lock for a moment, and the bridge that starts would find it taken.
        ended || read_running(state).is_some_and(|one| one.pid == number)
    });
    if serves && !ended {
        return Ok(());
    }
    // the login item was faster
    if matches!(now(state), Now::Serves(_)) {
        return Ok(());
    }
    if !ended {
        return Err(match Process::of(number).map(|child| child.end(What::ItsGroup)) {
            Ok(Ended::Told | Ended::Gone) => String::from("the bridge did not start in time"),
            Ok(Ended::NoGroup | Ended::NotItsGroup | Ended::Failed(_)) | Err(_) => format!("the bridge did not start in time, and the process {number} could not be ended"),
        });
    }
    let said = std::fs::read_to_string(&path).map_err(|e| format!("the bridge did not start ({}: {e})", path.display()))?;
    Err(said.lines().last().unwrap_or("the bridge did not start").trim_start_matches("azul-bridge: ").to_string())
}

#[cfg(test)]
mod tests {
    use azul_storage::testing::TempDir;

    use super::*;

    /// A second `serve` of the same state folder is refused and names the process that serves
    /// and its ports; once that one ends, the lock is free (the OS drops it with its process, so
    /// a crash leaves nothing to clear).
    #[test]
    fn a_second_serve_is_refused_and_names_the_one_running() {
        let dir = TempDir::new("bridge-single");
        let first = claim(&dir.0).expect("the first serve");
        assert_eq!(now(&dir.0), Now::Starting, "it has not said yet that it serves");
        let one = Running { pid: 4242, imap: 1143, smtp: 1025, dav: 1180, pim: 1181, started: 1_790_843_400 };
        first.announce(&one).unwrap();
        let second = claim(&dir.0).expect_err("the second is refused");
        assert!(second.contains("4242") && second.contains("1143"), "{second}");
        assert_eq!(now(&dir.0), Now::Serves(one));
        drop(first);
        assert_eq!(now(&dir.0), Now::Free, "nobody serves");
        let next = claim_to_serve(&dir.0).expect("free once the first ends");
        assert_eq!(now(&dir.0), Now::Starting, "the word of the first is gone");
        drop(next);
    }

    /// "Send first": the bridge ends when nothing is left, and says what is left when it goes on.
    #[test]
    fn a_bridge_that_is_to_send_first_ends_or_says_what_is_left() {
        let dir = TempDir::new("bridge-send-first");
        let bridge = |left: Option<Waiting>| {
            let state = dir.0.clone();
            let held = claim(&state).expect("it serves");
            std::thread::spawn(move || {
                while take_stop(&state) != Ok(Asked::SendThenStop) {
                    std::thread::sleep(Duration::from_millis(20));
                }
                match left {
                    Some(left) => {
                        say_left(&state, &left).unwrap();
                        Some(held)
                    }
                    None => None,
                }
            })
        };
        let left = Waiting { mails: 2, why: String::from("no answer") };
        let serving = bridge(Some(left.clone()));
        assert_eq!(send_then_stop(&dir.0), Ok(Sent::Left(left)));
        assert!(claim(&dir.0).is_err(), "it goes on");
        drop(serving.join().unwrap());
        let serving = bridge(None);
        assert_eq!(send_then_stop(&dir.0), Ok(Sent::AllAndStopped), "the answer of before is no answer now");
        assert!(serving.join().unwrap().is_none());
    }

    /// "Send first" took too long and the person pressed Cancel: the bridge stays on when the mail is out, now and at the next start.
    #[test]
    fn a_bridge_whose_person_takes_send_first_back_goes_on() {
        let dir = TempDir::new("bridge-go-on");
        let held = claim(&dir.0).expect("it serves");
        std::fs::write(dir.0.join(STOP_FILE), SEND_FIRST).unwrap();
        assert_eq!(take_stop(&dir.0), Ok(Asked::SendThenStop), "it begins to send");
        assert_eq!(all_sent(&dir.0), AllSent::End);
        go_on(&dir.0).expect("told");
        assert_eq!(all_sent(&dir.0), AllSent::GoOn);
        // before the bridge has seen the question: there is none any more
        std::fs::write(dir.0.join(STOP_FILE), SEND_FIRST).unwrap();
        go_on(&dir.0).expect("told");
        assert_eq!(take_stop(&dir.0), Ok(Asked::GoOn));
        // pressed "turn off" while it was sending: that stands
        std::fs::write(dir.0.join(STOP_FILE), b"").unwrap();
        assert_eq!(all_sent(&dir.0), AllSent::End);
        drop(held);
        go_on(&dir.0).expect("it has ended");
        assert_eq!(take_stop(&dir.0), Ok(Asked::Nothing));
    }

    /// A bridge that is asked to end takes the question with it, so that the next one is not ended by it.
    #[test]
    fn a_bridge_ends_when_it_is_asked_to() {
        let dir = TempDir::new("bridge-stop");
        stop(&dir.0).expect("nobody serves");
        assert_eq!(take_stop(&dir.0), Ok(Asked::Nothing), "nobody was asked");
        let state = dir.0.clone();
        let held = claim(&state).expect("it serves");
        let serving = std::thread::spawn(move || {
            while take_stop(&state) != Ok(Asked::Stop) {
                std::thread::sleep(Duration::from_millis(20));
            }
            drop(held);
        });
        stop(&dir.0).expect("it ended");
        serving.join().unwrap();
        assert_eq!(take_stop(&dir.0), Ok(Asked::Nothing));
        std::fs::create_dir(dir.0.join(STOP_FILE)).unwrap();
        assert!(take_stop(&dir.0).is_err(), "a question that stays is said");
    }
}
