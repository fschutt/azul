//! `azctl canary [--bucket azlin-canary] [--loop]`: a bucket written and verified around the
//! clock, so a store that loses or damages bytes is noticed by us before a customer notices it.
//! Each round writes a few objects whose bytes follow from their keys (any runner checks any
//! object without a ledger), reads back what it wrote, what the round before wrote and a sample
//! of the older objects, checks that the listing still has every object it expects, and deletes
//! what passed the retention. Every round goes into `canary_runs`; the watcher pages on a round
//! with damage (`canary-failed`) and warns when the rounds stop (`canary-stalled`).

use std::collections::BTreeSet;
use std::time::Duration;

use azlin_proto::args;
use azlin_proto::creds::Perms;
use azlin_proto::s3req::{self, S3Client};
use serde::Serialize;

use super::control::Ctl;
use super::testing::{send, Reply};

/// Every canary object's key starts with this.
pub const PREFIX: &str = "canary/";
/// The sizes of a round's objects, cycled: empty, one byte, a page, past one shard, and across
/// the 4 MiB chunk border.
pub const SIZES: [usize; 5] = [0, 1, 4096, (1 << 20) + 7, (4 << 20) + 1];
/// The most canary objects one round lists, so memory stays bounded whatever the bucket holds.
const MAX_LISTED: usize = 200_000;
/// `canary_runs` rows are kept this long.
const KEEP_RUNS_SECS: i64 = 30 * 86_400;
/// A read or write is tried this often, 2 s apart, before it counts as failed: a node that
/// restarts must not page.
const TRIES: u32 = 15;

pub fn key(round_at: i64, i: usize, size: usize) -> String {
    format!("{PREFIX}{round_at}/{i:02}-{size}")
}

/// `(round, size)` of a canary key; none for any other key.
pub fn parse_key(key: &str) -> Option<(i64, usize)> {
    let rest = key.strip_prefix(PREFIX)?;
    let (round, name) = rest.split_once('/')?;
    let (_, size) = name.split_once('-')?;
    Some((round.parse().ok()?, size.parse().ok()?))
}

/// The bytes of the object under `key`: BLAKE3's output stream over the key.
pub fn pattern(key: &str, size: usize) -> Vec<u8> {
    let mut out = vec![0u8; size];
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
    now: i64,
    retention: i64,
    sample: usize,
    seed: u64,
) -> RoundPlan {
    let set: BTreeSet<&String> = listed.iter().collect();
    let expired = |k: &str| parse_key(k).is_some_and(|(at, _)| now.saturating_sub(at) > retention);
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
    pub at: i64,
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
    pub retention_secs: i64,
    /// Older objects one round reads back.
    pub sample: usize,
}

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
        match send(http, build()).await {
            Ok(r) if r.0 < 500 => return Ok(r),
            Ok(r) => last = Some(anyhow::anyhow!("{}", r.0)),
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap_or_else(|| anyhow::anyhow!("no attempt")))
}

/// Every canary key the bucket lists, at most [`MAX_LISTED`].
async fn list_all(http: &reqwest::Client, c: &S3Client) -> anyhow::Result<Vec<String>> {
    let now = azinit::util::now;
    let mut keys = Vec::new();
    let mut token: Option<String> = None;
    loop {
        let t = token.clone();
        let r = with_retries(http, || {
            c.list_v2(now(), PREFIX, None, 1000, t.as_deref(), None)
        })
        .await?;
        anyhow::ensure!(r.0 == 200, "list: {}", r.0);
        let page = s3req::parse_list_v2(&String::from_utf8_lossy(&r.2));
        keys.extend(page.contents.into_iter().map(|o| o.key));
        if !page.is_truncated || keys.len() >= MAX_LISTED {
            break;
        }
        token = page.next_token;
    }
    keys.truncate(MAX_LISTED);
    Ok(keys)
}

