//! `RUSTC_WRAPPER=AzCI`: the compile cache of flow 5.5. Cargo starts `AzCI <rustc> <arguments>` for
//! every crate. A compile of a library is looked up by a key and, on a hit, its files are written
//! and its messages printed again. On a miss rustc runs, and what it wrote is kept when it exits 0.
//!
//! The key is the digest of: the compiler (`rustc -vV`), the arguments with paths mapped to
//! placeholders, the environment that matters, and the digests of every input file (from
//! `--emit=dep-info`) and of every `--extern` file. A home folder, a user name, a host name or the
//! place of the checkout never enters it; where a crate reads such a value with `env!` the raw value
//! enters, so the entry is shared only with those who have the same one.
//!
//! Only `lib` and `rlib` crates are cached, and only with `link`, `metadata` and `dep-info` outputs.
//! Binaries, build scripts, proc macros, incremental compiles and crates that link a static native
//! library pass through unchanged. The one binary that is kept is the test binary of a primary package
//! (`rustc --test`, see `rustc_test_bin.rs`), in the local scope only.
//!
//! The crate you build is compiled directly; its dependencies come from the cache. Cargo sets
//! `CARGO_PRIMARY_PACKAGE=1` for the packages it was asked to build (named with `-p`, or chosen by the
//! current folder), and the wrapper hands such a compile to rustc as it is: no key, no lookup, no entry,
//! no row. The exception is its `--test` compile (see `rustc_test_bin.rs`), and a job that sets `AZCI_CACHE_PRIMARY=1`: a CI job builds every
//! package of a workspace by name, and another checkout or another machine has compiled the same ones.
//!
//! `AZCI_RUSTC_THROUGH=PROGRAM` starts the compiler as `PROGRAM <rustc> <arguments>`: the wrapper that a machine had before this one, for
//! example one that limits how many compilers run. It is asked for a compile only, never for a hit.

use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Instant,
};

use azul_crypto::hash::HashRole;

use crate::{
    cache::{self, CacheStore, ChainStore, Entry, LocalStore, Meta, Output, Producer, RemoteStore, SshTransport},
    cache_meta::{self, MetaLog, Row},
    cache_trust::Trust,
    job::Store,
    node::Node,
    rustc_flags::{crate_of, dropped_lto, Added},
    rustc_measure::Plan,
    rustc_toolchain,
};

/// Stderr of one compile that is kept; more is not cached. The generated bindings of azul-dll warn 2,698 times: 7 MB with the texts for people.
const MOST_STDERR_BYTES: usize = 32 << 20;
/// More than this is a file of the entry, named [`MESSAGES`]: an entry itself holds 1 MB (`cache::MOST_ENTRY_BYTES`).
const MOST_STDERR_IN_ENTRY: usize = 256 << 10;
/// The file of an entry with the messages of the compile. No compile writes one of this name.
const MESSAGES: &str = "messages.azci";
/// A compile that took less than this many milliseconds is not kept: a hit costs about as much. Measured on one Mac (aarch64, dev
/// profile, ten library compiles, one sample): a hit took 39 to 54 ms for a crate under 250 KB and about 50 ms more for each MB it
/// replays or hashes (memchr, 2.9 MB: 199 ms; serde_core, 10 MB: 565 ms). The compiles under 100 ms saved at most 6 ms (itoa +6, quote +2)
/// or lost 13 to 26 ms (unicode_ident, the probes of proc_macro2). `AZCI_CACHE_MIN_COMPILE_MS` sets it; 0 keeps every compile.
pub const MIN_COMPILE_MS: u64 = 100;
/// The most `AZCI_CACHE_MIN_COMPILE_MS` can name: a minute.
const MOST_MIN_COMPILE_MS: u64 = 60_000;
/// The lines of `-Ztime-passes` of one compile that are written to `AZCI_RUSTC_STDERR_DIR`.
const MOST_PASSES_BYTES: usize = 4 << 20;
/// Input files of one crate that are hashed; more is not cached.
const MOST_INPUTS: usize = 50_000;
/// One input file this big is not hashed.
const MOST_INPUT_BYTES: u64 = 512 << 20;
/// The event log is moved aside at this size.
const MOST_LOG_BYTES: u64 = 8 << 20;
/// Variables whose names say they hold a secret.
static SECRET_NAMES: [&str; 6] = ["TOKEN", "SECRET", "PASSWORD", "PASSWD", "CREDENTIAL", "PRIVATE_KEY"];
/// The shortest value that is looked for in a result.
const SHORTEST_SECRET: usize = 8;
/// Flags whose value is the next word (or comes after `=`).
static WITH_VALUE: [&str; 30] = [
    "--crate-name",
    "--crate-type",
    "--emit",
    "--out-dir",
    "--extern",
    "--cfg",
    "--check-cfg",
    "--edition",
    "--error-format",
    "--json",
    "--target",
    "--cap-lints",
    "--remap-path-prefix",
    "--sysroot",
    "--print",
    "--explain",
    "--diagnostic-width",
    "--color",
    "--codegen",
    "--force-warn",
    "--env-set",
    "--allow",
    "--warn",
    "--deny",
    "--forbid",
    "--lint-cap-lints",
    "--crate-attr",
    "--emit-dir",
    "--pretty",
    "--unpretty",
];
/// Short flags with a value, joined (`-Cfoo`) or the next word.
static SHORT_WITH_VALUE: [&str; 9] = ["-C", "-L", "-l", "-Z", "-o", "-A", "-W", "-D", "-F"];

/// A path prefix and the word that stands for it in what is stored.
fn mark(name: &str) -> String {
    format!("\u{1}{name}\u{1}")
}

/// Paths of this machine and the words that stand for them in keys and in stored text.
#[derive(Clone, Debug, Default)]
pub struct Mapper {
    /// Longest prefix first.
    places: Vec<(String, String)>,
}

impl Mapper {
    pub fn new(places: &[(&str, &str)]) -> Mapper {
        let mut places: Vec<(String, String)> = places
            .iter()
            .filter(|(_, prefix)| prefix.len() > 1)
            .map(|(name, prefix)| (prefix.trim_end_matches('/').to_string(), mark(name)))
            .filter(|(prefix, _)| prefix.len() > 1)
            .collect();
        places.sort_by_key(|(prefix, _)| std::cmp::Reverse(prefix.len()));
        Mapper { places }
    }

    /// The text with this machine's paths replaced.
    pub fn store(&self, text: &str) -> String {
        let mut out = text.to_string();
        for (prefix, word) in &self.places {
            out = out.replace(prefix.as_str(), word);
        }
        out
    }

    /// The reverse: the placeholders replaced by this machine's paths.
    pub fn load(&self, text: &str) -> String {
        let mut out = text.to_string();
        for (prefix, word) in &self.places {
            out = out.replace(word.as_str(), prefix);
        }
        out
    }
}

/// One flag of a rustc command line with its value, and the words it took.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    /// `--emit`, `-C`, ... or `` for the input file.
    pub flag: String,
    pub value: Option<String>,
    pub from: usize,
    pub to: usize,
}

/// The command line of rustc as flags. `Err` is the reason it is not read.
pub fn items_of(args: &[String]) -> Result<Vec<Item>, String> {
    let mut items = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if a.starts_with('@') {
            return Err("an argument file".to_string());
        }
        if let Some(long) = a.strip_prefix("--") {
            if let Some((name, value)) = long.split_once('=') {
                items.push(Item { flag: format!("--{name}"), value: Some(value.to_string()), from: i, to: i + 1 });
                i += 1;
            } else if WITH_VALUE.contains(&a) {
                let value = args.get(i + 1).ok_or_else(|| format!("{a} without a value"))?;
                items.push(Item { flag: a.to_string(), value: Some(value.clone()), from: i, to: i + 2 });
                i += 2;
            } else {
                items.push(Item { flag: a.to_string(), value: None, from: i, to: i + 1 });
                i += 1;
            }
        } else if a.len() > 1 && a.starts_with('-') && a.is_char_boundary(2) {
            let (short, rest) = a.split_at(2);
            if SHORT_WITH_VALUE.contains(&short) {
                if rest.is_empty() {
                    let value = args.get(i + 1).ok_or_else(|| format!("{a} without a value"))?;
                    items.push(Item { flag: short.to_string(), value: Some(value.clone()), from: i, to: i + 2 });
                    i += 2;
                } else {
                    items.push(Item { flag: short.to_string(), value: Some(rest.to_string()), from: i, to: i + 1 });
                    i += 1;
                }
            } else {
                items.push(Item { flag: a.to_string(), value: None, from: i, to: i + 1 });
                i += 1;
            }
        } else {
            items.push(Item { flag: String::new(), value: Some(a.to_string()), from: i, to: i + 1 });
            i += 1;
        }
    }
    Ok(items)
}

