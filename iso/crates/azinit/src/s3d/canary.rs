//! The storage canary: a bucket written and verified around the clock, so a store that loses or
//! damages bytes is noticed by us before a customer notices it. Each round writes a few objects
//! whose bytes follow from their keys (any runner checks any object without a ledger), reads back
//! what it wrote, what the round before wrote and a sample of the older objects, checks that the
//! listing still has every object it expects, and deletes what passed the retention. Every round
//! goes into `canary_runs`; the watcher pages on a round with damage (`canary-failed`) and warns
//! when the rounds stop (`canary-stalled`).
//!
//! Its production home (ARCH27 M41): each block's leader runs a round every
//! [`ROUND_EVERY`] on its block's canary buckets ([`canary_buckets`]) through its own S3
//! port on the loopback, with a credential it issues from the block secret it holds unsealed (as
//! the archives do). `azctl canary` runs the same round from an operator's computer. Its reads go
//! to the disks, not to the node's object cache ([`is_canary_bucket`]): a read from memory proves
//! the memory.

use std::collections::BTreeSet;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use azlin_proto::args;
use azlin_proto::control::ControlSnapshot;
use azlin_proto::creds::{self, Perms};
use azlin_proto::hrana::Stmt;
use azlin_proto::s3req::{self, S3Client};
use azlin_proto::units::{ByteSize, Days, Secs, UnixSecs};
use serde::Serialize;

use super::Node;
use crate::util::http::ControlClient;

/// The canary's bucket: on one block this name, on any other `azlin-canary-<anything>` (bucket
/// names are global), so every block's leader finds its own ([`canary_buckets`]).
pub const BUCKET: &str = "azlin-canary";
/// How often a block's leader runs a round: well inside `canary-stalled`'s 3 hours.
pub const ROUND_EVERY: Secs = Secs::mins(15);
/// What a leader's round writes, reads back and keeps: `azctl canary`'s defaults.
pub const OBJECTS: usize = 5;
pub const SAMPLE: usize = 16;
pub const RETENTION: Secs = Secs::hours(48);
/// The largest answer a round reads: its biggest object, with room.
const BODY_MAX: usize = 8 << 20;

/// Every canary object's key starts with this.
pub const PREFIX: &str = "canary/";
/// The sizes of a round's objects, cycled: empty, one byte, a page, past one shard, and across
/// the 4 MiB chunk border.
pub const SIZES: [usize; 5] = [0, 1, 4096, (1 << 20) + 7, (4 << 20) + 1];
/// The most canary objects one round lists, so memory stays bounded whatever the bucket holds.
pub const MAX_LISTED: usize = 200_000;
/// `canary_runs` rows are kept this long.
pub const KEEP_RUNS: Secs = Days::new(30).secs();
/// A read or write is tried this often, 2 s apart, before it counts as failed: a node that
/// restarts must not page.
pub const TRIES: u32 = 15;

pub fn key(round_at: UnixSecs, i: usize, size: ByteSize) -> String {
    format!("{PREFIX}{}/{i:02}-{}", round_at.get(), size.get())
}

/// `(round, size)` of a canary key; none for any other key.
pub fn parse_key(key: &str) -> Option<(UnixSecs, ByteSize)> {
    let rest = key.strip_prefix(PREFIX)?;
    let (round, name) = rest.split_once('/')?;
    let (_, size) = name.split_once('-')?;
    Some((
        UnixSecs::new(round.parse().ok()?),
        ByteSize::new(size.parse().ok()?),
    ))
}

/// The bytes of the object under `key`: BLAKE3's output stream over the key.
pub fn pattern(key: &str, size: ByteSize) -> Vec<u8> {
    let mut out = vec![0u8; size.to_usize()];
    let mut h = blake3::Hasher::new();
    h.update(b"azlin-canary-v1");
    h.update(key.as_bytes());
    h.finalize_xof().fill(&mut out);
    out
}

/// What a round reads back, deletes and misses.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RoundPlan {
    pub verify: Vec<String>,
    pub delete: Vec<String>,
    /// Objects the round expected (its own and the previous round's) that the listing lacks.
    pub missing: Vec<String>,
}

