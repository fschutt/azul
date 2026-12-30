//! Files by hash: the store on this machine, the list of the files of a tree (the manifest), and the way of the files from one machine to the other.
//!
//! A file is named by `sha384:<hex>`, made with the hash of the content role of azlin-crypto, the name the tool store uses
//! for its files too. A machine gives only the files it was told to give ([`Giving`]): those of one job, nothing else on its disk.
//!
//! The bytes go as `azlin-mesh` sends files, in pieces of 1 MiB that are checked one by one. A tree has thousands of small files, so the small
//! ones travel together: the machine that wants files names their hashes ([`Ask::Files`]), the other one puts the small ones behind each other in a file
//! that carries them ([`Carrier`]), gives a large one by itself, and says which carrier holds what. A file enters the store only when its bytes have
//! the hash that was asked for.

use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use azlin_mesh::{
    files::{self, Finished, Getting, May, Shelf},
    open, Digest, Id,
};
use azul_crypto::hash::{HashAlg, HashRole};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{
    limits::*,
    link::{Link, Question, Talk},
    talk::{Ask, Said},
    util::{hex, plain_relative, s, unhex},
};
use crate::{
    file_worker::Worker,
    step_look::{Digest as Hashed, What as Found},
    step_read::{self, Stands},
    tree_stream::{Row, What},
};

/// Whether `id` is `sha384:` and 96 hex digits.
pub fn valid_id(id: &str) -> bool {
    match id.strip_prefix("sha384:") {
        Some(hex) => hex.len() == 96 && hex.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
        None => false,
    }
}

fn check_role() -> Result<(), String> {
    let alg = HashRole::Content.alg();
    if alg != HashAlg::Sha384 {
        return Err(format!("the content role makes {} digests and the mesh names sha384", alg.name()));
    }
    Ok(())
}

/// The name of the bytes in `bytes`.
pub fn id_of_bytes(bytes: &[u8]) -> Result<String, String> {
    crate::replicate::sha384(|out| out.write_all(bytes).map_err(s))
}

/// The name of a file.
pub fn id_of_file(path: &Path) -> Result<String, String> {
    crate::replicate::sha384_of(path)
}

// ---------------------------------------------------------------------------------------------------------------
// the store

/// The files by hash on this machine.
#[derive(Clone, Debug)]
pub struct BlobStore {
    pub dir: PathBuf,
}

impl BlobStore {
    pub fn open(dir: PathBuf) -> Result<BlobStore, String> {
        fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let store = BlobStore { dir };
        store.sweep_parts(SystemTime::now());
        Ok(store)
    }

    /// A fresh name for a file of `id` that is being written: the process and eight random bytes are in it, so two
    /// writes of one id (two fetches, two threads) have a part each.
    fn part_path(&self, id: &str) -> PathBuf {
        let random = super::pair::nonce().map_or_else(
            |_| format!("{:x}", crate::clock::now_ns()),
            |bytes| hex(&bytes[..8]),
        );
        self.dir.join(format!("{}.{}.{random}.part", id.replace(':', "-"), std::process::id()))
    }

    /// A fresh name for a file that carries others to another machine.
    fn carrier_path(&self) -> PathBuf {
        self.part_path("give").with_extension("carrier")
    }

    /// Takes away the part files that were left alone for `PART_STALE_S` seconds as of `at` (a carrier: for a day): what a cut transfer or a
    /// crash of azci left. How many it took away.
    pub fn sweep_parts(&self, at: SystemTime) -> usize {
        let mut taken = 0;
        let Ok(entries) = fs::read_dir(&self.dir) else { return 0 };
        for entry in entries.flatten() {
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_file() && is_left(&entry.file_name().to_string_lossy(), &meta, at) == Some(true) && fs::remove_file(entry.path()).is_ok() {
                taken += 1;
            }
        }
        taken
    }

    pub fn path(&self, id: &str) -> PathBuf {
        self.dir.join(id.replace(':', "-"))
    }

    pub fn has(&self, id: &str) -> bool {
        valid_id(id) && self.path(id).is_file()
    }

    /// Keeps `bytes` under their name.
    pub fn put(&self, bytes: &[u8]) -> Result<String, String> {
        let id = id_of_bytes(bytes)?;
        let path = self.path(&id);
        if !path.is_file() {
            let mut part = Part::new(self.part_path(&id));
            fs::write(part.path(), bytes).map_err(|e| format!("{}: {e}", part.path().display()))?;
            fs::rename(part.path(), &path).map_err(|e| format!("{}: {e}", path.display()))?;
            part.release();
        }
        Ok(id)
    }

    pub fn read(&self, id: &str, max: usize) -> Result<Vec<u8>, String> {
        crate::fsio::read_capped(&self.path(id), max)
    }

