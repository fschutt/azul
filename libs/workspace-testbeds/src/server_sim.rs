//! A server the app can look at over SSH, for the tests of the monitoring. It is a [`Machine`]
//! (the commands of `/proc`, `df`, `systemctl`, `ss`) behind the SSH seam of the app, with the mail
//! server's queue and certificate, and the status of the mail to the drive.
//!
//! The history timer runs the REAL code: `azdrive monitor sample` reads the machine through the
//! script of `azlin_metrics::host`, reads a real spool folder, and writes a real ring file in a folder
//! of the test; `azdrive monitor dump` and `check` read that file. What the app sends over SSH is
//! recognised by what the script says (a dump, a check, the install of the timer, the look at the mail
//! server, the look at the mail to the drive, the look at the machine); anything else is answered with
//! exit 127, the shell's "command not found". The scripts are not run by a shell: the machine
//! answers the commands they hold (see [`crate::host_sim`]).
//!
//! Simulated from the public documentation of the commands, 2026-12-09, and from the contract of the
//! two other sides of `azdrive` (`status --json`). Not compared with a live server. Where it differs
//! from a real one (the README repeats this list):
//!
//! - The timer runs on the minute: `OnUnitInactiveSec=60` would run it 60 seconds after the last run
//!   ended, which drifts by the seconds a run takes. The simulator wakes it at every minute mark, so a
//!   test can say "at 10:03".
//! - The Stalwart tool is a line of the script (`cli query QueuedMessage ...`); the simulator knows
//!   the object `QueuedMessage` and prints one JSON line per queued message. A server whose tool does
//!   not know the object is [`Mail::cli_knows_queue`] `false`. Whether Stalwart 1.x names the object
//!   so has NOT been checked against a live server.
//! - The certificate is the one the server shows on port 443; the simulator keeps only its end date.
//! - `sudo` always works and `runuser` always finds its user: the guard lines of the scripts are
//!   answered from [`Program`] and the state of the user, not run.
//! - There is no network between the app and the server but the one this value stands for: when the
//!   server is set down, every call is an error, and no port answers.

use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, UNIX_EPOCH},
};

use azdrive_cli::{
    monitor::{self, units, Parts, Runner},
    status::Status,
    time::Clock,
};
use azworkspace_core::{
    ssh::{HostKey, Output, SshTransport, Target},
    stalwart_ssh::Reach,
    words::{Outcome, Words},
};

use crate::host_sim::Machine;

/// The program `azdrive` on the server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Program {
    /// This version: it knows `monitor`.
    Current,
    /// An older one: it does not know `monitor` (it prints a usage line and exits 64).
    Old,
    /// Not installed.
    Missing,
}

/// The mail server's side of the look.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mail {
    /// Messages in the queue.
    pub queue: u32,
    /// The end of the certificate, seconds since 1970.
    pub cert_end: u64,
    pub cli_knows_queue: bool,
}

/// The mail to the drive: the status the sync side writes, and the counts the deliver side keeps.
#[derive(Clone, Debug)]
pub struct Drive {
    pub status: Status,
    pub verified: u64,
    pub deleted: u64,
    pub kept: u64,
    pub failed: u64,
}

struct Inner {
    machine: Machine,
    reachable: bool,
    program: Program,
    user: bool,
    timer: bool,
    mail: Mail,
    drive: Drive,
    blocked: BTreeSet<u16>,
    /// Every script the app sent, in order.
    calls: Vec<String>,
    /// The text of the unit and the timer the install wrote.
    written: Vec<(String, String)>,
    /// Text to answer a look at the machine with, instead of the machine's own.
    garbled: Option<String>,
}

/// One server.
#[derive(Clone)]
pub struct ServerSim {
    inner: Arc<Mutex<Inner>>,
    state: PathBuf,
    spool: PathBuf,
}

fn lock(inner: &Arc<Mutex<Inner>>) -> std::sync::MutexGuard<'_, Inner> {
    inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

struct SimClock(Arc<Mutex<Inner>>);

impl Clock for SimClock {
    fn now(&self) -> u64 {
        lock(&self.0).machine.now
    }
}

struct SimRunner(Arc<Mutex<Inner>>);

