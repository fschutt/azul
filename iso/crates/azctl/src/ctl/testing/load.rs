//! The AzDrive-profile load generator (§16.4): mixed PUT / GET / range / list / delete / conditional CAS /
//! multipart against the endpoint, with retries, recording every acknowledged write (key, BLAKE3) in a
//! ledger and the hot keys' histories for the linearizability checker.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use azlin_proto::s3req;

use super::linearizability::{Event, Op, Outcome};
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

/// Loads started and dropped without [`LoadGen::stop`]: their acknowledged writes were never
/// checked (ARCH27 K13: two scenarios never called finish). [`super::summary`] fails the run on
/// any.
static UNFINISHED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// How many loads were never finished in this process.
pub fn unfinished() -> usize {
    UNFINISHED.load(Ordering::Relaxed)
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
}

/// The operation a worker's dice `roll` (0..100) turns into, by the bands of `worker`: below 40
/// a PUT, 40..60 a GET of its own keys, 60..70 a LIST, 70..80 a DELETE, then CAS and multipart.
/// Past the write budget a PUT or a DELETE turns into a read of its own keys, or into a LIST once
/// it has none: the objects acknowledged by then stay for the end check to read back. Within the
/// budget a worker without keys puts one, so its reads have something to read.
fn op_roll(roll: u64, budget_left: bool, have_keys: bool) -> u64 {
    match (budget_left, have_keys) {
        (true, false) => roll % 40,
        (false, false) => 60 + roll % 10,
        (false, true) if roll < 40 => 40 + roll % 20,
        (false, true) if (70..80).contains(&roll) => 40 + roll % 20,
        _ => roll,
    }
}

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

/// The running load. [`LoadGen::stop`] ends it and hands over its ledger for the checks; one
/// dropped without it counts as unfinished and fails the run.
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
        let roll = op_roll(rng.below(100), ledger.budget_left(&opts), !mine.is_empty());
        let ok = if roll < 40 {
            // PUT
            let key = format!("{prefix}w{w}/{n:06}.bin");
            let size = if (n as usize).is_multiple_of(opts.medium_every) {
                5 * 1024 * 1024 + 11
            } else {
                rng.below(opts.small_max as u64) as usize + 1
            };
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
    }
}

#[cfg(test)]
mod op_tests {
    use super::op_roll;
    use super::{cas_outcome, data, retry_wait, Content, Outcome};
    use std::time::Duration;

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
    /// worker without keys puts one, so its reads have something to read.
    #[test]
    fn past_the_budget_no_roll_is_a_put() {
        for roll in 0..100 {
            assert!(op_roll(roll, false, true) >= 40, "roll {roll} with keys");
            let r = op_roll(roll, false, false);
            assert!((60..70).contains(&r), "roll {roll} without keys: {r}");
            assert!(
                op_roll(roll, true, false) < 40,
                "roll {roll}: within the budget it puts"
            );
        }
    }

    /// Past the budget the deletes stop too: a soak that kept deleting its keys after it stopped
    /// writing had none left at its end, and its check read nothing back ("0 acknowledged").
    /// A delete roll turns into a read of its own keys; within the budget it deletes.
    #[test]
    fn past_the_budget_no_roll_is_a_delete_either() {
        for roll in 0..100 {
            let r = op_roll(roll, false, true);
            assert!(!(70..80).contains(&r), "roll {roll} with keys: {r}");
            assert!(!(70..80).contains(&op_roll(roll, false, false)));
        }
        assert_eq!(op_roll(75, true, true), 75, "within the budget it deletes");
    }
}