    /// Says that `id` was used now, so that the cleaning keeps it longest.
    pub fn touch(&self, id: &str) {
        if let Ok(file) = fs::OpenOptions::new().write(true).open(self.path(id)) {
            let _ = file.set_modified(SystemTime::now());
        }
    }

    /// The bytes of all the files.
    pub fn usage(&self) -> u64 {
        let mut total = 0;
        if let Ok(entries) = fs::read_dir(&self.dir) {
            for entry in entries.flatten() {
                if let Ok(meta) = entry.metadata() {
                    if meta.is_file() {
                        total += meta.len();
                    }
                }
            }
        }
        total
    }

    /// Deletes the part files that were left alone (all of them), then the oldest files (the files of `keep` stay), until the
    /// store holds at most `limit` bytes. A part file with a recent write is a transfer in flight and stays. What it
    /// freed.
    pub fn trim(&self, limit: u64, keep: &HashSet<String>) -> u64 {
        let mut files: Vec<(SystemTime, u64, PathBuf, String)> = Vec::new();
        let mut total = 0u64;
        let mut freed = 0;
        let at = SystemTime::now();
        if let Ok(entries) = fs::read_dir(&self.dir) {
            for entry in entries.flatten() {
                let Ok(meta) = entry.metadata() else { continue };
                let name = entry.file_name().to_string_lossy().to_string();
                if !meta.is_file() {
                    continue;
                }
                total += meta.len();
                if let Some(left) = is_left(&name, &meta, at) {
                    if left && fs::remove_file(entry.path()).is_ok() {
                        total -= meta.len();
                        freed += meta.len();
                    }
                    continue;
                }
                files.push((meta.modified().unwrap_or(SystemTime::UNIX_EPOCH), meta.len(), entry.path(), name.replacen('-', ":", 1)));
            }
        }
        files.sort_by_key(|f| f.0);
        for (_, size, path, id) in files {
            if total <= limit {
                break;
            }
            if keep.contains(&id) {
                continue;
            }
            if fs::remove_file(&path).is_ok() {
                total -= size;
                freed += size;
            }
        }
        freed
    }
}

/// Whether the file `name` is one that a transfer needs for a while and was left alone as of `at`; `None` for a file of the store.
fn is_left(name: &str, meta: &fs::Metadata, at: SystemTime) -> Option<bool> {
    let most = if name.ends_with(".part") {
        PART_STALE_S
    } else if name.ends_with(".carrier") {
        CARRIER_STALE_S
    } else {
        return None;
    };
    let written = meta.modified().unwrap_or(UNIX_EPOCH);
    Some(at.duration_since(written).map_or(false, |age| age.as_secs() >= most))
}

/// A part file that is taken away when it goes out of scope unless it was released: every way out of a write that fails
/// leaves the store as it was.
struct Part {
    path: Option<PathBuf>,
}

impl Part {
    fn new(path: PathBuf) -> Part {
        Part { path: Some(path) }
    }

    fn path(&self) -> &Path {
        self.path.as_deref().unwrap_or_else(|| Path::new(""))
    }

    /// The file became the file of its name: it stays.
    fn release(&mut self) {
        self.path = None;
    }
}

impl Drop for Part {
    fn drop(&mut self) {
        if let Some(path) = self.path.take() {
            let _ = fs::remove_file(path);
        }
    }
}

