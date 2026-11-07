//! Sets the clock with SNTP (RFC 4330): one UDP exchange per server address. TLS to Turso and to the
//! other nodes needs a correct clock before anything else, and [`start`] sets it without holding
//! the boot, then keeps it from drifting.
//!
//! A server name can resolve to many addresses (a pool), so at most [`MAX_ADDRS`] of them are asked
//! in turn. An answer counts only if it comes from the address we asked (the socket is connected)
//! and echoes the random transmit timestamp of our request, which makes a spoofed answer hard
//! (`parse::sntp_reply` checks that and the rest of the packet).
//!
//! One answer is not trusted to move the clock (REVIEW28 B7-7: the clock followed the first server
//! that answered, so an on-path attacker or one falseticker of a pool could walk it a year at a
//! time). A sync collects the answers of up to [`SERVERS_ASKED`] distinct addresses and sets the
//! clock to the time at least two of them agree on within a second ([`agree`]); a single answer
//! sets it only when SNTP set it already in this boot and the answer is within the hour
//! `parse::Step::Running` allows. The first sync of a boot may move the clock far (a dead RTC); every
//! later one at most an hour, and a refused step is said (`time_step_refused`) and leaves the sync
//! failing, which pauses the leader's retention and opens the `time-sync` alert.

use std::net::{IpAddr, SocketAddr, ToSocketAddrs, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::time::{Duration, Instant};

use azlin_proto::units::{NodeClock, UnixSecs};

use super::parse::{self, SntpReject, Step};
use crate::{initlog, initwarn};

/// The most addresses of one server name that are asked.
const MAX_ADDRS: usize = 4;
/// The distinct addresses whose answers one round collects.
const SERVERS_ASKED: usize = 3;
/// Two answers within this of each other are the same time.
const AGREE_WITHIN: i128 = parse::NANOS;
/// The first sync of a boot tries this long; s3d does not start before the clock is set or this is
/// over, and nothing else waits for it.
pub const FIRST_SYNC: Duration = Duration::from_secs(90);
/// Until SNTP has set the clock once in this boot, the thread tries again this often.
const RETRY_UNSET: Duration = Duration::from_secs(60);
/// Once it is set, the thread syncs again this often, so the clock does not drift.
const RESYNC: Duration = Duration::from_secs(1800);

/// 64 unpredictable bits for the request's transmit timestamp (the answer must echo them).
fn cookie() -> u64 {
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

/// The time (Unix nanoseconds, [`parse::answer_time`]) `addr` gives, judged by `step` against
/// `local`.
fn query_addr(
    addr: SocketAddr,
    timeout: Duration,
    step: Step,
    local: i64,
) -> Result<i128, Failure> {
    let silent = |e: std::io::Error| Failure::Silent(e.to_string());
    let bind = if addr.is_ipv6() {
        "[::]:0"
    } else {
        "0.0.0.0:0"
    };
    let sock = UdpSocket::bind(bind).map_err(silent)?;
    sock.connect(addr).map_err(silent)?;
    sock.set_read_timeout(Some(timeout)).map_err(silent)?;
    let sent = cookie();
    let start = Instant::now();
    sock.send(&parse::sntp_request(sent)).map_err(silent)?;
    let mut buf = [0u8; 64];
    let n = sock.recv(&mut buf).map_err(silent)?;
    let rtt = start.elapsed();
    match parse::sntp_reply_times(buf.get(..n).unwrap_or(&[]), sent, local, step) {
        Ok((received, transmit)) => Ok(parse::answer_time(received, transmit, rtt)),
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
    /// Fewer than two answers where two are needed (one is enough once the clock was set in this
    /// boot): ask again.
    TooFew,
}

/// What the answers `times` of one round mean for the clock; `set_this_boot`: SNTP set it already
/// in this boot (each answer was judged against the step window of that state already).
pub fn verdict(times: &[i128], set_this_boot: bool) -> Verdict {
    if let Some(t) = agree(times) {
        return Verdict::Set(t);
    }
    match times {
        [one] if set_this_boot => Verdict::Set(*one),
        [] | [_] => Verdict::TooFew,
        _ => Verdict::Disagree,
    }
}

/// What a sync remembers: since when it fails, and whether it set the clock in this boot.
pub struct SyncState {
    /// Since when no server gave a time the clock may follow (unix seconds by the clock of that
    /// moment; 0 while the last sync worked or before the first).
    failing_since: AtomicI64,
    /// SNTP set the clock in this boot ([`Step::Running`] from then on).
    set_this_boot: AtomicBool,
}

impl SyncState {
    pub const fn new() -> SyncState {
        SyncState {
            failing_since: AtomicI64::new(0),
            set_this_boot: AtomicBool::new(false),
        }
    }

    fn step(&self) -> Step {
        if self.set_this_boot.load(Ordering::Relaxed) {
            Step::Running
        } else {
            Step::Boot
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
    (server, 123u16)
        .to_socket_addrs()
        .map(|it| it.take(MAX_ADDRS).collect())
        .map_err(|e| format!("{server}: {e}"))
}

/// One round: the answers of up to [`SERVERS_ASKED`] distinct addresses of `servers`, those refused
/// for being too far from the clock, and the words of those that were silent.
struct Round {
    answers: Vec<(SocketAddr, i128)>,
    refused: Vec<(SocketAddr, i64)>,
    silent: Vec<String>,
}

fn collect(env: &Env<'_>, servers: &[String], step: Step) -> Round {
    let mut round = Round {
        answers: Vec::new(),
        refused: Vec::new(),
        silent: Vec::new(),
    };
    let mut asked: Vec<IpAddr> = Vec::new();
    for server in servers {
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
            match query_addr(addr, env.answer_within, step, (env.now)()) {
                Ok(t) => round.answers.push((addr, t)),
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

/// Sets the clock from what at least two of `servers` agree on (one is enough after the first set
/// of this boot), trying again for `timeout`; whether it did. A step the rule refuses and servers
/// that disagree are said once per call and leave the clock where it is.
pub fn sync_in(env: &Env<'_>, state: &SyncState, servers: &[String], timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    let mut round_no = 0;
    let (mut told_refusal, mut told_disagreement) = (false, false);
    while Instant::now() < deadline {
        // A heartbeat while the boot waits for SNTP. From the periodic thread it does nothing,
        // because only the main thread's heartbeats count.
        super::watchdog::alive();
        let step = state.step();
        let round = collect(env, servers, step);
        let times: Vec<i128> = round.answers.iter().map(|(_, t)| *t).collect();
        match verdict(&times, step == Step::Running) {
            Verdict::Set(t) => {
                let before = (env.now)();
                if let Err(e) = (env.set_time)(t) {
                    initwarn!("sntp: set time: {e}");
                    return false;
                }
                state.set_this_boot.store(true, Ordering::Relaxed);
                let secs = i64::try_from(t.div_euclid(parse::NANOS)).unwrap_or(0);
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
                        .map(|(a, t)| format!("{a} says {}", t.div_euclid(parse::NANOS)))
                        .collect::<Vec<_>>()
                        .join(", ")
                );
                initwarn!("{said}");
                super::status::note_error(&said);
            }
            Verdict::Disagree | Verdict::TooFew => {}
        }
        if !told_refusal && !round.refused.is_empty() {
            told_refusal = true;
            let ours = (env.now)();
            let said = format!(
                "time_step_refused: {} while this clock says {ours}: more than {} s away, the clock stays",
                round
                    .refused
                    .iter()
                    .map(|(a, theirs)| format!("{a} says {theirs}"))
                    .collect::<Vec<_>>()
                    .join(", "),
                parse::MAX_RUNNING_STEP.get()
            );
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

/// [`sync_noting`] on this machine and this run's state.
pub fn sync(servers: &[String], timeout: Duration) -> bool {
    let env = Env {
        resolve: &resolve,
        set_time: &super::sys::set_time,
        now: &crate::util::now,
        pause: &|| std::thread::sleep(Duration::from_secs(2)),
        answer_within: Duration::from_secs(3),
    };
    sync_noting(&env, &STATE, servers, timeout)
}

/// The `time` object of init's status file for s3d: since when the sync fails, None while it
/// works.
pub fn time_status(failing_since: Option<i64>) -> azlin_proto::admin_doc::TimeStatus {
    azlin_proto::admin_doc::TimeStatus {
        sync_failed_since: failing_since,
    }
}

/// Sets the clock on a thread of its own, so the boot does not wait for it (REVIEW28 X-AR4-30: the
/// first sync held the main thread for up to 90 s, before the disks, s3d and the firewall's
/// retries): the first sync tries for [`FIRST_SYNC`]; until SNTP has set the clock once, the thread
/// tries again every [`RETRY_UNSET`]; then every [`RESYNC`], so the clock does not drift.
pub fn start(servers: Vec<String>) {
    let spawned = std::thread::Builder::new()
        .name("sntp".into())
        .spawn(move || loop {
            let first = !STATE.set_this_boot.load(Ordering::Relaxed);
            let ok = sync(
                &servers,
                if first {
                    FIRST_SYNC
                } else {
                    Duration::from_secs(30)
                },
            );
            if !ok && !first {
                initwarn!("sntp: no server answered the periodic sync; the clock runs free");
            }
            std::thread::sleep(if STATE.set_this_boot.load(Ordering::Relaxed) {
                RESYNC
            } else {
                RETRY_UNSET
            });
        });
    if let Err(e) = spawned {
        initwarn!("sntp: no sync thread: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicI64;
    use std::sync::{Arc, Mutex};

    /// A server answer to `request`: mode 4, stratum 2, `unix` as the transmit time, the request's
    /// transmit timestamp echoed as the originate.
    fn reply(request: &[u8], unix: i64) -> [u8; 48] {
        let mut b = [0u8; 48];
        b[0] = 0x24;
        b[1] = 2;
        b[24..32].copy_from_slice(&request[40..48]);
        let ntp = ((unix + parse::NTP_UNIX_OFFSET) as u64 & 0xffff_ffff) << 32;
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
            let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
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
                            let _ = sock.send_to(&reply(&buf, at()), from);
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

        /// A server whose time is `offset` seconds from the real clock.
        fn off_by(offset: i64) -> Fake {
            // one time for every request: two honest servers do not differ by a second boundary
            let base = crate::util::now();
            Fake::answering(move || base + offset)
        }

        /// A server that never answers.
        fn silent() -> Fake {
            let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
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
            set_time: &set_time,
            now: &now,
            pause: &|| std::thread::sleep(Duration::from_millis(10)),
            answer_within: Duration::from_millis(150),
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
            set_time: &set_time,
            now: &now,
            pause: &|| {},
            answer_within: Duration::from_millis(10),
        };
        let round = collect(&env, &["pool.example.net".to_string()], Step::Boot);
        assert!(round.answers.is_empty());
        assert_eq!(round.silent, ["pool.example.net: no such host"]);
    }

    fn real_clock() -> AtomicI64 {
        AtomicI64::new(crate::util::now())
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
        // what the verdict makes of it: one answer sets a clock that was set in this boot, no other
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
        assert!((secs - (crate::util::now() + 5)).abs() <= 2, "{secs}");
        assert_eq!(
            state.step(),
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
        assert_eq!(state.step(), Step::Boot, "still the first sync of the boot");
        assert!(state.failing_since().is_some(), "the sync fails");
    }

    #[test]
    fn b7_7_a_falseticker_among_three_is_outvoted() {
        let (a, b, c) = (Fake::off_by(5), Fake::off_by(6), Fake::off_by(200 * DAY));
        let (state, clock) = (SyncState::new(), real_clock());
        let (ok, set) = run(&[&c, &a, &b], &state, &clock, Duration::from_secs(3));
        assert!(ok);
        let secs = i64::try_from(set[0].div_euclid(parse::NANOS)).unwrap();
        assert!((secs - (crate::util::now() + 5)).abs() <= 3, "{secs}");
    }

    /// One server alone sets nothing at the first sync of a boot, and (once the clock was set in
    /// this boot) a running clock follows it only within the hour the step allows.
    #[test]
    fn b7_7_one_server_alone_does_not_move_a_running_clock_more_than_an_hour() {
        // the first sync of a boot: one answer is not enough, however good
        let alone = Fake::off_by(5);
        let (state, clock) = (SyncState::new(), real_clock());
        let (ok, set) = run(&[&alone], &state, &clock, Duration::from_millis(500));
        assert!(!ok && set.is_empty(), "{set:?}");
        // a clock set in this boot: one answer within the hour moves it
        let running = SyncState::new();
        running.set_this_boot.store(true, Ordering::Relaxed);
        let (ok, set) = run(&[&alone], &running, &real_clock(), Duration::from_secs(3));
        assert!(ok, "one server, a step of 5 s");
        assert_eq!(set.len(), 1);
        // ... and one a day away moves nothing, and the sync fails
        let far = Fake::off_by(DAY);
        let running = SyncState::new();
        running.set_this_boot.store(true, Ordering::Relaxed);
        let (ok, set) = run(&[&far], &running, &real_clock(), Duration::from_millis(500));
        assert!(!ok && set.is_empty(), "a step of a day: {set:?}");
        // two servers a day away agree with each other and still move nothing
        let (a, b) = (Fake::off_by(DAY), Fake::off_by(DAY));
        let (ok, set) = run(
            &[&a, &b],
            &running,
            &real_clock(),
            Duration::from_millis(500),
        );
        assert!(!ok && set.is_empty(), "two that agree on a day: {set:?}");
    }

    /// Thirty syncs of +300 days walked the clock 25 years (each stepped from the clock the one
    /// before had moved); now only the first sync of a boot may move it that far, the rest are
    /// refused. (Five syncs here; the servers read the clock the sync moved.)
    #[test]
    fn b7_7_the_clock_cannot_be_walked_a_year_at_a_time() {
        let clock = Arc::new(real_clock());
        let (a, b) = {
            let (c1, c2) = (clock.clone(), clock.clone());
            (
                Fake::answering(move || c1.load(Ordering::Relaxed) + 300 * DAY),
                Fake::answering(move || c2.load(Ordering::Relaxed) + 300 * DAY),
            )
        };
        let state = SyncState::new();
        let start = clock.load(Ordering::Relaxed);
        let mut moved = 0;
        for _ in 0..5 {
            let (ok, _) = run(&[&a, &b], &state, &clock, Duration::from_millis(400));
            moved += usize::from(ok);
        }
        assert_eq!(moved, 1, "only the first sync of the boot");
        assert_eq!(
            clock.load(Ordering::Relaxed) - start,
            300 * DAY,
            "the one step of the boot, and no more"
        );
    }

    /// A refused step leaves the sync failing (the leader's retention pauses and the `time-sync`
    /// alert opens: s3d reads `sync_failed_since` from init's status), and a good sync ends it.
    #[test]
    fn b7_7_a_refused_step_pauses_retention() {
        use crate::s3d::netops::time_sync_failed_since;
        let status = |state: &SyncState| azlin_proto::admin_doc::NetStatus {
            time: time_status(state.failing_since().map(UnixSecs::get)),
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
        assert!(query_addr(
            at,
            Duration::from_millis(500),
            Step::Boot,
            crate::util::now()
        )
        .is_err());
        h.join().unwrap();
    }
}
