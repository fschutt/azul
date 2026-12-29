//! The ring file: the store on disk, and the way new samples are added to it.
//!
//! The file is a header (`AZMR`, the version, three zero bytes) and then records. A record is
//! `length (u32) | type (u8) | payload | CRC-32 of type and payload (u32)`, all numbers
//! little endian.
//!
//! | type | payload |
//! |---|---|
//! | 1 definition | id (u32), kind (u8), name, labels: each a length byte and bytes |
//! | 2 samples | time (u64), count (u32), then per sample the id (u32) and the value (f64) |
//! | 3 bucket | tier (u8: 1 middle, 2 long), id (u32), start, mean, min, max, last, last time, count |
//!
//! A sample set costs a few bytes per series, so adding one every minute is cheap and needs no
//! rewrite. [`Journal::compact`] writes the whole store as a snapshot to `<name>.new`, syncs it and
//! renames it over the file: either the old file or the new one is there, never a half. A record
//! that was cut short or damaged ends the valid part of the file; it is cut off and said
//! ([`Refusal::FileTail`]). A file that is not ours, or too big, is put aside as `<name>.broken`
//! (never deleted) and a new one starts. A record of a type this version does not know is skipped.
//!
//! The checksum is CRC-32: it finds a damaged file, it does not defend against anyone.

use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use crate::{
    limits::Limits,
    model::{Key, Kind, Refusal, Sample, Time},
    retention::Retention,
    store::{Bucket, Store, TierId},
};

/// The first four bytes of the file.
pub static MAGIC: [u8; 4] = *b"AZMR";
/// The version of the layout.
pub const VERSION: u8 = 1;
/// The size of the header.
const HEADER: usize = 8;

const T_DEF: u8 = 1;
const T_SAMPLES: u8 = 2;
const T_BUCKET: u8 = 3;

/// The least time between two snapshots, in seconds (6 hours).
pub const COMPACT_EVERY: u64 = 6 * 3600;
/// A log that grew to this many bytes since the last snapshot is compacted at once: 16 MiB.
pub const LOG_BYTES_MAX: u64 = 16 * 1024 * 1024;

const fn crc_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            k += 1;
        }
        table[i] = c;
        i += 1;
    }
    table
}

static CRC_TABLE: [u32; 256] = crc_table();

/// CRC-32 (IEEE) of `data`.
#[must_use]
pub fn crc32(data: &[u8]) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    for &b in data {
        c = CRC_TABLE[((c ^ u32::from(b)) & 0xFF) as usize] ^ (c >> 8);
    }
    c ^ 0xFFFF_FFFF
}

// ---- encoding ----

fn put_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn put_u64(out: &mut Vec<u8>, v: u64) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn put_f64(out: &mut Vec<u8>, v: f64) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn put_short(out: &mut Vec<u8>, text: &str) {
    let bytes = text.as_bytes();
    let len = u8::try_from(bytes.len()).unwrap_or(u8::MAX);
    out.push(len);
    out.extend_from_slice(&bytes[..usize::from(len)]);
}

fn put_name(out: &mut Vec<u8>, text: &str) {
    let bytes = text.as_bytes();
    let len = u16::try_from(bytes.len()).unwrap_or(u16::MAX);
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(&bytes[..usize::from(len)]);
}

fn frame(out: &mut Vec<u8>, kind: u8, payload: &[u8]) {
    let mut body = Vec::with_capacity(payload.len() + 1);
    body.push(kind);
    body.extend_from_slice(payload);
    put_u32(out, u32::try_from(payload.len()).unwrap_or(u32::MAX));
    out.extend_from_slice(&body);
    put_u32(out, crc32(&body));
}

fn def_record(out: &mut Vec<u8>, id: u32, key: &Key, kind: Kind) {
    let mut p = Vec::new();
    put_u32(&mut p, id);
    p.push(kind.code());
    put_name(&mut p, &key.name);
    p.push(u8::try_from(key.labels.len()).unwrap_or(u8::MAX));
    for (k, v) in &key.labels {
        put_short(&mut p, k);
        put_short(&mut p, v);
    }
    frame(out, T_DEF, &p);
}

fn samples_record(out: &mut Vec<u8>, t: Time, values: &[(u32, f64)]) {
    let mut p = Vec::with_capacity(12 + values.len() * 12);
    put_u64(&mut p, t);
    put_u32(&mut p, u32::try_from(values.len()).unwrap_or(u32::MAX));
    for (id, v) in values {
        put_u32(&mut p, *id);
        put_f64(&mut p, *v);
    }
    frame(out, T_SAMPLES, &p);
}

