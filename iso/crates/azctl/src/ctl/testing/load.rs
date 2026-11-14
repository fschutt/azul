//! The AzDrive-profile load generator (§16.4): mixed PUT / GET / range / list / delete / conditional CAS /
//! multipart against the endpoint, with retries, recording every acknowledged write (key, BLAKE3) in a
//! ledger and the hot keys' histories for the linearizability checker.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use azlin_proto::s3req;
use azlin_proto::units::Millis;

use super::linearizability::{Event, Op, Outcome};
use super::window;
use super::{header, send, Target};

#[derive(Debug, Clone)]
pub struct LoadOpts {
    pub workers: usize,
    pub hot_keys: usize,
    pub small_max: usize,
    /// Every n-th write is a 5 MiB object (multi-chunk).
    pub medium_every: usize,
    pub with_multipart: bool,
    /// Retries per operation on 5xx / connection errors.
    pub retries: usize,
    pub op_timeout: Duration,
    /// Writes stop (reads, deletes and CAS continue) once this many bytes were put: the dev environment
    /// has no compaction yet and a laptop's disk is finite.
    pub write_budget_bytes: azlin_proto::units::ByteSize,
    /// The whole generator writes at most this many bytes per second.
    pub write_rate_bytes: u64,
    /// Seeds the workers' choices: the soak harness runs each window with its own seed, so a run
    /// repeats; 0 is the generator the chaos scenarios always ran.
    pub seed: u64,
    /// Past `write_budget_bytes` the load keeps putting tiny objects (at most [`TRICKLE_MAX`] bytes,
    /// one per worker every `trickle_pause`, at most [`TRICKLE_KEYS`] live keys per worker), so a fault
    /// window long after the budget still has writes in flight, and writes to repair (REVIEW28 C3-2:
    /// the budget is spent in about 21 s, and every later window ran with no PUT or DELETE). Reads,
    /// compare-and-swap and DELETE rolls behave as past any budget: the soak's end check needs
    /// "writes stop", so it stays off there.
    pub trickle_after_budget: bool,
    /// How long a worker waits after each PUT of the trickle.
    pub trickle_pause: Duration,
}

impl Default for LoadOpts {
    fn default() -> Self {
        LoadOpts {
            workers: 8,
            hot_keys: 2,
            small_max: 64 * 1024,
            medium_every: 25,
            with_multipart: true,
            retries: 12,
            op_timeout: Duration::from_secs(20),
            write_budget_bytes: azlin_proto::units::ByteSize::mib(256),
            write_rate_bytes: 12 * 1024 * 1024,
            seed: 0,
            trickle_after_budget: false,
            trickle_pause: TRICKLE_PAUSE,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Rec {
    pub blake3: [u8; 32],
    pub size: u64,
    /// The generator's seeds the object's bytes came from: a range read is checked against the
    /// bytes they make, not only its length (ARCH27 K13: I2 counted a range of the right length
    /// with wrong bytes as right).
    pub content: Content,
}

/// How the generator made an object's bytes: one run of [`data`], or the parts of a multipart
/// upload one after the other, each `(length, seed)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Content {
    Whole { seed: u64 },
    Parts(Vec<(usize, u64)>),
}

impl Content {
    /// The bytes `[start, end]` of an object of `size` bytes made this way.
    pub fn range(&self, size: u64, start: u64, end: u64) -> Vec<u8> {
        let whole: Vec<u8> = match self {
            Content::Whole { seed } => data(size as usize, *seed),
            Content::Parts(parts) => parts.iter().flat_map(|(n, seed)| data(*n, *seed)).collect(),
        };
        let (s, e) = (
            start as usize,
            (end as usize).saturating_add(1).min(whole.len()),
        );
        whole.get(s..e).map(<[u8]>::to_vec).unwrap_or_default()
    }
}

/// Loads that did something and were never judged: dropped without [`LoadGen::stop`], or stopped
/// and their ledger dropped without `invariants::check_all` having run over it or the harness
/// having waived it ([`Ledger::waive`]); their acknowledged writes were never checked (ARCH27
/// K13: two scenarios never called finish; REVIEW28 C3-1: `stop()` alone met the old guard).
/// [`super::summary`] fails the run on any.
static UNFINISHED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// How many loads were never finished in this process.
pub fn unfinished() -> usize {
    UNFINISHED.load(Ordering::Relaxed)
}

/// How a load ended, as its ledger knows it (ARCH31-2, `LoadEnd`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadEnd {
    /// The load did nothing (so there is nothing to check), or its ledger was judged: the
    /// invariants ran over it, or the harness that owns it said it judges it itself.
    Finished(Summary),
    /// The load did something and nobody judged its ledger: `stop()` ended it, and its
    /// acknowledged writes were never read back. [`super::summary`] fails the run on it.
    Stopped,
}

/// What a finished load had done.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    /// Operations the workers made.
    pub ops: u64,
    /// Acknowledged writes the ledger still holds.
    pub writes: usize,
    /// Why the harness judged the ledger itself ([`Ledger::waive`]); none when `check_all` did.
    pub waived: Option<String>,
}

#[derive(Default)]
pub struct Ledger {
    pub writes: Mutex<HashMap<String, Rec>>,
    pub deleted: Mutex<HashSet<String>>,
    pub history: Mutex<HashMap<String, Vec<Event>>>,
    pub ops: AtomicU64,
    pub failed_ops: AtomicU64,
    /// Of [`Ledger::failed_ops`], the writes (PUT, DELETE, compare-and-swap, multipart).
    pub failed_writes: AtomicU64,
    pub wrong_bytes: AtomicU64,
    pub lost_reads: AtomicU64,
    pub retries: AtomicU64,
    pub errors: Mutex<HashMap<String, u64>>,
    pub max_latency_ms: AtomicU64,
    pub latencies: Mutex<Vec<u64>>,
    pub bytes_written: AtomicU64,
    /// `invariants::check_all` ran over this ledger, or the harness that owns it judges it itself
    /// ([`Ledger::waive`]): what it acknowledged was checked (REVIEW28 C3-1).
    judged: AtomicBool,
    /// Why the harness judges the ledger itself.
    waived: Mutex<Option<String>>,
    /// When each PUT, multipart and DELETE the load made was acknowledged, on the harness clock
    /// ([`window::now`]): what a fault window's observations are made of (REVIEW28 C3-2).
    acked_at: Mutex<Vec<Millis>>,
}

