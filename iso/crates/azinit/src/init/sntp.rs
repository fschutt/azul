//! Sets the clock with SNTP (RFC 4330): one UDP exchange per server address. TLS to Turso and to the
//! other nodes needs a correct clock before anything else, and [`start`] sets it without holding
//! the boot, then keeps it from drifting.
//!
//! A server name can resolve to many addresses (a pool), so at most [`MAX_ADDRS`] of them are asked
//! in turn. An answer counts only if it comes from the address we asked (the socket is connected)
//! and echoes the random transmit timestamp of our request, which makes a spoofed answer hard
//! (`parse::sntp_stamps` checks that and the rest of the packet).
//!
//! init does not read the packets: a program without rights does, one for each packet ([`super::net_reader`]). It says when the server got the question and when it
//! answered, and init judges these two numbers against its own clock ([`parse::Stamps::judged`]). The names of the servers are looked up in the same way
//! ([`super::lookup`]).
//!
//! One answer is not trusted to move the clock (REVIEW28 B7-7: the clock followed the first server
//! that answered, so an on-path attacker or one falseticker of a pool could walk it a year at a
//! time). A sync collects the answers of up to [`SERVERS_ASKED`] distinct addresses and sets the
//! clock to the time at least two of them agree on within a second ([`agree`]), the answers taken
//! at different moments brought to the same one ([`Answer::at`]: a dead address between two live
//! ones costs seconds). A single answer sets it only when it is within [`LONE_ANSWER_STEP`] of the
//! clock, or when the clock is dead (before `parse::local_floor`: it knows no better). The first
//! sync of a boot may move a dead RTC far, a clock that looks sane two days; every later one at
//! most an hour (`parse::Step`), and a refused step is said (`time_step_refused`) and leaves the
//! sync failing, which pauses the leader's retention and opens the `time-sync` alert
//! (X-DELTA-NODE-INIT-16).
//!
//! A server that has not joined a cluster yet has nothing that a wrong clock could call old, so its clock may move by any time (`Step::BeforeTheJoin`, S0674). An
//! example: a new computer whose clock stands three days ahead. Two time servers agree, and the clock follows them. That they agree is no proof: whoever sits on
//! the way to the internet answers for all of them. That is why it is only done before the join, and why [`time_status`] says by how much the clock was moved: a
//! person sees that and looks at the computer.

use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::time::{Duration, Instant};

use azlin_proto::units::{NodeClock, UnixSecs};

use super::data_disk::Joined;
use super::parse::{self, SntpReject, Stamps, Step};
use super::status::Phase;
use crate::{initlog, initwarn};

/// The most addresses of one server name that are asked.
const MAX_ADDRS: usize = 4;
/// The distinct addresses whose answers one round collects.
const SERVERS_ASKED: usize = 3;
/// Two answers within this of each other are the same time.
const AGREE_WITHIN: i128 = parse::NANOS;
/// How far from the clock one lone answer may be and still set it: ten seconds. Two servers are
/// asked for anything bigger; a clock one server alone would move by an hour was the on-path
/// attacker's step (X-DELTA-NODE-INIT-16).
const LONE_ANSWER_STEP: azlin_proto::units::Secs = azlin_proto::units::Secs::new(10);
/// The first sync of a boot tries this long; s3d does not start before the clock is set or this is
/// over, and nothing else waits for it.
pub const FIRST_SYNC: Duration = Duration::from_secs(90);
/// Whether this server has joined a cluster stands on its disks, so the first sync waits for the first look at them, and this long at most.
const DISKS_FIRST: Duration = Duration::from_secs(20);
/// Until SNTP has set the clock once in this boot, the thread tries again this often.
const RETRY_UNSET: Duration = Duration::from_secs(60);
/// Once it is set, the thread syncs again this often, so the clock does not drift.
const RESYNC: Duration = Duration::from_secs(1800);

/// 64 unpredictable bits for the request's transmit timestamp (the answer must echo them).
pub(super) fn cookie() -> u64 {
    let mut b = [0u8; 8];
    if getrandom::fill(&mut b).is_ok() {
        return u64::from_ne_bytes(b);
    }
    // No getrandom: use std's per-process random hash keys, mixed with the time.
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_i64(crate::util::now());
    h.finish()
}

/// Why one address gave no time.
#[derive(Debug)]
enum Failure {
    /// It did not answer, or the exchange failed (the words say how).
    Silent(String),
    /// It answered well and the time is further from the clock than the step allows.
    Refused(SntpReject),
}

/// The time that `addr` gives, judged by `step` against the clock.
fn query_addr(env: &Env<'_>, addr: SocketAddr, step: Step) -> Result<Answer, Failure> {
    let silent = |e: std::io::Error| Failure::Silent(e.to_string());
    let sock = super::lookup::socket_to(addr).map_err(silent)?;
    sock.set_read_timeout(Some(env.answer_within))
        .map_err(silent)?;
    let sent = cookie();
    let start = Instant::now();
    sock.send(&parse::sntp_request(sent)).map_err(silent)?;
    let mut buf = [0u8; 64];
    let n = sock.recv(&mut buf).map_err(silent)?;
    // the time in the packet is that of this moment, and not of the one at which the program has read it
    let (taken, local) = (Instant::now(), (env.now)());
    let packet = buf.get(..n).unwrap_or(&[]);
    let stamps = (env.read)(packet, sent).map_err(Failure::Silent)?;
    match stamps.judged(local, step) {
        Ok((received, transmit)) => Ok(Answer {
            addr,
            time: parse::answer_time(received, transmit, taken.duration_since(start)),
            taken,
        }),
        Err(too_far @ SntpReject::TooFar { .. }) => Err(Failure::Refused(too_far)),
        Err(bad) => Err(Failure::Silent(bad.to_string())),
    }
}

/// The time at least two of `times` (Unix nanoseconds) agree on: the middle of the largest group
/// of answers that lie within [`AGREE_WITHIN`] of one another, none when no two do. One falseticker
/// among three moves nothing; two that disagree move nothing.
pub fn agree(times: &[i128]) -> Option<i128> {
    let mut sorted = times.to_vec();
    sorted.sort_unstable();
    // the largest window of the sorted answers no wider than the agreement, as (from, to)
    let mut best: Option<(usize, usize)> = None;
    let mut from = 0;
    for to in 1..=sorted.len() {
        let last = *sorted.get(to - 1)?;
        while sorted
            .get(from)
            .is_some_and(|first| last - *first > AGREE_WITHIN)
        {
            from += 1;
        }
        let width = to - from;
        if width >= 2 && best.is_none_or(|(a, b)| width > b - a) {
            best = Some((from, to));
        }
    }
    let (a, b) = best?;
    let group = sorted.get(a..b)?;
    let (low, high) = (
        *group.get(group.len().checked_sub(1)? / 2)?,
        *group.get(group.len() / 2)?,
    );
    Some((low + high) / 2)
}

