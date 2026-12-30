//! A server that the app can ask for its graphs, for the tests of the monitoring. It is a [`Machine`]
//! (what `/proc`, `df`, `systemctl` and `ss` say), with the mail server's queue and certificate, and the status of the mail to the drive.
//!
//! It answers the orders of the app ([`Asks`]). A look at the machine and the history timer run the REAL code: both look through
//! `azlin_metrics::host::look`, the timer writes a real ring file in a folder of the test with `azdrive monitor sample`, and
//! `azdrive monitor dump` and `check` read that file. The signature of the orders, and what `azlin-root` does with them on a real server, are
//! tested there and not here.
//!
//! Simulated from the public documentation of the commands, 2026-12-09, and from the contract of the
//! two other sides of `azdrive` (`status --json`). Not compared with a live server. Where it differs
//! from a real one (the README repeats this list):
//!
//! - The timer runs on the minute: `OnUnitInactiveSec=60` would run it 60 seconds after the last run
//!   ended, which drifts by the seconds a run takes. The simulator wakes it at every minute mark, so a
//!   test can say "at 10:03".
//! - The queue of the mail server is a number that the test sets.
//! - The certificate is the one the server shows on port 443; the simulator keeps only its end date.
//! - Nothing is beyond the server: no name has an answer, and no other mail server can be called.
//! - There is no network between the app and the server but the one this value stands for: when the
//!   server is set down, every order is an error, and no port answers.

use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, UNIX_EPOCH},
};

