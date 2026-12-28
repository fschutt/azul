//! The step cache: a step of a job that takes long (the 25 minutes of the code generator, say) keeps the files it wrote under a
//! key made of the files it reads, and a later job with the same files gets them back in a second.
//!
//! The yml holds two lines around the step:
//!
//! ```text
//! - run: azci cache step restore codegen --deps api.json --deps cargo:azul-doc --outputs target
//! - run: the long step
//! - run: azci cache step save codegen
//! ```
//!
//! * The key is the hash of the name, the repository, the scope, the platform, the bust text, the declared outputs and every
//!   file the `--deps` patterns name (path and content hash). Files under an output path are left out of the dependencies, at
//!   restore and at save, because the step rewrites them while it runs.
//! * An entry is a text (`entry.txt`: the fields, the list of dependencies and the list of output files) and the files in one
//!   container (`outputs.azs`: zstd frames of at most 1 MiB, a file after a file). The text is signed with suite 3 by the node that
//!   saved it; a reader believes it when the signer is in the key list of the network, and a run of scope `push` believes entries of
//!   scope `push` only. A run of scope `pr` reads its own scope first and then `push`, and writes `pr` only.
//! * The scope comes from the event and the ref of the run, and is `push` only when its commit is on the main branch. Entries of scope `pr` name
//!   the ref too: a pull request does not read what another one saved.
//! * Restore and save are library functions: the planner calls them with a [`StepRun`], a [`StepStore`], a [`StepTrust`] and a
//!   [`StepSigner`]. `azci cache step` is the same code for a terminal.

// The planner calls recognize, would_restore, restore, save, StepRun, ListTrust::from_keys and the stores; the command line calls the rest.
#![allow(dead_code)]

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, BufWriter, Read, Write},
    path::{Path, PathBuf},
    time::Instant,
};

use azul_crypto::{hash::HashRole, sig::VerifyKeys};

use crate::{
    cache::{self, valid_id},
    cache_meta,
    cache_trust::{self, Pool, Signing, Trust, DOMAIN_STEP},
    clock::ago,
    git::Repository,
    job_run::glob_match,
    standing::KeptFor,
};

/// The first line of the text a key is made of.
const KEY_LABEL: &str = "azci-step 1";
/// The first line of an entry.
const ENTRY_LABEL: &str = "azci-step-entry 1";
/// The first line of a record.
const RECORD_LABEL: &str = "azci-step-record 1";
/// The first bytes of an archive.
const MAGIC: &[u8; 4] = b"AZS1";
/// The size of a frame of an archive, in plain bytes.
const CHUNK: usize = 1 << 20;
/// A frame is at most this many bytes as stored: zstd packs one chunk into the chunk plus a small margin at most.
const MOST_FRAME_BYTES: usize = 2 * CHUNK;
const ZSTD_LEVEL: i32 = 3;
/// What one entry holds as stored, unless `--max-mb` lowers it: the limit of a blob of the cache.
pub const DEFAULT_MAX_BYTES: u64 = 1 << 30;
/// The most plain bytes one entry may hold, before it is packed.
const MOST_PLAIN_BYTES: u64 = 16 << 30;
/// The newest entries of one step (repository, name, scope) that stay on a machine.
const KEPT_PER_STEP: usize = 3;
/// The most files one step lists, as dependencies or as outputs.
const MOST_FILES: usize = 200_000;
/// The newest entries of one step of scope `pr` that stay, of all refs of the repository together.
const KEPT_OF_ALL_REFS: usize = 12;
/// Between the repository and the ref in an entry of scope `pr`.
const OF_REF: char = '#';
/// The longest entry text read, in bytes.
const MOST_ENTRY_BYTES: u64 = 64 << 20;
/// The longest path in an entry.
const MOST_PATH_BYTES: usize = 1024;

/// The refs whose pushes write entries of scope `push`, as globs; `AZCI_STEP_PROTECTED` replaces them.
pub static PROTECTED: [&str; 3] = ["refs/heads/main", "refs/heads/master", "refs/tags/*"];

/// The events that can write scope `push` when the ref is protected.
static PUSH_EVENTS: [&str; 3] = ["push", "workflow_dispatch", "schedule"];

/// The folders the walk of a work copy without git leaves out.
static SKIPPED_FOLDERS: [&str; 3] = [".git", "target", "node_modules"];

/// File names (lower case) that hold keys or credentials, as prefixes, and the same as suffixes.
static CREDENTIAL_PREFIXES: [&str; 6] = [".env", "id_rsa", "id_ed25519", "id_ecdsa", "id_dsa", "credentials"];
static CREDENTIAL_SUFFIXES: [&str; 3] = [".key", ".pem", ".token"];

fn io_err(path: &Path, e: impl std::fmt::Display) -> String {
    format!("{}: {e}", path.display())
}

// ---------------------------------------------------------------------------------------------------------------------------
// Scope

/// Who a run is: a push to a protected ref writes `push`; every other run writes `pr`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Scope {
    Push,
    Pr,
}

impl Scope {
    pub fn as_str(self) -> &'static str {
        match self {
            Scope::Push => "push",
            Scope::Pr => "pr",
        }
    }

    pub fn parse(text: &str) -> Result<Scope, String> {
        match text {
            "push" => Ok(Scope::Push),
            "pr" => Ok(Scope::Pr),
            other => Err(format!("the scope {other:?} is push or pr")),
        }
    }
}

/// The scope of a run from its event (`GITHUB_EVENT_NAME`) and its ref (`GITHUB_REF`).
pub fn scope_of(event: &str, git_ref: &str, protected: &[String]) -> Scope {
    if PUSH_EVENTS.contains(&event) && protected.iter().any(|pattern| glob_match(pattern, git_ref)) {
        Scope::Push
    } else {
        Scope::Pr
    }
}

/// The protected refs: the list in `text` (`AZCI_STEP_PROTECTED`, separated by commas) or [`PROTECTED`].
pub fn protected_from(text: Option<&str>) -> Vec<String> {
    match text.map(str::trim).filter(|t| !t.is_empty()) {
        Some(list) => list.split(',').map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect(),
        None => PROTECTED.iter().map(|p| p.to_string()).collect(),
    }
}

// ---------------------------------------------------------------------------------------------------------------------------
// Names and paths

/// A step name: letters, digits, dash, underscore and dot, at most 64, starting with a letter or a digit.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// A path below the checkout, with `/` between its parts. `stars` lets a pattern hold `*`.
fn clean_relative(text: &str, stars: bool) -> Result<String, String> {
    let mut trimmed = text;
    while let Some(rest) = trimmed.strip_prefix("./") {
        trimmed = rest;
    }
    let trimmed = trimmed.trim_end_matches('/');
    if trimmed.is_empty() || trimmed == "." {
        return Err("a path is empty".to_string());
    }
    let bad = trimmed.starts_with('/')
        || trimmed.contains('\\')
        || trimmed.chars().any(char::is_control)
        || (!stars && trimmed.contains('*'))
        || trimmed.as_bytes().get(1) == Some(&b':')
        || trimmed.len() > MOST_PATH_BYTES;
    if bad {
        return Err(format!("{text:?} is no path below the checkout (a relative path with / between its parts)"));
    }
    if trimmed.split('/').any(|part| part.is_empty() || part == "..") {
        return Err(format!("{text:?} leaves the checkout or has an empty part"));
    }
    Ok(trimmed.to_string())
}

fn clean_pattern(text: &str) -> Result<String, String> {
    match text.strip_prefix("cargo:") {
        Some(package) if valid_name(package) => Ok(text.to_string()),
        Some(package) => Err(format!("cargo:{package}: a package name is letters, digits, dash, underscore and dot")),
        None => clean_relative(text, true),
    }
}

/// Whether a stored path may become a file below a folder.
fn safe_relative(path: &str) -> bool {
    clean_relative(path, false).is_ok_and(|clean| clean == path)
}

fn below(folder: &str, path: &str) -> bool {
    folder.is_empty() || (path.starts_with(folder) && path[folder.len()..].starts_with('/'))
}

fn under_outputs(path: &str, outputs: &[String]) -> bool {
    outputs.iter().any(|o| path == o || below(o, path))
}

/// A pattern without a star names a file or a folder; with a star it is a glob over the whole path (a star matches any text).
fn matches(pattern: &str, path: &str) -> bool {
    if pattern.contains('*') {
        glob_match(pattern, path)
    } else {
        path == pattern || below(pattern, path)
    }
}

fn credential_name(path: &str) -> bool {
    let file = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    CREDENTIAL_PREFIXES.iter().any(|p| file.starts_with(p) && !file.ends_with(".pub")) || CREDENTIAL_SUFFIXES.iter().any(|s| file.ends_with(s))
}

fn short(id: &str) -> &str {
    crate::textfmt::id8(id.split_once('-').map_or(id, |(_, hex)| hex))
}

// ---------------------------------------------------------------------------------------------------------------------------
// The step as the yml writes it

/// What a `restore` line declares.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepSpec {
    pub name: String,
    /// Files, folders, globs and `cargo:PACKAGE`, relative to the checkout.
    pub deps: Vec<String>,
    /// Files and folders the step writes.
    pub outputs: Vec<String>,
    /// A text that is part of the key.
    pub bust: String,
    /// Output files compared by their presence when two runs are compared.
    pub volatile: Vec<String>,
    /// The most bytes one entry holds as stored.
    pub max_bytes: u64,
}