/// What a command line of rustc is, for the cache.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Call {
    pub items: Vec<Item>,
    pub crate_name: String,
    pub input: String,
    pub out_dir: String,
    pub emits: Vec<String>,
    pub extra: String,
    /// A `--test` compile: it writes an executable, not a library.
    pub test: bool,
}

/// What a compile is for the cache: a library, a proc macro (read for its key only), or the test binary of a primary package.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Library,
    Macro,
    Test,
}

/// Reads a command line. `Err` says why it is not a library compile the cache can take.
#[cfg(test)]
pub fn parse(args: &[String]) -> Result<Call, String> {
    parse_for(args, false)
}

/// [`parse`]; with `macros` a proc macro is read too, for its key (a macro is compiled here and never kept).
fn parse_for(args: &[String], macros: bool) -> Result<Call, String> {
    parse_kind(args, if macros { Kind::Macro } else { Kind::Library })
}

/// [`parse_for`] for any kind: with `Kind::Test` the command line of `rustc --test` is read.
fn parse_kind(args: &[String], kind: Kind) -> Result<Call, String> {
    let macros = kind == Kind::Macro;
    let tests = kind == Kind::Test;
    let items = items_of(args)?;
    let (mut crate_name, mut out_dir, mut extra) = (None, None, String::new());
    let (mut crate_types, mut emits): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
    let mut inputs = Vec::new();
    let mut has_test = false;
    for item in &items {
        let value = item.value.as_deref().unwrap_or("");
        match item.flag.as_str() {
            "" => inputs.push(value.to_string()),
            "--crate-name" => crate_name = Some(value.to_string()),
            "--crate-type" => crate_types.extend(value.split(',').map(str::to_string)),
            "--emit" => emits.extend(value.split(',').map(str::to_string)),
            "--out-dir" => out_dir = Some(value.to_string()),
            "-o" => return Err("an output file named by -o".to_string()),
            "--test" => has_test = true,
            "--print" | "--explain" | "--version" | "-V" | "-vV" | "--help" | "-h" => {
                return Err("not a compile of a library".to_string())
            }
            "-C" | "--codegen" => {
                if let Some(v) = value.strip_prefix("extra-filename=") {
                    extra = v.to_string();
                } else if let Some(v) = value.strip_prefix("incremental=") {
                    if !v.is_empty() {
                        return Err("incremental".to_string());
                    }
                } else if value == "target-cpu=native" {
                    return Err("the machine's own cpu".to_string());
                }
            }
            "-l" => {
                // the link of a test binary reads the files of its static libraries, and the key holds their digests
                if value.starts_with("static") && !tests {
                    return Err("a static native library".to_string());
                }
            }
            _ => {}
        }
    }
    if tests {
        if !has_test {
            return Err("not a compile of a test binary".to_string());
        }
        if !(crate_types.is_empty() || crate_types == ["bin"]) {
            return Err(format!("crate type {}", crate_types.join(",")));
        }
        if inputs.len() != 1 || !inputs[0].ends_with(".rs") {
            return Err("no single source file".to_string());
        }
        let mut wanted = emits.clone();
        wanted.sort();
        if wanted != ["dep-info", "link"] {
            return Err(format!("outputs {}", emits.join(",")));
        }
        return Ok(Call {
            crate_name: crate_name.ok_or("no crate name")?,
            out_dir: out_dir.ok_or("no --out-dir")?,
            input: inputs.remove(0),
            emits,
            extra,
            items,
            test: true,
        });
    }
    // a check (metadata, no link) of a crate that lists several library types writes the same one file for each of them
    let links = emits.iter().any(|e| e == "link");
    if has_test && links {
        return Err("a test program".to_string());
    }
    // `cargo check` of a program or of the tests of a crate: nothing is linked, so its result depends on what that of a library depends on
    let checked = !links && (crate_types == ["bin"] || (has_test && crate_types.is_empty()));
    let library_types = !crate_types.is_empty()
        && crate_types.iter().all(|t| matches!(t.as_str(), "lib" | "rlib" | "staticlib" | "cdylib" | "dylib"));
    let one_rlib = crate_types.len() == 1 && matches!(crate_types[0].as_str(), "lib" | "rlib");
    let one_macro = macros && crate_types.len() == 1 && crate_types[0] == "proc-macro";
    if !(one_rlib || one_macro || checked || (library_types && !links)) {
        return Err(format!("crate type {}", if crate_types.is_empty() { "none".to_string() } else { crate_types.join(",") }));
    }
    if inputs.len() != 1 || !inputs[0].ends_with(".rs") {
        return Err("no single source file".to_string());
    }
    if emits.is_empty() || emits.iter().any(|e| !matches!(e.as_str(), "dep-info" | "metadata" | "link")) {
        return Err(format!("outputs {}", emits.join(",")));
    }
    Ok(Call {
        crate_name: crate_name.ok_or("no crate name")?,
        out_dir: out_dir.ok_or("no --out-dir")?,
        input: inputs.remove(0),
        emits,
        extra,
        items,
        test: false,
    })
}

impl Call {
    /// The name of the executable a `--test` compile writes.
    pub fn executable(&self) -> String {
        format!("{}{}{}", self.crate_name, self.extra, std::env::consts::EXE_SUFFIX)
    }

    /// The files rustc writes, by name.
    pub fn outputs(&self) -> Vec<String> {
        self.emits
            .iter()
            .map(|emit| match emit.as_str() {
                "link" if self.test => self.executable(),
                "link" => format!("lib{}{}.rlib", self.crate_name, self.extra),
                "metadata" => format!("lib{}{}.rmeta", self.crate_name, self.extra),
                _ => format!("{}{}.d", self.crate_name, self.extra),
            })
            .collect()
    }
}

fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

/// What the dep-info file of rustc says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DepInfo {
    pub files: Vec<String>,
    /// Variables the crate read with `env!`, and their values (none: not set).
    pub env: Vec<(String, Option<String>)>,
}

pub fn parse_dep_info(text: &str) -> DepInfo {
    let mut info = DepInfo::default();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("# env-dep:") {
            match rest.split_once('=') {
                Some((name, value)) => info.env.push((name.to_string(), Some(unescape(value)))),
                None => info.env.push((rest.to_string(), None)),
            }
            continue;
        }
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        // `targets: dependencies`; the colon is the first one followed by a space or the end
        let bytes = line.as_bytes();
        let Some(colon) = (0..bytes.len())
            .find(|&i| bytes[i] == b':' && (i + 1 == bytes.len() || bytes[i + 1] == b' ') && (i == 0 || bytes[i - 1] != b'\\'))
        else {
            continue;
        };
        let mut word = String::new();
        let mut words: Vec<String> = Vec::new();
        let rest = &line[colon + 1..];
        let mut chars = rest.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '\\' if chars.peek() == Some(&' ') => {
                    word.push(' ');
                    chars.next();
                }
                '\\' if chars.peek() == Some(&'\\') => {
                    word.push('\\');
                    chars.next();
                }
                ' ' => {
                    if !word.is_empty() {
                        words.push(std::mem::take(&mut word));
                    }
                }
                other => word.push(other),
            }
        }
        if !word.is_empty() {
            words.push(word);
        }
        for w in words {
            if !info.files.contains(&w) {
                info.files.push(w);
            }
        }
    }
    info
}

/// The names of variables that must not end up in a result.
fn secret_name(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    SECRET_NAMES.iter().any(|s| upper.contains(s))
}

/// The values of the variables of this process that are secrets: those named in `AZCI_SECRET_VARS`
/// and those whose name says so.
pub fn secret_values(env: &[(String, String)]) -> Vec<String> {
    let named: BTreeSet<String> = env
        .iter()
        .find(|(k, _)| k == "AZCI_SECRET_VARS")
        .map(|(_, v)| v.split(',').map(|s| s.trim().to_string()).collect())
        .unwrap_or_default();
    env.iter()
        .filter(|(k, v)| k != "AZCI_SECRET_VARS" && (named.contains(k) || secret_name(k)) && v.len() >= SHORTEST_SECRET)
        .map(|(_, v)| v.clone())
        .collect()
}

pub(crate) fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
}

/// What a run of the wrapper is told by its environment.
#[derive(Clone, Debug)]
pub struct Config {
    pub dir: PathBuf,
    pub limit_bytes: u64,
    /// One hit of this many is compiled again and compared; 0 never.
    pub verify_every: u64,
    /// A compile under this many milliseconds is not kept (see [`MIN_COMPILE_MS`]); 0 keeps every compile.
    pub min_compile_ms: u64,
    pub scope: String,
    pub log: PathBuf,
    pub peers: Vec<String>,
    pub strict: bool,
    pub env: Vec<(String, String)>,
}

