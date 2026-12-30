//! The text of a dump: what `azdrive monitor dump` prints and the app reads over SSH.
//!
//! One JSON object per line, the oldest first, between `AZ-MONITOR=1` and the counts:
//!
//! ```text
//! AZ-MONITOR=1
//! AZ-NOW=1800000000
//! {"r":"p","t":1799999940,"n":"server.cpu.pct","l":{},"k":"g","v":12.5}
//! {"r":"m","x":1,"t":1799990400,"n":"server.cpu.pct","l":{},"k":"g","mean":11.0,"min":2.0,"max":40.0,"last":9.0,"lt":1799991299,"c":15}
//! AZ-COUNT=2
//! AZ-TRUNCATED=0
//! ```
//!
//! `p` is a raw point, `m` a bucket (`x` is the tier: 1 middle, 2 long). A series is told apart by
//! name and labels, so the reader can add a label of its own (the server's id) to everything it
//! reads. A line that does not read is skipped and counted, never a failure. Reading the same dump
//! twice changes nothing.
//!
//! The times in a dump are those of the server that wrote it. The reader compares them with its own clock and leaves out what is later by more
//! than [`AHEAD_MAX`].

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{
    limits::Limits,
    model::{Key, Kind, Refusal, Time, AHEAD_MAX},
    store::{Bucket, Store, TierId},
};

#[derive(Serialize, Deserialize)]
#[serde(tag = "r")]
enum Row {
    #[serde(rename = "p")]
    Point { t: Time, n: String, l: BTreeMap<String, String>, k: String, v: f64 },
    #[serde(rename = "m")]
    Bucket { x: u8, t: Time, n: String, l: BTreeMap<String, String>, k: String, mean: f64, min: f64, max: f64, last: f64, lt: Time, c: u32 },
}

/// A dump, as text, with how many lines it holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dump {
    pub text: String,
    pub lines: usize,
    /// More lines were there than the cap allows: ask again from the newest time in this dump.
    pub truncated: bool,
}

fn labels_of(key: &Key) -> BTreeMap<String, String> {
    key.labels.iter().cloned().collect()
}

/// The dump of everything newer than `since` (a point at exactly `since` is not newer), at most
/// [`Limits::dump_lines`] lines, the oldest first. All three tiers are dumped, so a new copy of the app
/// gets the whole history of the server (in pages: a dump that ends at the cap says so).
#[must_use]
pub fn dump(store: &Store, since: Time, now: Time) -> Dump {
    page(store, since, now, usize::MAX)
}

/// As [`dump`], and the lines of it are at most `bytes` long together.
///
/// The next page starts after the newest time of this one. So a page ends between two moments and never within one: the rest of the numbers of that
/// minute would be in no page. A moment that is longer than the cap alone comes whole.
#[must_use]
pub fn page(store: &Store, since: Time, now: Time, bytes: usize) -> Dump {
    let mut rows: Vec<(Time, String)> = Vec::new();
    for (key, series) in store.iter() {
        let first_raw = series.raw.first().map_or(Time::MAX, |p| p.t);
        for b in series.long.iter().filter(|b| b.last_t > since) {
            let row = Row::Bucket { x: 2, t: b.t, n: key.name.clone(), l: labels_of(key), k: series.kind.letter().to_string(), mean: b.mean, min: b.min, max: b.max, last: b.last, lt: b.last_t, c: b.count };
            if let Ok(text) = serde_json::to_string(&row) {
                rows.push((b.last_t, text));
            }
        }
        for b in series.mid.iter().filter(|b| b.last_t > since && b.t < first_raw) {
            let row = Row::Bucket { x: 1, t: b.t, n: key.name.clone(), l: labels_of(key), k: series.kind.letter().to_string(), mean: b.mean, min: b.min, max: b.max, last: b.last, lt: b.last_t, c: b.count };
            if let Ok(text) = serde_json::to_string(&row) {
                rows.push((b.last_t, text));
            }
        }
        for p in series.raw.iter().filter(|p| p.t > since) {
            let row = Row::Point { t: p.t, n: key.name.clone(), l: labels_of(key), k: series.kind.letter().to_string(), v: p.v };
            if let Ok(text) = serde_json::to_string(&row) {
                rows.push((p.t, text));
            }
        }
    }
    rows.sort_by_key(|(t, _)| *t);
    let mut left = bytes;
    let mut end = 0;
    while end < rows.len().min(store.limits.dump_lines) && rows[end].1.len() < left {
        left -= rows[end].1.len() + 1; // and the end of the line
        end += 1;
    }
    let truncated = end < rows.len();
    if truncated {
        let cut = rows[end].0;
        let whole = rows.partition_point(|(t, _)| *t < cut);
        end = if whole > 0 { whole } else { rows.partition_point(|(t, _)| *t <= cut) };
    }
    let truncated = truncated && end < rows.len();
    rows.truncate(end);
    let mut text = format!("AZ-MONITOR=1\nAZ-NOW={now}\n");
    for (_, line) in &rows {
        text.push_str(line);
        text.push('\n');
    }
    text.push_str(&format!("AZ-COUNT={}\nAZ-TRUNCATED={}\n", rows.len(), u8::from(truncated)));
    Dump { text, lines: rows.len(), truncated }
}

