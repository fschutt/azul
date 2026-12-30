//! `azci regress`: our own test suite, to move to a new Wasmer or new tools and see that nothing went back.
//!
//! The cases are in `regress/cases/<id>/case.toml` with the programs they run next to it, the format is `regress/case-format.toml`.
//! `regress run` runs each case against each engine given (our patched build, the stock release, a candidate) and prints one
//! matrix. `regress tools` runs the tool smokes against `baseline.toml` and says what moved. `regress baseline --update --yes` is the
//! only thing that writes `baseline.toml`.
//!
//! Verdicts: `ok`, `REGRESSION` (our build fails), `DROPPABLE` (a patch is not needed: stock or candidate passes), `STILL-NEEDED`,
//! `NEWS` (a known gap passes), `known-gap`, `FAIL` (stock fails a case that is no patch), `SKIP` (a need is not met, with the
//! reason). Nothing is skipped without a line saying so. The exit code is 1 when a case is a `REGRESSION` or a `FAIL`; with
//! `--strict` also when one is a `SKIP` or `DROPPABLE`; 2 for a case that cannot be read.

use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use serde_json::{json, Value};

use crate::{engine::{Runtime, WasmerChild}, job::Store, say, secrets, system::{Ended, LIMIT_EXIT}, textfmt::{cut, id12, one_line}, tool_use};

/// The format of `baseline.toml`.
const BASELINE_FORMAT: i64 = 1;
/// A log longer than this is read from its end.
const MOST_LOG_BYTES: u64 = 20 << 20;
/// The longest time a case may take, and what it gets when it names none.
const LONGEST_TIMEOUT_S: u64 = 3600;
const DEFAULT_TIMEOUT_S: u64 = 300;
/// A run is not called slow for less than this many seconds over the baseline: a smoke of a tenth of a second does not fail
/// because it took a second one day.
const TIME_SLACK_S: f64 = 1.0;
/// More cases than this in a folder are not read.
const MOST_CASES: usize = 2000;
/// Lines of the output kept for a case that failed.
const TAIL_LINES: usize = 25;
const MOST_LINE: usize = 240;
/// So many scripts are listed before the person says that they may run.
const MOST_SHOWN: usize = 20;

const USAGE: &str = "usage: azci regress VERB (`azci regress --help` lists the verbs)";

// ---------------------------------------------------------------------------------------------------------------
// the roles and the verdicts

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Role {
    /// Our build of Wasmer.
    Patched,
    /// The Wasmer release we have patches for, without them.
    Stock,
    /// The new Wasmer we want to move to, without our patches.
    Candidate,
}

impl Role {
    pub fn name(self) -> &'static str {
        match self {
            Role::Patched => "patched",
            Role::Stock => "stock",
            Role::Candidate => "candidate",
        }
    }

    fn env(self) -> &'static str {
        match self {
            Role::Patched => "AZCI_ENGINE_PATCHED",
            Role::Stock => "AZCI_ENGINE_STOCK",
            Role::Candidate => "AZCI_ENGINE_CANDIDATE",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Word {
    Ok,
    Regression,
    Droppable,
    StillNeeded,
    News,
    KnownGap,
    Skip,
    Fail,
    Invalid,
}

impl Word {
    pub fn name(self) -> &'static str {
        match self {
            Word::Ok => "ok",
            Word::Regression => "REGRESSION",
            Word::Droppable => "DROPPABLE",
            Word::StillNeeded => "STILL-NEEDED",
            Word::News => "NEWS",
            Word::KnownGap => "known-gap",
            Word::Skip => "SKIP",
            Word::Fail => "FAIL",
            Word::Invalid => "INVALID",
        }
    }

    /// The verdicts that fail a run.
    fn fails(self, strict: bool) -> bool {
        match self {
            Word::Regression | Word::Fail | Word::Invalid => true,
            Word::Skip | Word::Droppable => strict,
            _ => false,
        }
    }
}