/// The least compile time that is kept, from the text of `AZCI_CACHE_MIN_COMPILE_MS`. A text that is no number, and a number over
/// [`MOST_MIN_COMPILE_MS`], are said and replaced: by the default, and by the most.
fn min_compile_ms(named: Option<&str>) -> u64 {
    let Some(text) = named.map(str::trim).filter(|t| !t.is_empty()) else { return MIN_COMPILE_MS };
    match text.parse::<u64>() {
        Ok(ms) if ms <= MOST_MIN_COMPILE_MS => ms,
        Ok(_) => {
            eprintln!("AzCI: compile cache: AZCI_CACHE_MIN_COMPILE_MS={text} is over {MOST_MIN_COMPILE_MS}: {MOST_MIN_COMPILE_MS} is used");
            MOST_MIN_COMPILE_MS
        }
        Err(_) => {
            eprintln!("AzCI: compile cache: AZCI_CACHE_MIN_COMPILE_MS={text} is no number of milliseconds: {MIN_COMPILE_MS} is used");
            MIN_COMPILE_MS
        }
    }
}

/// `$AZCI_CACHE_DIR`, else `cache` in the node folder.
pub fn cache_dir_in(get: &dyn Fn(&str) -> Option<String>) -> Result<PathBuf, String> {
    match get("AZCI_CACHE_DIR") {
        Some(dir) => Ok(PathBuf::from(dir)),
        None => Ok(crate::nodehome::node_dir_in(get)?.join("cache")),
    }
}

impl Config {
    pub fn from_env() -> Result<Config, String> {
        let env = crate::environment::variables();
        let get = |name: &str| env.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
        let dir = cache_dir_in(&get)?;
        Ok(Config {
            limit_bytes: cache::default_limit(&dir),
            verify_every: get("AZCI_CACHE_VERIFY").and_then(|v| v.parse().ok()).unwrap_or(50),
            min_compile_ms: min_compile_ms(get("AZCI_CACHE_MIN_COMPILE_MS").as_deref()),
            scope: get("AZCI_CACHE_SCOPE").unwrap_or_else(|| cache::POOL_SCOPE.to_string()),
            log: get("AZCI_CACHE_LOG").map_or_else(|| dir.join("events.log"), PathBuf::from),
            peers: get("AZCI_CACHE_PEERS")
                .map(|v| v.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect())
                .unwrap_or_default(),
            strict: get("AZCI_CACHE_STRICT").is_some_and(|v| v != "0"),
            dir,
            env,
        })
    }

    /// The rows of the namespace of this run.
    pub fn meta_log(&self) -> MetaLog {
        MetaLog::open(&self.dir, &self.scope)
    }

    /// The stores of the compiles of rustc: this machine's, then the nodes named in `AZCI_CACHE_PEERS`, then the shared cache.
    pub fn chain(&self) -> Result<ChainStore, String> {
        self.chain_for(cache::RUST)
    }

    /// The same stores for the entries of one ecosystem: the shared cache is asked at the route of that ecosystem.
    pub fn chain_for(&self, ecosystem: &str) -> Result<ChainStore, String> {
        let local = LocalStore::open(&self.dir, self.limit_bytes)?;
        let mut peers: Vec<Box<dyn CacheStore>> = Vec::new();
        if !self.peers.is_empty() {
            let store = Store::open_default()?;
            let control = self.dir.join("ssh");
            fs::create_dir_all(&control).map_err(|e| format!("{}: {e}", control.display()))?;
            for name in &self.peers {
                let node = Node::load(&store, name)?;
                peers.push(Box::new(RemoteStore::new(Box::new(SshTransport { node, control: control.clone() }))));
            }
        }
        let get = |name: &str| self.env.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
        // the shared cache on the internet comes last: a node of the owner is asked first
        if let Some(remote) = crate::cache_http::store_from(&get, &self.dir, self.strict) {
            peers.push(Box::new(remote.for_ecosystem(ecosystem)));
        }
        Ok(ChainStore::new(local, peers, self.strict).with_trust(Trust::from_get(&get, &self.dir)))
    }
}

/// The things a key is made of, found on this machine.
struct Prepared {
    call: Call,
    mapper: Mapper,
    /// The key with the paths of this machine as words: the same for every place.
    key: String,
    /// The key with the raw cargo home: for a result that holds the cargo home (the path of a source of a crate of the
    /// registry, in a location the compiler kept) and no other place. Machines with one cargo home share it, at any checkout.
    cargo_key: String,
    /// The key with the raw values of every place and of the variables the crate reads that hold such a path: for a result
    /// that holds any other place. Only the same places share it.
    all_key: String,
    rustc_line: String,
    /// The digest of the compiler and its libraries (see `rustc_toolchain`): in the key and in the entry.
    toolchain: String,
    /// The target triple: the `--target` of the call, else the host of the compiler.
    triple: String,
    /// `CARGO_PKG_VERSION` of the crate, as cargo sets it.
    crate_version: String,
    /// What the compiler read and how it was asked to compile: for the metadata of the entry and the rows.
    in_files: u32,
    in_bytes: u64,
    profile: String,
    target_cpu: String,
    edition: String,
    registry: bool,
    root: String,
    cargo_home: String,
    /// The folder of the build, `<target>/<profile>`, and the target folder when `CARGO_TARGET_DIR` names it.
    build: String,
    target: Option<String>,
}

fn cwd_text() -> Result<String, String> {
    std::env::current_dir().map(|d| d.display().to_string()).map_err(|e| format!("no working folder: {e}"))
}

/// A path as an absolute one, from the working folder.
fn absolute(base: &str, path: &str) -> PathBuf {
    let path = Path::new(path);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        Path::new(base).join(path)
    }
}

