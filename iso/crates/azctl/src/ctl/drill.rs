//! The restore drill (RUNBOOKS "The first server", step 12), as a window walks it: a backup
//! nobody has restored is a hypothesis, so before the first real customer both halves are proven
//! on a stand-in server, the object copy and the control database's export.
//!
//! 1. Test data: a bucket of its own on the server, two objects of random bytes and a third one
//!    deleted again (a restore must not bring it back). The bytes' hashes are kept here; the
//!    credentials are issued fresh by the master key for every step, never stored.
//! 2. The off-site copy has caught up (its lag under a minute, no error).
//! 3. The control database: an export to the off-site copy, opened and checked table by table.
//! 4. A stand-in server takes the server's place (registered as its replacement, under its name).
//! 5. The restore from the copy onto it, announced to the buckets' devices, and
//! 6. the read-back: the same bytes, the deleted object absent.
//! 7. The real server back in its place, then 5 and 6 again on it.
//! 8. The test bucket deleted.
//!
//! The drill's state is a file on this computer (`<config>/<env>/restore-drill.json`): every
//! step's result, so a window shows how far it is after a restart. A finished drill is kept as
//! the environment's last one.

use azlin_proto::admin_doc::{OffsiteStatus, RestoreState};
use serde::{Deserialize, Serialize};

use super::control::Ctl;
use super::out;

/// A step of the drill.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Step {
    Seed,
    Copy,
    Turso,
    /// A stand-in server took the server's place.
    Replace,
    Restore,
    ReadBack,
    /// The real server took its place back.
    Back,
    Cleanup,
}

/// One object the drill wrote.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DrillObject {
    pub key: String,
    pub bytes: u64,
    /// Its BLAKE3, hex.
    pub blake3: String,
}

/// What a step found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepResult {
    pub step: Step,
    pub at: i64,
    pub ok: bool,
    /// What it found, in a sentence.
    pub detail: String,
    /// The node id the server's name stood for when the step ran.
    #[serde(default)]
    pub server_id: Option<i64>,
}

/// A drill as it stands.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DrillState {
    pub env: String,
    /// The server whose data the drill restores.
    pub node: String,
    /// Its node id when the drill began: a replacement has another.
    pub node_id: i64,
    pub bucket: String,
    pub started_at: i64,
    /// The objects that must come back.
    pub objects: Vec<DrillObject>,
    /// The object deleted again, which must not.
    pub deleted: String,
    /// Every step's result, in the order they ran.
    pub results: Vec<StepResult>,
    /// When the test bucket was deleted (the drill is over).
    pub finished_at: Option<i64>,
}

/// Where a step stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Mark {
    /// Not run yet (or run before a step it needs passed again).
    Open,
    Passed,
    Failed,
}

/// How many servers the read-back has to pass on: the stand-in, then the real one back.
pub const ROUNDS: usize = 2;

impl DrillState {
    /// The newest result of `step`.
    #[must_use]
    pub fn last(&self, step: Step) -> Option<&StepResult> {
        self.results.iter().rev().find(|r| r.step == step)
    }

    /// Where `step` stands now.
    #[must_use]
    pub fn mark(&self, step: Step) -> Mark {
        match self.last(step) {
            None => Mark::Open,
            Some(r) if r.ok => Mark::Passed,
            Some(_) => Mark::Failed,
        }
    }

    /// The servers the objects came back on: each a node id whose restore and read-back both
    /// passed, in order, the read-back after the restore.
    #[must_use]
    pub fn rounds(&self) -> Vec<i64> {
        let mut out: Vec<i64> = Vec::new();
        for (i, r) in self.results.iter().enumerate() {
            let Some(id) = r.server_id else { continue };
            if r.step != Step::ReadBack || !r.ok || out.contains(&id) || id == self.node_id {
                continue;
            }
            let restored = self.results[..i]
                .iter()
                .any(|x| x.step == Step::Restore && x.ok && x.server_id == Some(id));
            if restored {
                out.push(id);
            }
        }
        out
    }

    /// The node id the server's name stood for at the newest step that saw one.
    #[must_use]
    pub fn current_id(&self) -> i64 {
        self.results
            .iter()
            .rev()
            .find_map(|r| r.server_id)
            .unwrap_or(self.node_id)
    }