/// Room for `need` more bytes in the store: the disk maximum `limit` and the free space of the disk. Cuts the store back
/// first (never the files of `keep`). An error says the numbers.
pub fn make_room(store: &BlobStore, need: u64, limit: u64, keep: &HashSet<String>) -> Result<(), String> {
    let used = store.usage();
    if used.saturating_add(need) > limit {
        store.trim(limit.saturating_sub(need), keep);
    }
    let used = store.usage();
    if used.saturating_add(need) > limit {
        return Err(format!(
            "the files of this job need {} MiB and the store holds {} MiB of files of this job and others; the disk maximum is {} MiB (azci mesh set disk-max)",
            need >> 20,
            used >> 20,
            limit >> 20
        ));
    }
    if let Some(free_kb) = super::super::settings::disk_free_kb(&store.dir) {
        let free = free_kb.saturating_mul(1024);
        if free < need.saturating_add(256 << 20) {
            return Err(format!("the disk has {} MiB free; the files of this job need {} MiB and 256 MiB stay free", free >> 20, need >> 20));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------
// the manifest of a tree

/// One path of a tree: a file with its hash, or a link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub path: String,
    pub id: String,
    pub size: u64,
    pub exec: bool,
    pub link: Option<String>,
}

/// The files of a tree. Its own hash is the root hash of the tree that a job's signature covers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Manifest {
    pub entries: Vec<Entry>,
}

impl Manifest {
    pub fn to_bytes(&self) -> Vec<u8> {
        let files: Vec<Value> = self
            .entries
            .iter()
            .map(|e| match &e.link {
                Some(target) => json!({"p": e.path, "l": target}),
                None => json!({"p": e.path, "h": e.id, "s": e.size, "x": e.exec}),
            })
            .collect();
        serde_json::to_vec(&json!({"v": 1, "files": files})).unwrap_or_default()
    }

    /// Reads a manifest from a peer: every path plain, every hash well formed, the counts and the bytes under their caps.
    pub fn parse(bytes: &[u8]) -> Result<Manifest, String> {
        let value: Value = serde_json::from_slice(bytes).map_err(|e| format!("the list of files is no JSON: {e}"))?;
        if value.get("v").and_then(Value::as_u64) != Some(1) {
            return Err("the list of files is of a version this AzCI does not read".to_string());
        }
        let files = value.get("files").and_then(Value::as_array).ok_or("the list of files has no files")?;
        if files.len() > MAX_TREE_FILES {
            return Err(format!("the tree has {} files; the most is {MAX_TREE_FILES}", files.len()));
        }
        let mut manifest = Manifest::default();
        let mut total = 0u64;
        for file in files {
            let path = file.get("p").and_then(Value::as_str).ok_or("a file of the list has no path")?;
            if !plain_relative(path) {
                return Err(format!("the path {path:?} of the tree is not a plain relative path"));
            }
            if let Some(target) = file.get("l").and_then(Value::as_str) {
                if target.is_empty() || target.len() > MAX_PATH_BYTES || target.starts_with('/') || target.contains('\0') || !crate::safe_tar::link_stays_inside(path, target) {
                    return Err(format!("the link {path:?} points somewhere that a job's folder does not allow"));
                }
                manifest.entries.push(Entry { path: path.to_string(), id: String::new(), size: 0, exec: false, link: Some(target.to_string()) });
                continue;
            }
            let id = file.get("h").and_then(Value::as_str).ok_or("a file of the list has no hash")?;
            if !valid_id(id) {
                return Err(format!("the hash of {path:?} is not a sha384"));
            }
            let size = file.get("s").and_then(Value::as_u64).ok_or("a file of the list has no size")?;
            total = total.saturating_add(size);
            if total > MAX_TREE_BYTES {
                return Err(format!("the tree is over {} GiB", MAX_TREE_BYTES >> 30));
            }
            let exec = file.get("x").and_then(Value::as_bool).unwrap_or(false);
            manifest.entries.push(Entry { path: path.to_string(), id: id.to_string(), size, exec, link: None });
        }
        Ok(manifest)
    }

    /// The files to fetch: each hash once, with its size.
    pub fn wants(&self) -> Vec<Want> {
        let mut seen = HashSet::new();
        let mut wants = Vec::new();
        for entry in &self.entries {
            if entry.link.is_none() && seen.insert(entry.id.clone()) {
                wants.push(Want { id: entry.id.clone(), size: entry.size });
            }
        }
        wants
    }
}

/// The manifest of the files `names` below `top` and where each hash is on this disk. Links are kept as links, and a file behind one is refused.
///
/// A process that the system locks to `top` opens the files and makes the digests ([`Worker::look`]).
pub fn build_manifest(worker: Worker, top: &Path, names: &[String]) -> Result<(Manifest, HashMap<String, PathBuf>), String> {
    check_role()?;
    if names.len() > MAX_TREE_FILES {
        return Err(format!("the checkout has {} files; the mesh takes at most {MAX_TREE_FILES}", names.len()));
    }
    let mut manifest = Manifest::default();
    let mut paths = HashMap::new();
    let mut total = 0u64;
    for (name, found) in names.iter().zip(worker.look(top, names, Hashed::Sha384, MAX_TREE_BYTES)?) {
        let entry = match found {
            Found::File { bytes, mode, digest } => {
                total = total.saturating_add(bytes);
                if total > MAX_TREE_BYTES {
                    return Err(format!("the checkout is over {} GiB; the mesh takes at most that much", MAX_TREE_BYTES >> 30));
                }
                paths.entry(digest.clone()).or_insert_with(|| top.join(name));
                Entry { path: name.clone(), id: digest, size: bytes, exec: mode & 0o111 != 0, link: None }
            }
            Found::Link { target, .. } => Entry { path: name.clone(), id: String::new(), size: 0, exec: false, link: Some(target) },
            Found::Folder => return Err(format!("{name}: a folder is where a file belongs")),
            Found::Other => return Err(step_read::no_file(Path::new(name))),
            Found::Nothing => return Err(format!("{name}: it is not there")),
        };
        manifest.entries.push(entry);
    }
    Ok((manifest, paths))
}

/// Writes the files of `manifest` into the folder `to`, from the store. A file is a copy, not a link into the store: a
/// job that changes a file must not change the file that other jobs are made from.
///
/// The names are those of another machine, so a process that the system locks to `to` writes them ([`Worker::tree`]). It goes through open folders, refuses
/// two names that are one on this disk, and cannot read the store: azci sends it the bytes.
pub fn materialize(worker: Worker, manifest: &Manifest, store: &BlobStore, to: &Path) -> Result<(), String> {
    let mut rows = Vec::with_capacity(manifest.entries.len());
    for entry in &manifest.entries {
        if !plain_relative(&entry.path) {
            return Err(format!("the path {:?} of the tree is not a plain relative path", entry.path));
        }
        let what = match &entry.link {
            Some(target) => What::Link { target: target.clone() },
            None if entry.exec => What::Program { bytes: entry.size },
            None => What::File { bytes: entry.size },
        };
        rows.push(Row { path: entry.path.clone(), what });
    }
    let mut open = |at: usize| match step_read::at(&store.path(&manifest.entries[at].id))? {
        Stands::File(open) => Ok(open),
        Stands::Folder(_) | Stands::Link(_) | Stands::Other(_) | Stands::Nothing => Err("its bytes are not in the store of this machine".to_string()),
    };
    worker.tree(&rows, &mut open, to)?;
    manifest.entries.iter().filter(|entry| entry.link.is_none()).for_each(|entry| store.touch(&entry.id));
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------
// giving

/// A file that carries others, or a large file by itself.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Carrier {
    /// The id of the file for `azlin_mesh::files`, 96 hex digits.
    pub file: String,
    /// The files in it, one behind the other: hash and size.
    pub holds: Vec<(String, u64)>,
}

/// The body of the answer to [`Ask::Files`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Load {
    pub carriers: Vec<Carrier>,
    /// The hashes that the machine does not give on this link, or cannot read.
    pub missing: Vec<String>,
}

