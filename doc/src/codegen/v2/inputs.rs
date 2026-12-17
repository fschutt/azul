//! What a `codegen` run reads, and the key of a run.
//!
//! Every file the command reads goes through [`InputLog::read`], the one function of the command that opens a file for reading
//! (`inputs_test.rs` keeps the sources of the command to that rule). The log keeps each file once, by its path relative to the project
//! root, with its size and its SHA-256, and the run writes the list as `inputs.json` next to its outputs.
//!
//! The key of a run is the SHA-256 of one text: the group of the run, the hash of the `azul-doc` binary (its code and every
//! `include_str!` template are in it; see [`BinaryId`]), and the path and SHA-256 of every input in the order of the paths. Two runs with the same key
//! write the same files. The key is stored in `.key` when the run is finished, and a later run that computes the same key and finds
//! its outputs finishes at once.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use azul_crypto::hash::{HashAlg, Hasher};
use serde::{Deserialize, Serialize};

/// The list of the inputs of a run, next to the outputs.
pub const INPUTS_FILE: &str = "inputs.json";
/// The key of the run that wrote the outputs; written last, so a run that stopped half way leaves no key.
pub const KEY_FILE: &str = ".key";
/// The version line of the key text: a change to what the key covers changes this line, and every earlier key stops matching.
const KEY_TEXT_VERSION: &str = "azul-doc-codegen 2";

/// One file the run read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputFile {
    /// The path relative to the project root, with `/` between the parts (the absolute path when the file is outside the root).
    pub path: String,
    /// The size in bytes.
    pub bytes: u64,
    /// The SHA-256 as 64 lower-case hex digits.
    pub sha256: String,
}

/// The `azul-doc` binary that runs: its file name, its size and its hash. The folder it sits in belongs to the machine, so the record
/// holds the file name only.
///
/// The hash is the SHA-256 of a small header (the size of a part and the size of the file) followed by the SHA-256 digest of every part
/// of [`BINARY_PART_BYTES`] bytes of the file, in the order of the parts. The parts are hashed on as many threads as the run has jobs,
/// so a binary of 370 MB is hashed in a fraction of the time that one stream of SHA-256 takes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BinaryId {
    pub name: String,
    pub bytes: u64,
    pub sha256_of_parts: String,
}

/// The size of the parts a binary is hashed in.
pub const BINARY_PART_BYTES: usize = 4 << 20;

/// The files a run reads, recorded as they are read.
#[derive(Debug)]
pub struct InputLog {
    root: PathBuf,
    files: BTreeMap<String, InputFile>,
    binary: Option<BinaryId>,
}

impl InputLog {
    /// An empty log for a run in the project at `root`.
    #[must_use]
    pub fn new(root: &Path) -> Self {
        Self { root: root.to_path_buf(), files: BTreeMap::new(), binary: None }
    }

    /// The bytes of the file at `path`, which are now in the list of inputs. Reading a file again gives the bytes again and lists it
    /// once; a file whose content changed between the two reads is an error, because the key would name one of two inputs.
    ///
    /// This is the one function of the command that opens a file for reading.
    ///
    /// # Errors
    ///
    /// The sentence that names the file and the reason it was not read, or the file that changed while the run was reading it.
    pub fn read(&mut self, path: &Path) -> Result<Vec<u8>> {
        let (bytes, entry) = scan(path, &self.root, true)?;
        match self.files.get(&entry.path) {
            Some(known) if known != &entry => {
                anyhow::bail!("{} changed while the run was reading it", path.display())
            }
            _ => {}
        }
        self.files.insert(entry.path.clone(), entry);
        Ok(bytes.unwrap_or_default())
    }

    /// [`Self::read`] as text.
    ///
    /// # Errors
    ///
    /// As [`Self::read`], and a file that is not UTF-8.
    pub fn read_text(&mut self, path: &Path) -> Result<String> {
        let bytes = self.read(path)?;
        String::from_utf8(bytes).with_context(|| format!("{} is not UTF-8 text", path.display()))
    }