/// The operation a worker's dice `roll` (0..100) turns into, by the bands of `worker`: below 40
/// a PUT, 40..60 a GET of its own keys, 60..70 a LIST, 70..80 a DELETE, then CAS and multipart.
/// Past the write budget a PUT or a DELETE turns into a read of its own keys, or into a LIST once
/// it has none: the objects acknowledged by then stay for the end check to read back. Within the
/// budget a worker without keys puts one, so its reads have something to read.
///
/// With `trickle` (REVIEW28 C3-2) the PUT rolls stay PUTs past the budget (they are tiny: see
/// [`put_len`]), and a worker without keys puts its first one; DELETEs stay off (C3-4: a DELETE
/// whose answer was lost would be reported lost).
fn op_roll(roll: u64, budget_left: bool, have_keys: bool, trickle: bool) -> u64 {
    match (budget_left, have_keys) {
        (true, false) => roll % 40,
        (false, false) if trickle => roll % 40,
        (false, false) => 60 + roll % 10,
        (false, true) if roll < 40 && !trickle => 40 + roll % 20,
        (false, true) if (70..80).contains(&roll) => 40 + roll % 20,
        _ => roll,
    }
}

/// A trickling worker that holds [`TRICKLE_KEYS`] keys reads instead of putting: its tiny keys
/// stay bounded (I1 and I4 read them one by one). Within the budget, or without a trickle, nothing
/// is capped.
fn capped(roll: u64, writing: bool, trickle: bool, keys: usize) -> u64 {
    if !writing && trickle && keys >= TRICKLE_KEYS && roll < 40 {
        40 + roll % 20
    } else {
        roll
    }
}

/// The size of the PUT a worker makes: small, every `medium_every`-th a 5 MiB + 11 B object; past
/// the budget (a trickle) at most [`TRICKLE_MAX`] bytes. The draws are the same as before while
/// the budget lasts, so a seeded soak keeps its stream.
fn put_len(n: u64, opts: &LoadOpts, writing: bool, rng: &mut Rng) -> usize {
    if !writing {
        return rng.below(TRICKLE_MAX as u64) as usize + 1;
    }
    if (n as usize).is_multiple_of(opts.medium_every) {
        5 * 1024 * 1024 + 11
    } else {
        rng.below(opts.small_max as u64) as usize + 1
    }
}

/// The pause after each PUT of a trickle by default: 8 workers put about 5 objects a second.
const TRICKLE_PAUSE: Duration = Duration::from_millis(1500);
/// The most live keys a trickling worker holds.
const TRICKLE_KEYS: usize = 400;
/// The largest object of a trickle.
const TRICKLE_MAX: usize = 4096;

impl Ledger {
    /// Accounts `n` bytes and sleeps as long as the generator is above its write rate.
    async fn wrote(&self, n: u64, opts: &LoadOpts, t0: Instant) {
        let total = self.bytes_written.fetch_add(n, Ordering::Relaxed) + n;
        let want = Duration::from_secs_f64(total as f64 / opts.write_rate_bytes.max(1) as f64);
        if let Some(d) = want.checked_sub(t0.elapsed()) {
            tokio::time::sleep(d).await;
        }
    }
    fn budget_left(&self, opts: &LoadOpts) -> bool {
        self.bytes_written.load(Ordering::Relaxed) < opts.write_budget_bytes.get()
    }

    /// The invariants ran over this ledger: `invariants::check_all` calls it first thing.
    pub fn judged(&self) {
        self.judged.store(true, Ordering::Relaxed);
    }

    /// The harness reads this ledger's counters and judges them itself (the soak's windows; a
    /// failure path whose failed check is the verdict): it says why, and the load counts as
    /// finished.
    pub fn waive(&self, why: &str) {
        say!("a ledger not run through check_all: {why}");
        *self.waived.lock().unwrap_or_else(|p| p.into_inner()) = Some(why.to_string());
        self.judged();
    }

    /// How the load ended, as this ledger knows it: [`LoadEnd::Finished`] once it was judged or
    /// waived (or did nothing), [`LoadEnd::Stopped`] when it did something and nobody judged it.
    pub fn end(&self) -> LoadEnd {
        let ops = self.ops.load(Ordering::Relaxed);
        if ops > 0 && !self.judged.load(Ordering::Relaxed) {
            return LoadEnd::Stopped;
        }
        LoadEnd::Finished(Summary {
            ops,
            writes: self.writes.lock().unwrap_or_else(|p| p.into_inner()).len(),
            waived: self
                .waived
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone(),
        })
    }

    /// A PUT, multipart or DELETE was acknowledged just now. (Compare-and-swap puts are not
    /// counted: they are the writes that survive the budget, two tiny objects that exercise
    /// neither placement nor repair, and they are not in `writes`.)
    fn acked(&self) {
        self.acked_at
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(window::now());
    }

