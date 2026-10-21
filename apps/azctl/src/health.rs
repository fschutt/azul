//! The Health page: "Is everything OK?" in one click, and what the storage is doing.
//!
//! - The check (`azctl check`): every server reads a sample of its chunks where they lie, checks
//!   all 6 shards, recomputes the parity and the chunk's hash, and reports its placement groups;
//!   with each server's configuration check, SMART, the map epochs and the off-site copy, one
//!   green, amber or red verdict with its reasons and fixes. It runs only when asked: it reads
//!   from every disk.
//! - Placement groups: how many have all 6 shards, 5, 4, fewer; since when one is at risk.
//! - Disks: the suspect ones first (failed, missing, compacting, scrub findings, SMART flags,
//!   groups being rebuilt onto them), each with its deep scrub's age, Compact (planned, then
//!   confirmed) or Abort, and Deep scrub.
//! - Repair & rebalance (`azctl repair status`): the backlog by priority, the bytes left, the rate
//!   and the time to go; Repair now, Pause 4 h, Resume.
//! - Inputs (`azctl build check-inputs --all`): the image's pinned kernel, toolchain, bootloader
//!   and build image against their newest releases, and the kernel CVEs that touch a file we
//!   compile. Read when the page opens and kept a day: nothing else runs it.
//!
//! Everything is azctl; AzCtl never talks to a node itself.

use std::collections::BTreeMap;

use azul::prelude::*;
use serde::Deserialize;
use serde_json::Value;

use crate::actions::{ActionKind, ActionRequest};
use crate::model::{Body, DiskHealth as SmartRow};
use crate::pages::{Fetch, Filters};
use crate::servers::{check_rows, CheckRow};
use crate::ui::{
    badge, button, card_with, facts, hrow, meter, primary, quiet, table, text, vcol, Row, Tone,
};
use crate::view::{pending, slot};
use crate::{ids, Act, AzCtl};

// ==== the documents ====

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Histogram {
    /// `pgs[i]`: placement groups whose worst chunk has i of 6 shards (7 entries).
    pub pgs: Vec<u64>,
}

impl Histogram {
    /// Groups whose worst chunk has exactly `n` shards.
    #[must_use]
    pub fn at(&self, n: usize) -> u64 {
        self.pgs.get(n).copied().unwrap_or(0)
    }

    /// Groups whose worst chunk has fewer than `n` shards.
    #[must_use]
    pub fn below(&self, n: usize) -> u64 {
        self.pgs.iter().take(n).sum()
    }