impl Runner for SimRunner {
    fn run(&self, script: &str) -> Result<String, String> {
        Ok(lock(&self.0).machine.run_look(script))
    }
}

/// Whether the app can open a port of the server from outside: it listens on an address that is
/// not the loopback, no firewall closes it, and the server is up.
#[derive(Clone)]
pub struct SimReach(Arc<Mutex<Inner>>);

impl Reach for SimReach {
    fn can_connect(&self, _host: &str, port: u16) -> bool {
        let g = lock(&self.0);
        g.reachable && !g.blocked.contains(&port) && g.machine.listening.get(&port).is_some_and(|a| !a.starts_with("127."))
    }
}

impl ServerSim {
    /// A server that was started a day before `now`, with `dir` for the ring file and the spool
    /// folder. The timer is not installed yet ([`ServerSim::with_timer`]).
    ///
    /// # Panics
    ///
    /// When the folders cannot be made.
    #[must_use]
    pub fn new(dir: &Path, now: u64) -> ServerSim {
        let state = dir.join("monitor");
        let spool = dir.join("spool");
        fs::create_dir_all(&state).expect("state folder");
        fs::create_dir_all(&spool).expect("spool folder");
        let mut status = Status::new(now, now - 3600, 4242);
        status.state = "idle".to_string();
        let inner = Inner {
            machine: Machine::server(now),
            reachable: true,
            program: Program::Current,
            user: false,
            timer: false,
            mail: Mail { queue: 0, cert_end: now + 60 * 86_400, cli_knows_queue: true },
            drive: Drive { status, verified: 0, deleted: 0, kept: 0, failed: 0 },
            blocked: BTreeSet::new(),
            calls: Vec::new(),
            written: Vec::new(),
            garbled: None,
        };
        ServerSim { inner: Arc::new(Mutex::new(inner)), state, spool }
    }

    /// The timer is installed and enabled from the start.
    #[must_use]
    pub fn with_timer(self) -> ServerSim {
        {
            let mut g = lock(&self.inner);
            g.user = true;
            g.timer = true;
        }
        self
    }

    /// The folder of the ring file.
    #[must_use]
    pub fn state_dir(&self) -> &Path {
        &self.state
    }

    /// The spool folder.
    #[must_use]
    pub fn spool_dir(&self) -> &Path {
        &self.spool
    }

    /// The reach of the ports from outside.
    #[must_use]
    pub fn reach(&self) -> SimReach {
        SimReach(self.inner.clone())
    }

    /// The machine's clock.
    #[must_use]
    pub fn now(&self) -> u64 {
        lock(&self.inner).machine.now
    }

    /// Changes the machine.
    pub fn machine<R>(&self, f: impl FnOnce(&mut Machine) -> R) -> R {
        f(&mut lock(&self.inner).machine)
    }

    /// Changes the mail server's side.
    pub fn mail<R>(&self, f: impl FnOnce(&mut Mail) -> R) -> R {
        f(&mut lock(&self.inner).mail)
    }

    /// Changes the mail to the drive.
    pub fn drive<R>(&self, f: impl FnOnce(&mut Drive) -> R) -> R {
        f(&mut lock(&self.inner).drive)
    }

    /// The server does not answer (or answers again). No port answers either.
    pub fn set_reachable(&self, reachable: bool) {
        lock(&self.inner).reachable = reachable;
    }

    /// Closes a port to the outside, the way a firewall does, while the service keeps listening.
    pub fn block_port(&self, port: u16) {
        lock(&self.inner).blocked.insert(port);
    }

    /// Opens a blocked port again.
    pub fn unblock_port(&self, port: u16) {
        lock(&self.inner).blocked.remove(&port);
    }

    /// Which program `azdrive` is on the server.
    pub fn set_program(&self, program: Program) {
        lock(&self.inner).program = program;
    }

    /// Answer a look at the machine with this text instead of the machine's.
    pub fn garble(&self, text: Option<&str>) {
        lock(&self.inner).garbled = text.map(str::to_string);
    }

    /// Every script the app sent so far.
    #[must_use]
    pub fn calls(&self) -> Vec<String> {
        lock(&self.inner).calls.clone()
    }

