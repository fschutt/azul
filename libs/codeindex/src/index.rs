//! The index: all roots, their files and the names in them. `Index::open` is the entry point; the
//! queries live in `query.rs` (they only read). The facade is documented at the top of `lib.rs`.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::cache::{self, CacheDrop, CachedFile};
use crate::cargo::{self, FileSet, JsonTargets, RustMeta};
use crate::gomod::{self, GoMeta};
use crate::hash::hash64;
use crate::limits::*;
use crate::model::*;
use crate::scan_go::GoScanner;
use crate::scan_rust::RustScanner;
use crate::walk::{self, FileEntry, FileKind, WalkNote, WalkOpts};

/// The settings of the index. `Default` gives the numbers of the brief.
#[derive(Clone, Debug)]
pub struct Options {
    /// Where the caches go (one file per root). AzCode passes its data folder.
    pub cache_dir: PathBuf,
    /// Worker threads for the walk and the scan; 0 means all cores.
    pub threads: usize,
    /// Files above this size are left out (bytes).
    pub max_file_bytes: u64,
    /// Ask `cargo metadata --no-deps` for the crates of a Rust root (the caller has to allow it).
    /// The library does not spawn a process: this flag only tells `open` to use the output the
    /// caller gave in `cargo_metadata` (see `Options::cargo_metadata`).
    pub use_cargo_metadata: bool,
    /// The output of `cargo metadata --no-deps --format-version=1` for each root, by root path.
    pub cargo_metadata: Vec<(PathBuf, String)>,
    /// Walk into `vendor/` (Go repositories that vendor their modules).
    pub include_vendor: bool,
    /// The longest line the scanner reads (bytes).
    pub max_line_bytes: u32,
    /// The deepest nesting the scanner follows.
    pub max_depth: u32,
    /// The most items one file adds.
    pub max_items_per_file: u32,
    /// The most files one root indexes.
    pub max_files_per_root: u32,
    /// The most results any query returns.
    pub max_results: usize,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            cache_dir: PathBuf::new(),
            threads: 0,
            max_file_bytes: DEFAULT_MAX_FILE_BYTES,
            use_cargo_metadata: false,
            cargo_metadata: Vec::new(),
            include_vendor: false,
            max_line_bytes: DEFAULT_MAX_LINE_BYTES,
            max_depth: DEFAULT_MAX_DEPTH,
            max_items_per_file: DEFAULT_MAX_ITEMS_PER_FILE,
            max_files_per_root: DEFAULT_MAX_FILES_PER_ROOT,
            max_results: MAX_QUERY_RESULTS,
        }
    }
}

impl Options {
    pub fn limits(&self) -> Limits {
        Limits {
            max_file_bytes: self.max_file_bytes,
            max_line_bytes: self.max_line_bytes,
            max_depth: self.max_depth,
            max_items_per_file: self.max_items_per_file,
            max_tokens: DEFAULT_MAX_TOKENS,
            max_use_leaves: DEFAULT_MAX_USE_LEAVES,
        }
    }

    pub fn thread_count(&self) -> usize {
        if self.threads > 0 {
            return self.threads.min(64);
        }
        std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2).clamp(1, 64)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Walk,
    Load,
    Scan,
    Meta,
    Save,
    Ready,
}

/// What `open` reports while it works.
#[derive(Clone, Copy, Debug)]
pub struct Progress {
    pub root: usize,
    pub roots: usize,
    pub phase: Phase,
    pub done: u32,
    pub total: u32,
}

/// Something the index cut or could not do. Data, not words: the app words it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Note {
    Walk { root: usize, note: WalkNote },
    /// A scan limit was hit in a file (`bits` are the `N_*` constants of `model`).
    ScanLimit { root: usize, rel: String, bits: u32 },
    /// A file with NUL bytes in its first 8 KiB is not source and was left out.
    Binary { root: usize, rel: String },
    /// A file could not be read.
    ReadFailed { root: usize, rel: String },
    /// The cache of a root was not used.
    CacheDropped { root: usize, why: CacheDrop },
    /// The cache of a root could not be written.
    CacheWriteFailed { root: usize },
    /// The text of an unsaved buffer was not kept: the buffers of the root are over `MAX_OVERLAY_BYTES`.
    OverlayTextDropped { root: usize, rel: String },
}

