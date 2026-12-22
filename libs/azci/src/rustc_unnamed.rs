//! What a compile reads without naming it to rustc, for the key of the compile cache.
//!
//! `--emit=dep-info` lists the sources and what `include_str!` takes. Three things are not in it:
//! - what a procedural macro reads by itself. Cargo compiles the crate again when its build script named the file (`rerun-if-changed`), or, when
//!   the script names nothing, when any file of the package changed. A key without those files would give back the crate as it was;
//! - the variables that the build script named (`rerun-if-env-changed`);
//! - a static library that a source links with `#[link(kind = "static")]`: rustc puts it into the crate, and no argument says so.
//!
//! So the key of a crate gets the files and variables that its build script named. A crate of the checkout (not one of the registry, whose files
//! never change) that uses a macro or has a build script gets every file of its package. A crate that links a static library in its source is
//! compiled and never kept.

use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};

use super::{absolute, file_digest, secret_name, Item, Mapper};

/// The most files and bytes of a package that are read for a key.
const MOST_FILES: usize = 20_000;
const MOST_BYTES: u64 = 256 << 20;
/// The most of the output of a build script that is read.
const MOST_OUTPUT_BYTES: u64 = 8 << 20;
/// Folders of a package that hold what a build made, or the history.
static NOT_SOURCES: [&str; 3] = ["target", ".git", "node_modules"];
/// What a C compiler leaves in the folder of a build script: only a linker reads it, and it holds the paths of the machine.
static FOR_THE_LINKER: [&str; 7] = ["a", "o", "lib", "obj", "so", "d", "dylib"];

/// The variables of the compile, the arguments, and where the paths of this machine are.
pub(super) struct Asked<'a> {
    pub env: &'a [(String, String)],
    pub items: &'a [Item],
    pub root: &'a str,
    pub cargo_home: &'a str,
    pub mapper: &'a Mapper,
    /// The files that rustc named.
    pub sources: &'a [PathBuf],
}

impl Asked<'_> {
    fn value(&self, name: &str) -> Option<&str> {
        self.env.iter().find(|(there, _)| there == name).map(|(_, value)| value.as_str()).filter(|value| !value.is_empty())
    }
}

/// The lines for the key, or why the compile is not kept.
pub(super) fn text(asked: &Asked<'_>) -> Result<String, String> {
    let mut lines = links(asked)?;
    let package = asked.value("CARGO_MANIFEST_DIR").map(PathBuf::from);
    let from_registry = |path: &Path| !asked.cargo_home.is_empty() && path.starts_with(asked.cargo_home);
    let out = asked.value("OUT_DIR").map(PathBuf::from);
    if let Some(out) = &out {
        let output = output_of(out).ok_or("the output of its build script is not where cargo puts it")?;
        lines.extend(named(asked, &output, package.as_deref(), &from_registry)?);
    }
    let of_the_checkout = package.filter(|package| !from_registry(package));
    if let Some(package) = of_the_checkout.filter(|_| out.is_some() || uses_a_macro(asked.items)) {
        lines.extend(folder("package", &package, &package, &NOT_SOURCES, &[])?);
        if let Some(out) = &out {
            lines.extend(folder("made", out, out, &[], &FOR_THE_LINKER)?);
        }
    }
    lines.sort();
    lines.dedup();
    Ok(lines.concat())
}

/// Whether one of the crates it takes is a procedural macro: a library that the compiler loads.
fn uses_a_macro(items: &[Item]) -> bool {
    items.iter().filter(|item| item.flag == "--extern").filter_map(|item| item.value.as_deref()).any(|value| {
        let path = value.split_once('=').map_or(value, |(_, path)| path);
        Path::new(path).extension().is_some_and(|kind| kind == "so" || kind == "dylib" || kind == "dll")
    })
}

/// The file with what the build script printed, beside its folder `out`: `run/stdout` for the cargo of today, `output` for an earlier one.
fn output_of(out: &Path) -> Option<PathBuf> {
    let beside = out.parent()?;
    ["run/stdout", "output"].iter().map(|name| beside.join(name)).find(|file| file.is_file())
}