    /// Whether the drill proved both halves: the copy and the export passed, and the objects came
    /// back on [`ROUNDS`] servers.
    #[must_use]
    pub fn passed(&self) -> bool {
        self.mark(Step::Seed) == Mark::Passed
            && self.mark(Step::Copy) == Mark::Passed
            && self.mark(Step::Turso) == Mark::Passed
            && self.rounds().len() >= ROUNDS
    }

    /// The step a window offers next.
    #[must_use]
    pub fn next(&self) -> Step {
        let rounds = self.rounds().len();
        if self.finished_at.is_some() {
            return Step::Cleanup;
        }
        for s in [Step::Seed, Step::Copy, Step::Turso] {
            if self.mark(s) != Mark::Passed {
                return s;
            }
        }
        if rounds >= ROUNDS {
            return Step::Cleanup;
        }
        // the server's name must stand for a server the objects have not come back on yet
        let id = self.current_id();
        let moved = id != self.node_id && !self.rounds().contains(&id);
        if !moved {
            return if rounds == 0 {
                Step::Replace
            } else {
                Step::Back
            };
        }
        let restored = self
            .results
            .iter()
            .any(|r| r.step == Step::Restore && r.ok && r.server_id == Some(id));
        if restored {
            Step::ReadBack
        } else {
            Step::Restore
        }
    }

    fn record(
        &mut self,
        step: Step,
        at: i64,
        ok: bool,
        detail: String,
        server_id: Option<i64>,
    ) -> StepResult {
        let r = StepResult {
            step,
            at,
            ok,
            detail,
            server_id,
        };
        self.results.push(r.clone());
        r
    }
}

/// The drill's file of `env`.
fn state_path(env: &str) -> std::path::PathBuf {
    super::config::config_dir()
        .join(env)
        .join("restore-drill.json")
}

/// The last finished drill's file of `env`.
fn last_path(env: &str) -> std::path::PathBuf {
    super::config::config_dir()
        .join(env)
        .join("restore-drill-last.json")
}

/// The drill under way in `env`, if one is.
#[must_use]
pub fn current(env: &str) -> Option<DrillState> {
    serde_json::from_slice(&std::fs::read(state_path(env)).ok()?).ok()
}

/// The last drill of `env` that was cleaned up.
#[must_use]
pub fn last(env: &str) -> Option<DrillState> {
    serde_json::from_slice(&std::fs::read(last_path(env)).ok()?).ok()
}

fn save(s: &DrillState) -> anyhow::Result<()> {
    super::config::write_private(&state_path(&s.env), &serde_json::to_vec_pretty(s)?)
}

/// A drill under way and the last finished one, for a window.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DrillDoc {
    pub env: String,
    pub current: Option<DrillState>,
    pub last: Option<DrillState>,
    /// The servers a drill can start on.
    pub nodes: Vec<String>,
}

/// The drill's document of `env`: the files, and the servers by name.
pub async fn doc(env: &str, ctl: &Ctl) -> anyhow::Result<DrillDoc> {
    let mut nodes: Vec<String> = ctl
        .nodes(None)
        .await?
        .into_iter()
        .map(|n| n.name.clone())
        .collect();
    nodes.sort();
    Ok(DrillDoc {
        env: env.to_string(),
        current: current(env),
        last: last(env),
        nodes,
    })
}

/// The sizes of the objects a drill writes (64 MiB and 1 MiB, as the runbook's) and the one it
/// deletes again.
pub const OBJECTS: [(&str, u64); 2] = [("d1.bin", 64 << 20), ("d2.bin", 1 << 20)];
pub const DELETED: &str = "d3.bin";

/// `n` bytes nobody can guess, from `seed`.
#[must_use]
pub fn random_bytes(seed: &[u8], n: u64) -> Vec<u8> {
    let mut h = blake3::Hasher::new_derive_key("azlin restore drill test data");
    h.update(seed);
    let mut out = vec![0u8; n as usize];
    h.finalize_xof().fill(&mut out);
    out
}