/// The files that the machine at the other end of one link may have.
#[derive(Debug)]
pub struct Giving {
    network: String,
    /// Where the carriers are made.
    store: BlobStore,
    shelf: Shelf,
    files: Mutex<HashMap<String, Given>>,
    /// One question for files at a time: what it made is taken away when its asker is done.
    turn: tokio::sync::Mutex<()>,
}

/// A file that is given.
#[derive(Clone, Debug)]
enum Given {
    /// In a folder that only azci writes.
    Kept(PathBuf),
    OfJob(OfJob),
}

/// A file in the folder of a job, as it was when the list for the other machine was made. A program of the job can still run, and put another file or a link
/// in its place, or in the place of a folder above it.
#[derive(Clone, Debug)]
pub struct OfJob {
    pub work: PathBuf,
    /// The path below `work`.
    pub name: String,
    pub bytes: u64,
}

impl OfJob {
    /// Opens it through no link, and only when it has the size of the list: a copy of it takes no more room than the list said.
    fn open(&self) -> Result<step_read::Open, String> {
        let open = step_read::file(&self.work, &self.name)?;
        if open.size == self.bytes { Ok(open) } else { Err(format!("{} has another size now", self.name)) }
    }
}

impl Given {
    /// `None` when no file is there.
    fn size(&self) -> Option<u64> {
        match self {
            Given::Kept(path) => fs::metadata(path).ok().filter(fs::Metadata::is_file).map(|meta| meta.len()),
            // what the list says: a look at the disk could tell the size of another file
            Given::OfJob(file) => Some(file.bytes),
        }
    }

    /// The bytes of a small file. One that is larger now is not read to its end.
    fn read(&self) -> Result<Vec<u8>, String> {
        match self {
            Given::Kept(path) => crate::fsio::read_capped(path, usize::try_from(OWN_CARRIER_BYTES).unwrap_or(usize::MAX)),
            Given::OfJob(file) => {
                let mut bytes = Vec::new();
                file.open()?.bytes().read_to_end(&mut bytes).map_err(|e| e.to_string())?;
                Ok(bytes)
            }
        }
    }
}

/// What was made for one question. The carriers go with it.
struct Loaded {
    giving: Arc<Giving>,
    load: Load,
    shelved: Vec<Digest>,
    made: Vec<PathBuf>,
}

impl Drop for Loaded {
    fn drop(&mut self) {
        self.shelved.iter().for_each(|id| self.giving.shelf.take_off(&self.giving.network, id));
        for path in &self.made {
            // drop: what cannot be removed now is swept after a day
            let _ = fs::remove_file(path);
        }
    }
}

impl Loaded {
    fn shelve(&mut self, path: &Path, holds: Vec<(String, u64)>) -> Result<(), String> {
        let id = self.giving.shelf.put(&self.giving.network, path).map_err(|e| format!("{}: {e}", path.display()))?;
        self.shelved.push(id);
        self.load.carriers.push(Carrier { file: hex(&id), holds });
        Ok(())
    }