/// The word of a case that ran, and a short comment. The words are those of `regress/case-format.toml`.
pub fn verdict(case: &Case, role: Role, passed: bool) -> (Word, String) {
    let seen = match &case.stock {
        Some(s) if !s.result.is_empty() && !s.seen.is_empty() => format!("stock was {} ({})", s.result, s.seen),
        _ => String::new(),
    };
    if let Some(gap) = &case.known_gap {
        return if passed { (Word::News, format!("passes, known to fail: {gap}")) } else { (Word::KnownGap, gap.clone()) };
    }
    if role == Role::Patched {
        return if passed { (Word::Ok, String::new()) } else { (Word::Regression, String::new()) };
    }
    if case.engine_patch {
        let moved = match (&case.stock, role, passed) {
            (Some(s), Role::Stock, true) if s.result == "fails" => "; it was recorded as failing: it moved".to_string(),
            (Some(s), Role::Stock, false) if s.result == "passes" => "; it was recorded as passing: it moved".to_string(),
            _ => String::new(),
        };
        return if passed {
            (Word::Droppable, format!("the patch is not needed here; {seen}{moved}"))
        } else {
            (Word::StillNeeded, format!("{seen}{moved}"))
        };
    }
    if passed {
        (Word::Ok, String::new())
    } else if role == Role::Stock {
        (Word::Fail, seen)
    } else {
        (Word::Regression, seen)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the case

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Needs {
    pub arch: Vec<String>,
    pub os: Vec<String>,
    pub tools: Vec<String>,
    pub network: bool,
    pub engine_features: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub setup: Option<String>,
    pub command: String,
    pub timeout_s: u64,
    pub env: Vec<(String, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FileCheck {
    pub path: String,
    pub content: Option<String>,
    pub absent: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MeasureCheck {
    pub name: String,
    pub max: Option<f64>,
    pub min: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pass {
    pub exit: i64,
    pub stdout_has: Vec<String>,
    pub stdout_not: Vec<String>,
    pub files: Vec<FileCheck>,
    pub measures: Vec<MeasureCheck>,
}

/// What an engine without our patches did when it was last seen.
#[derive(Clone, Debug, PartialEq)]
pub struct Stock {
    pub result: String,
    pub seen: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Case {
    pub id: String,
    pub title: String,
    pub guards: Vec<String>,
    pub kind: String,
    pub owner: String,
    pub engine_patch: bool,
    pub known_gap: Option<String>,
    pub needs: Needs,
    pub run: Run,
    pub pass: Pass,
    pub stock: Option<Stock>,
    /// The folder of the case: the programs it runs are there.
    pub dir: PathBuf,
}

/// A name of a case or of a file: plain, so that it cannot point out of its folder.
pub fn plain_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 80 && !id.starts_with('.') && id.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c))
}

fn only_keys(table: &toml::Table, allowed: &[&str], place: &str) -> Result<(), String> {
    for key in table.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(format!("{place}: the key {key:?} is not one of the format ({})", allowed.join(", ")));
        }
    }
    Ok(())
}

fn text_of(table: &toml::Table, key: &str, place: &str) -> Result<Option<String>, String> {
    match table.get(key) {
        None => Ok(None),
        Some(toml::Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(format!("{place}: {key} is not a text")),
    }
}

fn strings_of(table: &toml::Table, key: &str, place: &str) -> Result<Vec<String>, String> {
    match table.get(key) {
        None => Ok(Vec::new()),
        Some(toml::Value::Array(items)) => items
            .iter()
            .map(|v| match v {
                toml::Value::String(s) => Ok(s.clone()),
                _ => Err(format!("{place}: {key} holds something that is not a text")),
            })
            .collect(),
        Some(_) => Err(format!("{place}: {key} is not a list of texts")),
    }
}

fn bool_of(table: &toml::Table, key: &str, place: &str) -> Result<bool, String> {
    match table.get(key) {
        None => Ok(false),
        Some(toml::Value::Boolean(b)) => Ok(*b),
        Some(_) => Err(format!("{place}: {key} is not true or false")),
    }
}

fn number_of(table: &toml::Table, key: &str, place: &str) -> Result<Option<f64>, String> {
    match table.get(key) {
        None => Ok(None),
        Some(toml::Value::Integer(i)) => Ok(Some(*i as f64)),
        Some(toml::Value::Float(f)) => Ok(Some(*f)),
        Some(_) => Err(format!("{place}: {key} is not a number")),
    }
}

fn table_of<'a>(table: &'a toml::Table, key: &str, place: &str) -> Result<Option<&'a toml::Table>, String> {
    match table.get(key) {
        None => Ok(None),
        Some(toml::Value::Table(t)) => Ok(Some(t)),
        Some(_) => Err(format!("{place}: {key} is not a table")),
    }
}

fn one_of(value: &str, allowed: &[&str], what: &str, place: &str) -> Result<(), String> {
    if allowed.contains(&value) {
        Ok(())
    } else {
        Err(format!("{place}: {what} {value:?} is none of {}", allowed.join(", ")))
    }
}

/// The case in the text of its `case.toml`. `id` is the name of the folder, `dir` the folder.
pub fn parse_case(text: &str, id: &str, dir: &Path) -> Result<Case, String> {
    let place = format!("{}/case.toml", dir.display());
    let table: toml::Table = text.parse().map_err(|e| format!("{place}: {e}"))?;
    only_keys(&table, &["id", "title", "guards", "kind", "owner", "engine_patch", "known_gap", "needs", "run", "pass", "stock"], &place)?;
    for key in ["id", "title", "guards", "kind", "owner", "run", "pass"] {
        if !table.contains_key(key) {
            return Err(format!("{place}: the key {key:?} is missing"));
        }
    }
    let named = text_of(&table, "id", &place)?.unwrap_or_default();
    if named != id {
        return Err(format!("{place}: id {named:?} is not the name of the folder"));
    }
    let kind = text_of(&table, "kind", &place)?.unwrap_or_default();
    one_of(&kind, &["engine", "tool", "build", "fact"], "kind", &place)?;
    let owner = text_of(&table, "owner", &place)?.unwrap_or_default();
    one_of(&owner, &["tools", "app"], "owner", &place)?;

    let needs = match table_of(&table, "needs", &place)? {
        None => Needs::default(),
        Some(t) => {
            let place = format!("{place} [needs]");
            only_keys(t, &["arch", "os", "tools", "network", "engine_features"], &place)?;
            let needs = Needs {
                arch: strings_of(t, "arch", &place)?,
                os: strings_of(t, "os", &place)?,
                tools: strings_of(t, "tools", &place)?,
                network: bool_of(t, "network", &place)?,
                engine_features: strings_of(t, "engine_features", &place)?,
            };
            for a in &needs.arch {
                one_of(a, &["x86_64", "aarch64"], "arch", &place)?;
            }
            for o in &needs.os {
                one_of(o, &["linux", "macos"], "os", &place)?;
            }
            for f in &needs.engine_features {
                one_of(f, &["napi"], "engine feature", &place)?;
            }
            for t in &needs.tools {
                if !plain_id(t) {
                    return Err(format!("{place}: {t:?} cannot be the name of a tool"));
                }
            }
            needs
        }
    };

    let run_table = table_of(&table, "run", &place)?.ok_or_else(|| format!("{place}: [run] is missing"))?;
    let run = {
        let place = format!("{place} [run]");
        only_keys(run_table, &["setup", "command", "timeout", "env"], &place)?;
        let command = text_of(run_table, "command", &place)?.ok_or_else(|| format!("{place}: no command"))?;
        let setup = text_of(run_table, "setup", &place)?.filter(|s| !s.trim().is_empty());
        for (part, script) in [("command", Some(&command)), ("setup", setup.as_ref())] {
            if let Some(found) = script.and_then(|s| placeholder_in(s)) {
                return Err(format!("{place}: {part} holds {found}. A script reads the folders from its environment, for example \"$AZCI_CASE/a.c\""));
            }
        }
        let timeout_s = match number_of(run_table, "timeout", &place)? {
            None => DEFAULT_TIMEOUT_S,
            Some(t) if t >= 1.0 => (t as u64).min(LONGEST_TIMEOUT_S),
            Some(_) => return Err(format!("{place}: timeout is under one second")),
        };
        let mut env = Vec::new();
        if let Some(t) = table_of(run_table, "env", &place)? {
            for (name, value) in t {
                let toml::Value::String(value) = value else { return Err(format!("{place}: env {name} is not a text")) };
                if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                    return Err(format!("{place}: {name:?} cannot be the name of a variable"));
                }
                env.push((name.clone(), value.clone()));
            }
        }
        Run { setup, command, timeout_s, env }
    };

    let pass_table = table_of(&table, "pass", &place)?.ok_or_else(|| format!("{place}: [pass] is missing"))?;
    let pass = {
        let place = format!("{place} [pass]");
        only_keys(pass_table, &["exit", "stdout_has", "stdout_not", "file", "measure"], &place)?;
        let exit = match pass_table.get("exit") {
            None => 0,
            Some(toml::Value::Integer(i)) => *i,
            Some(_) => return Err(format!("{place}: exit is not a whole number")),
        };
        let mut files = Vec::new();
        match pass_table.get("file") {
            None => {}
            Some(toml::Value::Array(items)) => {
                for item in items {
                    let toml::Value::Table(t) = item else { return Err(format!("{place}: file is not a list of tables")) };
                    only_keys(t, &["path", "content", "absent"], &format!("{place} file"))?;
                    let path = text_of(t, "path", &place)?.ok_or_else(|| format!("{place}: a file has no path"))?;
                    if !relative_inside(&path) {
                        return Err(format!("{place}: the path {path:?} is not below the work folder"));
                    }
                    files.push(FileCheck { path, content: text_of(t, "content", &place)?, absent: bool_of(t, "absent", &place)? });
                }
            }
            Some(_) => return Err(format!("{place}: file is not a list of tables")),
        }
        let mut measures = Vec::new();
        match pass_table.get("measure") {
            None => {}
            Some(toml::Value::Array(items)) => {
                for item in items {
                    let toml::Value::Table(t) = item else { return Err(format!("{place}: measure is not a list of tables")) };
                    only_keys(t, &["name", "max", "min"], &format!("{place} measure"))?;
                    let name = text_of(t, "name", &place)?.ok_or_else(|| format!("{place}: a measure has no name"))?;
                    let (max, min) = (number_of(t, "max", &place)?, number_of(t, "min", &place)?);
                    if max.is_none() && min.is_none() {
                        return Err(format!("{place}: the measure {name} has neither max nor min"));
                    }
                    measures.push(MeasureCheck { name, max, min });
                }
            }
            Some(_) => return Err(format!("{place}: measure is not a list of tables")),
        }
        Pass {
            exit,
            stdout_has: strings_of(pass_table, "stdout_has", &place)?,
            stdout_not: strings_of(pass_table, "stdout_not", &place)?,
            files,
            measures,
        }
    };

    let stock = match table_of(&table, "stock", &place)? {
        None => None,
        Some(t) => {
            let place = format!("{place} [stock]");
            only_keys(t, &["result", "seen"], &place)?;
            let result = text_of(t, "result", &place)?.unwrap_or_default();
            one_of(&result, &["fails", "passes", "unknown"], "result", &place)?;
            Some(Stock { result, seen: text_of(t, "seen", &place)?.unwrap_or_default() })
        }
    };
    let guards = strings_of(&table, "guards", &place)?;
    Ok(Case {
        id: id.to_string(),
        title: text_of(&table, "title", &place)?.unwrap_or_default(),
        guards,
        kind,
        owner,
        engine_patch: bool_of(&table, "engine_patch", &place)?,
        known_gap: text_of(&table, "known_gap", &place)?.filter(|g| !g.trim().is_empty()),
        needs,
        run,
        pass,
        stock,
        dir: dir.to_path_buf(),
    })
}