fn bucket_record(out: &mut Vec<u8>, tier: u8, id: u32, b: &Bucket) {
    let mut p = Vec::with_capacity(61);
    p.push(tier);
    put_u32(&mut p, id);
    put_u64(&mut p, b.t);
    put_f64(&mut p, b.mean);
    put_f64(&mut p, b.min);
    put_f64(&mut p, b.max);
    put_f64(&mut p, b.last);
    put_u64(&mut p, b.last_t);
    put_u32(&mut p, b.count);
    frame(out, T_BUCKET, &p);
}

fn header() -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    out.push(VERSION);
    out.extend_from_slice(&[0, 0, 0]);
    out
}

// ---- decoding ----

struct Cursor<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(n)?;
        let slice = self.data.get(self.at..end)?;
        self.at = end;
        Some(slice)
    }

    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|s| s[0])
    }

    fn u16(&mut self) -> Option<u16> {
        self.take(2).map(|s| u16::from_le_bytes([s[0], s[1]]))
    }

    fn u32(&mut self) -> Option<u32> {
        self.take(4).and_then(|s| s.try_into().ok()).map(u32::from_le_bytes)
    }

    fn u64(&mut self) -> Option<u64> {
        self.take(8).and_then(|s| s.try_into().ok()).map(u64::from_le_bytes)
    }

    fn f64(&mut self) -> Option<f64> {
        self.take(8).and_then(|s| s.try_into().ok()).map(f64::from_le_bytes)
    }

    fn short(&mut self) -> Option<String> {
        let len = usize::from(self.u8()?);
        let bytes = self.take(len)?;
        String::from_utf8(bytes.to_vec()).ok()
    }

    fn name(&mut self) -> Option<String> {
        let len = usize::from(self.u16()?);
        let bytes = self.take(len)?;
        String::from_utf8(bytes.to_vec()).ok()
    }
}

/// What reading a file gave.
struct Read {
    store: Store,
    /// Series ids in the file, by key.
    ids: BTreeMap<Key, u32>,
    /// Where the valid part ends.
    valid: usize,
    /// The file had bytes after the valid part.
    torn: bool,
    notes: Vec<Refusal>,
}

fn read_bytes(data: &[u8], limits: &Limits, retention: Retention) -> Result<Read, Refusal> {
    let mut store = Store::new(limits.clone(), retention);
    let mut ids: BTreeMap<Key, u32> = BTreeMap::new();
    let mut by_id: BTreeMap<u32, (Key, Kind)> = BTreeMap::new();
    let mut notes = Vec::new();
    if data.len() < HEADER || data[..4] != MAGIC {
        return Err(Refusal::FileBroken("magic"));
    }
    if data[4] > VERSION {
        return Err(Refusal::FileNewer(data[4]));
    }
    let mut at = HEADER;
    let mut torn = false;
    loop {
        if at == data.len() {
            break;
        }
        let Some(head) = data.get(at..at + 4) else {
            torn = true;
            break;
        };
        let len = u32::from_le_bytes([head[0], head[1], head[2], head[3]]) as usize;
        let Some(end) = at.checked_add(4).and_then(|x| x.checked_add(1 + len + 4)) else {
            torn = true;
            break;
        };
        let Some(chunk) = data.get(at + 4..end) else {
            torn = true;
            break;
        };
        let (body, crc) = chunk.split_at(chunk.len() - 4);
        if crc32(body) != u32::from_le_bytes([crc[0], crc[1], crc[2], crc[3]]) {
            torn = true;
            break;
        }
        let mut cursor = Cursor { data: &body[1..], at: 0 };
        match body[0] {
            T_DEF => {
                if let Some((id, key, kind)) = read_def(&mut cursor, limits) {
                    ids.insert(key.clone(), id);
                    by_id.insert(id, (key, kind));
                } else {
                    notes.push(Refusal::LineSkipped);
                }
            }
            T_SAMPLES => read_samples(&mut cursor, &mut store, &by_id, &mut notes),
            T_BUCKET => read_bucket(&mut cursor, &mut store, &by_id, &mut notes),
            _ => {}
        }
        at = end;
    }
    if torn {
        notes.push(Refusal::FileTail);
    }
    store.set_clock(Time::MAX);
    Ok(Read { store, ids, valid: at, torn, notes })
}

fn read_def(c: &mut Cursor<'_>, limits: &Limits) -> Option<(u32, Key, Kind)> {
    let id = c.u32()?;
    let kind = Kind::from_code(c.u8()?)?;
    let name = c.name()?;
    let count = usize::from(c.u8()?);
    let mut labels = Vec::with_capacity(count);
    for _ in 0..count {
        labels.push((c.short()?, c.short()?));
    }
    let pairs: Vec<(&str, &str)> = labels.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    Some((id, Key::new(&name, &pairs, limits).ok()?, kind))
}