#[derive(Clone, Debug, Default)]
pub struct Stats {
    pub roots: usize,
    pub files: usize,
    pub items: usize,
    pub uses: usize,
    pub lines: u64,
    pub source_bytes: u64,
    /// The memory the index holds, estimated from the capacities of its tables.
    pub memory_bytes: usize,
    /// The size of the cache files on disk after the last write or read.
    pub cache_bytes: u64,
    /// `open`, whole: milliseconds.
    pub open_ms: f64,
    pub walk_ms: f64,
    pub load_ms: f64,
    pub scan_ms: f64,
    pub meta_ms: f64,
    pub save_ms: f64,
    /// Matching the walk against the cache (which files are reused), the links between crates, and the numbers of `stats`.
    pub diff_ms: f64,
    pub link_ms: f64,
    pub stats_ms: f64,
    /// Files scanned in `open` (changed or new), and files taken from the cache.
    pub scanned_files: usize,
    pub reused_files: usize,
    /// True when no root had a usable cache (a cold start).
    pub cold: bool,
    pub notes: usize,
}

/// A hasher for keys that are already hashes or small numbers.
#[derive(Default)]
pub struct FastHasher(u64);

impl Hasher for FastHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        self.0 = hash64(bytes, self.0);
    }
    fn write_u64(&mut self, v: u64) {
        self.0 = (self.0 ^ v).wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(29);
    }
    fn write_u32(&mut self, v: u32) {
        self.write_u64(v as u64);
    }
}

pub type FastMap<K, V> = HashMap<K, V, BuildHasherDefault<FastHasher>>;

/// A reference to an item: the file in its root and the item in its file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ItemRef {
    pub file: u32,
    pub item: u32,
}

pub struct FileRec {
    pub rel: String,
    pub size: u64,
    pub mtime_ns: u64,
    pub hash: u64,
    pub scan: FileScan,
    /// The scan is of an unsaved buffer, not of the file on disk.
    pub overlay: bool,
    /// The text of the unsaved buffer, so queries see what the scan saw. `None` for a file on disk.
    pub text: Option<Vec<u8>>,
    /// The file is gone; the slot stays so file numbers stay valid.
    pub removed: bool,
}

pub struct Root {
    pub path: PathBuf,
    pub files: Vec<FileRec>,
    pub by_rel: FastMap<String, u32>,
    /// Item name (hash of the bytes) to the items of that name. Fields are in it, impls are not.
    pub by_name: FastMap<u64, Vec<ItemRef>>,
    pub manifests: Vec<FileEntry>,
    pub cache_file: PathBuf,
    pub cache_bytes: u64,
    /// Impl blocks by the name hash of their self type.
    pub impls: FastMap<u64, Vec<ItemRef>>,
    /// Crates, targets and module trees of the Rust files.
    pub rust: RustMeta,
    /// The targets `cargo metadata` named, when the caller gave its output.
    pub cargo_targets: JsonTargets,
    /// Go modules, packages and import paths.
    pub go: GoMeta,
}

pub struct Index {
    pub(crate) roots: Vec<Root>,
    pub(crate) opts: Options,
    pub(crate) limits: Limits,
    pub(crate) notes: Vec<Note>,
    pub(crate) stats: Stats,
    rust_scanner: RustScanner,
    go_scanner: GoScanner,
}

/// The name hash of an item name, the key of `Root::by_name`.
pub fn name_key(name: &[u8]) -> u64 {
    hash64(name, 0)
}

fn now_ns() -> u64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_nanos().min(u64::MAX as u128) as u64,
        Err(_) => 0,
    }
}

fn lang_of(kind: FileKind) -> Option<Lang> {
    match kind {
        FileKind::Rust => Some(Lang::Rust),
        FileKind::Go => Some(Lang::Go),
        _ => None,
    }
}

pub fn lang_of_path(p: &Path) -> Option<Lang> {
    match p.extension().and_then(|e| e.to_str()) {
        Some("rs") => Some(Lang::Rust),
        Some("go") => Some(Lang::Go),
        _ => None,
    }
}

struct Job {
    path: PathBuf,
    rel: String,
    lang: Lang,
    size: u64,
    mtime_ns: u64,
    old_hash: Option<u64>,
}

enum Out {
    Scanned { hash: u64, size: u64, scan: FileScan },
    SameHash { hash: u64, size: u64 },
    Binary,
    TooLarge,
    Failed,
}

fn is_binary(data: &[u8]) -> bool {
    data[..data.len().min(8192)].contains(&0)
}