    /// The hash of the running `azul-doc` binary, kept in the log. The bytes are hashed as they stream by and not held.
    ///
    /// # Errors
    ///
    /// The sentence that names the binary and the reason it was not read.
    pub fn fingerprint_binary(&mut self) -> Result<BinaryId> {
        let exe = std::env::current_exe().context("the path of the running binary is unknown")?;
        self.fingerprint_binary_at(&exe)
    }

    /// [`Self::fingerprint_binary`] for the binary at `exe`, hashed on one thread per core.
    ///
    /// # Errors
    ///
    /// The sentence that names the binary and the reason it was not read.
    pub fn fingerprint_binary_at(&mut self, exe: &Path) -> Result<BinaryId> {
        self.fingerprint_binary_with(exe, std::thread::available_parallelism().map_or(1, usize::from))
    }

    /// [`Self::fingerprint_binary`] for the binary at `exe`, hashed on `threads` threads (1 to 64). The hash is the same for every number.
    ///
    /// # Errors
    ///
    /// The sentence that names the binary and the reason it was not read.
    pub fn fingerprint_binary_with(&mut self, exe: &Path, threads: usize) -> Result<BinaryId> {
        let (bytes, sha256_of_parts) = scan_in_parts(exe, threads)?;
        let name = exe.file_name().map_or_else(|| String::from("azul-doc"), |n| n.to_string_lossy().into_owned());
        let id = BinaryId { name, bytes, sha256_of_parts };
        self.binary = Some(id.clone());
        Ok(id)
    }

    /// Takes `id` as the binary of the run, for a caller that has hashed it before.
    pub fn use_binary(&mut self, id: BinaryId) {
        self.binary = Some(id);
    }

    /// The files read so far, in the order of their paths.
    #[must_use]
    pub fn files(&self) -> Vec<InputFile> {
        self.files.values().cloned().collect()
    }

    /// The binary, when [`Self::fingerprint_binary`] ran.
    #[must_use]
    pub fn binary(&self) -> Option<&BinaryId> {
        self.binary.as_ref()
    }

    /// The key of a run of `group` (`all` or `rust`): SHA-256 over the text of [`Self::key_text`], as 64 hex digits.
    ///
    /// # Errors
    ///
    /// The run has not fingerprinted its binary.
    pub fn key(&self, group: &str) -> Result<String> {
        let text = self.key_text(group)?;
        Ok(sha256_hex(text.as_bytes()))
    }

    /// The text the key is the hash of: a version line, the group, the binary and one line per input, sorted by path.
    ///
    /// # Errors
    ///
    /// The run has not fingerprinted its binary.
    pub fn key_text(&self, group: &str) -> Result<String> {
        let binary = self.binary.as_ref().context("the key needs the hash of the azul-doc binary")?;
        let mut text = format!("{KEY_TEXT_VERSION}\ngroup {group}\nbinary {}\n", binary.sha256_of_parts);
        for file in self.files.values() {
            text.push_str(&format!("input {} {}\n", file.path, file.sha256));
        }
        Ok(text)
    }

    /// The text of `inputs.json`: the key, the binary and every input with its size and hash.
    ///
    /// # Errors
    ///
    /// The run has not fingerprinted its binary.
    pub fn inputs_json(&self, group: &str) -> Result<String> {
        #[derive(Serialize)]
        struct Document<'a> {
            format: u32,
            command: String,
            key: String,
            binary: &'a BinaryId,
            inputs: Vec<InputFile>,
        }
        let binary = self.binary.as_ref().context("the list needs the hash of the azul-doc binary")?;
        let document = Document {
            format: 1,
            command: format!("codegen {group}"),
            key: self.key(group)?,
            binary,
            inputs: self.files(),
        };
        let mut text = serde_json::to_string_pretty(&document)?;
        text.push('\n');
        Ok(text)
    }
}

/// The one place that opens a file for reading; the scan of an input and the scan of the binary in parts both come here.
fn open_for_reading(path: &Path) -> Result<File> {
    File::open(path).with_context(|| format!("cannot read {}", path.display()))
}

