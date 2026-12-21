//! Which tools there are for WASM, and which programs each one stands for.
//!
//! The list comes from two places. The manifest of the tool builders (`tools.json`, with
//! `get: build | package | no` for each tool and a reason for each `no`) says what is built or
//! planned. The tool store says what is there: a store row is always a tool that exists, and
//! it says whether the tool is patched. A row of the store wins over the manifest.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::tools::{Provenance, Tool};

/// A manifest larger than this is not read.
const LARGEST_MANIFEST: usize = 4 << 20;
/// More tools than this are not read.
const MOST_TOOLS: usize = 10_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    /// There is a build for WASM.
    Built,
    /// There is none, and why.
    NotBuilt(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub version: String,
    pub state: State,
    /// Why the tool is patched, one line for each patch.
    pub patches: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Catalogue {
    /// Where the list came from, for the first line of a report.
    pub source: String,
    entries: BTreeMap<String, Entry>,
}

/// The tools a program of a script comes from. The programs of one tool are the ones it
/// installs: `coreutils` is `ls`, `sort`, `tee` and the rest.
static PROVIDES: [(&str, &[&str]); 22] = [
    ("azci-bash", &["bash", "sh"]),
    (
        "coreutils",
        &[
            "ls", "cp", "mv", "rm", "mkdir", "rmdir", "cat", "head", "tail", "tee", "sort", "uniq",
            "wc", "tr", "cut", "date", "env", "basename", "dirname", "readlink", "realpath",
            "touch", "chmod", "chown", "ln", "du", "df", "sleep", "seq", "tac", "nl", "od",
            "sha1sum", "sha256sum", "sha512sum", "md5sum", "b2sum", "base64", "expr", "uname",
            "id", "whoami", "hostname", "mktemp", "stat", "split", "paste", "join", "comm",
            "fold", "expand", "tsort", "yes", "nproc", "install", "truncate", "shuf", "timeout",
            "printenv", "dd", "sync", "tty", "nice", "nohup", "groups", "link", "unlink",
        ],
    ),
    ("grep", &["grep", "egrep", "fgrep"]),
    ("sed", &["sed"]),
    ("tar", &["tar"]),
    ("find", &["find", "xargs"]),
    ("awk", &["awk", "gawk", "mawk"]),
    ("jq", &["jq"]),
    ("diff", &["diff", "cmp"]),
    ("gzip", &["gzip", "gunzip", "zcat"]),
    ("python", &["python", "python3", "pip", "pip3"]),
    ("ruby", &["ruby", "gem"]),
    ("perl", &["perl", "cpanm"]),
    ("node", &["node", "npm", "npx", "corepack"]),
    ("git", &["git"]),
    ("curl", &["curl"]),
    ("clang", &["clang", "clang++", "cc", "c++", "gcc", "g++", "ar", "ld", "ranlib", "nm"]),
    ("cargo", &["cargo"]),
    ("rustc", &["rustc", "rustdoc"]),
    ("luajit-syntax", &["luajit"]),
    ("gpg-sign", &["gpg", "gpg2"]),
    ("createrepo-c", &["createrepo_c", "createrepo"]),
];

/// What the tool luajit-syntax takes of `luajit`.
static LUAJIT_CALL: &str = "luajit runs here only as `luajit -bl FILE`";
/// What the tool gpg-sign takes of `gpg` and `gpg2`.
static GPG_CALL: &str = "gpg runs here only as the tool gpg-sign takes it: one verb of --import, --detach-sign, --clearsign, --export, with the options --batch, --yes, --armor, --homedir DIR, --local-user KEY, -o OUT";

/// The verbs of the tool gpg-sign, each with the words that mean it.
static GPG_VERBS: [&[&str]; 6] = [
    &["--import", "--fast-import"],
    &["--detach-sign", "-b"],
    &["--clearsign"],
    &["--export"],
    &["--version"],
    &["--help", "-h"],
];
/// The options of the tool gpg-sign that stand alone.
static GPG_FLAGS: [&str; 10] =
    ["--batch", "--no-tty", "--quiet", "-q", "--no-greeting", "--no-secmem-warning", "--yes", "--armor", "--armour", "-a"];
/// The options of the tool gpg-sign that take the next word as their value.
static GPG_VALUE_FLAGS: [&str; 5] = ["--homedir", "--local-user", "-u", "--output", "-o"];

/// Whether the words of a `luajit` call are the ones of the tool luajit-syntax: `-bl FILE [OUTPUT]` or `-v`.
fn luajit_call_fits(args: &[String]) -> bool {
    match args {
        [flag] => flag == "-v",
        [flag, _] | [flag, _, _] => flag == "-bl",
        _ => false,
    }
}

/// Whether the words of a `gpg` call are the ones of the tool gpg-sign: one verb (an alias is its verb), the options of the tool,
/// and a value after each option that takes one.
fn gpg_call_fits(args: &[String]) -> bool {
    let mut verbs: BTreeSet<usize> = BTreeSet::new();
    let mut at = 0;
    while at < args.len() {
        let word = args[at].as_str();
        if let Some(verb) = GPG_VERBS.iter().position(|words| words.contains(&word)) {
            verbs.insert(verb);
        } else if GPG_VALUE_FLAGS.contains(&word) {
            at += 1;
            if at == args.len() {
                return false;
            }
        } else if word.starts_with('-') && word != "-" && !GPG_FLAGS.contains(&word) {
            return false;
        }
        at += 1;
    }
    verbs.len() == 1
}

/// The note for a call that lies outside of what the tool of its program takes: the tools luajit-syntax and gpg-sign cover one use
/// of their program each. `None` for a call the tool takes, and for a program that a tool covers whole.
pub fn outside_of_tool(program: &str, args: &[String]) -> Option<&'static str> {
    match program {
        "luajit" if !luajit_call_fits(args) => Some(LUAJIT_CALL),
        "gpg" | "gpg2" if !gpg_call_fits(args) => Some(GPG_CALL),
        _ => None,
    }
}

