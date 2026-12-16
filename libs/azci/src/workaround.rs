//! Workarounds: what AzCI does so that a workflow runs as it is written, where something does not quite work yet.
//!
//! A workaround is an entry in a data file, not a patch in the code. It says when it applies (`when`), what it does
//! (`does`), whether the result is the same as the real thing's (`keeps`), how we know (`proof`: a fixture and what it
//! must give) and from which version of a tool it is off (`until`). The workflow file is read as it is and never
//! written. The matcher runs over the parsed workflow and over one command. An entry that is not available yet
//! matches and says so; it does nothing.

use std::{
    cell::OnceCell,
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

use serde_json::{json, Value};

use crate::{
    apt,
    inventory::job_commands,
    workflow::{Job, Options, What, Workflow},
};

/// The entries are small; a larger file is not a list of them.
const LARGEST_FILE: u64 = 1 << 20;
/// A manifest larger than this is not read for its profiles.
const LARGEST_MANIFEST: u64 = 8 << 20;
/// Profiles that inherit from one another: more links than this are not followed.
const MOST_INHERITS: usize = 8;
/// More entries than this in one file are refused.
const MOST_ENTRIES: usize = 500;
/// Longest id of an entry.
const LONGEST_ID: usize = 60;

/// The entries that come with AzCI.
static BUILT_IN: &str = include_str!("../workarounds/workarounds.toml");

/// The fixtures of the built-in entries: the name in `proof.fixture`, and the workflow.
static BUILT_IN_FIXTURES: [(&str, &str); 10] = [
    ("apt-from-store.yml", include_str!("../workarounds/fixtures/apt-from-store.yml")),
    ("rustc-wrapper-cache.yml", include_str!("../workarounds/fixtures/rustc-wrapper-cache.yml")),
    ("rustc-readonly-check.yml", include_str!("../workarounds/fixtures/rustc-readonly-check.yml")),
    ("proc-macro-process.yml", include_str!("../workarounds/fixtures/proc-macro-process.yml")),
    ("lto-refusal.yml", include_str!("../workarounds/fixtures/lto-refusal.yml")),
    ("codegen-units.yml", include_str!("../workarounds/fixtures/codegen-units.yml")),
    ("path-from-store.yml", include_str!("../workarounds/fixtures/path-from-store.yml")),
    ("cxx-link-line.yml", include_str!("../workarounds/fixtures/cxx-link-line.yml")),
    ("open-crate-on-wasi.yml", include_str!("../workarounds/fixtures/open-crate-on-wasi.yml")),
    ("none.yml", include_str!("../workarounds/fixtures/none.yml")),
];

/// Whether the result is what the real thing gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Keeps {
    /// The result is the same.
    Same,
    /// It is not, and the entry says how.
    Approximate,
}

impl Keeps {
    pub fn name(self) -> &'static str {
        match self {
            Keeps::Same => "same",
            Keeps::Approximate => "approximate",
        }
    }

    pub fn parse(text: &str) -> Option<Keeps> {
        match text {
            "same" => Some(Keeps::Same),
            "approximate" => Some(Keeps::Approximate),
            _ => None,
        }
    }
}

/// What a workaround looks for. Everything that is given must hold.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct When {
    /// The program of a command, without its folder. `sh -c` is the program `sh` with the word `-c` among its arguments.
    pub programs: Vec<String>,
    /// Words that must all be among its arguments.
    pub args_all: Vec<String>,
    /// At least one of these words must be among its arguments.
    pub args_any: Vec<String>,
    /// Variables that must be set (by the command, the step, the job or the workflow).
    pub env_set: Vec<String>,
    /// Variables that must not be set anywhere.
    pub env_unset: Vec<String>,
    /// `store`: the command is an `apt-get install` and every package named is a tool or data.
    pub packages: Option<String>,
    /// A `uses:` step, the action and the names below it.
    pub action: Option<String>,
    /// A tool the step needs and a range of its versions (`>=1.80, <1.103`).
    pub tool: Option<String>,
    pub tool_versions: Option<String>,
    /// Where the tool comes from: `store` (the tool store) or `other` (anywhere else: a build of someone's own). Needs `tool`.
    /// A tool whose origin is not known matches neither.
    pub tool_origin: Option<String>,
    /// `profile`: the profile the build uses has `lto` thin, fat or true. `on`: that, or a `-C lto` flag among the arguments.
    pub lto: Option<String>,
    /// A file of the checkout.
    pub file: Option<String>,
    /// A crate that the lock file has, one of these.
    pub lock_crate_any: Vec<String>,
    /// The packages that a cargo command names with `-p` or `--package`, one of these.
    pub package_any: Vec<String>,
    /// The profile of the build has a `codegen-units` below this number.
    pub codegen_units_below: Option<u64>,
    /// The command compiles C++ and links it: the program is `c++`, `g++` or `clang++`, or the arguments have `-x c++` or a source
    /// of C++ (`.cc`, `.cpp`, `.cxx`, `.c++`, `.C`), and none of `-c`, `-S`, `-E`, `-fsyntax-only` or `-M` (no link line).
    pub cxx_link: bool,
    /// A text of an error that is known.
    pub error: Option<String>,
}

/// What a workaround does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Does {
    /// Rewrite the command: the words `from` become `to`.
    Rewrite { from: String, to: String },
    /// Set variables for the command.
    SetEnv { env: Vec<(String, String)> },
    /// Take the tool, or the tools that match, from the store.
    SwapTool { tool: Option<String> },
    /// Put a wrapper in front: a variable that names it, and more variables.
    Wrapper { env: Vec<(String, String)> },
    /// Add flags to the command.
    AddFlag { flags: Vec<String> },
    /// Start the program with flags of the engine (the guest's runner), and give it variables. `{tool}` in a flag is the tool
    /// of the store: `--use {tool}` with `tool = "coreutils"` is `--use` and the package of the store that has the tools.
    EngineFlag { flags: Vec<String>, tool: Option<String>, env: Vec<(String, String)> },
    /// Add words to the link line of a command (at its end), and never the words of `never`.
    LinkArgs { args: Vec<String>, never: Vec<String> },
    /// Edit one file of the source of a crate that the build has fetched, before it is built.
    EditSource { krate: String, file: String, edits: Vec<SourceEdit> },
    /// Answer the call of a program with a shim of AzCI.
    Shim { name: String },
    /// Nothing changes: the step works as it is. The entry says so, and says why.
    Nothing,
}

/// One edit of a file of a crate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SourceEdit {
    /// Every `find` becomes `with`.
    Replace { find: String, with: String },
    /// `text` goes in front of the first `before` that comes after the first `after`. `after` names the place (the signature of
    /// a function), because the same `before` can stand in more than one function.
    Insert { after: String, before: String, text: String },
}

/// More edits than this in one entry are refused.
const MOST_EDITS: usize = 16;

