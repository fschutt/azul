//! The identity of the Rust toolchain a compile runs on. `rustc -vV` names a version and a commit, and two compilers can say the
//! same and hold other code: the build of a distribution, a patched standard library, a standard library built with other flags.
//! The key of a compile holds the digest of what the compile runs on, so such a toolchain never reads an entry of another one.
//!
//! What is digested: the compiler program (`bin/rustc`), the compiler and the standard library as shared libraries (the files of
//! `lib/` that start with `librustc`, `libstd-`, `libtest-` or `libLLVM`), and everything of `lib/rustlib/<triple>` for the host and
//! for the target of the compile (the standard library as rlibs, the code generators, the linker files). The digest is of the
//! content and of the names below the sysroot, never of the path of the sysroot or of a time: two machines with the same toolchain
//! have the same digest.
//!
//! A file is read once. The digest of each file is kept in `<cache folder>/toolchains/<sysroot>.tsv` with the size and the
//! modification time of the file it was made from, and a later compile reads a file again only when one of the two changed.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

use azul_crypto::hash::HashRole;

use crate::cache;

/// More files than this in the digest is no toolchain this program knows: the sysroot is something else (a whole `/usr`).
const MOST_FILES: usize = 20_000;
/// More bytes than this is read for no toolchain either.
const MOST_BYTES: u64 = 8 << 30;
/// How deep the folders of `lib/rustlib/<triple>` are followed.
const MOST_DEPTH: usize = 8;
/// The names of the files of `lib/` the digest reads.
const LIBRARY_PREFIXES: [&str; 4] = ["librustc", "libstd-", "libtest-", "libLLVM"];

/// A file of the digest, as the memory of the digests holds it.
struct Known {
    size: u64,
    mtime_ns: u128,
    id: String,
}

/// The digest of the toolchain in `sysroot` for compiles on these triples, an id of this program (`33-` and hex digits). `memory` is
/// the cache folder, where the digests of the files are kept.
pub fn digest(memory: &Path, sysroot: &Path, triples: &[&str]) -> Result<String, String> {
    if sysroot.as_os_str().is_empty() {
        return Err("`rustc --print sysroot` prints no folder".to_string());
    }
    let mut files: BTreeMap<String, PathBuf> = BTreeMap::new();
    for name in ["bin/rustc", "bin/rustc.exe"] {
        if sysroot.join(name).is_file() {
            files.insert(name.to_string(), sysroot.join(name));
        }
    }
    if files.is_empty() {
        return Err(format!("{} holds no bin/rustc", sysroot.display()));
    }
    if let Ok(entries) = fs::read_dir(sysroot.join("lib")) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if LIBRARY_PREFIXES.iter().any(|p| name.starts_with(p)) && entry.path().is_file() {
                files.insert(format!("lib/{name}"), entry.path());
            }
        }
    }
    let mut seen: Vec<&str> = Vec::new();
    for triple in triples {
        // a target that is a file (a custom target) or a name with a separator has no folder here
        if triple.is_empty() || triple.contains(['/', '\\']) || triple.starts_with('.') || seen.contains(triple) {
            continue;
        }
        seen.push(triple);
        let base = format!("lib/rustlib/{triple}");
        walk(&sysroot.join(&base), &base, 0, &mut files)?;
    }
    if files.len() > MOST_FILES {
        return Err(format!("{} holds {} files of a toolchain (at most {MOST_FILES})", sysroot.display(), files.len()));
    }

    let named = cache::id_of(HashRole::Id, &[sysroot.display().to_string().as_bytes()]);
    let path = memory.join("toolchains").join(format!("{}.tsv", named.split_once('-').map_or("sysroot", |(_, hex)| &hex[..hex.len().min(16)])));
    let mut known = read_memory(&path);
    let mut changed = false;
    let mut text = String::from("azci-toolchain 1\n");
    let mut total = 0u64;
    for (name, file) in &files {
        let meta = fs::metadata(file).map_err(|e| format!("{}: {e}", file.display()))?;
        let (size, mtime_ns) = (meta.len(), mtime_of(&meta));
        total = total.saturating_add(size);
        if total > MOST_BYTES {
            return Err(format!("{} holds more than {} bytes of a toolchain", sysroot.display(), MOST_BYTES));
        }
        let id = match known.get(name) {
            Some(k) if k.size == size && k.mtime_ns == mtime_ns => k.id.clone(),
            _ => {
                let id = cache::file_id(HashRole::Content, file).map_err(|e| format!("{}: {e}", file.display()))?;
                known.insert(name.clone(), Known { size, mtime_ns, id: id.clone() });
                changed = true;
                id
            }
        };
        text.push_str(&format!("{name}\t{size}\t{id}\n"));
    }
    if changed {
        // a memory that cannot be written costs a read of the files next time and no more
        let _ = write_memory(&path, &known);
    }
    Ok(cache::id_of(HashRole::Id, &[text.as_bytes()]))
}

/// The files below `dir`, named by `name` and what is under it. A link to a folder is not followed.
fn walk(dir: &Path, name: &str, depth: usize, files: &mut BTreeMap<String, PathBuf>) -> Result<(), String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Ok(());
    };
    for entry in entries.flatten() {
        let child = format!("{name}/{}", entry.file_name().to_string_lossy());
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_dir() {
            if depth < MOST_DEPTH {
                walk(&entry.path(), &child, depth + 1, files)?;
            }
        } else if entry.path().is_file() {
            files.insert(child, entry.path());
            if files.len() > MOST_FILES {
                return Err(format!("{} holds more than {MOST_FILES} files", dir.display()));
            }
        }
    }
    Ok(())
}

fn mtime_of(meta: &fs::Metadata) -> u128 {
    meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos())
}

fn read_memory(path: &Path) -> BTreeMap<String, Known> {
    let mut known = BTreeMap::new();
    let Ok(text) = fs::read_to_string(path) else {
        return known;
    };
    for line in text.lines() {
        let mut parts = line.splitn(4, '\t');
        let (Some(size), Some(mtime), Some(id), Some(name)) = (parts.next(), parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        let (Ok(size), Ok(mtime_ns)) = (size.parse(), mtime.parse()) else { continue };
        if cache::valid_id(id) {
            known.insert(name.to_string(), Known { size, mtime_ns, id: id.to_string() });
        }
    }
    known
}

fn write_memory(path: &Path, known: &BTreeMap<String, Known>) -> std::io::Result<()> {
    let mut text = String::new();
    for (name, k) in known {
        text.push_str(&format!("{}\t{}\t{}\t{name}\n", k.size, k.mtime_ns, k.id));
    }
    let parent = path.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let tmp = parent.join(format!(".{}.{}", std::process::id(), cache::now_s()));
    fs::write(&tmp, text)?;
    fs::rename(&tmp, path)
}

#[cfg(test)]
#[path = "rustc_toolchain_test.rs"]
mod tests;