    /// A new file in the store of azci that goes away with this one.
    fn carrier(&mut self) -> Result<(PathBuf, fs::File), String> {
        let path = self.giving.store.carrier_path();
        let file = fs::File::create(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        self.made.push(path.clone());
        Ok((path, file))
    }

    /// Gives a copy that only azci can write, when it is the file `id`. The others get a file piece by piece and by its path, so a program of the job could put a
    /// link to a file of the person in its place meanwhile.
    fn shelve_copy(&mut self, from: &OfJob, id: String) -> Result<(), String> {
        let Ok(open) = from.open() else {
            self.load.missing.push(id);
            return Ok(());
        };
        let (path, mut copy) = self.carrier()?;
        let failed = |e: std::io::Error| format!("{}: {e}", path.display());
        let size = std::io::copy(&mut open.bytes(), &mut copy).map_err(failed)?;
        drop(copy);
        if crate::replicate::sha384_of(&path)? == id {
            self.shelve(&path, vec![(id, size)])
        } else {
            self.load.missing.push(id);
            Ok(())
        }
    }

    /// Puts small files behind each other in one.
    fn carry(&mut self, small: Vec<(String, Given)>) -> Result<(), String> {
        let (path, mut carrier) = self.carrier()?;
        let failed = |e: std::io::Error| format!("{}: {e}", path.display());
        let mut holds = Vec::with_capacity(small.len());
        for (id, from) in small {
            // a file that changed since it was looked at does not have its hash any more. Its bytes stay here: they can be those of another file of this machine
            match from.read().and_then(|bytes| Ok((id_of_bytes(&bytes)?, bytes))) {
                Ok((now, bytes)) if now == id => {
                    carrier.write_all(&bytes).map_err(failed)?;
                    holds.push((id, bytes.len() as u64));
                }
                Ok(_) | Err(_) => self.load.missing.push(id),
            }
        }
        drop(carrier);
        self.shelve(&path, holds)
    }
}

/// The hashes in the body of a question, one in each line.
fn asked(body: &[u8]) -> Result<Vec<String>, String> {
    let text = std::str::from_utf8(body).map_err(s)?;
    let ids: Vec<String> = text.lines().map(str::to_string).collect();
    if ids.len() > MAX_FILES_ASKED {
        return Err(format!("a question for {} files; the most is {MAX_FILES_ASKED}", ids.len()));
    }
    match ids.iter().find(|id| !valid_id(id)) {
        Some(bad) => Err(format!("{:?} is not the name of a file", crate::textfmt::one_line(bad, 100))),
        None => Ok(ids),
    }
}

impl Giving {
    /// Nothing is given yet.
    pub fn new(network: &str, to: Id, store: &BlobStore) -> Arc<Giving> {
        let shelf = Shelf::new(Box::new(move |_, from, _| if *from == to { May::Have } else { May::Not }));
        Arc::new(Giving { network: network.to_string(), store: store.clone(), shelf, files: Mutex::new(HashMap::new()), turn: tokio::sync::Mutex::new(()) })
    }

    fn files(&self) -> std::sync::MutexGuard<'_, HashMap<String, Given>> {
        self.files.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Gives the file `path` under its hash `id` from now on.
    pub fn allow(&self, id: String, path: PathBuf) {
        self.files().insert(id, Given::Kept(path));
    }

    /// The same for a file in the folder of a job, where a program of the job may still run.
    pub fn allow_of_job(&self, id: String, file: OfJob) {
        self.files().insert(id, Given::OfJob(file));
    }

    /// Gives these files no more.
    pub fn withdraw(&self, ids: &[String]) {
        let mut files = self.files();
        ids.iter().for_each(|id| drop(files.remove(id)));
    }

    /// The size of each asked file, and the ones that are not given.
    fn sizes(&self, ids: Vec<String>) -> (Vec<(String, u64)>, Vec<String>) {
        let (mut sizes, mut missing) = (Vec::new(), Vec::new());
        for id in ids {
            let path = self.files().get(&id).cloned();
            match path.and_then(|given| given.size()) {
                Some(size) => sizes.push((id, size)),
                None => missing.push(id),
            }
        }
        (sizes, missing)
    }

