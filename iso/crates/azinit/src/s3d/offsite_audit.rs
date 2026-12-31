//! The audit of the off-site copy. The copier writes and never reads back, so a provider that
//! lost, cut or changed a file would show it only when a restore needs it. A pass walks every
//! version the copier has passed, checks that the copy lists its file and its sidecar, and reads a
//! sample back whole against the version's own hashes. What is missing or damaged is written again
//! at once from this server and raised as an `offsite_gap` event, which the watcher pages on.
//!
//! A pass works in steps of a bounded time between the copier's rounds, so the copy's lag stays
//! what it was; where it stands is part of [`CopyState`], so a restarted server goes on with it.
//!
//! The contract (REVIEW28 B4-1): every live version is read back at least once in
//! [`COVERAGE`] (node_config [`COVERAGE_KEY`]), as long as the target is reachable. A pass reads
//! at most its budget ([`pass_budget`]: the floor [`READ_BUDGET`], or what covers the live bytes in
//! the coverage window); the next pass goes on where this one ran out of budget, and a pass that
//! reaches the end of the copy completes a rotation ([`AuditState::swept_at`]). A version over
//! [`WHOLE_READ_MAX`] is checked by a few of its chunks. Versions waiting for their purge (deleted
//! or overwritten) are checked by name only: a restore writes the newest live one.

use std::collections::HashSet;

use super::*;
use azlin_proto::units::{Days, UnixSecs};

/// node_config's key for the time between two passes (seconds; [`AUDIT_SECS`] when unset).
pub const AUDIT_KEY: &str = "offsite_audit_secs";
/// node_config's key for the sample: one version in this many is read back whole
/// ([`SAMPLE_ONE_IN`] when unset; 1 reads every one back).
pub const SAMPLE_KEY: &str = "offsite_audit_sample";
/// A pass every six hours: a gap is found within a quarter of a day.
pub const AUDIT_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(6 * 3600);
/// Every version in the pass's window is read back; the window is what the budget allows, and
/// the next pass goes on after it. A sample thins the window (the rotation then takes that many
/// times longer to come round).
pub const SAMPLE_ONE_IN: u64 = 1;
/// node_config's key for the days in which every live version is read back once
/// ([`COVERAGE`] when unset).
pub const COVERAGE_KEY: &str = "offsite_audit_coverage_days";
/// Every live version is read back at least once in this long (REVIEW28 B4-1: a pass read about
/// 2 GiB of the oldest versions of 100, and nothing after that, for ever).
pub const COVERAGE: Days = Days::new(30);
/// The floor of the bytes one pass reads back: the read-back stops there, the listing check goes
/// on, and the next pass goes on after it. A big copy gets more ([`pass_budget`]).
pub const READ_BUDGET: u64 = 2 << 30;
/// A version larger than this is checked by [`SLICES`] of its chunks, not read whole: a 2 GiB
/// read at 100 Mbit/s holds the copier loop about three minutes.
pub const WHOLE_READ_MAX: ByteSize = ByteSize::mib(256);
/// The chunks of a big version one pass reads back.
const SLICES: usize = 4;
/// The longest one step works before the copier gets its turn again.
pub const STEP_TIME: Duration = Duration::from_secs(20);
/// Versions one page of the walk reads from the metadata.
const PAGE: usize = 500;
/// Gaps a pass keeps in its list for the status; the count goes on past it.
pub const MAX_LISTED: usize = 64;
/// Directory listings one step keeps at most.
const LISTINGS_KEPT: usize = 8;
/// Gaps one event names; the event gives the count of the rest.
const NAMED_PER_EVENT: usize = 5;

/// How the audit runs: from node_config on a server, set directly in tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plan {
    /// Seconds between the end of one pass and the start of the next.
    pub every_secs: i64,
    /// One version in this many is read back whole (at least 1).
    pub sample_one_in: u64,
    /// The floor of the bytes a pass reads back ([`pass_budget`] may allow more).
    pub read_budget: u64,
    /// The days in which every live version is read back once.
    pub coverage: Days,
    /// A version larger than this is checked by slices.
    pub whole_read_max: ByteSize,
    /// The longest one step works.
    pub step_time: Duration,
}

impl Default for Plan {
    fn default() -> Plan {
        Plan {
            every_secs: AUDIT_SECS.to_i64(),
            sample_one_in: SAMPLE_ONE_IN,
            read_budget: READ_BUDGET,
            coverage: COVERAGE,
            whole_read_max: WHOLE_READ_MAX,
            step_time: STEP_TIME,
        }
    }
}