/// How we know the entry is right: a workflow, and which of its steps must match.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Proof {
    /// The name of the fixture: a workflow.
    pub fixture: String,
    /// `job:step` (the key of the job and the number of the step, from 0) that must match.
    pub matches: Vec<String>,
    /// `job:step` that must not.
    pub not_matches: Vec<String>,
    /// What the first of `matches` comes to, as [`Applied::summary`].
    pub applied: String,
    /// The crates of the lock file the fixture stands for.
    pub lock_crates: Vec<String>,
    /// The versions of tools the fixture stands for, `name = "x.y.z"`.
    pub tool_versions: BTreeMap<String, String>,
    /// Where the tools the fixture stands for come from, `name = "store"` or `name = "other"`. A tool that is not named
    /// comes from the store.
    pub tool_origins: BTreeMap<String, String>,
    /// The `lto` of the profiles of the manifest the fixture stands for, `name = "thin"`.
    pub profile_lto: BTreeMap<String, String>,
    /// The `codegen-units` of the profiles of the manifest the fixture stands for, `name = "1"`.
    pub profile_codegen_units: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Workaround {
    pub id: String,
    pub title: String,
    pub when: When,
    pub does: Does,
    pub keeps: Keeps,
    /// What an approximate one leaves out, or what a same one rests on.
    pub note: String,
    /// `false`: it matches and says so, and does nothing.
    pub available: bool,
    /// The tool and the version from which it is off: `rustc 1.103.0`.
    pub until: Option<(String, String)>,
    /// What the entry waits for, in words, when it is no version of a tool.
    pub until_text: Option<String>,
    /// `to confirm`: the entry rests on something that is not known yet, and says what in its note.
    pub to_confirm: bool,
    pub proof: Proof,
}

/// The entries.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Set {
    pub entries: Vec<Workaround>,
    /// Where each came from, for messages.
    pub sources: Vec<String>,
}

fn words(table: &toml::Table, key: &str, label: &str) -> Result<Vec<String>, String> {
    match table.get(key) {
        None => Ok(Vec::new()),
        Some(value) => value
            .as_array()
            .and_then(|a| a.iter().map(|v| v.as_str().map(str::to_string)).collect())
            .ok_or_else(|| format!("{label}: {key} is not a list of words")),
    }
}

fn text(table: &toml::Table, key: &str) -> Option<String> {
    table.get(key).and_then(|v| v.as_str()).map(str::to_string).filter(|s| !s.is_empty())
}

fn pairs(table: &toml::Table, key: &str, label: &str) -> Result<Vec<(String, String)>, String> {
    match table.get(key) {
        None => Ok(Vec::new()),
        Some(value) => {
            let inner = value.as_table().ok_or_else(|| format!("{label}: {key} is not a table of name = \"value\""))?;
            // sorted by name: a table keeps the order of the file when a crate of the build turns on toml's `preserve_order` (the
            // Wasmer inside AzCI does), and the text of a proof must not depend on that
            let mut found: Vec<(String, String)> = inner
                .iter()
                .map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_string())).ok_or_else(|| format!("{label}: {key}.{k} is not text")))
                .collect::<Result<_, _>>()?;
            found.sort();
            Ok(found)
        }
    }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= LONGEST_ID && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') && !id.starts_with('-')
}

