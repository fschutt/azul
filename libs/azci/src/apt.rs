//! What a job in WASM gets for a Debian package that its script installs.
//!
//! The programs of a package come from the tool store. Its files (fonts, headers, libraries) are not put into a job yet. A row of
//! `apt-packages.toml` ([`Table`]) says which programs count, that every job has the package, or why no job in WASM can have it. For a package
//! without a row the list of its files decides, when the lists of Ubuntu were read (`apt_index.rs`). A package that a job cannot have is an
//! error with its name and the reason: the check of a workflow names all of them before a job starts.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};

use crate::{
    apt_index::{DeepSummary, Looked, Role},
    catalogue::Catalogue,
    check::{self, Verdict},
};

/// The table is small; a larger file is not a table.
const LARGEST_TABLE: usize = 1 << 20;
/// A package that stands for others is followed this deep.
const DEEPEST_PART: usize = 4;

// ---------------------------------------------------------------------------------------------------------------
// the table

/// A program that a package brings, and its name in the tool store.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Named {
    here: String,
    store: String,
}

/// What a row says of its packages.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Stands {
    /// The programs that count, and the packages that come with it: one name of each list.
    For { programs: Vec<Named>, parts: Vec<Vec<String>> },
    /// Its files count, whatever programs lie beside them.
    Files,
    /// Every job has it: why.
    Here(String),
    /// No job in WASM can have it: why.
    Refused(String),
}

#[derive(Clone, Debug)]
struct Row {
    names: Vec<String>,
    stands: Stands,
    /// What a job does not get of the package.
    without: Vec<String>,
}

/// `apt-packages.toml`.
#[derive(Clone, Debug, Default)]
pub struct Table {
    rows: Vec<Row>,
    /// Names of packages that hold files and no program that counts, for a package that nobody looked into.
    files: Vec<String>,
}

static BUILTIN: &str = include_str!("../apt-packages.toml");

/// Whether `pattern`, where `*` stands for any text, is the name.
fn is_like(pattern: &str, name: &str) -> bool {
    let Some((start, rest)) = pattern.split_once('*') else { return pattern == name };
    let Some(mut left) = name.strip_prefix(start) else { return false };
    let mut parts: Vec<&str> = rest.split('*').collect();
    let end = parts.pop().unwrap_or("");
    for part in parts {
        let Some(at) = left.find(part) else { return false };
        left = &left[at + part.len()..];
    }
    left.ends_with(end)
}

fn words(value: &toml::Value, what: &str) -> Result<Vec<String>, String> {
    let list = value.as_array().ok_or_else(|| format!("{what} is not a list"))?;
    let texts: Vec<String> = list.iter().filter_map(|word| word.as_str()).filter(|word| !word.is_empty()).map(str::to_string).collect();
    if texts.is_empty() || texts.len() != list.len() {
        return Err(format!("{what} is not a list of names"));
    }
    Ok(texts)
}

fn sentence(value: &toml::Value, what: &str) -> Result<String, String> {
    value.as_str().filter(|text| !text.trim().is_empty()).map(str::to_string).ok_or_else(|| format!("{what} is not a sentence"))
}

/// One `[[package]]`.
fn row_of(table: &toml::Table) -> Result<Row, String> {
    static KEYS: [&str; 8] = ["match", "programs", "alias", "without", "parts", "files", "here", "refused"];
    if let Some(key) = table.keys().find(|key| !KEYS.contains(&key.as_str())) {
        return Err(format!("{key} is not a key of a package"));
    }
    let list = |key: &str| table.get(key).map_or(Ok(Vec::new()), |value| words(value, key));
    let names = list("match")?;
    if names.is_empty() {
        return Err("it has no match".to_string());
    }
    let mut stands: Vec<Stands> = Vec::new();
    if table.contains_key("programs") || table.contains_key("parts") {
        let empty = toml::Table::new();
        let alias = match table.get("alias") {
            None => &empty,
            Some(value) => value.as_table().ok_or("alias is not a table")?,
        };
        let mut programs = Vec::new();
        for here in list("programs")? {
            let store = alias.get(&here).map_or(Ok(here.clone()), |value| sentence(value, "alias"))?;
            programs.push(Named { here, store });
        }
        if let Some(name) = alias.keys().find(|name| programs.iter().all(|program| program.here != **name)) {
            return Err(format!("alias names {name}, which is not one of its programs"));
        }
        let parts = list("parts")?.iter().map(|part| part.split('|').map(str::to_string).collect()).collect();
        stands.push(Stands::For { programs, parts });
    } else if table.contains_key("alias") {
        return Err("alias without programs".to_string());
    }
    match table.get("files") {
        None => {}
        Some(toml::Value::Boolean(true)) => stands.push(Stands::Files),
        Some(_) => return Err("files is true, or it is left out".to_string()),
    }
    for (key, make) in [("here", Stands::Here as fn(String) -> Stands), ("refused", Stands::Refused)] {
        if let Some(value) = table.get(key) {
            stands.push(make(sentence(value, key)?));
        }
    }
    let without = list("without")?;
    match <[Stands; 1]>::try_from(stands) {
        Ok([stands]) => Ok(Row { names, stands, without }),
        Err(all) => Err(format!("it says {} things of its packages; one of programs or parts, files, here, refused is asked", all.len())),
    }
}