impl Catalogue {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn get(&self, tool: &str) -> Option<&Entry> {
        self.entries.get(tool)
    }

    pub fn put(&mut self, entry: Entry) {
        self.entries.insert(entry.name.clone(), entry);
    }

    /// The tool a program comes from, by its name or by what a tool installs.
    pub fn tool_of(&self, program: &str) -> Option<&Entry> {
        // the shell of a job is the one of the base, whatever other shell the store has
        if let Some(base) = matches!(program, "bash" | "sh").then(|| self.entries.get("azci-bash")).flatten() {
            return Some(base);
        }
        if let Some(entry) = self.entries.get(program) {
            return Some(entry);
        }
        PROVIDES
            .iter()
            .find(|(_, programs)| programs.contains(&program))
            .and_then(|(tool, _)| self.entries.get(*tool))
            .or_else(|| self.entries.get("bash").filter(|_| program == "sh"))
    }

    /// The name of the tool that stands for a program, built or not.
    pub fn name_for(program: &str) -> Option<&'static str> {
        PROVIDES
            .iter()
            .find(|(tool, programs)| *tool == program || programs.contains(&program))
            .map(|(tool, _)| *tool)
    }

    /// From the manifest of the tool builders.
    pub fn from_manifest(text: &str, source: &str) -> Result<Catalogue, String> {
        if text.len() > LARGEST_MANIFEST {
            return Err(format!("{source}: larger than {} MiB", LARGEST_MANIFEST >> 20));
        }
        let json: Value = serde_json::from_str(text).map_err(|e| format!("{source}: {e}"))?;
        let tools = json["tools"]
            .as_array()
            .ok_or_else(|| format!("{source}: no list of tools"))?;
        let mut out = Catalogue { source: source.to_string(), entries: BTreeMap::new() };
        for tool in tools.iter().take(MOST_TOOLS) {
            let Some(names) = tool["name"].as_str() else { continue };
            let version = tool["version"].as_str().unwrap_or("").to_string();
            let state = match tool["get"].as_str() {
                Some("no") => State::NotBuilt(
                    tool["why"].as_str().unwrap_or("no build for WASM").to_string(),
                ),
                Some(_) => State::Built,
                None => State::NotBuilt("the manifest says nothing about it".to_string()),
            };
            let patches: Vec<String> = tool["patches"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|p| p["why"].as_str().map(str::to_string))
                .collect();
            // one entry may name several tools: "gdb, lldb"
            for name in names.split(',').map(str::trim).filter(|n| !n.is_empty()) {
                out.put(Entry {
                    name: name.to_string(),
                    version: version.clone(),
                    state: state.clone(),
                    patches: patches.clone(),
                });
            }
        }
        Ok(out)
    }

    /// From the rows of a tool store. A name stands once, with the newest version listed.
    pub fn from_store(tools: &[Tool], source: &str) -> Catalogue {
        let mut out = Catalogue { source: source.to_string(), entries: BTreeMap::new() };
        for tool in tools {
            let patches = match &tool.provenance {
                Provenance::Patched(patches) => patches.iter().map(|p| p.why.clone()).collect(),
                Provenance::Unreadable => vec!["the record cannot be read".to_string()],
                _ => Vec::new(),
            };
            out.put(Entry {
                name: tool.name.clone(),
                version: tool.version.clone(),
                state: State::Built,
                patches,
            });
        }
        out
    }

    /// The tool is in the store, and this machine does not take it: the reason stands where a missing tool has its own.
    pub fn refuse(&mut self, name: &str, why: &str) {
        if let Some(entry) = self.entries.get_mut(name) {
            entry.state = State::NotBuilt(why.to_string());
        }
    }

    /// Where the list came from, or why there is none.
    pub fn source_or_none(&self) -> String {
        if self.source.is_empty() {
            "no tool list: no manifest, no store and no local cache".to_string()
        } else {
            self.source.clone()
        }
    }

    /// What `other` says wins over what this one says.
    pub fn overlay(&mut self, other: Catalogue) {
        if !other.source.is_empty() {
            if self.source.is_empty() {
                self.source = other.source.clone();
            } else {
                self.source = format!("{} and {}", self.source, other.source);
            }
        }
        for (_, entry) in other.entries {
            self.put(entry);
        }
    }
}

#[cfg(test)]
#[path = "catalogue_test.rs"]
mod tests;