/// Scans the jobs on `threads` threads. `report` is called on the calling thread with the number of
/// files done, about every 25 ms.
fn run_jobs(jobs: &[Job], threads: usize, limits: &Limits, report: &mut dyn FnMut(usize)) -> Vec<Out> {
    let n = jobs.len();
    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    let finished = AtomicUsize::new(0);
    let threads = threads.clamp(1, n.max(1));
    let results: std::sync::Mutex<Vec<(usize, Out)>> = std::sync::Mutex::new(Vec::with_capacity(n));
    std::thread::scope(|s| {
        let mut spawned = 0usize;
        for _ in 0..threads {
            let b = std::thread::Builder::new().stack_size(16 << 20);
            let r = b.spawn_scoped(s, || {
                let mut rs = RustScanner::new();
                let mut gs = GoScanner::new();
                let mut local: Vec<(usize, Out)> = Vec::new();
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= n {
                        break;
                    }
                    let j = &jobs[i];
                    let out = match std::fs::read(&j.path) {
                        Err(_) => Out::Failed,
                        Ok(data) => {
                            if data.len() as u64 > limits.max_file_bytes {
                                Out::TooLarge
                            } else if is_binary(&data) {
                                Out::Binary
                            } else {
                                let hash = hash64(&data, 0);
                                if j.old_hash == Some(hash) {
                                    Out::SameHash { hash, size: data.len() as u64 }
                                } else {
                                    let scan = match j.lang {
                                        Lang::Rust => rs.scan(&data, limits),
                                        Lang::Go => gs.scan(&data, limits),
                                    };
                                    Out::Scanned { hash, size: data.len() as u64, scan }
                                }
                            }
                        }
                    };
                    local.push((i, out));
                    done.fetch_add(1, Ordering::Relaxed);
                }
                if let Ok(mut g) = results.lock() {
                    g.extend(local);
                }
                finished.fetch_add(1, Ordering::Release);
            });
            if r.is_ok() {
                spawned += 1;
            }
        }
        if spawned == 0 {
            // no thread could be started: do the work here
            let mut rs = RustScanner::new();
            let mut gs = GoScanner::new();
            let mut local = Vec::new();
            for (i, j) in jobs.iter().enumerate() {
                let out = match std::fs::read(&j.path) {
                    Err(_) => Out::Failed,
                    Ok(data) => {
                        if is_binary(&data) {
                            Out::Binary
                        } else {
                            let hash = hash64(&data, 0);
                            let scan = match j.lang {
                                Lang::Rust => rs.scan(&data, limits),
                                Lang::Go => gs.scan(&data, limits),
                            };
                            Out::Scanned { hash, size: data.len() as u64, scan }
                        }
                    }
                };
                local.push((i, out));
            }
            if let Ok(mut g) = results.lock() {
                g.extend(local);
            }
            return;
        }
        while finished.load(Ordering::Acquire) < spawned {
            report(done.load(Ordering::Relaxed));
            std::thread::sleep(Duration::from_millis(15));
        }
    });
    let mut v = results.into_inner().unwrap_or_default();
    v.sort_by_key(|(i, _)| *i);
    let mut out: Vec<Out> = Vec::with_capacity(n);
    let mut it = v.into_iter().peekable();
    for i in 0..n {
        match it.peek() {
            Some((k, _)) if *k == i => {
                if let Some((_, o)) = it.next() {
                    out.push(o);
                }
            }
            _ => out.push(Out::Failed),
        }
    }
    out
}

impl Root {
    fn empty(path: PathBuf, cache_file: PathBuf) -> Root {
        Root {
            path,
            files: Vec::new(),
            by_rel: FastMap::default(),
            by_name: FastMap::default(),
            manifests: Vec::new(),
            cache_file,
            cache_bytes: 0,
            impls: FastMap::default(),
            rust: RustMeta::default(),
            cargo_targets: JsonTargets::default(),
            go: GoMeta::default(),
        }
    }

    /// Adds the items of file `fid` to the name map.
    pub(crate) fn map_add(&mut self, fid: u32) {
        let f = &self.files[fid as usize];
        for (i, it) in f.scan.items.iter().enumerate() {
            if it.kind == Kind::Impl {
                if it.extra != 0 {
                    let key = name_key(f.scan.strings.get(it.extra));
                    self.impls.entry(key).or_default().push(ItemRef { file: fid, item: i as u32 });
                }
                continue;
            }
            if it.name == 0 {
                continue;
            }
            let key = name_key(f.scan.strings.get(it.name));
            self.by_name.entry(key).or_default().push(ItemRef { file: fid, item: i as u32 });
        }
    }