/// The test bucket's name for a drill begun at `now`.
#[must_use]
pub fn bucket_name(now: i64) -> String {
    let day = azlin_proto::time::ymd(now).replace('-', "");
    let secs = now.rem_euclid(86_400);
    format!("drill-{day}-{:02}{:02}", secs / 3600, (secs / 60) % 60)
}

/// The drill's S3 client for its bucket, with credentials the master key issues now.
async fn client(ctl: &Ctl, bucket: &str) -> anyhow::Result<azlin_proto::s3req::S3Client> {
    super::verify::client_for(ctl, bucket, "d_drill", azlin_proto::creds::Perms::Rw).await
}

/// Step 1: the test bucket on `node`'s block, its objects written and the third deleted again.
/// Refused while another drill is under way in `env`.
pub async fn seed(env: &str, ctl: &Ctl, node: &str, now: i64) -> anyhow::Result<DrillState> {
    if let Some(c) = current(env).filter(|c| c.finished_at.is_none()) {
        return Err(out::err(
            out::REFUSED,
            format!(
                "a drill on {} is under way since its test bucket {}: finish or clean it up first",
                c.node, c.bucket
            ),
        ));
    }
    let n = ctl.node_by_name(node).await?;
    let block = ctl
        .blocks()
        .await?
        .into_iter()
        .find(|b| b.id == n.block_id)
        .ok_or_else(|| anyhow::anyhow!("the block of {node}"))?;
    let bucket = bucket_name(now);
    ctl.bucket_create(
        &bucket,
        &block,
        azlin_proto::units::ByteSize::gib(1),
        false,
        azlin_proto::units::Days::new(14),
    )
    .await?;
    say!("test bucket {bucket} on {node}'s block");
    let mut s = DrillState {
        env: env.to_string(),
        node: node.to_string(),
        node_id: n.id,
        bucket: bucket.clone(),
        started_at: now,
        deleted: DELETED.to_string(),
        ..DrillState::default()
    };
    save(&s)?;
    let c = client(ctl, &bucket).await?;
    let http = super::testing::http_client();
    for (key, size) in OBJECTS {
        let body = random_bytes(format!("{bucket}/{key}").as_bytes(), size);
        let hash = blake3::hash(&body).to_hex().to_string();
        let (st, _, _) = super::testing::send(
            &http,
            c.put_object(now, key, body, "application/octet-stream", Vec::new()),
        )
        .await?;
        anyhow::ensure!(st == 200, "writing {key}: {st}");
        say!("wrote {key} ({size} bytes)");
        s.objects.push(DrillObject {
            key: key.to_string(),
            bytes: size,
            blake3: hash,
        });
    }
    let (st, _, _) = super::testing::send(
        &http,
        c.put_object(now, DELETED, b"gone\n".to_vec(), "text/plain", Vec::new()),
    )
    .await?;
    anyhow::ensure!(st == 200, "writing {DELETED}: {st}");
    let (st, _, _) = super::testing::send(&http, c.delete_object(now, DELETED)).await?;
    anyhow::ensure!(st == 204 || st == 200, "deleting {DELETED}: {st}");
    say!("wrote {DELETED} and deleted it again");
    let detail = format!(
        "{} objects in {bucket}, {DELETED} deleted again",
        s.objects.len()
    );
    s.record(Step::Seed, now, true, detail, Some(n.id));
    save(&s)?;
    Ok(s)
}

