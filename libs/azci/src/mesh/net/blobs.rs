//! Files by hash: the store on this machine, the list of the files of a tree (the manifest), and the transfer.
//!
//! A file is named by `sha384:<hex>`, made with the hash of the content role of azlin-crypto, the name the tool store uses
//! for its files too. A transfer asks for ranges of at most 1 MiB; a file is kept only when ALL its bytes have the hash
//! that was asked for (a bad file is dropped and fetched once more). A peer serves only the hashes it was told to serve:
//! the files of one job, nothing else on its disk.

use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

use azul_crypto::hash::{HashAlg, HashRole, Hasher};
use iroh::endpoint::{Connection, RecvStream, SendStream};
use serde_json::{json, Value};

use super::{
    limits::*,
    util::{hex, plain_relative, s},
    wire::send_json,
};

/// The hashes a peer may be asked for, and where their bytes are. One value for each connection.
pub type Served = Arc<Mutex<HashMap<String, PathBuf>>>;

/// A new, empty list of what is served.
pub fn served() -> Served {
    Arc::new(Mutex::new(HashMap::new()))
}

/// The path of `id` in `served`, if it is served.
fn served_path(served: &Served, id: &str) -> Option<PathBuf> {
    let map = served.lock().ok()?;
    map.get(id).cloned()
}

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