impl StepSpec {
    /// The words after `restore`: the name and the flags `--deps`, `--outputs`, `--bust`, `--volatile`, `--max-mb`; a flag that
    /// takes several values repeats.
    pub fn parse(args: &[String]) -> Result<StepSpec, String> {
        let mut spec = StepSpec { name: String::new(), deps: Vec::new(), outputs: Vec::new(), bust: String::new(), volatile: Vec::new(), max_bytes: DEFAULT_MAX_BYTES };
        let mut at = 0;
        while at < args.len() {
            let arg = args[at].as_str();
            if let Some(flag) = arg.strip_prefix("--") {
                at += 1;
                let value = args.get(at).ok_or_else(|| format!("--{flag} needs a value"))?;
                match flag {
                    "deps" => spec.deps.push(clean_pattern(value)?),
                    "outputs" => spec.outputs.push(clean_relative(value, false)?),
                    "volatile" => spec.volatile.push(clean_relative(value, true)?),
                    "bust" => {
                        if value.chars().any(char::is_control) || value.len() > MOST_PATH_BYTES {
                            return Err("--bust is one short line of text".to_string());
                        }
                        spec.bust = value.clone();
                    }
                    "max-mb" => {
                        let mb: u64 = value.parse().map_err(|_| format!("--max-mb {value:?} is no number of mebibytes"))?;
                        let most = DEFAULT_MAX_BYTES >> 20;
                        if mb == 0 || mb > most {
                            eprintln!("AzCI: step cache: --max-mb {mb} is outside 1 to {most}: {} is used", mb.clamp(1, most));
                        }
                        spec.max_bytes = mb.clamp(1, most) << 20;
                    }
                    other => return Err(format!("--{other}: not a flag of azci cache step restore")),
                }
            } else if spec.name.is_empty() {
                if !valid_name(arg) {
                    return Err(format!("{arg:?} is no step name (letters, digits, dash, underscore and dot, at most 64)"));
                }
                spec.name = arg.to_string();
            } else {
                return Err(format!("one step name, and {arg:?} is a second word"));
            }
            at += 1;
        }
        if spec.name.is_empty() {
            return Err("azci cache step restore: which step? Give its name".to_string());
        }
        if spec.deps.is_empty() {
            return Err(format!("step {}: --deps names the files the step reads", spec.name));
        }
        if spec.outputs.is_empty() {
            return Err(format!("step {}: --outputs names the files the step writes", spec.name));
        }
        spec.outputs.sort();
        spec.outputs.dedup();
        Ok(spec)
    }
}

/// A `run:` text that is a step cache line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StepLine {
    Restore(StepSpec),
    Save(String),
}

/// The words of a line as a shell reads them, for lines that are plain: quotes group, and a character that makes the shell do
/// something else (a pipe, a variable, a second command) is an error.
fn split_words(line: &str) -> Result<Vec<String>, String> {
    let mut words = Vec::new();
    let (mut word, mut in_word, mut quote) = (String::new(), false, None::<char>);
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                } else if q == '"' && (c == '$' || c == '`') {
                    return Err(format!("the character {c} inside quotes is read by the shell: write the value itself"));
                } else if q == '"' && c == '\\' && matches!(chars.peek(), Some('"' | '\\')) {
                    word.extend(chars.next());
                } else {
                    word.push(c);
                }
            }
            None => match c {
                '\'' | '"' => {
                    quote = Some(c);
                    in_word = true;
                }
                c if c.is_whitespace() => {
                    if in_word {
                        words.push(std::mem::take(&mut word));
                        in_word = false;
                    }
                }
                ';' | '|' | '&' | '<' | '>' | '$' | '`' | '(' | ')' | '{' | '}' | '\\' => {
                    return Err(format!("the character {c} makes the shell do more than run the line: write plain words"));
                }
                '#' if !in_word => break,
                _ => {
                    word.push(c);
                    in_word = true;
                }
            },
        }
    }
    if quote.is_some() {
        return Err("a quote is open at the end of the line".to_string());
    }
    if in_word {
        words.push(word);
    }
    Ok(words)
}

/// Whether the text of a `run:` is a step cache line: `None` when it is another script; the line, or why it is not usable.
/// The line has to be the only command of its step.
pub fn recognize(run: &str) -> Option<Result<StepLine, String>> {
    let lines: Vec<&str> = run.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).collect();
    let is_step = |line: &&str| {
        let mut words = line.split_whitespace();
        let program = words.next().unwrap_or("");
        (program == "azci" || program.ends_with("/azci")) && words.next() == Some("cache") && words.next() == Some("step")
    };
    if !lines.iter().any(is_step) {
        return None;
    }
    if lines.len() != 1 {
        return Some(Err("a line of azci cache step is the only command of its step".to_string()));
    }
    Some(split_words(lines[0]).and_then(|words| {
        let verb = words.get(3).map(String::as_str).unwrap_or("");
        let rest = &words[words.len().min(4)..];
        match verb {
            "restore" => StepSpec::parse(rest).map(StepLine::Restore),
            "save" => match rest {
                [name] if valid_name(name) => Ok(StepLine::Save(name.clone())),
                _ => Err("azci cache step save takes the name of the step".to_string()),
            },
            other => Err(format!("azci cache step {other}: a step of a workflow is restore or save; list and drop run in a terminal")),
        }
    }))
}

// ---------------------------------------------------------------------------------------------------------------------------
// The run

/// The run a step belongs to.
#[derive(Clone, Debug)]
pub struct StepRun {
    /// The checkout the dependencies are read from.
    pub root: PathBuf,
    pub scope: Scope,
    /// The repository: `GITHUB_REPOSITORY`, else the digest of the origin address.
    pub repo: String,
    /// Whose entries of scope `pr` the run uses, as the name of a folder ([`KeptFor::folder`]): one pull request does not read what another one saved.
    pub of_ref: String,
    /// `os-arch-cpu_class-guest` of this machine.
    pub platform: String,
    /// Steps whose restore is a miss in this run: names, or `all`.
    pub busted: Vec<String>,
    /// The values of the secret variables: a file that holds one is left out of every entry.
    pub secrets: Vec<String>,
    pub now_s: u64,
}

fn sanitize(text: &str) -> String {
    let clean: String = text.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/') { c } else { '_' }).collect();
    clean.chars().take(100).collect()
}

/// `os-arch-cpu_class-guest` of this machine. The last part stands for the engine and the shell that run a job: an entry is saved once its job
/// has passed, and what one shell calls a pass another one can call a failure.
pub fn platform_here() -> String {
    let class: String = cache_meta::machine().2.chars().map(|c| if c.is_whitespace() { '-' } else { c }).collect();
    let id = cache::id_of(HashRole::Id, &[crate::ci_cache::engine_mark().as_bytes()]);
    let hex = id.split_once('-').map_or(id.as_str(), |(_, hex)| hex);
    format!("{}-{}-{}-{}", std::env::consts::OS, std::env::consts::ARCH, class, crate::textfmt::head(hex, 12))
}

fn repo_of(get: &dyn Fn(&str) -> Option<String>, root: &Path) -> String {
    if let Some(name) = get("GITHUB_REPOSITORY").filter(|n| !n.is_empty()) {
        return sanitize(&name);
    }
    if let Ok(url) = Repository::at(root).and_then(|repository| repository.address("origin")) {
        if !url.is_empty() {
            let id = cache::id_of(HashRole::Id, &[url.as_bytes()]);
            let hex = id.split_once('-').map_or(id.as_str(), |(_, hex)| hex);
            return format!("origin-{}", &hex[..hex.len().min(12)]);
        }
    }
    sanitize(&root.file_name().map_or_else(|| "checkout".to_string(), |n| n.to_string_lossy().into_owned()))
}

impl StepRun {
    /// The run as the environment of the process says it: `GITHUB_EVENT_NAME` and `GITHUB_REF` for the scope (no event: `pr`),
    /// `AZCI_STEP_PROTECTED`, `AZCI_BUST_CACHE` (names, separated by commas) and the secret variables.
    pub fn from_env(root: &Path, get: &dyn Fn(&str) -> Option<String>, env: &[(String, String)]) -> StepRun {
        let event = get("GITHUB_EVENT_NAME").unwrap_or_default();
        let git_ref = get("GITHUB_REF").unwrap_or_default();
        let protected = protected_from(get("AZCI_STEP_PROTECTED").as_deref());
        StepRun {
            root: root.to_path_buf(),
            scope: scope_of(&event, &git_ref, &protected),
            repo: repo_of(get, root),
            of_ref: KeptFor::Unsaid.or_side(Some(&git_ref)).folder().display().to_string(),
            platform: platform_here(),
            busted: get("AZCI_BUST_CACHE").map(|t| t.split(',').map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).collect()).unwrap_or_default(),
            secrets: crate::rustc_cache::secret_values(env),
            now_s: crate::clock::now_s(),
        }
    }

    /// For a run whose standing is known. What its variables say makes nothing an entry of the main branch.
    pub fn kept_for(mut self, kept_for: &KeptFor) -> StepRun {
        if !kept_for.is_main() {
            self.scope = Scope::Pr;
        }
        self.of_ref = kept_for.folder().display().to_string();
        self
    }

    /// The repository as an entry of the scope names it: those of scope `pr` name the ref too.
    fn repo_in(&self, scope: Scope) -> String {
        match scope {
            Scope::Push => self.repo.clone(),
            Scope::Pr => format!("{}{OF_REF}{}", self.repo, self.of_ref),
        }
    }

    fn busts(&self, name: &str) -> bool {
        self.busted.iter().any(|b| b == "all" || b == name)
    }
}

// ---------------------------------------------------------------------------------------------------------------------------
// The files a step reads

/// The files of the work copy: what git lists (tracked and not ignored), or every file below the folder when there is no git.
fn list_files(root: &Path) -> Result<Vec<String>, String> {
    let mut names: BTreeSet<String> = BTreeSet::new();
    if root.join(".git").exists() {
        let list = Repository::as_the_person_sees_it(root)?.out(&["ls-files", "-z", "--cached", "--others", "--exclude-standard"])?;
        for name in list.split(|b| *b == 0).filter(|n| !n.is_empty()) {
            names.insert(String::from_utf8_lossy(name).into_owned());
        }
    } else {
        let mut folders = vec![String::new()];
        while let Some(folder) = folders.pop() {
            let at = if folder.is_empty() { root.to_path_buf() } else { root.join(&folder) };
            for item in fs::read_dir(&at).map_err(|e| io_err(&at, e))? {
                let item = item.map_err(|e| io_err(&at, e))?;
                let name = item.file_name().to_string_lossy().into_owned();
                let path = if folder.is_empty() { name.clone() } else { format!("{folder}/{name}") };
                let kind = item.file_type().map_err(|e| io_err(&item.path(), e))?;
                if kind.is_dir() {
                    if !SKIPPED_FOLDERS.contains(&name.as_str()) {
                        folders.push(path);
                    }
                } else {
                    names.insert(path);
                }
                if names.len() > MOST_FILES {
                    return Err(format!("more than {MOST_FILES} files below the checkout"));
                }
            }
        }
    }
    let mut files = Vec::new();
    for name in names {
        if name.starts_with(".azci-step-") || name.chars().any(char::is_control) {
            continue;
        }
        // a file that git lists and the work copy deleted, and a folder of a submodule, are no dependency
        if fs::symlink_metadata(root.join(&name)).is_ok_and(|m| m.is_file() || m.file_type().is_symlink()) {
            files.push(name);
        }
    }
    if files.len() > MOST_FILES {
        return Err(format!("{} files below the checkout: more than {MOST_FILES}", files.len()));
    }
    Ok(files)
}