impl Workaround {
    fn parse(item: &toml::Value, label: &str) -> Result<Workaround, String> {
        let table = item.as_table().ok_or_else(|| format!("{label}: an entry is not a table"))?;
        let id = text(table, "id").ok_or_else(|| format!("{label}: an entry has no id"))?;
        if !valid_id(&id) {
            return Err(format!("{label}: {id:?} is not an id (lowercase letters, digits and dashes, at most {LONGEST_ID})"));
        }
        let at = format!("{label}: {id}");
        let keeps = text(table, "keeps").ok_or_else(|| format!("{at}: keeps is missing (same or approximate)"))?;
        let keeps = Keeps::parse(&keeps).ok_or_else(|| format!("{at}: keeps is {keeps:?}, not same or approximate"))?;
        let when_table = table.get("when").and_then(|v| v.as_table()).ok_or_else(|| format!("{at}: there is no [workaround.when]"))?;
        let when = When {
            programs: words(when_table, "programs", &at)?,
            args_all: words(when_table, "args_all", &at)?,
            args_any: words(when_table, "args_any", &at)?,
            env_set: words(when_table, "env_set", &at)?,
            env_unset: words(when_table, "env_unset", &at)?,
            packages: text(when_table, "packages"),
            action: text(when_table, "action"),
            tool: text(when_table, "tool"),
            tool_versions: text(when_table, "tool_versions"),
            tool_origin: text(when_table, "tool_origin"),
            lto: text(when_table, "lto"),
            file: text(when_table, "file"),
            lock_crate_any: words(when_table, "lock_crate_any", &at)?,
            package_any: words(when_table, "package_any", &at)?,
            codegen_units_below: match when_table.get("codegen_units_below") {
                None => None,
                Some(toml::Value::Integer(n)) if (2..=256).contains(n) => Some(*n as u64),
                Some(_) => return Err(format!("{at}: when.codegen_units_below is a whole number from 2 to 256")),
            },
            cxx_link: match when_table.get("cxx_link") {
                None => false,
                Some(toml::Value::Boolean(b)) => *b,
                Some(_) => return Err(format!("{at}: when.cxx_link is true or false")),
            },
            error: text(when_table, "error"),
        };
        if when == When::default() {
            return Err(format!("{at}: [workaround.when] looks for nothing"));
        }
        if when.packages.as_deref().is_some_and(|p| p != "store") {
            return Err(format!("{at}: when.packages is {:?}, only \"store\" is known", when.packages));
        }
        if when.tool_versions.is_some() && when.tool.is_none() {
            return Err(format!("{at}: tool_versions needs a tool"));
        }
        if when.tool_origin.is_some() && when.tool.is_none() {
            return Err(format!("{at}: tool_origin needs a tool"));
        }
        if when.tool_origin.as_deref().is_some_and(|o| o != "store" && o != "other") {
            return Err(format!("{at}: when.tool_origin is {:?}, it is store or other", when.tool_origin));
        }
        if when.lto.as_deref().is_some_and(|l| l != "on" && l != "profile") {
            return Err(format!("{at}: when.lto is {:?}, it is on or profile", when.lto));
        }
        if let Some(range) = &when.tool_versions {
            Range::parse(range).map_err(|e| format!("{at}: {e}"))?;
        }
        let does_table = table.get("does").and_then(|v| v.as_table()).ok_or_else(|| format!("{at}: there is no [workaround.does]"))?;
        let kind = text(does_table, "kind").ok_or_else(|| format!("{at}: does.kind is missing"))?;
        let does = match kind.as_str() {
            "rewrite_command" => Does::Rewrite {
                from: text(does_table, "from").ok_or_else(|| format!("{at}: rewrite_command needs from"))?,
                to: text(does_table, "to").unwrap_or_default(),
            },
            "set_env" => Does::SetEnv { env: pairs(does_table, "env", &at)? },
            "swap_tool" => Does::SwapTool { tool: text(does_table, "tool") },
            "wrapper" => Does::Wrapper { env: pairs(does_table, "env", &at)? },
            "add_flag" => Does::AddFlag { flags: words(does_table, "flags", &at)? },
            "engine_flag" => {
                let flags = words(does_table, "flags", &at)?;
                let tool = text(does_table, "tool");
                if flags.is_empty() {
                    return Err(format!("{at}: engine_flag has no flags"));
                }
                if flags.iter().any(|f| f.contains("{tool}")) && tool.is_none() {
                    return Err(format!("{at}: a flag has {{tool}} and the entry names no tool"));
                }
                Does::EngineFlag { flags, tool, env: pairs(does_table, "env", &at)? }
            }
            "link_args" => {
                let (args, never) = (words(does_table, "args", &at)?, words(does_table, "never", &at)?);
                if args.is_empty() {
                    return Err(format!("{at}: link_args adds no words"));
                }
                if let Some(word) = args.iter().find(|a| never.contains(a)) {
                    return Err(format!("{at}: link_args adds {word}, which it says it never adds"));
                }
                Does::LinkArgs { args, never }
            }
            "edit_source" => {
                let krate = text(does_table, "crate").ok_or_else(|| format!("{at}: edit_source needs a crate"))?;
                let file = text(does_table, "file").ok_or_else(|| format!("{at}: edit_source needs a file"))?;
                if file.starts_with('/') || file.split('/').any(|part| part == "..") {
                    return Err(format!("{at}: edit_source file {file:?} is not a path inside the crate"));
                }
                let list = does_table.get("edit").and_then(|v| v.as_array()).filter(|a| !a.is_empty()).ok_or_else(|| format!("{at}: edit_source has no [[workaround.does.edit]]"))?;
                if list.len() > MOST_EDITS {
                    return Err(format!("{at}: edit_source has {} edits, at most {MOST_EDITS}", list.len()));
                }
                let mut edits = Vec::new();
                for (n, item) in list.iter().enumerate() {
                    let item = item.as_table().ok_or_else(|| format!("{at}: edit {} is not a table", n + 1))?;
                    let edit = match (text(item, "replace"), text(item, "with"), text(item, "after"), text(item, "before"), text(item, "insert")) {
                        (Some(find), Some(with), None, None, None) => SourceEdit::Replace { find, with },
                        (None, None, Some(after), Some(before), Some(insert)) => SourceEdit::Insert { after, before, text: insert },
                        _ => return Err(format!("{at}: edit {} is `replace` and `with`, or `after`, `before` and `insert`", n + 1)),
                    };
                    edits.push(edit);
                }
                Does::EditSource { krate, file, edits }
            }
            "shim" => Does::Shim { name: text(does_table, "name").ok_or_else(|| format!("{at}: shim needs a name"))? },
            "none" => Does::Nothing,
            other => return Err(format!("{at}: does.kind {other:?} is not rewrite_command, set_env, swap_tool, wrapper, add_flag, engine_flag, link_args, edit_source, shim or none")),
        };
        if matches!(&does, Does::SetEnv { env } | Does::Wrapper { env } if env.is_empty()) {
            return Err(format!("{at}: {kind} sets no variable"));
        }
        // a workaround without a proof does not ship
        let proof_table = table
            .get("proof")
            .and_then(|v| v.as_table())
            .ok_or_else(|| format!("{at}: there is no [workaround.proof]: a workaround without a proof does not ship"))?;
        let proof = Proof {
            fixture: text(proof_table, "fixture").ok_or_else(|| format!("{at}: proof.fixture is missing"))?,
            matches: words(proof_table, "matches", &at)?,
            not_matches: words(proof_table, "not_matches", &at)?,
            applied: text(proof_table, "applied").ok_or_else(|| format!("{at}: proof.applied is missing"))?,
            lock_crates: words(proof_table, "lock_crates", &at)?,
            tool_versions: pairs(proof_table, "tool_versions", &at)?.into_iter().collect(),
            tool_origins: pairs(proof_table, "tool_origins", &at)?.into_iter().collect(),
            profile_lto: pairs(proof_table, "profile_lto", &at)?.into_iter().collect(),
            profile_codegen_units: pairs(proof_table, "profile_codegen_units", &at)?.into_iter().collect(),
        };
        if let Some((tool, origin)) = proof.tool_origins.iter().find(|(_, o)| *o != "store" && *o != "other") {
            return Err(format!("{at}: proof.tool_origins.{tool} is {origin:?}, it is store or other"));
        }
        if proof.matches.is_empty() {
            return Err(format!("{at}: proof.matches names no step that must match"));
        }
        let until = match text(table, "until") {
            None => None,
            Some(until) => {
                let (tool, version) = until.split_once(' ').ok_or_else(|| format!("{at}: until is {until:?}, not \"<tool> <version>\""))?;
                parse_version(version.trim()).ok_or_else(|| format!("{at}: until has the version {version:?}"))?;
                Some((tool.trim().to_string(), version.trim().to_string()))
            }
        };
        let to_confirm = match text(table, "status").as_deref() {
            None | Some("confirmed") => false,
            Some("to confirm") => true,
            Some(other) => return Err(format!("{at}: status is {other:?}, it is confirmed or to confirm")),
        };
        Ok(Workaround {
            id,
            title: text(table, "title").unwrap_or_default(),
            when,
            does,
            keeps,
            note: text(table, "note").unwrap_or_default(),
            available: table.get("available").and_then(|v| v.as_bool()).unwrap_or(true),
            until,
            until_text: text(table, "until_text"),
            to_confirm,
            proof,
        })
    }

    /// What the entry looks for, in one line.
    pub fn looks_for(&self) -> String {
        let w = &self.when;
        let mut parts = Vec::new();
        if !w.programs.is_empty() {
            parts.push(format!("the program is {}", w.programs.join(" or ")));
        }
        if !w.args_all.is_empty() {
            parts.push(format!("with {}", w.args_all.join(" and ")));
        }
        if !w.args_any.is_empty() {
            parts.push(format!("with {}", w.args_any.join(" or ")));
        }
        if !w.env_set.is_empty() {
            parts.push(format!("{} is set", w.env_set.join(" and ")));
        }
        if !w.env_unset.is_empty() {
            parts.push(format!("{} is not set", w.env_unset.join(" and ")));
        }
        if w.packages.is_some() {
            parts.push("every package is a tool or data".to_string());
        }
        if let Some(action) = &w.action {
            parts.push(format!("the action is {action}"));
        }
        if let Some(tool) = &w.tool {
            parts.push(match &w.tool_versions {
                Some(range) => format!("{tool} {range}"),
                None => format!("the tool {tool}"),
            });
        }
        if let Some(origin) = &w.tool_origin {
            let tool = w.tool.as_deref().unwrap_or("the tool");
            parts.push(if origin == "store" { format!("{tool} comes from the tool store") } else { format!("{tool} comes from somewhere else than the tool store") });
        }
        match w.lto.as_deref() {
            Some("profile") => parts.push("the profile of the build has lto thin or fat".to_string()),
            Some(_) => parts.push("the build has LTO (the profile has lto thin or fat, or the arguments have -C lto)".to_string()),
            None => {}
        }
        if let Some(file) = &w.file {
            parts.push(format!("the file {file} is there"));
        }
        if !w.lock_crate_any.is_empty() {
            parts.push(format!("Cargo.lock has {}", w.lock_crate_any.join(" or ")));
        }
        if !w.package_any.is_empty() {
            parts.push(format!("it builds {}", w.package_any.join(" or ")));
        }
        if let Some(below) = w.codegen_units_below {
            parts.push(format!("the profile has codegen-units below {below}"));
        }
        if w.cxx_link {
            parts.push("it compiles C++ and links it".to_string());
        }
        if let Some(error) = &w.error {
            parts.push(format!("the error says {error:?}"));
        }
        parts.join(", ")
    }
}

