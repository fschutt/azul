//! What a `codegen` run reads, and the key of a run.
//!
//! Every file the command reads goes through [`InputLog::read`], the one function of the command that opens a file for reading
//! (`inputs_test.rs` keeps the sources of the command to that rule). The log keeps each file once, by its path relative to the project
//! root, with its size and its SHA-256, and the run writes the list as `inputs.json` next to its outputs.
//!
//! The key of a run is the SHA-256 of one text: the group of the run, the SHA-256 of the `azul-doc` binary (its code and every
//! `include_str!` template are in it), and the path and SHA-256 of every input in the order of the paths. Two runs with the same key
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
const KEY_TEXT_VERSION: &str = "azul-doc-codegen 1";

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

/// The `azul-doc` binary that runs: its file name and the SHA-256 of its bytes. The folder it sits in belongs to the machine, so the
/// record holds the file name only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BinaryId {
    pub name: String,
    pub bytes: u64,
    pub sha256: String,
}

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

    /// The SHA-256 of the running `azul-doc` binary, kept in the log. The bytes are hashed as they stream by and not held.
    ///
    /// # Errors
    ///
    /// The sentence that names the binary and the reason it was not read.
    pub fn fingerprint_binary(&mut self) -> Result<BinaryId> {
        let exe = std::env::current_exe().context("the path of the running binary is unknown")?;
        self.fingerprint_binary_at(&exe)
    }

    /// [`Self::fingerprint_binary`] for the binary at `exe`.
    ///
    /// # Errors
    ///
    /// The sentence that names the binary and the reason it was not read.
    pub fn fingerprint_binary_at(&mut self, exe: &Path) -> Result<BinaryId> {
        let (_, entry) = scan(exe, &self.root, false)?;
        let name = exe.file_name().map_or_else(|| String::from("azul-doc"), |n| n.to_string_lossy().into_owned());
        let id = BinaryId { name, bytes: entry.bytes, sha256: entry.sha256 };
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
        let mut text = format!("{KEY_TEXT_VERSION}\ngroup {group}\nbinary {}\n", binary.sha256);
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

/// The one place that opens a file for reading: size and SHA-256 of `path`, and its bytes when `keep` says so.
fn scan(path: &Path, root: &Path, keep: bool) -> Result<(Option<Vec<u8>>, InputFile)> {
    let mut file = File::open(path).with_context(|| format!("cannot read {}", path.display()))?;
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