use azdrive_cli::{
    monitor::{self, units, Parts},
    status::Status,
    time::Clock,
};
use azworkspace_core::{
    metrics::{
        export::civil,
        host::{self, Got, Machine as _, Paper, Question, Role, UnitName, MAIL_UNITS},
        Limits,
    },
    server_orders::{
        drive::{Looked, Runs, Service, Services},
        watch::{self, Asks, Done, History, Knock, Measured, Order, Reputation, Timer},
        Seen,
    },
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
    /// Whether the mail server says how long its queue is.
    pub says_queue: bool,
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
    /// The text of the unit and the timer that [`Order::SetTimer`] wrote.
    written: Vec<(String, String)>,
    /// Numbers to answer a look at the machine with, instead of the machine's own.
    garbled: Option<Vec<Measured>>,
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

struct SimMachine(Arc<Mutex<Inner>>);

impl host::Machine for SimMachine {
    fn read(&mut self, paper: Paper) -> Got {
        lock(&self.0).machine.read(paper)
    }

    fn ask(&mut self, question: &Question) -> Got {
        lock(&self.0).machine.ask(question)
    }

    fn wait(&mut self) {
        lock(&self.0).machine.wait();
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
            mail: Mail { queue: 0, cert_end: now + 60 * 86_400, says_queue: true },
            drive: Drive { status, verified: 0, deleted: 0, kept: 0, failed: 0 },
            blocked: BTreeSet::new(),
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

    /// Answer a look at the machine with these numbers instead of the machine's.
    pub fn garble(&self, numbers: Option<Vec<Measured>>) {
        lock(&self.inner).garbled = numbers;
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
        Parts { clock: Box::new(SimClock(self.inner.clone())), machine: Box::new(SimMachine(self.inner.clone())) }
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
        args.push("--mail".to_string());
        args.extend(MAIL_UNITS.iter().flat_map(|unit| ["--unit".to_string(), (*unit).to_string()]));
        let command = monitor::parse(&args).expect("the arguments of the unit parse");
        monitor::execute(&command, &mut self.parts())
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

    // ---- the orders of the app ----

    /// What `azdrive monitor` prints when `azlin-root` starts it with these words.
    fn monitor(&self, words: &[&str]) -> Outcome<String> {
        let mut args: Vec<String> = words.iter().map(|word| (*word).to_string()).collect();
        args.extend(self.flags());
        let command = monitor::parse(&args).map_err(|_| watch::unreadable())?;
        Ok(monitor::execute(&command, &mut self.parts()).stdout)
    }

    fn look_at_machine(&self, server: watch::Server) -> Vec<Measured> {
        let garbled = lock(&self.inner).garbled.clone();
        let (role, units) = match server {
            watch::Server::Mail => (Role::Mail, MAIL_UNITS.iter().filter_map(|name| UnitName::new(name).ok()).collect()),
            watch::Server::Other => (Role::Other, Vec::new()),
        };
        let look = || host::look(&mut SimMachine(self.inner.clone()), role, &units, &Limits::default()).into_iter().map(Into::into).collect();
        garbled.unwrap_or_else(look)
    }

    fn look_at_mail(&self) -> watch::Mail {
        let g = lock(&self.inner);
        watch::Mail {
            waiting: if g.mail.says_queue { Seen::Known(u64::from(g.mail.queue)) } else { Seen::NotKnown },
            certificate_ends: Seen::Known(as_openssl(g.mail.cert_end).as_str().into()),
            now: Seen::Known(g.machine.now),
        }
    }

    fn history(&self, since: u64) -> Outcome<History> {
        let (program, user) = self.program_and_user();
        Ok(match (program, user) {
            (Program::Missing, _) => History::NoProgram,
            (_, false) => History::NoTimer,
            (Program::Old, true) => History::OldProgram,
            (Program::Current, true) => History::Page(self.monitor(&["dump", "--since", &since.to_string(), "--bytes", "700000"])?),
        })
    }

    fn timer(&self) -> Outcome<Timer> {
        let (program, user) = self.program_and_user();
        let printed = match (program, user) {
            (Program::Missing, _) => return Ok(Timer::NoProgram),
            (_, false) => return Ok(Timer::NoTimer),
            (Program::Old, true) => return Ok(Timer::OldProgram),
            (Program::Current, true) => self.monitor(&["check"])?,
        };
        let value = |name: &str| printed.lines().find_map(|line| line.strip_prefix(name));
        match (value("STATE="), value("NEWEST=").and_then(|newest| newest.parse().ok())) {
            (Some("none"), _) => Ok(Timer::Empty),
            (Some("stale"), Some(newest)) => Ok(Timer::Stale { newest }),
            (Some("ok"), Some(newest)) => Ok(Timer::Alive { newest }),
            (Some(_) | None, _) => Err(watch::unreadable()),
        }
    }

    fn program_and_user(&self) -> (Program, bool) {
        let g = lock(&self.inner);
        (g.program, g.user)
    }

    fn install(&self) -> Outcome<Done> {
        let mut g = lock(&self.inner);
        match g.program {
            Program::Missing => return Err(Words::new("azworkspace-monitor-install-no-program")),
            Program::Old => return Err(Words::new("azworkspace-monitor-install-old-program")),
            Program::Current => {}
        }
        g.user = true;
        g.timer = true;
        g.written = vec![("azlin-monitor.service".to_string(), units::SERVICE.to_string()), ("azlin-monitor.timer".to_string(), units::TIMER.to_string())];
        Ok(Done::TimerSet)
    }

    fn is_reachable(&self) -> Outcome<()> {
        if lock(&self.inner).reachable {
            Ok(())
        } else {
            Err(Words::new("azworkspace-ssh-failed"))
        }
    }
}

/// A time as `openssl x509 -enddate` prints it: `Mar  9 10:00:00 2027 GMT`.
fn as_openssl(time: u64) -> String {
    static MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let (year, month, day, hour, minute, second) = civil(i64::try_from(time).expect("a time of this age"));
    format!("{} {day:>2} {hour:02}:{minute:02}:{second:02} {year} GMT", MONTHS[month as usize - 1])
}

impl Asks for ServerSim {
    fn watch(&self, order: Order) -> Outcome<Done> {
        self.is_reachable()?;
        match order {
            Order::Look { server } => Ok(Done::Looked(self.look_at_machine(server))),
            Order::LookMail { host: _ } => Ok(Done::Mail(self.look_at_mail())),
            Order::LookReputation { names, domain: _ } => {
                Ok(Done::Reputation(Reputation { names: vec![Seen::NotKnown; names.len()], deliveries: Seen::NotKnown, reports: Seen::NotKnown }))
            }
            Order::Knock { hosts } => Ok(Done::Knocked(vec![Knock::TimedOut; hosts.len()])),
            Order::History { since } => self.history(since).map(Done::History),
            Order::Timer => self.timer().map(Done::Timer),
            Order::SetTimer => self.install(),
        }
    }

    fn look_drive(&self) -> Outcome<Looked> {
        self.is_reachable()?;
        let g = lock(&self.inner);
        match g.program {
            Program::Missing => return Ok(Looked::NoProgram),
            Program::Current | Program::Old => {}
        }
        let sends = serde_json::to_string(&g.drive.status).expect("a status is JSON");
        let reads = serde_json::json!({
            "mailboxes": [{"address": "anna@example.org", "counts": {"seen": 0, "sealed": 0, "verified": g.drive.verified, "deleted": g.drive.deleted, "kept": g.drive.kept, "skipped": 0, "failed": g.drive.failed}}]
        });
        let service = |status: String| Service { runs: Seen::Known(Runs::Yes), status: Seen::Known(status) };
        Ok(Looked::There(Box::new(Services { reads: service(reads.to_string()), sends: service(sends), record: Seen::NotKnown, now: Seen::Known(g.machine.now), version: Seen::Known("azdrive 0.5.0".into()) })))
    }
}