fn run_text(program: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|e| format!("{program}: {e}"))?;
    if !out.status.success() {
        return Err(format!("{program} {} ended with {}", args.join(" "), out.status));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

fn cargo_home(env: &[(String, String)]) -> String {
    let get = |name: &str| env.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
    let home = crate::nodehome::home_folder_in(&get);
    get("CARGO_HOME").or_else(|| home.map(|h| format!("{}/.cargo", h.display()))).unwrap_or_default()
}

/// The folder of the build, `<target>/<profile>`, from the out folder of a unit: that is `deps` in it, or, in the layout of
/// the newer cargo, `build/<package>/<hash>/out` in it.
pub fn build_folder(out_dir: &str) -> String {
    let parts: Vec<&str> = out_dir.split('/').collect();
    if parts.len() >= 5 && parts[parts.len() - 1] == "out" && parts[parts.len() - 4] == "build" {
        return parts[..parts.len() - 4].join("/");
    }
    out_dir.strip_suffix("/deps").unwrap_or(out_dir).to_string()
}

/// The key of a compile and what goes with it, or the reason it is not cached.
fn prepare(config: &Config, args: &[String]) -> Result<Prepared, String> {
    prepare_for(config, args, false)
}

/// [`prepare`]; with `macros` the compile of a proc macro is prepared too, for its key.
fn prepare_for(config: &Config, args: &[String], macros: bool) -> Result<Prepared, String> {
    prepare_kind(config, args, if macros { Kind::Macro } else { Kind::Library })
}

/// The line of the key for a variable. The value is quoted, so a line break in it (the description of a package has some) starts no further line, and the
/// value `unset` is another key than a variable that is not set.
pub(crate) fn key_line(kind: &str, name: &str, value: Option<&str>) -> String {
    value.map_or_else(|| format!("{kind} {name} unset\n"), |value| format!("{kind} {name}={value:?}\n"))
}

/// [`prepare_for`] for any kind. A test binary has a header of its own, so that its key never meets the key of a library, and the
/// link environment in the key (see `rustc_test_bin.rs`).
fn prepare_kind(config: &Config, args: &[String], kind: Kind) -> Result<Prepared, String> {
    let (program, rest) = args.split_first().ok_or("no compiler")?;
    let call = parse_kind(rest, kind)?;
    let root = cwd_text()?;
    let cargo = cargo_home(&config.env);
    let out_dir = absolute(&root, &call.out_dir).display().to_string();
    // the folder of the build (`target/debug`), so that the files of build scripts and of the other units are mapped too
    let build = build_folder(&out_dir);
    let target = config.env.iter().find(|(k, _)| k == "CARGO_TARGET_DIR").map(|(_, v)| absolute(&root, v).display().to_string());
    let version = run_text(program, &["-vV"])?;
    let sysroot = run_text(program, &["--print", "sysroot"]).unwrap_or_default().trim().to_string();
    let host = version.lines().find_map(|l| l.strip_prefix("host: ")).map(|h| h.trim().to_string()).unwrap_or_default();
    let target_triple = call.items.iter().find(|i| i.flag == "--target").and_then(|i| i.value.clone());
    let toolchain = rustc_toolchain::digest(&config.dir, Path::new(&sysroot), &[host.as_str(), target_triple.as_deref().unwrap_or("")])
        .map_err(|e| format!("the toolchain: {e}"))?;
    let mut places: Vec<(&str, &str)> = vec![("build", &build), ("root", &root), ("cargo", &cargo), ("sysroot", &sysroot)];
    if let Some(target) = &target {
        places.push(("target", target));
    }
    let mapper = Mapper::new(&places);

    // the inputs: rustc says which files it read
    let scratch = config.dir.join("tmp").join(format!("{}-{}", std::process::id(), crate::clock::now_s()));
    fs::create_dir_all(&scratch).map_err(|e| format!("{}: {e}", scratch.display()))?;
    let info = dep_info(program, &call, rest, &scratch);
    let _ = fs::remove_dir_all(&scratch);
    let info = info?;
    if info.files.len() > MOST_INPUTS {
        return Err(format!("{} input files (at most {MOST_INPUTS})", info.files.len()));
    }

    if call.test {
        test_bin::refuse_bin_exe(&info)?;
    }
    let mut text = if call.test { format!("{}\n", test_bin::HEADER) } else { String::from("azci-rustc-cache 3\n") };
    text.push_str(&format!("rustc {}\n", version.replace('\n', "|")));
    // the same `rustc -vV` over other code (a distribution's build, another standard library) is another toolchain
    text.push_str(&format!("toolchain {toolchain}\n"));
    // entries of another scope are other entries, not the same key overwritten
    text.push_str(&format!("scope {}\n", if call.test { test_bin::scope_of(config) } else { config.scope.clone() }));
    text.push_str(&Added::from_env(rest).key_text());
    for item in &call.items {
        match (item.flag.as_str(), item.value.as_deref()) {
            ("--extern", Some(value)) => match value.split_once('=') {
                Some((name, path)) => {
                    let file = absolute(&root, path);
                    // a proc macro of this build is named by what it was made from: its file holds the build folder
                    if let Some(made_from) = macro_key(&file) {
                        text.push_str(&format!("arg --extern {name}=macro {made_from}\n"));
                        continue;
                    }
                    let id = file_digest(&file).map_err(|e| format!("extern {name}: {e}"))?;
                    text.push_str(&format!("arg --extern {name}={id}\n"));
                }
                None => text.push_str(&format!("arg --extern {value}\n")),
            },
            (flag, value) => text.push_str(&format!("arg {flag} {}\n", mapper.store(value.unwrap_or("")))),
        }
    }
    let mut pairs: Vec<(String, String)> = config
        .env
        .iter()
        .filter(|(k, _)| k.starts_with("CARGO_PKG_") || k == "CARGO_CRATE_NAME" || k == "RUSTC_BOOTSTRAP" || k == "SOURCE_DATE_EPOCH")
        .map(|(k, v)| (k.clone(), mapper.store(v)))
        .collect();
    pairs.sort();
    for (name, value) in pairs {
        text.push_str(&key_line("env", &name, Some(&value)));
    }
    // the variables the crate reads: with a path of this machine in the value, the key has the word for the place; the
    // other key has the value as it is, for a crate whose files hold the path
    let (mut reads, mut raw_reads): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
    for (name, value) in &info.env {
        if secret_name(name) {
            return Err(format!("it reads the variable {name}, which looks like a secret"));
        }
        match value {
            Some(v) if mapper.store(v) != *v => {
                reads.push(key_line("env-dep", name, Some(&mapper.store(v))));
                raw_reads.push(key_line("env-dep-raw", name, Some(v)));
            }
            value => {
                let line = key_line("env-dep", name, value.as_deref());
                reads.push(line.clone());
                raw_reads.push(line);
            }
        }
    }
    reads.sort();
    raw_reads.sort();
    // a binary is linked on this machine: the linker, the platform and the files of the native libraries are in the key
    if call.test {
        text.push_str(&test_bin::link_text(&call.items, &root, &mapper)?);
    }
    let head = text.clone();
    text.extend(reads);
    let mut inputs: Vec<(String, String)> = Vec::new();
    let mut in_bytes = 0u64;
    for file in &info.files {
        let path = absolute(&root, file);
        let size = fs::metadata(&path).map_err(|e| format!("input {}: {e}", mapper.store(file)))?.len();
        if size > MOST_INPUT_BYTES {
            return Err(format!("the input {} is {size} bytes", mapper.store(file)));
        }
        let id = file_digest(&path).map_err(|e| format!("input {}: {e}", mapper.store(file)))?;
        in_bytes = in_bytes.saturating_add(size);
        inputs.push((mapper.store(&path.display().to_string()), id));
    }
    inputs.sort();
    inputs.dedup();
    let mut tail = String::new();
    for (path, id) in inputs {
        tail.push_str(&format!("input {path} {id}\n"));
    }
    // what the compile reads beside the files that rustc names
    let sources: Vec<PathBuf> = info.files.iter().map(|file| absolute(&root, file)).collect();
    tail.push_str(&unnamed::text(&unnamed::Asked { env: &config.env, items: &call.items, root: &root, cargo_home: &cargo, mapper: &mapper, sources: &sources })?);
    text.push_str(&tail);
    let key = cache::id_of(HashRole::Id, &[text.as_bytes()]);
    let cargo_key = cache::id_of(HashRole::Id, &[text.as_bytes(), format!("place cargo={cargo}\n").as_bytes()]);
    let all_key = {
        let mut raw = head;
        raw.extend(raw_reads);
        raw.push_str(&tail);
        for (name, value) in &places {
            raw.push_str(&format!("place {name}={value}\n"));
        }
        cache::id_of(HashRole::Id, &[raw.as_bytes()])
    };
    let rustc_line = version.lines().next().unwrap_or("").to_string();
    let triple = target_triple.unwrap_or(host);
    let crate_version = config.env.iter().find(|(k, _)| k == "CARGO_PKG_VERSION").map(|(_, v)| v.clone()).unwrap_or_default();
    let flags: Vec<(String, String)> = call.items.iter().filter_map(|i| Some((i.flag.clone(), i.value.clone()?))).collect();
    let (profile, target_cpu, edition) = cache_meta::profile_of(&flags);
    let registry = cache_meta::registry_source(&absolute(&root, &call.input), Path::new(&cargo));
    let in_files = u32::try_from(info.files.len()).unwrap_or(u32::MAX);
    Ok(Prepared {
        call,
        mapper,
        key,
        cargo_key,
        all_key,
        rustc_line,
        toolchain,
        triple,
        crate_version,
        in_files,
        in_bytes,
        profile,
        target_cpu,
        edition,
        registry,
        root,
        cargo_home: cargo,
        build,
        target,
    })
}

fn file_digest(path: &Path) -> io::Result<String> {
    cache::file_id(HashRole::Content, path)
}

/// `rustc --emit=dep-info=<file>` with the arguments of the compile: parsed and expanded, not compiled.
fn dep_info(program: &str, call: &Call, args: &[String], scratch: &Path) -> Result<DepInfo, String> {
    let file = scratch.join("in.d");
    let mut words: Vec<String> = Vec::new();
    for item in &call.items {
        if matches!(item.flag.as_str(), "--emit" | "--out-dir" | "--error-format" | "--json" | "--diagnostic-width" | "--color") {
            continue;
        }
        words.extend(args[item.from..item.to].iter().cloned());
    }
    words.push(format!("--emit=dep-info={}", file.display()));
    let status = Command::new(program)
        .args(&words)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("{program}: {e}"))?;
    if !status.success() {
        return Err(format!("{program} ended with {status} while it listed the inputs"));
    }
    let text = fs::read_to_string(&file).map_err(|e| format!("the list of inputs: {e}"))?;
    Ok(parse_dep_info(&text))
}

/// Runs rustc. With `capture` its messages are also kept (and still printed at once: cargo reads them
/// while the compile goes on). Returns the exit code and the messages. With `AZCI_RUSTC_MEASURE` set, the
/// call is measured (see `rustc_measure.rs`). `bytes`: the size of what the compile reads, when it is known.
fn run_real(args: &[String], extra: &[String], capture: bool, bytes: Option<u64>) -> Result<(u8, Vec<u8>), String> {
    let measure = args.get(1..).and_then(Plan::from_env);
    let added = Added::from_env(args.get(1..).unwrap_or_default());
    // a question to the compiler takes nothing
    let turn = args.iter().any(|arg| arg == "--crate-name").then(|| crate::compile_room::turn(args, bytes)).flatten();
    let done = run_real_added(args, extra, capture, measure, &added);
    if let Some(turn) = turn {
        turn.done(matches!(done, Ok((0, _))));
    }
    done
}