impl Table {
    /// The table that comes with the program.
    pub fn builtin() -> Table {
        Table::parse(BUILTIN, "apt-packages.toml").unwrap_or_default()
    }

    /// The file says of itself how it is written.
    pub fn parse(text: &str, label: &str) -> Result<Table, String> {
        if text.len() > LARGEST_TABLE {
            return Err(format!("{label}: larger than {} MiB", LARGEST_TABLE >> 20));
        }
        let table: toml::Table = text.parse().map_err(|e| format!("{label}: {e}"))?;
        if let Some(key) = table.keys().find(|key| !matches!(key.as_str(), "package" | "names")) {
            return Err(format!("{label}: {key} is not a table of this file"));
        }
        let list = table.get("package").and_then(toml::Value::as_array).ok_or_else(|| format!("{label}: there is no [[package]]"))?;
        let (mut rows, mut seen): (Vec<Row>, BTreeSet<String>) = (Vec::new(), BTreeSet::new());
        for (at, item) in list.iter().enumerate() {
            let named = |why: String| {
                let name = item.get("match").and_then(|names| names.get(0)).and_then(toml::Value::as_str).unwrap_or("no name");
                format!("{label}: package {} ({name}): {why}", at + 1)
            };
            let row = row_of(item.as_table().ok_or_else(|| named("it is not a table".to_string()))?).map_err(named)?;
            if let Some(name) = row.names.iter().find(|name| !seen.insert((*name).clone())) {
                return Err(named(format!("{name} has a row already")));
            }
            rows.push(row);
        }
        let files = match table.get("names") {
            None => Vec::new(),
            Some(names) => match names.as_table().map(|names| (names.len(), names.get("files"))) {
                Some((1, Some(files))) => words(files, "names.files").map_err(|why| format!("{label}: {why}"))?,
                _ => return Err(format!("{label}: names has one key, files")),
            },
        };
        Ok(Table { rows, files })
    }

    /// The first row that fits.
    fn row(&self, package: &str) -> Option<&Row> {
        self.rows.iter().find(|row| row.names.iter().any(|name| is_like(name, package)))
    }