/// One round against `o.bucket`. `previous` are the keys the round before wrote (empty for a
/// runner's first round). Returns the round and the keys it wrote. The round's time seeds its
/// sample, so every round reads back other old objects.
pub async fn run_round(
    ctl: &Ctl,
    o: &CanaryOpts,
    previous: &[String],
) -> anyhow::Result<(Round, Vec<String>)> {
    let c = super::verify::client_for(ctl, &o.bucket, "d_canary", Perms::Rw).await?;
    let http = super::testing::http_client();
    let now = azinit::util::now;
    let at = now();
    let mut round = Round {
        at,
        bucket: o.bucket.clone(),
        ..Default::default()
    };
    let mut fresh = Vec::new();
    for i in 0..o.objects {
        let size = SIZES.get(i % SIZES.len()).copied().unwrap_or(0);
        let k = key(at, i, size);
        let body = pattern(&k, size);
        match with_retries(&http, || c.put_object(now(), &k, body.clone(), "", vec![])).await {
            Ok(r) if r.0 == 200 => {
                round.written += 1;
                fresh.push(k);
            }
            Ok(r) => round.write_failures.push(format!("{k}: {}", r.0)),
            Err(e) => round.write_failures.push(format!("{k}: {e}")),
        }
    }
    let listed = list_all(&http, &c).await?;
    let plan = plan_round(
        &listed,
        previous,
        &fresh,
        at,
        o.retention_secs,
        o.sample,
        at as u64,
    );
    round.lost = plan.missing.clone();
    for k in &plan.verify {
        round.verified += 1;
        let size = parse_key(k).map(|(_, s)| s).unwrap_or(0);
        match with_retries(&http, || c.get_object(now(), k, None, vec![])).await {
            Ok(r) if r.0 == 200 && r.2 == pattern(k, size) => {}
            Ok(r) if r.0 == 200 => round.wrong.push(format!("{k}: {} bytes differ", r.2.len())),
            Ok(r) if r.0 == 404 => round.lost.push(k.clone()),
            Ok(r) => round.unreadable.push(format!("{k}: {}", r.0)),
            Err(e) => round.unreadable.push(format!("{k}: {e}")),
        }
    }
    for k in &plan.delete {
        // an expired object that could not be deleted is planned again next round
        if let Ok(r) = with_retries(&http, || c.delete_object(now(), k)).await {
            if r.0 == 204 || r.0 == 200 {
                round.deleted += 1;
            }
        }
    }
    round.judge();
    Ok((round, fresh))
}

/// The round into `canary_runs`, the rows past their time out of it.
pub async fn record(ctl: &Ctl, r: &Round) -> anyhow::Result<()> {
    let n = |v: u64| i64::try_from(v).unwrap_or(i64::MAX);
    let count = |v: &Vec<String>| i64::try_from(v.len()).unwrap_or(i64::MAX);
    let detail = r.detail();
    ctl.client
        .execute(
            "insert or replace into canary_runs (at, bucket, ok, written, verified, lost, wrong, unreadable, detail) values (?, ?, ?, ?, ?, ?, ?, ?, ?)",
            args![r.at, r.bucket.as_str(), r.ok, n(r.written), n(r.verified), count(&r.lost), count(&r.wrong), count(&r.unreadable), detail.as_str()],
        )
        .await
        .map_err(|e| anyhow::anyhow!("canary_runs: {e}"))?;
    ctl.client
        .execute(
            "delete from canary_runs where at < ?",
            args![r.at.saturating_sub(KEEP_RUNS_SECS)],
        )
        .await
        .map_err(|e| anyhow::anyhow!("canary_runs: {e}"))?;
    Ok(())
}

/// The newest rounds from `canary_runs`, for `azctl canary --report`.
pub async fn recent(ctl: &Ctl) -> anyhow::Result<Vec<std::collections::BTreeMap<String, String>>> {
    ctl.rows(
        "select at, bucket, ok, written, verified, lost, wrong, unreadable, detail from canary_runs order by at desc limit 20",
        vec![],
    )
    .await
}

pub fn text(r: &Round) -> String {
    format!(
        "canary {} round {}: {} written, {} read back, {} deleted: {}\n",
        r.bucket,
        r.at,
        r.written,
        r.verified,
        r.deleted,
        if r.ok {
            "ok".to_string()
        } else {
            format!("DAMAGE: {}", r.detail())
        }
    )
}

#[cfg(test)]
#[path = "canary_tests.rs"]
mod tests;