    /// Removes the items of file `fid` from the name map.
    pub(crate) fn map_remove(&mut self, fid: u32) {
        let f = &self.files[fid as usize];
        let mut keys: Vec<u64> = Vec::new();
        let mut impl_keys: Vec<u64> = Vec::new();
        for it in &f.scan.items {
            if it.kind == Kind::Impl {
                if it.extra != 0 {
                    impl_keys.push(name_key(f.scan.strings.get(it.extra)));
                }
                continue;
            }
            if it.name == 0 {
                continue;
            }
            keys.push(name_key(f.scan.strings.get(it.name)));
        }
        impl_keys.sort_unstable();
        impl_keys.dedup();
        for k in impl_keys {
            let mut empty = false;
            if let Some(v) = self.impls.get_mut(&k) {
                v.retain(|r| r.file != fid);
                empty = v.is_empty();
            }
            if empty {
                self.impls.remove(&k);
            }
        }
        keys.sort_unstable();
        keys.dedup();
        for k in keys {
            let mut empty = false;
            if let Some(v) = self.by_name.get_mut(&k) {
                v.retain(|r| r.file != fid);
                empty = v.is_empty();
            }
            if empty {
                self.by_name.remove(&k);
            }
        }
    }

    /// Builds the crates and module trees of the Rust files. `reread` reads the manifests again.
    pub(crate) fn rebuild_rust(&mut self, reread: bool) {
        let (mut crates, lock) = if reread || self.rust.crates.is_empty() {
            cargo::read_crates(&self.path, &self.manifests, &self.cargo_targets)
        } else {
            (std::mem::take(&mut self.rust.crates), std::mem::take(&mut self.rust.lock))
        };
        let meta = {
            let fs = FileSet { files: &self.files, by_rel: &self.by_rel };
            cargo::build_trees(&mut crates, lock, &fs)
        };
        self.rust = meta;
    }

    pub(crate) fn rebuild_go(&mut self) {
        self.go = gomod::build(&self.manifests, &self.files);
    }

    fn build_map(&mut self) {
        let n: usize = self.files.iter().map(|f| f.scan.items.len()).sum();
        self.by_name.reserve(n / 4);
        for fid in 0..self.files.len() as u32 {
            if !self.files[fid as usize].removed {
                self.map_add(fid);
            }
        }
    }
}