    /// Whether its row gives the package from the tool store, or says that every job has it.
    pub fn is_of_the_store(&self, package: &str) -> bool {
        match self.row(package).map(|row| &row.stands) {
            Some(Stands::For { programs, .. }) => !programs.is_empty(),
            Some(Stands::Here(_)) => true,
            Some(Stands::Files | Stands::Refused(_)) | None => false,
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the answer for one package

/// A program, and the tool of the store that it comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct From {
    pub program: String,
    pub tool: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Got {
    /// Every job has it: why.
    Here(String),
    /// Its programs, the packages that it stands for, and what is left out of it.
    Given { programs: Vec<From>, parts: Vec<String>, without: Vec<String> },
}

/// Why a job in WASM cannot have a package.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Why {
    /// The tool store has no build of these programs.
    Programs(Vec<String>),
    /// The job asks for a version by its name, and the tool of the store has another one.
    Version { asked: String, tool: String, has: String },
    /// Fonts, headers, libraries: nothing puts the files of a package into a job yet.
    Files,
    /// The table says why.
    Refused(String),
    /// A word of the command that is no package of the image.
    Word(String),
    /// The lists of Ubuntu have no package of this name.
    NoPackage,
    /// It stands for others, and this one is not to be had.
    Part { name: String, why: Box<Why> },
}

impl Why {
    /// Whether a native node is what helps: the store will not have this as a program.
    pub fn needs_a_machine(&self) -> bool {
        match self {
            Why::Files | Why::Refused(_) => true,
            Why::Programs(_) | Why::Version { .. } | Why::Word(_) | Why::NoPackage => false,
            Why::Part { why, .. } => why.needs_a_machine(),
        }
    }

    pub fn says(&self) -> String {
        match self {
            Why::Programs(names) => format!("the tool store has no {}", names.join(", no ")),
            Why::Version { asked, tool, has } => format!("the job asks for the version {asked}, and {tool} of the tool store is {has}"),
            Why::Files => "it brings files such as fonts, headers or libraries, and azci does not put these into a job yet".to_string(),
            Why::Refused(why) | Why::Word(why) => why.clone(),
            Why::NoPackage => "Ubuntu has no package of this name".to_string(),
            Why::Part { name, why } => format!("it needs {name}: {}", why.says()),
        }
    }

    /// What a person can do about it. `names`: the packages.
    pub fn fix(&self, names: &str) -> String {
        match self {
            Why::Files | Why::Refused(_) => format!("run the job on a native node that has {names}"),
            Why::Programs(programs) => format!("add a WASM build of {} to the store, or leave {names} out", programs.join(", ")),
            Why::Version { has, .. } => format!("ask for no version, or for {has}"),
            Why::Word(_) => "name packages of the image, without this word".to_string(),
            Why::NoPackage => "correct the name".to_string(),
            Why::Part { why, .. } => why.fix(names),
        }
    }
}

/// What a job in WASM gets for one word of an `apt-get install`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    Got(Got),
    Missing(Why),
    /// It has no row, and the lists of Ubuntu were not read.
    NotLooked,
    /// The script makes up the name when it runs.
    MadeUp,
}

impl Answer {
    pub fn name(&self) -> &'static str {
        match self {
            Answer::Got(_) => "got",
            Answer::Missing(_) => "missing",
            Answer::NotLooked => "not looked at",
            Answer::MadeUp => "made up",
        }
    }

    pub fn says(&self) -> String {
        match self {
            Answer::Got(Got::Here(why)) => why.clone(),
            Answer::Got(Got::Given { programs, parts, without }) => {
                let from: Vec<String> = programs.iter().map(|from| if from.program == from.tool { from.program.clone() } else { format!("{} of {}", from.program, from.tool) }).collect();
                let mut said = Vec::new();
                if !from.is_empty() {
                    said.push(format!("from the tool store: {}", from.join(", ")));
                }
                if !parts.is_empty() {
                    said.push(format!("it stands for {}", parts.join(", ")));
                }
                if !without.is_empty() {
                    said.push(format!("without {}", without.join(", ")));
                }
                said.join("; ")
            }
            Answer::Missing(why) => why.says(),
            Answer::NotLooked => NOT_LOOKED.to_string(),
            Answer::MadeUp => "the script makes up the name when it runs".to_string(),
        }
    }
}

static NOT_LOOKED: &str = "it has no row in apt-packages.toml, and the lists of Ubuntu were not read, so nobody knows what it holds";

/// Whether a version that a command names (`8.5.0-2ubuntu10`, `1:2.34*`) is the one that the store has (`8.5.0`).
fn is_version(asked: &str, has: &str) -> bool {
    let upstream = asked.split_once(':').map_or(asked, |(_, rest)| rest);
    let upstream = upstream.rsplit_once('-').map_or(upstream, |(version, _)| version);
    match upstream.split_once('*') {
        Some((start, _)) => !start.is_empty() && format!("{has}.").starts_with(start),
        None => upstream.split(['+', '~']).next() == Some(has),
    }
}

/// Answers for the packages of a job, from the table, the tool store and, when they were read, the lists of Ubuntu.
pub struct Resolver<'a> {
    table: &'a Table,
    catalogue: &'a Catalogue,
    /// What the lists say of each package that a job names; empty when they were not read.
    looked: BTreeMap<&'a str, &'a Looked>,
}