impl Set {
    /// Reads the text of one file of entries.
    pub fn parse(text_of_file: &str, label: &str) -> Result<Set, String> {
        if text_of_file.len() as u64 > LARGEST_FILE {
            return Err(format!("{label}: larger than {} MiB", LARGEST_FILE >> 20));
        }
        let table: toml::Table = text_of_file.parse().map_err(|e| format!("{label}: {e}"))?;
        match table.get("format").and_then(|v| v.as_integer()) {
            Some(1) => {}
            other => return Err(format!("{label}: format is {other:?}, this AzCI reads format 1")),
        }
        let list = table.get("workaround").and_then(|v| v.as_array()).ok_or_else(|| format!("{label}: there is no [[workaround]]"))?;
        if list.len() > MOST_ENTRIES {
            return Err(format!("{label}: more than {MOST_ENTRIES} entries"));
        }
        let mut entries: Vec<Workaround> = Vec::new();
        for item in list {
            let entry = Workaround::parse(item, label)?;
            if entries.iter().any(|e| e.id == entry.id) {
                return Err(format!("{label}: the id {} is there twice", entry.id));
            }
            entries.push(entry);
        }
        Ok(Set { entries, sources: vec![label.to_string()] })
    }

    /// The entries that come with AzCI.
    pub fn built_in() -> Result<Set, String> {
        Set::parse(BUILT_IN, "built-in workarounds")
    }

    /// The built-in entries, and the files `*.toml` of `folder` (the entries of the tool store are put there). An entry of
    /// a file replaces the built-in one with the same id. A file that cannot be read is an error: a workaround that is
    /// asked for and not loaded would be a silent difference.
    pub fn load(folder: Option<&Path>) -> Result<Set, String> {
        let mut set = Set::built_in()?;
        let Some(folder) = folder.filter(|f| f.is_dir()) else { return Ok(set) };
        let mut files: Vec<PathBuf> = fs::read_dir(folder)
            .map_err(|e| format!("{}: {e}", folder.display()))?
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "toml"))
            .collect();
        files.sort();
        for file in files {
            let label = file.display().to_string();
            let size = fs::metadata(&file).map_err(|e| format!("{label}: {e}"))?.len();
            if size > LARGEST_FILE {
                return Err(format!("{label}: larger than {} MiB", LARGEST_FILE >> 20));
            }
            let more = Set::parse(&fs::read_to_string(&file).map_err(|e| format!("{label}: {e}"))?, &label)?;
            for entry in more.entries {
                match set.entries.iter().position(|e| e.id == entry.id) {
                    Some(at) => set.entries[at] = entry,
                    None => set.entries.push(entry),
                }
            }
            set.sources.push(label);
        }
        Ok(set)
    }

    pub fn get(&self, id: &str) -> Option<&Workaround> {
        self.entries.iter().find(|e| e.id == id)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// versions

/// `1.80.1` as numbers. A suffix after the numbers (`-nightly`) is left out.
pub fn parse_version(text: &str) -> Option<Vec<u64>> {
    let core = text.trim().trim_start_matches('v').split(['-', '+']).next()?;
    let parts: Option<Vec<u64>> = core.split('.').map(|p| p.parse().ok()).collect();
    parts.filter(|p| !p.is_empty() && p.len() <= 4)
}

fn compare(a: &[u64], b: &[u64]) -> std::cmp::Ordering {
    let len = a.len().max(b.len());
    (0..len).map(|i| a.get(i).copied().unwrap_or(0).cmp(&b.get(i).copied().unwrap_or(0))).find(|o| o.is_ne()).unwrap_or(std::cmp::Ordering::Equal)
}

/// A range of versions: comparisons joined by commas, all of which must hold.
#[derive(Debug, PartialEq, Eq)]
pub struct Range(Vec<(String, Vec<u64>)>);

impl Range {
    pub fn parse(text: &str) -> Result<Range, String> {
        let mut parts = Vec::new();
        for part in text.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            let (op, version) = match part.find(|c: char| c.is_ascii_digit() || c == 'v') {
                Some(at) => (part[..at].trim(), &part[at..]),
                None => return Err(format!("the range {text:?} has no version in {part:?}")),
            };
            let op = if op.is_empty() { "=" } else { op };
            if !matches!(op, "<" | "<=" | ">" | ">=" | "=" | "==") {
                return Err(format!("the range {text:?}: {op:?} is not <, <=, >, >= or ="));
            }
            let version = parse_version(version).ok_or_else(|| format!("the range {text:?}: {version:?} is no version"))?;
            parts.push((op.to_string(), version));
        }
        if parts.is_empty() {
            return Err(format!("the range {text:?} is empty"));
        }
        Ok(Range(parts))
    }

    pub fn holds(&self, version: &str) -> bool {
        let Some(version) = parse_version(version) else { return false };
        self.0.iter().all(|(op, bound)| {
            let order = compare(&version, bound);
            match op.as_str() {
                "<" => order.is_lt(),
                "<=" => order.is_le(),
                ">" => order.is_gt(),
                ">=" => order.is_ge(),
                _ => order.is_eq(),
            }
        })
    }
}

// ---------------------------------------------------------------------------------------------------------------
// what is known about the place

/// What the matcher may ask about the place the workflow runs in.
pub struct Facts {
    pub apt: apt::Table,
    /// The checkout, for `file` and the lock file.
    pub root: Option<PathBuf>,
    /// The versions of tools that are known, by name.
    pub tool_versions: BTreeMap<String, String>,
    /// Where the tools in use come from, by name: `store` or `other`. The compiler is the one of the tool store; its
    /// patches 0011 and 0014 are in it. A tool that is not named is of no known origin.
    pub tool_origin: BTreeMap<String, String>,
    lock: OnceCell<BTreeSet<String>>,
    lock_given: Option<BTreeSet<String>>,
    manifest: OnceCell<Option<toml::Table>>,
    profile_lto_given: Option<BTreeMap<String, String>>,
    profile_cgu_given: Option<BTreeMap<String, String>>,
}

impl Facts {
    pub fn new(root: Option<PathBuf>) -> Facts {
        Facts {
            apt: apt::Table::builtin(),
            root,
            tool_versions: BTreeMap::new(),
            tool_origin: BTreeMap::from([("rustc".to_string(), "store".to_string())]),
            lock: OnceCell::new(),
            lock_given: None,
            manifest: OnceCell::new(),
            profile_lto_given: None,
            profile_cgu_given: None,
        }
    }