    fn load(self: &Arc<Self>, ids: Vec<String>) -> Result<Loaded, String> {
        let mut seen = HashSet::new();
        let (sizes, missing) = self.sizes(ids.into_iter().filter(|id| seen.insert(id.clone())).collect());
        let mut loaded = Loaded { giving: Arc::clone(self), load: Load { carriers: Vec::new(), missing }, shelved: Vec::new(), made: Vec::new() };
        let (mut small, mut bytes) = (Vec::new(), 0);
        for (id, size) in sizes {
            let Some(given) = self.files().get(&id).cloned() else {
                loaded.load.missing.push(id);
                continue;
            };
            if size >= OWN_CARRIER_BYTES {
                match given {
                    Given::Kept(path) => loaded.shelve(&path, vec![(id, size)])?,
                    Given::OfJob(file) => loaded.shelve_copy(&file, id)?,
                }
                continue;
            }
            if bytes + size > MAX_CARRIER_BYTES {
                loaded.carry(std::mem::take(&mut small))?;
                bytes = 0;
            }
            bytes += size;
            small.push((id, given));
        }
        if !small.is_empty() {
            loaded.carry(small)?;
        }
        Ok(loaded)
    }

    /// Answers the question `first` about a file and the ones that follow it: [`open::fetch`] puts all its questions on one stream, and closes it when it has
    /// what it wants.
    pub async fn pieces(self: &Arc<Self>, from: Id, talk: &mut Talk, first: Vec<u8>) -> Result<(), String> {
        let mut words = first;
        loop {
            self.piece(from, talk, words).await?;
            words = match talk.question(MAX_CONTROL, Duration::from_secs(FRAME_WAIT_S)).await {
                Ok(Question::Mesh(words)) => words,
                Ok(Question::Ask(..)) => return Err("a question about something else on a stream for a file".to_string()),
                // The other side has what it wanted, or is gone, or was silent for so long; its other streams go on.
                Err(_) => return Ok(()),
            };
        }
    }

    /// Answers one question about a file. `from` is the machine that proved itself on the link.
    async fn piece(self: &Arc<Self>, from: Id, talk: &mut Talk, question: Vec<u8>) -> Result<(), String> {
        let giving = Arc::clone(self);
        // it reads the disk
        let (first, body) = tokio::task::spawn_blocking(move || giving.shelf.answer(&giving.network, &from, &question)).await.map_err(s)?.ok_or("a question that is not about a file")?;
        talk.reply_mesh(first, &body).await.map_err(s)
    }

    /// Answers [`Ask::Sizes`].
    pub async fn say_sizes(self: &Arc<Self>, talk: &mut Talk, body: &[u8]) -> Result<(), String> {
        let (giving, ids) = (Arc::clone(self), asked(body)?);
        let (sizes, missing) = tokio::task::spawn_blocking(move || giving.sizes(ids)).await.map_err(s)?;
        // each file as a carrier of its own without an id: a size is all that was asked for
        let load = Load { carriers: vec![Carrier { file: String::new(), holds: sizes }], missing };
        talk.reply(&Said::Carriers, &serde_json::to_vec(&load).map_err(s)?).await.map_err(s)
    }

    /// Answers [`Ask::Files`], and keeps what it made until the other side is done with it.
    pub async fn give(self: &Arc<Self>, talk: &mut Talk, body: &[u8]) -> Result<(), String> {
        let ids = asked(body)?;
        let _turn = self.turn.lock().await;
        let giving = Arc::clone(self);
        let loaded = tokio::task::spawn_blocking(move || giving.load(ids)).await.map_err(s)??;
        talk.reply(&Said::Carriers, &serde_json::to_vec(&loaded.load).map_err(s)?).await.map_err(s)?;
        talk.until_closed(Duration::from_secs(MAX_JOB_S)).await;
        Ok(())
    }
}

/// Answers the questions of the machine at the other end for the files of `giving` and for nothing else, until the task is dropped or the link ends.
pub async fn give_on(link: Link, giving: Arc<Giving>) {
    let from = *link.peer();
    while let Ok(mut talk) = link.next().await {
        let giving = Arc::clone(&giving);
        tokio::spawn(async move {
            // a question that breaks off has nobody who waits for the answer
            let Ok(question) = talk.question(MAX_CONTROL, Duration::from_secs(60)).await else { return };
            let answered = match question {
                Question::Mesh(words) => giving.pieces(from, &mut talk, words).await,
                Question::Ask(Ask::Files, body) => giving.give(&mut talk, &body).await,
                Question::Ask(Ask::Sizes, body) => giving.say_sizes(&mut talk, &body).await,
                Question::Ask(..) => Err("this machine answers questions about the files of its job here, and no others".to_string()),
            };
            if let Err(why) = answered {
                // drop: a machine that is gone does not read why either
                let _ = talk.reply(&Said::Refused { why }, &[]).await;
            }
            talk.read_by_the_other(Duration::from_secs(10)).await;
        });
    }
}

// ---------------------------------------------------------------------------------------------------------------
// fetching

/// A file to fetch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Want {
    pub id: String,
    pub size: u64,
}

/// A file that did not come.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotHere {
    pub id: String,
    pub why: String,
}