/// A relative path that stays below its folder.
fn relative_inside(path: &str) -> bool {
    let p = Path::new(path);
    !path.is_empty() && p.is_relative() && p.components().all(|c| matches!(c, std::path::Component::Normal(_) | std::path::Component::CurDir))
}

/// The ids of the cases in `<dir>/cases`, in order.
pub fn list_ids(dir: &Path) -> Result<Vec<String>, String> {
    let cases = dir.join("cases");
    let entries = fs::read_dir(&cases).map_err(|e| format!("{}: {e}", cases.display()))?;
    let mut ids = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| format!("{}: {e}", cases.display()))?;
        if !entry.file_type().map_or(false, |t| t.is_dir()) {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        ids.push(name);
        if ids.len() > MOST_CASES {
            return Err(format!("{}: more than {MOST_CASES} cases; the rest are not read", cases.display()));
        }
    }
    ids.sort();
    Ok(ids)
}

pub fn load_case(dir: &Path, id: &str) -> Result<Case, String> {
    if !plain_id(id) {
        return Err(format!("{id:?} cannot be the name of a case"));
    }
    let folder = dir.join("cases").join(id);
    let file = folder.join("case.toml");
    let text = fs::read_to_string(&file).map_err(|e| format!("no case {id}: {}: {e}", file.display()))?;
    parse_case(&text, id, &folder)
}

// ---------------------------------------------------------------------------------------------------------------
// the baseline

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub hash: Option<String>,
    pub seconds: Option<f64>,
    pub tolerance: f64,
    pub machine: Option<String>,
    pub recorded: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Baseline {
    pub cases: BTreeMap<String, Entry>,
}

impl Baseline {
    pub fn parse(text: &str) -> Result<Baseline, String> {
        let table: toml::Table = text.parse().map_err(|e| format!("baseline.toml: {e}"))?;
        only_keys(&table, &["format", "case"], "baseline.toml")?;
        match table.get("format") {
            Some(toml::Value::Integer(BASELINE_FORMAT)) => {}
            _ => return Err(format!("baseline.toml: format is not {BASELINE_FORMAT}")),
        }
        let mut cases = BTreeMap::new();
        if let Some(toml::Value::Table(all)) = table.get("case") {
            for (id, value) in all {
                let place = format!("baseline.toml [case.{id}]");
                let toml::Value::Table(t) = value else { return Err(format!("{place}: not a table")) };
                only_keys(t, &["hash", "seconds", "tolerance", "machine", "recorded"], &place)?;
                let tolerance = number_of(t, "tolerance", &place)?.unwrap_or(1.0);
                if !(0.0..=1000.0).contains(&tolerance) {
                    return Err(format!("{place}: tolerance {tolerance} is not between 0 and 1000"));
                }
                cases.insert(
                    id.clone(),
                    Entry {
                        hash: text_of(t, "hash", &place)?,
                        seconds: number_of(t, "seconds", &place)?,
                        tolerance,
                        machine: text_of(t, "machine", &place)?,
                        recorded: text_of(t, "recorded", &place)?,
                    },
                );
            }
        } else if table.contains_key("case") {
            return Err("baseline.toml: case is not a table".to_string());
        }
        Ok(Baseline { cases })
    }

    pub fn load(path: &Path) -> Result<Baseline, String> {
        crate::step_place::no_link(path)?;
        match fs::read_to_string(path) {
            Ok(text) => Baseline::parse(&text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Baseline::default()),
            Err(e) => Err(format!("{}: {e}", path.display())),
        }
    }

    /// The file, in the layout `regress/` had before this program wrote it.
    pub fn text(&self) -> String {
        let mut out = String::from(
            "# The reference of the cases that compare an output hash and a time. Changed only by\n#   azci regress baseline --update --yes\n# never by hand and never by a run. seconds and tolerance: a run fails when it takes longer than seconds * (1 + tolerance) + 1 s.\nformat = 1\n\n",
        );
        for (id, e) in &self.cases {
            out.push_str(&format!("[case.{id}]\n"));
            if let Some(h) = &e.hash {
                out.push_str(&format!("hash = {}\n", toml_text(h)));
            }
            if let Some(s) = e.seconds {
                out.push_str(&format!("seconds = {s:.1}\n"));
            }
            out.push_str(&format!("tolerance = {:?}\n", e.tolerance));
            if let Some(m) = &e.machine {
                out.push_str(&format!("machine = {}\n", toml_text(m)));
            }
            if let Some(r) = &e.recorded {
                out.push_str(&format!("recorded = {}\n", toml_text(r)));
            }
            out.push('\n');
        }
        out
    }
}