    /// When each acknowledged write was acknowledged, on the harness clock: the stamps a fault
    /// window observes ([`window::Window::observe`]).
    pub fn acked_stamps(&self) -> Vec<Millis> {
        self.acked_at
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// PUTs, multiparts and DELETEs acknowledged from `from` to `to`, the edges included.
    pub fn writes_acked_between(&self, from: Millis, to: Millis) -> usize {
        self.acked_at
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .filter(|t| **t >= from && **t <= to)
            .count()
    }
}

/// A ledger that did something and was never judged counts as an unfinished load, once: a load
/// dropped without `stop()` is counted by [`LoadGen`]'s drop, which marks its ledger.
impl Drop for Ledger {
    fn drop(&mut self) {
        if self.end() == LoadEnd::Stopped {
            UNFINISHED.fetch_add(1, Ordering::Relaxed);
            say!(
                "a load's ledger was dropped without check_all: its {} operations were never judged",
                self.ops.load(Ordering::Relaxed)
            );
        }
    }
}

impl Ledger {
    fn count_error(&self, code: &str) {
        *self
            .errors
            .lock()
            .expect("lock")
            .entry(code.to_string())
            .or_insert(0) += 1;
    }
    fn latency(&self, ms: u64) {
        self.max_latency_ms.fetch_max(ms, Ordering::Relaxed);
        let mut l = self.latencies.lock().expect("lock");
        if l.len() < 200_000 {
            l.push(ms);
        }
    }
    pub fn summary(&self) -> String {
        let errs = self.errors.lock().expect("lock");
        let mut e: Vec<String> = errs.iter().map(|(k, v)| format!("{k}:{v}")).collect();
        e.sort();
        format!(
            "ops {} failed {} retries {} wrong-bytes {} lost-reads {} max-latency {} ms errors [{}]",
            self.ops.load(Ordering::Relaxed),
            self.failed_ops.load(Ordering::Relaxed),
            self.retries.load(Ordering::Relaxed),
            self.wrong_bytes.load(Ordering::Relaxed),
            self.lost_reads.load(Ordering::Relaxed),
            self.max_latency_ms.load(Ordering::Relaxed),
            e.join(" ")
        )
    }
}

/// The running load. [`LoadGen::stop`] ends it and hands over its ledger for the checks, which
/// `invariants::check_all` (or [`Ledger::waive`]) must then judge; one dropped without `stop()`, or
/// whose ledger nobody judged, counts as unfinished and fails the run.
#[must_use = "a load must end in stop() and its ledger be checked"]
pub struct LoadGen {
    pub ledger: Arc<Ledger>,
    stop: Arc<AtomicBool>,
    handles: Vec<tokio::task::JoinHandle<()>>,
    /// `stop` ran.
    stopped: bool,
}

impl Drop for LoadGen {
    fn drop(&mut self) {
        if !self.stopped {
            self.stop.store(true, Ordering::Relaxed);
            for h in &self.handles {
                h.abort();
            }
            UNFINISHED.fetch_add(1, Ordering::Relaxed);
            say!("a load was dropped without stop(): its writes are never checked");
            // counted here: the ledger's own drop must not count the same load again
            self.ledger.judged();
        }
    }
}

fn data(n: usize, seed: u64) -> Vec<u8> {
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    (0..n)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x as u8
        })
        .collect()
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
}

/// One attempt's result as the generator sees it.
enum Attempt {
    Reply(super::Reply),
    Transport(String),
}

async fn attempt(t: &Target, req: s3req::SignedRequest, timeout: Duration) -> Attempt {
    match tokio::time::timeout(timeout, send(&t.http, req)).await {
        Ok(Ok(r)) => Attempt::Reply(r),
        Ok(Err(e)) => Attempt::Transport(e.to_string()),
        Err(_) => Attempt::Transport("timeout".into()),
    }
}

/// Sends with retries on transport errors and 5xx. Returns the final reply, or `None` when every attempt
/// failed on the transport (an "unknown" outcome).
async fn with_retries(
    t: &Target,
    ledger: &Ledger,
    opts: &LoadOpts,
    build: impl FnMut() -> s3req::SignedRequest,
) -> Option<super::Reply> {
    retried(t, ledger, opts, build).await.0
}

/// [`with_retries`], and whether an attempt before the last one went unanswered or failed on the
/// server: its effect is unknown, so a conditional write's later refusal may be its own doing.
async fn retried(
    t: &Target,
    ledger: &Ledger,
    opts: &LoadOpts,
    mut build: impl FnMut() -> s3req::SignedRequest,
) -> (Option<super::Reply>, bool) {
    let mut last: Option<super::Reply> = None;
    let mut unsure = false;
    for i in 0..=opts.retries {
        if i > 0 {
            // the attempt before this one had no definite answer
            unsure = true;
        }
        if i > 0 {
            ledger.retries.fetch_add(1, Ordering::Relaxed);
            tokio::time::sleep(retry_wait(i, last.as_ref())).await;
        }
        match attempt(t, build(), opts.op_timeout).await {
            Attempt::Reply(r) => {
                if r.0 < 500 && r.0 != 429 {
                    return (Some(r), unsure);
                }
                let code = header(&r.1, "x-azlin-error").unwrap_or("").to_string();
                ledger.count_error(&format!(
                    "{}{}",
                    r.0,
                    if code.is_empty() {
                        String::new()
                    } else {
                        format!("/{code}")
                    }
                ));
                last = Some(r);
            }
            Attempt::Transport(e) => {
                ledger.count_error(if e == "timeout" {
                    "timeout"
                } else {
                    "transport"
                });
                last = None;
            }
        }
    }
    (last, unsure)
}

/// How long the `i`-th retry waits after `last`: a backoff growing to 3 s, and at least what a
/// 503's Retry-After asks (a drive over its share of the node, ENTERPRISE27 M23), at most 10 s,
/// as an S3 SDK waits. CHAOSSTORE28: the load retried a refused request after 200 ms, spent the
/// drive's share again at once and starved the scenario's own requests (disk-returns: 1339
/// refusals, its writes 503).
fn retry_wait(i: usize, last: Option<&super::Reply>) -> Duration {
    let backoff = Duration::from_millis((100 * (1 << i.min(6))).min(3000));
    let asked = last
        .filter(|r| r.0 == 503)
        .and_then(|r| header(&r.1, "retry-after"))
        .and_then(|s| s.trim().parse::<u64>().ok())
        .map(|s| Duration::from_secs(s.min(10)));
    asked.map_or(backoff, |a| a.max(backoff))
}

/// What a compare-and-swap PUT did, from its last answer (`last`; none when it went unanswered)
/// and whether an earlier attempt of it went unanswered or failed on the server (`unsure`).
fn cas_outcome(
    last: Option<&super::Reply>,
    unsure: bool,
    value: &str,
) -> (Outcome, Option<String>) {
    match last {
        Some(r) if r.0 == 200 => {
            let e = header(&r.1, "etag")
                .unwrap_or("")
                .trim_matches('"')
                .to_string();
            (Outcome::Ok(Some(e.clone())), Some(e))
        }
        // refused at its first answer; after an attempt of unknown effect the refusal may be
        // that attempt's own new ETag, so it says nothing
        Some(r) if r.0 == 412 && !unsure => (Outcome::Failed, None),
        // the ETag is the body's MD5: an unanswered CAS that applied carries a known ETag
        _ => (
            Outcome::Unknown,
            Some(azinit::util::md5_hex(value.as_bytes())),
        ),
    }
}