    #[must_use]
    pub fn total(&self) -> u64 {
        self.pgs.iter().sum()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct CompactBody {
    /// Of the live bytes the job started with.
    pub permille: u32,
    pub started_at: i64,
    /// `running`, `aborting`, `done`, `aborted`, `failed: ...`.
    pub status: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct DiskLine {
    /// The map disk, its directory and how it is: in, failed, missing, compacting.
    pub disk: u32,
    pub label: String,
    pub condition: String,
    /// When its scrubs last ended, the running deep scrub's progress, the bad shards found.
    pub light_scrub_at: Option<i64>,
    pub deep_scrub_at: Option<i64>,
    pub deep_permille: u32,
    pub findings: u64,
    /// Groups being rebuilt onto it.
    pub rebuilding_pgs: u32,
    /// Its compaction while one runs or after it ended.
    pub compaction: Option<CompactBody>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct HealthBody {
    /// When the node's engine took this, and under which map epoch.
    pub at: i64,
    pub epoch: Option<u64>,
    /// The groups it acts for, by their worst chunk.
    pub acting_pgs: u32,
    pub histogram: Histogram,
    /// The oldest time one of its groups fell to 4 of 6 and stayed.
    pub at_risk_since: Option<i64>,
    pub lost_chunks: u64,
    /// Groups waiting, by priority (`critical`, `degraded`, `home`, `backfill`, ...).
    pub backlog: BTreeMap<String, u64>,
    pub bytes_left: u64,
    pub rate: u64,
    pub eta_secs: Option<u64>,
    pub repaired: u64,
    pub paused: bool,
    pub survey_at: Option<i64>,
    pub settled: bool,
    pub disks: Vec<DiskLine>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ShardBody {
    /// A shard of a sampled chunk: its position, the disk it was read from, what was found.
    pub pos: u8,
    pub disk: Option<u32>,
    pub state: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ChunkBody {
    /// A sampled chunk: its group and id, its 6 shards, what agreed, what was replaced.
    pub pg: u32,
    pub chunk: String,
    pub shards: Vec<ShardBody>,
    pub parity_ok: Option<bool>,
    pub chunk_hash_ok: Option<bool>,
    pub catalog_ok: Option<bool>,
    pub receipts_ok: Option<bool>,
    pub fixed: Vec<u8>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct NodeCheckBody {
    /// One server's answer: its node, name, map epoch, sampled chunks, health, problems.
    pub node: u64,
    pub name: String,
    pub epoch: Option<u64>,
    pub chunks: Vec<ChunkBody>,
    pub health: HealthBody,
    pub errors: Vec<String>,
}

/// `check`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct CheckDoc {
    /// The cluster, when, and the published epoch.
    pub cluster: String,
    pub at: i64,
    pub epoch: Option<u64>,
    /// `green`, `amber` or `red`, and why: one row per thing looked at.
    pub verdict: String,
    pub rows: Vec<CheckRow>,
    pub histogram: Histogram,
    pub nodes: Vec<NodeCheckBody>,
    pub unreachable: Vec<String>,
    /// What was asked.
    pub sample: u32,
    pub deep: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct NodeRepairBody {
    /// A server's engine, or why it did not answer.
    pub name: String,
    pub health: Option<HealthBody>,
    pub error: Option<String>,
}

/// `repair status`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct RepairDoc {
    /// The cluster and its epoch; each server's engine; the backlog together.
    pub cluster: String,
    pub epoch: Option<u64>,
    pub nodes: Vec<NodeRepairBody>,
    pub backlog: BTreeMap<String, u64>,
    pub bytes_left: u64,
    pub rate: u64,
    pub eta_secs: Option<u64>,
    pub paused: Vec<String>,
    pub settled: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct CveHitBody {
    /// An announced kernel CVE and the files of it our configs compile.
    pub id: String,
    pub title: String,
    pub files: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct InputBody {
    /// A pinned input, its newest release (none: its source did not answer) and whether they match.
    pub name: String,
    pub pinned: String,
    pub latest: Option<String>,
    pub current: bool,
}

/// `build check-inputs --all`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct InputsDoc {
    /// The kernel: pinned, the newest of its series, whether to bump, whether the series ended.
    pub kernel_pinned: String,
    pub kernel_latest: Option<String>,
    pub kernel_update: bool,
    pub kernel_series_eol: bool,
    pub cve_hits: Vec<CveHitBody>,
    pub inputs: Vec<InputBody>,
    /// Sources that did not answer, and the advice to move series.
    pub notes: Vec<String>,
}

/// One row of the Inputs card: what, pinned, newest, `red` / `amber` / `green`, and why.
#[derive(Debug, Clone, PartialEq)]
pub struct InputLine {
    pub what: String,
    pub pinned: String,
    pub latest: String,
    pub level: &'static str,
    pub detail: String,
}

/// The rows of the Inputs card: the kernel first (red when behind its series or the series is
/// out of support), one red row per CVE in a compiled file, then the other inputs (amber when
/// behind: bumping a toolchain is a decision, not an emergency).
#[must_use]
pub fn input_rows(d: &InputsDoc) -> Vec<InputLine> {
    let latest = |l: &Option<String>| l.clone().unwrap_or_else(|| "unknown".into());
    let (level, detail) = if d.kernel_series_eol {
        (
            "red",
            "the series is end of life: move to a supported series (iso/docs/KERNEL-SERIES.md)"
                .to_string(),
        )
    } else if d.kernel_update {
        (
            "red",
            format!(
                "behind its series: `azctl build bump-kernel {}`, then build and boot",
                latest(&d.kernel_latest)
            ),
        )
    } else {
        ("green", "the newest of its series".to_string())
    };
    let mut rows = vec![InputLine {
        what: "kernel".into(),
        pinned: d.kernel_pinned.clone(),
        latest: latest(&d.kernel_latest),
        level,
        detail,
    }];
    for h in &d.cve_hits {
        rows.push(InputLine {
            what: h.id.clone(),
            pinned: d.kernel_pinned.clone(),
            latest: latest(&d.kernel_latest),
            level: "red",
            detail: format!("{} - in {}", h.title, h.files.join(", ")),
        });
    }
    for i in &d.inputs {
        rows.push(InputLine {
            what: i.name.clone(),
            pinned: i.pinned.clone(),
            latest: latest(&i.latest),
            level: if i.current { "green" } else { "amber" },
            detail: if i.latest.is_none() {
                "its source did not answer".into()
            } else if i.current {
                "current".into()
            } else {
                "a newer release exists".into()
            },
        });
    }
    rows
}

/// The page's documents.
#[derive(Debug, Clone, PartialEq)]
pub enum HealthDoc {
    Check(CheckDoc),
    Repair(RepairDoc),
    Inputs(InputsDoc),
}

/// The commands this page reads.
#[must_use]
pub fn handles(command: &str) -> bool {
    matches!(command, "check" | "repair status" | "build check-inputs")
}

/// A document of one of [`handles`]' commands.
///
/// # Errors
/// A document that does not read as its command's.
pub fn read_body(command: &str, v: Value) -> Result<HealthDoc, String> {
    let e = |e: serde_json::Error| e.to_string();
    Ok(match command {
        "check" => HealthDoc::Check(serde_json::from_value(v).map_err(e)?),
        "build check-inputs" => HealthDoc::Inputs(serde_json::from_value(v).map_err(e)?),
        _ => HealthDoc::Repair(serde_json::from_value(v).map_err(e)?),
    })
}

// ==== the fetches and what the buttons run ====

pub const CHECK_KEY: &str = "health-check";
pub const REPAIR_KEY: &str = "repair-status";
/// The SMART snapshots (`disks`), joined to the disks' lines by node and directory.
pub const SMART_KEY: &str = "health-smart";
/// The pinned inputs (`build check-inputs --all`), kept a day ([`crate::pages::max_age`]).
pub const INPUTS_KEY: &str = "health-inputs";

/// The priorities, most urgent first, as the backlog names them.
pub const PRIORITIES: [&str; 7] = [
    "lost", "critical", "degraded", "home", "backfill", "balance", "scrub",
];

/// What the page fetches: the repair status and the SMART snapshots always; the check only
/// right after "Is everything OK?" (it reads from every disk).
#[must_use]
pub fn fetches(f: &Filters) -> Vec<Fetch> {
    let mut v = vec![
        Fetch::new(REPAIR_KEY, &["repair", "status"]),
        Fetch::new(SMART_KEY, &["disks"]),
        Fetch::new(INPUTS_KEY, &["build", "check-inputs", "--all"]),
    ];
    if f.health_check {
        if f.health_deep {
            v.push(Fetch::new(CHECK_KEY, &["check", "--deep"]));
        } else {
            v.push(Fetch::new(CHECK_KEY, &["check"]));
        }
    }
    v
}

/// `disk compact <disk>`, planned then confirmed.
#[must_use]
pub fn compact_request(disk: u32) -> ActionRequest {
    ActionRequest {
        kind: ActionKind::DiskCompact,
        args: vec!["disk".into(), "compact".into(), disk.to_string()],
    }
}

/// `disk compact <disk> --abort`: at once, it only brings the disk back.
#[must_use]
pub fn abort_args(disk: u32) -> Vec<String> {
    vec![
        "disk".into(),
        "compact".into(),
        disk.to_string(),
        "--abort".into(),
    ]
}

/// `scrub start --disk <disk> --deep`.
#[must_use]
pub fn scrub_args(disk: u32) -> Vec<String> {
    vec![
        "scrub".into(),
        "start".into(),
        "--disk".into(),
        disk.to_string(),
        "--deep".into(),
    ]
}

/// `repair now`, `repair pause --for 4h`, `repair resume`.
#[must_use]
pub fn repair_args(action: &str) -> Vec<String> {
    let mut v = vec!["repair".to_string(), action.to_string()];
    if action == "pause" {
        v.push("--for".into());
        v.push("4h".into());
    }
    v
}

/// How suspect a disk is: failed, missing, compacting, findings, SMART flags, rebuilding.
#[must_use]
pub fn suspicion(d: &DiskLine, smart: Option<&SmartRow>) -> u32 {
    let mut n = match d.condition.as_str() {
        "failed" => 1000,
        "missing" => 900,
        "compacting" => 500,
        _ => 0,
    };
    if let Some(s) = smart {
        if s.state != "ok" {
            n += 800;
        }
        if s.pending > 0 || s.reallocated > 0 || s.io_errors > 0 {
            n += 300;
        }
    }
    if d.findings > 0 {
        n += 200;
    }
    if d.rebuilding_pgs > 0 {
        n += 100;
    }
    n
}

/// The words of a compacting disk: "Compacting: 42 % - temporarily read via parity".
#[must_use]
pub fn compacting_words(c: &CompactBody) -> String {
    if c.status.starts_with("running") || c.status.starts_with("aborting") {
        format!(
            "Compacting: {} % - temporarily read via parity",
            c.permille / 10
        )
    } else {
        format!("Last compaction: {}", c.status)
    }
}

fn ago(now: i64, at: Option<i64>) -> String {
    match at {
        None => "never".into(),
        Some(t) => {
            let d = now.saturating_sub(t).max(0);
            if d >= 2 * 86_400 {
                format!("{} days ago", d / 86_400)
            } else if d >= 2 * 3600 {
                format!("{} h ago", d / 3600)
            } else {
                format!("{} min ago", d / 60)
            }
        }
    }
}

fn mb(bytes: u64) -> String {
    if bytes >= 10_000_000_000 {
        format!("{} GB", bytes / 1_000_000_000)
    } else {
        format!("{} MB", bytes / 1_000_000)
    }
}

// ==== the view ====

/// The element ids of this page (the E2E scripts find them).
pub mod id {
    pub const CHECK: &str = "health-check";
    pub const RUN: &str = "health-run";
    pub const VERDICT: &str = "health-verdict";
    pub const ROWS: &str = "health-rows";
    pub const GROUPS: &str = "health-groups";
    pub const DISKS: &str = "health-disks";
    pub const REPAIR: &str = "health-repair";
    pub const REPAIR_NOW: &str = "health-repair-now";
    pub const PAUSE: &str = "health-pause";
    pub const RESUME: &str = "health-resume";
    pub const INPUTS: &str = "health-inputs";
}

fn verdict_badge(verdict: &str) -> Dom {
    let (words, tone) = match verdict {
        "green" => ("Everything is OK", Tone::Ok),
        "amber" => ("Working, with something to watch", Tone::Warn),
        "red" => ("Needs you now", Tone::Bad),
        _ => ("Unknown", Tone::Muted),
    };
    badge(words, tone).with_id(ids::id(id::VERDICT))
}

fn check_card(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let mut body = vcol("min-width: 0px;", Vec::new());
    body.add_child(hrow(
        "gap: 8px;",
        vec![primary("Is everything OK?", id::RUN, app, Act::HealthCheck)],
    ));
    let running = s.fetching(CHECK_KEY);
    if running {
        body.add_child(quiet("Checking: every server reads its sampled chunks' 6 shards, recomputes their parity and hashes, and reports its placement groups. No data leaves the servers."));
    }
    match slot(s, CHECK_KEY, "the check", &mut body).map(|d| &d.body) {
        Some(Body::Health(b)) => {
            if let HealthDoc::Check(d) = &**b {
                body.add_child(verdict_badge(&d.verdict));
                let chunks: usize = d.nodes.iter().map(|n| n.chunks.len()).sum();
                body.add_child(quiet(format!(
                    "{chunks} chunks checked on {} servers, map epoch {}.",
                    d.nodes.len(),
                    d.epoch.map(|e| e.to_string()).unwrap_or_else(|| "-".into())
                )));
                check_rows(&mut body, &d.rows, id::ROWS, app);
                for n in &d.nodes {
                    for e in n.errors.iter().take(3) {
                        body.add_child(badge(format!("{}: {e}", n.name), Tone::Warn));
                    }
                }
            }
        }
        _ if !running => body.add_child(quiet(
            "One click checks every server: a sample of chunks read and verified where they lie, every placement group's redundancy, the configuration, SMART, the map epochs and the off-site copy.",
        )),
        _ => {}
    }
    col.add_child(card_with("Is everything OK?", Vec::new(), body).with_id(ids::id(id::CHECK)));
}

fn groups_card(col: &mut Dom, d: &RepairDoc, now: i64) {
    let mut h = Histogram { pgs: vec![0; 7] };
    let mut at_risk: Option<i64> = None;
    let mut lost = 0u64;
    for n in &d.nodes {
        if let Some(x) = &n.health {
            for (i, c) in x.histogram.pgs.iter().enumerate() {
                if let Some(slot) = h.pgs.get_mut(i) {
                    *slot += c;
                }
            }
            at_risk = match (at_risk, x.at_risk_since) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
            lost += x.lost_chunks;
        }
    }
    let mut body = vcol("min-width: 0px;", Vec::new());
    let total = h.total().max(1);
    #[allow(clippy::cast_precision_loss)] // a share for a meter
    let whole = h.at(6) as f64 / total as f64;
    let tone = if h.below(5) > 0 || lost > 0 {
        Tone::Bad
    } else if h.below(6) > 0 {
        Tone::Warn
    } else {
        Tone::Ok
    };
    // the meter's label is only its accessible name: the words are shown above it
    let label = format!("{} of {} placement groups at 6 of 6", h.at(6), h.total());
    body.add_child(text(label.clone()));
    body.add_child(meter(whole, &[], tone, &label));
    body.add_child(facts(vec![
        ("6 of 6", h.at(6).to_string()),
        ("5 of 6", h.at(5).to_string()),
        ("4 of 6", h.at(4).to_string()),
        ("Below 4", h.below(4).to_string()),
        ("Chunks lost here", lost.to_string()),
        (
            "At 4 of 6 since",
            at_risk.map_or_else(|| "-".to_string(), |t| ago(now, Some(t))),
        ),
    ]));
    col.add_child(card_with("Placement groups", Vec::new(), body).with_id(ids::id(id::GROUPS)));
}

fn disks_card(col: &mut Dom, s: &AzCtl, d: &RepairDoc, now: i64, app: &RefAny) {
    let smart: Vec<SmartRow> = match s.doc(SMART_KEY).map(|x| &x.body) {
        Some(Body::Disks(x)) => x.disks.clone(),
        _ => Vec::new(),
    };
    let mut lines: Vec<(&str, &DiskLine, Option<&SmartRow>)> = Vec::new();
    for n in &d.nodes {
        if let Some(h) = &n.health {
            for l in &h.disks {
                let sm = smart.iter().find(|x| x.node == n.name && x.disk == l.label);
                lines.push((n.name.as_str(), l, sm));
            }
        }
    }
    lines.sort_by_key(|(n, l, sm)| (std::cmp::Reverse(suspicion(l, *sm)), n.to_string(), l.disk));
    let fine = lines
        .iter()
        .filter(|(_, l, sm)| suspicion(l, *sm) == 0)
        .count();
    let rows = lines
        .iter()
        .map(|(node, l, sm)| {
            let tone = match l.condition.as_str() {
                "in" => Tone::Ok,
                "compacting" => Tone::Warn,
                _ => Tone::Bad,
            };
            let mut state = vec![badge(l.condition.clone(), tone)];
            if let Some(c) = &l.compaction {
                state.push(quiet(compacting_words(c)));
            }
            let smart_words = match sm {
                Some(x)
                    if x.state != "ok" || x.pending > 0 || x.reallocated > 0 || x.io_errors > 0 =>
                {
                    format!(
                        "{}: {} pending, {} reallocated, {} I/O errors",
                        x.state, x.pending, x.reallocated, x.io_errors
                    )
                }
                Some(_) => "ok".to_string(),
                None => "-".to_string(),
            };
            let actions = if l.condition == "compacting" {
                let stem = format!("health-abort-{}", l.disk);
                button("Abort", &stem, app, Act::CompactAbort(l.disk))
            } else if l.condition == "in" {
                let (compact, scrub) = (
                    format!("health-compact-{}", l.disk),
                    format!("health-scrub-{}", l.disk),
                );
                hrow(
                    "gap: 4px;",
                    vec![
                        button("Compact", &compact, app, Act::PlanDiskCompact(l.disk)),
                        button("Deep scrub", &scrub, app, Act::ScrubDeep(l.disk)),
                    ],
                )
            } else {
                quiet("-")
            };
            Row {
                label: format!("{node} {} {}", l.label, l.condition),
                cells: vec![
                    text(format!("{node}/{} (disk {})", l.label, l.disk)),
                    vcol("min-width: 0px;", state),
                    text(format!(
                        "deep {}{}",
                        ago(now, l.deep_scrub_at),
                        if l.deep_permille > 0 {
                            format!(", running {} %", l.deep_permille / 10)
                        } else {
                            String::new()
                        }
                    )),
                    text(format!(
                        "{} findings, {} groups rebuilding",
                        l.findings, l.rebuilding_pgs
                    )),
                    text(smart_words),
                    actions,
                ],
                pick: None,
                picked: false,
            }
        })
        .collect();
    let mut body = vcol("min-width: 0px;", Vec::new());
    body.add_child(quiet(format!(
        "The suspect disks first; {fine} of {} disks are fine.",
        lines.len()
    )));
    body.add_child(table(
        id::DISKS,
        &[
            ("Disk", 18.0),
            ("State", 22.0),
            ("Scrub", 14.0),
            ("Findings", 16.0),
            ("SMART", 16.0),
            ("", 14.0),
        ],
        rows,
        app,
    ));
    col.add_child(card_with("Disks", Vec::new(), body).with_id(ids::id(id::DISKS)));
}

fn repair_card(col: &mut Dom, d: &RepairDoc, app: &RefAny) {
    let head = vec![if d.settled {
        badge("settled", Tone::Ok)
    } else if !d.paused.is_empty() {
        badge("paused", Tone::Warn)
    } else {
        badge("working", Tone::Warn)
    }];
    let mut body = vcol("min-width: 0px;", Vec::new());
    let eta = d.eta_secs.map_or_else(
        || "unknown".to_string(),
        |s| {
            if s >= 3600 {
                format!("{} h {} min", s / 3600, s / 60 % 60)
            } else {
                format!("{} min", s.div_ceil(60))
            }
        },
    );
    body.add_child(facts(vec![
        ("To copy or rebuild", mb(d.bytes_left)),
        ("Rate", format!("{}/s", mb(d.rate))),
        ("Done in", eta),
        (
            "Paused on",
            if d.paused.is_empty() {
                "-".to_string()
            } else {
                d.paused.join(", ")
            },
        ),
    ]));
    let rows = PRIORITIES
        .iter()
        .filter_map(|p| d.backlog.get(*p).map(|n| (*p, *n)))
        .filter(|(_, n)| *n > 0)
        .map(|(p, n)| Row::texts(vec![p.to_string(), format!("{n} groups")]))
        .collect();
    body.add_child(table(
        "health-backlog",
        &[("Priority", 50.0), ("Waiting", 50.0)],
        rows,
        app,
    ));
    body.add_child(quiet("Home and backfill are the rebalancing after a map change: substitutes' shards going home and positions that moved."));
    for n in d.nodes.iter().filter(|n| n.error.is_some()) {
        body.add_child(badge(
            format!(
                "{}: no answer ({})",
                n.name,
                n.error.clone().unwrap_or_default()
            ),
            Tone::Bad,
        ));
    }
    body.add_child(hrow(
        "gap: 8px;",
        vec![
            button("Repair now", id::REPAIR_NOW, app, Act::RepairNow),
            button("Pause 4 h", id::PAUSE, app, Act::RepairPause),
            button("Resume", id::RESUME, app, Act::RepairResume),
        ],
    ));
    col.add_child(card_with("Repair & rebalance", head, body).with_id(ids::id(id::REPAIR)));
}

fn inputs_card(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let mut body = vcol("min-width: 0px;", Vec::new());
    match slot(s, INPUTS_KEY, "the pinned inputs", &mut body).map(|d| &d.body) {
        Some(Body::Health(b)) => {
            if let HealthDoc::Inputs(d) = &**b {
                let rows = input_rows(d)
                    .into_iter()
                    .map(|r| {
                        let tone = match r.level {
                            "red" => Tone::Bad,
                            "amber" => Tone::Warn,
                            _ => Tone::Ok,
                        };
                        Row {
                            label: format!("{} {} {} {}", r.what, r.pinned, r.latest, r.detail),
                            cells: vec![
                                text(r.what),
                                text(r.pinned),
                                text(r.latest),
                                badge(r.detail, tone),
                            ],
                            pick: None,
                            picked: false,
                        }
                    })
                    .collect();
                body.add_child(table(
                    "health-inputs-rows",
                    &[("Input", 18.0), ("Pinned", 18.0), ("Newest", 18.0), ("", 46.0)],
                    rows,
                    app,
                ));
                for n in &d.notes {
                    body.add_child(quiet(n.clone()));
                }
            }
        }
        _ => body.add_child(pending(s, INPUTS_KEY, "the pinned inputs")),
    }
    col.add_child(card_with("Inputs", Vec::new(), body).with_id(ids::id(id::INPUTS)));
}

/// The Health page.
pub fn view(s: &AzCtl, app: &RefAny) -> Dom {
    let mut col = vcol("min-width: 0px;", Vec::new());
    check_card(&mut col, s, app);
    let now = crate::format::now();
    match slot(s, REPAIR_KEY, "the repair status", &mut col).map(|d| &d.body) {
        Some(Body::Health(b)) => {
            if let HealthDoc::Repair(d) = &**b {
                groups_card(&mut col, d, now);
                disks_card(&mut col, s, d, now, app);
                repair_card(&mut col, d, app);
            }
        }
        _ => col.add_child(pending(s, REPAIR_KEY, "the repair status")),
    }
    inputs_card(&mut col, s, app);
    col
}

#[cfg(test)]
#[path = "tests/health_tests.rs"]
mod tests;