fn id_of_hasher(hasher: Hasher) -> String {
    format!("sha384:{}", hex(&hasher.finalize().bytes))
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
            |_| format!("{:x}", SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos())),
            |bytes| hex(&bytes[..8]),
        );
        self.dir.join(format!("{}.{}.{random}.part", id.replace(':', "-"), std::process::id()))
    }

    /// Takes away the part files that were left alone for `PART_STALE_S` seconds as of `at`: what a cut transfer or a
    /// crash of azci left. How many it took away.
    pub fn sweep_parts(&self, at: SystemTime) -> usize {
        let mut taken = 0;
        let Ok(entries) = fs::read_dir(&self.dir) else { return 0 };
        for entry in entries.flatten() {
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_file() && entry.file_name().to_string_lossy().ends_with(".part") && is_stale(&meta, at) && fs::remove_file(entry.path()).is_ok() {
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
        super::util::read_capped(&self.path(id), max)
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
                if name.ends_with(".part") {
                    if is_stale(&meta, at) && fs::remove_file(entry.path()).is_ok() {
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

/// Whether the part file of `meta` was left alone for `PART_STALE_S` seconds as of `at`.
fn is_stale(meta: &fs::Metadata, at: SystemTime) -> bool {
    let written = meta.modified().unwrap_or(UNIX_EPOCH);
    at.duration_since(written).map_or(false, |age| age.as_secs() >= PART_STALE_S)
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

/// The manifest of the files `names` below `top` and where each hash is on this disk. Links are kept as links.
pub fn build_manifest(top: &Path, names: &[String]) -> Result<(Manifest, HashMap<String, PathBuf>), String> {
    check_role()?;
    if names.len() > MAX_TREE_FILES {
        return Err(format!("the checkout has {} files; the mesh takes at most {MAX_TREE_FILES}", names.len()));
    }
    let mut manifest = Manifest::default();
    let mut paths = HashMap::new();
    let mut total = 0u64;
    for name in names {
        let path = top.join(name);
        let meta = fs::symlink_metadata(&path).map_err(|e| format!("{name}: {e}"))?;
        if meta.file_type().is_symlink() {
            let target = fs::read_link(&path).map_err(|e| format!("{name}: {e}"))?;
            manifest.entries.push(Entry { path: name.clone(), id: String::new(), size: 0, exec: false, link: Some(target.to_string_lossy().to_string()) });
            continue;
        }
        total = total.saturating_add(meta.len());
        if total > MAX_TREE_BYTES {
            return Err(format!("the checkout is over {} GiB; the mesh takes at most that much", MAX_TREE_BYTES >> 30));
        }
        let id = id_of_file(&path)?;
        #[cfg(unix)]
        let exec = {
            use std::os::unix::fs::PermissionsExt;
            meta.permissions().mode() & 0o111 != 0
        };
        #[cfg(not(unix))]
        let exec = false;
        paths.entry(id.clone()).or_insert(path);
        manifest.entries.push(Entry { path: name.clone(), id, size: meta.len(), exec, link: None });
    }
    Ok((manifest, paths))
}

/// Refuses a path that goes through a link (a file written through it would land outside the folder) and takes away a
/// link that sits where a file goes.
fn clear_path(to: &Path, rel: &str) -> Result<(), String> {
    let mut walk = to.to_path_buf();
    let parts: Vec<&str> = rel.split('/').collect();
    for (at, part) in parts.iter().enumerate() {
        walk.push(part);
        if fs::symlink_metadata(&walk).is_ok_and(|meta| meta.file_type().is_symlink()) {
            if at + 1 == parts.len() {
                fs::remove_file(&walk).map_err(|e| format!("{rel}: {e}"))?;
            } else {
                return Err(format!("the path {rel:?} goes through a link; a job's folder does not allow that"));
            }
        }
    }
    Ok(())
}

/// Writes the files of `manifest` into the folder `to`, from the store. A file is a copy, not a link into the store: a
/// job that changes a file must not change the file that other jobs are made from.
pub fn materialize(manifest: &Manifest, store: &BlobStore, to: &Path) -> Result<(), String> {
    for entry in &manifest.entries {
        if !plain_relative(&entry.path) {
            return Err(format!("the path {:?} of the tree is not a plain relative path", entry.path));
        }
        clear_path(to, &entry.path)?;
        let target = to.join(&entry.path);
        let failed = |e: std::io::Error| format!("{}: {e}", entry.path);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(failed)?;
        }
        if let Some(link) = &entry.link {
            #[cfg(unix)]
            std::os::unix::fs::symlink(link, &target).map_err(failed)?;
            #[cfg(not(unix))]
            let _ = link;
            continue;
        }
        fs::copy(store.path(&entry.id), &target).map_err(failed)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = if entry.exec { 0o755 } else { 0o644 };
            fs::set_permissions(&target, fs::Permissions::from_mode(mode)).map_err(failed)?;
        }
        store.touch(&entry.id);
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------
// serving

fn read_range(path: &Path, off: u64, n: u64) -> Result<(u64, Vec<u8>), String> {
    let mut file = fs::File::open(path).map_err(s)?;
    let size = file.metadata().map_err(s)?.len();
    if off >= size || n == 0 {
        return Ok((size, Vec::new()));
    }
    file.seek(SeekFrom::Start(off)).map_err(s)?;
    let mut bytes = Vec::new();
    file.take(n).read_to_end(&mut bytes).map_err(s)?;
    Ok((size, bytes))
}

async fn send_item(send: &mut SendStream, status: u8, size: u64, bytes: &[u8]) -> Result<(), String> {
    let mut head = [0u8; 13];
    head[0] = status;
    head[1..9].copy_from_slice(&size.to_be_bytes());
    head[9..13].copy_from_slice(&(bytes.len() as u32).to_be_bytes());
    send.write_all(&head).await.map_err(s)?;
    if !bytes.is_empty() {
        send.write_all(bytes).await.map_err(s)?;
    }
    Ok(())
}

/// Answers one `get` request (already read from the stream): the ranges, in the order they were asked, each with its
/// status, the size of the whole file and the bytes. A hash that is not in `served` is answered "not served", whatever
/// is on the disk.
pub async fn serve_get(send: &mut SendStream, request: &Value, served: &Served) -> Result<(), String> {
    let items = request.get("items").and_then(Value::as_array).ok_or("a get without items")?;
    if items.len() > MAX_GET_ITEMS {
        return Err(format!("a get of {} ranges; the most is {MAX_GET_ITEMS}", items.len()));
    }
    let mut total = 0u64;
    for item in items {
        let id = item.get("h").and_then(Value::as_str).unwrap_or("");
        let off = item.get("o").and_then(Value::as_u64).unwrap_or(0);
        let n = item.get("n").and_then(Value::as_u64).unwrap_or(0);
        if n > MAX_RANGE {
            return Err(format!("a range of {n} bytes; the most is {MAX_RANGE}"));
        }
        total += n;
        if total > MAX_GET_BYTES {
            return Err(format!("a get of more than {} MiB", MAX_GET_BYTES >> 20));
        }
        let Some(path) = served_path(served, id) else {
            send_item(send, 1, 0, &[]).await?;
            continue;
        };
        match read_range(&path, off, n) {
            Ok((size, bytes)) => send_item(send, 0, size, &bytes).await?,
            Err(_) => send_item(send, 2, 0, &[]).await?,
        }
    }
    send.finish().map_err(s)?;
    let _ = send.stopped().await;
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------
// fetching

/// A file to fetch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Want {
    pub id: String,
    pub size: u64,
}

struct Item {
    id: String,
    off: u64,
    n: u64,
    size: u64,
}

/// The file being written: its bytes so far and their hash so far.
struct Writer {
    id: String,
    size: u64,
    // the file is closed ahead of the removal of its part (Windows keeps an open file from being removed)
    file: fs::File,
    part: Part,
    hasher: Hasher,
    written: u64,
}

async fn read_item(recv: &mut RecvStream) -> Result<(u8, u64, Vec<u8>), String> {
    let mut head = [0u8; 13];
    recv.read_exact(&mut head).await.map_err(s)?;
    let size = u64::from_be_bytes([head[1], head[2], head[3], head[4], head[5], head[6], head[7], head[8]]);
    let n = u32::from_be_bytes([head[9], head[10], head[11], head[12]]) as u64;
    if n > MAX_RANGE {
        return Err(format!("the peer sent a range of {n} bytes; the most is {MAX_RANGE}"));
    }
    let mut bytes = vec![0u8; n as usize];
    if n > 0 {
        recv.read_exact(&mut bytes).await.map_err(s)?;
    }
    Ok((head[0], size, bytes))
}

/// The size of a file that the peer serves, without its bytes.
pub async fn stat(conn: &Connection, id: &str) -> Result<u64, String> {
    let (mut send, mut recv) = conn.open_bi().await.map_err(s)?;
    send_json(&mut send, &json!({"t": "get", "items": [{"h": id, "o": 0, "n": 0}]})).await?;
    let _ = send.finish();
    let (status, size, _) = read_item(&mut recv).await?;
    match status {
        0 => Ok(size),
        1 => Err(format!("the peer does not serve {id}")),
        _ => Err(format!("the peer could not read {id}")),
    }
}

/// Fetches the files that the store lacks, from the peer on `conn`, in order. Each file is kept under its hash after its
/// bytes were checked; a file that does not have its hash is dropped and fetched once more. `progress(done, total)` is
/// told after each file, with the bytes.
pub async fn fetch(
    conn: &Connection,
    store: &BlobStore,
    wants: &[Want],
    progress: &mut (dyn FnMut(u64, u64) + Send),
) -> Result<(), String> {
    check_role()?;
    let mut missing: Vec<Want> = Vec::new();
    let mut seen = HashSet::new();
    for want in wants {
        if !valid_id(&want.id) {
            return Err(format!("{:?} is not the name of a file", want.id));
        }
        if !store.has(&want.id) && seen.insert(want.id.clone()) {
            missing.push(want.clone());
        }
    }
    let total: u64 = missing.iter().map(|w| w.size).sum();
    let mut done = 0u64;
    let mut attempt = 0;
    loop {
        match fetch_once(conn, store, &missing, &mut done, total, progress).await {
            Ok(()) => return Ok(()),
            Err(why) if attempt == 0 && why.contains("does not have its hash") => {
                attempt += 1;
                missing.retain(|w| !store.has(&w.id));
            }
            Err(why) => return Err(why),
        }
    }
}

async fn fetch_once(
    conn: &Connection,
    store: &BlobStore,
    missing: &[Want],
    done: &mut u64,
    total: u64,
    progress: &mut (dyn FnMut(u64, u64) + Send),
) -> Result<(), String> {
    let mut items: Vec<Item> = Vec::new();
    for want in missing {
        if want.size == 0 {
            items.push(Item { id: want.id.clone(), off: 0, n: 0, size: 0 });
            continue;
        }
        let mut off = 0;
        while off < want.size {
            let n = (want.size - off).min(MAX_RANGE);
            items.push(Item { id: want.id.clone(), off, n, size: want.size });
            off += n;
        }
    }
    let mut writer: Option<Writer> = None;
    let mut at = 0;
    while at < items.len() {
        let mut end = at;
        let mut bytes = 0u64;
        while end < items.len() && end - at < MAX_GET_ITEMS && bytes + items[end].n <= MAX_GET_BYTES {
            bytes += items[end].n;
            end += 1;
        }
        let batch = &items[at..end];
        let request: Vec<Value> = batch.iter().map(|i| json!({"h": i.id, "o": i.off, "n": i.n})).collect();
        let (mut send, mut recv) = conn.open_bi().await.map_err(s)?;
        send_json(&mut send, &json!({"t": "get", "items": request})).await?;
        let _ = send.finish();
        for item in batch {
            let (status, size, chunk) = read_item(&mut recv).await?;
            if status != 0 {
                return Err(format!("the peer does not serve {}", item.id));
            }
            if size != item.size {
                return Err(format!("the peer says {} has {size} bytes, the list says {}", item.id, item.size));
            }
            if chunk.len() as u64 != item.n {
                return Err(format!("the peer sent {} bytes of a range of {} bytes of {}", chunk.len(), item.n, item.id));
            }
            if item.off == 0 {
                let part = Part::new(store.part_path(&item.id));
                let file = fs::File::create(part.path()).map_err(|e| format!("{}: {e}", part.path().display()))?;
                writer = Some(Writer { id: item.id.clone(), size: item.size, file, part, hasher: Hasher::for_role(HashRole::Content), written: 0 });
            }
            let Some(w) = writer.as_mut() else {
                return Err(format!("a range of {} arrived before its start", item.id));
            };
            if w.id != item.id || w.written != item.off {
                return Err(format!("a range of {} arrived out of order", item.id));
            }
            w.file.write_all(&chunk).map_err(|e| format!("{}: {e}", w.part.path().display()))?;
            w.hasher.update(&chunk);
            w.written += chunk.len() as u64;
            *done += chunk.len() as u64;
            if w.written == w.size {
                let Some(finished) = writer.take() else { continue };
                let Writer { id, file, mut part, hasher, .. } = finished;
                drop(file);
                if id_of_hasher(hasher) != id {
                    return Err(format!("what arrived of {id} does not have its hash"));
                }
                let target = store.path(&id);
                fs::rename(part.path(), &target).map_err(|e| format!("{}: {e}", target.display()))?;
                part.release();
                progress(*done, total);
            }
        }
        at = end;
    }
    Ok(())
}

#[cfg(test)]
#[path = "blobs_test.rs"]
mod tests;