    /// Facts that stand in for a place: a fixture's proof.
    pub fn for_proof(proof: &Proof) -> Facts {
        let mut facts = Facts::new(None);
        facts.tool_versions = proof.tool_versions.clone();
        facts.lock_given = Some(proof.lock_crates.iter().cloned().collect());
        for (tool, origin) in &proof.tool_origins {
            facts.tool_origin.insert(tool.clone(), origin.clone());
        }
        facts.profile_lto_given = Some(proof.profile_lto.clone());
        facts.profile_cgu_given = Some(proof.profile_codegen_units.clone());
        facts
    }

    /// The root manifest of the checkout, read once. A file that is missing, too large or not TOML is no manifest.
    fn manifest(&self) -> Option<&toml::Table> {
        self.manifest
            .get_or_init(|| {
                let file = self.root.as_ref()?.join("Cargo.toml");
                match fs::metadata(&file) {
                    Ok(m) if m.len() <= LARGEST_MANIFEST => {}
                    _ => return None,
                }
                fs::read_to_string(&file).ok()?.parse::<toml::Table>().ok()
            })
            .as_ref()
    }

    /// The `lto` of a profile as cargo writes it (`thin`, `fat`, `true`, `false`, `off`), following `inherits`. `None`: the
    /// profile does not say.
    pub fn profile_lto(&self, name: &str) -> Option<String> {
        if let Some(given) = &self.profile_lto_given {
            return given.get(name).cloned();
        }
        self.profile_value(name, "lto")
    }

    /// The `codegen-units` of a profile, following `inherits`. `None`: the profile does not say.
    pub fn profile_codegen_units(&self, name: &str) -> Option<u64> {
        if let Some(given) = &self.profile_cgu_given {
            return given.get(name).and_then(|v| v.parse().ok());
        }
        self.profile_value(name, "codegen-units")?.parse().ok()
    }

    /// A key of a profile of the root manifest, as text, following `inherits`.
    fn profile_value(&self, name: &str, key: &str) -> Option<String> {
        let profiles = self.manifest()?.get("profile")?.as_table()?;
        let mut at = name.to_string();
        for _ in 0..MOST_INHERITS {
            if let Some(table) = profiles.get(&at).and_then(|v| v.as_table()) {
                match table.get(key) {
                    Some(toml::Value::Boolean(b)) => return Some(b.to_string()),
                    Some(toml::Value::Integer(n)) => return Some(n.to_string()),
                    Some(toml::Value::String(text)) => return Some(text.clone()),
                    Some(_) => return None,
                    None => {}
                }
                if let Some(next) = table.get("inherits").and_then(|v| v.as_str()) {
                    at = next.to_string();
                    continue;
                }
            }
            // the profiles that cargo has: test builds as dev does, bench as release does
            at = match at.as_str() {
                "test" => "dev".to_string(),
                "bench" => "release".to_string(),
                _ => return None,
            };
        }
        None
    }

    /// The names of the crates `Cargo.lock` of the checkout has.
    fn lock_crates(&self) -> &BTreeSet<String> {
        self.lock.get_or_init(|| {
            if let Some(given) = &self.lock_given {
                return given.clone();
            }
            let Some(root) = &self.root else { return BTreeSet::new() };
            let file = root.join("Cargo.lock");
            match fs::metadata(&file) {
                Ok(m) if m.len() <= 32 << 20 => {}
                _ => return BTreeSet::new(),
            }
            let text = fs::read_to_string(&file).unwrap_or_default();
            text.lines()
                .filter_map(|l| l.strip_prefix("name = \"")?.strip_suffix('"'))
                .map(str::to_string)
                .collect()
        })
    }

    fn has_file(&self, relative: &str) -> bool {
        // a path that leaves the checkout is no file of it
        if relative.starts_with('/') || relative.split('/').any(|p| p == "..") {
            return false;
        }
        self.root.as_ref().is_some_and(|root| root.join(relative).exists())
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the matcher

/// What is matched: one command of a step, or one `uses:` step.
#[derive(Clone, Debug, Default)]
pub struct Subject {
    pub program: String,
    pub args: Vec<String>,
    /// The programs that start it (`timeout`, `env`, `xargs`, `sudo`): a command is also what its wrappers are.
    pub wrappers: Vec<String>,
    /// Names of the variables set by the command, the step, the job and the workflow.
    pub env_names: BTreeSet<String>,
    pub action: Option<String>,
    pub error: Option<String>,
}

fn base(program: &str) -> &str {
    program.rsplit('/').next().unwrap_or(program)
}

fn assigned_name(assignment: &str) -> &str {
    assignment.split('=').next().unwrap_or(assignment)
}

/// Whether the action is `name` or below it: `actions/cache` is also `actions/cache/restore`.
fn action_is(action: &str, name: &str) -> bool {
    let action = action.split('@').next().unwrap_or(action);
    action == name || action.strip_prefix(name).is_some_and(|rest| rest.starts_with('/'))
}

/// The profile a cargo command builds with: `--release`, `--profile <name>`, or the one its subcommand uses.
pub fn profile_of(args: &[String]) -> String {
    let unquote = |a: &str| a.trim_matches(|c| c == '"' || c == '\'').to_string();
    let (mut named, mut release) = (None, false);
    let mut at = 0;
    while at < args.len() {
        let a = unquote(&args[at]);
        if a == "--" {
            break;
        }
        if a == "--release" || a == "-r" {
            release = true;
        } else if a == "--profile" {
            named = args.get(at + 1).map(|v| unquote(v));
            at += 1;
        } else if let Some(name) = a.strip_prefix("--profile=") {
            named = Some(name.to_string());
        }
        at += 1;
    }
    if let Some(name) = named {
        return name;
    }
    if release {
        return "release".to_string();
    }
    match args.iter().find(|a| !a.starts_with('-') && !a.starts_with('+')).map(String::as_str) {
        Some("install") => "release",
        Some("bench") => "bench",
        Some("test") => "test",
        _ => "dev",
    }
    .to_string()
}

/// A profile name as cargo writes it in a variable: capitals, and `_` for what is not a letter or a digit.
pub fn profile_env_name(profile: &str) -> String {
    profile.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_uppercase() } else { '_' }).collect()
}

/// The packages a cargo command names: `-p name`, `-pname`, `--package name`, `--package=name`.
fn cargo_packages(args: &[String]) -> Vec<String> {
    let unquote = |a: &str| a.trim_matches(|c| c == '"' || c == '\'').to_string();
    let mut out = Vec::new();
    let mut at = 0;
    while at < args.len() {
        let a = unquote(&args[at]);
        if a == "--" {
            break;
        }
        if a == "-p" || a == "--package" {
            if let Some(next) = args.get(at + 1) {
                out.push(unquote(next));
            }
            at += 1;
        } else if let Some(name) = a.strip_prefix("--package=") {
            out.push(name.to_string());
        } else if let Some(name) = a.strip_prefix("-p").filter(|n| !n.is_empty() && !n.starts_with('-')) {
            out.push(name.to_string());
        }
        at += 1;
    }
    out
}

