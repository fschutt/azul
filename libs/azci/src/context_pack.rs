//! `azci context-pack [<folder>] [--max-bytes N] [--out FILE]`: the text files of a folder as one text, the same bytes for the same
//! files. A model that reads the pack as the start of a request can keep it in its cache, and a cache only hits when the start
//! of the request is byte for byte the same: so the pack has no time of day, no absolute path and no order that depends on the
//! disk. Its sha384 is printed, so that a user who sees a cache miss can see that the pack changed.
//!
//! Nothing is sent anywhere. The command prints how many files, bytes and (as model output) tokens the pack holds, so that the
//! user knows what a later send would be before it happens.
//!
//! What goes in: files below the folder in the order of their paths (as bytes), each as text of at most 256 KiB. What is left
//! out, with a count by reason: names that look like secrets (`.env*`, keys, certificates, `*secret*`), files that are too large
//! or no text, links, `.git`, `target`, `node_modules` and `.azci`, and what would pass the cap of the pack (2 MiB unless
//! `--max-bytes` says another number up to 64 MiB).

use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use crate::{replicate, say};

const FORMAT: &str = "AZCI-CONTEXT-PACK 1";
/// The cap of a pack unless `--max-bytes` says another.
pub const DEFAULT_MAX_BYTES: u64 = 2 << 20;
/// The largest cap that `--max-bytes` may name: a larger number is this one, and the command says so.
pub const LARGEST_MAX_BYTES: u64 = 64 << 20;
/// A file larger than this is left out.
const LARGEST_FILE: u64 = 256 << 10;
/// More files than this below the folder are not looked at.
const MOST_FILES: usize = 50_000;
const DEEPEST: usize = 16;
static SKIPPED_FOLDERS: [&str; 4] = [".git", "target", "node_modules", ".azci"];
static SECRET_SUFFIXES: [&str; 7] = [".pem", ".key", ".p12", ".pfx", ".keystore", ".jks", ".kdbx"];
static SECRET_PREFIXES: [&str; 4] = [".env", "id_rsa", "id_ed25519", "id_ecdsa"];

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Pack {
    pub text: String,
    pub files: usize,
    /// How many files were left out, by the reason.
    pub left_out: BTreeMap<&'static str, usize>,
}

impl Pack {
    pub fn bytes(&self) -> usize {
        self.text.len()
    }

    /// Model output: four bytes to a token. The count of a provider differs.
    pub fn tokens(&self) -> usize {
        self.text.len() / 4
    }

    pub fn sha384(&self) -> Result<String, String> {
        replicate::sha384(|out| out.write_all(self.text.as_bytes()).map_err(|e| e.to_string()))
    }

    pub fn summary(&self) -> Result<String, String> {
        let mut out = format!(
            "context pack: {} files, {} bytes, about {} tokens (model output: four bytes to a token, the count of a provider differs)\n{}\n",
            self.files,
            self.bytes(),
            self.tokens(),
            self.sha384()?
        );
        out.push_str("The same files give the same hash. When two passes of a review show different hashes, the start of their requests differs and the cache of the provider cannot hit.");
        if !self.left_out.is_empty() {
            let reasons: Vec<String> = self.left_out.iter().map(|(why, n)| format!("{n} {why}")).collect();
            out.push_str(&format!("\nleft out: {}", reasons.join(", ")));
        }
        Ok(out)
    }
}

fn looks_secret(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    SECRET_PREFIXES.iter().any(|p| lower.starts_with(p))
        || SECRET_SUFFIXES.iter().any(|s| lower.ends_with(s))
        || lower.contains("secret")
        || lower == "credentials.json"
}

/// The files below the folder: the path as written in the pack (with `/`), and the place on the disk. Links are counted, not
/// followed.
fn files_below(root: &Path, left_out: &mut BTreeMap<&'static str, usize>) -> Vec<(String, PathBuf)> {
    let mut found = Vec::new();
    let mut folders = vec![(root.to_path_buf(), String::new(), 0usize)];
    while let Some((folder, prefix, depth)) = folders.pop() {
        let Ok(entries) = fs::read_dir(&folder) else { continue };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(kind) = entry.file_type() else { continue };
            let shown = if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") };
            if kind.is_symlink() {
                *left_out.entry("links").or_default() += 1;
            } else if kind.is_dir() {
                if depth < DEEPEST && !SKIPPED_FOLDERS.contains(&name.as_str()) {
                    folders.push((entry.path(), shown, depth + 1));
                }
            } else if kind.is_file() {
                if found.len() >= MOST_FILES {
                    *left_out.entry("past the 50000 files that are looked at").or_default() += 1;
                } else {
                    found.push((shown, entry.path()));
                }
            }
        }
    }
    found.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
    found
}