    /// The files the install of the timer wrote: `(file name, text)`.
    #[must_use]
    pub fn written(&self) -> Vec<(String, String)> {
        lock(&self.inner).written.clone()
    }

    /// Whether the timer is installed and enabled.
    #[must_use]
    pub fn timer_on(&self) -> bool {
        lock(&self.inner).timer
    }

    /// Puts a sealed file in the spool folder, `age` seconds old, and `acked` when its upload was
    /// read back.
    ///
    /// # Panics
    ///
    /// When the folder cannot be written.
    pub fn put_spool(&self, name: &str, size: usize, age: u64, acked: bool) {
        let at = self.now().saturating_sub(age);
        let make = |file: String, bytes: usize| {
            let path = self.spool.join(file);
            fs::write(&path, vec![b'x'; bytes]).expect("spool file");
            let handle = fs::OpenOptions::new().write(true).open(&path).expect("open");
            handle.set_modified(UNIX_EPOCH + Duration::from_secs(at)).expect("set mtime");
        };
        make(format!("{name}.azx"), size);
        if acked {
            make(format!("{name}.ack"), 0);
        }
    }

    /// Puts the note of a file that could not be done in the spool folder.
    ///
    /// # Panics
    ///
    /// When the folder cannot be written.
    pub fn fail_spool(&self, name: &str) {
        fs::write(self.spool.join(format!("{name}.err")), b"sealing failed").expect("spool note");
    }

    // ---- time and the timer ----

    fn parts(&self) -> Parts {
        Parts { clock: Box::new(SimClock(self.inner.clone())), runner: Box::new(SimRunner(self.inner.clone())) }
    }

    fn flags(&self) -> Vec<String> {
        let mut args = vec!["--state".to_string(), self.state.display().to_string()];
        args.extend(["--spool".to_string(), self.spool.display().to_string()]);
        args
    }

    /// One run of `azdrive monitor sample`, as the unit runs it.
    ///
    /// # Panics
    ///
    /// When the arguments of the unit do not parse (they are the program's own).
    pub fn sample(&self) -> monitor::Output {
        let mut args: Vec<String> = vec!["sample".to_string()];
        args.extend(self.flags());
        args.extend(["--mail", "--unit", "stalwart.service", "--unit", "azlin-deliver.service", "--unit", "azlin-sync.service"].iter().map(|a| (*a).to_string()));
        let command = monitor::parse(&args).expect("the arguments of the unit parse");
        monitor::execute(&command, &self.parts())
    }

    /// Lets time pass up to `target` (seconds since 1970). The timer, when it is on, runs at every
    /// minute mark on the way, and the machine's counters move on between.
    pub fn advance_to(&self, target: u64) {
        loop {
            let (now, timer, program) = {
                let g = lock(&self.inner);
                (g.machine.now, g.timer, g.program)
            };
            let next = (now / 60 + 1) * 60;
            if next > target {
                break;
            }
            lock(&self.inner).machine.advance(next - now);
            if timer && program == Program::Current {
                let _ = self.sample();
            }
        }
        let mut g = lock(&self.inner);
        let now = g.machine.now;
        if now < target {
            g.machine.advance(target - now);
        }
    }

    /// Lets `minutes` pass, a minute at a time; `before` runs before each minute (it may change the
    /// machine, the mail or the drive).
    pub fn minutes(&self, minutes: u64, mut before: impl FnMut(&ServerSim, u64)) {
        for minute in 0..minutes {
            before(self, minute);
            let target = self.now() + 60;
            self.advance_to(target);
        }
    }

    // ---- what the app sends ----

    fn monitor_args(script: &str, word: &str) -> Option<Vec<String>> {
        let at = script.find(&format!("monitor {word}"))?;
        let rest = &script[at + "monitor ".len()..];
        let line = rest.lines().next().unwrap_or("");
        let args: Vec<String> = line.split_whitespace().take_while(|t| !t.starts_with("2>") && *t != "||" && *t != "|" && *t != ">").map(str::to_string).collect();
        Some(args)
    }