/// What came of the files that were asked for: the ones that are not named here are in the store.
#[must_use]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Fetched {
    pub not_here: Vec<NotHere>,
}

impl Fetched {
    /// An error when a file is missing: for files of which none can be left out.
    pub fn all(self) -> Result<(), String> {
        match self.not_here.as_slice() {
            [] => Ok(()),
            [one] => Err(format!("{} did not come: {}", one.id, one.why)),
            [one, rest @ ..] => Err(format!("{} files did not come: {}: {}", rest.len() + 1, one.id, one.why)),
        }
    }
}

/// The most bytes of the answer that says where the files are: a hash, its size and some signs for each.
const MOST_LOAD: usize = MAX_FILES_ASKED * 256;
/// How long the other machine may take to put the files of one question together.
const LOAD_TIME: Duration = Duration::from_secs(900);

/// The time for the bytes of a file on a slow line, at least two minutes.
fn time_for(bytes: u64) -> Duration {
    Duration::from_secs((120 + bytes / (64 << 10)).min(MAX_JOB_S))
}

fn load_of(said: &Said, body: &[u8]) -> Result<Load, String> {
    match said {
        Said::Carriers => serde_json::from_slice(body).map_err(|e| format!("the list of the files that come: {e}")),
        other => Err(other.instead_of("files")),
    }
}

/// The sizes of files that the machine at the other end gives. One that it does not give is an error.
pub async fn sizes(link: &Link, ids: &[String]) -> Result<Vec<Want>, String> {
    let mut wants = Vec::new();
    for ids in ids.chunks(MAX_FILES_ASKED) {
        let (said, body) = link.ask(&Ask::Sizes, ids.join("\n").as_bytes(), MOST_LOAD, Duration::from_secs(FRAME_WAIT_S)).await?;
        let load = load_of(&said, &body)?;
        if let Some(id) = load.missing.first() {
            return Err(format!("the other machine does not give {id}"));
        }
        let told: HashMap<String, u64> = load.carriers.into_iter().flat_map(|carrier| carrier.holds).collect();
        for id in ids {
            wants.push(Want { id: id.clone(), size: *told.get(id).ok_or_else(|| format!("the other machine does not say how large {id} is"))? });
        }
    }
    Ok(wants)
}

/// Fetches the files that the store lacks from the machine at the other end. `progress(done, total)` is told the bytes after each carrier.
///
/// # Errors
///
/// The link broke, or the other machine or the disk of this one failed. What came until then is in the store.
pub async fn fetch(link: &Link, store: &BlobStore, wants: &[Want], progress: &mut (dyn FnMut(u64, u64) + Send)) -> Result<Fetched, String> {
    check_role()?;
    let mut lacking: Vec<&Want> = Vec::new();
    let mut seen = HashSet::new();
    for want in wants {
        if !valid_id(&want.id) {
            return Err(format!("{:?} is not the name of a file", want.id));
        }
        if !store.has(&want.id) && seen.insert(want.id.as_str()) {
            lacking.push(want);
        }
    }
    let total: u64 = lacking.iter().map(|want| want.size).sum();
    let (mut done, mut fetched, mut rest) = (0, Fetched::default(), lacking.as_slice());
    while !rest.is_empty() {
        // the other machine makes a copy of the small ones, so it is not asked for all of a large tree at once
        let mut bytes = 0;
        let count = rest.iter().take(MAX_FILES_ASKED).take_while(|want| {
            bytes += want.size;
            bytes <= MAX_ASKED_BYTES
        });
        let (now, later) = rest.split_at(count.count().max(1));
        rest = later;
        fetch_some(link, store, now, &mut fetched, &mut |came| {
            done += came;
            progress(done, total);
        })
        .await?;
    }
    Ok(fetched)
}

async fn fetch_some(link: &Link, store: &BlobStore, wants: &[&Want], fetched: &mut Fetched, came: &mut (dyn FnMut(u64) + Send)) -> Result<(), String> {
    let ids: Vec<&str> = wants.iter().map(|want| want.id.as_str()).collect();
    // the other machine keeps the carriers for as long as this stream is open
    let mut talk = link.talk().await?;
    talk.put(&Ask::Files, ids.join("\n").as_bytes()).await?;
    let (said, body) = talk.whole(MOST_LOAD, LOAD_TIME).await?;
    let load = load_of(&said, &body)?;
    let mut open: HashMap<&str, u64> = wants.iter().map(|want| (want.id.as_str(), want.size)).collect();
    for id in &load.missing {
        if open.remove(id.as_str()).is_some() {
            fetched.not_here.push(NotHere { id: id.clone(), why: "the other machine does not give it".to_string() });
        }
    }
    for carrier in &load.carriers {
        for (id, size) in &carrier.holds {
            match open.remove(id.as_str()) {
                Some(wanted) if wanted == *size => {}
                Some(wanted) => return Err(format!("the other machine says {id} has {size} bytes, the list says {wanted}")),
                None => return Err(format!("the other machine sends {id}, which was not asked for or comes twice")),
            }
        }
    }
    fetched.not_here.extend(open.into_keys().map(|id| NotHere { id: id.to_string(), why: "the other machine says nothing about it".to_string() }));
    for carrier in load.carriers {
        let bytes = carrier.holds.iter().map(|(_, size)| size).sum();
        fetched.not_here.extend(fetch_carrier(link, store, carrier, bytes).await?);
        came(bytes);
    }
    Ok(())
}