#[cfg(test)]
pub(crate) fn run_real_with(args: &[String], extra: &[String], capture: bool, measure: Option<Plan>) -> Result<(u8, Vec<u8>), String> {
    run_real_added(args, extra, capture, measure, &Added::default())
}

/// `run_real_with`, and the flags of `AZCI_RUSTC_FLAGS` for this crate added after the others (see `rustc_flags.rs`).
pub(crate) fn run_real_added(
    args: &[String],
    extra: &[String],
    capture: bool,
    mut measure: Option<Plan>,
    added: &Added,
) -> Result<(u8, Vec<u8>), String> {
    let (program, rest) = args.split_first().ok_or("no compiler")?;
    for note in &added.notes {
        eprintln!("AzCI: rustc flags: {note}");
    }
    let crate_name = crate_of(rest).unwrap_or_default();
    let all: Vec<String> = extra.iter().chain(&added.flags).cloned().collect();
    let extra = all.as_slice();
    if let Some(plan) = measure.as_mut() {
        plan.added(&added.flags);
    }
    let mut command = match &measure {
        Some(plan) => plan.command(program, rest, extra),
        None => {
            let mut command = match through() {
                Some(first) => {
                    let mut command = Command::new(first);
                    command.arg(program);
                    command
                }
                None => Command::new(program),
            };
            command.args(rest).args(extra);
            command
        }
    };
    crate::private::like_the_user(&mut command);
    if added.bootstrap {
        command.env("RUSTC_BOOTSTRAP", "1");
    }
    let capture = capture || added.stderr_dir.is_some();
    let code_of = |status: std::process::ExitStatus| status.code().and_then(|c| u8::try_from(c).ok()).unwrap_or(1);
    let done = |code: u8, kept: Vec<u8>| {
        if let Some(plan) = measure {
            plan.finish(code);
        }
        Ok((code, kept))
    };
    if !capture {
        let status = command.status().map_err(|e| format!("{program}: {e}"))?;
        return done(code_of(status), Vec::new());
    }
    let mut child = command.stderr(Stdio::piped()).spawn().map_err(|e| format!("{program}: {e}"))?;
    let mut kept = Vec::new();
    let mut passes = Vec::new();
    if let Some(pipe) = child.stderr.take() {
        let mut reader = BufReader::new(pipe);
        let mut line = Vec::new();
        let mut stderr = io::stderr();
        loop {
            line.clear();
            match reader.read_until(b'\n', &mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    let _ = stderr.write_all(&line);
                    let _ = stderr.flush();
                    if kept.len() <= MOST_STDERR_BYTES {
                        kept.extend_from_slice(&line);
                    }
                    // the lines of `-Ztime-passes` come after the warnings, which can fill the kept messages first
                    if added.stderr_dir.is_some() && line.starts_with(b"time:") && passes.len() <= MOST_PASSES_BYTES {
                        passes.extend_from_slice(&line);
                    }
                }
            }
        }
    }
    let status = child.wait().map_err(|e| format!("{program}: {e}"))?;
    if let Some(dir) = &added.stderr_dir {
        let file = dir.join(format!("{crate_name}.{}.stderr", std::process::id()));
        let written = fs::create_dir_all(dir).and_then(|()| fs::write(&file, &passes));
        if let Err(why) = written {
            eprintln!("AzCI: rustc flags: {}: {why}", file.display());
        }
    }
    done(code_of(status), kept)
}

/// The places of this machine and the fixed names that the files get for them, the longest last: rustc takes the last
/// `--remap-path-prefix` that fits.
fn remaps(p: &Prepared) -> Vec<(String, String)> {
    names_of(&p.root, &p.cargo_home, p.target.as_deref(), &p.build)
}

fn names_of(root: &str, cargo_home: &str, target: Option<&str>, build: &str) -> Vec<(String, String)> {
    let profile = build.rsplit('/').next().unwrap_or("build");
    let mut places = vec![(root.to_string(), "/work".to_string()), (cargo_home.to_string(), "/cargo".to_string())];
    if let Some(target) = target {
        places.push((target.to_string(), "/work/target".to_string()));
    }
    places.push((build.to_string(), format!("/work/target/{profile}")));
    places.retain(|(from, _)| from.len() > 1);
    places
}

/// The flags with the fixed names for a library that is compiled and never kept, such as one that holds C code. The crates above it are keyed
/// by its file: with the path of this checkout in it they would be other crates in every other checkout. Nothing for any other kind of crate.
fn neutral(config: &Config, args: &[String]) -> Vec<String> {
    let Ok(items) = items_of(args.get(1..).unwrap_or_default()) else { return Vec::new() };
    let value = |flag: &str| items.iter().find(|item| item.flag == flag).and_then(|item| item.value.as_deref());
    let library = matches!(value("--crate-type"), Some("lib" | "rlib")) && items.iter().filter(|item| item.flag == "--crate-type").count() == 1;
    let (Some(out_dir), Ok(root)) = (value("--out-dir").filter(|_| library), cwd_text()) else { return Vec::new() };
    let target = config.env.iter().find(|(name, _)| name == "CARGO_TARGET_DIR").map(|(_, value)| absolute(&root, value).display().to_string());
    let build = build_folder(&absolute(&root, out_dir).display().to_string());
    names_of(&root, &cargo_home(&config.env), target.as_deref(), &build).into_iter().flat_map(|(from, to)| ["--remap-path-prefix".to_string(), format!("{from}={to}")]).collect()
}

/// The flags that make the files the same for everyone: the checkout, the cargo home and the build folder have fixed names.
fn remap_flags(p: &Prepared) -> Vec<String> {
    remaps(p).into_iter().flat_map(|(from, to)| ["--remap-path-prefix".to_string(), format!("{from}={to}")]).collect()
}

/// Whether a result holds a path of this machine as it is, which a compile elsewhere would not have. A place that already has
/// its fixed name (the guest of a node sees the checkout at /work) is none.
#[cfg(test)]
fn holds_a_place(p: &Prepared, blobs: &[Vec<u8>]) -> bool {
    !held_places(p, blobs).is_empty()
}

/// The places of this machine that a result holds, by name.
fn held_places(p: &Prepared, blobs: &[Vec<u8>]) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    for (from, to) in remaps(p) {
        if from == to || !blobs.iter().any(|data| contains_bytes(data, from.as_bytes())) {
            continue;
        }
        let name = if from == p.cargo_home {
            "cargo"
        } else if from == p.root {
            "root"
        } else if p.target.as_deref() == Some(from.as_str()) {
            "target"
        } else {
            "build"
        };
        if !out.contains(&name) {
            out.push(name);
        }
    }
    out
}

/// Which place a result holds and where: the place, the file (by `names`, if given) and the bytes around it.
fn place_held(p: &Prepared, blobs: &[Vec<u8>], names: &[String]) -> Option<String> {
    let places: Vec<String> = remaps(p).into_iter().filter(|(from, to)| from != to).map(|(from, _)| from).collect();
    for (index, data) in blobs.iter().enumerate() {
        for place in &places {
            let needle = place.as_bytes();
            if needle.is_empty() {
                continue;
            }
            let Some(at) = data.windows(needle.len()).position(|w| w == needle) else { continue };
            let from = at.saturating_sub(24);
            let to = (at + needle.len() + 140).min(data.len());
            let around: String = data[from..to]
                .iter()
                .map(|&b| if (0x20..0x7f).contains(&b) { b as char } else { '.' })
                .collect();
            let file = names.get(index).map_or("a file", String::as_str);
            return Some(format!("{place} in {file} at byte {at}: {around}"));
        }
    }
    None
}