/// splitmix64 for the sample.
fn next_random(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// A round's plan: read back `fresh` and `previous`, plus `sample` other listed objects chosen by
/// `seed`; delete the listed objects older than `retention`; report the expected ones the listing
/// lacks.
pub fn plan_round(
    listed: &[String],
    previous: &[String],
    fresh: &[String],
    now: UnixSecs,
    retention: Secs,
    sample: usize,
    seed: u64,
) -> RoundPlan {
    let set: BTreeSet<&String> = listed.iter().collect();
    let expired = |k: &str| {
        parse_key(k).is_some_and(|(at, _)| now.since(at).is_some_and(|age| age > retention))
    };
    let mut plan = RoundPlan {
        delete: listed.iter().filter(|k| expired(k)).cloned().collect(),
        ..Default::default()
    };
    for k in previous.iter().chain(fresh) {
        if !set.contains(k) {
            plan.missing.push(k.clone());
        } else if !expired(k) && !plan.verify.contains(k) {
            plan.verify.push(k.clone());
        }
    }
    let others: Vec<&String> = listed
        .iter()
        .filter(|k| parse_key(k).is_some() && !expired(k))
        .filter(|k| !previous.contains(k) && !fresh.contains(k))
        .collect();
    let mut picked = BTreeSet::new();
    let mut state = seed;
    while picked.len() < sample.min(others.len()) {
        picked.insert(next_random(&mut state) % others.len() as u64);
    }
    for i in picked {
        if let Some(k) = usize::try_from(i).ok().and_then(|i| others.get(i)) {
            plan.verify.push((*k).clone());
        }
    }
    plan
}

/// One round's outcome, as `canary_runs` and the text show it.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Round {
    pub at: UnixSecs,
    pub bucket: String,
    pub written: u64,
    /// Writes that failed: never acknowledged, so not damage, but shown.
    pub write_failures: Vec<String>,
    pub verified: u64,
    pub lost: Vec<String>,
    pub wrong: Vec<String>,
    pub unreadable: Vec<String>,
    pub deleted: u64,
    pub ok: bool,
}

impl Round {
    /// Sets and returns `ok`: something written and read back, nothing lost, wrong or unreadable.
    /// A round that wrote and verified nothing was green with no evidence (TESTREVIEW27
    /// a_round_that_verified_nothing_is_not_ok).
    pub fn judge(&mut self) -> bool {
        self.ok = self.written > 0
            && self.verified > 0
            && self.lost.is_empty()
            && self.wrong.is_empty()
            && self.unreadable.is_empty();
        self.ok
    }

    /// Whether the round found damage: an object lost, wrong or unreadable. A round that wrote or
    /// verified nothing is not green ([`Round::judge`]) but proves nothing about stored bytes
    /// either: "no evidence" is not damage (REVIEW28 B1-2).
    pub fn damaged(&self) -> bool {
        !(self.lost.is_empty() && self.wrong.is_empty() && self.unreadable.is_empty())
    }

    /// The first problems in words, for the `canary_runs` row and the page's reader.
    pub fn detail(&self) -> String {
        let mut parts = Vec::new();
        for (what, v) in [
            ("lost", &self.lost),
            ("wrong bytes", &self.wrong),
            ("unreadable", &self.unreadable),
            ("writes failed", &self.write_failures),
        ] {
            if !v.is_empty() {
                let first: Vec<&str> = v.iter().take(3).map(String::as_str).collect();
                parts.push(format!("{} {what} ({})", v.len(), first.join(", ")));
            }
        }
        if self.written == 0 {
            parts.push("nothing written".into());
        }
        if self.verified == 0 {
            parts.push("nothing verified".into());
        }
        if parts.is_empty() {
            "ok".into()
        } else {
            parts.join("; ")
        }
    }
}

pub struct CanaryOpts {
    pub bucket: String,
    /// Objects one round writes (sizes cycle through [`SIZES`]).
    pub objects: usize,
    pub retention: Secs,
    /// Older objects one round reads back.
    pub sample: usize,
}

/// `(status, body)` of one request.
type Reply = (u16, Vec<u8>);