/// Whether the copier's state passes step 2: its lag under a minute and no error.
#[must_use]
pub fn copy_passes(status: &OffsiteStatus) -> (bool, String) {
    let lag = status.lag_secs.map(azlin_proto::units::Secs::to_i64);
    let error = status.last_error.as_deref().filter(|e| !e.is_empty());
    // versions the copier set aside are not in the copy, however small its lag (REVIEW28 B4-3)
    if let (None, Some(n)) = (error, status.unreadable.filter(|n| *n > 0)) {
        let since = status
            .unreadable_since
            .map(|t| {
                format!(
                    " (the oldest since {})",
                    azlin_proto::time::rfc3339(t.get())
                )
            })
            .unwrap_or_default();
        return (
            false,
            format!("{n} version(s) are set aside: the copy lacks them{since}"),
        );
    }
    // a restore takes the copy's deletions from its newest snapshot and stops without one
    // (REVIEW28 X-DELTA-NODE-DATA-4): the copier takes the first at the round that copies the first
    // version, so the step waits for it here instead of the restore failing a step later
    if error.is_none()
        && status.copied_objects.is_some_and(|n| n > 0)
        && status.snapshot_index.is_none()
    {
        return (
            false,
            "the copy holds objects and no snapshot yet: its copier takes one at its next round, and a restore needs it to tell what was deleted; try again in a minute"
                .to_string(),
        );
    }
    // the newest snapshot is where a restore takes its deletions from: an index alone is no snapshot
    // that serves. One too old for the restore to be called whole fails the step, with the node's
    // word on why it is not newer (X-DELTA-NODE5-12)
    if error.is_none() && status.snapshot_stale == Some(true) {
        let age = status
            .snapshot_age_secs
            .map(|a| format!("{} h old", a.get() / 3600))
            .unwrap_or_else(|| "of an age the node cannot tell".to_string());
        let why = status
            .snapshot_ask_error
            .as_deref()
            .filter(|e| !e.is_empty())
            .map(|e| format!(" (the node answered the copier's ask: {e})"))
            .unwrap_or_default();
        return (
            false,
            format!(
                "the copy's newest snapshot is {age} while the node applied entries since: a restore could not be called whole{why}; fix what the node says and try again"
            ),
        );
    }
    match (lag, error) {
        (_, Some(e)) => (false, format!("the copy reports an error: {e}")),
        (Some(l), None) if l < 60 => (true, format!("the copy is {l} seconds behind")),
        (Some(l), None) => (
            false,
            format!("the copy is {l} seconds behind: wait until it is under a minute"),
        ),
        (None, None) => (false, "the server reports no copy".to_string()),
    }
}

fn need(env: &str) -> anyhow::Result<DrillState> {
    current(env)
        .filter(|c| c.finished_at.is_none())
        .ok_or_else(|| {
            out::err(
                out::NOT_FOUND,
                "no drill is under way: start one with its test data",
            )
        })
}

/// Step 2: the off-site copy has caught up with the test data.
pub async fn copy(ops: &super::ops::Ops, env: &str, now: i64) -> anyhow::Result<DrillState> {
    let mut s = need(env)?;
    let v = super::offsite::status(ops, &s.node).await?;
    let (ok, detail) = copy_passes(&v);
    let id = s.current_id();
    s.record(Step::Copy, now, ok, detail, Some(id));
    save(&s)?;
    Ok(s)
}

/// Step 3: the control database exported to the off-site copy and the export opened and
/// checked, table by table.
pub async fn turso(
    cfg: &super::config::CtlConfig,
    env: &str,
    ctl: &Ctl,
    now: i64,
) -> anyhow::Result<DrillState> {
    let mut s = need(env)?;
    let o = super::backup::ExportTo {
        dir: Some(super::backup::schedule_dir(env)),
        offsite: true,
        ..Default::default()
    };
    let (ok, detail) = match super::backup::export_to(cfg, env, ctl, o, now).await {
        Ok(ex) => match super::backup::drill_file(env, std::path::Path::new(&ex.file), now) {
            Ok(rep) if rep.ok => (
                true,
                format!(
                    "{} tables, {} rows: the export restores",
                    rep.tables.len(),
                    ex.rows
                ),
            ),
            Ok(rep) => {
                let bad: Vec<&str> = rep
                    .tables
                    .iter()
                    .filter(|t| !t.matches)
                    .map(|t| t.name.as_str())
                    .collect();
                (
                    false,
                    format!("the export does not restore: {}", bad.join(", ")),
                )
            }
            Err(e) => (false, format!("the export did not open: {e:#}")),
        },
        Err(e) => (false, format!("the export failed: {e:#}")),
    };
    let id = s.current_id();
    s.record(Step::Turso, now, ok, detail, Some(id));
    save(&s)?;
    Ok(s)
}