/// What a compile made, as an entry and the bytes of its files; `Err` is the reason it is not kept.
fn collect(p: &Prepared, config: &Config, stderr: &[u8], compile_ms: u64) -> Result<(Entry, Vec<Vec<u8>>), String> {
    if stderr.len() > MOST_STDERR_BYTES {
        return Err("more messages than are kept".to_string());
    }
    let out_dir = absolute(&p.root, &p.call.out_dir);
    let secrets = secret_values(&config.env);
    let mut outputs = Vec::new();
    let mut blobs = Vec::new();
    for name in p.call.outputs() {
        let path = out_dir.join(&name);
        let data = fs::read(&path).map_err(|e| format!("{name}: {e}"))?;
        if data.len() as u64 > cache::MOST_BLOB_BYTES {
            return Err(format!("{name} is {} bytes", data.len()));
        }
        let data = if name.ends_with(".d") {
            p.mapper.store(&String::from_utf8_lossy(&data)).into_bytes()
        } else {
            data
        };
        if secrets.iter().any(|s| contains_bytes(&data, s.as_bytes())) {
            return Err(format!("{name} holds the value of a secret variable"));
        }
        outputs.push(Output { name, blob: cache::blob_id(&data), size: data.len() as u64 });
        blobs.push(data);
    }
    let messages = p.mapper.store(&String::from_utf8_lossy(stderr));
    if secrets.iter().any(|s| messages.contains(s.as_str())) {
        return Err("the messages hold the value of a secret variable".to_string());
    }
    let messages = if messages.len() > MOST_STDERR_IN_ENTRY {
        let data = messages.into_bytes();
        outputs.push(Output { name: MESSAGES.to_string(), blob: cache::blob_id(&data), size: data.len() as u64 });
        blobs.push(data);
        String::new()
    } else {
        messages
    };
    let producer = Producer {
        azci: env!("CARGO_PKG_VERSION").to_string(),
        rustc: p.rustc_line.clone(),
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        // the name of a node can be a host name: an entry that may leave the machine holds none
        node: String::new(),
        at_s: crate::clock::now_s(),
    };
    let entry = Entry {
        key: p.key.clone(),
        crate_name: p.call.crate_name.clone(),
        version: p.crate_version.chars().take(64).collect(),
        target: p.triple.chars().take(64).collect(),
        toolchain: p.toolchain.clone(),
        meta: meta_of(p),
        signer: None,
        scope: config.scope.clone(),
        producer,
        outputs,
        stderr: messages,
        compile_ms,
        verified: 0,
        bad: false,
        ecosystem: cache::RUST.to_string(),
        action: String::new(),
        // the lane is the node's own word (ci.toml [cache] lane), never a variable of the job that ran the compile
        lane: crate::mesh::settings::cache_lane_setting().unwrap_or_default(),
    };
    Ok((entry, blobs))
}

/// The files that two compiles with one key made differently. The messages are no file of the compile: another order of them changes nothing.
fn differing<'a>(new: &'a Entry, old: &'a Entry) -> Vec<&'a str> {
    let files = |entry: &'a Entry| entry.outputs.iter().filter(|o| o.name != MESSAGES).map(|o| (o.name.as_str(), o.blob.as_str())).collect::<BTreeMap<_, _>>();
    let (new, old) = (files(new), files(old));
    new.keys().chain(old.keys()).filter(|name| new.get(*name) != old.get(*name)).copied().collect::<BTreeSet<_>>().into_iter().collect()
}

/// What this compile is and what it ran on, for the entry and the rows.
fn meta_of(p: &Prepared) -> Meta {
    let (cores, memory, cpu) = cache_meta::machine();
    Meta {
        profile: p.profile.clone(),
        target_cpu: p.target_cpu.clone(),
        edition: p.edition.clone(),
        in_files: p.in_files,
        in_bytes: p.in_bytes,
        cores,
        memory,
        cpu,
        registry: p.registry,
    }
}

/// One row of the log of the namespace: a compile (`hit_ms` 0) or a hit (`compile_ms` of the entry).
fn write_row(config: &Config, p: &Prepared, event: cache_meta::Event, key: &str, entry: &Entry, took_ms: u128, from: &str, kept: bool) {
    let took = u64::try_from(took_ms).unwrap_or(u64::MAX);
    let row = Row {
        event,
        at_s: crate::clock::now_s(),
        crate_name: p.call.crate_name.clone(),
        version: p.crate_version.clone(),
        key: key.to_string(),
        kept,
        compile_ms: if event == cache_meta::Event::Hit { entry.compile_ms } else { took },
        hit_ms: if event == cache_meta::Event::Hit { took } else { 0 },
        from: from.to_string(),
        out_bytes: entry.outputs.iter().map(|o| o.size).sum(),
        stderr_bytes: entry.stderr.len() as u64,
        rustc: p.rustc_line.clone(),
        target: p.triple.clone(),
        azci: env!("CARGO_PKG_VERSION").to_string(),
        meta: entry.meta.clone(),
    };
    if let Err(why) = config.meta_log().append(&row) {
        log_event(config, "error", &p.call.crate_name, 0, &why);
    }
}

/// What the compile of an entry said, with the fixed names for the places.
fn messages_of(found: &cache::Found) -> Cow<'_, str> {
    let file = found.entry.outputs.iter().zip(&found.blobs).find(|(output, _)| output.name == MESSAGES);
    file.map_or(Cow::Borrowed(found.entry.stderr.as_str()), |(_, data)| String::from_utf8_lossy(data))
}

/// Writes the files of an entry into the out folder and prints its messages.
fn replay(p: &Prepared, found: &cache::Found) -> Result<(), String> {
    // the files of an entry are the files that this compile writes: another set is a miss
    let mut held: Vec<&str> = found.entry.outputs.iter().map(|o| o.name.as_str()).filter(|name| *name != MESSAGES).collect();
    let expected = p.call.outputs();
    let mut wanted: Vec<&str> = expected.iter().map(String::as_str).collect();
    held.sort_unstable();
    wanted.sort_unstable();
    if held != wanted || found.blobs.len() != found.entry.outputs.len() {
        return Err(format!("the entry holds {} where this compile writes {}: it is compiled instead", held.join(", "), wanted.join(", ")));
    }
    let out_dir = absolute(&p.root, &p.call.out_dir);
    fs::create_dir_all(&out_dir).map_err(|e| format!("{}: {e}", out_dir.display()))?;
    for (output, data) in found.entry.outputs.iter().zip(&found.blobs).filter(|(output, _)| output.name != MESSAGES) {
        let data = if output.name.ends_with(".d") {
            p.mapper.load(&String::from_utf8_lossy(data)).into_bytes()
        } else {
            data.clone()
        };
        crate::fsio::write_whole(&out_dir.join(&output.name), &data)?;
        if p.call.test && output.name == p.call.executable() {
            test_bin::make_executable(&out_dir.join(&output.name)).map_err(|e| format!("{}: {e}", output.name))?;
        }
    }
    let messages = p.mapper.load(&messages_of(found));
    let mut stderr = io::stderr();
    let _ = stderr.write_all(messages.as_bytes());
    let _ = stderr.flush();
    Ok(())
}

/// A line of the event log: `<ms>\t<event>\t<crate>\t<ms taken>\t<note>`.
pub(crate) fn log_event(config: &Config, event: &str, crate_name: &str, took_ms: u128, note: &str) {
    let now_ms = crate::clock::now_ms();
    let note: String = note.chars().map(|c| if c == '\t' || c == '\n' { ' ' } else { c }).collect();
    // one write for the whole line: compiles that end together keep each other's lines whole
    let line = format!("{now_ms}\t{event}\t{crate_name}\t{took_ms}\t{note}\n");
    crate::fsio::append_rotating(&config.log, &line, MOST_LOG_BYTES);
}

/// Whether this hit is one of the sampled: one of `every`, by the key and the clock.
pub(crate) fn sampled(config: &Config, key: &str) -> bool {
    if config.verify_every == 0 {
        return false;
    }
    if config.verify_every == 1 {
        return true;
    }
    let nanos = crate::clock::now_ns();
    let id = cache::id_of(HashRole::Id, &[key.as_bytes(), nanos.to_string().as_bytes()]);
    let tail = id.rsplit('-').next().unwrap_or("");
    let n = u64::from_str_radix(&tail[tail.len().saturating_sub(8)..], 16).unwrap_or(1);
    n % config.verify_every == 0
}

/// Whether the compile cache is on in a call of the wrapper. It is on by default: `AZCI_RUSTC_CACHE=0` or `off` turns it off, and
/// so does a measurement alone (`AZCI_RUSTC_MEASURE` set, `AZCI_RUSTC_CACHE` not), which needs the compiler to run.
pub fn cache_enabled(get: &dyn Fn(&str) -> Option<String>) -> bool {
    match get("AZCI_RUSTC_CACHE").map(|v| v.trim().to_string()) {
        Some(v) if matches!(v.as_str(), "0" | "off") => false,
        Some(v) if !v.is_empty() => true,
        _ => get("AZCI_RUSTC_MEASURE").is_none_or(|v| matches!(v.as_str(), "" | "0" | "off")),
    }
}

/// Cargo sets `CARGO_PRIMARY_PACKAGE=1` in the environment of the compile of a package it was asked to build.
pub fn is_primary(get: &dyn Fn(&str) -> Option<String>) -> bool {
    get("CARGO_PRIMARY_PACKAGE").is_some_and(|v| v == "1")
}