impl LoadGen {
    pub fn start(t: Target, opts: LoadOpts, prefix: &str) -> LoadGen {
        let ledger = Arc::new(Ledger::default());
        let stop = Arc::new(AtomicBool::new(false));
        let mut handles = Vec::new();
        let t0 = Instant::now();
        for w in 0..opts.workers {
            let t = t.clone();
            let opts = opts.clone();
            let ledger = ledger.clone();
            let stop = stop.clone();
            let prefix = prefix.to_string();
            handles.push(tokio::spawn(async move {
                worker(w, t, opts, ledger, stop, prefix, t0).await
            }));
        }
        LoadGen {
            ledger,
            stop,
            handles,
            stopped: false,
        }
    }

    pub async fn stop(mut self) -> Arc<Ledger> {
        self.stopped = true;
        self.stop.store(true, Ordering::Relaxed);
        for h in std::mem::take(&mut self.handles) {
            let _ = h.await;
        }
        self.ledger.clone()
    }
}

async fn worker(
    w: usize,
    t: Target,
    opts: LoadOpts,
    ledger: Arc<Ledger>,
    stop: Arc<AtomicBool>,
    prefix: String,
    t0: Instant,
) {
    let mut rng =
        Rng((0x1234_5678 + w as u64 * 7919) ^ opts.seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
    let mut mine: Vec<String> = Vec::new();
    let mut n = 0u64;
    while !stop.load(Ordering::Relaxed) {
        n += 1;
        let started = Instant::now();
        let writing = ledger.budget_left(&opts);
        let roll = capped(
            op_roll(
                rng.below(100),
                writing,
                !mine.is_empty(),
                opts.trickle_after_budget,
            ),
            writing,
            opts.trickle_after_budget,
            mine.len(),
        );
        let ok = if roll < 40 {
            // PUT
            let key = format!("{prefix}w{w}/{n:06}.bin");
            let size = put_len(n, &opts, writing, &mut rng);
            let seed = n * 31 + w as u64;
            let body = data(size, seed);
            let hash = *blake3::hash(&body).as_bytes();
            let r = with_retries(&t, &ledger, &opts, || {
                t.client.put_object(
                    (t.now)(),
                    &key,
                    body.clone(),
                    "application/octet-stream",
                    vec![],
                )
            })
            .await;
            match r {
                Some(r) if r.0 == 200 => {
                    ledger.writes.lock().expect("lock").insert(
                        key.clone(),
                        Rec {
                            blake3: hash,
                            size: size as u64,
                            content: Content::Whole { seed },
                        },
                    );
                    ledger.deleted.lock().expect("lock").remove(&key);
                    mine.push(key);
                    ledger.acked();
                    ledger.wrote(size as u64, &opts, t0).await;
                    true
                }
                Some(r) => {
                    ledger.count_error(&format!("put-{}", r.0));
                    false
                }
                None => false,
            }
        } else if roll < 60 {
            // GET (whole or range) of a key we wrote
            let key = mine[rng.below(mine.len() as u64) as usize].clone();
            let rec = ledger.writes.lock().expect("lock").get(&key).cloned();
            let Some(rec) = rec else { continue };
            let range = if rng.below(2) == 0 && rec.size > 10 {
                Some((3u64, Some(rec.size.min(70_000) - 1)))
            } else {
                None
            };
            let r = with_retries(&t, &ledger, &opts, || {
                t.client.get_object((t.now)(), &key, range, vec![])
            })
            .await;
            match r {
                Some(r) if r.0 == 200 || r.0 == 206 => {
                    let okb = match range {
                        None => blake3::hash(&r.2).as_bytes() == &rec.blake3,
                        // the range's bytes, not only its length
                        Some((s, Some(e))) => r.2 == rec.content.range(rec.size, s, e),
                        Some((s, None)) => r.2 == rec.content.range(rec.size, s, rec.size - 1),
                    };
                    if !okb {
                        ledger.wrong_bytes.fetch_add(1, Ordering::Relaxed);
                    }
                    okb
                }
                Some(r) if r.0 == 404 => {
                    if !ledger.deleted.lock().expect("lock").contains(&key) {
                        ledger.lost_reads.fetch_add(1, Ordering::Relaxed);
                        false
                    } else {
                        true
                    }
                }
                Some(r) => {
                    ledger.count_error(&format!("get-{}", r.0));
                    false
                }
                None => false,
            }
        } else if roll < 70 {
            // LIST
            let r = with_retries(&t, &ledger, &opts, || {
                t.client
                    .list_v2((t.now)(), &format!("{prefix}w{w}/"), None, 100, None, None)
            })
            .await;
            matches!(r, Some(r) if r.0 == 200)
        } else if roll < 80 {
            // DELETE
            let idx = rng.below(mine.len() as u64) as usize;
            let key = mine.swap_remove(idx);
            let r = with_retries(&t, &ledger, &opts, || {
                t.client.delete_object((t.now)(), &key)
            })
            .await;
            match r {
                Some(r) if r.0 == 204 => {
                    ledger.writes.lock().expect("lock").remove(&key);
                    ledger.deleted.lock().expect("lock").insert(key);
                    ledger.acked();
                    true
                }
                Some(r) => {
                    ledger.count_error(&format!("delete-{}", r.0));
                    false
                }
                None => false,
            }
        } else if roll < 90 || !opts.with_multipart {
            // CAS on a hot key: read the etag, then PUT with If-Match (or If-None-Match: * when absent)
            let hot = format!("{prefix}hot/{}", rng.below(opts.hot_keys as u64));
            let r = with_retries(&t, &ledger, &opts, || {
                t.client.get_object((t.now)(), &hot, None, vec![])
            })
            .await;
            let expect = match &r {
                Some(r) if r.0 == 200 => Some(
                    header(&r.1, "etag")
                        .unwrap_or("")
                        .trim_matches('"')
                        .to_string(),
                ),
                Some(r) if r.0 == 404 => None,
                // a hot key that did not read is a failed read, counted as every other (it was
                // passed over uncounted, so a node that refused every CAS read showed no failure)
                other => {
                    if let Some(r) = other {
                        ledger.count_error(&format!("get-{}", r.0));
                    }
                    ledger.ops.fetch_add(1, Ordering::Relaxed);
                    ledger.failed_ops.fetch_add(1, Ordering::Relaxed);
                    ledger.latency(started.elapsed().as_millis() as u64);
                    continue;
                }
            };
            let read_end = (started.elapsed() + (started - t0)).as_nanos();
            {
                let mut h = ledger.history.lock().expect("lock");
                h.entry(hot.clone()).or_default().push(Event {
                    client: w,
                    op: Op::Read,
                    start: (started - t0).as_nanos(),
                    end: read_end,
                    outcome: Outcome::Ok(expect.clone()),
                    etag: None,
                });
            }
            let value = format!("{{\"w\":{w},\"n\":{n},\"t\":{}}}", (t.now)());
            let hdr = match &expect {
                Some(e) => vec![("if-match".to_string(), format!("\"{e}\""))],
                None => vec![("if-none-match".to_string(), "*".to_string())],
            };
            let cas_start = Instant::now();
            let (r, unsure) = retried(&t, &ledger, &opts, || {
                t.client.put_object(
                    (t.now)(),
                    &hot,
                    value.clone().into_bytes(),
                    "application/json",
                    hdr.clone(),
                )
            })
            .await;
            let (outcome, etag) = cas_outcome(r.as_ref(), unsure, &value);
            // the service answered it (applied or refused), whatever the checker can tell
            let answered = matches!(r.as_ref().map(|r| r.0), Some(200 | 412));
            let s = (cas_start - t0).as_nanos();
            let e = (Instant::now() - t0).as_nanos();
            ledger
                .history
                .lock()
                .expect("lock")
                .entry(hot)
                .or_default()
                .push(Event {
                    client: w,
                    op: Op::Cas { expect, value },
                    start: s,
                    end: e,
                    outcome,
                    etag,
                });
            answered
        } else if !ledger.budget_left(&opts) {
            continue;
        } else {
            // multipart: 2 parts of 5 MiB + 1 small part
            let key = format!("{prefix}w{w}/mp{n:06}.bin");
            let made: Vec<(usize, u64)> = vec![
                (5 * 1024 * 1024, n * 3),
                (5 * 1024 * 1024, n * 5),
                (4321, n * 7),
            ];
            let parts: Vec<Vec<u8>> = made.iter().map(|(len, seed)| data(*len, *seed)).collect();
            let whole: Vec<u8> = parts.concat();
            let hash = *blake3::hash(&whole).as_bytes();
            let mut ok = false;
            if let Some(r) = with_retries(&t, &ledger, &opts, || {
                t.client.create_multipart((t.now)(), &key, "")
            })
            .await
            {
                if let Some(upload_id) =
                    s3req::xml_text(&String::from_utf8_lossy(&r.2), "UploadId").map(String::from)
                {
                    let mut etags = Vec::new();
                    for (i, p) in parts.iter().enumerate() {
                        if let Some(r) = with_retries(&t, &ledger, &opts, || {
                            t.client.upload_part(
                                (t.now)(),
                                &key,
                                &upload_id,
                                i as u32 + 1,
                                p.clone(),
                            )
                        })
                        .await
                        {
                            if r.0 == 200 {
                                etags.push((
                                    i as u32 + 1,
                                    header(&r.1, "etag")
                                        .unwrap_or("")
                                        .trim_matches('"')
                                        .to_string(),
                                ));
                            }
                        }
                    }
                    if etags.len() == 3 {
                        if let Some(r) = with_retries(&t, &ledger, &opts, || {
                            t.client
                                .complete_multipart((t.now)(), &key, &upload_id, &etags, vec![])
                        })
                        .await
                        {
                            if r.0 == 200 && String::from_utf8_lossy(&r.2).contains("<ETag>") {
                                ledger.writes.lock().expect("lock").insert(
                                    key.clone(),
                                    Rec {
                                        blake3: hash,
                                        size: whole.len() as u64,
                                        content: Content::Parts(made.clone()),
                                    },
                                );
                                ledger.acked();
                                ledger.wrote(whole.len() as u64, &opts, t0).await;
                                mine.push(key.clone());
                                ok = true;
                            }
                        }
                    }
                    if !ok {
                        let _ = with_retries(&t, &ledger, &opts, || {
                            t.client.abort_multipart((t.now)(), &key, &upload_id)
                        })
                        .await;
                    }
                }
            }
            ok
        };
        ledger.ops.fetch_add(1, Ordering::Relaxed);
        if !ok {
            ledger.failed_ops.fetch_add(1, Ordering::Relaxed);
            // GET 40..60 and LIST 60..70 read; the rest write
            if !(40..70).contains(&roll) {
                ledger.failed_writes.fetch_add(1, Ordering::Relaxed);
            }
        }
        ledger.latency(started.elapsed().as_millis() as u64);
        // a trickle: one tiny PUT, then a pause, so a late fault window keeps writes in flight at
        // a byte cost that is noise (REVIEW28 C3-2)
        if !writing && opts.trickle_after_budget && roll < 40 {
            tokio::time::sleep(opts.trickle_pause).await;
        }
    }
}

/// The tests that count into the process-wide [`UNFINISHED`] take turns.
#[cfg(test)]
static COUNTER: Mutex<()> = Mutex::new(());

#[cfg(test)]
mod op_tests {
    use super::{
        capped, cas_outcome, data, op_roll, put_len, retry_wait, unfinished, Content, Ledger,
        LoadEnd, LoadOpts, Millis, Outcome, Rng, COUNTER, TRICKLE_KEYS, UNFINISHED,
    };
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};

    /// CHAOSSTORE28 disk-returns: a 503 asking for 1 s was retried after 200 ms, spending the
    /// drive's share again. A retry waits what Retry-After asks (at most 10 s), and never less
    /// than its backoff; any other answer keeps the backoff.
    #[test]
    fn chaosstore28_a_retry_waits_what_retry_after_asks() {
        let slow = |secs: &str| {
            (
                503u16,
                vec![("retry-after".to_string(), secs.to_string())],
                vec![],
            )
        };
        assert_eq!(retry_wait(1, Some(&slow("1"))), Duration::from_secs(1));
        assert_eq!(retry_wait(1, Some(&slow("60"))), Duration::from_secs(10));
        assert_eq!(retry_wait(6, Some(&slow("0"))), Duration::from_millis(3000));
        assert_eq!(
            retry_wait(1, Some(&(500, vec![], vec![]))),
            Duration::from_millis(200)
        );
        assert_eq!(retry_wait(1, None), Duration::from_millis(200));
    }

    /// ARCH27 K13 (I2): a range read is checked against the bytes the generator made, a whole
    /// object's and a multipart's alike; one of the right length with other bytes is wrong.
    #[test]
    fn k13_a_range_is_checked_by_its_bytes_not_its_length() {
        let whole = Content::Whole { seed: 9 };
        let bytes = data(1000, 9);
        assert_eq!(whole.range(1000, 3, 99), bytes[3..=99].to_vec());
        let mut wrong = bytes[3..=99].to_vec();
        wrong[0] ^= 1;
        assert_ne!(whole.range(1000, 3, 99), wrong, "same length, other bytes");
        let parts = Content::Parts(vec![(10, 1), (10, 2)]);
        let made: Vec<u8> = data(10, 1).into_iter().chain(data(10, 2)).collect();
        assert_eq!(
            parts.range(20, 5, 14),
            made[5..=14].to_vec(),
            "across the parts"
        );
    }

    /// A compare-and-swap retried after an attempt that went unanswered (or failed on the
    /// server) and then refused with 412 says nothing definite: the first attempt may have
    /// applied the write, and the retry then failed on the write's own new ETag. Recorded as a
    /// refusal, the checker of I3 found no linear order for a history that had one (chaos
    /// datacenter-loss). A 412 at the first answer is a refusal; a 200 is the write.
    #[test]
    fn a_refusal_after_an_unanswered_attempt_is_unknown() {
        let refused = (412u16, vec![], vec![]);
        let value = "{\"w\":1}";
        let md5 = azinit::util::md5_hex(value.as_bytes());
        assert_eq!(
            cas_outcome(Some(&refused), true, value),
            (Outcome::Unknown, Some(md5.clone()))
        );
        assert_eq!(
            cas_outcome(Some(&refused), false, value),
            (Outcome::Failed, None)
        );
        let applied = (
            200u16,
            vec![("etag".to_string(), "\"e1\"".to_string())],
            vec![],
        );
        assert_eq!(
            cas_outcome(Some(&applied), true, value),
            (Outcome::Ok(Some("e1".into())), Some("e1".into()))
        );
        assert_eq!(
            cas_outcome(None, false, value),
            (Outcome::Unknown, Some(md5))
        );
    }

    /// The write budget bounds what the load writes: past it a worker writes nothing, also once
    /// its deletes left it without keys of its own (then it lists instead). Within the budget a
    /// worker without keys puts one, so its reads have something to read. This is the SOAK's
    /// load (no trickle): its end check reads back what was acknowledged, so writes stop.
    #[test]
    fn c3_2_past_the_budget_the_soak_load_writes_nothing() {
        for roll in 0..100 {
            assert!(
                op_roll(roll, false, true, false) >= 40,
                "roll {roll} with keys"
            );
            let r = op_roll(roll, false, false, false);
            assert!((60..70).contains(&r), "roll {roll} without keys: {r}");
            assert!(
                op_roll(roll, true, false, false) < 40,
                "roll {roll}: within the budget it puts"
            );
        }
        // and its default: no trickle
        assert!(!LoadOpts::default().trickle_after_budget);
    }

    /// Past the budget the deletes stop too: a soak that kept deleting its keys after it stopped
    /// writing had none left at its end, and its check read nothing back ("0 acknowledged").
    /// A delete roll turns into a read of its own keys; within the budget it deletes. A trickle
    /// keeps them off as well (C3-4).
    #[test]
    fn c3_2_past_the_budget_no_roll_is_a_delete_either() {
        for trickle in [false, true] {
            for roll in 0..100 {
                let r = op_roll(roll, false, true, trickle);
                assert!(!(70..80).contains(&r), "roll {roll} with keys: {r}");
                assert!(!(70..80).contains(&op_roll(roll, false, false, trickle)));
            }
        }
        assert_eq!(
            op_roll(75, true, true, false),
            75,
            "within the budget it deletes"
        );
    }

    /// REVIEW28 C3-2: past the budget a TRICKLE load keeps putting: every PUT roll stays a PUT
    /// (a worker without keys puts its first), deletes stay off. At HEAD `op_roll` took three
    /// arguments and turned every PUT roll past the budget into a GET, so no write was in flight
    /// in a fault window long after the budget - the invariants judged a quiet store.
    #[test]
    fn c3_2_past_the_budget_a_trickle_load_still_puts() {
        for roll in 0..40 {
            assert_eq!(op_roll(roll, false, true, true), roll, "roll {roll}: a PUT");
            assert!(
                op_roll(roll, false, false, true) < 40,
                "roll {roll}: a worker without keys puts its first"
            );
        }
        for roll in 70..80 {
            assert!(
                (40..60).contains(&op_roll(roll, false, true, true)),
                "roll {roll}: a DELETE roll reads"
            );
        }
    }

    /// A trickle's objects are tiny and never a medium one; within the budget the draws are the
    /// ones the inline expression made (a seeded soak keeps its stream).
    #[test]
    fn c3_2_a_trickle_put_is_tiny_and_the_budget_draws_are_unchanged() {
        let opts = LoadOpts::default();
        let mut rng = Rng(0x1234_5678);
        for n in 0..200u64 {
            let size = put_len(n, &opts, false, &mut rng);
            assert!((1..=4096).contains(&size), "n {n}: {size}");
        }
        let mut a = Rng(99);
        let mut b = Rng(99);
        for n in 1..300u64 {
            let before = if (n as usize).is_multiple_of(opts.medium_every) {
                5 * 1024 * 1024 + 11
            } else {
                a.below(opts.small_max as u64) as usize + 1
            };
            assert_eq!(put_len(n, &opts, true, &mut b), before, "n {n}");
        }
        assert_eq!(a.next(), b.next(), "the same number of draws");
    }

    /// A trickling worker at its cap reads instead of putting; one below it, or within the
    /// budget, or without a trickle, is not touched.
    #[test]
    fn c3_2_a_worker_at_its_key_cap_reads_instead_of_putting() {
        for roll in 0..40 {
            assert!(
                (40..60).contains(&capped(roll, false, true, TRICKLE_KEYS)),
                "roll {roll}"
            );
            assert_eq!(capped(roll, false, true, TRICKLE_KEYS - 1), roll);
            assert_eq!(capped(roll, true, true, 10_000), roll, "within the budget");
            assert_eq!(capped(roll, false, false, 10_000), roll, "no trickle");
        }
        assert_eq!(
            capped(55, false, true, TRICKLE_KEYS),
            55,
            "a read stays a read"
        );
    }

    /// REVIEW28 C3-2: the ledger knows WHEN writes were acknowledged, so a fault window can be
    /// asked whether writes were in flight in it.
    #[test]
    fn c3_2_writes_acked_between_counts_only_the_window() {
        let l = Ledger::default();
        for t in [10, 20, 30, 40, 50] {
            l.acked_at.lock().expect("lock").push(Millis::new(t));
        }
        let ms = Millis::new;
        assert_eq!(l.writes_acked_between(ms(20), ms(40)), 3, "the edges count");
        assert_eq!(l.writes_acked_between(ms(21), ms(39)), 1);
        assert_eq!(l.writes_acked_between(ms(60), ms(90)), 0, "a quiet window");
        assert_eq!(l.acked_stamps().len(), 5);
        l.waive("a test");
    }

    /// REVIEW28 C3-1: a ledger is FINISHED once it was judged or waived (or did nothing); one that
    /// did something and was never judged is STOPPED, whatever `stop()` was called.
    #[test]
    fn c3_1_a_ledger_nobody_judged_is_stopped_and_a_judged_or_waived_one_is_finished() {
        let idle = Ledger::default();
        assert!(
            matches!(idle.end(), LoadEnd::Finished(s) if s.ops == 0),
            "a load that did nothing has nothing unchecked"
        );
        let l = Ledger::default();
        l.ops.store(7, Ordering::Relaxed);
        assert_eq!(
            l.end(),
            LoadEnd::Stopped,
            "7 operations, nobody judged them"
        );
        l.judged();
        assert!(matches!(l.end(), LoadEnd::Finished(s) if s.ops == 7 && s.waived.is_none()));
        let w = Ledger::default();
        w.ops.store(3, Ordering::Relaxed);
        w.waive("the soak judges each window itself");
        match w.end() {
            LoadEnd::Finished(s) => assert_eq!(
                s.waived.as_deref(),
                Some("the soak judges each window itself"),
                "a waived ledger says why"
            ),
            other => panic!("{other:?}"),
        }
    }

    /// REVIEW28 C3-1: a ledger dropped after work nobody judged is counted as an unfinished load -
    /// once - and `summary` fails the run for it; one that was judged, or waived, or whose load
    /// was already counted for being dropped without `stop()`, is not counted again. At HEAD
    /// `stop()` alone met the guard, so the scenarios that stopped their load and never judged
    /// the ledger (site-drain, bucket-move-under-load) were not seen.
    #[test]
    fn c3_1_a_scenario_that_stops_its_load_and_never_judges_the_ledger_is_counted() {
        let _turn = COUNTER.lock().unwrap_or_else(|p| p.into_inner());
        let before = unfinished();
        // the shape of a scenario that stops and returns: stop() gave the ledger, nobody judged it
        {
            let ledger = Ledger::default();
            ledger.ops.store(5, Ordering::Relaxed);
        }
        assert_eq!(
            unfinished(),
            before + 1,
            "an unjudged ledger is counted when it is dropped"
        );
        // a scenario that judges, and a harness that waives, are not
        {
            let judged = Ledger::default();
            judged.ops.store(5, Ordering::Relaxed);
            judged.judged();
            let waived = Ledger::default();
            waived.ops.store(5, Ordering::Relaxed);
            waived.waive("a test");
            let idle = Ledger::default();
            drop(idle);
        }
        assert_eq!(
            unfinished(),
            before + 1,
            "judged, waived and idle ledgers are not counted"
        );
        // the run fails for the one that was
        let mut ok = super::super::Suite::new("e2e/fine");
        ok.add("a check", Instant::now(), Ok("fine".into()));
        assert_eq!(
            super::super::summary_of(std::slice::from_ref(&ok), unfinished()),
            1
        );
        // put the process-wide count back for the tests that read it
        UNFINISHED.fetch_sub(1, Ordering::Relaxed);
        assert_eq!(unfinished(), before);
    }
}

