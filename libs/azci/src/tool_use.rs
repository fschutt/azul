//! `--tool NAME`: a program of the tool store inside a job.
//!
//! It comes from the user's own store, else from the local cache, which fills itself from
//! the master. Its file is kept in `<root>/tools` under its digest. A node gets the file
//! from the machine that starts the run, never from a store.

use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use azlin_secrets::Programs;

use crate::{
    job::Store,
    node::Node,
    replicate::{self, Setup},
    secrets::Wanted,
};

/// A file sent to a node that is larger than this is refused.
const LARGEST_TOOL: u64 = crate::encoding::LARGEST_PLAIN;

/// A tool a job uses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Used {
    /// The name of the command, if the file is a single program.
    pub name: String,
    /// `sha384:<hex>` of the file.
    pub digest: String,
    /// A package (`.webc`), else a single program (`.wasm`).
    pub package: bool,
}

impl Used {
    pub fn to_text(&self) -> String {
        let kind = if self.package { "webc" } else { "wasm" };
        format!("{kind}:{}:{}", self.name, self.digest)
    }

    /// Takes only what can stand in a file name and in a manifest.
    pub fn parse(text: &str) -> Option<Used> {
        let (kind, rest) = text.split_once(':')?;
        let (name, digest) = rest.split_once(':')?;
        let package = match kind {
            "webc" => true,
            "wasm" => false,
            _ => return None,
        };
        let hex = digest.strip_prefix("sha384:")?;
        let plain = !name.is_empty()
            && !name.starts_with('.')
            && name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.+".contains(c));
        let whole = hex.len() == 96 && hex.chars().all(|c| c.is_ascii_hexdigit());
        (plain && whole).then(|| Used {
            name: name.to_string(),
            digest: digest.to_string(),
            package,
        })
    }

    /// `sha384-<hex>`
    pub(crate) fn file_name(&self) -> String {
        self.digest.replace(':', "-")
    }
}

fn folder(store: &Store) -> PathBuf {
    store.root.join("tools")
}

/// The file of the tool on this machine: its plain bytes.
pub(crate) fn blob(store: &Store, used: &Used) -> PathBuf {
    folder(store).join("blobs").join(used.file_name())
}

/// The tools behind the names, with their files on this machine. Says what is patched,
/// before anything runs, and notes in `wanted` which variables they read.
pub fn fetch(store: &Store, names: &[String], wanted: &mut Wanted) -> Result<Vec<Used>, String> {
    if names.is_empty() {
        return Ok(Vec::new());
    }
    let setup = Setup::from_env()?;
    let brought = replicate::bring(&setup, &Programs, names, &folder(store), &mut |line| {
        eprintln!("tools: {line}")
    })?;
    let mut tools = Vec::new();
    for found in brought {
        let tool = found.tool;
        eprintln!("tools: this run uses {} {}", tool.name, tool.version);
        for warning in tool.warnings() {
            eprintln!("{warning}");
        }
        let reads = tool.variables.into_iter().map(|v| (v, tool.name.clone()));
        wanted.read_by_tools.extend(reads);
        let used = Used {
            package: found.file.ends_with(".webc"),
            name: tool.name,
            digest: found.digest,
        };
        if Used::parse(&used.to_text()).is_none() {
            return Err(format!("{:?} cannot be the name of a command", used.name));
        }
        tools.push(used);
    }
    Ok(tools)
}

fn manifest(command: &str) -> String {
    format!(
        "[package]\nname = \"azci/tool\"\nversion = \"0.1.0\"\n\
         description = \"a tool of the azci tool store\"\n\n\
         [[module]]\nname = \"program\"\nsource = \"program.wasm\"\n\n\
         [[command]]\nname = \"{command}\"\nmodule = \"program\"\nrunner = \"wasi\"\n"
    )
}