fn file_hash(root: &Path, path: &str) -> Result<String, String> {
    let full = root.join(path);
    let meta = fs::symlink_metadata(&full).map_err(|e| io_err(&full, e))?;
    if meta.file_type().is_symlink() {
        let target = fs::read_link(&full).map_err(|e| io_err(&full, e))?;
        return Ok(cache::id_of(HashRole::Content, &[b"link:".as_slice(), target.to_string_lossy().as_bytes()]));
    }
    cache::file_id(HashRole::Content, &full).map_err(|e| io_err(&full, e))
}

/// The manifests of the checkout: the folder of each (empty for the root) and its table.
fn manifests_of(root: &Path, all: &[String]) -> Result<Vec<(String, toml::Table)>, String> {
    let mut found = Vec::new();
    for path in all.iter().filter(|p| *p == "Cargo.toml" || p.ends_with("/Cargo.toml")) {
        let full = root.join(path);
        if crate::step_place::link_on_the_way(root, path).is_some() {
            return Err(format!("{path} is reached through a link: only the files of the checkout are read"));
        }
        let text = fs::read_to_string(&full).map_err(|e| io_err(&full, e))?;
        let table: toml::Table = toml::from_str(&text).map_err(|e| format!("{path}: {e}"))?;
        found.push((path.trim_end_matches("Cargo.toml").trim_end_matches('/').to_string(), table));
    }
    Ok(found)
}

/// `rel` below `dir`, with `.` and `..` resolved; `None` when it leaves the checkout.
fn join_path(dir: &str, rel: &str) -> Option<String> {
    let mut parts: Vec<&str> = dir.split('/').filter(|s| !s.is_empty()).collect();
    for part in rel.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    Some(parts.join("/"))
}

/// The folders of the packages a manifest depends on by path (dependencies, build and dev dependencies, also under `target`).
fn dependency_folders(dir: &str, table: &toml::Table, manifests: &[(String, toml::Table)]) -> Vec<String> {
    let kinds = ["dependencies", "dev-dependencies", "build-dependencies"];
    let mut sections: Vec<&toml::Table> = Vec::new();
    for kind in kinds {
        sections.extend(table.get(kind).and_then(toml::Value::as_table));
    }
    if let Some(targets) = table.get("target").and_then(toml::Value::as_table) {
        for target in targets.values().filter_map(toml::Value::as_table) {
            for kind in kinds {
                sections.extend(target.get(kind).and_then(toml::Value::as_table));
            }
        }
    }
    // the workspace that holds this package gives `workspace = true` its path
    let workspace = manifests.iter().filter(|(d, t)| t.contains_key("workspace") && (d == dir || below(d, dir))).max_by_key(|(d, _)| d.len());
    let shared = workspace.and_then(|(d, t)| {
        let list = t.get("workspace").and_then(toml::Value::as_table)?.get("dependencies").and_then(toml::Value::as_table)?;
        Some((d.as_str(), list))
    });
    let mut folders = Vec::new();
    for section in sections {
        for (name, value) in section {
            let Some(spec) = value.as_table() else { continue };
            if let Some(path) = spec.get("path").and_then(toml::Value::as_str) {
                folders.extend(join_path(dir, path));
            } else if spec.get("workspace").and_then(toml::Value::as_bool) == Some(true) {
                if let Some((workspace_dir, list)) = shared {
                    let path = list.get(name).and_then(toml::Value::as_table).and_then(|t| t.get("path")).and_then(toml::Value::as_str);
                    folders.extend(path.and_then(|p| join_path(workspace_dir, p)));
                }
            }
        }
    }
    folders
}

/// The files a package builds from: its own folder and the folders of the packages it depends on by path (a package nested in
/// one of them belongs to itself), the manifest of the workspace, `Cargo.lock`, and the toolchain files of the root.
fn cargo_files(root: &Path, all: &[String], package: &str) -> Result<BTreeSet<String>, String> {
    let manifests = manifests_of(root, all)?;
    let named = |table: &toml::Table| table.get("package").and_then(toml::Value::as_table).and_then(|p| p.get("name")).and_then(toml::Value::as_str).map(str::to_string);
    let start = manifests
        .iter()
        .position(|(_, table)| named(table).as_deref() == Some(package))
        .ok_or_else(|| format!("cargo:{package}: no package of that name in the checkout"))?;
    let mut wanted: BTreeSet<usize> = BTreeSet::new();
    let mut queue = vec![start];
    while let Some(at) = queue.pop() {
        if !wanted.insert(at) {
            continue;
        }
        let (dir, table) = &manifests[at];
        for folder in dependency_folders(dir, table, &manifests) {
            if let Some(next) = manifests.iter().position(|(d, _)| *d == folder) {
                queue.push(next);
            }
        }
    }
    // the deepest manifest folder above a file owns it
    let mut folders: Vec<(&str, usize)> = manifests.iter().enumerate().map(|(i, (d, _))| (d.as_str(), i)).collect();
    folders.sort_by_key(|(d, _)| std::cmp::Reverse(d.len()));
    let mut files = BTreeSet::new();
    for path in all {
        let owner = folders.iter().find(|(d, _)| below(d, path)).map(|(_, i)| *i);
        if owner.is_some_and(|i| wanted.contains(&i)) {
            files.insert(path.clone());
        }
    }
    for (dir, table) in &manifests {
        if table.contains_key("workspace") {
            let manifest = if dir.is_empty() { "Cargo.toml".to_string() } else { format!("{dir}/Cargo.toml") };
            files.insert(manifest);
        }
    }
    for extra in ["Cargo.lock", "rust-toolchain", "rust-toolchain.toml", ".cargo/config.toml", ".cargo/config"] {
        if all.iter().any(|p| p == extra) {
            files.insert(extra.to_string());
        }
    }
    Ok(files)
}

/// The files the patterns name, without those under the outputs. A pattern that names no file is an error.
fn select(root: &Path, all: &[String], patterns: &[String], outputs: &[String]) -> Result<BTreeSet<String>, String> {
    let mut chosen = BTreeSet::new();
    for pattern in patterns {
        let mut found: BTreeSet<String> = match pattern.strip_prefix("cargo:") {
            Some(package) => cargo_files(root, all, package)?,
            None => all.iter().filter(|p| matches(pattern, p)).cloned().collect(),
        };
        found.retain(|p| !under_outputs(p, outputs));
        if found.is_empty() {
            return Err(format!("the pattern {pattern} matches no file"));
        }
        chosen.extend(found);
    }
    Ok(chosen)
}

/// The dependencies of a step as (path, content hash), sorted by path. Restore and save both call this, so that the two keys come
/// from the same files: those under an output path are left out.
pub fn dep_hashes(root: &Path, patterns: &[String], outputs: &[String]) -> Result<Vec<(String, String)>, String> {
    let all = list_files(root)?;
    let chosen = select(root, &all, patterns, outputs)?;
    let mut hashes = Vec::with_capacity(chosen.len());
    for path in chosen {
        let hash = file_hash(root, &path)?;
        hashes.push((path, hash));
    }
    Ok(hashes)
}

/// The text a key is made of.
pub fn key_text(name: &str, repo: &str, scope: Scope, platform: &str, bust: &str, outputs: &[String], deps: &[(String, String)]) -> String {
    let mut text = format!("{KEY_LABEL}\nname {name}\nrepo {repo}\nscope {}\nplatform {platform}\nbust {bust}\n", scope.as_str());
    let mut sorted: Vec<&String> = outputs.iter().collect();
    sorted.sort();
    for output in sorted {
        text.push_str(&format!("output {output}\n"));
    }
    for (path, hash) in deps {
        text.push_str(&format!("dep {hash} {path}\n"));
    }
    text
}

/// The key of a step: the id of the text.
pub fn key_of(text: &str) -> String {
    cache::id_of(HashRole::Id, &[text.as_bytes()])
}

fn key_for(spec: &StepSpec, run: &StepRun, scope: Scope, deps: &[(String, String)]) -> String {
    key_of(&key_text(&spec.name, &run.repo_in(scope), scope, &run.platform, &spec.bust, &spec.outputs, deps))
}

// ---------------------------------------------------------------------------------------------------------------------------
// The record: what restore knew, for save

/// What `restore` leaves for `save`: the declaration of the step and the dependencies as they were when the job began.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub name: String,
    pub repo: String,
    pub scope: Scope,
    pub platform: String,
    pub bust: String,
    pub key: String,
    pub patterns: Vec<String>,
    pub outputs: Vec<String>,
    pub volatile: Vec<String>,
    pub max_bytes: u64,
    pub deps: Vec<(String, String)>,
    /// The restore was a miss because the run said `--bust-cache`: save replaces the entry.
    pub busted: bool,
}

impl Record {
    fn new(spec: &StepSpec, run: &StepRun) -> Record {
        Record {
            name: spec.name.clone(),
            repo: run.repo_in(run.scope),
            scope: run.scope,
            platform: run.platform.clone(),
            bust: spec.bust.clone(),
            key: String::new(),
            patterns: spec.deps.clone(),
            outputs: spec.outputs.clone(),
            volatile: spec.volatile.clone(),
            max_bytes: spec.max_bytes,
            deps: Vec::new(),
            busted: false,
        }
    }

    pub fn file_name(name: &str) -> String {
        format!(".azci-step-{name}")
    }

    pub fn to_text(&self) -> String {
        let mut text = format!(
            "{RECORD_LABEL}\nname {}\nrepo {}\nscope {}\nplatform {}\nbust {}\nkey {}\nmax_bytes {}\nbusted {}\n",
            self.name,
            self.repo,
            self.scope.as_str(),
            self.platform,
            self.bust,
            self.key,
            self.max_bytes,
            u8::from(self.busted)
        );
        for p in &self.patterns {
            text.push_str(&format!("pattern {p}\n"));
        }
        for o in &self.outputs {
            text.push_str(&format!("output {o}\n"));
        }
        for v in &self.volatile {
            text.push_str(&format!("volatile {v}\n"));
        }
        for (path, hash) in &self.deps {
            text.push_str(&format!("dep {hash} {path}\n"));
        }
        text
    }