/// The load generator over a stand-in S3 (REVIEW28 C3-1, C3-2): real workers, real HTTP, an
/// in-memory store behind a stub server.
#[cfg(test)]
mod stub_tests {
    use super::*;
    use crate::ctl::stub_http::{Reply, Seen, StubServer};
    use azlin_proto::units::ByteSize;

    const BUCKET: &str = "test-bucket";

    /// An in-memory S3 (path style, `/bucket/key`): PUT keeps the body and answers its MD5 as the
    /// ETag, GET reads it back (a range too), DELETE removes it, LIST answers an empty bucket.
    fn memory_s3() -> StubServer {
        let store: Arc<Mutex<HashMap<String, Vec<u8>>>> = Arc::default();
        StubServer::start(move |req: &Seen| {
            let path = req.path.split('?').next().unwrap_or("");
            let key = path
                .trim_start_matches('/')
                .strip_prefix(BUCKET)
                .unwrap_or("")
                .trim_start_matches('/')
                .to_string();
            let mut store = store.lock().unwrap_or_else(|p| p.into_inner());
            match req.method.as_str() {
                "PUT" => {
                    let etag = format!("\"{}\"", azinit::util::md5_hex(&req.body));
                    store.insert(key, req.body.clone());
                    Reply {
                        status: 200,
                        headers: vec![("etag".into(), etag)],
                        body: Vec::new(),
                    }
                }
                "GET" if key.is_empty() => {
                    Reply::text(200, "<ListBucketResult></ListBucketResult>")
                }
                "GET" => match store.get(&key) {
                    None => Reply::text(404, "<Error><Code>NoSuchKey</Code></Error>"),
                    Some(body) => {
                        let etag = format!("\"{}\"", azinit::util::md5_hex(body));
                        let range = req
                            .header("range")
                            .and_then(|r| r.strip_prefix("bytes="))
                            .and_then(|r| r.split_once('-'))
                            .and_then(|(a, b)| {
                                Some((a.parse::<usize>().ok()?, b.parse::<usize>().ok()))
                            });
                        let (status, bytes) = match range {
                            Some((start, end)) => {
                                let end =
                                    end.unwrap_or(usize::MAX).min(body.len().saturating_sub(1));
                                (206, body.get(start..=end).unwrap_or_default().to_vec())
                            }
                            None => (200, body.clone()),
                        };
                        Reply {
                            status,
                            headers: vec![("etag".into(), etag)],
                            body: bytes,
                        }
                    }
                },
                "DELETE" => {
                    store.remove(&key);
                    Reply {
                        status: 204,
                        headers: Vec::new(),
                        body: Vec::new(),
                    }
                }
                _ => Reply::text(405, ""),
            }
        })
    }