/// Whether the packages that cargo was asked to build are looked up and kept like the others.
fn primary_too(get: &dyn Fn(&str) -> Option<String>) -> bool {
    get(PRIMARY_VARIABLE).is_some_and(|v| v == "1")
}

/// `0` in this variable: a test program is linked each time and never kept.
pub static TESTS_VARIABLE: &str = "AZCI_CACHE_TESTS";
/// The variable that says so.
pub static PRIMARY_VARIABLE: &str = "AZCI_CACHE_PRIMARY";
/// The variable that names the program that every compiler is started through.
pub static THROUGH_VARIABLE: &str = "AZCI_RUSTC_THROUGH";

/// The program that the compiler is started through, when the machine names one that is there.
fn through() -> Option<PathBuf> {
    std::env::var_os(THROUGH_VARIABLE).filter(|name| !name.is_empty()).map(PathBuf::from).filter(|program| program.is_absolute() && program.is_file())
}

/// What a job says of its compiles at its end, from the lines of its own log: how many the cache answered, how many ran, and why the
/// others are never kept. `None` when no compiler was asked for.
pub fn said(log: &str) -> Option<String> {
    let t = tally(log);
    let mut t = t;
    // a question to the compiler (its version, its targets) is no unit
    t.skips -= t.skip_reasons.remove("not a compile").unwrap_or(0);
    let all = t.hits + t.misses + t.skips + t.verified_ok + t.verified_bad + t.bad_keys;
    if all == 0 {
        return None;
    }
    let mut reasons: Vec<(&String, &u64)> = t.skip_reasons.iter().collect();
    reasons.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    let reasons: Vec<String> = reasons.into_iter().map(|(why, count)| {
        let why = if why == "the compile took" { "too quick for an entry" } else if why.ends_with(" ended with") { "with an error" } else { why };
        format!("{count} {why}")
    }).collect();
    let mut text = format!("rustc: {all} units, {} from the cache, {} compiled and kept", t.hits, t.misses);
    if t.skips > 0 {
        text.push_str(&format!(", {} compiled and not kept ({})", t.skips, reasons.join(", ")));
    }
    if t.verified_ok + t.verified_bad > 0 {
        text.push_str(&format!(", {} from the cache compiled again to compare, {} differed", t.verified_ok + t.verified_bad, t.verified_bad));
    }
    if t.errors > 0 {
        text.push_str(&format!(", {} entries could not be used", t.errors));
    }
    Some(text)
}

/// The wrapper, for a command line `<rustc> <arguments>`. Returns the exit code of rustc.
pub fn wrapper(args: &[String]) -> u8 {
    // a compiler that refuses LTO gets the call without it, also for the cache and the list of inputs
    let dropped = dropped_lto(args);
    let args = dropped.as_deref().unwrap_or(args);
    // the switch may be on only for the measurement: then the compiler runs as it is
    if !cache_enabled(&|name| std::env::var(name).ok()) {
        return passthrough(args);
    }
    let config = match Config::from_env() {
        Ok(config) => config,
        Err(why) => {
            eprintln!("AzCI: compile cache: {why} (compiling without it)");
            return passthrough(args);
        }
    };
    let chain = match config.chain() {
        Ok(chain) => chain,
        Err(why) => {
            eprintln!("AzCI: compile cache: {why}");
            if config.strict {
                return 2;
            }
            return passthrough(args);
        }
    };
    run_with(&config, &chain, args)
}

/// The compiler with the arguments as they came, for a call that has an argument with bytes outside UTF-8: the cache is left out, with
/// one line that says why. The exit code of the compiler.
pub fn uncached(raw: &[std::ffi::OsString]) -> u8 {
    eprintln!("AzCI: compile cache: an argument has bytes outside UTF-8 (the compiler runs with the arguments as they came)");
    let Some((program, rest)) = raw.split_first() else {
        eprintln!("AzCI: the call lacks the compiler");
        return 1;
    };
    match Command::new(program).args(rest).status() {
        Ok(status) => status.code().map_or(1, |code| code as u8),
        Err(why) => {
            eprintln!("AzCI: {}: {why}", program.to_string_lossy());
            1
        }
    }
}

fn passthrough(args: &[String]) -> u8 {
    passthrough_with(args, &[])
}

fn passthrough_with(args: &[String], extra: &[String]) -> u8 {
    match run_real(args, extra, false, None) {
        Ok((code, _)) => code,
        Err(why) => {
            eprintln!("AzCI: {why}");
            1
        }
    }
}

/// The libraries a proc macro is built as.
static MACRO_LIBRARIES: [&str; 3] = ["dylib", "so", "dll"];

/// The file next to the library of a proc macro that holds what the macro was made from: the same name with the extension `azci-key`.
fn macro_key_file(library: &Path) -> Option<PathBuf> {
    let extension = library.extension()?.to_str()?;
    MACRO_LIBRARIES.contains(&extension).then(|| library.with_extension("azci-key"))
}

/// What the proc macro in `library` was made from, when it was compiled through this wrapper.
fn macro_key(library: &Path) -> Option<String> {
    let text = fs::read_to_string(macro_key_file(library)?).ok()?;
    let key = text.trim();
    cache::valid_id(key).then(|| key.to_string())
}

/// Whether a command line (the compiler first) builds a proc macro.
fn is_macro_compile(args: &[String]) -> bool {
    items_of(args.get(1..).unwrap_or_default()).is_ok_and(|items| {
        items
            .iter()
            .any(|i| i.flag == "--crate-type" && i.value.as_deref().is_some_and(|v| v.split(',').any(|t| t == "proc-macro")))
    })
}

/// Writes the key of a proc macro next to each library the compile made of it.
fn write_macro_key(p: &Prepared) {
    let out = absolute(&p.root, &p.call.out_dir);
    let (name, extra) = (&p.call.crate_name, &p.call.extra);
    for library in [format!("lib{name}{extra}.dylib"), format!("lib{name}{extra}.so"), format!("{name}{extra}.dll")] {
        let file = out.join(library);
        let Some(key_file) = macro_key_file(&file).filter(|_| file.is_file()) else { continue };
        if let Err(why) = fs::write(&key_file, format!("{}\n", p.key)) {
            eprintln!("AzCI: compile cache: {}: {why}", key_file.display());
        }
    }
}

/// A proc macro runs on this machine, so it is compiled here and never kept. It gets the names for the places that a cached
/// library gets: the crates it expands into hold the hash of the macro crate, which covers its file names, and those would
/// differ with the checkout. Its key is written next to its library, so that a crate that uses the macro is keyed by what the
/// macro was made from and not by the bytes of a file that holds the build folder (macOS: the debug map of the linker).
fn macro_compile(config: &Config, args: &[String]) -> u8 {
    let started = Instant::now();
    let name = args.iter().position(|a| a == "--crate-name").and_then(|i| args.get(i + 1)).cloned().unwrap_or_default();
    let prepared = match prepare_for(config, args, true) {
        Ok(p) => p,
        Err(why) => {
            log_event(config, "skip", &name, started.elapsed().as_millis(), &why);
            return passthrough(args);
        }
    };
    let code = match run_real(args, &remap_flags(&prepared), false, Some(prepared.in_bytes)) {
        Ok((code, _)) => code,
        Err(why) => {
            eprintln!("AzCI: {why}");
            return 1;
        }
    };
    if code == 0 {
        write_macro_key(&prepared);
    }
    log_event(config, "skip", &name, started.elapsed().as_millis(), "crate type proc-macro");
    code
}