/// A text as a TOML basic string.
fn toml_text(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The day, as `YYYY-MM-DD` (UTC).
fn today() -> String {
    crate::cache_meta::day_of(crate::clock::now_s())
}

// ---------------------------------------------------------------------------------------------------------------
// what a run of a case is held against

/// The lines `MEASURE <name> <number>` of the output: the last of a name counts.
pub fn measures_of(out: &str) -> BTreeMap<String, f64> {
    let mut found = BTreeMap::new();
    for line in out.lines() {
        let mut words = line.split_whitespace();
        if words.next() == Some("MEASURE") {
            if let (Some(name), Some(value), None) = (words.next(), words.next(), words.next()) {
                if let Ok(v) = value.parse::<f64>() {
                    found.insert(name.to_string(), v);
                }
            }
        }
    }
    found
}

/// A line `SKIP <reason>` of the output of a command that exited 0: the case found out while it ran that a need is not met
/// (a thing `needs` cannot say), and says what.
pub fn skip_line(out: &str) -> Option<String> {
    out.lines().find_map(|line| line.strip_prefix("SKIP ").map(str::trim).filter(|r| !r.is_empty()).map(str::to_string))
}

/// The first line `HASH <hex>` of the output.
pub fn hash_of(out: &str) -> Option<String> {
    out.lines().find_map(|line| {
        let mut words = line.split_whitespace();
        match (words.next(), words.next(), words.next()) {
            (Some("HASH"), Some(h), None) => Some(h.to_string()),
            _ => None,
        }
    })
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Checked {
    /// What is wrong; empty when the case passes.
    pub bad: Vec<String>,
    pub measures: BTreeMap<String, f64>,
    pub hash: Option<String>,
}

/// The case held against what it printed. The baseline counts for our build and a candidate, not for stock.
pub fn evaluate(case: &Case, out: &str, code: i64, seconds: f64, work: &Path, role: Role, baseline: &Baseline) -> Checked {
    let p = &case.pass;
    let mut bad = Vec::new();
    if code != p.exit {
        bad.push(format!("exit {code}, expected {}", p.exit));
    }
    let lines: Vec<&str> = out.lines().collect();
    for s in &p.stdout_has {
        if !lines.iter().any(|l| l.contains(s.as_str())) {
            bad.push(format!("output has no line with {s:?}"));
        }
    }
    for s in &p.stdout_not {
        if lines.iter().any(|l| l.contains(s.as_str())) {
            bad.push(format!("output has a line with {s:?}"));
        }
    }
    for f in &p.files {
        let path = work.join(&f.path);
        if f.absent {
            if path.exists() {
                bad.push(format!("{} exists", f.path));
            }
        } else if !path.is_file() {
            bad.push(format!("{} is missing", f.path));
        } else if let Some(want) = &f.content {
            match fs::read_to_string(&path) {
                Ok(got) if got.trim() == want.trim() => {}
                _ => bad.push(format!("{} has other content", f.path)),
            }
        }
    }
    let mut measures = measures_of(out);
    measures.entry("seconds".to_string()).or_insert(seconds);
    for m in &p.measures {
        let Some(v) = measures.get(&m.name).copied() else {
            bad.push(format!("no MEASURE line for {}", m.name));
            continue;
        };
        if let Some(max) = m.max {
            if v > max {
                bad.push(format!("{} {v} is over {max}", m.name));
            }
        }
        if let Some(min) = m.min {
            if v < min {
                bad.push(format!("{} {v} is under {min}", m.name));
            }
        }
    }
    let hash = hash_of(out);
    if let (Some(b), true) = (baseline.cases.get(&case.id), role != Role::Stock) {
        if let Some(want) = &b.hash {
            match &hash {
                Some(h) if h == want => {}
                Some(h) => bad.push(format!("output hash {} differs from the baseline {}", id12(h), id12(want))),
                None => bad.push(format!("output hash missing, the baseline has {}", id12(want))),
            }
        }
        if let Some(s) = b.seconds {
            if seconds > s * (1.0 + b.tolerance) + TIME_SLACK_S {
                bad.push(format!("{seconds:.1} s is over the baseline {s:.1} s with tolerance {} and {TIME_SLACK_S} s of slack", b.tolerance));
            }
        }
    }
    Checked { bad, measures, hash }
}

// ---------------------------------------------------------------------------------------------------------------
// running a case

#[derive(Clone, Debug)]
pub struct Engine {
    pub role: Role,
    pub path: PathBuf,
}

/// What is the same for each run.
pub struct Context<'a> {
    pub store: &'a Store,
    /// The folder every run gets a folder of its own in.
    pub work: PathBuf,
    /// This program: the cases that run AzCI itself find it in `$AZCI_BIN`.
    pub azci: PathBuf,
    /// A run that passed leaves no folder, unless this is set.
    pub keep: bool,
    pub baseline: Baseline,
}

#[derive(Clone, Debug)]
pub struct Outcome {
    pub id: String,
    pub role: Role,
    pub word: Word,
    pub seconds: f64,
    /// What is wrong, or `passes`, or the reason of a skip.
    pub detail: String,
    pub comment: String,
    pub measures: BTreeMap<String, f64>,
    pub hash: Option<String>,
    /// The last lines of a case that did not pass.
    pub tail: Vec<String>,
    pub folder: Option<PathBuf>,
}

impl Outcome {
    fn plain(id: &str, role: Role, word: Word, detail: String) -> Outcome {
        Outcome {
            id: id.to_string(),
            role,
            word,
            seconds: 0.0,
            detail,
            comment: String::new(),
            measures: BTreeMap::new(),
            hash: None,
            tail: Vec::new(),
            folder: None,
        }
    }

    pub fn json(&self) -> Value {
        json!({
            "case": self.id,
            "role": self.role.name(),
            "verdict": self.word.name(),
            "seconds": (self.seconds * 10.0).round() / 10.0,
            "detail": self.detail,
            "comment": self.comment,
            "measures": self.measures.iter().filter(|(k, _)| k.as_str() != "seconds").collect::<BTreeMap<_, _>>(),
            "hash": self.hash,
        })
    }
}

/// `AZCI_TOOL_<NAME>`: the name in capitals, every other letter an underscore.
pub fn tool_var(name: &str) -> String {
    let upper: String = name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_uppercase() } else { '_' }).collect();
    format!("AZCI_TOOL_{upper}")
}

fn arch_name() -> &'static str {
    std::env::consts::ARCH
}

fn os_name() -> &'static str {
    std::env::consts::OS
}

/// Whether this engine knows the feature.
fn engine_has(wasmer: &Path, feature: &str) -> Result<bool, String> {
    WasmerChild::new(wasmer).has(feature)
}

/// The path of a tool of a case. The variable names it, else the tool store has it. `Err` is the reason for a skip.
fn tool_path(ctx: &Context, engine: &Engine, name: &str) -> Result<String, String> {
    let var = tool_var(name);
    if let Some(v) = std::env::var_os(&var).filter(|v| !v.is_empty()) {
        let path = PathBuf::from(&v);
        return if path.exists() { Ok(path.display().to_string()) } else { Err(format!("{var} names {}, which is not there", path.display())) };
    }
    if name == "wasixcc" {
        return Err(format!("wasixcc is not in the tool store; set {var} to its bin folder"));
    }
    let used = tool_use::fetch(ctx.store, &[name.to_string()], &mut secrets::Wanted::default()).map_err(|e| format!("tool {name}: {e}"))?;
    let used = used.into_iter().next().ok_or_else(|| format!("tool {name}: the store gave nothing"))?;
    tool_use::package(ctx.store, &WasmerChild::new(&engine.path), &used).map(|p| p.display().to_string()).map_err(|e| format!("tool {name}: {e}"))
}