    fn target_of(base: &str) -> Target {
        Target {
            endpoint: base.to_string(),
            nodes: vec![base.to_string()],
            bucket: BUCKET.into(),
            client: s3req::S3Client::with_static_keys(base, BUCKET, "AKID", "secret"),
            http: crate::ctl::http::client(Duration::from_secs(10)).expect("an HTTP client"),
            now: azinit::util::now,
            token_url: None,
        }
    }

    fn small_load(trickle: bool) -> LoadOpts {
        LoadOpts {
            workers: 2,
            hot_keys: 1,
            small_max: 6_000,
            medium_every: usize::MAX,
            with_multipart: false,
            retries: 0,
            op_timeout: Duration::from_secs(5),
            write_budget_bytes: ByteSize::new(30_000),
            write_rate_bytes: 1 << 30,
            seed: 7,
            trickle_after_budget: trickle,
            trickle_pause: Duration::from_millis(20),
            ..LoadOpts::default()
        }
    }

    /// The PUTs of the workers' own keys the store took (the hot key's compare-and-swap puts are
    /// not the load's writes), as their sizes in the order they came.
    fn put_sizes(s3: &StubServer) -> Vec<usize> {
        s3.seen()
            .iter()
            .filter(|r| r.method == "PUT" && !r.path.contains("/hot/"))
            .map(|r| r.body.len())
            .collect()
    }

