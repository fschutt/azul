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
    /// Extra `command -> tool_name` mappings loaded from `tools.json`'s `commands` arrays
    /// so new manifest entries work even before `PROVIDES` is updated.
    provided: BTreeMap<String, String>,
}

/// The tools a program of a script comes from: a tool provides the programs that it installs. A program that several tools install
/// (`diff` of diff and of diffutils) stands with the tool that a job takes it from. A row of `tools.json` that names its `commands`
/// has them here (`catalogue_test.rs` compares the two).
///
/// The names are the commands of the packages as the store has them (`testdata/tool-commands.json`): the package clang has no `cc` and no
/// `c++`, and the one of node no `npx`. Its `npm` is pnpm, which knows no
/// `npm ci` and reads no package-lock.json: npm and npx are those of node-tools.
///
/// `coreutils` is the package of Wasmer that every job has; what it lacks (`chmod`, `stat`, `df`, `install`, ...) comes from the GNU
/// coreutils of the store.
static PROVIDES: [(&str, &[&str]); 66] = [
    ("azci-bash", &["bash", "sh"]),
    (
        "coreutils",
        &[
            "arch", "b2sum", "base32", "base64", "basename", "basenc", "cat", "cksum", "comm", "cp", "csplit", "cut", "date", "dd", "dir",
            "dircolors", "dirname", "echo", "env", "expand", "expr", "factor", "false", "fmt", "fold", "head", "hostid", "join", "link", "ln",
            "ls", "md5sum", "mkdir", "mktemp", "mv", "nice", "nl", "nohup", "nproc", "numfmt", "od", "paste", "pathchk", "pr", "printenv",
            "printf", "ptx", "pwd", "readlink", "realpath", "rm", "rmdir", "seq", "sha1sum", "sha224sum", "sha256sum", "sha384sum",
            "sha512sum", "shred", "shuf", "sleep", "sort", "split", "sum", "tac", "tail", "tee", "test", "touch", "tr", "true",
            "truncate", "tsort", "tty", "uname", "unexpand", "uniq", "unlink", "vdir", "wc", "yes",
        ],
    ),
    (
        "wasix-coreutils",
        &[
            "chgrp", "chmod", "chown", "df", "du", "groups", "hostname", "id", "install", "kill", "logname", "mkfifo", "mknod", "pinky",
            "stat", "stty", "sync", "uptime", "users", "who", "whoami",
        ],
    ),
    ("timeout", &["timeout"]),
    ("jaq", &["jaq"]),
    ("gettext", &["envsubst", "gettext", "ngettext"]),
    ("node-tools", &["npm", "npx", "corepack", "yarn", "yarnpkg"]),
    ("grep", &["grep", "egrep", "fgrep"]),
    ("sed", &["sed"]),
    ("tar", &["tar"]),
    ("find", &["find", "xargs"]),
    ("gawk", &["gawk", "awk"]),
    ("jq", &["jq"]),
    ("diffutils", &["diff", "cmp", "diff3", "sdiff"]),
    ("gzip", &["gzip", "gunzip", "zcat"]),
    ("python", &["python", "python3", "python3.13", "pip"]),
    ("perl", &["perl", "cpanm", "shasum", "prove", "json_pp"]),
    ("node", &["node", "pnpm", "edge", "edgejs", "edge-npm-internal"]),
    ("php", &["php", "composer"]),
    // git: the programs of a tool, which run inside of the guest
    ("git", &["git", "git-remote-http", "git-remote-https"]),
    ("curl", &["curl"]),
    ("wget", &["wget"]),
    ("clang", &["clang", "lld", "wasm-ld", "llvm-ar", "llvm-nm"]),
    ("wild", &["ld", "ld.lld", "ld.wild", "wild"]),
    (
        "binutils",
        &["strings", "objdump", "readelf", "nm", "size", "strip", "objcopy", "ar", "ranlib", "addr2line", "c++filt", "elfedit"],
    ),
    ("cargo", &["cargo"]),
    ("rustc", &["rustc", "clippy-driver", "rustfmt", "cargo-clippy", "cargo-fmt"]),
    ("sqlite3", &["sqlite3"]),
    ("lua", &["lua", "lua5.1"]),
    ("luau", &["luau"]),
    ("luajit-syntax", &["luajit"]),
    ("gpg-sign", &["gpg", "gpg2"]),
    ("createrepo-c", &["createrepo_c", "createrepo"]),
    ("make", &["make", "gmake"]),
    ("m4", &["m4"]),
    ("wasix-bison", &["bison"]),
    ("wasix-flex", &["flex"]),
    ("wasix-gperf", &["gperf"]),
    ("wasix-nasm", &["nasm", "ndisasm"]),
    ("wasix-re2c", &["re2c"]),
    ("pkgconf", &["pkgconf", "pkg-config"]),
    ("patch", &["patch"]),
    ("bzip2", &["bzip2", "bunzip2", "bzcat", "bzip2recover"]),
    ("xz", &["xz", "unxz", "xzcat", "lzma", "unlzma", "lzcat", "xzdec", "lzmainfo"]),
    ("zip", &["zip", "zipnote", "zipsplit"]),
    ("unzip", &["unzip", "funzip", "zipinfo"]),
    ("zstd", &["zstd", "unzstd", "zstdcat"]),
    ("wasix-cpio", &["cpio"]),
    ("openssl", &["openssl"]),
    ("wasix-libxml2", &["xmllint", "xmlcatalog"]),
    ("wasix-bc", &["bc", "dc"]),
    ("wasix-dash", &["dash"]),
    ("wasix-ruff", &["ruff"]),
    ("wasix-hyperfine", &["hyperfine"]),
    ("wasix-tokei", &["tokei"]),
    ("wasix-typos", &["typos"]),
    ("wasix-stylua", &["stylua"]),
    ("wasix-valkey", &["valkey-server"]),
    ("rg", &["rg"]),
    ("fd", &["fd"]),
    ("wabt", &["wat2wasm", "wast2json", "wasm2wat", "wasm-interp", "wasm-validate", "wasm-strip"]),
    ("cmake", &["cmake", "ctest", "cpack"]),
    (
        "autotools",
        &["autoconf", "autoheader", "autom4te", "autoreconf", "autoscan", "autoupdate", "ifnames", "aclocal", "automake", "libtoolize"],
    ),
    (
        "postgresql",
        &[
            "psql", "pg_dump", "pg_dumpall", "pg_restore", "pg_isready", "createdb", "dropdb", "createuser", "dropuser", "vacuumdb",
            "reindexdb", "clusterdb", "pgbench", "initdb", "postgres", "pg_ctl", "pg_controldata", "pg_resetwal",
            "pg_checksums", "pg_basebackup", "pg_waldump",
        ],
    ),
    ("ruby", &["ruby", "gem", "bundle", "rake", "irb", "erb"]),
    ("go", &["go", "gofmt"]),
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
        let named = self.entries.get(program);
        if named.is_some_and(|entry| entry.state == State::Built) {
            return named;
        }
        let provides = PROVIDES
            .iter()
            .find(|(_, programs)| programs.contains(&program))
            .and_then(|(tool, _)| self.entries.get(*tool))
            .or_else(|| self.provided.get(program).and_then(|tool| self.entries.get(tool.as_str())));
        // a row can say why there is no `flex` while `wasix-flex` brings the program
        provides.filter(|tool| named.is_none() || tool.state == State::Built).or(named).or_else(|| self.entries.get("bash").filter(|_| program == "sh"))
    }

    /// The name of the tool that stands for a program, built or not.
    pub fn name_for(program: &str) -> Option<&'static str> {
        PROVIDES
            .iter()
            .find(|(tool, programs)| *tool == program || programs.contains(&program))
            .map(|(tool, _)| *tool)
    }

    /// The tools that a tool cannot do without: cargo starts rustc, `gh pr create` asks git for its branch, `git submodule` is a script with sed,
    /// flex and bison write their output through m4, npm and yarn are scripts for node, and a script that node starts can call npm.
    pub fn brings(tool: &str) -> &'static [&'static str] {
        match tool {
            "cargo" => &["rustc"],
            // git: a tool that another one needs
            "gh" => &["git", "sed"],
            "git" => &["sed"],
            "node" | "node-quickjs" => &["node-tools"],
            "node-tools" => &["node"],
            "wasix-bison" | "wasix-flex" => &["m4"],
            _ => &[],
        }
    }

    /// The programs that a tool installs, by the name of the tool; none for a tool that is one program of its own name.
    pub fn programs_of(tool: &str) -> &'static [&'static str] {
        PROVIDES.iter().find(|(name, _)| *name == tool).map_or(&[], |(_, programs)| *programs)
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
        let mut out = Catalogue { source: source.to_string(), entries: BTreeMap::new(), provided: BTreeMap::new() };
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
            let commands: Vec<String> = tool["commands"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|c| c.as_str().map(str::to_string))
                .collect();
            // one entry may name several tools: "gdb, lldb"
            for name in names.split(',').map(str::trim).filter(|n| !n.is_empty()) {
                for cmd in &commands {
                    out.provided.entry(cmd.clone()).or_insert_with(|| name.to_string());
                }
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
        let mut out = Catalogue { source: source.to_string(), entries: BTreeMap::new(), provided: BTreeMap::new() };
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
        for (cmd, tool) in other.provided {
            self.provided.insert(cmd, tool);
        }
    }
}

#[cfg(test)]
#[path = "catalogue_test.rs"]
mod tests;