/// Steps 4 and 7: whether the server's name now stands for another server than the one the
/// objects came back on last (the stand-in, then the real one back).
pub async fn moved(ctl: &Ctl, env: &str, now: i64) -> anyhow::Result<DrillState> {
    let mut s = need(env)?;
    let step = if s.rounds().is_empty() {
        Step::Replace
    } else {
        Step::Back
    };
    let before = s.current_id();
    let n = ctl.node_by_name(&s.node).await?;
    // a server registered in another's place gets a new node id under the same name
    let ok = n.id != before;
    let detail = if ok {
        format!("{} is now the server registered as node {}", s.node, n.id)
    } else {
        format!(
            "{} is still the same server: register the other one in its place first",
            s.node
        )
    };
    s.record(step, now, ok, detail, Some(n.id));
    save(&s)?;
    Ok(s)
}

/// Whether a restore passes: it ran to its end, nothing failed, every object is back. A restore
/// that stopped (`failed`) never passes (ARCH27 K5-12: it used to read as done).
#[must_use]
pub fn restore_passes(restore: &RestoreState) -> (bool, String) {
    match restore.passes() {
        Ok(line) => (true, line),
        Err(why) => (false, why),
    }
}

/// Steps 5 and 7: the server restores every object of the copy through its normal write path
/// and, once done, each bucket it wrote is announced to its devices (signed, one epoch up), so
/// they take the older index as this restore instead of refusing it.
pub async fn restore(ops: &super::ops::Ops, env: &str, now: i64) -> anyhow::Result<DrillState> {
    let mut s = need(env)?;
    let id = ops.ctl.node_by_name(&s.node).await?.id;
    let report = super::offsite::restore_announced(ops, &s.node, now).await?;
    say!(
        "announced the restore of {} buckets to their devices",
        report.announced()
    );
    let (ok, detail) = restore_passes(&report.restore);
    s.record(Step::Restore, now, ok, detail, Some(id));
    save(&s)?;
    Ok(s)
}

/// Steps 6 and 7: every object back with the same bytes, the deleted one still gone.
pub async fn read_back(ctl: &Ctl, env: &str, now: i64) -> anyhow::Result<DrillState> {
    let mut s = need(env)?;
    let id = ctl.node_by_name(&s.node).await?.id;
    let c = client(ctl, &s.bucket).await?;
    let http = super::testing::http_client();
    let mut wrong = Vec::new();
    for o in &s.objects {
        let (st, _, body) =
            super::testing::send(&http, c.get_object(now, &o.key, None, Vec::new())).await?;
        let same = st == 200 && blake3::hash(&body).to_hex().as_str() == o.blake3;
        if !same {
            wrong.push(format!("{} ({st})", o.key));
        }
    }
    let (gone, _, _) = super::testing::send(&http, c.head_object(now, &s.deleted)).await?;
    let (ok, detail) = if wrong.is_empty() && gone == 404 {
        (
            true,
            format!(
                "{} objects back with the same bytes, {} still gone",
                s.objects.len(),
                s.deleted
            ),
        )
    } else if wrong.is_empty() {
        (
            false,
            format!(
                "{} came back ({gone}): the copy lost its deletion",
                s.deleted
            ),
        )
    } else {
        (false, format!("not back as written: {}", wrong.join(", ")))
    };
    s.record(Step::ReadBack, now, ok, detail, Some(id));
    save(&s)?;
    Ok(s)
}

/// Step 8: the test bucket emptied and deleted; the drill is kept as the environment's last one.
pub async fn cleanup(ctl: &Ctl, env: &str, now: i64) -> anyhow::Result<DrillState> {
    let mut s = need(env)?;
    if let Ok(c) = client(ctl, &s.bucket).await {
        let http = super::testing::http_client();
        for o in &s.objects {
            let _ = super::testing::send(&http, c.delete_object(now, &o.key)).await;
        }
    }
    ctl.bucket_delete(&s.bucket).await?;
    say!("test bucket {} deleted", s.bucket);
    let id = s.current_id();
    s.record(
        Step::Cleanup,
        now,
        true,
        format!("test bucket {} deleted", s.bucket),
        Some(id),
    );
    s.finished_at = Some(now);
    super::config::write_private(&last_path(env), &serde_json::to_vec_pretty(&s)?)?;
    std::fs::remove_file(state_path(env))?;
    Ok(s)
}

#[cfg(test)]
#[path = "drill_tests.rs"]
mod tests;