/// The bytes a pass of `plan` may read back over a copy that holds `stored` live bytes: the floor,
/// or what reads the whole copy back in the coverage window with one pass every `every_secs`
/// (doubled: the listing holds versions waiting for their purge, and the figure is an estimate
/// within 2x). At 4 TB, 6-hourly passes and 30 days that is about 66 GB a pass.
pub fn pass_budget(plan: &Plan, stored: ByteSize) -> ByteSize {
    let coverage = u128::from(plan.coverage.secs().get().max(1));
    let every = u128::from(u64::try_from(plan.every_secs.max(1)).unwrap_or(1));
    let need = u128::from(stored.get())
        .saturating_mul(2)
        .saturating_mul(every)
        / coverage;
    ByteSize::new(
        u64::try_from(need)
            .unwrap_or(u64::MAX)
            .max(plan.read_budget),
    )
}

impl Plan {
    /// The plan node_config sets; a value that is not a positive number keeps the default.
    pub fn of(node: &Node) -> Plan {
        let st = node.control.get();
        let num = |k: &str| {
            st.config(k)
                .and_then(|v| v.trim().parse::<i64>().ok())
                .filter(|v| *v > 0)
        };
        let d = Plan::default();
        Plan {
            every_secs: num(AUDIT_KEY).unwrap_or(d.every_secs),
            sample_one_in: num(SAMPLE_KEY).map_or(d.sample_one_in, |v| v.unsigned_abs()),
            coverage: num(COVERAGE_KEY)
                .and_then(Days::from_i64)
                .unwrap_or(d.coverage),
            ..d
        }
    }
}

// One gap (its path, version, kind and whether it was written again), and one finished pass with
// the first [`MAX_LISTED`] gaps: the admin documents' types, which the status shows as they are.
pub use azlin_proto::admin_doc::{AuditGap as Gap, AuditPass as Summary, GapKind, VerifyMethod};

/// Where the audit stands; part of [`CopyState`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditState {
    /// The running pass's last checked version; none between passes.
    #[serde(default)]
    pub cursor: Option<VersionCursor>,
    /// The running pass's counts so far.
    #[serde(default)]
    pub running: Summary,
    /// The last finished pass.
    #[serde(default)]
    pub last: Option<Summary>,
    /// The bytes the running pass may read back: set when it starts ([`pass_budget`]).
    #[serde(default)]
    pub budget: ByteSize,
    /// Where the rotation reads from: versions before it were read back by earlier passes of the
    /// rotation (REVIEW28 B4-1).
    #[serde(default)]
    pub read_from: VersionCursor,
    /// The version the running pass ran out of budget at: the next pass reads from there. None
    /// while the pass has budget left, and at the end of a pass that reached the copier's cursor.
    #[serde(default)]
    pub next_from: Option<VersionCursor>,
    /// When a rotation last reached the end of the copy: every live version had been read back
    /// since the rotation before.
    #[serde(default)]
    pub swept_at: Option<UnixSecs>,
}

/// Whether row `r` comes after the copier's cursor `c`, so the copier has not passed it yet.
fn after(r: &VersionRow, c: &VersionCursor) -> bool {
    (r.version, r.bucket.as_str(), r.key.as_str()) > (c.version, c.bucket.as_str(), c.key.as_str())
}

/// Whether row `r` comes before the cursor `c`.
fn before(r: &VersionRow, c: &VersionCursor) -> bool {
    (r.version, r.bucket.as_str(), r.key.as_str()) < (c.version, c.bucket.as_str(), c.key.as_str())
}

/// The chunks of a big version of `n` chunks that the pass seeded `seed` reads back: [`SLICES`]
/// consecutive ones (wrapping) from a place the seed and the version pick, so the passes of a
/// rotation come round to every chunk (REVIEW28 B4-1).
pub fn slice_indices(seed: i64, r: &VersionRow, n: usize) -> Vec<usize> {
    if n == 0 {
        return Vec::new();
    }
    let mut h = blake3::Hasher::new();
    h.update(&seed.to_le_bytes());
    h.update(r.bucket.as_bytes());
    h.update(&[0]);
    h.update(r.key.as_bytes());
    h.update(&r.version.to_le_bytes());
    let mut first = [0u8; 8];
    first.copy_from_slice(h.finalize().as_bytes().get(..8).unwrap_or(&[0u8; 8][..]));
    let start = usize::try_from(u64::from_le_bytes(first) % (n as u64)).unwrap_or(0);
    (0..SLICES.min(n)).map(|i| (start + i) % n).collect()
}