/// The `-C lto` flag among the arguments of a command, as written, when it turns LTO on.
fn lto_flag(args: &[String]) -> Option<String> {
    let on = |value: &str| !matches!(value, "off" | "false" | "no" | "n" | "0");
    let mut at = 0;
    while at < args.len() {
        let a = args[at].trim_matches(|c| c == '"' || c == '\'');
        if let Some(rest) = a.strip_prefix("-Clto") {
            if rest.is_empty() || (rest.starts_with('=') && on(&rest[1..])) {
                return Some(a.to_string());
            }
        }
        if a == "-C" || a == "--codegen" {
            let next = args.get(at + 1).map(|v| v.trim_matches(|c| c == '"' || c == '\'')).unwrap_or("");
            if let Some(rest) = next.strip_prefix("lto") {
                if rest.is_empty() || (rest.starts_with('=') && on(&rest[1..])) {
                    return Some(format!("-C {next}"));
                }
            }
        }
        at += 1;
    }
    None
}

/// Whether a profile's `lto` value turns LTO on.
fn lto_value_is_on(value: &str) -> bool {
    matches!(value, "thin" | "fat" | "true")
}

/// Why a command is a C++ command that links, or `None`: the name of the program, `-x c++`, or a source of C++. A command with
/// `-c`, `-S`, `-E`, `-fsyntax-only` or `-M` makes no link line.
fn cxx_of(subject: &Subject) -> Option<String> {
    let args: Vec<&str> = subject.args.iter().map(|a| a.trim_matches(|c| c == '"' || c == '\'')).collect();
    if args.iter().any(|a| matches!(*a, "-c" | "-S" | "-E" | "-fsyntax-only" | "-M" | "-MM")) {
        return None;
    }
    let program = base(&subject.program);
    if matches!(program, "c++" | "g++" | "clang++") {
        return Some(format!("the program is {program}"));
    }
    // `-x <language>` says what the files are, whatever their endings: C++ only when one of them is C++
    let languages: Vec<&str> = args
        .iter()
        .enumerate()
        .filter_map(|(at, a)| if *a == "-x" { args.get(at + 1).copied() } else { a.strip_prefix("-x") })
        .filter(|l| !l.is_empty())
        .collect();
    if !languages.is_empty() {
        return languages.iter().any(|l| l.starts_with("c++")).then(|| "-x c++".to_string());
    }
    let source = args.iter().find(|a| {
        !a.starts_with('-') && [".cc", ".cpp", ".cxx", ".c++", ".C"].iter().any(|ext| a.len() > ext.len() && a.ends_with(ext))
    })?;
    Some(format!("the source {source}"))
}

/// Whether the entry is off: the version it waits for is there.
pub fn is_off(entry: &Workaround, facts: &Facts) -> Option<String> {
    let (tool, version) = entry.until.as_ref()?;
    let have = facts.tool_versions.get(tool)?;
    let (have_v, want_v) = (parse_version(have)?, parse_version(version)?);
    compare(&have_v, &want_v).is_ge().then(|| format!("{tool} {have} has the fix of {tool} {version}"))
}

/// Why the entry matches the subject: one sentence for each condition that held. `None` when one did not, or when
/// the entry is off.
pub fn matches(entry: &Workaround, subject: &Subject, facts: &Facts) -> Option<Vec<String>> {
    if is_off(entry, facts).is_some() {
        return None;
    }
    let w = &entry.when;
    let mut why = Vec::new();
    let has = |word: &String| subject.args.iter().any(|a| a.trim_matches(|c| c == '"' || c == '\'') == word);
    if !w.programs.is_empty() {
        let program = base(&subject.program);
        // `sh -c` is the program with a word among its arguments. A wrapper in front (`timeout 5 make`) is a program of the command too.
        let named = |p: &&String| match p.split_once(' ') {
            Some((name, word)) => name == program && has(&word.trim().to_string()),
            None => p.as_str() == program || subject.wrappers.iter().any(|wrapper| wrapper == p.as_str()),
        };
        let found = w.programs.iter().find(named)?;
        why.push(format!("the program is {found}"));
    }
    if !w.args_all.is_empty() {
        if !w.args_all.iter().all(has) {
            return None;
        }
        why.push(format!("its arguments have {}", w.args_all.join(" and ")));
    }
    if !w.args_any.is_empty() {
        let found = w.args_any.iter().find(|word| has(word))?;
        why.push(format!("its arguments have {found}"));
    }
    for name in &w.env_set {
        if !subject.env_names.contains(name) {
            return None;
        }
        why.push(format!("{name} is set"));
    }
    for name in &w.env_unset {
        if subject.env_names.contains(name) {
            return None;
        }
    }
    if !w.env_unset.is_empty() {
        why.push(format!("{} is not set", w.env_unset.join(" and ")));
    }
    if w.packages.is_some() {
        let (known, dynamic) = apt::packages_of(&subject.args)?;
        if known.is_empty() || !dynamic.is_empty() {
            return None;
        }
        let mut classes = Vec::new();
        for package in &known {
            let (class, _) = facts.apt.lookup(package);
            if !matches!(class, apt::Class::Data | apt::Class::Tool) {
                return None;
            }
            classes.push(format!("{package} ({})", class.name()));
        }
        why.push(format!("every package is a tool or data: {}", classes.join(", ")));
    }
    if let Some(name) = &w.action {
        let action = subject.action.as_deref()?;
        if !action_is(action, name) {
            return None;
        }
        why.push(format!("the action is {name}"));
    }
    if let Some(tool) = &w.tool {
        match &w.tool_versions {
            Some(range) => {
                let have = facts.tool_versions.get(tool)?;
                if !Range::parse(range).ok()?.holds(have) {
                    return None;
                }
                why.push(format!("{tool} is {have}, in {range}"));
            }
            None => why.push(format!("it needs the tool {tool}")),
        }
    }
    if let (Some(origin), Some(tool)) = (&w.tool_origin, &w.tool) {
        let have = facts.tool_origin.get(tool)?;
        let from_store = have == "store";
        if from_store != (origin == "store") {
            return None;
        }
        why.push(if from_store { format!("{tool} comes from the tool store") } else { format!("{tool} comes from somewhere else than the tool store ({have})") });
    }
    if let Some(mode) = w.lto.as_deref() {
        if let Some(flag) = lto_flag(&subject.args).filter(|_| mode == "on") {
            why.push(format!("its arguments have {flag}"));
        } else if base(&subject.program) == "cargo" {
            let profile = profile_of(&subject.args);
            let lto = facts.profile_lto(&profile).filter(|l| lto_value_is_on(l))?;
            why.push(format!("the profile {profile} has lto = {lto}"));
        } else {
            return None;
        }
    }
    if let Some(file) = &w.file {
        if !facts.has_file(file) {
            return None;
        }
        why.push(format!("the file {file} is there"));
    }
    if !w.lock_crate_any.is_empty() {
        let found = w.lock_crate_any.iter().find(|c| facts.lock_crates().contains(*c))?;
        why.push(format!("Cargo.lock has {found}"));
    }
    if !w.package_any.is_empty() {
        let packages = cargo_packages(&subject.args);
        let found = w.package_any.iter().find(|p| packages.contains(*p))?;
        why.push(format!("it builds {found}"));
    }
    if let Some(below) = w.codegen_units_below {
        if base(&subject.program) != "cargo" {
            return None;
        }
        let profile = profile_of(&subject.args);
        let have = facts.profile_codegen_units(&profile).filter(|n| *n < below)?;
        why.push(format!("the profile {profile} has codegen-units = {have}"));
    }
    if w.cxx_link {
        let cxx = cxx_of(subject)?;
        why.push(format!("it compiles C++ ({cxx}) and links it"));
    }
    if let Some(pattern) = &w.error {
        if !subject.error.as_deref().is_some_and(|e| e.contains(pattern.as_str())) {
            return None;
        }
        why.push(format!("the error says {pattern:?}"));
    }
    Some(why)
}