/// What a round's answers come to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Set the clock to this (Unix nanoseconds).
    Set(i128),
    /// Two answers or more and no two agree: a falseticker or an attacker is among them.
    Disagree,
    /// Fewer than two answers where two are needed (one is enough when it may be trusted alone,
    /// `lone_may_set`): ask again.
    TooFew,
}

/// What the answers `times` of one round mean for the clock; `lone_may_set`: one answer alone may
/// set it (`lone_may_set` of the one there is).
pub fn verdict(times: &[i128], lone_may_set: bool) -> Verdict {
    if let Some(t) = agree(times) {
        return Verdict::Set(t);
    }
    match times {
        [one] if lone_may_set => Verdict::Set(*one),
        [] | [_] => Verdict::TooFew,
        _ => Verdict::Disagree,
    }
}

/// Whether the one answer `answer` (Unix nanoseconds) may set the clock without a second: it is
/// within [`LONE_ANSWER_STEP`] of `local` (Unix seconds) - a lone answer cannot move a clock that
/// works by more than that - or the clock is dead, before `parse::local_floor`, and takes the first
/// good answer there is (a node whose other servers are unreachable would otherwise never get a
/// time to check TLS against; the work order's `a_dead_rtc_takes_the_first_good_answer`).
fn lone_may_set(answer: i128, local: i64) -> bool {
    if local < parse::local_floor() {
        return true;
    }
    let off = answer.saturating_sub(i128::from(local).saturating_mul(parse::NANOS));
    let limit = i128::from(LONE_ANSWER_STEP.get()).saturating_mul(parse::NANOS);
    off.saturating_abs() <= limit
}

/// What a sync remembers: since when it fails, whether it set the clock in this boot, and how far the clock was away.
pub struct SyncState {
    /// Since when no server gave a time the clock may follow (unix seconds by the clock of that
    /// moment; 0 while the last sync worked or before the first).
    failing_since: AtomicI64,
    /// SNTP set the clock in this boot ([`Step::Running`] from then on).
    set_this_boot: AtomicBool,
    /// By how many seconds a sync of this boot moved the clock, the last time that it was more than an hour. 0: it never was.
    moved_by: AtomicI64,
    /// How many seconds the time servers were ahead of the clock when the last sync refused to follow them. 0: it did not refuse.
    refused_by: AtomicI64,
}

impl SyncState {
    pub const fn new() -> SyncState {
        SyncState {
            failing_since: AtomicI64::new(0),
            set_this_boot: AtomicBool::new(false),
            moved_by: AtomicI64::new(0),
            refused_by: AtomicI64::new(0),
        }
    }

    fn step(&self, joined: Joined) -> Step {
        match joined {
            // also after a first sync of this boot: a server may wait for days until somebody names it in a map
            Joined::NotYet => Step::BeforeTheJoin,
            Joined::Yes | Joined::NotKnown => {
                if self.set_this_boot.load(Ordering::Relaxed) {
                    Step::Running
                } else {
                    Step::Boot
                }
            }
        }
    }

    /// The clock was moved by `secs`. A step of less than an hour is what every clock needs now and then.
    fn note_move(&self, secs: i64) {
        self.set_this_boot.store(true, Ordering::Relaxed);
        self.refused_by.store(0, Ordering::Relaxed);
        if secs.unsigned_abs() > parse::MAX_RUNNING_STEP.get() {
            self.moved_by.store(secs, Ordering::Relaxed);
        }
    }

    /// What s3d and the app are told.
    fn status(&self) -> azlin_proto::admin_doc::TimeStatus {
        let secs = |of: &AtomicI64| Some(of.load(Ordering::Relaxed)).filter(|secs| *secs != 0);
        azlin_proto::admin_doc::TimeStatus {
            sync_failed_since: self.failing_since().map(UnixSecs::get),
            moved_by: secs(&self.moved_by),
            refused_by: secs(&self.refused_by),
        }
    }

    fn failing_since(&self) -> Option<UnixSecs<NodeClock>> {
        let v = self.failing_since.load(Ordering::Relaxed);
        (v > 0).then(|| UnixSecs::new(v))
    }
}

impl Default for SyncState {
    fn default() -> Self {
        SyncState::new()
    }
}

/// This run's sync state.
static STATE: SyncState = SyncState::new();

/// Since when the sync fails; none while it works. s3d reports it through init's status file.
pub fn failing_since() -> Option<i64> {
    STATE.failing_since().map(UnixSecs::get)
}

/// What a sync needs of the machine (real here; the tests' own).
pub struct Env<'a> {
    /// The addresses of a server name, or why there are none.
    pub resolve: &'a dyn Fn(&str) -> Result<Vec<SocketAddr>, String>,
    /// The two times in an answer to the request with this number, or why it is none.
    pub read: &'a dyn Fn(&[u8], u64) -> Result<Stamps, String>,
    /// Whether this server has joined a cluster before.
    pub joined: &'a dyn Fn() -> Joined,
    /// Sets the clock to Unix nanoseconds.
    pub set_time: &'a dyn Fn(i128) -> std::io::Result<()>,
    /// The clock, Unix seconds.
    pub now: &'a dyn Fn() -> i64,
    /// Waits between two rounds.
    pub pause: &'a dyn Fn(),
    /// How long one address may take to answer.
    pub answer_within: Duration,
}

/// The addresses of `server`, port 123 (at most [`MAX_ADDRS`]); a name that does not resolve is
/// said, not an empty list (a node without DNS asked nobody and was silent about it).
fn resolve(server: &str) -> Result<Vec<SocketAddr>, String> {
    let all = match server.trim().parse::<IpAddr>() {
        Ok(address) => vec![address],
        Err(_) => super::lookup::addresses(server.trim())?,
    };
    let all = all.into_iter().take(MAX_ADDRS);
    Ok(all.map(|address| SocketAddr::new(address, 123)).collect())
}

/// One good answer: whose it is, the time it gave (Unix nanoseconds, delay-corrected) and when this
/// process took it.
#[derive(Debug, Clone, Copy)]
struct Answer {
    addr: SocketAddr,
    time: i128,
    taken: Instant,
}

impl Answer {
    /// The time this answer gives as of `now`: it was taken `now - taken` ago, and a server's time
    /// moves on. Answers are compared and the clock is set as of one moment, because a dead address
    /// between two live ones costs a whole timeout - 3 s on the machine - and two honest servers
    /// then read 3 s apart as absolute times, `Disagree`, for as long as that went on
    /// (X-DELTA-NODE-INIT-16).
    fn as_of(&self, now: Instant) -> i128 {
        let waited = now.saturating_duration_since(self.taken).as_nanos();
        self.time
            .saturating_add(i128::try_from(waited).unwrap_or(i128::MAX))
    }
}

/// One round: the answers of up to [`SERVERS_ASKED`] distinct addresses of `servers`, those refused
/// for being too far from the clock, and the words of those that were silent.
struct Round {
    answers: Vec<Answer>,
    refused: Vec<(SocketAddr, i64)>,
    silent: Vec<String>,
}