/// Fetches one carrier over a few streams at once and puts the files in it into the store. The ones that do not have their hash.
async fn fetch_carrier(link: &Link, store: &BlobStore, carrier: Carrier, bytes: u64) -> Result<Vec<NotHere>, String> {
    let file: Digest = unhex(&carrier.file, 48)?.try_into().map_err(|_| "a file without an id".to_string())?;
    let answer = link.ask_mesh(&files::ask_sheet(&file), files::MOST_SHEET, Duration::from_secs(FRAME_WAIT_S)).await.map_err(s)?;
    let sheet = files::sheet_in(&file, &answer).map_err(|why| format!("what a file of the other machine consists of: {why}"))?;
    if sheet.size() != bytes {
        return Err(format!("the other machine gives a file of {} bytes for files of {bytes} bytes", sheet.size()));
    }
    let to = store.part_path("carrier");
    // a file that is not split and not renamed goes when this ends
    let whole = Part::new(to.clone());
    let own = *link.own();
    let getting = tokio::task::spawn_blocking(move || Getting::new(sheet, &to, &own)).await.map_err(s)?.map_err(|e| format!("a file of the other machine: {e}"))?;
    let getting = Arc::new(getting);
    let until = Instant::now() + time_for(bytes);
    let streams = usize::try_from(bytes.div_ceil(files::PIECE as u64)).unwrap_or(MAX_FETCHES).clamp(1, MAX_FETCHES);
    let mut fetching = tokio::task::JoinSet::new();
    for _ in 0..streams {
        let (mut talk, getting) = (link.talk().await?, Arc::clone(&getting));
        fetching.spawn(async move { open::fetch(talk.open(), &getting, until).await });
    }
    let mut trouble = None;
    while let Some(ended) = fetching.join_next().await {
        if let Err(why) = ended.map_err(s).and_then(|fetched| fetched.map_err(s)) {
            trouble.get_or_insert(why);
        }
    }
    let store = store.clone();
    tokio::task::spawn_blocking(move || {
        if !getting.is_whole() {
            getting.drop_part().map_err(|e| format!("what came of a file: {e}"))?;
            return Err(trouble.unwrap_or_else(|| "the file did not come whole".to_string()));
        }
        // the store is a cache: a file that is gone after a power cut is fetched again
        let (Finished::Safe | Finished::NotSafe(..)) = getting.finish().map_err(|e| format!("a file of the other machine: {e}"))?;
        store.take_carrier(whole, &carrier.holds)
    })
    .await
    .map_err(s)?
}

impl BlobStore {
    /// Puts the files of a carrier into the store, each under its hash. The ones that do not have it are named and dropped.
    fn take_carrier(&self, mut whole: Part, holds: &[(String, u64)]) -> Result<Vec<NotHere>, String> {
        let mut not_here = Vec::new();
        let wrong = |id: &str| NotHere { id: id.to_string(), why: "what arrived does not have its hash: the file was changed there".to_string() };
        if let [(id, _)] = holds {
            if id_of_file(whole.path())? == *id {
                let target = self.path(id);
                fs::rename(whole.path(), &target).map_err(|e| format!("{}: {e}", target.display()))?;
                whole.release();
            } else {
                not_here.push(wrong(id));
            }
            return Ok(not_here);
        }
        let failed = |e: std::io::Error| format!("{}: {e}", self.dir.display());
        let mut from = fs::File::open(whole.path()).map_err(failed)?;
        for (id, size) in holds {
            let mut bytes = Vec::new();
            // the size of each is the one of the list, and all of them together are the size of the carrier
            let size = usize::try_from(*size).ok().filter(|_| *size <= MAX_CARRIER_BYTES).ok_or("a file in a carrier that is larger than a carrier")?;
            Read::by_ref(&mut from).take(size as u64).read_to_end(&mut bytes).map_err(failed)?;
            if bytes.len() == size && id_of_bytes(&bytes)? == *id {
                self.put(&bytes)?;
            } else {
                not_here.push(wrong(id));
            }
        }
        Ok(not_here)
    }
}

#[cfg(test)]
#[path = "blobs_test.rs"]
mod tests;