    pub fn parse(text: &str) -> Result<Record, String> {
        let mut lines = text.lines();
        if lines.next() != Some(RECORD_LABEL) {
            return Err("the record is of another version".to_string());
        }
        let mut record = Record {
            name: String::new(),
            repo: String::new(),
            scope: Scope::Pr,
            platform: String::new(),
            bust: String::new(),
            key: String::new(),
            patterns: Vec::new(),
            outputs: Vec::new(),
            volatile: Vec::new(),
            max_bytes: DEFAULT_MAX_BYTES,
            deps: Vec::new(),
            busted: false,
        };
        for line in lines {
            let (field, value) = line.split_once(' ').unwrap_or((line, ""));
            match field {
                "name" => record.name = value.to_string(),
                "repo" => record.repo = value.to_string(),
                "scope" => record.scope = Scope::parse(value)?,
                "platform" => record.platform = value.to_string(),
                "bust" => record.bust = value.to_string(),
                "key" => record.key = value.to_string(),
                "max_bytes" => record.max_bytes = value.parse().map_err(|_| "max_bytes is no number".to_string())?,
                "busted" => record.busted = value == "1",
                "pattern" => record.patterns.push(value.to_string()),
                "output" => record.outputs.push(value.to_string()),
                "volatile" => record.volatile.push(value.to_string()),
                "dep" => {
                    let (hash, path) = value.split_once(' ').ok_or("a dep line has a hash and a path")?;
                    record.deps.push((path.to_string(), hash.to_string()));
                }
                _ => {}
            }
        }
        if !valid_name(&record.name) || (!record.key.is_empty() && !valid_id(&record.key)) {
            return Err("the record holds no valid step name or key".to_string());
        }
        if record.outputs.iter().any(|o| !safe_relative(o)) {
            return Err("the record names an output that is no path below the checkout".to_string());
        }
        Ok(record)
    }

    /// Writes the record as `.azci-step-NAME` in `dir`.
    pub fn write(&self, dir: &Path) -> Result<PathBuf, String> {
        let path = dir.join(Record::file_name(&self.name));
        fs::write(&path, self.to_text()).map_err(|e| io_err(&path, e))?;
        Ok(path)
    }

    pub fn read(dir: &Path, name: &str) -> Result<Record, String> {
        let path = dir.join(Record::file_name(name));
        let text = fs::read_to_string(&path).map_err(|_| format!("no record of step {name} in {}: restore it before it is saved", dir.display()))?;
        Record::parse(&text).map_err(|why| io_err(&path, why))
    }
}

// ---------------------------------------------------------------------------------------------------------------------------
// The entry

/// One output file of an entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileInfo {
    pub path: String,
    pub hash: String,
    pub size: u64,
    pub mode: u32,
}

/// What is kept for one key: who saved it, what it was made of and which files it holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepEntry {
    pub name: String,
    pub repo: String,
    pub scope: Scope,
    pub platform: String,
    pub bust: String,
    pub key: String,
    pub saved_s: u64,
    /// The id of the key that signed the entry.
    pub signer: String,
    pub outputs: Vec<String>,
    /// The id and the size of `outputs.azs`.
    pub archive: String,
    pub archive_bytes: u64,
    pub deps: Vec<(String, String)>,
    pub files: Vec<FileInfo>,
    /// How many repeat runs made the same files; not signed.
    pub verified: u32,
    /// Two runs made different files for the key; not signed.
    pub bad: bool,
    pub sig: String,
}

impl StepEntry {
    /// The bytes the signature covers: every field that says what the entry is, but not `verified` and `bad`, which change.
    pub fn signed_text(&self) -> Vec<u8> {
        let mut text = format!(
            "{ENTRY_LABEL}\nname {}\nrepo {}\nscope {}\nplatform {}\nbust {}\nkey {}\nsaved_s {}\nsigner {}\narchive {} {}\n",
            self.name,
            self.repo,
            self.scope.as_str(),
            self.platform,
            self.bust,
            self.key,
            self.saved_s,
            self.signer,
            self.archive,
            self.archive_bytes
        );
        for output in &self.outputs {
            text.push_str(&format!("output {output}\n"));
        }
        for (path, hash) in &self.deps {
            text.push_str(&format!("dep {hash} {path}\n"));
        }
        for f in &self.files {
            text.push_str(&format!("file {} {} {:o} {}\n", f.hash, f.size, f.mode, f.path));
        }
        text.into_bytes()
    }

    pub fn to_text(&self) -> String {
        let mut text = String::from_utf8_lossy(&self.signed_text()).into_owned();
        text.push_str(&format!("verified {}\nbad {}\nsig {}\n", self.verified, u8::from(self.bad), self.sig));
        text
    }

    pub fn parse(text: &str) -> Result<StepEntry, String> {
        let mut lines = text.lines();
        if lines.next() != Some(ENTRY_LABEL) {
            return Err("the entry is of another version".to_string());
        }
        let mut e = StepEntry {
            name: String::new(),
            repo: String::new(),
            scope: Scope::Pr,
            platform: String::new(),
            bust: String::new(),
            key: String::new(),
            saved_s: 0,
            signer: String::new(),
            outputs: Vec::new(),
            archive: String::new(),
            archive_bytes: 0,
            deps: Vec::new(),
            files: Vec::new(),
            verified: 0,
            bad: false,
            sig: String::new(),
        };
        let number = |value: &str, what: &str| value.parse::<u64>().map_err(|_| format!("{what} is no number"));
        for line in lines {
            let (field, value) = line.split_once(' ').unwrap_or((line, ""));
            match field {
                "name" => e.name = value.to_string(),
                "repo" => e.repo = value.to_string(),
                "scope" => e.scope = Scope::parse(value)?,
                "platform" => e.platform = value.to_string(),
                "bust" => e.bust = value.to_string(),
                "key" => e.key = value.to_string(),
                "saved_s" => e.saved_s = number(value, "saved_s")?,
                "signer" => e.signer = value.to_string(),
                "archive" => {
                    let (id, bytes) = value.split_once(' ').ok_or("the archive line has an id and a size")?;
                    e.archive = id.to_string();
                    e.archive_bytes = number(bytes, "the archive size")?;
                }
                "output" => e.outputs.push(value.to_string()),
                "dep" => {
                    let (hash, path) = value.split_once(' ').ok_or("a dep line has a hash and a path")?;
                    e.deps.push((path.to_string(), hash.to_string()));
                }
                "file" => {
                    let mut parts = value.splitn(4, ' ');
                    let (hash, size, mode, path) = (parts.next(), parts.next(), parts.next(), parts.next());
                    let (Some(hash), Some(size), Some(mode), Some(path)) = (hash, size, mode, path) else {
                        return Err("a file line has a hash, a size, a mode and a path".to_string());
                    };
                    let mode = u32::from_str_radix(mode, 8).map_err(|_| "a file mode is no octal number".to_string())?;
                    e.files.push(FileInfo { path: path.to_string(), hash: hash.to_string(), size: number(size, "a file size")?, mode });
                }
                "verified" => e.verified = u32::try_from(number(value, "verified")?).unwrap_or(u32::MAX),
                "bad" => e.bad = value == "1",
                "sig" => e.sig = value.to_string(),
                _ => {}
            }
        }
        if !valid_name(&e.name) || !valid_id(&e.key) || !valid_id(&e.archive) {
            return Err("the entry has no valid name, key or archive id".to_string());
        }
        if e.sig.is_empty() || e.signer.is_empty() {
            return Err("the entry has no signature".to_string());
        }
        if e.files.iter().any(|f| !safe_relative(&f.path)) || e.outputs.iter().any(|o| !safe_relative(o)) {
            return Err("the entry names a file that is no path below the checkout".to_string());
        }
        Ok(e)
    }
}

// ---------------------------------------------------------------------------------------------------------------------------
// The archive

fn put_u32(out: &mut impl Write, n: u32) -> io::Result<()> {
    out.write_all(&n.to_le_bytes())
}

fn put_u64(out: &mut impl Write, n: u64) -> io::Result<()> {
    out.write_all(&n.to_le_bytes())
}

fn get_u32(input: &mut impl Read) -> io::Result<u32> {
    let mut b = [0u8; 4];
    input.read_exact(&mut b)?;
    Ok(u32::from_le_bytes(b))
}

fn get_u64(input: &mut impl Read) -> io::Result<u64> {
    let mut b = [0u8; 8];
    input.read_exact(&mut b)?;
    Ok(u64::from_le_bytes(b))
}

/// Writes the files of `files` (read below `root`) into one container: the magic, then for each file a 1, the path, the mode, the
/// size and the zstd frames (stored length, plain length, bytes), and a 0 at the end.
fn write_archive(root: &Path, files: &[FileInfo], to: &Path) -> Result<(), String> {
    let fail = |e: io::Error| io_err(to, e);
    let mut out = BufWriter::new(fs::File::create(to).map_err(fail)?);
    out.write_all(MAGIC).map_err(fail)?;
    let mut packer = zstd::bulk::Compressor::new(ZSTD_LEVEL).map_err(|e| format!("zstd: {e}"))?;
    let mut buffer = vec![0u8; CHUNK];
    for f in files {
        let full = root.join(&f.path);
        out.write_all(&[1]).map_err(fail)?;
        put_u32(&mut out, u32::try_from(f.path.len()).map_err(|_| "a path is too long".to_string())?).map_err(fail)?;
        out.write_all(f.path.as_bytes()).map_err(fail)?;
        put_u32(&mut out, f.mode).map_err(fail)?;
        put_u64(&mut out, f.size).map_err(fail)?;
        let mut file = fs::File::open(&full).map_err(|e| io_err(&full, e))?;
        let mut left = f.size;
        while left > 0 {
            let want = usize::try_from(left.min(CHUNK as u64)).unwrap_or(CHUNK);
            file.read_exact(&mut buffer[..want]).map_err(|_| format!("{} changed while it was read", f.path))?;
            let stored = packer.compress(&buffer[..want]).map_err(|e| format!("zstd: {e}"))?;
            put_u32(&mut out, u32::try_from(stored.len()).map_err(|_| "a frame is too long".to_string())?).map_err(fail)?;
            put_u32(&mut out, want as u32).map_err(fail)?;
            out.write_all(&stored).map_err(fail)?;
            left -= want as u64;
        }
    }
    out.write_all(&[0]).map_err(fail)?;
    out.flush().map_err(fail)
}