/// The reason a case cannot run here, if it cannot. The tools it needs are returned with their paths.
fn needs_met(case: &Case, engine: &Engine, ctx: &Context) -> Result<Vec<(String, String)>, String> {
    let n = &case.needs;
    if !n.arch.is_empty() && !n.arch.iter().any(|a| a == arch_name()) {
        return Err(format!("needs {}; this machine is {}", n.arch.join("/"), arch_name()));
    }
    if !n.os.is_empty() && !n.os.iter().any(|o| o == os_name()) {
        return Err(format!("needs {}; this machine is {}", n.os.join("/"), os_name()));
    }
    if n.network && std::env::var_os("AZCI_NO_NETWORK").is_some_and(|v| !v.is_empty()) {
        return Err("needs the network; AZCI_NO_NETWORK is set".to_string());
    }
    for f in &n.engine_features {
        if !engine_has(&engine.path, f)? {
            return Err(format!("this engine has no {f}"));
        }
    }
    let mut tools = Vec::new();
    for name in &n.tools {
        tools.push((name.clone(), tool_path(ctx, engine, name)?));
    }
    Ok(tools)
}

/// The first `{work}`, `{case}`, `{wasmer}`, `{azci}` or `{tool:NAME}` in a script. They stand for a path in `[run] env` only: put into a script, a
/// folder with the name `a"; rm b; "` would become a part of it.
fn placeholder_in(script: &str) -> Option<&str> {
    script.match_indices('{').find_map(|(at, _)| {
        let rest = &script[at..];
        let whole = &rest[..=rest.find('}')?];
        let name = &whole[1..whole.len() - 1];
        (["work", "case", "wasmer", "azci"].contains(&name) || name.starts_with("tool:")).then_some(whole)
    })
}

/// A value of `[run] env` with its placeholders filled in. It becomes a variable and never the text of a script.
fn subst(text: &str, values: &[(String, String)]) -> String {
    let mut out = text.to_string();
    for (key, value) in values {
        out = out.replace(&format!("{{{key}}}"), value);
    }
    out
}

pub struct Shelled {
    pub code: i64,
    pub seconds: f64,
    pub timed_out: bool,
}

/// After the limit the group of a case gets `SIGTERM`, and `SIGKILL` this long after.
const SHELL_GRACE: Duration = Duration::from_secs(5);

/// `bash -c script` in `cwd`, its output appended to `log`. After `timeout_s` its whole process group is ended (`system::run_limited_how`).
pub fn shell(script: &str, cwd: &Path, env: &[(String, String)], timeout_s: u64, log: &Path) -> Result<Shelled, String> {
    let file = fs::OpenOptions::new().create(true).append(true).open(log).map_err(|e| format!("{}: {e}", log.display()))?;
    let errors = file.try_clone().map_err(|e| e.to_string())?;
    let mut command = Command::new("bash");
    command.arg("-c").arg(script).current_dir(cwd).stdin(Stdio::null()).stdout(file).stderr(errors);
    for name in crate::environment::variable_names() {
        if crate::job_run::withheld(&name) {
            command.env_remove(&name);
        }
    }
    command.env_remove("GH_TOKEN").env_remove("GITHUB_TOKEN");
    for (name, value) in env {
        command.env(name, value);
    }
    let began = Instant::now();
    let ended = crate::system::run_limited_how(&mut command, Duration::from_secs(timeout_s), SHELL_GRACE).map_err(|e| format!("starting bash: {e}"))?;
    let (code, timed_out) = match ended {
        Ended::Code(code) => (i64::from(code), false),
        Ended::Limit => (i64::from(LIMIT_EXIT), true),
        Ended::Signal(signal) => (128 + i64::from(signal), false),
        Ended::Unknown => (128, false),
    };
    Ok(Shelled { code, seconds: began.elapsed().as_secs_f64(), timed_out })
}

/// The log, from its end if it is longer than the most.
fn read_capped(path: &Path) -> String {
    let Ok(mut file) = fs::File::open(path) else { return String::new() };
    let size = file.metadata().map_or(0, |m| m.len());
    if size > MOST_LOG_BYTES && file.seek(SeekFrom::Start(size - MOST_LOG_BYTES)).is_err() {
        return String::new();
    }
    let mut bytes = Vec::new();
    let _ = file.take(MOST_LOG_BYTES).read_to_end(&mut bytes);
    String::from_utf8_lossy(&bytes).into_owned()
}

/// One case against one engine.
pub fn run_case(case: &Case, engine: &Engine, ctx: &Context) -> Outcome {
    let role = engine.role;
    let tools = match needs_met(case, engine, ctx) {
        Ok(t) => t,
        Err(why) => return Outcome::plain(&case.id, role, Word::Skip, why),
    };
    let folder = ctx.work.join("cases").join(format!("{}-{}-{}", case.id, role.name(), std::process::id()));
    if let Err(e) = fs::create_dir_all(folder.join("home")) {
        return Outcome::plain(&case.id, role, Word::Invalid, format!("{}: {e}", folder.display()));
    }
    let mut values = vec![
        ("wasmer".to_string(), engine.path.display().to_string()),
        ("work".to_string(), folder.display().to_string()),
        ("case".to_string(), case.dir.display().to_string()),
        ("azci".to_string(), ctx.azci.display().to_string()),
    ];
    let mut env = vec![
        ("WASMER_DIR".to_string(), folder.join("home").display().to_string()),
        ("AZCI_WASMER".to_string(), engine.path.display().to_string()),
        ("AZCI_WORK".to_string(), folder.display().to_string()),
        ("AZCI_CASE".to_string(), case.dir.display().to_string()),
        ("AZCI_ROLE".to_string(), role.name().to_string()),
        ("AZCI_BIN".to_string(), ctx.azci.display().to_string()),
    ];
    for (name, path) in &tools {
        env.push((tool_var(name), path.clone()));
        values.push((format!("tool:{name}"), path.clone()));
        if name == "wasixcc" {
            env.push(("PATH".to_string(), format!("{path}:{}", std::env::var("PATH").unwrap_or_default())));
        }
    }
    for (name, value) in &case.run.env {
        env.push((name.clone(), subst(value, &values)));
    }
    let log = folder.join("output.log");
    if let Err(e) = fs::write(&log, b"") {
        return Outcome::plain(&case.id, role, Word::Invalid, format!("{}: {e}", log.display()));
    }
    if let Some(setup) = &case.run.setup {
        match shell(setup, &folder, &env, case.run.timeout_s, &log) {
            Ok(s) if s.code == 0 => {
                let _ = fs::write(&log, b"");
            }
            Ok(s) => {
                let mut o = Outcome::plain(&case.id, role, Word::Fail, format!("the setup exited {}", s.code));
                o.tail = read_capped(&log).lines().rev().take(TAIL_LINES).map(|line| cut(line, MOST_LINE)).collect::<Vec<_>>().into_iter().rev().collect();
                o.folder = Some(folder);
                return o;
            }
            Err(e) => return Outcome::plain(&case.id, role, Word::Invalid, e),
        }
    }
    let ran = match shell(&case.run.command, &folder, &env, case.run.timeout_s, &log) {
        Ok(r) => r,
        Err(e) => return Outcome::plain(&case.id, role, Word::Invalid, e),
    };
    let out = read_capped(&log);
    if ran.code == 0 && !ran.timed_out {
        if let Some(reason) = skip_line(&out) {
            let _ = fs::remove_dir_all(&folder);
            return Outcome::plain(&case.id, role, Word::Skip, reason);
        }
    }
    let mut checked = evaluate(case, &out, ran.code, ran.seconds, &folder, role, &ctx.baseline);
    if ran.timed_out {
        checked.bad.insert(0, format!("killed after {} s", case.run.timeout_s));
    }
    let passed = checked.bad.is_empty();
    let (word, comment) = verdict(case, role, passed);
    let mut outcome = Outcome {
        id: case.id.clone(),
        role,
        word,
        seconds: ran.seconds,
        detail: if passed { "passes".to_string() } else { checked.bad.join("; ") },
        comment,
        measures: checked.measures,
        hash: checked.hash,
        tail: Vec::new(),
        folder: None,
    };
    if !passed {
        outcome.tail = out.lines().rev().take(TAIL_LINES).map(|line| cut(line, MOST_LINE)).collect::<Vec<_>>().into_iter().rev().collect();
    }
    if passed && !ctx.keep {
        let _ = fs::remove_dir_all(&folder);
    } else {
        outcome.folder = Some(folder);
    }
    outcome
}