/// Sends with retries on transport errors and 5xx; the last answer or error.
async fn with_retries(
    http: &reqwest::Client,
    mut build: impl FnMut() -> s3req::SignedRequest,
) -> anyhow::Result<Reply> {
    let mut last = None;
    for attempt in 0..TRIES {
        if attempt > 0 {
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        match crate::util::http::send_signed_capped(http, build(), BODY_MAX).await {
            Ok((status, _, body)) if status < 500 => return Ok((status, body)),
            Ok((status, _, _)) => last = Some(anyhow::anyhow!("{status}")),
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap_or_else(|| anyhow::anyhow!("no attempt")))
}

/// Every canary key the bucket lists, at most [`MAX_LISTED`].
async fn list_all(http: &reqwest::Client, c: &S3Client) -> anyhow::Result<Vec<String>> {
    let now = crate::util::now;
    let mut keys = Vec::new();
    let mut token: Option<String> = None;
    loop {
        let t = token.clone();
        let r = with_retries(http, || {
            c.list_v2(now(), PREFIX, None, 1000, t.as_deref(), None)
        })
        .await?;
        anyhow::ensure!(r.0 == 200, "list: {}", r.0);
        let page = s3req::parse_list_v2(&String::from_utf8_lossy(&r.1));
        keys.extend(page.contents.into_iter().map(|o| o.key));
        if !page.is_truncated || keys.len() >= MAX_LISTED {
            break;
        }
        token = page.next_token;
    }
    keys.truncate(MAX_LISTED);
    Ok(keys)
}

/// One round through `c` (a client of `o.bucket`). `previous` are the keys the round before
/// wrote (empty for a runner's first round). Returns the round and the keys it wrote. The
/// round's time seeds its sample, so every round reads back other old objects.
pub async fn run_round(
    http: &reqwest::Client,
    c: &S3Client,
    o: &CanaryOpts,
    previous: &[String],
) -> anyhow::Result<(Round, Vec<String>)> {
    let now = crate::util::now;
    let at = UnixSecs::new(now());
    let mut round = Round {
        at,
        bucket: o.bucket.clone(),
        ..Default::default()
    };
    let mut fresh = Vec::new();
    for i in 0..o.objects {
        let size = ByteSize::of_len(SIZES.get(i % SIZES.len()).copied().unwrap_or(0));
        let k = key(at, i, size);
        let body = pattern(&k, size);
        match with_retries(http, || c.put_object(now(), &k, body.clone(), "", vec![])).await {
            Ok(r) if r.0 == 200 => {
                round.written += 1;
                fresh.push(k);
            }
            Ok(r) => round.write_failures.push(format!("{k}: {}", r.0)),
            Err(e) => round.write_failures.push(format!("{k}: {e}")),
        }
    }
    let listed = list_all(http, c).await?;
    let plan = plan_round(
        &listed,
        previous,
        &fresh,
        at,
        o.retention,
        o.sample,
        at.get().unsigned_abs(),
    );
    round.lost = plan.missing.clone();
    for k in &plan.verify {
        round.verified += 1;
        let size = parse_key(k).map(|(_, s)| s).unwrap_or_default();
        match with_retries(http, || c.get_object(now(), k, None, vec![])).await {
            Ok(r) if r.0 == 200 && r.1 == pattern(k, size) => {}
            Ok(r) if r.0 == 200 => round.wrong.push(format!("{k}: {} bytes differ", r.1.len())),
            Ok(r) if r.0 == 404 => round.lost.push(k.clone()),
            Ok(r) => round.unreadable.push(format!("{k}: {}", r.0)),
            Err(e) => round.unreadable.push(format!("{k}: {e}")),
        }
    }
    for k in &plan.delete {
        // an expired object that could not be deleted is planned again next round
        if let Ok(r) = with_retries(http, || c.delete_object(now(), k)).await {
            if r.0 == 204 || r.0 == 200 {
                round.deleted += 1;
            }
        }
    }
    round.judge();
    Ok((round, fresh))
}

/// The statements that put a round into `canary_runs` and the rows past their time out of it.
///
/// The row is stamped by the control database's clock, in `at` (the key, with the bucket) and in
/// `received_at` (REVIEW28 B1-3, B2-7): the round's own time on this computer's clock is no part of
/// it, so two leaders (or a leader and `azctl canary --loop`) whose clocks disagree still write
/// rounds that order, and a clock hours off neither hides a round from the watcher's window nor
/// holds `canary-stalled` open. A bucket's round of the same second replaces the one before; another
/// bucket's does not. Rows past [`KEEP_RUNS`] go by the same clock.
pub fn record_stmts(r: &Round) -> Vec<Stmt> {
    let n = |v: u64| i64::try_from(v).unwrap_or(i64::MAX);
    let count = |v: &Vec<String>| i64::try_from(v.len()).unwrap_or(i64::MAX);
    let detail = r.detail();
    let now = azlin_proto::control::DB_NOW_SQL;
    vec![
        Stmt::new(
            format!("insert or replace into canary_runs (at, bucket, ok, written, verified, lost, wrong, unreadable, detail, received_at) values ({now}, ?, ?, ?, ?, ?, ?, ?, ?, {now})"),
            args![r.bucket.as_str(), r.ok, n(r.written), n(r.verified), count(&r.lost), count(&r.wrong), count(&r.unreadable), detail.as_str()],
        ),
        Stmt::new(
            format!("delete from canary_runs where at < {now} - ?"),
            args![KEEP_RUNS],
        ),
    ]
}

/// The round into `canary_runs` ([`record_stmts`]), in one transaction.
pub async fn record(client: &ControlClient, r: &Round) -> anyhow::Result<()> {
    client
        .transaction(&record_stmts(r))
        .await
        .map_err(|e| anyhow::anyhow!("canary_runs: {e}"))?;
    Ok(())
}

/// Whether `name` is a canary bucket: [`BUCKET`], or `azlin-canary-<anything>`. One rule for the
/// round's buckets and for the S3 front, whose reads of such a bucket go to the disks and not to
/// the object cache (REVIEW28 B1-4).
pub fn is_canary_bucket(name: &str) -> bool {
    name == BUCKET
        || name
            .strip_prefix(BUCKET)
            .and_then(|r| r.strip_prefix('-'))
            .is_some_and(|r| !r.is_empty())
}

/// The canary buckets of block `block_id`: [`BUCKET`] or `azlin-canary-*` on it, not deleted and
/// writable. Another block's are its own leader's.
pub fn canary_buckets(snap: &ControlSnapshot, block_id: i64) -> Vec<String> {
    snap.buckets
        .iter()
        .filter(|b| b.block_id == block_id && b.deleted_at.is_none() && !b.read_only)
        .filter(|b| is_canary_bucket(&b.name))
        .map(|b| b.name.clone())
        .collect()
}

/// A client of `bucket` through this node's own S3 port on the loopback, with a credential the
/// node issues from its block's current secret.
fn self_client(node: &Node, bucket: &str) -> Result<(S3Client, reqwest::Client), String> {
    let st = node.control.get();
    let block = u32::try_from(st.block().ok_or("no block")?.id).map_err(|_| "block id")?;
    let t = crate::util::now();
    let es = st.current_epoch_secret(t).ok_or("no epoch secret")?;
    let principal = creds::new_principal(
        block,
        t,
        "d_canary",
        bucket,
        Perms::Rw,
        None,
        Some("leader".into()),
    )
    .with_gen(es.gen());
    let c = creds::issue(es.secret.expose(), &principal);
    let (url, http) = node.self_target();
    Ok((S3Client::new(&url, bucket, &c), http))
}

/// Every [`ROUND_EVERY`], from each block's leader, a round on each of its block's canary
/// buckets into `canary_runs` (ARCH27 M41). A block without one runs none (`canary-stalled` warns
/// a day after the first server).
pub async fn canary_loop(node: Arc<Node>) {
    tokio::time::sleep(Duration::from_secs(
        super::Intervals::as_built().canary_first,
    ))
    .await;
    // what each bucket's round before wrote, while this node leads
    let mut previous: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    loop {
        if node.raft.is_leader().await && !node.draining.load(Ordering::Relaxed) {
            let st = node.control.get();
            let buckets = st
                .block()
                .map(|b| canary_buckets(&st.snap, b.id))
                .unwrap_or_default();
            drop(st);
            previous.retain(|b, _| buckets.contains(b));
            for bucket in buckets {
                if let Err(e) = leader_round(&node, &bucket, &mut previous).await {
                    log::warn!(target: "azlin::canary", "canary {bucket}: {e}");
                }
            }
        } else {
            // a node that leads again starts over: another leader's rounds came between
            previous.clear();
        }
        tokio::time::sleep(ROUND_EVERY.to_duration()).await;
    }
}

async fn leader_round(
    node: &Node,
    bucket: &str,
    previous: &mut std::collections::BTreeMap<String, Vec<String>>,
) -> anyhow::Result<()> {
    let client = node
        .control
        .client()
        .ok_or_else(|| anyhow::anyhow!("no control plane"))?;
    let (c, http) = self_client(node, bucket).map_err(|e| anyhow::anyhow!(e))?;
    let o = CanaryOpts {
        bucket: bucket.to_string(),
        objects: OBJECTS,
        retention: RETENTION,
        sample: SAMPLE,
    };
    let prev = previous.remove(bucket).unwrap_or_default();
    let (round, fresh) = run_round(&http, &c, &o, &prev).await?;
    previous.insert(bucket.to_string(), fresh);
    if round.damaged() {
        log::error!(target: "azlin::canary", "canary {bucket}: DAMAGE: {}", round.detail());
    } else if !round.ok {
        log::warn!(target: "azlin::canary", "canary {bucket}: no evidence: {}", round.detail());
    }
    record(client, &round).await
}

#[cfg(test)]
#[path = "canary_tests.rs"]
mod tests;