fn root_key(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

impl Index {
    /// Opens the index of `roots`: loads the cache of each root, scans the files that changed (all
    /// of them on a cold start) on `opts.threads` threads, and writes the cache again when
    /// something changed. `progress` is called on the calling thread.
    pub fn open(roots: &[PathBuf], opts: &Options, progress: &dyn Fn(Progress)) -> Index {
        let t0 = Instant::now();
        let limits = opts.limits();
        let mut idx = Index {
            roots: Vec::new(),
            opts: opts.clone(),
            limits,
            notes: Vec::new(),
            stats: Stats::default(),
            rust_scanner: RustScanner::new(),
            go_scanner: GoScanner::new(),
        };
        let mut any_cache = false;
        for (ri, r) in roots.iter().enumerate() {
            let root = idx.open_root(ri, roots.len(), r, progress, &mut any_cache);
            idx.roots.push(root);
        }
        let tl = Instant::now();
        idx.link_crates();
        idx.stats.link_ms = tl.elapsed().as_secs_f64() * 1000.0;
        idx.stats.cold = !any_cache;
        idx.stats.roots = idx.roots.len();
        let ts = Instant::now();
        idx.refresh_stats();
        idx.stats.stats_ms = ts.elapsed().as_secs_f64() * 1000.0;
        idx.stats.open_ms = t0.elapsed().as_secs_f64() * 1000.0;
        let last = roots.len().saturating_sub(1);
        progress(Progress { root: last, roots: roots.len(), phase: Phase::Ready, done: 0, total: 0 });
        idx
    }

    /// Connects the path dependencies of every crate to the crates of the index (any root), and the
    /// dependencies that name a package of the index.
    pub(crate) fn link_crates(&mut self) {
        let mut by_dir: HashMap<PathBuf, (u32, u32)> = HashMap::new();
        let mut by_name: HashMap<String, Vec<(u32, u32)>> = HashMap::new();
        for (ri, r) in self.roots.iter().enumerate() {
            for (ci, c) in r.rust.crates.iter().enumerate() {
                by_dir.insert(cargo::normalize_path(&r.path.join(&c.dir)), (ri as u32, ci as u32));
                by_name.entry(c.name.clone()).or_default().push((ri as u32, ci as u32));
            }
        }
        for (ri, r) in self.roots.iter_mut().enumerate() {
            for c in r.rust.crates.iter_mut() {
                for d in c.deps.iter_mut() {
                    let by_path = d.path.as_ref().and_then(|p| by_dir.get(&cargo::normalize_path(p)).copied());
                    d.target = by_path.or_else(|| {
                        let v = by_name.get(&d.package)?;
                        v.iter().find(|(r2, _)| *r2 as usize == ri).or_else(|| v.first()).copied()
                    });
                }
            }
        }
    }

    fn open_root(&mut self, ri: usize, nroots: usize, path: &Path, progress: &dyn Fn(Progress), any_cache: &mut bool) -> Root {
        let rp = root_key(path);
        let cache_file = if self.opts.cache_dir.as_os_str().is_empty() { PathBuf::new() } else { cache::cache_path(&self.opts.cache_dir, &rp) };
        let mut root = Root::empty(rp.clone(), cache_file.clone());
        let threads = self.opts.thread_count();
        let p = |phase: Phase, done: usize, total: usize| progress(Progress { root: ri, roots: nroots, phase, done: done as u32, total: total as u32 });

        p(Phase::Walk, 0, 0);
        let tw = Instant::now();
        let wr = walk::walk(&rp, &WalkOpts { max_file_bytes: self.opts.max_file_bytes, max_files: self.opts.max_files_per_root, include_vendor: self.opts.include_vendor, threads });
        self.stats.walk_ms += tw.elapsed().as_secs_f64() * 1000.0;
        for n in wr.notes {
            self.notes.push(Note::Walk { root: ri, note: n });
        }
        let mut sources: Vec<FileEntry> = Vec::new();
        for f in wr.files {
            if lang_of(f.kind).is_some() {
                sources.push(f);
            } else {
                root.manifests.push(f);
            }
        }

        // the cache
        p(Phase::Load, 0, sources.len());
        let tl = Instant::now();
        let mut cached: FastMap<String, CachedFile> = FastMap::default();
        let mut written_ns = 0u64;
        if !cache_file.as_os_str().is_empty() {
            match cache::load(&cache_file, &rp, &self.limits) {
                Ok(l) => {
                    *any_cache = true;
                    written_ns = l.written_ns;
                    root.cache_bytes = std::fs::metadata(&cache_file).map(|m| m.len()).unwrap_or(0);
                    cached.reserve(l.files.len());
                    for f in l.files {
                        cached.insert(f.rel.clone(), f);
                    }
                }
                Err(CacheDrop::Missing) => {}
                Err(why) => self.notes.push(Note::CacheDropped { root: ri, why }),
            }
        }
        self.stats.load_ms += tl.elapsed().as_secs_f64() * 1000.0;

        // what to scan again: new files, files whose size or time changed, and files written so
        // soon before the cache that their time cannot tell (the timestamp has a coarse tick)
        let td = Instant::now();
        let racy_ns = 2_000_000_000u64;
        let mut files: Vec<FileRec> = Vec::with_capacity(sources.len());
        let mut jobs: Vec<Job> = Vec::new();
        let mut job_slot: Vec<usize> = Vec::new();
        let mut reused = 0usize;
        for e in &sources {
            let lang = match lang_of(e.kind) {
                Some(l) => l,
                None => continue,
            };
            match cached.remove(&e.rel) {
                Some(c) if c.size == e.size && c.mtime_ns == e.mtime_ns && e.mtime_ns != 0 && e.mtime_ns + racy_ns < written_ns && c.scan.lang == lang => {
                    reused += 1;
                    files.push(FileRec { rel: e.rel.clone(), size: c.size, mtime_ns: c.mtime_ns, hash: c.hash, scan: c.scan, overlay: false, text: None, removed: false });
                }
                other => {
                    let old = other.map(|c| (c.hash, c.scan));
                    let (old_hash, old_scan) = match old {
                        Some((h, s)) => (Some(h), Some(s)),
                        None => (None, None),
                    };
                    job_slot.push(files.len());
                    // a placeholder; filled in below
                    let scan = old_scan.unwrap_or_else(|| FileScan::new(lang));
                    files.push(FileRec { rel: e.rel.clone(), size: e.size, mtime_ns: e.mtime_ns, hash: 0, scan, overlay: false, text: None, removed: false });
                    jobs.push(Job { path: e.path.clone(), rel: e.rel.clone(), lang, size: e.size, mtime_ns: e.mtime_ns, old_hash });
                }
            }
        }
        let dropped = cached.len();
        self.stats.reused_files += reused;
        self.stats.diff_ms += td.elapsed().as_secs_f64() * 1000.0;

        p(Phase::Scan, 0, jobs.len());
        let ts = Instant::now();
        let outs = if jobs.is_empty() { Vec::new() } else { run_jobs(&jobs, threads, &self.limits, &mut |d| p(Phase::Scan, d, jobs.len())) };
        self.stats.scan_ms += ts.elapsed().as_secs_f64() * 1000.0;
        let mut remove: Vec<usize> = Vec::new();
        for (k, out) in outs.into_iter().enumerate() {
            let slot = job_slot[k];
            let job = &jobs[k];
            match out {
                Out::Scanned { hash, size, scan } => {
                    let f = &mut files[slot];
                    f.hash = hash;
                    f.size = size;
                    f.mtime_ns = job.mtime_ns;
                    if scan.notes != 0 {
                        self.notes.push(Note::ScanLimit { root: ri, rel: job.rel.clone(), bits: scan.notes });
                    }
                    f.scan = scan;
                    f.scan.strings.drop_table();
                    self.stats.scanned_files += 1;
                }
                Out::SameHash { hash, size } => {
                    let f = &mut files[slot];
                    f.hash = hash;
                    f.size = size;
                    f.mtime_ns = job.mtime_ns;
                    self.stats.reused_files += 1;
                }
                Out::Binary => {
                    self.notes.push(Note::Binary { root: ri, rel: job.rel.clone() });
                    remove.push(slot);
                }
                Out::TooLarge => {
                    self.notes.push(Note::Walk { root: ri, note: WalkNote::FileTooLarge { rel: job.rel.clone(), size: job.size, cap: self.limits.max_file_bytes } });
                    remove.push(slot);
                }
                Out::Failed => {
                    self.notes.push(Note::ReadFailed { root: ri, rel: job.rel.clone() });
                    remove.push(slot);
                }
            }
        }
        if !remove.is_empty() {
            let mut keep = vec![true; files.len()];
            for s in remove {
                keep[s] = false;
            }
            let mut i = 0;
            files.retain(|_| {
                let k = keep[i];
                i += 1;
                k
            });
        }
        root.files = files;
        for (i, f) in root.files.iter().enumerate() {
            root.by_rel.insert(f.rel.clone(), i as u32);
        }
        let tm = Instant::now();
        p(Phase::Meta, 0, 0);
        if self.opts.use_cargo_metadata {
            if let Some((_, text)) = self.opts.cargo_metadata.iter().find(|(p, _)| root_key(p) == rp) {
                root.cargo_targets = cargo::targets_from_metadata(text, &rp);
            }
        }
        root.build_map();
        root.rebuild_rust(true);
        root.rebuild_go();
        self.stats.meta_ms += tm.elapsed().as_secs_f64() * 1000.0;

        let changed = !jobs.is_empty() || dropped > 0 || (!cache_file.as_os_str().is_empty() && root.cache_bytes == 0);
        if changed && !cache_file.as_os_str().is_empty() {
            p(Phase::Save, 0, 0);
            let tsv = Instant::now();
            self.save_root(&mut root, ri);
            self.stats.save_ms += tsv.elapsed().as_secs_f64() * 1000.0;
        }
        root
    }

    fn save_root(&mut self, root: &mut Root, ri: usize) {
        if root.cache_file.as_os_str().is_empty() {
            return;
        }
        let bytes = encode_root(root, &self.limits);
        match cache::write_atomic(&root.cache_file, &bytes, (std::process::id() as u64) << 32 | now_ns() & 0xffff_ffff) {
            Ok(()) => root.cache_bytes = bytes.len() as u64,
            Err(_) => self.notes.push(Note::CacheWriteFailed { root: ri }),
        }
    }

    /// Writes the caches of all roots now (unsaved buffers are written as stale, so they are read
    /// from disk at the next start).
    pub fn save(&mut self) {
        let mut roots = std::mem::take(&mut self.roots);
        for (ri, r) in roots.iter_mut().enumerate() {
            self.save_root(r, ri);
        }
        self.roots = roots;
        self.refresh_stats();
    }

    pub fn notes(&self) -> &[Note] {
        &self.notes
    }

    pub fn stats(&self) -> Stats {
        self.stats.clone()
    }

    pub fn root_paths(&self) -> Vec<PathBuf> {
        self.roots.iter().map(|r| r.path.clone()).collect()
    }

    pub(crate) fn refresh_stats(&mut self) {
        let mut s = std::mem::take(&mut self.stats);
        s.files = 0;
        s.items = 0;
        s.uses = 0;
        s.lines = 0;
        s.source_bytes = 0;
        s.cache_bytes = 0;
        let mut mem = 0usize;
        for r in &self.roots {
            s.cache_bytes += r.cache_bytes;
            for f in &r.files {
                if f.removed {
                    continue;
                }
                s.files += 1;
                s.items += f.scan.items.len();
                s.uses += f.scan.uses.len();
                s.lines += f.scan.lines as u64;
                s.source_bytes += f.scan.bytes as u64;
                mem += f.rel.capacity() + std::mem::size_of::<FileRec>() + f.scan.items.capacity() * std::mem::size_of::<Item>() + f.scan.uses.capacity() * std::mem::size_of::<UseRec>() + f.scan.strings.heap_bytes() + f.scan.bloom.capacity() * 8 + f.text.as_ref().map_or(0, |t| t.capacity());
            }
            mem += r.by_name.capacity() * (8 + 24 + 8);
            for v in r.by_name.values() {
                mem += v.capacity() * std::mem::size_of::<ItemRef>();
            }
            mem += r.by_rel.capacity() * (24 + 4 + 8);
        }
        s.memory_bytes = mem;
        s.notes = self.notes.len();
        self.stats = s;
    }

    /// The root that holds `path`, and the path below it.
    pub(crate) fn locate(&self, path: &Path) -> Option<(usize, String)> {
        let mut best: Option<(usize, usize)> = None;
        let check = |p: &Path, best: &mut Option<(usize, usize)>| {
            for (i, r) in self.roots.iter().enumerate() {
                if p.starts_with(&r.path) {
                    let l = r.path.as_os_str().len();
                    if best.map(|(_, bl)| l > bl).unwrap_or(true) {
                        *best = Some((i, l));
                    }
                }
            }
        };
        check(path, &mut best);
        let mut owned: Option<PathBuf> = None;
        if best.is_none() {
            owned = std::fs::canonicalize(path).ok();
            if let Some(c) = &owned {
                check(c, &mut best);
            }
        }
        let (i, _) = best?;
        let p = owned.as_deref().unwrap_or(path);
        let rel = p.strip_prefix(&self.roots[i].path).ok()?;
        let s = rel.to_str()?;
        Some((i, s.replace('\\', "/")))
    }

    /// Puts the scan of `path` into the index. `text` is the buffer (not persisted); `None` reads
    /// the file from disk, or removes it when it is gone. Takes well under a millisecond per 1000 lines.
    pub fn update_file(&mut self, path: &Path, text: Option<&str>) {
        let Some(lang) = lang_of_path(path) else {
            self.update_manifest(path);
            return;
        };
        let Some((ri, rel)) = self.locate(path) else { return };
        let (data, mtime, from_disk): (Vec<u8>, u64, bool) = match text {
            Some(t) => (t.as_bytes().to_vec(), 0, false),
            None => match std::fs::read(path) {
                Ok(d) => {
                    let mt = std::fs::metadata(path).map(|m| walk::mtime_ns(&m)).unwrap_or(0);
                    (d, mt, true)
                }
                Err(_) => {
                    self.remove_file(ri, &rel);
                    return;
                }
            },
        };
        if data.len() as u64 > self.limits.max_file_bytes || is_binary(&data) {
            self.remove_file(ri, &rel);
            return;
        }
        let hash = hash64(&data, 0);
        let existing = self.roots[ri].by_rel.get(&rel).copied();
        let rel_for_sig = rel.clone();
        let old_sig = existing.and_then(|fid| {
            let f = &self.roots[ri].files[fid as usize];
            if f.removed {
                None
            } else if lang == Lang::Rust {
                Some(cargo::mod_signature(&f.scan))
            } else {
                Some(gomod::package_signature(&f.scan))
            }
        });
        if let Some(fid) = existing {
            let f = &self.roots[ri].files[fid as usize];
            if from_disk && !f.overlay && f.hash == hash && !f.removed {
                self.roots[ri].files[fid as usize].mtime_ns = mtime;
                return;
            }
        }
        let mut scan = match lang {
            Lang::Rust => self.rust_scanner.scan(&data, &self.limits),
            Lang::Go => self.go_scanner.scan(&data, &self.limits),
        };
        scan.strings.drop_table();
        let size = data.len() as u64;
        // the text of an unsaved buffer stays, within the cap of the root
        let text = if from_disk {
            None
        } else {
            let kept: usize = self.roots[ri].files.iter().enumerate().filter(|(i, _)| Some(*i as u32) != existing).map(|(_, f)| f.text.as_ref().map_or(0, |t| t.len())).sum();
            if kept + data.len() <= crate::limits::MAX_OVERLAY_BYTES {
                Some(data)
            } else {
                self.notes.push(Note::OverlayTextDropped { root: ri, rel: rel.clone() });
                None
            }
        };
        let root = &mut self.roots[ri];
        match existing {
            Some(fid) => {
                if !root.files[fid as usize].removed {
                    root.map_remove(fid);
                }
                let f = &mut root.files[fid as usize];
                f.scan = scan;
                f.hash = hash;
                f.size = size;
                f.mtime_ns = mtime;
                f.overlay = !from_disk;
                f.text = text;
                f.removed = false;
                root.map_add(fid);
            }
            None => {
                let fid = root.files.len() as u32;
                root.files.push(FileRec { rel: rel.clone(), size, mtime_ns: mtime, hash, scan, overlay: !from_disk, text, removed: false });
                root.by_rel.insert(rel, fid);
                root.map_add(fid);
            }
        }
        let new_fid = root.by_rel.get(&rel_for_sig).copied();
        if lang == Lang::Rust {
            let new_sig = new_fid.map(|fid| cargo::mod_signature(&root.files[fid as usize].scan));
            if old_sig.is_none() || old_sig != new_sig {
                root.rebuild_rust(false);
            }
        } else {
            let new_sig = new_fid.map(|fid| gomod::package_signature(&root.files[fid as usize].scan));
            if old_sig.is_none() || old_sig != new_sig {
                root.rebuild_go();
            }
        }
    }

    /// A manifest changed on disk (`Cargo.toml`, `go.mod`, `go.work`): read the metadata again.
    fn update_manifest(&mut self, path: &Path) {
        let kind = match path.file_name().and_then(|n| n.to_str()) {
            Some("Cargo.toml") => FileKind::CargoToml,
            Some("go.mod") => FileKind::GoMod,
            Some("go.work") => FileKind::GoWork,
            _ => return,
        };
        let Some((ri, rel)) = self.locate(path) else { return };
        let root = &mut self.roots[ri];
        let meta = std::fs::metadata(path);
        root.manifests.retain(|m| m.rel != rel);
        if let Ok(m) = meta {
            root.manifests.push(FileEntry { path: path.to_path_buf(), rel, size: m.len(), mtime_ns: walk::mtime_ns(&m), kind });
        }
        root.manifests.sort_by(|a, b| a.rel.cmp(&b.rel));
        match kind {
            FileKind::CargoToml => {
                root.rebuild_rust(true);
                self.link_crates();
            }
            _ => root.rebuild_go(),
        }
    }

    fn remove_file(&mut self, ri: usize, rel: &str) {
        let root = &mut self.roots[ri];
        if let Some(fid) = root.by_rel.get(rel).copied() {
            if !root.files[fid as usize].removed {
                root.map_remove(fid);
                let f = &mut root.files[fid as usize];
                f.removed = true;
                let lang = f.scan.lang;
                f.scan = FileScan::new(lang);
                f.overlay = false;
                f.text = None;
                if lang == Lang::Rust {
                    root.rebuild_rust(false);
                } else {
                    root.rebuild_go();
                }
            }
        }
    }
}

fn encode_root(root: &Root, limits: &Limits) -> Vec<u8> {
    // the unsaved buffers are written as stale records (no items, no hash): the next start reads the disk
    cache::encode_files(&root.path, limits, now_ns(), root.files.iter().filter(|f| !f.removed).map(|f| cache::FileView {
        rel: &f.rel,
        size: if f.overlay { 0 } else { f.size },
        mtime_ns: if f.overlay { 0 } else { f.mtime_ns },
        hash: if f.overlay { 0 } else { f.hash },
        scan: if f.overlay { None } else { Some(&f.scan) },
        lang: f.scan.lang,
    }))
}

#[cfg(test)]
#[path = "index_test.rs"]
mod tests;