/// Whether the pass seeded `seed` reads version `r` back: a hash, so a pass picks the same
/// versions however its steps fall, and the next pass picks others.
pub fn sampled(seed: i64, r: &VersionRow, one_in: u64) -> bool {
    if one_in <= 1 {
        return true;
    }
    let mut h = blake3::Hasher::new();
    h.update(&seed.to_le_bytes());
    h.update(r.bucket.as_bytes());
    h.update(&[0]);
    h.update(r.key.as_bytes());
    h.update(&r.version.to_le_bytes());
    let mut first = [0u8; 8];
    first.copy_from_slice(h.finalize().as_bytes().get(..8).unwrap_or(&[0u8; 8][..]));
    u64::from_le_bytes(first) % one_in == 0
}

/// The directory of a file in the copy and its name.
fn split(path: &str) -> (&str, &str) {
    match path.rfind('/') {
        Some(i) => (
            path.get(..=i).unwrap_or(""),
            path.get(i + 1..).unwrap_or(path),
        ),
        None => ("", path),
    }
}

/// A version's bytes as the audit verified them: how, and how many bytes were read (REVIEW28
/// X-AR3-NC4: the audit said only how many, so a size compared alone read as a hash compared).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Verified {
    pub method: VerifyMethod,
    pub bytes: ByteSize,
}

/// Checks the bytes of a stream against a version: its size, then each chunk's BLAKE3 when the
/// metadata has them (placed chunks), else the MD5 its ETag is (a single-part upload), else the
/// size alone, and says which ([`Verified::method`]; the size alone verifies nothing).
/// `Ok(Err(why))` is a damaged file; a read that broke off is the target's error.
pub async fn verify_stream(
    mut body: BodyStream,
    meta: &ObjectMeta,
) -> Result<Result<Verified, String>, String> {
    let hashed = !meta.chunks.is_empty()
        && meta.chunks.iter().all(|c| c.blake3 != [0u8; 32])
        && meta.chunks.iter().map(|c| u64::from(c.len)).sum::<u64>() == meta.size.get();
    let etag = meta.etag.trim_matches('"');
    let md5_etag = !hashed && etag.len() == 32 && etag.bytes().all(|b| b.is_ascii_hexdigit());
    // how the bytes are verified follows from what the metadata holds to compare them with
    let method = if hashed {
        VerifyMethod::Blake3
    } else if md5_etag {
        VerifyMethod::Md5
    } else {
        VerifyMethod::SizeOnly
    };
    let mut md5 = crate::util::Md5::default();
    let mut chunk = 0usize;
    let mut in_chunk = 0u64;
    let mut hasher = blake3::Hasher::new();
    let mut seen = 0u64;
    while let Some(piece) = body.next().await {
        let piece = piece.map_err(|e| e.to_string())?;
        seen = seen.saturating_add(piece.len() as u64);
        if seen > meta.size.get() {
            return Ok(Err(format!(
                "the copy holds more than the version's {} bytes",
                meta.size.get()
            )));
        }
        if md5_etag {
            md5.update(&piece);
        }
        if !hashed {
            continue;
        }
        let mut rest: &[u8] = &piece;
        while !rest.is_empty() {
            let Some(c) = meta.chunks.get(chunk) else {
                break;
            };
            let want = u64::from(c.len).saturating_sub(in_chunk);
            let take = usize::try_from(want).map_or(rest.len(), |w| w.min(rest.len()));
            let (here, later) = rest.split_at(take);
            hasher.update(here);
            in_chunk = in_chunk.saturating_add(take as u64);
            rest = later;
            if in_chunk == u64::from(c.len) {
                if hasher.finalize().as_bytes() != &c.blake3 {
                    return Ok(Err(format!("chunk {chunk} does not match its BLAKE3")));
                }
                hasher = blake3::Hasher::new();
                in_chunk = 0;
                chunk += 1;
            }
        }
    }
    if seen != meta.size.get() {
        return Ok(Err(format!(
            "the copy holds {seen} of the version's {} bytes",
            meta.size.get()
        )));
    }
    if md5_etag && azlin_proto::hex(&md5.finish()) != etag.to_ascii_lowercase() {
        return Ok(Err("the bytes do not match the version's MD5".into()));
    }
    Ok(Ok(Verified {
        method,
        bytes: ByteSize::new(seen),
    }))
}