    fn run_monitor(&self, args: Vec<String>) -> Output {
        let mut args = args;
        args.extend(self.flags());
        match monitor::parse(&args) {
            Ok(command) => {
                let done = monitor::execute(&command, &self.parts());
                Output { code: done.code, stdout: done.stdout, stderr: done.stderr, ..Output::default() }
            }
            Err(usage) => Output { code: 64, stderr: usage, ..Output::default() },
        }
    }

    fn answer(&self, script: &str) -> Output {
        let (program, user, garbled) = {
            let g = lock(&self.inner);
            (g.program, g.user, g.garbled.clone())
        };
        let said = |stdout: &str| Output { stdout: stdout.to_string(), ..Output::default() };
        if script.contains("print-unit | $SUDO tee") {
            return self.install(program);
        }
        if script.contains("monitor dump") || script.contains("monitor check") {
            // the guard lines of the script, then the program (or its fallback)
            if program == Program::Missing {
                return said("AZ-SAMPLER=missing\n");
            }
            if !user {
                return said("AZ-SAMPLER=none\n");
            }
            if program == Program::Old {
                return said("AZ-SAMPLER=old\n");
            }
            let word = if script.contains("monitor dump") { "dump" } else { "check" };
            let args = ServerSim::monitor_args(script, word).unwrap_or_default();
            return self.run_monitor(args);
        }
        if script.contains("AZ-BEGIN") || script.contains("p stat1;") {
            if let Some(text) = garbled {
                return said(&text);
            }
            return said(&lock(&self.inner).machine.run_look(script));
        }
        if script.contains("QueuedMessage") {
            let g = lock(&self.inner);
            let queue = if g.mail.cli_knows_queue { g.mail.queue.to_string() } else { "unknown".to_string() };
            return said(&format!("QUEUE={queue}\nCERT_END={}\nNOW={}\n", g.mail.cert_end, g.machine.now));
        }
        if script.contains("AZ-DRIVE=") {
            return self.drive_status(program);
        }
        Output { code: 127, stderr: "sh: command not found\n".to_string(), ..Output::default() }
    }

    fn install(&self, program: Program) -> Output {
        let fail = |code: i32, what: &str| Output { code, stderr: format!("AZ-ERROR={what}\n"), ..Output::default() };
        match program {
            Program::Missing => return fail(20, "program-missing"),
            Program::Old => return fail(21, "program-old"),
            Program::Current => {}
        }
        let mut g = lock(&self.inner);
        g.user = true;
        g.timer = true;
        g.written = vec![("azlin-monitor.service".to_string(), units::SERVICE.to_string()), ("azlin-monitor.timer".to_string(), units::TIMER.to_string())];
        Output { stdout: "AZ-STATE=changed\n".to_string(), ..Output::default() }
    }

    fn drive_status(&self, program: Program) -> Output {
        if program == Program::Missing {
            return Output { stdout: "AZ-DRIVE=missing\n".to_string(), ..Output::default() };
        }
        let g = lock(&self.inner);
        let upload = serde_json::to_string(&g.drive.status).unwrap_or_default();
        let deliver = serde_json::json!({
            "mailboxes": [{"address": "anna@example.org", "counts": {"seen": 0, "sealed": 0, "verified": g.drive.verified, "deleted": g.drive.deleted, "kept": g.drive.kept, "skipped": 0, "failed": g.drive.failed}}]
        });
        let stdout = format!("AZ-DRIVE=ok\nAZ-UPLOAD-BEGIN\n{upload}\nAZ-UPLOAD-END\nAZ-DELIVER-BEGIN\n{deliver}\nAZ-DELIVER-END\n");
        Output { stdout, ..Output::default() }
    }
}

impl SshTransport for ServerSim {
    fn scan_host_key(&self, _host: &str, _port: u16) -> Outcome<HostKey> {
        Err(Words::new("azworkspace-ssh-failed"))
    }

    fn run(&self, _target: &Target, script: &str, _timeout: Duration) -> Outcome<Output> {
        {
            let mut g = lock(&self.inner);
            if !g.reachable {
                return Err(Words::new("azworkspace-ssh-failed"));
            }
            g.calls.push(script.to_string());
        }
        Ok(self.answer(script))
    }
}