    /// REVIEW28 C3-2, through `LoadGen` over a stand-in S3: a load whose write budget is spent
    /// keeps putting tiny objects when it trickles - acknowledged, in the ledger, stamped - and
    /// writes nothing more when it does not (the soak's load). At HEAD the trickle did not exist:
    /// after the budget no PUT left the generator, and the late fault windows of the scenarios ran
    /// with no write in flight.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn c3_2_a_trickle_load_acknowledges_puts_past_its_budget_and_the_soak_load_does_not() {
        for trickle in [true, false] {
            let s3 = memory_s3();
            let load = LoadGen::start(target_of(&s3.base), small_load(trickle), "c3/");
            tokio::time::sleep(Duration::from_millis(2_000)).await;
            let ledger = load.stop().await;
            // the stand-in store is the check here: the invariants are not run
            ledger.waive("a test of the load generator over a stand-in store");
            let budget = 30_000;
            assert!(
                ledger.bytes_written.load(Ordering::Relaxed) >= budget,
                "the budget was not spent in 2 s ({}): the test proves nothing",
                ledger.summary()
            );
            let sizes = put_sizes(&s3);
            // PUTs that left once the budget was spent, with room for the ones in flight at that
            // moment (a worker decides before it knows the other worker's write was acknowledged)
            let mut sent = 0usize;
            let after: Vec<usize> = sizes
                .iter()
                .filter(|len| {
                    let late = sent >= budget as usize + 2 * 6_000;
                    sent += **len;
                    late
                })
                .copied()
                .collect();
            if trickle {
                assert!(
                    after.len() >= 5,
                    "{} PUTs after the budget with the trickle on",
                    after.len()
                );
                assert!(
                    after.iter().all(|len| (1..=4096).contains(len)),
                    "a trickle's objects are tiny: {after:?}"
                );
                // each one acknowledged and stamped
                assert!(
                    ledger.acked_stamps().len() >= sizes.len(),
                    "{} stamps for {} PUTs",
                    ledger.acked_stamps().len(),
                    sizes.len()
                );
                let now = window::now();
                assert!(ledger.writes_acked_between(Millis::ZERO, now) >= sizes.len());
            } else {
                assert!(
                    after.is_empty(),
                    "the soak's load wrote {} PUTs past its budget: {after:?}",
                    after.len()
                );
            }
        }
    }

    /// REVIEW28 C3-1, through `LoadGen`: a scenario that stops its load and returns without
    /// judging the ledger is counted when the ledger goes; one that hands the ledger to the
    /// invariants (here: the part of `check_all` that marks it) is not.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn c3_1_a_load_stopped_and_never_judged_is_counted_when_its_ledger_goes() {
        let turn = COUNTER.lock().unwrap_or_else(|p| p.into_inner());
        let before = unfinished();
        let s3 = memory_s3();
        {
            let load = LoadGen::start(target_of(&s3.base), small_load(false), "c3/stopped/");
            tokio::time::sleep(Duration::from_millis(300)).await;
            // site-drain's shape: stop, read back by hand, return
            let ledger = load.stop().await;
            assert!(
                ledger.ops.load(Ordering::Relaxed) > 0,
                "the load did something"
            );
            assert_eq!(ledger.end(), LoadEnd::Stopped);
        }
        assert_eq!(unfinished(), before + 1, "the unjudged ledger was counted");
        {
            let load = LoadGen::start(target_of(&s3.base), small_load(false), "c3/judged/");
            tokio::time::sleep(Duration::from_millis(300)).await;
            let ledger = load.stop().await;
            ledger.judged();
            assert!(matches!(ledger.end(), LoadEnd::Finished(s) if s.ops > 0));
        }
        assert_eq!(unfinished(), before + 1, "the judged one was not");
        UNFINISHED.fetch_sub(1, Ordering::Relaxed);
        drop(turn);
    }
}