/// The pack of a folder, at most `max_bytes` long (the repo map and the headers count).
pub fn build(root: &Path, max_bytes: u64) -> Result<Pack, String> {
    if !root.is_dir() {
        return Err(format!("{} is no folder", root.display()));
    }
    let mut pack = Pack::default();
    let mut found = files_below(root, &mut pack.left_out);
    let mut kept: Vec<(String, String)> = Vec::new();
    // each file costs its text, a header line and a line of the repo map
    let mut used = (FORMAT.len() + 200) as u64;
    for (name, path) in found.drain(..) {
        let base = name.rsplit('/').next().unwrap_or(&name);
        if looks_secret(base) {
            *pack.left_out.entry("with the name of a secret").or_default() += 1;
            continue;
        }
        let size = fs::metadata(&path).map_or(u64::MAX, |m| m.len());
        if size > LARGEST_FILE {
            *pack.left_out.entry("too large").or_default() += 1;
            continue;
        }
        let Ok(bytes) = fs::read(&path) else {
            *pack.left_out.entry("unreadable").or_default() += 1;
            continue;
        };
        let text = match String::from_utf8(bytes) {
            Ok(text) if !text.contains('\0') => text,
            _ => {
                *pack.left_out.entry("no text").or_default() += 1;
                continue;
            }
        };
        let cost = (text.len() + 2 * name.len() + 80) as u64;
        if used + cost > max_bytes {
            *pack.left_out.entry("over the cap of the pack").or_default() += 1;
            continue;
        }
        used += cost;
        kept.push((name, text));
    }
    pack.files = kept.len();
    let mut text = format!("{FORMAT}\nfiles: {}\n== repo map ==\n", kept.len());
    for (name, body) in &kept {
        text.push_str(&format!("{name} {}\n", body.len()));
    }
    text.push_str("== files ==\n");
    for (name, body) in &kept {
        text.push_str(&format!("=== {name} ({} bytes) ===\n{body}", body.len()));
        if !body.ends_with('\n') {
            text.push('\n');
        }
    }
    pack.text = text;
    Ok(pack)
}

const USAGE: &str = "usage: azci context-pack [<folder>] [--max-bytes N] [--out FILE]";

/// `azci context-pack`
pub fn command(args: &[String]) -> Result<u8, String> {
    let (mut folder, mut max, mut out) = (None::<PathBuf>, DEFAULT_MAX_BYTES, None::<PathBuf>);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--max-bytes" => {
                let wanted: u64 = args.next().ok_or(USAGE)?.parse().map_err(|_| format!("--max-bytes takes a number of bytes\n{USAGE}"))?;
                max = wanted.clamp(1 << 10, LARGEST_MAX_BYTES);
                if max != wanted {
                    eprintln!("AzCI: --max-bytes {wanted} is taken as {max}: a pack is 1 KiB at least and {} MiB at most", LARGEST_MAX_BYTES >> 20);
                }
            }
            "--out" => out = Some(PathBuf::from(args.next().ok_or(USAGE)?)),
            "--help" | "-h" => {
                say(USAGE);
                return Ok(0);
            }
            other if other.starts_with("--") => return Err(format!("unknown option {other}\n{USAGE}")),
            other if folder.is_none() => folder = Some(PathBuf::from(other)),
            _ => return Err(USAGE.to_string()),
        }
    }
    let pack = build(&folder.unwrap_or_else(|| PathBuf::from(".")), max)?;
    if let Some(file) = out {
        // a file that is there stays: a pack is never written over something
        let mut made = fs::OpenOptions::new().write(true).create_new(true).open(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        made.write_all(pack.text.as_bytes()).map_err(|e| format!("{}: {e}", file.display()))?;
    }
    say(&pack.summary()?);
    Ok(0)
}

#[cfg(test)]
#[path = "context_pack_test.rs"]
mod tests;