// ---------------------------------------------------------------------------------------------------------------
// the matrix

#[derive(Clone, Debug)]
pub struct Row {
    pub case: Option<Case>,
    pub id: String,
    pub outcomes: Vec<Outcome>,
}

/// Every case of the list against every engine. A case that cannot be read is a row of its own, `INVALID`.
pub fn run_all(dir: &Path, ids: &[String], engines: &[Engine], ctx: &Context) -> Vec<Row> {
    let mut rows = Vec::new();
    for id in ids {
        match load_case(dir, id) {
            Ok(case) => {
                let outcomes = engines.iter().map(|e| run_case(&case, e, ctx)).collect();
                rows.push(Row { id: id.clone(), case: Some(case), outcomes });
            }
            Err(e) => {
                let outcomes = engines.iter().map(|e2| Outcome::plain(id, e2.role, Word::Invalid, e.clone())).collect();
                rows.push(Row { id: id.clone(), case: None, outcomes });
            }
        }
    }
    rows
}

pub fn counts(rows: &[Row]) -> BTreeMap<&'static str, usize> {
    let mut found = BTreeMap::new();
    for row in rows {
        for o in &row.outcomes {
            *found.entry(o.word.name()).or_insert(0) += 1;
        }
    }
    found
}

/// Whether no case was checked: there was none, or each one is a `SKIP`, because this machine lacks what it needs or because its script said so.
fn none_checked(rows: &[Row]) -> bool {
    rows.iter().flat_map(|r| r.outcomes.iter()).all(|o| o.word == Word::Skip)
}

/// 2 when a case cannot be read. 1 when a case fails the run, and when no case was checked: such a run has looked at no engine. Else 0.
pub fn exit_code(rows: &[Row], strict: bool) -> u8 {
    let all = || rows.iter().flat_map(|r| r.outcomes.iter());
    if all().any(|o| o.word == Word::Invalid) {
        return 2;
    }
    u8::from(none_checked(rows) || all().any(|o| o.word.fails(strict)))
}

pub fn matrix_text(rows: &[Row], engines: &[Engine]) -> String {
    let width = rows.iter().map(|r| r.id.len()).max().unwrap_or(4).max(4);
    let mut out = String::new();
    out.push_str(&format!("{:<width$}  {:<7}", "case", "kind"));
    for e in engines {
        out.push_str(&format!("  {:<12}", e.role.name()));
    }
    out.push('\n');
    for row in rows {
        let kind = row.case.as_ref().map_or("?", |c| c.kind.as_str());
        out.push_str(&format!("{:<width$}  {:<7}", row.id, kind));
        for o in &row.outcomes {
            out.push_str(&format!("  {:<12}", o.word.name()));
        }
        out.push('\n');
    }
    let counted: Vec<String> = counts(rows).iter().map(|(w, n)| format!("{n} {w}")).collect();
    out.push_str(&format!("\n{}\n", if counted.is_empty() { "no cases".to_string() } else { counted.join(", ") }));
    if none_checked(rows) {
        out.push_str("no case was checked, so this run says nothing about the engine: exit 1\n");
    }
    out
}

/// What each verdict that is not plain `ok` says: the reason, the comment, and the end of the output of a case that failed.
pub fn detail_text(rows: &[Row]) -> String {
    let mut out = String::new();
    for row in rows {
        for o in &row.outcomes {
            if o.word == Word::Ok {
                continue;
            }
            out.push_str(&format!("{} | {} | {} | {:.1} s | {}", o.id, o.role.name(), o.word.name(), o.seconds, o.detail));
            if !o.comment.is_empty() {
                out.push_str(&format!(" | {}", o.comment));
            }
            out.push('\n');
            let failed = matches!(o.word, Word::Regression | Word::Fail | Word::Invalid | Word::KnownGap);
            if failed && !o.tail.is_empty() {
                out.push_str("  --- the end of its output\n");
                for line in &o.tail {
                    out.push_str(&format!("  {line}\n"));
                }
            }
            if let Some(f) = &o.folder {
                out.push_str(&format!("  folder: {}\n", f.display()));
            }
        }
    }
    out
}

pub fn rows_json(rows: &[Row], engines: &[Engine], strict: bool) -> Value {
    json!({
        "format": 1,
        "engines": engines.iter().map(|e| json!({ "role": e.role.name(), "path": e.path.display().to_string() })).collect::<Vec<_>>(),
        "results": rows.iter().flat_map(|r| r.outcomes.iter().map(Outcome::json)).collect::<Vec<_>>(),
        "counts": counts(rows),
        "exit": exit_code(rows, strict),
    })
}

// ---------------------------------------------------------------------------------------------------------------
// the tool smokes against the baseline

/// What moved of a tool smoke against its entry of the baseline. Empty: nothing moved.
pub fn moved(entry: Option<&Entry>, hash: Option<&str>, seconds: f64) -> Vec<String> {
    let Some(e) = entry else { return vec!["no baseline yet".to_string()] };
    let mut lines = Vec::new();
    match (&e.hash, hash) {
        (Some(want), Some(h)) if want != h => lines.push(format!("output hash moved: {} -> {}", id12(want), id12(h))),
        (Some(want), None) => lines.push(format!("output hash gone: the baseline has {}", id12(want))),
        (None, Some(h)) => lines.push(format!("output hash {} is not in the baseline", id12(h))),
        _ => {}
    }
    if let Some(s) = e.seconds {
        if s > 0.0 && (seconds - s).abs() >= TIME_SLACK_S {
            let ratio = seconds / s;
            if seconds > s * (1.0 + e.tolerance) + TIME_SLACK_S {
                lines.push(format!("{seconds:.1} s against {s:.1} s: x{ratio:.2}, over the tolerance {}", e.tolerance));
            } else if !(0.67..=1.5).contains(&ratio) {
                lines.push(format!("{seconds:.1} s against {s:.1} s: x{ratio:.2}, inside the tolerance {}", e.tolerance));
            }
        }
    }
    lines
}

/// The entries of the baseline that have no case, and the tool cases that have no entry.
pub fn baseline_gaps(baseline: &Baseline, cases: &[Case]) -> Vec<String> {
    let mut lines = Vec::new();
    for id in baseline.cases.keys() {
        if !cases.iter().any(|c| &c.id == id) {
            lines.push(format!("baseline.toml has an entry for {id}, and there is no such case"));
        }
    }
    for c in cases.iter().filter(|c| c.kind == "tool") {
        if !baseline.cases.contains_key(&c.id) {
            lines.push(format!("{} has no entry in baseline.toml: azci regress baseline --update --yes --case {}", c.id, c.id));
        }
    }
    lines
}