/// Reads one version back from the copy: its sidecar must name it, its bytes must be its own. With
/// `slices` (the pass's seed) only a few of its chunks are read and checked against their BLAKE3
/// (a version over [`WHOLE_READ_MAX`]).
async fn read_back(
    dav: &DavClient,
    row: &VersionRow,
    meta: &ObjectMeta,
    path: &str,
    slices: Option<i64>,
) -> Result<Result<Verified, GapKind>, String> {
    let side = match dav.get_meta(&sidecar_path(path), SIDECAR_MAX).await {
        Ok(side) => side,
        // a sidecar that does not open under the key is damaged as one that does not parse
        Err(DavError::Sealed(e) | DavError::Damaged(e)) => return Ok(Err(GapKind::Damaged(e))),
        Err(e) => return Err(dav_err(e)),
    };
    let Some(side) = side else {
        return Ok(Err(GapKind::NoSidecar));
    };
    match serde_json::from_slice::<Sidecar>(&side) {
        Ok(s)
            if s.bucket == row.bucket
                && s.key == row.key
                && s.version == row.version
                && s.size == meta.size => {}
        Ok(_) => {
            return Ok(Err(GapKind::Damaged(
                "the sidecar names another object".into(),
            )))
        }
        Err(e) => {
            return Ok(Err(GapKind::Damaged(format!(
                "the sidecar does not read: {e}"
            ))))
        }
    }
    if let Some(seed) = slices {
        return read_slices(dav, row, meta, path, seed).await;
    }
    let Some(body) = dav.get_stream(path, meta.size).await.map_err(dav_err)? else {
        return Ok(Err(GapKind::Missing));
    };
    Ok(verify_stream(body, meta).await?.map_err(GapKind::Damaged))
}

/// The bytes [`read_slices`] reads of `meta`: the picked chunks' lengths.
fn slice_cost(seed: i64, row: &VersionRow, meta: &ObjectMeta) -> ByteSize {
    slice_indices(seed, row, meta.chunks.len())
        .into_iter()
        .filter_map(|i| meta.chunks.get(i))
        .fold(ByteSize::ZERO, |t, c| {
            t.saturating_add(ByteSize::new(u64::from(c.len)))
        })
}

/// Reads the chunks [`slice_indices`] picks of a big version from the copy, each by its range,
/// and checks each against its BLAKE3, as `repair_chunk` does (REVIEW28 B4-1).
async fn read_slices(
    dav: &DavClient,
    row: &VersionRow,
    meta: &ObjectMeta,
    path: &str,
    seed: i64,
) -> Result<Result<Verified, GapKind>, String> {
    let mut offsets = Vec::with_capacity(meta.chunks.len());
    let mut at = 0u64;
    for c in &meta.chunks {
        offsets.push(at);
        at = at.saturating_add(u64::from(c.len));
    }
    let mut read = 0u64;
    for i in slice_indices(seed, row, meta.chunks.len()) {
        let (Some(c), Some(offset)) = (meta.chunks.get(i), offsets.get(i)) else {
            continue;
        };
        let len = u64::from(c.len);
        if len == 0 {
            continue;
        }
        let got = dav
            .get(
                path,
                Some((*offset, offset.saturating_add(len - 1))),
                ByteSize::new(len),
            )
            .await
            .map_err(dav_err)?;
        let Some(bytes) = got else {
            return Ok(Err(GapKind::Missing));
        };
        if blake3::hash(&bytes).as_bytes() != &c.blake3 {
            return Ok(Err(GapKind::Damaged(format!(
                "chunk {i} does not match its BLAKE3"
            ))));
        }
        read = read.saturating_add(len);
    }
    // each picked chunk matched its BLAKE3
    Ok(Ok(Verified {
        method: VerifyMethod::Blake3,
        bytes: ByteSize::new(read),
    }))
}