fn read_samples(c: &mut Cursor<'_>, store: &mut Store, by_id: &BTreeMap<u32, (Key, Kind)>, notes: &mut Vec<Refusal>) {
    let (Some(t), Some(n)) = (c.u64(), c.u32()) else {
        notes.push(Refusal::LineSkipped);
        return;
    };
    // the clock when these samples were written, so that an earlier line with a wrong time does not make them look old
    store.set_clock(t);
    for _ in 0..n {
        let (Some(id), Some(v)) = (c.u32(), c.f64()) else {
            notes.push(Refusal::LineSkipped);
            return;
        };
        if let Some((key, kind)) = by_id.get(&id) {
            if let Err(refusal) = store.push(key, *kind, t, v) {
                notes.push(refusal);
            }
        }
    }
}

fn read_bucket(c: &mut Cursor<'_>, store: &mut Store, by_id: &BTreeMap<u32, (Key, Kind)>, notes: &mut Vec<Refusal>) {
    let parsed = (|| {
        let tier = c.u8()?;
        let id = c.u32()?;
        let bucket = Bucket { t: c.u64()?, mean: c.f64()?, min: c.f64()?, max: c.f64()?, last: c.f64()?, last_t: c.u64()?, count: c.u32()? };
        Some((tier, id, bucket))
    })();
    let Some((tier, id, bucket)) = parsed else {
        notes.push(Refusal::LineSkipped);
        return;
    };
    let tier = if tier == 2 { TierId::Long } else { TierId::Middle };
    if let Some((key, kind)) = by_id.get(&id) {
        if let Err(refusal) = store.merge_bucket(key, *kind, tier, bucket) {
            notes.push(refusal);
        }
    }
}

// ---- the journal ----

/// A store and the file it is kept in. The owner calls [`Journal::record`] for every look at the
/// machines and [`Journal::compact`] now and then.
#[derive(Debug)]
pub struct Journal {
    path: PathBuf,
    pub store: Store,
    ids: BTreeMap<Key, u32>,
    next_id: u32,
    /// Bytes added since the last snapshot.
    appended: u64,
    last_compact: Time,
    /// The file ends in a damaged record: the next write is a snapshot.
    torn: bool,
}

fn io(error: &std::io::Error) -> Refusal {
    Refusal::Io(error.kind().to_string())
}

fn open_append(path: &Path) -> std::io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

impl Journal {
    /// The store of the file at `path`. No file is an empty store. A file that is not ours, or too
    /// big, is put aside as `<name>.broken` and an empty store starts. The second part holds what
    /// was cut or put aside.
    ///
    /// # Errors
    ///
    /// The file was written by a newer version (it is left as it is), or it cannot be read.
    pub fn open(path: &Path, limits: &Limits, retention: Retention) -> Result<(Journal, Vec<Refusal>), Refusal> {
        let empty = |notes: Vec<Refusal>| (Journal { path: path.to_path_buf(), store: Store::new(limits.clone(), retention), ids: BTreeMap::new(), next_id: 1, appended: 0, last_compact: 0, torn: false }, notes);
        let meta = match fs::metadata(path) {
            Ok(meta) => meta,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(empty(Vec::new())),
            Err(e) => return Err(io(&e)),
        };
        let aside = |why: Refusal| -> Result<(Journal, Vec<Refusal>), Refusal> {
            let broken = path.with_extension("azm.broken");
            fs::rename(path, &broken).map_err(|e| io(&e))?;
            Ok(empty(vec![why]))
        };
        if meta.len() > limits.file_bytes as u64 {
            return aside(Refusal::FileTooBig { max: limits.file_bytes });
        }
        let data = fs::read(path).map_err(|e| io(&e))?;
        match read_bytes(&data, limits, retention) {
            Ok(read) => {
                let next_id = read.ids.values().copied().max().map_or(1, |m| m.saturating_add(1));
                let journal = Journal { path: path.to_path_buf(), store: read.store, ids: read.ids, next_id, appended: read.valid as u64, last_compact: 0, torn: read.torn };
                Ok((journal, read.notes))
            }
            Err(Refusal::FileNewer(v)) => Err(Refusal::FileNewer(v)),
            Err(why) => aside(why),
        }
    }