/// What the workaround does to a subject.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Applied {
    /// One line: what changes. The same text every time for the same input.
    pub summary: String,
    /// The command after a rewrite or an added flag.
    pub command: Option<String>,
    /// Variables the command gets.
    pub env: Vec<(String, String)>,
    /// Tools taken from the store.
    pub tools: Vec<String>,
    /// Flags of the engine that starts the program.
    pub engine_flags: Vec<String>,
    /// Words added at the end of the link line.
    pub link_args: Vec<String>,
}

fn command_text(subject: &Subject) -> String {
    let mut text = subject.program.clone();
    for arg in &subject.args {
        text.push(' ');
        text.push_str(arg);
    }
    text
}

/// Does the workaround. An entry that is not available does nothing and says so.
pub fn apply(entry: &Workaround, subject: &Subject) -> Applied {
    if !entry.available {
        return Applied { summary: format!("not available yet: {}", if entry.note.is_empty() { &entry.title } else { &entry.note }), ..Applied::default() };
    }
    match &entry.does {
        Does::Rewrite { from, to } => {
            let text = command_text(subject);
            let rewritten = text.replacen(from.as_str(), to, 1);
            Applied { summary: format!("rewrite {from:?} to {to:?}"), command: Some(rewritten), ..Applied::default() }
        }
        Does::SetEnv { env } | Does::Wrapper { env } => {
            // `{PROFILE}` in a name is the profile of the command: `CARGO_PROFILE_{PROFILE}_LTO` is `CARGO_PROFILE_PROD_RELEASE_LTO`
            let profile = profile_env_name(&profile_of(&subject.args));
            let env: Vec<(String, String)> = env.iter().map(|(k, v)| (k.replace("{PROFILE}", &profile), v.clone())).collect();
            let list: Vec<String> = env.iter().map(|(k, v)| format!("{k}={v}")).collect();
            Applied { summary: format!("set {}", list.join(" ")), env, ..Applied::default() }
        }
        Does::SwapTool { tool } => {
            let tools = match tool {
                Some(tool) => vec![tool.clone()],
                None => apt::packages_of(&subject.args).map(|(known, _)| known).unwrap_or_default(),
            };
            Applied { summary: format!("tool store: {}", tools.join(" ")), tools, ..Applied::default() }
        }
        Does::AddFlag { flags } => {
            // `{profile}` in a flag is the profile of the command, as it is written in the manifest
            let profile = profile_of(&subject.args);
            let flags: Vec<String> = flags.iter().map(|f| f.replace("{profile}", &profile)).collect();
            let mut args = subject.args.clone();
            // flags go in front of `--`: after it they would be the program's own
            let at = args.iter().position(|a| a == "--").unwrap_or(args.len());
            for (offset, flag) in flags.iter().enumerate() {
                if !args.contains(flag) {
                    args.insert(at + offset, flag.clone());
                }
            }
            let rewritten = Subject { args, ..subject.clone() };
            Applied { summary: format!("add {}", flags.join(" ")), command: Some(command_text(&rewritten)), ..Applied::default() }
        }
        Does::EngineFlag { flags, tool, env } => {
            let flags: Vec<String> = flags.iter().map(|f| f.replace("{tool}", tool.as_deref().unwrap_or(""))).collect();
            let mut parts = vec![format!("engine flag {}", flags.join(" "))];
            if !env.is_empty() {
                let list: Vec<String> = env.iter().map(|(k, v)| format!("{k}={v}")).collect();
                parts.push(format!("set {}", list.join(" ")));
            }
            Applied { summary: parts.join(", "), env: env.clone(), tools: tool.iter().cloned().collect(), engine_flags: flags, ..Applied::default() }
        }
        Does::LinkArgs { args, never } => {
            // at the end: a library goes after the files that use it. A word that is there is not added twice.
            let mut added = Vec::new();
            let mut all = subject.args.clone();
            for word in args.iter().filter(|w| !never.contains(w)) {
                if !all.contains(word) {
                    all.push(word.clone());
                    added.push(word.clone());
                }
            }
            let rewritten = Subject { args: all, ..subject.clone() };
            let never_text = if never.is_empty() { String::new() } else { format!(" and never {}", never.join(" ")) };
            Applied { summary: format!("add {} to the link line{never_text}", args.join(" ")), command: Some(command_text(&rewritten)), link_args: added, ..Applied::default() }
        }
        Does::EditSource { krate, file, edits } => {
            let count = if edits.len() == 1 { "1 edit".to_string() } else { format!("{} edits", edits.len()) };
            Applied { summary: format!("edit {file} of the crate {krate}: {count}"), ..Applied::default() }
        }
        Does::Shim { name } => Applied { summary: format!("shim {name}"), ..Applied::default() },
        Does::Nothing => Applied { summary: format!("no change: {}", if entry.note.is_empty() { &entry.title } else { &entry.note }), ..Applied::default() },
    }
}

// ---------------------------------------------------------------------------------------------------------------
// over a workflow

/// One workaround that a step of a job would use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// The key of the job in the file.
    pub job: String,
    /// The id of the job after its matrix.
    pub cell: String,
    pub step: usize,
    pub id: String,
    pub keeps: Keeps,
    pub available: bool,
    /// The entry rests on something that is not known yet.
    pub to_confirm: bool,
    pub why: Vec<String>,
    pub applied: Applied,
}

fn env_names(workflow: &Workflow, job: &Job, step_env: &BTreeMap<String, String>) -> BTreeSet<String> {
    workflow.env.keys().chain(job.env.keys()).chain(step_env.keys()).cloned().collect()
}

/// Every workaround that a step of the workflow would use, in the order of the jobs and steps. Over the `run:` steps
/// (each command of the script) and the `uses:` steps. Nothing is run and the workflow is not changed.
pub fn scan(workflow: &Workflow, set: &Set, facts: &Facts) -> Vec<Found> {
    let mut found = Vec::new();
    for job in &workflow.jobs {
        let mut push = |step: usize, subject: &Subject| {
            for entry in &set.entries {
                if let Some(why) = matches(entry, subject, facts) {
                    let duplicate = found.iter().any(|f: &Found| f.job == job.key && f.cell == job.id && f.step == step && f.id == entry.id);
                    if !duplicate {
                        found.push(Found {
                            job: job.key.clone(),
                            cell: job.id.clone(),
                            step,
                            id: entry.id.clone(),
                            keeps: entry.keeps,
                            available: entry.available,
                            to_confirm: entry.to_confirm,
                            why,
                            applied: apply(entry, subject),
                        });
                    }
                }
            }
        };
        for (index, commands) in job_commands(job) {
            let step = &job.steps[index];
            for command in commands {
                let mut names = env_names(workflow, job, &step.env);
                names.extend(command.env.iter().map(|a| assigned_name(a).to_string()));
                push(
                    index,
                    &Subject { program: command.program.clone(), args: command.args.clone(), wrappers: command.wrappers.clone(), env_names: names, action: None, error: None },
                );
            }
        }
        for (index, step) in job.steps.iter().enumerate() {
            if let What::Uses { action, .. } = &step.what {
                push(index, &Subject { env_names: env_names(workflow, job, &step.env), action: Some(action.clone()), ..Subject::default() });
            }
        }
    }
    found
}