/// Reads an archive into `into`, file after file as the entry lists them, and checks the size and the hash of each.
fn unpack(archive: &Path, into: &Path, entry: &StepEntry) -> Result<(), String> {
    let fail = |e: io::Error| io_err(archive, e);
    let mut input = io::BufReader::new(fs::File::open(archive).map_err(fail)?);
    let mut magic = [0u8; 4];
    input.read_exact(&mut magic).map_err(fail)?;
    if &magic != MAGIC {
        return Err("the archive is of another format".to_string());
    }
    let mut unpacker = zstd::bulk::Decompressor::new().map_err(|e| format!("zstd: {e}"))?;
    for expected in &entry.files {
        let mut kind = [0u8; 1];
        input.read_exact(&mut kind).map_err(fail)?;
        if kind[0] != 1 {
            return Err(format!("the archive ends before {}", expected.path));
        }
        let path_len = get_u32(&mut input).map_err(fail)? as usize;
        if path_len > MOST_PATH_BYTES {
            return Err("the archive holds a path longer than any path".to_string());
        }
        let mut path = vec![0u8; path_len];
        input.read_exact(&mut path).map_err(fail)?;
        let mode = get_u32(&mut input).map_err(fail)?;
        let size = get_u64(&mut input).map_err(fail)?;
        if path != expected.path.as_bytes() || size != expected.size || mode != expected.mode {
            return Err(format!("the archive holds {} where the entry lists {}", String::from_utf8_lossy(&path), expected.path));
        }
        let target = into.join(&expected.path);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|e| io_err(parent, e))?;
        }
        let mut file = BufWriter::new(fs::File::create(&target).map_err(|e| io_err(&target, e))?);
        let mut left = size;
        while left > 0 {
            let (stored_len, plain_len) = (get_u32(&mut input).map_err(fail)? as usize, get_u32(&mut input).map_err(fail)? as usize);
            if stored_len > MOST_FRAME_BYTES || plain_len > CHUNK || plain_len as u64 > left || plain_len == 0 {
                return Err(format!("{}: a frame of the archive has a length that no frame has", expected.path));
            }
            let mut stored = vec![0u8; stored_len];
            input.read_exact(&mut stored).map_err(fail)?;
            let plain = unpacker.decompress(&stored, plain_len).map_err(|e| format!("{}: a frame does not unpack ({e})", expected.path))?;
            if plain.len() != plain_len {
                return Err(format!("{}: a frame holds {} bytes where it says {plain_len}", expected.path, plain.len()));
            }
            file.write_all(&plain).map_err(|e| io_err(&target, e))?;
            left -= plain_len as u64;
        }
        file.flush().map_err(|e| io_err(&target, e))?;
        drop(file);
        let hash = cache::file_id(HashRole::Content, &target).map_err(|e| io_err(&target, e))?;
        if hash != expected.hash {
            return Err(format!("{} does not match its hash", expected.path));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&target, fs::Permissions::from_mode(expected.mode & 0o777)).map_err(|e| io_err(&target, e))?;
        }
    }
    let mut end = [0u8; 1];
    input.read_exact(&mut end).map_err(fail)?;
    if end[0] != 0 {
        return Err("the archive holds more files than the entry lists".to_string());
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------------------
// Signing and trust, as the library takes them

/// What signs an entry: the key of this node.
pub trait StepSigner {
    fn key_id(&self) -> String;
    /// The signature of the text, in hex.
    fn sign(&self, text: &[u8]) -> Result<String, String>;
}

/// Whose entries a reader believes, and how it checks a signature.
pub trait StepTrust {
    /// Whether the key may vouch for entries (it is in the key list of the network, or it is the key of this node).
    fn believes(&self, key_id: &str) -> bool;
    fn verify(&self, key_id: &str, text: &[u8], sig_hex: &str) -> Result<(), String>;
}

/// The key of this node as a signer: a key file read here, or the signer process behind a socket.
pub struct NodeSigner {
    how: HowSigned,
}

enum HowSigned {
    Key(Signing),
    /// The signer process; the key id is asked once.
    Remote(crate::cache_signer::Remote, String),
}

impl NodeSigner {
    pub fn new(signing: Signing) -> NodeSigner {
        NodeSigner { how: HowSigned::Key(signing) }
    }

    /// A signer that signs through the process at the socket of `remote`.
    pub fn remote(remote: crate::cache_signer::Remote) -> Result<NodeSigner, String> {
        let id = remote.key_id()?;
        Ok(NodeSigner { how: HowSigned::Remote(remote, id) })
    }

    /// The signer behind `AZCI_CACHE_SIGNER_SOCKET` when it is set, else the key file of this machine; `None` when the machine has neither.
    pub fn from_env(get: &dyn Fn(&str) -> Option<String>) -> Result<Option<NodeSigner>, String> {
        if let Some(socket) = crate::cache_signer::socket_path(get) {
            return NodeSigner::remote(crate::cache_signer::Remote::new(socket)).map(Some);
        }
        let Some(path) = cache_trust::sign_key_path(get) else { return Ok(None) };
        Ok(cache_trust::load_signing(&path)?.map(NodeSigner::new))
    }

    /// The public keys of this signer: what a reader needs to believe the entries it signs.
    pub fn verify_keys(&self) -> Result<VerifyKeys, String> {
        match &self.how {
            HowSigned::Key(signing) => Ok(signing.verify_keys()),
            HowSigned::Remote(remote, _) => remote.public_keys(),
        }
    }
}

impl StepSigner for NodeSigner {
    fn key_id(&self) -> String {
        match &self.how {
            HowSigned::Key(signing) => signing.key_id().to_string(),
            HowSigned::Remote(_, id) => id.clone(),
        }
    }

    fn sign(&self, text: &[u8]) -> Result<String, String> {
        match &self.how {
            HowSigned::Key(signing) => cache_trust::sign_bytes(signing, DOMAIN_STEP, text),
            HowSigned::Remote(remote, _) => remote.sign_step(text),
        }
    }
}

/// The key of this node and the keys that are listed: the keys of the pool list, or the keys of the members of the current list
/// of the network.
pub struct ListTrust {
    own: Option<(String, VerifyKeys)>,
    listed: Result<BTreeMap<String, VerifyKeys>, String>,
}

impl ListTrust {
    pub fn new(own: Option<VerifyKeys>, pool: Result<Pool, String>) -> ListTrust {
        let listed = pool.map(|pool| pool.ids().into_iter().filter_map(|id| pool.key(&id).cloned().map(|keys| (id, keys))).collect());
        ListTrust { own: own.map(|keys| (keys.bundle_id().to_hex(), keys)), listed }
    }

    /// The verify keys of the members of the current list of the network (`mesh::net::members::member_verify_keys`) and the key
    /// of this node.
    pub fn from_keys(own: Option<VerifyKeys>, members: Vec<VerifyKeys>) -> ListTrust {
        let listed = Ok(members.into_iter().map(|keys| (keys.bundle_id().to_hex(), keys)).collect());
        ListTrust { own: own.map(|keys| (keys.bundle_id().to_hex(), keys)), listed }
    }

    /// The keys of the pool list that may vouch for a step: the entry of a step has one signature, so a list that asks for more hosts than
    /// one vouches for none, and only the key of this machine is believed.
    fn alone(trust: &Trust) -> Result<Pool, String> {
        let pool = trust.pool()?;
        let hosts = trust.quorum_for(&pool);
        if hosts > 1 {
            return Err(format!("the pool list asks for {hosts} hosts that agree, and the entry of a step has one signature"));
        }
        Ok(pool)
    }

    /// The key file of this machine and the pool list of the cache folder (`AZCI_CACHE_POOL_LIST`, else `pool-list` in `dir`).
    pub fn from_env(get: &dyn Fn(&str) -> Option<String>, dir: &Path) -> ListTrust {
        let own = NodeSigner::from_env(get).ok().flatten().and_then(|signer| signer.verify_keys().ok());
        ListTrust::new(own, ListTrust::alone(&Trust::from_get(get, dir)))
    }

    fn keys(&self, key_id: &str) -> Result<&VerifyKeys, String> {
        if let Some((id, keys)) = &self.own {
            if id == key_id {
                return Ok(keys);
            }
        }
        match &self.listed {
            Ok(listed) => listed.get(key_id).ok_or_else(|| format!("the signer {} is not in the key list", short(key_id))),
            Err(why) => Err(format!("the signer {} is not this node, and the key list is missing ({why})", short(key_id))),
        }
    }
}

impl StepTrust for ListTrust {
    fn believes(&self, key_id: &str) -> bool {
        self.keys(key_id).is_ok()
    }

    fn verify(&self, key_id: &str, text: &[u8], sig_hex: &str) -> Result<(), String> {
        cache_trust::check_bytes(self.keys(key_id)?, DOMAIN_STEP, text, sig_hex)
    }
}

// ---------------------------------------------------------------------------------------------------------------------------
// Stores

/// Where entries are kept: this machine, and the machines of the mesh.
pub trait StepStore {
    /// The entry of a key, as the store holds it (not checked).
    fn entry(&self, scope: Scope, key: &str) -> Result<Option<StepEntry>, String>;
    /// The archive of an entry as a file: the stored file, or a copy written below `scratch`.
    fn archive(&self, scope: Scope, key: &str, scratch: &Path) -> Result<PathBuf, String>;
    /// Keeps an entry and its archive (the file is moved or copied).
    fn put(&self, entry: &StepEntry, archive: &Path) -> Result<(), String>;
    /// The newest entry of a step.
    fn newest(&self, repo: &str, name: &str, scope: Scope) -> Result<Option<StepEntry>, String>;
    fn list(&self) -> Result<Vec<StepEntry>, String>;
    /// Removes the entries of a step of a repository, of one scope or both; the number removed.
    fn remove(&self, repo: &str, name: &str, scope: Option<Scope>) -> Result<usize, String>;
    /// Counts a repeat run (`verified_add`) or marks the entry as not reproducible.
    fn mark(&self, scope: Scope, key: &str, verified_add: u32, bad: bool) -> Result<(), String>;
    /// Whether this machine holds the entry itself.
    fn keeps(&self, scope: Scope, key: &str) -> bool;
    /// A folder for files that come and go.
    fn scratch(&self) -> PathBuf;
}

/// Entries in the cache folder of this machine: `step/<scope>/<key>/entry.txt` and `outputs.azs`.
pub struct LocalStepStore {
    base: PathBuf,
}

impl LocalStepStore {
    pub fn open(cache_dir: &Path) -> LocalStepStore {
        LocalStepStore { base: cache_dir.join("step") }
    }

    fn folder(&self, scope: Scope, key: &str) -> Result<PathBuf, String> {
        if !valid_id(key) {
            return Err(format!("{key:?} is no key"));
        }
        Ok(self.base.join(scope.as_str()).join(key))
    }

    fn read(&self, scope: Scope, key: &str) -> Result<Option<StepEntry>, String> {
        let path = self.folder(scope, key)?.join("entry.txt");
        let file = match fs::File::open(&path) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(io_err(&path, e)),
        };
        let mut text = String::new();
        file.take(MOST_ENTRY_BYTES + 1).read_to_string(&mut text).map_err(|e| io_err(&path, e))?;
        if text.len() as u64 > MOST_ENTRY_BYTES {
            return Err(io_err(&path, "longer than any entry"));
        }
        StepEntry::parse(&text).map(Some).map_err(|why| io_err(&path, why))
    }

    fn all(&self) -> Vec<StepEntry> {
        let mut found = Vec::new();
        for scope in [Scope::Push, Scope::Pr] {
            let Ok(items) = fs::read_dir(self.base.join(scope.as_str())) else { continue };
            for item in items.flatten() {
                let name = item.file_name().to_string_lossy().into_owned();
                if let Ok(Some(entry)) = self.read(scope, &name) {
                    found.push(entry);
                }
            }
        }
        found.sort_by(|a, b| b.saved_s.cmp(&a.saved_s).then_with(|| a.key.cmp(&b.key)));
        found
    }

    fn drop_folder(&self, scope: Scope, key: &str) -> usize {
        match self.folder(scope, key) {
            Ok(folder) => usize::from(fs::remove_dir_all(folder).is_ok()),
            Err(_) => 0,
        }
    }
}