    /// The file.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Adds one look at the machines, taken at `t`. A sample that is refused (a bad name, too many
    /// series) is left out and listed; the others go in the store and into the file.
    pub fn record(&mut self, t: Time, samples: &[Sample]) -> Vec<Refusal> {
        self.store.set_clock(t);
        let mut notes = Vec::new();
        let mut buffer = Vec::new();
        let mut values: Vec<(u32, f64)> = Vec::with_capacity(samples.len());
        let mut staged: Vec<(Key, u32)> = Vec::new();
        let mut next_id = self.next_id;
        for sample in samples {
            if let Err(refusal) = self.store.push(&sample.key, sample.kind, t, sample.value) {
                notes.push(refusal);
                continue;
            }
            let id = match self.ids.get(&sample.key).or_else(|| staged.iter().find(|(k, _)| *k == sample.key).map(|(_, id)| id)) {
                Some(id) => *id,
                None => {
                    let id = next_id;
                    next_id = next_id.saturating_add(1);
                    def_record(&mut buffer, id, &sample.key, sample.kind);
                    staged.push((sample.key.clone(), id));
                    id
                }
            };
            values.push((id, sample.value));
        }
        if !values.is_empty() {
            samples_record(&mut buffer, t - t % self.store.retention.raw_step.max(1), &values);
        }
        if self.torn {
            // the file ends in a damaged record: only a snapshot makes it whole again
            self.ids.extend(staged);
            self.next_id = next_id;
            if let Err(refusal) = self.compact(t) {
                notes.push(refusal);
            }
            return notes;
        }
        if buffer.is_empty() {
            return notes;
        }
        let written = (|| -> std::io::Result<()> {
            if let Some(dir) = self.path.parent() {
                fs::create_dir_all(dir)?;
            }
            let fresh = fs::metadata(&self.path).map_or(true, |m| m.len() == 0);
            let mut file = open_append(&self.path)?;
            if fresh {
                file.write_all(&header())?;
            }
            file.write_all(&buffer)?;
            file.sync_data()
        })();
        match written {
            Ok(()) => {
                self.ids.extend(staged);
                self.next_id = next_id;
                self.appended += buffer.len() as u64;
            }
            Err(e) => notes.push(io(&e)),
        }
        notes
    }

    /// Whether a snapshot is due at `now`: the store has points older than their tier, and the last
    /// snapshot is not newer than [`COMPACT_EVERY`]; or the log grew past [`LOG_BYTES_MAX`].
    #[must_use]
    pub fn compaction_due(&self, now: Time) -> bool {
        if self.torn || self.appended > LOG_BYTES_MAX {
            return true;
        }
        now.saturating_sub(self.last_compact) >= COMPACT_EVERY && self.store.needs_compaction(now)
    }

    /// Folds old points into their tier and writes the whole store as a new file, atomically.
    ///
    /// # Errors
    ///
    /// The folder or the file cannot be written.
    pub fn compact(&mut self, now: Time) -> Result<(), Refusal> {
        self.store.compact(now);
        let mut ids: BTreeMap<Key, u32> = BTreeMap::new();
        let mut out = header();
        let mut next = 1u32;
        let mut by_time: BTreeMap<Time, Vec<(u32, f64)>> = BTreeMap::new();
        for (key, series) in self.store.iter() {
            let id = next;
            next += 1;
            ids.insert(key.clone(), id);
            def_record(&mut out, id, key, series.kind);
            for b in &series.long {
                bucket_record(&mut out, 2, id, b);
            }
            for b in &series.mid {
                bucket_record(&mut out, 1, id, b);
            }
            for p in &series.raw {
                by_time.entry(p.t).or_default().push((id, p.v));
            }
        }
        for (t, values) in &by_time {
            samples_record(&mut out, *t, values);
        }
        let result = (|| -> std::io::Result<()> {
            if let Some(dir) = self.path.parent() {
                fs::create_dir_all(dir)?;
            }
            let temporary = self.path.with_extension("azm.new");
            let mut options = fs::OpenOptions::new();
            options.write(true).create(true).truncate(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options.open(&temporary)?;
            file.write_all(&out)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temporary, &self.path)
        })();
        result.map_err(|e| io(&e))?;
        self.ids = ids;
        self.next_id = next;
        self.appended = out.len() as u64;
        self.last_compact = now;
        self.torn = false;
        Ok(())
    }
}

/// Reads a file into a store without keeping a handle on it (for a dump). No file is an empty store.
///
/// # Errors
///
/// The file is not ours, too big, newer, or cannot be read.
pub fn read_file(path: &Path, limits: &Limits, retention: Retention) -> Result<(Store, Vec<Refusal>), Refusal> {
    let meta = match fs::metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((Store::new(limits.clone(), retention), Vec::new())),
        Err(e) => return Err(io(&e)),
    };
    if meta.len() > limits.file_bytes as u64 {
        return Err(Refusal::FileTooBig { max: limits.file_bytes });
    }
    let data = fs::read(path).map_err(|e| io(&e))?;
    let read = read_bytes(&data, limits, retention)?;
    Ok((read.store, read.notes))
}