/// The servers in the order they are asked: those named by an address first, then the names, each
/// group in the order node.toml gives. An address needs no name lookup, so whoever answers the
/// node's plain-UDP DNS (or sits on its path at boot) cannot supply its answer; asked after three
/// names, a server given by address was never asked at all, because a round stops at
/// [`SERVERS_ASKED`] answers (X-DELTA-NODE-INIT-16: "one IP-literal server in the agreeing set").
fn asking_order(servers: &[String]) -> Vec<&String> {
    let (literals, names): (Vec<&String>, Vec<&String>) = servers
        .iter()
        .partition(|s| s.trim().parse::<IpAddr>().is_ok());
    literals.into_iter().chain(names).collect()
}

fn collect(env: &Env<'_>, servers: &[String], step: Step) -> Round {
    let mut round = Round {
        answers: Vec::new(),
        refused: Vec::new(),
        silent: Vec::new(),
    };
    let mut asked: Vec<IpAddr> = Vec::new();
    for server in asking_order(servers) {
        let addrs = match (env.resolve)(server) {
            Ok(addrs) => addrs,
            Err(why) => {
                round.silent.push(why);
                continue;
            }
        };
        for addr in addrs {
            if round.answers.len() >= SERVERS_ASKED {
                return round;
            }
            if asked.contains(&addr.ip()) {
                continue;
            }
            asked.push(addr.ip());
            match query_addr(env, addr, step) {
                Ok(answer) => round.answers.push(answer),
                Err(Failure::Refused(SntpReject::TooFar { theirs })) => {
                    round.refused.push((addr, theirs));
                }
                Err(Failure::Refused(other)) => round.silent.push(format!("{addr}: {other}")),
                Err(Failure::Silent(why)) => round.silent.push(format!("{addr}: {why}")),
            }
        }
    }
    round
}

/// What is said of the answers a step rule refused (`step`'s window is the rule's own: the text
/// printed the running window for the first sync's rule too, X-DELTA-NODE-INIT-16).
fn refusal_words(refused: &[(SocketAddr, i64)], ours: i64, step: Step) -> String {
    let window = match step.window() {
        Some(window) => format!("more than {} s away, ", window.get()),
        None => String::new(),
    };
    format!(
        "time_step_refused: {} while this clock says {ours}: {window}the clock stays",
        refused
            .iter()
            .map(|(a, theirs)| format!("{a} says {theirs}"))
            .collect::<Vec<_>>()
            .join(", "),
    )
}

/// Sets the clock from what at least two of `servers` agree on (one is enough when it is within
/// seconds of the clock, or the clock is dead), trying again for `timeout`; whether it did. A step
/// the rule refuses and servers that disagree are said once per call and leave the clock where it
/// is.
pub fn sync_in(env: &Env<'_>, state: &SyncState, servers: &[String], timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    let mut round_no = 0;
    let (mut told_refusal, mut told_disagreement) = (false, false);
    let mut refused_by = 0;
    while Instant::now() < deadline {
        // A heartbeat while the boot waits for SNTP. From the periodic thread it does nothing,
        // because only the main thread's heartbeats count.
        super::watchdog::alive();
        let step = state.step((env.joined)());
        let round = collect(env, servers, step);
        // every answer as of this moment (the clock is set to the agreed time now)
        let decided = Instant::now();
        let times: Vec<i128> = round.answers.iter().map(|a| a.as_of(decided)).collect();
        let lone = match times.as_slice() {
            [one] => lone_may_set(*one, (env.now)()),
            _ => false,
        };
        match verdict(&times, lone) {
            Verdict::Set(t) => {
                let before = (env.now)();
                if let Err(e) = (env.set_time)(t) {
                    initwarn!("sntp: set time: {e}");
                    return false;
                }
                let secs = i64::try_from(t.div_euclid(parse::NANOS)).unwrap_or(0);
                state.note_move(secs.saturating_sub(before));
                initlog!(
                    "sntp: {} server(s) agree: {secs} (was {before}, {:+} s)",
                    round.answers.len(),
                    secs.saturating_sub(before)
                );
                return true;
            }
            Verdict::Disagree if !told_disagreement => {
                told_disagreement = true;
                let said = format!(
                    "sntp: the servers disagree ({}): the clock stays",
                    round
                        .answers
                        .iter()
                        .map(|a| format!(
                            "{} says {}",
                            a.addr,
                            a.as_of(decided).div_euclid(parse::NANOS)
                        ))
                        .collect::<Vec<_>>()
                        .join(", ")
                );
                initwarn!("{said}");
                super::status::note_error(&said);
            }
            Verdict::Disagree | Verdict::TooFew => {}
        }
        if let Some((_, theirs)) = round.refused.first() {
            refused_by = theirs.saturating_sub((env.now)());
        }
        if !told_refusal && !round.refused.is_empty() {
            told_refusal = true;
            let said = refusal_words(&round.refused, (env.now)(), step);
            initwarn!("{said}");
            super::status::note_error(&said);
        }
        if round_no == 0 {
            for why in &round.silent {
                initwarn!("sntp: {why}");
            }
        }
        round_no += 1;
        (env.pause)();
    }
    state.refused_by.store(refused_by, Ordering::Relaxed);
    false
}

/// [`sync_in`], noting the outcome in `state`: a failure starts (or continues) the failing stretch
/// the watcher alerts on, a success ends it and counts the clock as set for this boot. No servers
/// (SNTP off): nothing to note.
pub fn sync_noting(
    env: &Env<'_>,
    state: &SyncState,
    servers: &[String],
    timeout: Duration,
) -> bool {
    if servers.is_empty() {
        return false;
    }
    let ok = sync_in(env, state, servers, timeout);
    let next =
        azlin_proto::alerts::since(state.failing_since().map(UnixSecs::get), !ok, (env.now)());
    state
        .failing_since
        .store(next.map(|t| t.max(1)).unwrap_or(0), Ordering::Relaxed);
    if ok {
        super::status::set_clock_ok();
    }
    ok
}

/// [`sync_noting`] on this machine, which is server `me` when there is a node.toml, and this run's state.
fn sync(servers: &[String], me: Option<u64>, timeout: Duration) -> bool {
    let env = Env {
        resolve: &resolve,
        read: &|packet, sent| super::net_reader::time(packet, sent).map_err(|e| e.to_string()),
        joined: &|| me.map_or(Joined::NotKnown, super::data_disk::joined),
        set_time: &super::sys::set_time,
        now: &crate::util::now,
        pause: &|| std::thread::sleep(Duration::from_secs(2)),
        answer_within: Duration::from_secs(3),
    };
    sync_noting(&env, &STATE, servers, timeout)
}

/// The `time` object of init's status file for s3d: since when the sync fails, None while it
/// works, and how far the clock was away.
pub fn time_status(failing_since: Option<i64>) -> azlin_proto::admin_doc::TimeStatus {
    azlin_proto::admin_doc::TimeStatus {
        sync_failed_since: failing_since,
        ..STATE.status()
    }
}

