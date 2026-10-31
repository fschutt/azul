//! The audit of the off-site copy. The copier writes and never reads back, so a provider that
//! lost, cut or changed a file would show it only when a restore needs it. A pass walks every
//! version the copier has passed, checks that the copy lists its file and its sidecar, and reads a
//! sample back whole against the version's own hashes. What is missing or damaged is written again
//! at once from this server and raised as an `offsite_gap` event, which the watcher pages on.
//!
//! A pass works in steps of a bounded time between the copier's rounds, so the copy's lag stays
//! what it was; where it stands is part of [`CopyState`], so a restarted server goes on with it.

use super::*;

/// node_config's key for the time between two passes (seconds; [`AUDIT_SECS`] when unset).
pub const AUDIT_KEY: &str = "offsite_audit_secs";
/// node_config's key for the sample: one version in this many is read back whole
/// ([`SAMPLE_ONE_IN`] when unset; 1 reads every one back).
pub const SAMPLE_KEY: &str = "offsite_audit_sample";
/// A pass every six hours: a gap is found within a quarter of a day.
pub const AUDIT_SECS: i64 = 6 * 3600;
/// One version in a hundred is read back per pass, so each is read about once a month.
pub const SAMPLE_ONE_IN: u64 = 100;
/// The most bytes one pass reads back: the sample stops there, the listing check goes on.
pub const READ_BUDGET: u64 = 2 << 30;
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
    /// The most bytes a pass reads back.
    pub read_budget: u64,
    /// The longest one step works.
    pub step_time: Duration,
}

impl Default for Plan {
    fn default() -> Plan {
        Plan {
            every_secs: AUDIT_SECS,
            sample_one_in: SAMPLE_ONE_IN,
            read_budget: READ_BUDGET,
            step_time: STEP_TIME,
        }
    }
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
            ..d
        }
    }
}

/// What is wrong with one version's place in the copy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum GapKind {
    /// The object's file is not listed.
    Missing,
    /// The file is there but its sidecar is not: a restore would not find the object.
    NoSidecar,
    /// The bytes read back are not the version's (a short, long or changed file), or the
    /// sidecar names another object.
    Damaged(String),
}

/// One gap, as the status lists it. Paths in the copy carry no keys.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Gap {
    pub path: String,
    pub version: u64,
    pub kind: GapKind,
    /// Written again from this server; false when its bytes could not be read here (then it
    /// stays listed, and the next pass tries again).
    pub rewritten: bool,
}

/// One finished pass.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Summary {
    pub started_at: i64,
    pub done_at: i64,
    /// Versions whose place in the copy was checked.
    pub checked: u64,
    /// Versions read back whole, and their bytes.
    pub read_back: u64,
    pub read_bytes: u64,
    /// Gaps found, and how many of them were written again.
    pub found: u64,
    pub rewritten: u64,
    /// The first [`MAX_LISTED`] gaps.
    pub gaps: Vec<Gap>,
}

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
}

/// Whether row `r` comes after the copier's cursor `c`, so the copier has not passed it yet.
fn after(r: &VersionRow, c: &VersionCursor) -> bool {
    (r.version, r.bucket.as_str(), r.key.as_str()) > (c.version, c.bucket.as_str(), c.key.as_str())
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

/// Checks the bytes of a stream against a version: its size, then each chunk's BLAKE3 when the
/// metadata has them (placed chunks), else the MD5 its ETag is (a single-part upload), else the
/// size alone. `Ok(Err(why))` is a damaged file; a read that broke off is the target's error.
pub async fn verify_stream(
    mut body: BodyStream,
    meta: &ObjectMeta,
) -> Result<Result<u64, String>, String> {
    let hashed = !meta.chunks.is_empty()
        && meta.chunks.iter().all(|c| c.blake3 != [0u8; 32])
        && meta.chunks.iter().map(|c| u64::from(c.len)).sum::<u64>() == meta.size;
    let etag = meta.etag.trim_matches('"');
    let md5_etag = !hashed && etag.len() == 32 && etag.bytes().all(|b| b.is_ascii_hexdigit());
    let mut md5 = crate::util::Md5::default();
    let mut chunk = 0usize;
    let mut in_chunk = 0u64;
    let mut hasher = blake3::Hasher::new();
    let mut seen = 0u64;
    while let Some(piece) = body.next().await {
        let piece = piece.map_err(|e| e.to_string())?;
        seen = seen.saturating_add(piece.len() as u64);
        if seen > meta.size {
            return Ok(Err(format!(
                "the copy holds more than the version's {} bytes",
                meta.size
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
    if seen != meta.size {
        return Ok(Err(format!(
            "the copy holds {seen} of the version's {} bytes",
            meta.size
        )));
    }
    if md5_etag && azlin_proto::hex(&md5.finish()) != etag.to_ascii_lowercase() {
        return Ok(Err("the bytes do not match the version's MD5".into()));
    }
    Ok(Ok(seen))
}

/// Reads one version back from the copy: its sidecar must name it, its bytes must be its own.
async fn read_back(
    dav: &DavClient,
    row: &VersionRow,
    meta: &ObjectMeta,
    path: &str,
) -> Result<Result<u64, GapKind>, String> {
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
                && s.size.get() == meta.size => {}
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
    let Some(body) = dav
        .get_stream(path, ByteSize::new(meta.size))
        .await
        .map_err(dav_err)?
    else {
        return Ok(Err(GapKind::Missing));
    };
    Ok(verify_stream(body, meta).await?.map_err(GapKind::Damaged))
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
        // the first pass is due at once; a later one a period after the last one ended
        let due = st
            .audit
            .last
            .as_ref()
            .is_none_or(|l| now.saturating_sub(l.done_at) >= plan.every_secs);
        if !due {
            return Ok(None);
        }
        st.audit.cursor = Some(VersionCursor::default());
        st.audit.running = Summary {
            started_at: now,
            ..Summary::default()
        };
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
    summary.done_at = now;
    st.audit.cursor = None;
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
        let rows = src.versions_after(&from, PAGE)?;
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
    let Some(meta) = src.version(row)? else {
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
    let seed = audit.started_at;
    if gap.is_none()
        && sampled(seed, row, plan.sample_one_in)
        && audit.read_bytes.saturating_add(meta.size) <= plan.read_budget
    {
        match read_back(dav, row, &meta, &path).await? {
            Ok(n) => {
                let audit = &mut st.audit.running;
                audit.read_back = audit.read_back.saturating_add(1);
                audit.read_bytes = audit.read_bytes.saturating_add(n);
            }
            Err(kind) => gap = Some(kind),
        }
    }
    let Some(kind) = gap else {
        return Ok(());
    };
    let rewritten = match copy_version(src, dav, row, &meta).await {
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
        Err(CopyFailure::Target(e)) => return Err(e),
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
pub fn status(a: &AuditState) -> serde_json::Value {
    json!({
        "running": a.cursor.is_some(),
        "checked": a.running.checked,
        "last": a.last.as_ref().map(|l| json!({
            "started_at": l.started_at,
            "done_at": l.done_at,
            "checked": l.checked,
            "read_back": l.read_back,
            "read_bytes": l.read_bytes,
            "found": l.found,
            "rewritten": l.rewritten,
            "gaps": l.gaps,
        })),
    })
}