pub fn tools_text(rows: &[Row], baseline: &Baseline) -> String {
    let mut out = String::new();
    let mut any = false;
    for row in rows {
        for o in &row.outcomes {
            if matches!(o.word, Word::Skip | Word::Invalid) {
                continue;
            }
            let lines = moved(baseline.cases.get(&row.id), o.hash.as_deref(), o.seconds);
            if !lines.is_empty() {
                any = true;
                out.push_str(&format!("{} moved: {}\n", row.id, lines.join("; ")));
            }
        }
    }
    if !any {
        out.push_str("nothing moved against the baseline\n");
    }
    out
}

/// The baseline after the passing runs of `rows` (our build) are written into it: what changed, and the new baseline.
pub fn updated(old: &Baseline, rows: &[Row], machine: &str, day: &str) -> (Baseline, Vec<String>) {
    let mut new = old.clone();
    let mut said = Vec::new();
    for row in rows {
        let Some(o) = row.outcomes.first() else { continue };
        if o.word != Word::Ok {
            said.push(format!("{}: not recorded, the case is {} ({})", row.id, o.word.name(), o.detail));
            continue;
        }
        let was = old.cases.get(&row.id);
        let entry = Entry {
            hash: o.hash.clone(),
            seconds: Some((o.seconds * 10.0).round() / 10.0),
            tolerance: was.map_or(1.0, |e| e.tolerance),
            machine: Some(machine.to_string()),
            recorded: Some(day.to_string()),
        };
        let lines = moved(was, entry.hash.as_deref(), entry.seconds.unwrap_or(0.0));
        said.push(match was {
            None => format!("{}: new entry, {} s", row.id, entry.seconds.unwrap_or(0.0)),
            Some(_) if lines.is_empty() => format!("{}: the entry is renewed, nothing moved", row.id),
            Some(_) => format!("{}: {}", row.id, lines.join("; ")),
        });
        new.cases.insert(row.id.clone(), entry);
    }
    (new, said)
}

// ---------------------------------------------------------------------------------------------------------------
// the command

struct Options {
    engines: Vec<(Role, Option<String>)>,
    cases: Vec<String>,
    dir: Option<PathBuf>,
    work: Option<PathBuf>,
    strict: bool,
    json: bool,
    keep: bool,
    update: bool,
    yes: bool,
}

fn parse_options(args: &[String]) -> Result<Options, String> {
    let mut o = Options {
        engines: vec![(Role::Patched, None), (Role::Stock, None), (Role::Candidate, None)],
        cases: Vec::new(),
        dir: None,
        work: None,
        strict: false,
        json: false,
        keep: false,
        update: false,
        yes: false,
    };
    let mut it = crate::args::Cursor::new(args);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--engine" => o.engines[0].1 = Some(it.value(arg)?),
            "--stock" => o.engines[1].1 = Some(it.value(arg)?),
            "--candidate" => o.engines[2].1 = Some(it.value(arg)?),
            "--case" => o.cases.push(it.value(arg)?),
            "--dir" => o.dir = Some(PathBuf::from(it.value(arg)?)),
            "--work" => o.work = Some(PathBuf::from(it.value(arg)?)),
            "--strict" => o.strict = true,
            "--json" => o.json = true,
            "--keep" => o.keep = true,
            "--update" => o.update = true,
            "--yes" => o.yes = true,
            other => return Err(format!("{other}: not an option here\n{USAGE}")),
        }
    }
    Ok(o)
}

/// The folder of the cases, and who chose it.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Cases {
    /// `--dir` or `AZCI_REGRESS_DIR` names it.
    Named(PathBuf),
    /// It stands in the folder where azci was started: `./regress`, or `./libs/azci/regress` of a checkout of azul.
    Here(PathBuf),
}

impl Cases {
    fn find(given: Option<&Path>, variable: Option<std::ffi::OsString>, here: &Path) -> Result<Cases, String> {
        if let Some(named) = given.map(Path::to_path_buf).or_else(|| variable.filter(|v| !v.is_empty()).map(PathBuf::from)) {
            return Ok(Cases::Named(named));
        }
        ["regress", "libs/azci/regress"]
            .map(|name| here.join(name))
            .into_iter()
            .find(|folder| folder.join("cases").is_dir())
            .map(Cases::Here)
            .ok_or_else(|| "no folder of cases: --dir or AZCI_REGRESS_DIR names it".to_string())
    }

    fn to_read(&self) -> &Path {
        match self {
            Cases::Named(folder) | Cases::Here(folder) => folder,
        }
    }

    /// The folder whose scripts may start. A case is a script that runs as the person, outside of a box. A checkout of somebody else can bring a folder
    /// `regress` too, so azci lists the scripts of a folder that nobody named, and the person names it to start them.
    fn to_start(&self) -> Result<&Path, String> {
        let folder = match self {
            Cases::Named(folder) => return Ok(folder),
            Cases::Here(folder) => folder,
        };
        let ids = list_ids(folder)?;
        let mut text = format!("{} holds {} scripts that would run as you, outside of a box:", folder.display(), ids.len());
        for id in ids.iter().take(MOST_SHOWN) {
            let script = load_case(folder, id).map_or_else(|why| why, |case| case.run.setup.into_iter().chain([case.run.command]).collect::<Vec<_>>().join("; "));
            text.push_str(&format!("\n  {}: {}", cut(&one_line(id, usize::MAX), MOST_LINE), cut(&one_line(&script, usize::MAX), MOST_LINE)));
        }
        if ids.len() > MOST_SHOWN {
            text.push_str(&format!("\n  and {} more", ids.len() - MOST_SHOWN));
        }
        text.push_str(&format!("\nNone was started. To run them, name the folder: --dir {}", folder.display()));
        Err(text)
    }
}

fn engines_of(o: &Options, only_patched: bool) -> Result<Vec<Engine>, String> {
    let mut engines = Vec::new();
    for (role, given) in &o.engines {
        if only_patched && *role != Role::Patched {
            if given.is_some() {
                return Err(format!("--{} is for `regress run`", role.name()));
            }
            continue;
        }
        let named = given
            .clone()
            .or_else(|| std::env::var(role.env()).ok().filter(|v| !v.is_empty()))
            .or_else(|| if *role == Role::Patched { std::env::var("AZCI_WASMER").ok().filter(|v| !v.is_empty()) } else { None });
        match named {
            Some(path) => {
                let path = std::path::absolute(&path).map_err(|e| format!("{path}: {e}"))?;
                if !path.is_file() {
                    return Err(format!("the engine {}: no such file", path.display()));
                }
                engines.push(Engine { role: *role, path });
            }
            None if *role == Role::Patched => {
                return Err(format!("no engine: --engine FILE, or {} or AZCI_WASMER names a Wasmer", role.env()));
            }
            None => {}
        }
    }
    Ok(engines)
}