/// Whether init has looked at the disks in this boot.
fn has_looked_at_the_disks(phase: Phase) -> bool {
    match phase {
        Phase::Kernel | Phase::Config | Phase::Net | Phase::Time => false,
        Phase::Disks | Phase::S3dStarted | Phase::Serving | Phase::Stopping => true,
    }
}

/// Waits for that, and says how long it took.
fn after_the_disks() -> Duration {
    let since = Instant::now();
    while !has_looked_at_the_disks(super::status::phase()) && since.elapsed() < DISKS_FIRST {
        std::thread::sleep(Duration::from_millis(100));
    }
    since.elapsed()
}

/// Sets the clock on a thread of its own, so the boot does not wait for it (REVIEW28 X-AR4-30: the
/// first sync held the main thread for up to 90 s, before the disks, s3d and the firewall's
/// retries): the first sync tries for [`FIRST_SYNC`]; until SNTP has set the clock once, the thread
/// tries again every [`RETRY_UNSET`]; then every [`RESYNC`], so the clock does not drift. `me` is
/// the number of this server.
pub fn start(servers: Vec<String>, me: Option<u64>) {
    let spawned = std::thread::Builder::new()
        .name("sntp".into())
        .spawn(move || {
            // what the disks took is part of the time of the first sync: s3d waits no longer
            let mut waited = after_the_disks();
            loop {
                let first = !STATE.set_this_boot.load(Ordering::Relaxed);
                let within = if first {
                    FIRST_SYNC.saturating_sub(std::mem::take(&mut waited))
                } else {
                    Duration::from_secs(30)
                };
                let ok = sync(&servers, me, within);
                if !ok && !first {
                    initwarn!("sntp: no server answered the periodic sync; the clock runs free");
                }
                std::thread::sleep(if STATE.set_this_boot.load(Ordering::Relaxed) {
                    RESYNC
                } else {
                    RETRY_UNSET
                });
            }
        });
    if let Err(e) = spawned {
        initwarn!("sntp: no sync thread: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::UdpSocket;
    use std::sync::atomic::{AtomicI64, AtomicU32};
    use std::sync::{Arc, Mutex, OnceLock};

    /// Reads in this process. That a program does it on a server is a matter of `tests/locks.rs`.
    fn read_here(packet: &[u8], sent: u64) -> Result<Stamps, String> {
        parse::sntp_stamps(packet, sent).map_err(|e| e.to_string())
    }

    /// A UDP socket on a loopback address of its own (127.0.0.2 and up). The sync asks each IP
    /// address once - it keeps one answer per address - so fakes that all sat on 127.0.0.1, each on a
    /// port of its own, were ONE server to it: the tests that need two or three agreeing servers got
    /// one answer, ran to their timeout and failed (X-DELTA-NODE-INIT-15).
    fn bind_loopback() -> UdpSocket {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        for _ in 0..250 {
            let host = 2 + NEXT.fetch_add(1, Ordering::Relaxed) % 250;
            if let Ok(sock) = UdpSocket::bind(format!("127.0.0.{host}:0")) {
                return sock;
            }
        }
        panic!("no loopback address of the 127.0.0.0/8 range binds");
    }

    /// The time the honest fakes of this process agree on: one reading, so that two of them created
    /// on either side of a second boundary do not differ by exactly the second `agree` allows.
    fn base() -> i64 {
        static BASE: OnceLock<i64> = OnceLock::new();
        *BASE.get_or_init(crate::util::now)
    }

    /// A server answer to `request`: mode 4, stratum 2, `unix` as the transmit time, the request's
    /// transmit timestamp echoed as the originate.
    fn reply(request: &[u8], unix: i64) -> [u8; 48] {
        reply_ns(request, i128::from(unix) * parse::NANOS)
    }

    /// [`reply`] with the fraction of the second: `unix_ns` Unix nanoseconds as the transmit time.
    fn reply_ns(request: &[u8], unix_ns: i128) -> [u8; 48] {
        let mut b = [0u8; 48];
        b[0] = 0x24;
        b[1] = 2;
        b[24..32].copy_from_slice(&request[40..48]);
        let secs = unix_ns.div_euclid(parse::NANOS) as i64 + parse::NTP_UNIX_OFFSET;
        let frac = (unix_ns.rem_euclid(parse::NANOS) << 32) / parse::NANOS;
        let ntp = ((secs as u64 & 0xffff_ffff) << 32) | (frac as u64 & 0xffff_ffff);
        b[40..48].copy_from_slice(&ntp.to_be_bytes());
        b
    }

    /// A fake server on the loopback that answers every request with the time `at()` gives; it
    /// stops when `alive` is dropped.
    struct Fake {
        addr: SocketAddr,
        stop: Arc<AtomicBool>,
        thread: Option<std::thread::JoinHandle<()>>,
    }

    impl Fake {
        fn answering(at: impl Fn() -> i64 + Send + 'static) -> Fake {
            Fake::answering_ns(move || i128::from(at()) * parse::NANOS)
        }

        /// A server whose time (Unix nanoseconds) is whatever `at()` says when the request comes.
        fn answering_ns(at: impl Fn() -> i128 + Send + 'static) -> Fake {
            let sock = bind_loopback();
            sock.set_read_timeout(Some(Duration::from_millis(20)))
                .unwrap();
            let addr = sock.local_addr().unwrap();
            let stop = Arc::new(AtomicBool::new(false));
            let done = stop.clone();
            let thread = std::thread::spawn(move || {
                let mut buf = [0u8; 64];
                while !done.load(Ordering::Relaxed) {
                    if let Ok((n, from)) = sock.recv_from(&mut buf) {
                        if n >= 48 {
                            let _ = sock.send_to(&reply_ns(&buf, at()), from);
                        }
                    }
                }
            });
            Fake {
                addr,
                stop,
                thread: Some(thread),
            }
        }

        /// A server whose time is `offset` seconds from [`base`].
        fn off_by(offset: i64) -> Fake {
            // one time for every request: two honest servers do not differ by a second boundary
            let at = base() + offset;
            Fake::answering(move || at)
        }

        /// A server that never answers.
        fn silent() -> Fake {
            let sock = bind_loopback();
            let addr = sock.local_addr().unwrap();
            let stop = Arc::new(AtomicBool::new(false));
            let done = stop.clone();
            let thread = std::thread::spawn(move || {
                while !done.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(10));
                }
                drop(sock);
            });
            Fake {
                addr,
                stop,
                thread: Some(thread),
            }
        }
    }

    impl Drop for Fake {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
        }
    }

    /// What a test sync saw: the times it set.
    #[derive(Default)]
    struct Seen {
        set: Mutex<Vec<i128>>,
    }

    /// A sync of `servers` (names a, b, c ... map to the fakes' addresses in order) from a clock
    /// that reads `clock` and moves to what is set. (the sync's result, the times set).
    fn run(
        fakes: &[&Fake],
        state: &SyncState,
        clock: &AtomicI64,
        timeout: Duration,
    ) -> (bool, Vec<i128>) {
        run_within(fakes, state, clock, timeout, Duration::from_millis(150))
    }

    /// [`run`] with `answer_within` as the time one address has to answer (a silent one costs it).
    fn run_within(
        fakes: &[&Fake],
        state: &SyncState,
        clock: &AtomicI64,
        timeout: Duration,
        answer_within: Duration,
    ) -> (bool, Vec<i128>) {
        run_as(Joined::Yes, fakes, state, clock, timeout, answer_within)
    }

    /// [`run_within`] on a server of which its disks say `joined`.
    fn run_as(
        joined: Joined,
        fakes: &[&Fake],
        state: &SyncState,
        clock: &AtomicI64,
        timeout: Duration,
        answer_within: Duration,
    ) -> (bool, Vec<i128>) {
        let names: Vec<String> = (0..fakes.len()).map(|i| format!("s{i}")).collect();
        let addrs: Vec<SocketAddr> = fakes.iter().map(|f| f.addr).collect();
        let resolve = move |name: &str| -> Result<Vec<SocketAddr>, String> {
            name.strip_prefix('s')
                .and_then(|i| i.parse::<usize>().ok())
                .and_then(|i| addrs.get(i).copied())
                .map(|a| vec![a])
                .ok_or_else(|| format!("{name}: does not resolve"))
        };
        let seen = Seen::default();
        let set_time = |ns: i128| {
            seen.set.lock().unwrap().push(ns);
            clock.store(
                i64::try_from(ns.div_euclid(parse::NANOS)).unwrap(),
                Ordering::Relaxed,
            );
            Ok(())
        };
        let now = || clock.load(Ordering::Relaxed);
        let env = Env {
            resolve: &resolve,
            read: &read_here,
            joined: &|| joined,
            set_time: &set_time,
            now: &now,
            pause: &|| std::thread::sleep(Duration::from_millis(10)),
            answer_within,
        };
        let ok = sync_noting(&env, state, &names, timeout);
        let set = seen.set.lock().unwrap().clone();
        (ok, set)
    }

    /// A server name that does not resolve is a server that was silent, and it is said (it was an
    /// empty list: a node without DNS asked nobody and said nothing about it).
    #[test]
    fn a_server_that_does_not_resolve_is_said_as_silent() {
        let resolve = |name: &str| -> Result<Vec<SocketAddr>, String> {
            Err(format!("{name}: no such host"))
        };
        let set_time = |_: i128| Ok(());
        let now = || 1_790_000_000i64;
        let env = Env {
            resolve: &resolve,
            read: &read_here,
            joined: &|| Joined::Yes,
            set_time: &set_time,
            now: &now,
            pause: &|| {},
            answer_within: Duration::from_millis(10),
        };
        let round = collect(&env, &["pool.example.net".to_string()], Step::Boot);
        assert!(round.answers.is_empty());
        assert_eq!(round.silent, ["pool.example.net: no such host"]);
    }

    /// X-DELTA-NODE-INIT-16 ("one IP-literal server in the agreeing set"): a round stops at three
    /// answers, so a server given by address and listed after names was never asked, and all three
    /// answers came through the node's plain-UDP DNS. The addresses are asked first, the names after
    /// them, each group in node.toml's order. Through `collect` with a resolver that records what it
    /// is asked, so the order is the real one.
    #[test]
    fn x_delta_node_init_16_servers_given_by_address_are_asked_before_the_names() {
        let asked = std::cell::RefCell::new(Vec::<String>::new());
        let resolve = |name: &str| -> Result<Vec<SocketAddr>, String> {
            asked.borrow_mut().push(name.to_string());
            Err(format!("{name}: no such host"))
        };
        let set_time = |_: i128| Ok(());
        let now = || 1_790_000_000i64;
        let env = Env {
            resolve: &resolve,
            read: &read_here,
            joined: &|| Joined::Yes,
            set_time: &set_time,
            now: &now,
            pause: &|| {},
            answer_within: Duration::from_millis(10),
        };
        let servers: Vec<String> = [
            "a.example.net",
            "192.0.2.7",
            "b.example.net",
            "2001:db8::1",
            "c.example.net",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let round = collect(&env, &servers, Step::Boot);
        assert_eq!(
            *asked.borrow(),
            [
                "192.0.2.7",
                "2001:db8::1",
                "a.example.net",
                "b.example.net",
                "c.example.net"
            ]
        );
        assert_eq!(round.silent.len(), 5, "each said");
        // no address among them: the order is node.toml's
        let names: Vec<String> = ["x.example.net", "y.example.net"]
            .map(String::from)
            .to_vec();
        assert_eq!(asking_order(&names), names.iter().collect::<Vec<_>>());
        assert!(asking_order(&[]).is_empty());
    }

    /// X-DELTA-NODE-INIT-15: the real `resolve`, as far as it needs no name server. An address is itself, and what cannot be a name is an error with its words.
    /// What a name server answers is tested in `lookup_test.rs`.
    #[test]
    fn x_delta_node_init_15_the_real_resolve_takes_an_address_and_names_what_it_cannot_take() {
        for address in ["192.0.2.7", " 192.0.2.7 ", "2001:db8::1"] {
            let ip: IpAddr = address.trim().parse().unwrap();
            assert_eq!(resolve(address), Ok(vec![SocketAddr::new(ip, 123)]));
        }
        for bad in ["", "a b"] {
            let why = resolve(bad).expect_err("this is no name");
            assert!(why.starts_with(&format!("{bad}: ")), "{why}");
        }
    }

    /// A clock that reads what the honest fakes agree on ([`base`]), so a server `off_by(n)` is n
    /// seconds from it however long the test run has been going.
    fn real_clock() -> AtomicI64 {
        AtomicI64::new(base())
    }

    const DAY: i64 = 86_400;

    #[test]
    fn s3d_reads_back_since_when_the_sync_fails_and_nothing_while_it_works() {
        use crate::s3d::netops::time_sync_failed_since;
        let status = |since| azlin_proto::admin_doc::NetStatus {
            time: time_status(since),
            ..Default::default()
        };
        assert_eq!(
            time_sync_failed_since(Some(&status(Some(1_000)))),
            Some(1_000)
        );
        assert_eq!(time_sync_failed_since(Some(&status(None))), None);
    }

    /// REVIEW28 B7-7: the time at least two answers agree on, and nothing else. Two within a second
    /// give their middle; one falseticker among three is outvoted; two that disagree, one answer
    /// and none give nothing.
    #[test]
    fn b7_7_the_clock_follows_only_what_two_servers_agree_on() {
        const S: i128 = parse::NANOS;
        let t = 1_790_000_000 * S;
        assert_eq!(agree(&[t, t + S / 2]), Some(t + S / 4));
        assert_eq!(agree(&[t + S / 2, t]), Some(t + S / 4), "in any order");
        assert_eq!(
            agree(&[t, t + DAY as i128 * S, t + 3 * S / 10]),
            Some(t + S / 10 * 3 / 2)
        );
        assert_eq!(agree(&[t, t + 5 * S]), None, "two that disagree");
        assert_eq!(
            agree(&[t, t + 5 * S, t + 10 * S]),
            None,
            "three that all differ"
        );
        assert_eq!(agree(&[t]), None, "one answer");
        assert_eq!(agree(&[]), None);
        // the largest group wins: three that agree outvote two that agree elsewhere
        let far = t + 400 * DAY as i128 * S;
        assert_eq!(
            agree(&[far, t, far + S / 3, t + S / 3, t + 2 * S / 3]),
            Some(t + S / 3)
        );
        // what the verdict makes of it: one answer sets a clock only when it may be trusted alone
        assert_eq!(verdict(&[t], false), Verdict::TooFew);
        assert_eq!(verdict(&[t], true), Verdict::Set(t));
        assert_eq!(verdict(&[], true), Verdict::TooFew);
        assert_eq!(verdict(&[t, t + 5 * S], true), Verdict::Disagree);
        assert_eq!(verdict(&[t, t + S / 2], false), Verdict::Set(t + S / 4));
    }

    #[test]
    fn b7_7_two_servers_that_agree_set_the_first_clock_of_a_boot() {
        let (a, b) = (Fake::off_by(5), Fake::off_by(5));
        let (state, clock) = (SyncState::new(), real_clock());
        let (ok, set) = run(&[&a, &b], &state, &clock, Duration::from_secs(3));
        assert!(ok);
        assert_eq!(set.len(), 1, "set once");
        let secs = i64::try_from(set[0].div_euclid(parse::NANOS)).unwrap();
        assert!((secs - (base() + 5)).abs() <= 2, "{secs}");
        assert_eq!(
            state.step(Joined::Yes),
            Step::Running,
            "the next sync is a running one"
        );
        assert_eq!(state.failing_since(), None);
    }

    #[test]
    fn b7_7_two_servers_that_disagree_move_nothing() {
        let (a, b) = (Fake::off_by(5), Fake::off_by(500));
        let (state, clock) = (SyncState::new(), real_clock());
        let (ok, set) = run(&[&a, &b], &state, &clock, Duration::from_millis(600));
        assert!(!ok);
        assert!(set.is_empty(), "the clock was set to {set:?}");
        assert_eq!(
            state.step(Joined::Yes),
            Step::Boot,
            "still the first sync of the boot"
        );
        assert!(state.failing_since().is_some(), "the sync fails");
    }

    /// The falseticker is a day off: inside the first sync's window (two days), so it is an ANSWER
    /// that disagrees with the two honest ones and not a step the rule refuses; the two that agree
    /// outvote it. (The honest two are the same time: two fakes a second apart sat exactly on the
    /// agreement's edge, and the round trip decided - X-DELTA-NODE-INIT-15.)
    #[test]
    fn b7_7_a_falseticker_among_three_is_outvoted() {
        let (a, b, c) = (Fake::off_by(5), Fake::off_by(5), Fake::off_by(DAY));
        let (state, clock) = (SyncState::new(), real_clock());
        let (ok, set) = run(&[&c, &a, &b], &state, &clock, Duration::from_secs(3));
        assert!(ok);
        let secs = i64::try_from(set[0].div_euclid(parse::NANOS)).unwrap();
        assert!((secs - (base() + 5)).abs() <= 3, "{secs}");
    }

    /// X-DELTA-NODE-INIT-16: one server alone could move a running clock an hour, and never set the
    /// clock at the first sync of a boot - not even a dead RTC, which the work order gave the first
    /// good answer. One answer alone sets the clock now when it is within ten seconds of it, whatever
    /// the state of the sync, or when the clock is dead; any other is TooFew (a second server is
    /// asked for), and a step the rule refuses is refused as before.
    #[test]
    fn x_delta_node_init_16_one_server_alone_moves_the_clock_only_seconds_unless_it_is_dead() {
        // the first sync of a boot, a clock that looks sane: 5 s is taken, a minute is not
        let alone = Fake::off_by(5);
        let (state, clock) = (SyncState::new(), real_clock());
        let (ok, set) = run(&[&alone], &state, &clock, Duration::from_secs(3));
        assert!(ok && set.len() == 1, "one answer within seconds: {set:?}");
        let minute = Fake::off_by(60);
        let (state, clock) = (SyncState::new(), real_clock());
        let (ok, set) = run(&[&minute], &state, &clock, Duration::from_millis(500));
        assert!(
            !ok && set.is_empty(),
            "a minute from one server alone: {set:?}"
        );
        assert!(state.failing_since().is_some());
        // a dead RTC (before the floor) takes the first good answer there is
        let (state, dead) = (SyncState::new(), AtomicI64::new(12));
        let (ok, set) = run(&[&minute], &state, &dead, Duration::from_secs(3));
        assert!(ok && set.len() == 1, "the clock knows no better: {set:?}");
        assert_eq!(state.step(Joined::Yes), Step::Running);
        // a clock SNTP set in this boot: seconds again, not the hour it used to be
        let running = SyncState::new();
        running.set_this_boot.store(true, Ordering::Relaxed);
        let (ok, set) = run(&[&alone], &running, &real_clock(), Duration::from_secs(3));
        assert!(ok && set.len() == 1, "one server, a step of 5 s");
        let running = SyncState::new();
        running.set_this_boot.store(true, Ordering::Relaxed);
        let (ok, set) = run(
            &[&minute],
            &running,
            &real_clock(),
            Duration::from_millis(500),
        );
        assert!(
            !ok && set.is_empty(),
            "a minute is for two servers: {set:?}"
        );
        // one a day away is refused by the rule, as it was
        let far = Fake::off_by(DAY);
        let (ok, set) = run(&[&far], &running, &real_clock(), Duration::from_millis(500));
        assert!(!ok && set.is_empty(), "a step of a day: {set:?}");
        // two servers a day away agree with each other and still move a running clock nothing
        let (a, b) = (Fake::off_by(DAY), Fake::off_by(DAY));
        let (ok, set) = run(
            &[&a, &b],
            &running,
            &real_clock(),
            Duration::from_millis(500),
        );
        assert!(!ok && set.is_empty(), "two that agree on a day: {set:?}");
    }

    /// Which lone answers may set the clock, as the sync asks it.
    #[test]
    fn x_delta_node_init_16_a_lone_answer_is_trusted_within_seconds_or_by_a_dead_clock() {
        const S: i128 = parse::NANOS;
        let local = parse::TIME_FLOOR + 1_000_000;
        let at = |off: i128| (i128::from(local) + off) * S;
        assert!(lone_may_set(at(0), local));
        assert!(lone_may_set(at(10), local), "the edge is allowed");
        assert!(lone_may_set(at(-10), local));
        assert!(!lone_may_set(at(11), local));
        assert!(!lone_may_set(at(-11), local));
        assert!(!lone_may_set(at(3600), local), "the hour it used to be");
        assert!(!lone_may_set(at(400 * 86_400), local));
        // a dead clock takes whatever there is
        assert!(lone_may_set(at(400 * 86_400), 12));
        assert!(lone_may_set(at(0), parse::TIME_FLOOR - 1));
        assert!(!lone_may_set(at(400 * 86_400), parse::TIME_FLOOR));
        // no overflow on nonsense
        assert!(!lone_may_set(i128::MAX, local));
        assert!(!lone_may_set(i128::MIN, local));
    }

    /// X-DELTA-NODE-INIT-16: answers were compared as the absolute times they gave when taken, and a
    /// dead address between two live ones costs a whole timeout (3 s on the machine): two honest
    /// servers then read 3 s apart, `Disagree`, for as long as it went on. Each answer is brought to
    /// the moment the round is decided ([`Answer::at`]).
    #[test]
    fn x_delta_node_init_16_answers_are_compared_as_of_one_moment() {
        const S: i128 = parse::NANOS;
        let addr: SocketAddr = "192.0.2.1:123".parse().unwrap();
        let t0 = Instant::now();
        let time = 1_790_000_000 * S;
        let first = Answer {
            addr,
            time,
            taken: t0,
        };
        // the second server answers 3 s later and its clock has moved on by the same 3 s
        let second = Answer {
            addr,
            time: time + 3 * S,
            taken: t0 + Duration::from_secs(3),
        };
        assert_eq!(
            agree(&[first.time, second.time]),
            None,
            "taken at face value they differ by 3 s"
        );
        let decided = t0 + Duration::from_secs(3);
        let (a, b) = (first.as_of(decided), second.as_of(decided));
        assert_eq!((a, b), (time + 3 * S, time + 3 * S));
        assert_eq!(agree(&[a, b]), Some(time + 3 * S));
        // an answer is never moved back: a moment before it was taken is its own time
        assert_eq!(second.as_of(t0), second.time);
    }

    /// X-DELTA-NODE-INIT-16, through the sync: two honest servers (one true clock, with its fraction
    /// of a second) with a silent address between them, which costs 1.2 s. At face value the second
    /// reads more than the second `agree` allows after the first, and the sync disagreed with itself
    /// until its time was up.
    #[test]
    fn x_delta_node_init_16_two_live_servers_apart_by_a_dead_address_still_agree() {
        let began = Instant::now();
        let start_ns = i128::from(base()) * parse::NANOS;
        let true_time = move || start_ns + i128::try_from(began.elapsed().as_nanos()).unwrap();
        let (a, b) = (Fake::answering_ns(true_time), Fake::answering_ns(true_time));
        let dead = Fake::silent();
        let (state, clock) = (SyncState::new(), real_clock());
        let (ok, set) = run_within(
            &[&a, &dead, &b],
            &state,
            &clock,
            Duration::from_secs(8),
            Duration::from_millis(1200),
        );
        assert!(
            ok,
            "the two live servers disagreed across the dead one: {set:?}"
        );
        assert_eq!(set.len(), 1);
    }

    /// Thirty syncs of +300 days walked the clock 25 years (each stepped from the clock the one
    /// before had moved). A clock that looks sane takes none of them at the first sync of a boot
    /// (two days at most, X-DELTA-NODE-INIT-16: a year was the window), and a dead RTC - the only
    /// clock that may jump - takes the first and refuses the rest. (Five syncs here; the servers
    /// read the clock the sync moved.)
    #[test]
    fn b7_7_the_clock_cannot_be_walked_a_year_at_a_time() {
        let sane = Arc::new(real_clock());
        let (a, b) = {
            let (c1, c2) = (sane.clone(), sane.clone());
            (
                Fake::answering(move || c1.load(Ordering::Relaxed) + 300 * DAY),
                Fake::answering(move || c2.load(Ordering::Relaxed) + 300 * DAY),
            )
        };
        let state = SyncState::new();
        let start = sane.load(Ordering::Relaxed);
        for _ in 0..5 {
            let (ok, set) = run(&[&a, &b], &state, &sane, Duration::from_millis(400));
            assert!(!ok && set.is_empty(), "a sane clock took 300 days: {set:?}");
        }
        assert_eq!(sane.load(Ordering::Relaxed), start, "not a second");
        // a dead RTC: the honest time first, then servers that walk it on from wherever it is
        let dead = Arc::new(AtomicI64::new(12));
        let (a, b) = {
            let (c1, c2) = (dead.clone(), dead.clone());
            let serve = |c: Arc<AtomicI64>| {
                move || match c.load(Ordering::Relaxed) {
                    now if now < parse::TIME_FLOOR => base(),
                    now => now + 300 * DAY,
                }
            };
            (Fake::answering(serve(c1)), Fake::answering(serve(c2)))
        };
        let state = SyncState::new();
        let mut moved = 0;
        for _ in 0..5 {
            let (ok, _) = run(&[&a, &b], &state, &dead, Duration::from_millis(400));
            moved += usize::from(ok);
        }
        assert_eq!(
            moved, 1,
            "only the first sync of the boot, off a dead clock"
        );
        assert_eq!(
            dead.load(Ordering::Relaxed),
            base(),
            "to the time the servers gave, and no further"
        );
    }

    /// X-DELTA-NODE-INIT-16: the refusal text states the window of the rule that refused: the first
    /// sync's two days, the running clock's hour (it printed the hour for both).
    #[test]
    fn x_delta_node_init_16_the_refusal_names_the_window_of_its_own_rule() {
        let far: SocketAddr = "192.0.2.7:123".parse().unwrap();
        let first = refusal_words(&[(far, 1_800_000_000)], 1_790_000_000, Step::Boot);
        assert!(first.contains("more than 172800 s away"), "{first}");
        assert!(
            first.starts_with("time_step_refused: 192.0.2.7:123 says 1800000000"),
            "{first}"
        );
        let running = refusal_words(&[(far, 1_800_000_000)], 1_790_000_000, Step::Running);
        assert!(running.contains("more than 3600 s away"), "{running}");
        // through a sync: a server three days off a sane clock at the first sync is refused, and the
        // sync fails
        let off = Fake::off_by(3 * DAY);
        let (state, clock) = (SyncState::new(), real_clock());
        let (ok, set) = run(
            &[&off, &Fake::off_by(3 * DAY)],
            &state,
            &clock,
            Duration::from_millis(500),
        );
        assert!(
            !ok && set.is_empty(),
            "three days at the first sync: {set:?}"
        );
        assert_eq!(state.step(Joined::Yes), Step::Boot);
    }

    /// S0674: a new computer whose clock is three days wrong. RED when it has to join with that clock, for then its certificates are not valid yet or not any
    /// more. On a server that has joined, two servers that agree move the clock no further than before: whoever sits on the way answers for both. The app is told
    /// in both cases.
    #[test]
    fn a_clock_that_is_three_days_wrong_is_corrected_before_the_join() {
        let within = Duration::from_millis(150);
        let (a, b) = (Fake::off_by(0), Fake::off_by(0));
        let right = |clock: &AtomicI64| (clock.load(Ordering::Relaxed) - base()).abs() <= 3;
        for off in [3 * DAY, -3 * DAY, 400 * DAY] {
            let (state, clock) = (SyncState::new(), AtomicI64::new(base() + off));
            let timeout = Duration::from_secs(3);
            let sync = |joined| run_as(joined, &[&a, &b], &state, &clock, timeout, within);
            assert!(sync(Joined::NotYet).0, "{off} s");
            assert!(right(&clock), "{off} s");
            let moved = state.status().moved_by.expect("the app says so");
            assert!((moved + off).abs() <= 3, "{moved} for {off}");
            assert_eq!(state.status().refused_by, None);
            // it stays unnamed, and somebody sets the clock wrong again
            clock.store(base() + off, Ordering::Relaxed);
            assert!(sync(Joined::NotYet).0 && right(&clock), "{off} s");
            // then a map names it, and the next good sync moves nothing. What the first one did is still said
            assert!(sync(Joined::Yes).0);
            assert!(state.status().moved_by.is_some());
        }
        for joined in [Joined::Yes, Joined::NotKnown] {
            let (state, clock) = (SyncState::new(), AtomicI64::new(base() - 3 * DAY));
            let timeout = Duration::from_millis(400);
            let (ok, set) = run_as(joined, &[&a, &b], &state, &clock, timeout, within);
            assert!(!ok && set.is_empty(), "{joined:?}: {set:?}");
            let status = state.status();
            assert_eq!((status.moved_by, status.refused_by), (None, Some(3 * DAY)));
            assert!(status.sync_failed_since.is_some());
            // somebody sets the clock by hand
            clock.store(base(), Ordering::Relaxed);
            assert!(run(&[&a, &b], &state, &clock, Duration::from_secs(3)).0);
            assert_eq!(state.status(), Default::default());
        }
    }

    /// Before the join the clock follows two servers too, and not one: a wrong server of a pool would move it by years.
    #[test]
    fn before_the_join_one_server_alone_moves_the_clock_by_seconds_too() {
        let within = Duration::from_millis(150);
        let (a, b) = (Fake::off_by(3 * DAY), Fake::off_by(9 * DAY));
        for fakes in [&[&a][..], &[&a, &b]] {
            let (state, clock) = (SyncState::new(), real_clock());
            let timeout = Duration::from_millis(400);
            let (ok, set) = run_as(Joined::NotYet, fakes, &state, &clock, timeout, within);
            assert!(!ok && set.is_empty(), "{set:?}");
            assert_eq!(state.status().moved_by, None);
        }
    }

    /// The program that reads an answer needs time. RED when the clock is set by that time behind.
    #[test]
    fn the_time_that_the_reading_takes_does_not_count() {
        let server = Fake::off_by(0);
        let slow = |packet: &[u8], sent: u64| {
            std::thread::sleep(Duration::from_millis(400));
            read_here(packet, sent)
        };
        let env = Env {
            resolve: &|_| Err("nobody asks".into()),
            read: &slow,
            joined: &|| Joined::Yes,
            set_time: &|_| Ok(()),
            now: &base,
            pause: &|| {},
            answer_within: Duration::from_secs(1),
        };
        let answer = query_addr(&env, server.addr, Step::Boot).expect("an answer");
        assert!(answer.taken.elapsed() >= Duration::from_millis(400));
        let late = answer.time - i128::from(base()) * parse::NANOS;
        assert!((0..200_000_000).contains(&late), "{late} ns of delay");
    }

    #[test]
    fn the_first_sync_begins_after_the_first_look_at_the_disks() {
        use Phase::{Config, Disks, Kernel, Net, S3dStarted, Serving, Stopping, Time};
        let before = [Kernel, Config, Net, Time];
        assert!(!before.into_iter().any(has_looked_at_the_disks));
        let after = [Disks, S3dStarted, Serving, Stopping];
        assert!(after.into_iter().all(has_looked_at_the_disks));
        assert!(DISKS_FIRST < FIRST_SYNC);
    }

    /// A refused step leaves the sync failing (the leader's retention pauses and the `time-sync`
    /// alert opens: s3d reads `sync_failed_since` from init's status), and a good sync ends it.
    #[test]
    fn b7_7_a_refused_step_pauses_retention() {
        use crate::s3d::netops::time_sync_failed_since;
        let status = |state: &SyncState| azlin_proto::admin_doc::NetStatus {
            time: state.status(),
            ..Default::default()
        };
        let state = SyncState::new();
        state.set_this_boot.store(true, Ordering::Relaxed);
        let far = Fake::off_by(30 * DAY);
        let clock = real_clock();
        let (ok, set) = run(&[&far], &state, &clock, Duration::from_millis(400));
        assert!(!ok && set.is_empty());
        assert!(
            time_sync_failed_since(Some(&status(&state))).is_some(),
            "s3d's retention would run on a clock that refused its step"
        );
        let near = Fake::off_by(2);
        let (ok, _) = run(&[&near], &state, &clock, Duration::from_secs(3));
        assert!(ok);
        assert_eq!(time_sync_failed_since(Some(&status(&state))), None);
    }

    /// A silent server among the asked ones costs one timeout and the others still answer.
    #[test]
    fn a_silent_server_does_not_stop_the_others() {
        let (silent, a, b) = (Fake::silent(), Fake::off_by(4), Fake::off_by(4));
        let (state, clock) = (SyncState::new(), real_clock());
        let (ok, set) = run(&[&silent, &a, &b], &state, &clock, Duration::from_secs(3));
        assert!(ok, "{set:?}");
    }

    #[test]
    fn an_answer_that_does_not_echo_our_request_is_refused() {
        let server = UdpSocket::bind("127.0.0.1:0").unwrap();
        let at = server.local_addr().unwrap();
        let t = crate::util::now() + 60;
        let h = std::thread::spawn(move || {
            let mut buf = [0u8; 48];
            let (_, from) = server.recv_from(&mut buf).unwrap();
            let mut other = buf;
            other[40] ^= 0xff; // A spoofer that guessed the port, but not the cookie.
            server.send_to(&reply(&other, t), from).unwrap();
        });
        let env = Env {
            resolve: &|_| Err("nobody asks".into()),
            read: &read_here,
            joined: &|| Joined::Yes,
            set_time: &|_| Ok(()),
            now: &crate::util::now,
            pause: &|| {},
            answer_within: Duration::from_millis(500),
        };
        assert!(query_addr(&env, at, Step::Boot).is_err());
        h.join().unwrap();
    }
}