impl<'a> Resolver<'a> {
    pub fn new(table: &'a Table, catalogue: &'a Catalogue, lists: Option<&'a DeepSummary>) -> Resolver<'a> {
        let looked = lists.iter().flat_map(|lists| &lists.packages).map(|package| (package.name.as_str(), package)).collect();
        Resolver { table, catalogue, looked }
    }

    pub fn answer(&self, asked: &PackageUse) -> Answer {
        match &asked.word {
            Word::Name(version) => self.look(&asked.package, version.as_deref()),
            Word::MadeUp => Answer::MadeUp,
            Word::Refused(why) => Answer::Missing(Why::Word(why.clone())),
        }
    }

    /// `version`: the one behind the `=` of the command.
    pub fn look(&self, package: &str, version: Option<&str>) -> Answer {
        let answer = self.at(package, 0);
        let Some(asked) = version else { return answer };
        let first = match &answer {
            Answer::Got(Got::Given { programs, .. }) => programs.first(),
            Answer::Got(Got::Here(_)) | Answer::Missing(_) | Answer::NotLooked | Answer::MadeUp => None,
        };
        let Some(tool) = first.and_then(|from| self.catalogue.get(&from.tool)) else { return answer };
        if is_version(asked, &tool.version) {
            return answer;
        }
        Answer::Missing(Why::Version { asked: asked.to_string(), tool: tool.name.clone(), has: tool.version.clone() })
    }

    fn at(&self, package: &str, depth: usize) -> Answer {
        if let Some(row) = self.table.row(package) {
            return match &row.stands {
                Stands::Here(why) => Answer::Got(Got::Here(why.clone())),
                Stands::Refused(why) => Answer::Missing(Why::Refused(why.clone())),
                Stands::Files => Answer::Missing(Why::Files),
                Stands::For { programs, parts } => {
                    let end = package.rsplit('-').next().unwrap_or(package);
                    let programs: Vec<Named> = programs.iter().map(|one| Named { here: one.here.replace('@', end), store: one.store.replace('@', end) }).collect();
                    self.given(&programs, parts, &row.without, depth)
                }
            };
        }
        let Some(looked) = self.looked.get(package) else {
            let holds_files = self.table.files.iter().any(|name| is_like(name, package));
            return if holds_files { Answer::Missing(Why::Files) } else { Answer::NotLooked };
        };
        match looked.role {
            Role::Store | Role::Partial | Role::Native => {
                let programs: Vec<Named> = looked.files.programs.iter().map(|name| Named { here: name.clone(), store: name.clone() }).collect();
                self.given(&programs, &[], &[], depth)
            }
            Role::Data | Role::LinkOnly | Role::Library => Answer::Missing(Why::Files),
            Role::Meta => {
                let parts: Vec<Vec<String>> = looked.leaves.iter().map(|leaf| vec![leaf.clone()]).collect();
                self.given(&[], &parts, &[], depth)
            }
            Role::Unknown => Answer::Missing(Why::NoPackage),
        }
    }

    /// All of `programs`, and one name of each of the `parts`.
    fn given(&self, programs: &[Named], parts: &[Vec<String>], without: &[String], depth: usize) -> Answer {
        let (mut from, mut lacks) = (Vec::new(), Vec::new());
        for program in programs {
            let is_there = check::program_check(self.catalogue, &program.store).0 <= Verdict::Patched;
            match self.catalogue.tool_of(&program.store).filter(|_| is_there) {
                Some(tool) => from.push(From { program: program.here.clone(), tool: tool.name.clone() }),
                None => lacks.push(program.here.clone()),
            }
        }
        if !lacks.is_empty() {
            return Answer::Missing(Why::Programs(lacks));
        }
        let (mut stands_for, mut open) = (Vec::new(), None);
        for names in parts {
            let answers = names.iter().map(|name| (name, if depth < DEEPEST_PART { self.at(name, depth + 1) } else { Answer::NotLooked }));
            // the first one that the release has
            let Some((name, answer)) = answers.min_by_key(|(_, answer)| matches!(answer, Answer::Missing(Why::NoPackage))) else { continue };
            match answer {
                Answer::Got(_) => stands_for.push(name.clone()),
                Answer::Missing(why) => return Answer::Missing(Why::Part { name: name.clone(), why: Box::new(why) }),
                Answer::NotLooked | Answer::MadeUp => open = Some(Answer::NotLooked),
            }
        }
        open.unwrap_or_else(|| Answer::Got(Got::Given { programs: from, parts: stands_for, without: without.to_vec() }))
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the packages of a workflow

/// How a step names a package.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Word {
    /// By its name, and by the version behind the `=` when there is one.
    Name(Option<String>),
    /// The script makes it up when it runs.
    MadeUp,
    /// It is a flag, or no package of the image: why.
    Refused(String),
}

/// One word of an `apt-get install` of one step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackageUse {
    /// The key of the job in the file.
    pub job: String,
    /// The id of the job after its matrix.
    pub cell: String,
    pub step: Option<usize>,
    /// The name of the package, or the word as it is written.
    pub package: String,
    pub word: Word,
    /// The command installs what the package recommends (no `--no-install-recommends`).
    pub recommends: bool,
}

impl PackageUse {
    /// The package as the command names it.
    pub fn shown(&self) -> String {
        match &self.word {
            Word::Name(Some(version)) => format!("{}={version}", self.package),
            Word::Name(None) | Word::MadeUp | Word::Refused(_) => self.package.clone(),
        }
    }
}

/// One package, in all jobs.
#[derive(Clone, Debug)]
pub struct PackageRow {
    pub package: String,
    pub answer: Answer,
    /// The keys of the jobs that install it.
    pub jobs: BTreeSet<String>,
    pub steps: usize,
}

/// How a job stands with its packages.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    /// It gets all of them.
    Got,
    /// Nobody knows it of one of them.
    Open,
    /// It cannot have one of them.
    Missing,
}