fn chosen(dir: &Path, wanted: &[String]) -> Result<Vec<String>, String> {
    let all = list_ids(dir)?;
    if wanted.is_empty() {
        return Ok(all);
    }
    for w in wanted {
        if !all.contains(w) {
            return Err(format!("no case {w} in {}", dir.join("cases").display()));
        }
    }
    let mut ids: Vec<String> = Vec::new();
    for w in wanted {
        if !ids.contains(w) {
            ids.push(w.clone());
        }
    }
    Ok(ids)
}

fn context<'a>(store: &'a Store, o: &Options, dir: &Path) -> Result<Context<'a>, String> {
    let work = match (&o.work, std::env::var_os("AZCI_WORK").filter(|v| !v.is_empty())) {
        (Some(w), _) => w.clone(),
        (None, Some(w)) => PathBuf::from(w),
        (None, None) => PathBuf::from("target").join("azci-regress"),
    };
    let work = std::path::absolute(&work).map_err(|e| format!("{}: {e}", work.display()))?;
    fs::create_dir_all(work.join("cases")).map_err(|e| format!("{}: {e}", work.display()))?;
    let azci = std::env::current_exe().map_err(|e| format!("the path of this program: {e}"))?;
    let baseline = Baseline::load(&dir.join("baseline.toml"))?;
    Ok(Context { store, work, azci, keep: o.keep, baseline })
}

fn machine() -> String {
    let cpus = std::thread::available_parallelism().map_or(1, |n| n.get());
    format!("{}, {cpus} cpus, {}", arch_name(), os_name())
}

fn list(dir: &Path) -> Result<u8, String> {
    let ids = list_ids(dir)?;
    let mut bad = 0;
    for id in &ids {
        match load_case(dir, id) {
            Ok(c) => say(&format!(
                "{:<40} {:<7} {:<5} {}  [guards: {}]{}",
                c.id,
                c.kind,
                c.owner,
                c.title,
                c.guards.join(", "),
                c.known_gap.as_ref().map_or(String::new(), |g| format!("  [known gap: {g}]"))
            )),
            Err(e) => {
                bad += 1;
                say(&format!("{id}: INVALID {e}"));
            }
        }
    }
    say(&format!("{} cases, {bad} that cannot be read", ids.len()));
    Ok(if bad > 0 { 2 } else { 0 })
}

/// `azci regress run|tools|baseline|list ...`
pub fn command(store: &Store, args: &[String]) -> Result<u8, String> {
    let Some((which, rest)) = args.split_first() else { return Err(USAGE.to_string()) };
    let o = parse_options(rest)?;
    let cases = Cases::find(o.dir.as_deref(), std::env::var_os("AZCI_REGRESS_DIR"), Path::new(""))?;
    match which.as_str() {
        "list" => list(cases.to_read()),
        "run" => {
            let dir = cases.to_start()?;
            let engines = engines_of(&o, false)?;
            let ids = chosen(dir, &o.cases)?;
            if ids.is_empty() {
                return Err(format!("no cases in {}", dir.join("cases").display()));
            }
            let ctx = context(store, &o, dir)?;
            let rows = run_all(dir, &ids, &engines, &ctx);
            if o.json {
                say(&serde_json::to_string_pretty(&rows_json(&rows, &engines, o.strict)).map_err(|e| e.to_string())?);
            } else {
                for e in &engines {
                    say(&format!("{}: {}", e.role.name(), e.path.display()));
                }
                say("");
                say(matrix_text(&rows, &engines).trim_end());
                let details = detail_text(&rows);
                if !details.is_empty() {
                    say("");
                    say(details.trim_end());
                }
            }
            Ok(exit_code(&rows, o.strict))
        }
        "tools" => {
            let dir = cases.to_start()?;
            let engines = engines_of(&o, true)?;
            let ids = if o.cases.is_empty() {
                let mut tool_ids = Vec::new();
                for id in list_ids(dir)? {
                    if load_case(dir, &id).map_or(true, |c| c.kind == "tool") {
                        tool_ids.push(id);
                    }
                }
                tool_ids
            } else {
                chosen(dir, &o.cases)?
            };
            if ids.is_empty() {
                return Err(format!("no case of kind tool in {}", dir.join("cases").display()));
            }
            let ctx = context(store, &o, dir)?;
            let rows = run_all(dir, &ids, &engines, &ctx);
            let cases: Vec<Case> = rows.iter().filter_map(|r| r.case.clone()).collect();
            let mut gaps = baseline_gaps(&ctx.baseline, &cases);
            if !o.cases.is_empty() {
                gaps.retain(|g| o.cases.iter().any(|c| g.contains(c.as_str())));
            }
            if o.json {
                let mut v = rows_json(&rows, &engines, o.strict);
                v["moved"] = json!(rows
                    .iter()
                    .flat_map(|r| r.outcomes.iter().map(|out| json!({ "case": r.id, "moved": moved(ctx.baseline.cases.get(&r.id), out.hash.as_deref(), out.seconds) })))
                    .collect::<Vec<_>>());
                v["gaps"] = json!(gaps);
                say(&serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?);
            } else {
                say(&format!("{}: {}", engines[0].role.name(), engines[0].path.display()));
                say("");
                say(matrix_text(&rows, &engines).trim_end());
                say("");
                say(tools_text(&rows, &ctx.baseline).trim_end());
                for g in &gaps {
                    say(g);
                }
                let details = detail_text(&rows);
                if !details.is_empty() {
                    say("");
                    say(details.trim_end());
                }
            }
            Ok(exit_code(&rows, o.strict))
        }
        "baseline" => {
            if !o.update {
                return Err(format!("baseline: only --update is known\n{USAGE}"));
            }
            if !o.yes {
                return Err("baseline --update changes baseline.toml, the reference of every later run: add --yes to say so. Nothing was run.".to_string());
            }
            let dir = cases.to_start()?;
            let engines = engines_of(&o, true)?;
            let ctx = context(store, &o, dir)?;
            let ids = if o.cases.is_empty() {
                let mut ids = Vec::new();
                for id in list_ids(dir)? {
                    let tool = load_case(dir, &id).map_or(false, |c| c.kind == "tool");
                    if tool || ctx.baseline.cases.contains_key(&id) {
                        ids.push(id);
                    }
                }
                ids
            } else {
                chosen(dir, &o.cases)?
            };
            // the new reference is what the case does now: the old one is not held against it
            let fresh = Context { store, work: ctx.work.clone(), azci: ctx.azci.clone(), keep: ctx.keep, baseline: Baseline::default() };
            let rows = run_all(dir, &ids, &engines, &fresh);
            let (new, said) = updated(&ctx.baseline, &rows, &machine(), &today());
            for line in &said {
                say(line);
            }
            if new != ctx.baseline {
                let path = dir.join("baseline.toml");
                crate::step_place::write_own(&path, &new.text())?;
                say(&format!("written: {}", path.display()));
            } else {
                say("baseline.toml is as it was");
            }
            let failed = rows.iter().any(|r| r.outcomes.iter().any(|x| x.word != Word::Ok));
            Ok(u8::from(failed || none_checked(&rows)))
        }
        _ => Err(USAGE.to_string()),
    }
}

#[cfg(test)]
#[path = "regress_test.rs"]
mod tests;