/// One step of the audit: starts a pass when one is due, checks versions until `plan.step_time`
/// has passed, writes every gap again, and ends the pass once it reaches the copier's cursor.
/// Returns the pass when this step ended it. A target that fails ends the step with its error;
/// the pass goes on from the last version it finished.
pub async fn step<S: Source + ?Sized>(
    src: &S,
    dav: &DavClient,
    st: &mut CopyState,
    now: i64,
    plan: &Plan,
) -> Result<Option<Summary>, String> {
    let started = std::time::Instant::now();
    if st.audit.cursor.is_none() {
        // the first pass is due at once; a later one a period after the last one ended. A pass stamped ahead of the clock by more than a
        // step (a clock that ran ahead wrote it, or this one stepped back) has no age and the audit is due: it is not stalled for as long
        // as the stamp is ahead (D11, `planning/architecture.md` 1.4 rule 2 and 2.17; X-DELTA-DESYNC1-2). A period below zero is no period.
        let every = azlin_proto::units::Secs::from_i64(plan.every_secs)
            .unwrap_or(azlin_proto::units::Secs::ZERO);
        let due = st
            .audit
            .last
            .as_ref()
            .is_none_or(|l| crate::util::stamp::due(l.done_at, UnixSecs::new(now), every));
        if !due {
            return Ok(None);
        }
        st.audit.cursor = Some(VersionCursor::default());
        st.audit.running = Summary {
            started_at: UnixSecs::new(now),
            ..Summary::default()
        };
        // what this pass may read back: the floor, or what covers the live bytes in the coverage
        // window (REVIEW28 B4-1)
        st.audit.budget = pass_budget(plan, src.stored_bytes().await);
        st.audit.next_from = None;
    }
    let mut found_now: Vec<Gap> = Vec::new();
    let res = walk(src, dav, st, plan, started, &mut found_now).await;
    if !found_now.is_empty() {
        let named: Vec<String> = found_now
            .iter()
            .take(NAMED_PER_EVENT)
            .map(|g| {
                format!(
                    "{} ({:?}{})",
                    g.path,
                    g.kind,
                    if g.rewritten { ", written again" } else { "" }
                )
            })
            .collect();
        let more = found_now.len().saturating_sub(NAMED_PER_EVENT);
        crate::event!(
            log::Level::Error,
            "offsite_gap",
            "the off-site audit found {} gap(s) in the copy: {}{}",
            found_now.len(),
            named.join(", "),
            if more > 0 {
                format!(" and {more} more")
            } else {
                String::new()
            }
        );
    }
    let done = res?;
    if !done {
        return Ok(None);
    }
    let mut summary = std::mem::take(&mut st.audit.running);
    summary.done_at = UnixSecs::new(now);
    st.audit.cursor = None;
    // the rotation: the next pass reads from where this one ran out of budget; a pass that
    // reached the end of the copy completes the rotation, and the next starts at the first version
    match st.audit.next_from.take() {
        Some(from) => st.audit.read_from = from,
        None => {
            st.audit.read_from = VersionCursor::default();
            st.audit.swept_at = Some(UnixSecs::new(now));
        }
    }
    st.audit.last = Some(summary.clone());
    Ok(Some(summary))
}

/// The walk of [`step`]: true once the pass reached the copier's cursor.
async fn walk<S: Source + ?Sized>(
    src: &S,
    dav: &DavClient,
    st: &mut CopyState,
    plan: &Plan,
    started: std::time::Instant,
    found_now: &mut Vec<Gap>,
) -> Result<bool, String> {
    // one listing per directory of the copy while the step works in it
    let mut listed: BTreeMap<String, HashSet<String>> = BTreeMap::new();
    let copied = st.cursor.clone();
    loop {
        let from = st.audit.cursor.clone().unwrap_or_default();
        let rows = src.versions_after(&from, PAGE).await?;
        if rows.is_empty() {
            return Ok(true);
        }
        for row in rows {
            if after(&row, &copied) {
                return Ok(true);
            }
            check_one(src, dav, st, plan, &row, &mut listed, found_now).await?;
            st.audit.cursor = Some(row.cursor());
            // checked after a version, so every step moves the pass on by at least one
            if started.elapsed() >= plan.step_time {
                return Ok(false);
            }
        }
    }
}