/// What `wasmer run --use` takes for a tool: its package. For a single program one is
/// built, once.
pub fn package(store: &Store, wasmer: &Path, used: &Used) -> Result<PathBuf, String> {
    let blob = blob(store, used);
    if !blob.is_file() {
        return Err(format!("the file of the tool {} is not on this machine", used.name));
    }
    let ready = folder(store).join("ready");
    // the package of a single program carries the name of its command
    let key = format!("{}-{}", used.name, used.file_name());
    let package = ready.join(format!("{key}.webc"));
    if package.is_file() {
        return Ok(package);
    }
    let failed = |e: std::io::Error| format!("preparing the tool {}: {e}", used.name);
    let work = ready.join(format!("{key}.{}", std::process::id()));
    fs::create_dir_all(&work).map_err(failed)?;
    let made = work.join("made.webc");
    if used.package {
        fs::copy(&blob, &made).map_err(failed)?;
    } else {
        let source = work.join("source");
        fs::create_dir_all(&source).map_err(failed)?;
        fs::copy(&blob, source.join("program.wasm")).map_err(failed)?;
        fs::write(source.join("wasmer.toml"), manifest(&used.name)).map_err(failed)?;
        let out = Command::new(wasmer)
            .args(["package", "build", "--out"])
            .arg(&made)
            .arg(&source)
            .stdin(Stdio::null())
            .output()
            .map_err(failed)?;
        if !out.status.success() {
            let why = String::from_utf8_lossy(&out.stderr);
            return Err(format!("preparing the tool {}: {}", used.name, why.trim()));
        }
    }
    fs::rename(&made, &package).map_err(failed)?;
    let _ = fs::remove_dir_all(&work);
    Ok(package)
}

/// Puts the files of the tools on a node that does not have them yet.
pub fn give(node: &Node, store: &Store, tools: &[Used]) -> Result<(), String> {
    give_heard(node, store, tools, &mut |_, _| {})
}

/// [`give`], and for each tool `heard(already_there, milliseconds)`: how long the question took when the node had
/// it, how long the question and the sending took when it had not.
pub fn give_heard(node: &Node, store: &Store, tools: &[Used], heard: &mut dyn FnMut(bool, u64)) -> Result<(), String> {
    for used in tools {
        let began = std::time::Instant::now();
        let ssh = |e: std::io::Error| format!("ssh: {e}");
        let there = node
            .azci(&["__has-tool".to_string(), used.to_text()])
            .stdin(Stdio::null())
            .output()
            .map_err(ssh)?;
        if there.status.success() && there.stdout.starts_with(b"yes") {
            heard(true, began.elapsed().as_millis() as u64);
            continue;
        }
        let file = blob(store, used);
        let file = fs::File::open(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        let sent = node
            .azci(&["__take-tool".to_string(), used.to_text()])
            .stdin(file)
            .status()
            .map_err(ssh)?;
        if !sent.success() {
            return Err(format!("the tool {} did not reach {}", used.name, node.name));
        }
        heard(false, began.elapsed().as_millis() as u64);
    }
    Ok(())
}

/// `__has-tool`, on a node.
pub fn has(store: &Store, used: &Used) -> bool {
    blob(store, used).is_file()
}

/// `__take-tool`, on a node: the file comes over `from` and is kept if it has its digest.
pub fn take(store: &Store, used: &Used, from: impl Read) -> Result<(), String> {
    let blob = blob(store, used);
    let failed = |e: std::io::Error| format!("{}: {e}", blob.display());
    fs::create_dir_all(folder(store).join("blobs")).map_err(failed)?;
    let part = blob.with_extension(format!("{}.part", std::process::id()));
    let mut file = fs::File::create(&part).map_err(failed)?;
    std::io::copy(&mut from.take(LARGEST_TOOL), &mut file).map_err(failed)?;
    drop(file);
    if replicate::sha384_of(&part)? != used.digest {
        let _ = fs::remove_file(&part);
        return Err(format!("what arrived of {} does not have its digest", used.name));
    }
    fs::rename(&part, &blob).map_err(failed)
}

#[cfg(test)]
#[path = "tool_use_test.rs"]
mod tests;