impl StepStore for LocalStepStore {
    fn entry(&self, scope: Scope, key: &str) -> Result<Option<StepEntry>, String> {
        self.read(scope, key)
    }

    fn archive(&self, scope: Scope, key: &str, _scratch: &Path) -> Result<PathBuf, String> {
        let path = self.folder(scope, key)?.join("outputs.azs");
        if path.is_file() {
            Ok(path)
        } else {
            Err(io_err(&path, "this machine holds no archive of the entry"))
        }
    }

    fn put(&self, entry: &StepEntry, archive: &Path) -> Result<(), String> {
        let target = self.folder(entry.scope, &entry.key)?;
        let stage = self.base.join(format!("tmp-{}-{}", std::process::id(), short(&entry.key)));
        let _ = fs::remove_dir_all(&stage);
        fs::create_dir_all(&stage).map_err(|e| io_err(&stage, e))?;
        fs::write(stage.join("entry.txt"), entry.to_text()).map_err(|e| io_err(&stage, e))?;
        let stored = stage.join("outputs.azs");
        if fs::rename(archive, &stored).is_err() {
            fs::copy(archive, &stored).map_err(|e| io_err(archive, e))?;
        }
        let _ = fs::remove_dir_all(&target);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|e| io_err(parent, e))?;
        }
        fs::rename(&stage, &target).map_err(|e| io_err(&target, e))?;
        // the newest entries of the step stay
        let same: Vec<StepEntry> = self.all().into_iter().filter(|e| e.repo == entry.repo && e.name == entry.name && e.scope == entry.scope).collect();
        for old in same.iter().filter(|e| e.key != entry.key).skip(KEPT_PER_STEP - 1) {
            self.drop_folder(old.scope, &old.key);
        }
        let whole = |repo: &str| repo.split(OF_REF).next().unwrap_or(repo).to_string();
        let of_refs: Vec<StepEntry> = self.all().into_iter().filter(|e| e.scope == Scope::Pr && e.name == entry.name && whole(&e.repo) == whole(&entry.repo)).collect();
        for old in of_refs.iter().filter(|e| e.key != entry.key).skip(KEPT_OF_ALL_REFS - 1) {
            self.drop_folder(old.scope, &old.key);
        }
        Ok(())
    }

    fn newest(&self, repo: &str, name: &str, scope: Scope) -> Result<Option<StepEntry>, String> {
        Ok(self.all().into_iter().find(|e| e.repo == repo && e.name == name && e.scope == scope))
    }

    fn list(&self) -> Result<Vec<StepEntry>, String> {
        Ok(self.all())
    }

    fn remove(&self, repo: &str, name: &str, scope: Option<Scope>) -> Result<usize, String> {
        let mut removed = 0;
        for entry in self.all().into_iter().filter(|e| (e.repo == repo || e.repo.strip_prefix(repo).is_some_and(|rest| rest.starts_with(OF_REF))) && e.name == name && scope.is_none_or(|s| s == e.scope)) {
            removed += self.drop_folder(entry.scope, &entry.key);
        }
        Ok(removed)
    }

    fn mark(&self, scope: Scope, key: &str, verified_add: u32, bad: bool) -> Result<(), String> {
        let Some(mut entry) = self.read(scope, key)? else { return Err(format!("no entry {key} to mark")) };
        entry.verified = entry.verified.saturating_add(verified_add);
        entry.bad = entry.bad || bad;
        let path = self.folder(scope, key)?.join("entry.txt");
        let temp = path.with_extension("tmp");
        fs::write(&temp, entry.to_text()).map_err(|e| io_err(&temp, e))?;
        fs::rename(&temp, &path).map_err(|e| io_err(&path, e))
    }

    fn keeps(&self, scope: Scope, key: &str) -> bool {
        self.folder(scope, key).is_ok_and(|f| f.join("entry.txt").is_file() && f.join("outputs.azs").is_file())
    }

    fn scratch(&self) -> PathBuf {
        self.base.join("scratch")
    }
}

/// This machine first, then the peers in order. An entry a peer gave is kept on this machine after it was checked and unpacked.
pub struct ChainStepStore {
    local: LocalStepStore,
    peers: Vec<Box<dyn StepStore>>,
}

impl ChainStepStore {
    pub fn open(cache_dir: &Path, peers: Vec<Box<dyn StepStore>>) -> ChainStepStore {
        ChainStepStore { local: LocalStepStore::open(cache_dir), peers }
    }
}

impl StepStore for ChainStepStore {
    fn entry(&self, scope: Scope, key: &str) -> Result<Option<StepEntry>, String> {
        if let Some(entry) = self.local.entry(scope, key)? {
            return Ok(Some(entry));
        }
        for peer in &self.peers {
            if let Ok(Some(entry)) = peer.entry(scope, key) {
                return Ok(Some(entry));
            }
        }
        Ok(None)
    }

    fn archive(&self, scope: Scope, key: &str, scratch: &Path) -> Result<PathBuf, String> {
        if self.local.keeps(scope, key) {
            return self.local.archive(scope, key, scratch);
        }
        let mut last = format!("no machine holds the archive of {key}");
        for peer in &self.peers {
            match peer.archive(scope, key, scratch) {
                Ok(path) => return Ok(path),
                Err(why) => last = why,
            }
        }
        Err(last)
    }

    fn put(&self, entry: &StepEntry, archive: &Path) -> Result<(), String> {
        self.local.put(entry, archive)
    }

    fn newest(&self, repo: &str, name: &str, scope: Scope) -> Result<Option<StepEntry>, String> {
        self.local.newest(repo, name, scope)
    }

    fn list(&self) -> Result<Vec<StepEntry>, String> {
        self.local.list()
    }

    fn remove(&self, repo: &str, name: &str, scope: Option<Scope>) -> Result<usize, String> {
        self.local.remove(repo, name, scope)
    }

    fn mark(&self, scope: Scope, key: &str, verified_add: u32, bad: bool) -> Result<(), String> {
        self.local.mark(scope, key, verified_add, bad)
    }

    fn keeps(&self, scope: Scope, key: &str) -> bool {
        self.local.keeps(scope, key)
    }

    fn scratch(&self) -> PathBuf {
        self.local.scratch()
    }
}

// ---------------------------------------------------------------------------------------------------------------------------
// Restore

/// What a restore came to.
#[derive(Clone, Debug)]
pub struct Restored {
    pub hit: bool,
    pub key: String,
    /// The scope of the entry on a hit, else the scope of the run.
    pub scope: Scope,
    /// Why there was no hit; the line of a hit.
    pub reason: String,
    /// The files put in place, relative to the output folder.
    pub files: Vec<String>,
    pub record: Record,
    /// The one line to print.
    pub line: String,
}

impl Restored {
    pub fn outputs(&self) -> &[String] {
        &self.record.outputs
    }
}

fn miss_line(name: &str, reason: &str) -> String {
    format!("azci step-cache: {name}: miss: {reason}")
}

/// The reason an entry is not used, or `Ok` when it is the entry of the key.
fn check_entry(entry: &StepEntry, spec: &StepSpec, run: &StepRun, scope: Scope, key: &str, trust: &dyn StepTrust) -> Result<(), String> {
    if entry.bad {
        return Err("the entry is marked as not reproducible".to_string());
    }
    let same = entry.key == key
        && entry.scope == scope
        && entry.name == spec.name
        && entry.repo == run.repo_in(scope)
        && entry.platform == run.platform
        && entry.bust == spec.bust
        && entry.outputs == spec.outputs;
    if !same {
        return Err("the entry says it is for another key".to_string());
    }
    if key_of(&key_text(&entry.name, &entry.repo, entry.scope, &entry.platform, &entry.bust, &entry.outputs, &entry.deps)) != key {
        return Err("the dependencies of the entry do not make its key".to_string());
    }
    if !trust.believes(&entry.signer) {
        return Err(format!("the signer {} is not in the key list", short(&entry.signer)));
    }
    trust.verify(&entry.signer, &entry.signed_text(), &entry.sig).map_err(|why| format!("the entry of signer {} is refused: {why}", short(&entry.signer)))
}