/// The workaround of a recorded step again: for `explain`, which shows why each matched.
pub fn matching_ids<'a>(found: &'a [Found], job: &str, step: usize) -> Vec<&'a Found> {
    found.iter().filter(|f| (f.job == job || f.cell == job) && f.step == step).collect()
}

// ---------------------------------------------------------------------------------------------------------------
// proofs

/// The workflow of a fixture: built in, or a file next to the entries.
fn fixture_text(name: &str, folder: Option<&Path>) -> Result<String, String> {
    if let Some((_, text)) = BUILT_IN_FIXTURES.iter().find(|(n, _)| *n == name) {
        return Ok((*text).to_string());
    }
    if name.contains('/') || name.contains("..") {
        return Err(format!("the fixture {name:?} is not a file name"));
    }
    let folder = folder.ok_or_else(|| format!("the fixture {name} is not built in and there is no folder to read it from"))?;
    let file = folder.join("fixtures").join(name);
    fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))
}

/// Runs the proof of an entry: the fixture is read, the entry is matched over it, and the steps that must match do,
/// the steps that must not do not, and the first match comes to what the proof says.
pub fn prove(entry: &Workaround, folder: Option<&Path>) -> Result<(), String> {
    let id = &entry.id;
    let text = fixture_text(&entry.proof.fixture, folder).map_err(|e| format!("{id}: {e}"))?;
    let workflow = crate::workflow::read(&text, &entry.proof.fixture, &Options::default()).map_err(|e| format!("{id}: the fixture: {e}"))?;
    let only = Set { entries: vec![entry.clone()], sources: Vec::new() };
    let facts = Facts::for_proof(&entry.proof);
    let found = scan(&workflow, &only, &facts);
    let at = |spec: &str| -> Result<(String, usize), String> {
        let (job, step) = spec.rsplit_once(':').ok_or_else(|| format!("{id}: {spec:?} is not job:step"))?;
        Ok((job.to_string(), step.parse().map_err(|_| format!("{id}: {spec:?} is not job:step"))?))
    };
    for spec in &entry.proof.matches {
        let (job, step) = at(spec)?;
        if matching_ids(&found, &job, step).is_empty() {
            return Err(format!("{id}: the proof says {spec} matches, and it does not"));
        }
    }
    for spec in &entry.proof.not_matches {
        let (job, step) = at(spec)?;
        if !matching_ids(&found, &job, step).is_empty() {
            return Err(format!("{id}: the proof says {spec} does not match, and it does"));
        }
    }
    let (job, step) = at(&entry.proof.matches[0])?;
    let first = matching_ids(&found, &job, step).first().map(|f| f.applied.summary.clone()).unwrap_or_default();
    if first != entry.proof.applied {
        return Err(format!("{id}: the proof says {:?}, the workaround comes to {first:?}", entry.proof.applied));
    }
    let outside = found.iter().find(|f| !entry.proof.matches.contains(&format!("{}:{}", f.job, f.step)));
    if let Some(extra) = outside {
        return Err(format!("{id}: it also matches {}:{}, which the proof does not list", extra.job, extra.step));
    }
    Ok(())
}

/// The proofs of all entries. The message of each failure.
pub fn prove_all(set: &Set, folder: Option<&Path>) -> Vec<String> {
    set.entries.iter().filter_map(|e| prove(e, folder).err()).collect()
}

// ---------------------------------------------------------------------------------------------------------------
// the plan of a workflow: what `check` says

/// What a job would use and what it has no way for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JobPlan {
    pub job: String,
    pub cell: String,
    pub used: Vec<Found>,
    /// Steps that have a finding that is not ok and no workaround that is available: `(step, what, verdict)`.
    pub without: Vec<(usize, String, String)>,
}

/// For each job: the workarounds it would use, and the steps that are still without one. `blocked` are the findings
/// of the check that are not ok: `(job key, cell, step, what, verdict)`.
pub fn plan(found: &[Found], blocked: &[(String, String, Option<usize>, String, String)], jobs: &[(String, String)]) -> Vec<JobPlan> {
    jobs.iter()
        .map(|(key, cell)| {
            let used: Vec<Found> = found.iter().filter(|f| &f.job == key && &f.cell == cell).cloned().collect();
            let mut without = Vec::new();
            for (job, c, step, what, verdict) in blocked {
                if job != key || c != cell {
                    continue;
                }
                let covered = step.is_some_and(|s| used.iter().any(|f| f.step == s && f.available));
                if !covered {
                    let entry = (step.unwrap_or(usize::MAX), what.clone(), verdict.clone());
                    if !without.contains(&entry) {
                        without.push(entry);
                    }
                }
            }
            JobPlan { job: key.clone(), cell: cell.clone(), used, without }
        })
        .filter(|p| !p.used.is_empty() || !p.without.is_empty())
        .collect()
}

pub fn plan_text(plans: &[JobPlan]) -> String {
    let mut text = String::new();
    for plan in plans {
        text.push_str(&format!("  {}\n", plan.cell));
        for f in &plan.used {
            if f.available {
                let confirm = if f.to_confirm { ", to confirm" } else { "" };
                text.push_str(&format!("    step {}: {} ({}{confirm}): {}\n", f.step + 1, f.id, f.keeps.name(), f.applied.summary));
            } else {
                text.push_str(&format!("    step {}: {} (not available yet)\n", f.step + 1, f.id));
            }
        }
        for (step, what, verdict) in &plan.without {
            let step = if *step == usize::MAX { "-".to_string() } else { (step + 1).to_string() };
            text.push_str(&format!("    step {step}: no workaround for {what} ({verdict})\n"));
        }
    }
    text
}

pub fn plan_json(plans: &[JobPlan]) -> Value {
    Value::Array(
        plans
            .iter()
            .map(|p| {
                json!({
                    "job": p.job,
                    "cell": p.cell,
                    "used": p.used.iter().map(|f| json!({"step": f.step, "id": f.id, "keeps": f.keeps.name(), "available": f.available, "to_confirm": f.to_confirm, "why": f.why, "summary": f.applied.summary})).collect::<Vec<_>>(),
                    "without": p.without.iter().map(|(step, what, verdict)| json!({"step": if *step == usize::MAX { Value::Null } else { Value::from(*step) }, "what": what, "verdict": verdict})).collect::<Vec<_>>(),
                })
            })
            .collect(),
    )
}

#[cfg(test)]
#[path = "workaround_test.rs"]
mod tests;