impl Group {
    fn of(answer: &Answer) -> Group {
        match answer {
            Answer::Got(_) => Group::Got,
            Answer::NotLooked | Answer::MadeUp => Group::Open,
            Answer::Missing(_) => Group::Missing,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Group::Got => "got",
            Group::Open => "open",
            Group::Missing => "missing",
        }
    }

    const ALL: [Group; 3] = [Group::Got, Group::Open, Group::Missing];
}

#[derive(Clone, Debug, Default)]
pub struct Summary {
    /// How many install commands there are.
    pub commands: usize,
    /// The packages of the most jobs first.
    pub packages: Vec<PackageRow>,
    pub jobs: BTreeMap<String, Group>,
}

impl Summary {
    /// `uses`: every package of every step.
    pub fn of(uses: &[PackageUse], commands: usize, resolver: &Resolver) -> Summary {
        let mut rows: BTreeMap<String, (PackageRow, BTreeSet<(&str, Option<usize>)>)> = BTreeMap::new();
        let mut jobs: BTreeMap<String, Group> = BTreeMap::new();
        for item in uses {
            let shown = item.shown();
            let (row, steps) = rows.entry(shown.clone()).or_insert_with(|| (PackageRow { package: shown, answer: resolver.answer(item), jobs: BTreeSet::new(), steps: 0 }, BTreeSet::new()));
            row.jobs.insert(item.job.clone());
            steps.insert((item.cell.as_str(), item.step));
            row.steps = steps.len();
            let group = jobs.entry(item.job.clone()).or_insert(Group::Got);
            *group = (*group).max(Group::of(&row.answer));
        }
        let mut packages: Vec<PackageRow> = rows.into_values().map(|(row, _)| row).collect();
        packages.sort_by(|a, b| b.jobs.len().cmp(&a.jobs.len()).then(b.steps.cmp(&a.steps)).then(a.package.cmp(&b.package)));
        Summary { commands, packages, jobs }
    }

    pub fn in_group(&self, group: Group) -> usize {
        self.jobs.values().filter(|of| **of == group).count()
    }

    pub fn json(&self) -> Value {
        json!({
            "commands": self.commands,
            "packages": self.packages.iter().map(|row| json!({
                "package": row.package, "answer": row.answer.name(), "says": row.answer.says(), "jobs": row.jobs.len(), "steps": row.steps,
            })).collect::<Vec<_>>(),
            "jobs": self.jobs.iter().map(|(job, group)| json!({
                "job": job,
                "stands": group.name(),
                "packages": self.packages.iter().filter(|row| row.jobs.contains(job)).map(|row| &row.package).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
            "totals": Group::ALL.iter().map(|group| (group.name(), self.in_group(*group))).collect::<BTreeMap<_, _>>(),
        })
    }
}

#[cfg(test)]
#[path = "apt_test.rs"]
mod tests;