/// The files that differ between two lists of dependencies, as sentences.
fn changes(old: &[(String, String)], new: &[(String, String)]) -> Vec<String> {
    let before: BTreeMap<&str, &str> = old.iter().map(|(p, h)| (p.as_str(), h.as_str())).collect();
    let now: BTreeMap<&str, &str> = new.iter().map(|(p, h)| (p.as_str(), h.as_str())).collect();
    let mut found = Vec::new();
    for (path, hash) in &now {
        match before.get(path) {
            None => found.push(format!("{path} was added")),
            Some(old_hash) if old_hash != hash => found.push(format!("{path} changed")),
            Some(_) => {}
        }
    }
    for path in before.keys().filter(|p| !now.contains_key(*p)) {
        found.push(format!("{path} was removed"));
    }
    found
}

fn scopes_read(scope: Scope) -> Vec<Scope> {
    match scope {
        Scope::Push => vec![Scope::Push],
        Scope::Pr => vec![Scope::Pr, Scope::Push],
    }
}

/// Why there is no entry for the key: what changed since the newest entry of the step.
fn reason_for_miss(spec: &StepSpec, run: &StepRun, store: &dyn StepStore, deps: &[(String, String)]) -> String {
    if run.scope == Scope::Push {
        let pr_key = key_for(spec, run, Scope::Pr, deps);
        if store.entry(Scope::Pr, &pr_key).ok().flatten().is_some() {
            return "an entry of scope pr is not used by a push run".to_string();
        }
    }
    let newest = scopes_read(run.scope).into_iter().find_map(|scope| store.newest(&run.repo_in(scope), &spec.name, scope).ok().flatten());
    let Some(old) = newest else {
        return format!("no earlier entry for {} with scope {}", spec.name, run.scope.as_str());
    };
    if old.platform != run.platform {
        return format!("platform changed ({} to {})", old.platform, run.platform);
    }
    if old.bust != spec.bust {
        return "the bust text changed".to_string();
    }
    if old.outputs != spec.outputs {
        return "the outputs changed".to_string();
    }
    let changed = changes(&old.deps, deps);
    let since = format!("since the entry saved {}", ago(run.now_s.saturating_sub(old.saved_s)));
    match changed.split_first() {
        Some((first, [])) => format!("{first} {since}"),
        Some((first, rest)) => format!("{first} {since} (and {} more files)", rest.len()),
        None => format!("the key changed {since}"),
    }
}

/// The entry to use for the key, or the reason there is none.
fn lookup(spec: &StepSpec, run: &StepRun, store: &dyn StepStore, trust: &dyn StepTrust, deps: &[(String, String)]) -> Result<(StepEntry, Scope), String> {
    let mut refusal: Option<String> = None;
    for scope in scopes_read(run.scope) {
        let key = key_for(spec, run, scope, deps);
        match store.entry(scope, &key) {
            Ok(Some(entry)) => match check_entry(&entry, spec, run, scope, &key, trust) {
                Ok(()) => return Ok((entry, scope)),
                Err(why) => {
                    refusal.get_or_insert(why);
                }
            },
            Ok(None) => {}
            Err(why) => {
                refusal.get_or_insert(why);
            }
        }
    }
    Err(refusal.unwrap_or_else(|| reason_for_miss(spec, run, store, deps)))
}

/// Walks the folders of `rel` below `root` and refuses the first one that is a symbolic link (or a file): the restore writes below
/// `root` only. A folder that is missing ends the walk, because the restore makes it as a real folder.
pub(crate) fn real_folders_below(root: &Path, rel: &str) -> Result<(), String> {
    let mut at = root.to_path_buf();
    let mut parts = Path::new(rel).components().peekable();
    while let Some(part) = parts.next() {
        let std::path::Component::Normal(name) = part else {
            return Err(format!("{rel}: the path of an output holds a part that is no plain name"));
        };
        if parts.peek().is_none() {
            break;
        }
        at.push(name);
        match fs::symlink_metadata(&at) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(format!("{}: a symbolic link in the checkout; the step cache restores into real folders only", at.display()));
            }
            Ok(meta) if !meta.is_dir() => return Err(format!("{}: a file where the folder of an output belongs", at.display())),
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => break,
            Err(e) => return Err(io_err(&at, e)),
        }
    }
    Ok(())
}

/// Checks the archive of an entry, unpacks it beside the target and moves the files into place.
fn bring(entry: &StepEntry, scope: Scope, store: &dyn StepStore, into: &Path) -> Result<Vec<String>, String> {
    let scratch = store.scratch();
    fs::create_dir_all(&scratch).map_err(|e| io_err(&scratch, e))?;
    let archive = store.archive(scope, &entry.key, &scratch)?;
    let size = fs::metadata(&archive).map_err(|e| io_err(&archive, e))?.len();
    if size != entry.archive_bytes {
        return Err(format!("the archive has {size} bytes where the entry says {}", entry.archive_bytes));
    }
    if cache::file_id(HashRole::Content, &archive).map_err(|e| io_err(&archive, e))? != entry.archive {
        return Err("the archive does not match its hash".to_string());
    }
    let temp = into.join(format!(".azci-step-tmp-{}", entry.name));
    let _ = fs::remove_dir_all(&temp);
    let placed = unpack(&archive, &temp, entry).and_then(|()| {
        // every folder on the way is a real folder: a link committed into the checkout would send the write elsewhere
        for f in &entry.files {
            real_folders_below(into, &f.path)?;
        }
        let mut files = Vec::new();
        // the move goes through open folders: a link made after the check above is refused there as well
        for f in &entry.files {
            crate::step_place::place_below(into, &f.path, &temp.join(&f.path))?;
            files.push(f.path.clone());
        }
        Ok(files)
    });
    let _ = fs::remove_dir_all(&temp);
    if placed.is_ok() && !store.keeps(scope, &entry.key) {
        let _ = store.put(entry, &archive);
    }
    placed
}

/// The files a step reads were hashed, the entry for their key is looked up, and a hit puts the output files below `into`.
/// A miss is a result: the step runs. The record in the result is what `save` needs.
pub fn restore(spec: &StepSpec, run: &StepRun, store: &dyn StepStore, trust: &dyn StepTrust, into: &Path) -> Restored {
    let started = Instant::now();
    let mut record = Record::new(spec, run);
    let missed = |record: Record, reason: String| {
        let line = miss_line(&spec.name, &reason);
        Restored { hit: false, key: record.key.clone(), scope: run.scope, reason, files: Vec::new(), record, line }
    };
    let deps = match dep_hashes(&run.root, &spec.deps, &spec.outputs) {
        Ok(deps) => deps,
        Err(why) => return missed(record, why),
    };
    record.key = key_for(spec, run, run.scope, &deps);
    record.deps = deps.clone();
    if run.busts(&spec.name) {
        record.busted = true;
        return missed(record, "busted by --bust-cache".to_string());
    }
    let (entry, scope) = match lookup(spec, run, store, trust, &deps) {
        Ok(found) => found,
        Err(reason) => return missed(record, reason),
    };
    match bring(&entry, scope, store, into) {
        Ok(files) => {
            let line = format!(
                "azci step-cache: {}: hit (scope {}, {} restored in {:.1} s, saved {})",
                spec.name,
                scope.as_str(),
                crate::textfmt::size(entry.files.iter().map(|f| f.size).sum()),
                started.elapsed().as_secs_f64(),
                ago(run.now_s.saturating_sub(entry.saved_s))
            );
            Restored { hit: true, key: entry.key.clone(), scope, reason: line.clone(), files, record, line }
        }
        Err(why) => missed(record, why),
    }
}

/// What `restore` would do, without a file written: whether there is an entry to use, and the line to show.
pub fn would_restore(spec: &StepSpec, run: &StepRun, store: &dyn StepStore, trust: &dyn StepTrust) -> (bool, String) {
    let deps = match dep_hashes(&run.root, &spec.deps, &spec.outputs) {
        Ok(deps) => deps,
        Err(why) => return (false, miss_line(&spec.name, &why)),
    };
    if run.busts(&spec.name) {
        return (false, miss_line(&spec.name, "busted by --bust-cache"));
    }
    match lookup(spec, run, store, trust, &deps) {
        Ok((entry, scope)) => (
            true,
            format!("azci step-cache: {}: would restore (scope {}, {}, saved {})", spec.name, scope.as_str(), crate::textfmt::size(entry.archive_bytes), ago(run.now_s.saturating_sub(entry.saved_s))),
        ),
        Err(reason) => (false, miss_line(&spec.name, &reason)),
    }
}

// ---------------------------------------------------------------------------------------------------------------------------
// Save

/// What a save came to.
#[derive(Clone, Debug)]
pub struct SaveReport {
    pub saved: bool,
    pub key: String,
    /// The size of the archive as stored.
    pub bytes: u64,
    pub line: String,
}

fn refused(record: &Record, why: &str) -> SaveReport {
    SaveReport { saved: false, key: record.key.clone(), bytes: 0, line: format!("azci step-cache: {}: not saved: {why}", record.name) }
}

/// The files under the output paths, with their hashes. Errors name the file.
fn collect_outputs(root: &Path, outputs: &[String]) -> Result<Vec<FileInfo>, String> {
    // a step can leave a link in the place of a folder that names any place of this machine
    if let Some(link) = outputs.iter().find_map(|path| crate::step_place::link_on_the_way(root, path)) {
        return Err(format!("{} is a link: an output holds files", link.display()));
    }
    let mut found: BTreeMap<String, FileInfo> = BTreeMap::new();
    let mut stack: Vec<String> = outputs.to_vec();
    while let Some(path) = stack.pop() {
        let full = root.join(&path);
        let meta = fs::symlink_metadata(&full).map_err(|_| format!("the output {path} is missing after the job"))?;
        if meta.file_type().is_symlink() {
            return Err(format!("{path} is a link: an output holds files"));
        }
        if meta.is_dir() {
            for item in fs::read_dir(&full).map_err(|e| io_err(&full, e))? {
                let name = item.map_err(|e| io_err(&full, e))?.file_name().to_string_lossy().into_owned();
                stack.push(format!("{path}/{name}"));
            }
        } else {
            if path.chars().any(char::is_control) {
                return Err(format!("{path:?} has a control character in its name"));
            }
            #[cfg(unix)]
            let mode = {
                use std::os::unix::fs::PermissionsExt;
                meta.permissions().mode() & 0o777
            };
            #[cfg(not(unix))]
            let mode = 0o644;
            let hash = cache::file_id(HashRole::Content, &full).map_err(|e| io_err(&full, e))?;
            found.insert(path.clone(), FileInfo { path, hash, size: meta.len(), mode });
        }
        if found.len() > MOST_FILES {
            return Err(format!("the outputs hold more than {MOST_FILES} files"));
        }
    }
    Ok(found.into_values().collect())
}