/// The one place that opens a file for reading: size and SHA-256 of `path`, and its bytes when `keep` says so.
fn scan(path: &Path, root: &Path, keep: bool) -> Result<(Option<Vec<u8>>, InputFile)> {
    let mut file = open_for_reading(path)?;
    let mut hasher = Hasher::new(HashAlg::Sha256);
    let mut kept = Vec::new();
    let mut chunk = vec![0u8; 1 << 20];
    let mut bytes = 0u64;
    loop {
        let n = file.read(&mut chunk).with_context(|| format!("cannot read {}", path.display()))?;
        if n == 0 {
            break;
        }
        hasher.update(&chunk[..n]);
        if keep {
            kept.extend_from_slice(&chunk[..n]);
        }
        bytes += n as u64;
    }
    let entry = InputFile { path: relative(path, root), bytes, sha256: hex(&hasher.finalize().bytes) };
    Ok((keep.then_some(kept), entry))
}

/// The size of the file at `path` and the hash of it that [`BinaryId`] describes, with the parts hashed on `threads` threads.
fn scan_in_parts(path: &Path, threads: usize) -> Result<(u64, String)> {
    use std::sync::{mpsc, Mutex};
    let mut file = open_for_reading(path)?;
    let threads = threads.clamp(1, 64);
    let mut bytes = 0u64;
    let mut digests: Vec<(usize, Vec<u8>)> = Vec::new();
    let (job_tx, job_rx) = mpsc::sync_channel::<(usize, Vec<u8>)>(threads);
    let job_rx = Mutex::new(job_rx);
    let (done_tx, done_rx) = mpsc::channel::<(usize, Vec<u8>)>();
    let read: Result<()> = std::thread::scope(|scope| {
        for _ in 0..threads {
            let done_tx = done_tx.clone();
            let job_rx = &job_rx;
            scope.spawn(move || loop {
                let job = match job_rx.lock() {
                    Ok(receiver) => receiver.recv().ok(),
                    Err(_) => None,
                };
                let Some((index, part)) = job else { break };
                let mut hasher = Hasher::new(HashAlg::Sha256);
                hasher.update(&part);
                if done_tx.send((index, hasher.finalize().bytes)).is_err() {
                    break;
                }
            });
        }
        drop(done_tx);
        let mut index = 0usize;
        loop {
            let mut part = Vec::with_capacity(BINARY_PART_BYTES);
            let n = (&mut file)
                .take(BINARY_PART_BYTES as u64)
                .read_to_end(&mut part)
                .with_context(|| format!("cannot read {}", path.display()))?;
            if n == 0 {
                break;
            }
            bytes += n as u64;
            if job_tx.send((index, part)).is_err() {
                break;
            }
            index += 1;
            if n < BINARY_PART_BYTES {
                break;
            }
        }
        drop(job_tx);
        digests = done_rx.iter().collect();
        Ok(())
    });
    read?;
    digests.sort_unstable_by_key(|(index, _)| *index);
    let mut whole = Hasher::new(HashAlg::Sha256);
    whole.update(&(BINARY_PART_BYTES as u64).to_le_bytes());
    whole.update(&bytes.to_le_bytes());
    for (_, digest) in &digests {
        whole.update(digest);
    }
    Ok((bytes, hex(&whole.finalize().bytes)))
}

/// `path` below `root` with `/` between the parts, or `path` as it is when it is outside the root.
fn relative(path: &Path, root: &Path) -> String {
    match path.strip_prefix(root) {
        Ok(below) => below.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/"),
        Err(_) => path.to_string_lossy().replace('\\', "/"),
    }
}

/// The SHA-256 of `data` as 64 lower-case hex digits.
#[must_use]
pub fn sha256_hex(data: &[u8]) -> String {
    let mut hasher = Hasher::new(HashAlg::Sha256);
    hasher.update(data);
    hex(&hasher.finalize().bytes)
}

/// Lower-case hex of `bytes`.
#[must_use]
pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::with_capacity(bytes.len() * 2), |mut text, b| {
        let _ = write!(text, "{b:02x}");
        text
    })
}

#[cfg(test)]
#[path = "inputs_test.rs"]
mod tests;