/// Checks one version's place in the copy and writes it again when it is missing or damaged.
async fn check_one<S: Source + ?Sized>(
    src: &S,
    dav: &DavClient,
    st: &mut CopyState,
    plan: &Plan,
    row: &VersionRow,
    listed: &mut BTreeMap<String, HashSet<String>>,
    found_now: &mut Vec<Gap>,
) -> Result<(), String> {
    // set aside by the copier (unreadable here): not in the copy yet, and the copier says so
    let aside = st
        .unreadable
        .iter()
        .any(|a| a.bucket == row.bucket && a.key == row.key && a.version == row.version);
    if aside {
        return Ok(());
    }
    // purged since it was listed: the copy drops it too
    let Some(meta) = src.version(row).await? else {
        return Ok(());
    };
    let path = object_path(&row.bucket, &row.key, row.version);
    let (dir, name) = split(&path);
    if !listed.contains_key(dir) {
        // versions interleave the buckets, so a few directories' listings are kept; past that
        // they are dropped, so memory stays bounded
        if listed.len() >= LISTINGS_KEPT {
            listed.clear();
        }
        let names: HashSet<String> = dav.list(dir).await.map_err(dav_err)?.into_iter().collect();
        listed.insert(dir.to_string(), names);
    }
    let side = sidecar_path(&path);
    let (_, side_name) = split(&side);
    let names = listed.get(dir);
    let has_file = names.is_some_and(|n| n.contains(name));
    let has_side = names.is_some_and(|n| n.contains(side_name));
    let audit = &mut st.audit.running;
    audit.checked = audit.checked.saturating_add(1);
    let mut gap = if !has_file {
        Some(GapKind::Missing)
    } else if !has_side {
        Some(GapKind::NoSidecar)
    } else {
        None
    };
    let seed = audit.started_at.get();
    // A version is read back when it is in the rotation's window (from `read_from` until the pass
    // ran out of budget) and sampled. One waiting for its purge (deleted or overwritten) is
    // checked by name only: a restore writes the newest live one (REVIEW28 B4-1).
    if gap.is_none()
        && row.deleted_at.is_none()
        && !before(row, &st.audit.read_from)
        && st.audit.next_from.is_none()
        && sampled(seed, row, plan.sample_one_in)
    {
        let big = meta.size > plan.whole_read_max;
        let hashed = !meta.chunks.is_empty() && meta.chunks.iter().all(|c| c.blake3 != [0u8; 32]);
        if big && !hashed {
            // nothing to check its bytes against but the size, and too big to read whole: said
            let audit = &mut st.audit.running;
            audit.unverified = audit.unverified.saturating_add(1);
        } else {
            let cost = if big {
                slice_cost(seed, row, &meta)
            } else {
                meta.size
            };
            let used = st.audit.running.read_bytes;
            let budget = st.audit.budget.max(ByteSize::new(plan.read_budget));
            // a pass reads at least one version, however small its budget, so a rotation always
            // moves on
            if !used.is_zero() && used.saturating_add(cost) > budget {
                st.audit.next_from = Some(row.cursor());
            } else {
                match read_back(dav, row, &meta, &path, big.then_some(seed)).await? {
                    Ok(v) => st.audit.running.count_read(v.method, v.bytes),
                    Err(kind) => gap = Some(kind),
                }
            }
        }
    }
    let Some(kind) = gap else {
        return Ok(());
    };
    let held = match &kind {
        GapKind::Missing | GapKind::NoSidecar => Held::NothingOrGood,
        GapKind::Damaged(_) => Held::Damaged,
    };
    let rewritten = match copy_version(src, dav, row, &meta, held).await {
        Ok(()) => {
            // the step's listing no longer says what the directory holds
            listed.remove(dir);
            true
        }
        // its bytes cannot be read here now: it stays listed, the next pass tries again
        Err(CopyFailure::Source(e)) => {
            log::warn!(target: "azlin::offsite", "{path}: the gap cannot be written again now ({e})");
            false
        }
        // `Later`: too many files left the copy within the last hour, so this one waits for the next pass too
        Err(CopyFailure::Target(e) | CopyFailure::Later(e)) => return Err(e),
    };
    let g = Gap {
        path,
        version: row.version,
        kind,
        rewritten,
    };
    let audit = &mut st.audit.running;
    audit.found = audit.found.saturating_add(1);
    if rewritten {
        audit.rewritten = audit.rewritten.saturating_add(1);
    }
    if audit.gaps.len() < MAX_LISTED {
        audit.gaps.push(g.clone());
    }
    found_now.push(g);
    Ok(())
}

/// The audit's part of `/admin/status` `store_v1.offsite`.
pub fn status(a: &AuditState) -> azlin_proto::admin_doc::OffsiteAudit {
    azlin_proto::admin_doc::OffsiteAudit {
        running: a.cursor.is_some(),
        checked: a.running.checked,
        last: a.last.clone(),
        swept_at: a.swept_at,
    }
}
