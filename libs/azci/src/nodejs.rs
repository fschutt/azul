//! Node 22 for the steps of a node that run the real Node: the pinned archive of nodejs.org, the check of `node --version`, and the folder
//! `node22` of the store that holds the unpacked archive.
//!
//! The row `node22` of `tools.json` pins one archive for linux x86_64: its file name, its address and its SHA-256, as nodejs.org lists
//! them in SHASUMS256.txt. A node whose Node answers `node --version` with the floor (major 22) or a later major is ready as it is. A node
//! whose Node is below the floor, or absent, gets the archive into the folder `node22` of its store: the digest is checked ahead of the
//! unpack, the folders and files get their modes explicitly (0700 and 0600), and the digest of the archive is written last, so that a
//! folder with a digest is a complete one.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use serde_json::Value;

/// The folder of the unpacked archive, below the store.
pub const FOLDER: &str = "node22";
/// The file of that folder that holds the digest of the archive that was unpacked. It is written last.
const DIGEST_FILE: &str = "archive.sha256";
/// The row of `tools.json` that pins the archive.
const ROW: &str = "node22";
/// The only address a pin may have: the downloads of nodejs.org.
const ADDRESS: &str = "https://nodejs.org/dist/";
/// The ending of the archive, which the folder at the top of the archive shares its name with.
const ENDING: &str = ".tar.xz";

/// The pinned archive of Node 22.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pin {
    /// `22.24.0`
    pub version: String,
    /// The lowest major version that is ready as it is: 22.
    pub floor: u32,
    /// `node-v22.24.0-linux-x64.tar.xz`
    pub file: String,
    pub url: String,
    /// 64 lower-case hex digits.
    pub sha256: String,
}

impl Pin {
    /// The folder at the top of the archive: the file name with the ending cut off.
    pub fn top(&self) -> &str {
        self.file.strip_suffix(ENDING).unwrap_or(&self.file)
    }

    /// The `node` program of the folder `node22` of `store`.
    pub fn program(&self, store: &Path) -> PathBuf {
        store.join(FOLDER).join(self.top()).join("bin").join("node")
    }
}

/// The key of the pin for a system: `linux_amd64` for linux x86_64. The owner approved an archive for linux x86_64 alone.
pub fn platform_key(os: &str, arch: &str) -> Option<&'static str> {
    match (os, arch) {
        ("linux", "x86_64") => Some("linux_amd64"),
        _ => None,
    }
}

/// The pin of `key` in the row `node22` of the manifest `tools.json`.
pub fn pin_of(manifest: &str, key: &str) -> Result<Pin, String> {
    let json: Value = serde_json::from_str(manifest).map_err(|e| format!("tools.json: {e}"))?;
    let row = json.get(ROW).ok_or_else(|| format!("tools.json: the row {ROW} is missing"))?;
    let text = |name: &str| -> Result<String, String> {
        row.get(name).and_then(Value::as_str).map(str::to_string).ok_or_else(|| format!("tools.json {ROW}: {name} is missing"))
    };
    let (file, url, sha256) = (text(&format!("{key}_file"))?, text(&format!("{key}_url"))?, text(&format!("{key}_sha256"))?);
    let floor = row
        .get("floor")
        .and_then(Value::as_u64)
        .and_then(|floor| u32::try_from(floor).ok())
        .ok_or_else(|| format!("tools.json {ROW}: floor is missing"))?;
    let plain = !file.is_empty() && file.ends_with(ENDING) && file.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)) && !file.starts_with('.');
    if !plain {
        return Err(format!("tools.json {ROW}: {key}_file is a file name that ends in {ENDING}"));
    }
    if !url.starts_with(ADDRESS) || !url.ends_with(&format!("/{file}")) {
        return Err(format!("tools.json {ROW}: {key}_url is an address of {ADDRESS} that ends in the file name"));
    }
    if sha256.len() != 64 || !sha256.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')) {
        return Err(format!("tools.json {ROW}: {key}_sha256 is 64 lower-case hex digits"));
    }
    Ok(Pin { version: text("version")?, floor, file, url, sha256 })
}

/// The pin for the system this program runs on, from the manifest of the program; the error is the blocker of a system whose
/// archive is unapproved.
pub fn pin_here(manifest: &str) -> Result<Pin, String> {
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    match platform_key(os, arch) {
        Some(key) => pin_of(manifest, key),
        None => Err(format!(
            "Node 22 comes as an archive for linux x86_64 only, and this node is {os} {arch}: a Node of version 22 or later on the path of the node is the way"
        )),
    }
}

/// The numbers of `v22.24.0`, `22.24.0` or `v22.24.0-nightly2026`: major, minor and patch.
pub fn version_of(text: &str) -> Option<[u64; 3]> {
    let word = text.split_whitespace().next()?;
    let core = word.strip_prefix('v').unwrap_or(word).split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let found = [parts.next()?.parse().ok()?, parts.next()?.parse().ok()?, parts.next()?.parse().ok()?];
    parts.next().is_none().then_some(found)
}

/// What `node --version` said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Seen {
    /// The version at the floor or above.
    Ready(String),
    /// A version below the floor.
    Old(String),
    /// An answer other than a version.
    Unclear(String),
}

/// The judgement of the answer of `node --version`.
pub fn judge(answer: &str, floor: u32) -> Seen {
    match version_of(answer) {
        Some([major, ..]) if major >= u64::from(floor) => Seen::Ready(answer.trim().to_string()),
        Some(_) => Seen::Old(answer.trim().to_string()),
        None => Seen::Unclear(answer.trim().chars().take(80).collect()),
    }
}

/// The answer of `node --version` of the program that the path of this node finds, `None` when the program is absent or fails.
pub fn system_answer() -> Option<String> {
    let output = Command::new("node").arg("--version").stdin(std::process::Stdio::null()).output().ok()?;
    output.status.success().then(|| String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// The answer of `--version` of the program at `program`.
pub fn answer_of(program: &Path) -> Option<String> {
    let output = Command::new(program).arg("--version").stdin(std::process::Stdio::null()).output().ok()?;
    output.status.success().then(|| String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// Whether the folder `node22` of `store` holds the unpacked pinned archive: the digest file names the digest of the pin, and the
/// program is a file. The digest file is written last, so that a folder with it is complete.
pub fn own_copy_is_pinned(store: &Path, pin: &Pin) -> bool {
    let digest = fs::read_to_string(store.join(FOLDER).join(DIGEST_FILE)).unwrap_or_default();
    digest.split_whitespace().next() == Some(pin.sha256.as_str()) && pin.program(store).is_file()
}

#[cfg(test)]
#[path = "nodejs_test.rs"]
mod tests;