/// Whether a file holds one of the values.
fn file_holds(path: &Path, values: &[String]) -> Result<bool, String> {
    let needles: Vec<&[u8]> = values.iter().map(String::as_bytes).filter(|n| !n.is_empty()).collect();
    let Some(longest) = needles.iter().map(|n| n.len()).max() else { return Ok(false) };
    let mut file = fs::File::open(path).map_err(|e| io_err(path, e))?;
    let (mut carry, mut chunk) = (Vec::<u8>::new(), vec![0u8; CHUNK]);
    loop {
        let n = file.read(&mut chunk).map_err(|e| io_err(path, e))?;
        if n == 0 {
            return Ok(false);
        }
        carry.extend_from_slice(&chunk[..n]);
        if needles.iter().any(|needle| carry.windows(needle.len()).any(|w| w == *needle)) {
            return Ok(true);
        }
        let keep = longest - 1;
        if carry.len() > keep {
            carry.drain(..carry.len() - keep);
        }
    }
}

/// The first output file two runs differ in: another hash, or a file only one has; a volatile file counts by its presence.
fn first_difference(old: &[FileInfo], new: &[FileInfo], volatile: &[String]) -> Option<String> {
    let before: BTreeMap<&str, &str> = old.iter().map(|f| (f.path.as_str(), f.hash.as_str())).collect();
    let now: BTreeMap<&str, &str> = new.iter().map(|f| (f.path.as_str(), f.hash.as_str())).collect();
    let is_volatile = |path: &str| volatile.iter().any(|v| matches(v, path));
    for (path, hash) in &now {
        match before.get(path) {
            None => return Some((*path).to_string()),
            Some(old_hash) if old_hash != hash && !is_volatile(path) => return Some((*path).to_string()),
            Some(_) => {}
        }
    }
    before.keys().find(|p| !now.contains_key(*p)).map(|p| (*p).to_string())
}

/// Collects the output files after the job and keeps them as the entry of the key restore found. The reasons not to save are
/// results (a line), and the job goes on after its cache said why.
pub fn save(record: &Record, run: &StepRun, store: &dyn StepStore, signer: Option<&dyn StepSigner>) -> Result<SaveReport, String> {
    let started = Instant::now();
    if record.key.is_empty() {
        return Ok(refused(record, "the restore of this step made no key (its line says why), so the step ran without the cache"));
    }
    let Some(signer) = signer else {
        return Ok(refused(record, "this machine has no cache signing key to sign with (azci cache pool-key --create makes one)"));
    };
    let now = match dep_hashes(&run.root, &record.patterns, &record.outputs) {
        Ok(now) => now,
        Err(why) => return Ok(refused(record, &why)),
    };
    if let Some(first) = changes(&record.deps, &now).first() {
        return Ok(refused(record, &format!("{first} while the job ran")));
    }
    let files = match collect_outputs(&run.root, &record.outputs) {
        Ok(files) => files,
        Err(why) => return Ok(refused(record, &why)),
    };
    if files.is_empty() {
        return Ok(refused(record, "the outputs hold no file"));
    }
    if let Some(f) = files.iter().find(|f| credential_name(&f.path)) {
        return Ok(refused(record, &format!("{} has the name of a key or credential file", f.path)));
    }
    let plain: u64 = files.iter().map(|f| f.size).sum();
    if plain > MOST_PLAIN_BYTES {
        return Ok(refused(record, &format!("the outputs hold {}, more than any entry", crate::textfmt::size(plain))));
    }
    for f in &files {
        if file_holds(&run.root.join(&f.path), &run.secrets)? {
            return Ok(refused(record, &format!("{} holds the value of a secret variable", f.path)));
        }
    }
    // an entry of this key that is already there: a repeat run is compared with it
    if !record.busted {
        if let Some(old) = store.entry(record.scope, &record.key)?.filter(|old| !old.bad) {
            return Ok(match first_difference(&old.files, &files, &record.volatile) {
                None => {
                    store.mark(record.scope, &record.key, 1, false)?;
                    SaveReport {
                        saved: false,
                        key: record.key.clone(),
                        bytes: old.archive_bytes,
                        line: format!("azci step-cache: {}: the entry of this key is there, and this run made the same files (verified {})", record.name, old.verified + 1),
                    }
                }
                Some(path) => {
                    store.mark(record.scope, &record.key, 0, true)?;
                    refused(record, &format!("not reproducible: {path} differs on a repeat run, and the entry is not used again"))
                }
            });
        }
    }
    let scratch = store.scratch();
    fs::create_dir_all(&scratch).map_err(|e| io_err(&scratch, e))?;
    let archive = scratch.join(format!("save-{}-{}.azs", std::process::id(), short(&record.key)));
    write_archive(&run.root, &files, &archive)?;
    let bytes = fs::metadata(&archive).map_err(|e| io_err(&archive, e))?.len();
    if bytes > record.max_bytes {
        let biggest = files.iter().max_by_key(|f| f.size).map(|f| format!("{}, {}", f.path, crate::textfmt::size(f.size))).unwrap_or_default();
        let _ = fs::remove_file(&archive);
        return Ok(refused(record, &format!("the entry is {} as stored, the limit is {} (the biggest file is {biggest})", crate::textfmt::size(bytes), crate::textfmt::size(record.max_bytes))));
    }
    let id = cache::file_id(HashRole::Content, &archive).map_err(|e| io_err(&archive, e))?;
    let mut entry = StepEntry {
        name: record.name.clone(),
        repo: record.repo.clone(),
        scope: record.scope,
        platform: record.platform.clone(),
        bust: record.bust.clone(),
        key: record.key.clone(),
        saved_s: run.now_s,
        signer: signer.key_id(),
        outputs: record.outputs.clone(),
        archive: id,
        archive_bytes: bytes,
        deps: record.deps.clone(),
        files,
        verified: 0,
        bad: false,
        sig: String::new(),
    };
    entry.sig = signer.sign(&entry.signed_text())?;
    store.put(&entry, &archive)?;
    let _ = fs::remove_file(&archive);
    Ok(SaveReport {
        saved: true,
        key: record.key.clone(),
        bytes,
        line: format!(
            "azci step-cache: {}: saved (scope {}, {} stored, {} files, in {:.1} s)",
            record.name,
            record.scope.as_str(),
            crate::textfmt::size(bytes),
            entry.files.len(),
            started.elapsed().as_secs_f64()
        ),
    })
}

// ---------------------------------------------------------------------------------------------------------------------------
// The command

/// The value of `--name VALUE` and the arguments without that pair.
fn take_flag(args: &[String], name: &str) -> (Option<String>, Vec<String>) {
    let mut value = None;
    let mut rest = Vec::new();
    let mut at = 0;
    while at < args.len() {
        if args[at] == name && at + 1 < args.len() {
            value = Some(args[at + 1].clone());
            at += 2;
        } else {
            rest.push(args[at].clone());
            at += 1;
        }
    }
    (value, rest)
}

fn entry_line(entry: &StepEntry, now: u64) -> String {
    let flags = format!("{}{}", if entry.bad { "  not reproducible" } else { "" }, if entry.verified > 0 { format!("  verified {}", entry.verified) } else { String::new() });
    format!(
        "{}  {}  {}  {}  saved {}  by {}  {} files{flags}",
        entry.name,
        entry.scope.as_str(),
        short(&entry.key),
        crate::textfmt::size(entry.archive_bytes),
        ago(now.saturating_sub(entry.saved_s)),
        short(&entry.signer),
        entry.files.len()
    )
}

/// `azci cache step VERB ...`, after the arguments were checked against the help table. `dir` is the cache folder.
pub fn command(dir: &Path, env: &[(String, String)], args: &[String]) -> Result<u8, String> {
    let get = |name: &str| env.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
    let (root_text, args) = take_flag(args, "--root");
    let (_, args) = take_flag(&args, "--dir");
    let (scope_text, args) = take_flag(&args, "--scope");
    let Some((verb, rest)) = args.split_first() else {
        return Err("azci cache step: which one? restore, save, list or drop".to_string());
    };
    let root = match root_text {
        Some(text) => PathBuf::from(text),
        None => std::env::current_dir().map_err(|e| format!("the current folder: {e}"))?,
    };
    let store = ChainStepStore::open(dir, Vec::new());
    match verb.as_str() {
        "restore" => {
            let spec = StepSpec::parse(rest)?;
            let run = StepRun::from_env(&root, &get, env);
            let trust = ListTrust::from_env(&get, dir);
            let restored = restore(&spec, &run, &store, &trust, &root);
            restored.record.write(&root)?;
            println!("{}", restored.line);
            Ok(0)
        }
        "save" => {
            let [name] = rest else { return Err("azci cache step save takes the name of the step".to_string()) };
            let record = Record::read(&root, name)?;
            let run = StepRun::from_env(&root, &get, env);
            let signer = NodeSigner::from_env(&get)?;
            let report = save(&record, &run, &store, signer.as_ref().map(|s| s as &dyn StepSigner))?;
            println!("{}", report.line);
            Ok(0)
        }
        "list" => {
            let entries = store.list()?;
            let now = crate::clock::now_s();
            for entry in &entries {
                println!("{}", entry_line(entry, now));
            }
            if entries.is_empty() {
                println!("azci step-cache: this machine holds no entry yet");
            }
            Ok(0)
        }
        "drop" => {
            let [name] = rest else { return Err("azci cache step drop takes the name of the step".to_string()) };
            let scope = scope_text.as_deref().map(Scope::parse).transpose()?;
            let run = StepRun::from_env(&root, &get, env);
            let removed = store.remove(&run.repo, name, scope)?;
            println!("azci step-cache: {name}: {removed} entries removed");
            Ok(0)
        }
        other => Err(format!("azci cache step {other}: restore, save, list or drop")),
    }
}

#[cfg(test)]
#[path = "cache_step_test.rs"]
mod tests;