/// The lines for what the build script named.
fn named(asked: &Asked<'_>, output: &Path, package: Option<&Path>, from_registry: &dyn Fn(&Path) -> bool) -> Result<Vec<String>, String> {
    let mut said = String::new();
    let file = fs::File::open(output).map_err(|e| format!("{}: {e}", output.display()))?;
    file.take(MOST_OUTPUT_BYTES + 1).read_to_string(&mut said).map_err(|e| format!("the output of its build script: {e}"))?;
    if said.len() as u64 > MOST_OUTPUT_BYTES {
        return Err("the output of its build script is too long".to_string());
    }
    let mut lines = Vec::new();
    for line in said.lines() {
        let Some(line) = line.strip_prefix("cargo::").or_else(|| line.strip_prefix("cargo:")) else { continue };
        if let Some(name) = line.strip_prefix("rerun-if-env-changed=") {
            if secret_name(name) {
                return Err(format!("its build script reads the variable {name}, which looks like a secret"));
            }
            let value = asked.value(name).map_or_else(|| "unset".to_string(), |value| asked.mapper.store(value));
            lines.push(format!("script-env {name}={value}\n"));
        }
        if let Some(path) = line.strip_prefix("rerun-if-changed=") {
            let path = package.map_or_else(|| absolute(asked.root, path), |package| package.join(path));
            // a file of the registry never changes
            if from_registry(&path) {
                continue;
            }
            let shown = asked.mapper.store(&path.display().to_string());
            if path.is_dir() {
                lines.extend(folder(&format!("script-file {shown}"), &path, &path, &NOT_SOURCES, &[])?);
            } else {
                let id = if path.exists() { file_digest(&path).map_err(|e| format!("{}: {e}", path.display()))? } else { "absent".to_string() };
                lines.push(format!("script-file {shown} {id}\n"));
            }
        }
    }
    Ok(lines)
}

/// One line for each file below `at`, named from `top`.
fn folder(word: &str, top: &Path, at: &Path, skipped: &[&str], kinds: &[&str]) -> Result<Vec<String>, String> {
    let (mut lines, mut bytes, mut todo) = (Vec::new(), 0u64, vec![at.to_path_buf()]);
    while let Some(at) = todo.pop() {
        for entry in fs::read_dir(&at).map_err(|e| format!("{}: {e}", at.display()))? {
            let entry = entry.map_err(|e| format!("{}: {e}", at.display()))?;
            let (path, meta) = (entry.path(), entry.metadata().map_err(|e| format!("{}: {e}", entry.path().display()))?);
            let name = path.strip_prefix(top).unwrap_or(&path).display().to_string();
            if meta.is_dir() {
                if !skipped.iter().any(|skipped| entry.file_name() == *skipped) {
                    todo.push(path);
                }
                continue;
            }
            if path.extension().is_some_and(|kind| kinds.iter().any(|not| kind == *not)) {
                continue;
            }
            bytes = bytes.saturating_add(meta.len());
            if lines.len() >= MOST_FILES || bytes > MOST_BYTES {
                return Err(format!("{} has more files than are read for a key", top.display()));
            }
            // a link is its target's name; what is behind it is named where it is read
            let id = match fs::read_link(&path) {
                Ok(target) => format!("link {}", target.display()),
                Err(_) if meta.is_file() => file_digest(&path).map_err(|e| format!("{}: {e}", path.display()))?,
                Err(_) => "no file".to_string(),
            };
            lines.push(format!("{word} {name} {id}\n"));
        }
    }
    Ok(lines)
}

/// Whether a source has `kind = "static"` or another kind that rustc puts into the crate.
fn links_static(text: &str) -> bool {
    text.match_indices("kind").any(|(at, word)| {
        let rest = text[at + word.len()..].trim_start();
        rest.strip_prefix('=').is_some_and(|value| ["\"static", "\"raw-dylib"].iter().any(|kind| value.trim_start().starts_with(kind)))
    })
}

/// Nothing for a crate whose sources link no library. One that links a static library is refused; for any other the files of the folders of
/// native libraries count, because its attribute may be made by a macro.
fn links(asked: &Asked<'_>) -> Result<Vec<String>, String> {
    let mut any = false;
    for path in asked.sources.iter().filter(|path| path.extension().is_some_and(|kind| kind == "rs")) {
        let text = String::from_utf8_lossy(&fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?).into_owned();
        if links_static(&text) {
            return Err("a source links a static library".to_string());
        }
        any |= text.contains("link(");
    }
    let folders = asked.items.iter().filter(|item| item.flag == "-L").filter_map(|item| item.value.as_deref());
    let mut lines = Vec::new();
    for named in folders.filter(|_| any) {
        let path = match named.split_once('=') {
            Some(("dependency" | "crate" | "framework", _)) => continue,
            Some((_, path)) => path,
            None => named,
        };
        let path = absolute(asked.root, path);
        if path.is_dir() {
            let shown = asked.mapper.store(&path.display().to_string());
            for entry in fs::read_dir(&path).into_iter().flatten().flatten().filter(|entry| entry.path().extension().is_some_and(|kind| kind == "a" || kind == "lib")).take(MOST_FILES) {
                let id = file_digest(&entry.path()).map_err(|e| format!("{}: {e}", entry.path().display()))?;
                lines.push(format!("native {shown} {} {id}\n", entry.file_name().to_string_lossy()));
            }
        }
    }
    Ok(lines)
}

#[cfg(test)]
#[path = "rustc_unnamed_test.rs"]
mod tests;