/// What reading a dump did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ingest {
    pub points: usize,
    pub buckets: usize,
    /// Lines that did not read, or were refused.
    pub skipped: usize,
    /// Of these, the lines whose time is later than our own clock ([`Refusal::InFuture`]).
    pub ahead: usize,
    /// The dump says it stopped at the cap.
    pub truncated: bool,
    /// The newest time of any line that was read.
    pub newest: Time,
    /// The first few reasons a line was refused (one of each).
    pub notes: Vec<Refusal>,
}

/// Reads a dump into `store`. Every key gets the labels in `extra` (a label of the same name in
/// the dump is replaced). `now` is the clock of the reader.
pub fn ingest(store: &mut Store, text: &str, extra: &[(&str, &str)], now: Time) -> Ingest {
    let mut out = Ingest::default();
    store.set_clock(now);
    let in_time = |t: Time| if t > now.saturating_add(AHEAD_MAX) { Err(Refusal::InFuture) } else { Ok(()) };
    let limits: Limits = store.limits.clone();
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("AZ-TRUNCATED=") {
            out.truncated = rest == "1";
            continue;
        }
        if !line.starts_with('{') {
            continue;
        }
        if line.len() > limits.dump_line_bytes {
            out.skipped += 1;
            continue;
        }
        let Ok(row) = serde_json::from_str::<Row>(line) else {
            out.skipped += 1;
            continue;
        };
        let result = match row {
            Row::Point { t, n, l, k, v } => key_of(&n, &l, extra, &limits).and_then(|key| {
                let kind = Kind::from_letter(&k).ok_or(Refusal::LineSkipped)?;
                in_time(t)?;
                store.push(&key, kind, t, v)?;
                out.points += 1;
                out.newest = out.newest.max(t);
                Ok(())
            }),
            Row::Bucket { x, t, n, l, k, mean, min, max, last, lt, c } => key_of(&n, &l, extra, &limits).and_then(|key| {
                let kind = Kind::from_letter(&k).ok_or(Refusal::LineSkipped)?;
                let tier = if x == 2 { TierId::Long } else { TierId::Middle };
                in_time(t.max(lt))?;
                store.merge_bucket(&key, kind, tier, Bucket { t, mean, min, max, last, last_t: lt, count: c })?;
                out.buckets += 1;
                out.newest = out.newest.max(lt);
                Ok(())
            }),
        };
        if let Err(refusal) = result {
            out.skipped += 1;
            out.ahead += usize::from(refusal == Refusal::InFuture);
            if !out.notes.iter().any(|n| n.code() == refusal.code()) {
                out.notes.push(refusal);
            }
        }
    }
    out
}

fn key_of(name: &str, labels: &BTreeMap<String, String>, extra: &[(&str, &str)], limits: &Limits) -> Result<Key, Refusal> {
    let mut pairs: Vec<(&str, &str)> = labels.iter().filter(|(k, _)| !extra.iter().any(|(e, _)| e == k)).map(|(k, v)| (k.as_str(), v.as_str())).collect();
    pairs.extend(extra.iter().copied());
    Key::new(name, &pairs, limits)
}