/// The wrapper with its stores given.
pub fn run_with(config: &Config, chain: &ChainStore, args: &[String]) -> u8 {
    let get = |name: &str| config.env.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
    if is_primary(&get) {
        // the test binary of a primary package is kept, after a green run of its tests; its other compiles are as they were
        if args.get(1..).is_some_and(test_bin::is_test_compile) {
            // a test program holds the C code of crates far below it, and the key names the nearest ones only
            if get(TESTS_VARIABLE).is_some_and(|v| v == "0") {
                log_event(config, "skip", &crate_of(&args[1..]).unwrap_or_default(), 0, "a test program");
                return passthrough(args);
            }
            return test_bin::run_test_binary(config, chain, args);
        }
        if !primary_too(&get) {
            return passthrough(args);
        }
    }
    let started = Instant::now();
    let name = args.iter().position(|a| a == "--crate-name").and_then(|i| args.get(i + 1)).cloned().unwrap_or_default();
    if is_macro_compile(args) {
        return macro_compile(config, args);
    }
    let prepared = match prepare(config, args) {
        Ok(p) => p,
        Err(why) => {
            log_event(config, "skip", &name, started.elapsed().as_millis(), &why);
            return passthrough_with(args, &neutral(config, args));
        }
    };
    let crate_name = prepared.call.crate_name.clone();
    let prepare_ms = started.elapsed().as_millis();
    let looked = Instant::now();
    let mut asked = 0;
    // the key that found the entry is the key it is kept under
    let mut found_key = prepared.key.clone();
    let mut found = None;
    let keys = [&prepared.key, &prepared.cargo_key, &prepared.all_key];
    // the three keys are asked for at the same time: a miss costs one round trip to the shared cache, where it cost three
    chain.look_ahead(&keys.map(String::as_str));
    for key in keys {
        asked += 1;
        match chain.find(key, &config.scope) {
            Ok(Some(entry)) => {
                found_key = key.clone();
                found = Some(entry);
                break;
            }
            Ok(None) => {}
            Err(why) => {
                eprintln!("AzCI: compile cache: {why}");
                log_event(config, "error", &crate_name, started.elapsed().as_millis(), &why);
                if config.strict {
                    return 2;
                }
            }
        }
    }
    let lookup_ms = looked.elapsed().as_millis();
    let laps = chain.take_times();
    // entries of the shared cache that were left out because their files take longer to fetch than they took to compile
    let slow = chain.take_notes();
    for note in &slow {
        log_event(config, "slow", &crate_name, started.elapsed().as_millis(), note);
    }
    let origin = if slow.is_empty() { "local" } else { "slow" };
    if let Some(found) = &found {
        if found.entry.bad {
            log_event(config, "bad", &crate_name, started.elapsed().as_millis(), "not deterministic: compiled");
            return passthrough(args);
        }
    }
    let verify = found.as_ref().is_some_and(|_| sampled(config, &prepared.key));
    if let Some(found) = found.as_ref().filter(|_| !verify) {
        let replayed = Instant::now();
        match replay(&prepared, found) {
            Ok(()) => {
                let replay_ms = replayed.elapsed().as_millis();
                let took = started.elapsed().as_millis();
                let saved = i128::from(found.entry.compile_ms) - took as i128;
                // where the time of the hit went, from the start of the wrapper to the files written: the parts come before `saved_ms`, which the tally reads
                let parts: String = laps.iter().map(|(name, ms)| format!(" {name}_ms={ms:.1}")).collect();
                let note = format!("from {} lookups={asked} prepare_ms={prepare_ms} lookup_ms={lookup_ms}{parts} replay_ms={replay_ms} saved_ms={saved}", found.from);
                log_event(config, "hit", &crate_name, took, &note);
                write_row(config, &prepared, cache_meta::Event::Hit, &found_key, &found.entry, took, found.class, true);
                return 0;
            }
            Err(why) => log_event(config, "error", &crate_name, started.elapsed().as_millis(), &why),
        }
    }
    // a miss, or a hit that is run again to be compared
    let compile_start = Instant::now();
    let extra = remap_flags(&prepared);
    let (code, stderr) = match run_real(args, &extra, true, Some(prepared.in_bytes)) {
        Ok(done) => done,
        Err(why) => {
            eprintln!("AzCI: {why}");
            return 1;
        }
    };
    if code != 0 {
        return code;
    }
    let compile_ms = compile_start.elapsed().as_millis();
    let (mut entry, blobs) = match collect(&prepared, config, &stderr, u64::try_from(compile_ms).unwrap_or(u64::MAX)) {
        Ok(done) => done,
        Err(why) => {
            log_event(config, "skip", &crate_name, compile_ms, &why);
            return 0;
        }
    };
    if let Some(old) = found.filter(|_| verify).map(|f| f.entry) {
        let differ = differing(&entry, &old);
        let mut kept = old.clone();
        if differ.is_empty() {
            kept.verified = kept.verified.saturating_add(1);
            log_event(config, "verify-ok", &crate_name, compile_ms, &format!("run {} of this entry", kept.verified));
        } else {
            kept.bad = true;
            log_event(config, "verify-bad", &crate_name, compile_ms, &format!("differs: {}", differ.join(" ")));
        }
        if let Err(why) = chain.update(&found_key, &kept) {
            eprintln!("AzCI: compile cache: {why}");
        }
        return 0;
    }
    // a crate that is as quick to compile as to read from the cache is not worth an entry
    if compile_ms < u128::from(config.min_compile_ms) {
        let note = format!("the compile took {compile_ms} ms, under the {} ms a hit costs: not kept", config.min_compile_ms);
        log_event(config, "skip", &crate_name, compile_ms, &note);
        write_row(config, &prepared, cache_meta::Event::Compile, &prepared.key, &entry, compile_ms, origin, false);
        return 0;
    }
    entry.compile_ms = u64::try_from(compile_ms).unwrap_or(u64::MAX);
    // files that hold a path of this machine are kept under the key that has the raw values; a crate that has none is not kept
    let held = held_places(&prepared, &blobs);
    let save_key = match held.as_slice() {
        [] => &prepared.key,
        ["cargo"] => &prepared.cargo_key,
        _ => &prepared.all_key,
    };
    let holds = if held.is_empty() {
        String::new()
    } else {
        let names: Vec<String> = entry.outputs.iter().map(|o| o.name.clone()).collect();
        format!(", holds the place {}: {}", held.join(" and "), place_held(&prepared, &blobs, &names).unwrap_or_default())
    };
    match chain.save(save_key, &entry, &blobs) {
        Ok(()) => {
            log_event(
                config,
                "miss",
                &crate_name,
                compile_ms,
                &format!("kept {} bytes{holds}", blobs.iter().map(Vec::len).sum::<usize>()),
            );
            write_row(config, &prepared, cache_meta::Event::Compile, save_key, &entry, compile_ms, origin, true);
        }
        Err(why) => {
            eprintln!("AzCI: compile cache: {why}");
            log_event(config, "error", &crate_name, compile_ms, &why);
            write_row(config, &prepared, cache_meta::Event::Compile, save_key, &entry, compile_ms, origin, false);
            if config.strict {
                return 2;
            }
        }
    }
    0
}

/// The words of the event log, summed up for `azci cache stats`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tally {
    pub hits: u64,
    pub misses: u64,
    pub skips: u64,
    pub errors: u64,
    /// Entries of the shared cache left out because their files take longer to fetch than they took to compile.
    pub slow_fetches: u64,
    pub verified_ok: u64,
    pub verified_bad: u64,
    pub bad_keys: u64,
    /// What hits saved: the compile time of the entry minus the time the hit took.
    pub saved_ms: i128,
    /// What compiles took (misses).
    pub compile_ms: u128,
    pub skip_reasons: std::collections::BTreeMap<String, u64>,
}

pub fn tally(log: &str) -> Tally {
    let mut t = Tally::default();
    for line in log.lines() {
        let parts: Vec<&str> = line.splitn(5, '\t').collect();
        let [_, event, _, took, note] = parts[..] else { continue };
        match event {
            "hit" => {
                t.hits += 1;
                if let Some(saved) = note.split("saved_ms=").nth(1).and_then(|v| v.trim().parse::<i128>().ok()) {
                    t.saved_ms += saved;
                }
            }
            "miss" => {
                t.misses += 1;
                t.compile_ms += took.parse::<u128>().unwrap_or(0);
            }
            "skip" => {
                t.skips += 1;
                let reason: String = note.split_whitespace().take(3).collect::<Vec<_>>().join(" ");
                *t.skip_reasons.entry(reason).or_insert(0) += 1;
            }
            "verify-ok" => t.verified_ok += 1,
            "verify-bad" => t.verified_bad += 1,
            "bad" => t.bad_keys += 1,
            "error" => t.errors += 1,
            "slow" => t.slow_fetches += 1,
            _ => {}
        }
    }
    t
}

/// Whether this command line is the wrapper being called by cargo: the first word is a compiler. No command of azci has such a name.
pub fn is_wrapper_call(args: &[String]) -> bool {
    let Some(first) = args.first() else { return false };
    let name = first.rsplit(['/', '\\']).next().unwrap_or(first);
    name == "rustc" || name == "rustc.exe" || name == "clippy-driver" || name == "miri"
}

/// What a compile reads without naming it to rustc.
#[path = "rustc_unnamed.rs"]
mod unnamed;

/// The test binary of a primary package: key, pending entries, promote after a green run.
#[path = "rustc_test_bin.rs"]
mod test_bin;
pub use test_bin::{new_run_id, runs_tests, settle, PENDING_VARIABLE};

#[cfg(test)]
#[path = "rustc_cache_test.rs"]
mod tests;
