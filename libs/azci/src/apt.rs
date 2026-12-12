//! The Debian packages a workflow installs with `apt-get install`, by package.
//!
//! `azci check` says "no apt in WASM" for the program itself. That is one blocker per job. This
//! module reads the package names, puts each in one of four classes with a small table
//! (`apt-packages.toml`) and counts which jobs the store could unblock and which need a native
//! node. It measures; there is no apt shim.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

use serde_json::{json, Value};

/// The table is small; a larger file is not a table.
const LARGEST_TABLE: u64 = 1 << 20;
/// More packages than this in one command are not read.
const MOST_PACKAGES: usize = 2_000;

/// What a package is, for the plan of moving a job off apt.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Class {
    /// Plain files, no native code: they can come from the store as files.
    Data,
    /// A program that is in the store or could be built for WASIX.
    Tool,
    /// A compiler and its libraries: a native node until a WASM host exists.
    Toolchain,
    /// Headers and libraries for a native link, GUI test infrastructure, debuggers, servers.
    Native,
    /// Not in the table.
    Unknown,
}

impl Class {
    pub fn name(self) -> &'static str {
        match self {
            Class::Data => "data",
            Class::Tool => "tool",
            Class::Toolchain => "toolchain",
            Class::Native => "native-only",
            Class::Unknown => "unknown",
        }
    }

    fn parse(text: &str) -> Option<Class> {
        match text {
            "data" => Some(Class::Data),
            "tool" => Some(Class::Tool),
            "toolchain" => Some(Class::Toolchain),
            "native" | "native-only" => Some(Class::Native),
            _ => None,
        }
    }

    /// `2 tool`; `unknown` for a package that is not in the table.
    pub fn label(self) -> String {
        match self {
            Class::Unknown => "unknown".to_string(),
            other => format!("{} {}", other.number(), other.name()),
        }
    }

    /// 1 to 4 for the classes of the table, 0 for unknown.
    pub fn number(self) -> u8 {
        match self {
            Class::Data => 1,
            Class::Tool => 2,
            Class::Toolchain => 3,
            Class::Native => 4,
            Class::Unknown => 0,
        }
    }
}

#[derive(Clone, Debug)]
struct Entry {
    pattern: String,
    class: Class,
    note: String,
}

/// Debian package, class, note.
#[derive(Clone, Debug, Default)]
pub struct Table {
    pub source: String,
    entries: Vec<Entry>,
}

static BUILTIN: &str = include_str!("../apt-packages.toml");

impl Table {
    /// The table that comes with the program.
    pub fn builtin() -> Table {
        Table::parse(BUILTIN, "apt-packages.toml").unwrap_or_default()
    }

    /// ```toml
    /// packages = [
    ///   ["fonts-*", "data", "font files"],      # a name that ends with * is a prefix
    ///   ["clang", "toolchain", "compiler"],
    /// ]
    /// ```
    pub fn parse(text: &str, label: &str) -> Result<Table, String> {
        if text.len() as u64 > LARGEST_TABLE {
            return Err(format!("{label}: larger than {} MiB", LARGEST_TABLE >> 20));
        }
        let table: toml::Table = text.parse().map_err(|e| format!("{label}: {e}"))?;
        let list = table
            .get("packages")
            .and_then(|v| v.as_array())
            .ok_or_else(|| format!("{label}: there is no packages = [...]"))?;
        let mut entries = Vec::new();
        for (index, item) in list.iter().enumerate() {
            let words: Vec<&str> = item
                .as_array()
                .map(|a| a.iter().filter_map(|v| v.as_str()).collect())
                .unwrap_or_default();
            let (pattern, class, note) = match words.as_slice() {
                [pattern, class] => (*pattern, *class, ""),
                [pattern, class, note] => (*pattern, *class, *note),
                _ => return Err(format!("{label}: entry {} is not [package, class, note]", index + 1)),
            };
            let class = Class::parse(class)
                .ok_or_else(|| format!("{label}: {pattern}: class {class:?} is not data, tool, toolchain or native"))?;
            entries.push(Entry { pattern: pattern.to_string(), class, note: note.to_string() });
        }
        Ok(Table { source: label.to_string(), entries })
    }

    pub fn read(path: &Path) -> Result<Table, String> {
        let name = path.display().to_string();
        let size = fs::metadata(path).map_err(|e| format!("{name}: {e}"))?.len();
        if size > LARGEST_TABLE {
            return Err(format!("{name}: larger than {} MiB", LARGEST_TABLE >> 20));
        }
        let text = fs::read_to_string(path).map_err(|e| format!("{name}: {e}"))?;
        Table::parse(&text, &name)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The class and note of a package: the exact name first, then the longest prefix.
    pub fn lookup(&self, package: &str) -> (Class, String) {
        if let Some(entry) = self.entries.iter().find(|e| e.pattern == package) {
            return (entry.class, entry.note.clone());
        }
        let best = self
            .entries
            .iter()
            .filter(|e| e.pattern.strip_suffix('*').is_some_and(|prefix| package.starts_with(prefix)))
            .max_by_key(|e| e.pattern.len());
        match best {
            Some(entry) => (entry.class, entry.note.clone()),
            None => (Class::Unknown, "not in apt-packages.toml".to_string()),
        }
    }
}

/// One package one step installs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackageUse {
    /// The key of the job in the file.
    pub job: String,
    /// The id of the job after its matrix.
    pub cell: String,
    pub step: Option<usize>,
    /// The package, or the word as written when it is made up when the script runs.
    pub package: String,
    pub dynamic: bool,
    /// The command installs what the package recommends (no `--no-install-recommends`).
    pub recommends: bool,
}

fn is_package_name(word: &str) -> bool {
    let mut chars = word.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && word.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
}

/// The packages `apt-get install a b=1.2 c:arm64` installs, and the words made up at run time.
/// `None` when the command does not install. `args` are the words after the program.
pub fn packages_of(args: &[String]) -> Option<(Vec<String>, Vec<String>)> {
    let mut words = args.iter().map(|a| a.trim_matches(|c| c == '"' || c == '\'')).peekable();
    let mut installing = false;
    while let Some(word) = words.next() {
        match word {
            "install" => {
                installing = true;
                break;
            }
            // options with a value
            "-o" | "-c" | "-t" | "--option" | "--config-file" | "--target-release" => {
                words.next();
            }
            other if other.starts_with('-') => {}
            // a subcommand that does not install
            _ => return None,
        }
    }
    if !installing {
        return None;
    }
    let (mut known, mut dynamic) = (Vec::new(), Vec::new());
    while let Some(word) = words.next() {
        if known.len() + dynamic.len() >= MOST_PACKAGES {
            break;
        }
        match word {
            "-o" | "-c" | "-t" | "--option" | "--config-file" | "--target-release" => {
                words.next();
                continue;
            }
            other if other.starts_with('-') => continue,
            _ => {}
        }
        if word.contains('$') || word.contains('`') {
            dynamic.push(word.to_string());
            continue;
        }
        // `name=1.2`, `name/release`, `name:arch`
        let name = word.split(['=', '/', ':']).next().unwrap_or(word);
        if is_package_name(name) {
            known.push(name.to_string());
        }
    }
    Some((known, dynamic))
}

/// Whether the command leaves out the recommended packages.
pub fn no_recommends(args: &[String]) -> bool {
    args.iter().any(|a| a == "--no-install-recommends" || a == "APT::Install-Recommends=false" || a == "APT::Install-Recommends=0")
}

/// One package, in all jobs.
#[derive(Clone, Debug)]
pub struct PackageRow {
    pub package: String,
    pub class: Class,
    pub note: String,
    pub jobs: usize,
    pub steps: usize,
}

/// One job that installs packages.
#[derive(Clone, Debug)]
pub struct JobRow {
    pub job: String,
    pub classes: BTreeSet<Class>,
    pub packages: Vec<String>,
    pub dynamic: usize,
    /// Something else than apt keeps the job from running.
    pub other_blocker: bool,
}

impl JobRow {
    /// The word for the group the job is in.
    pub fn group(&self) -> Group {
        if self.classes.contains(&Class::Native) {
            Group::Native
        } else if self.classes.contains(&Class::Toolchain) {
            Group::Toolchain
        } else if self.classes.contains(&Class::Unknown) || self.dynamic > 0 {
            Group::Unknown
        } else {
            Group::Store
        }
    }
}

/// What a job needs for its packages, the worst first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    /// Only data and tools: the store can give them.
    Store,
    /// A compiler, nothing native-only.
    Toolchain,
    /// Native-only packages: a native node.
    Native,
    /// A package that is not in the table, or a list made up at run time.
    Unknown,
}

#[derive(Clone, Debug, Default)]
pub struct Summary {
    pub table: String,
    pub commands: usize,
    pub packages: Vec<PackageRow>,
    pub jobs: Vec<JobRow>,
    pub unknown: Vec<String>,
}

impl Summary {
    /// `uses`: every package of every step. `commands`: how many install commands there are.
    /// `blocked_by_other`: the keys of jobs something else than apt keeps from running.
    pub fn of(uses: &[PackageUse], commands: usize, blocked_by_other: &BTreeSet<String>, table: &Table) -> Summary {
        let mut by_package: BTreeMap<&str, (BTreeSet<&str>, BTreeSet<(&str, Option<usize>)>)> = BTreeMap::new();
        let mut by_job: BTreeMap<&str, JobRow> = BTreeMap::new();
        for item in uses {
            let row = by_job.entry(item.job.as_str()).or_insert_with(|| JobRow {
                job: item.job.clone(),
                classes: BTreeSet::new(),
                packages: Vec::new(),
                dynamic: 0,
                other_blocker: blocked_by_other.contains(&item.job),
            });
            if item.dynamic {
                row.dynamic += 1;
                continue;
            }
            let (class, _) = table.lookup(&item.package);
            row.classes.insert(class);
            if !row.packages.contains(&item.package) {
                row.packages.push(item.package.clone());
            }
            let entry = by_package.entry(item.package.as_str()).or_default();
            entry.0.insert(item.job.as_str());
            entry.1.insert((item.cell.as_str(), item.step));
        }
        let mut packages: Vec<PackageRow> = by_package
            .into_iter()
            .map(|(package, (jobs, steps))| {
                let (class, note) = table.lookup(package);
                PackageRow { package: package.to_string(), class, note, jobs: jobs.len(), steps: steps.len() }
            })
            .collect();
        packages.sort_by(|a, b| b.jobs.cmp(&a.jobs).then(b.steps.cmp(&a.steps)).then(a.package.cmp(&b.package)));
        let unknown = packages.iter().filter(|p| p.class == Class::Unknown).map(|p| p.package.clone()).collect();
        let mut jobs: Vec<JobRow> = by_job.into_values().collect();
        for job in &mut jobs {
            job.packages.sort();
        }
        Summary { table: table.source.clone(), commands, packages, jobs, unknown }
    }

    pub fn in_group(&self, group: Group) -> usize {
        self.jobs.iter().filter(|j| j.group() == group).count()
    }

    /// Jobs of the store group that nothing else holds up.
    pub fn store_free(&self) -> usize {
        self.jobs.iter().filter(|j| j.group() == Group::Store && !j.other_blocker).count()
    }

    pub fn text(&self) -> String {
        if self.jobs.is_empty() {
            return "no job installs a package with apt".to_string();
        }
        let mut lines = vec![format!(
            "apt packages: {} distinct, {} install commands, {} jobs. Table: {} (1 data, 2 tool, 3 toolchain, 4 native-only)",
            self.packages.len(),
            self.commands,
            self.jobs.len(),
            self.table
        )];
        lines.push(String::new());
        lines.push(format!("{:<28} {:>4} {:>6}  {:<11} {}", "package", "jobs", "steps", "class", "note"));
        for row in &self.packages {
            lines.push(format!(
                "{:<28} {:>4} {:>6}  {:<11} {}",
                row.package,
                row.jobs,
                row.steps,
                row.class.label(),
                row.note
            ));
        }
        lines.push(String::new());
        lines.push("jobs by what their apt-get installs".to_string());
        let rows = [
            (Group::Store, "only data and tools (1, 2): the tool store can give them"),
            (Group::Toolchain, "a toolchain (3), nothing native-only: a native node for now"),
            (Group::Native, "native-only packages (4): a native node"),
            (Group::Unknown, "a package not in the table, or a list made up at run time"),
        ];
        for (group, what) in rows {
            let extra = if group == Group::Store {
                format!("  ({} of them held up by nothing else)", self.store_free())
            } else {
                String::new()
            };
            lines.push(format!("  {:>3} jobs  {what}{extra}", self.in_group(group)));
        }
        lines.push(String::new());
        lines.push("per job".to_string());
        for job in &self.jobs {
            let classes: Vec<String> = job.classes.iter().map(|c| c.label()).collect();
            let dynamic = if job.dynamic > 0 { format!(", {} made up at run time", job.dynamic) } else { String::new() };
            lines.push(format!(
                "  {:<44} {}{dynamic}{}",
                job.job,
                classes.join(", "),
                if job.other_blocker { "  (something else blocks it too)" } else { "" }
            ));
        }
        if !self.unknown.is_empty() {
            lines.push(String::new());
            lines.push(format!("not in the table: {}", self.unknown.join(", ")));
        }
        lines.join("\n")
    }

    pub fn json(&self) -> Value {
        json!({
            "table": self.table,
            "commands": self.commands,
            "packages": self.packages.iter().map(|p| json!({
                "package": p.package, "class": p.class.name(), "note": p.note, "jobs": p.jobs, "steps": p.steps,
            })).collect::<Vec<_>>(),
            "jobs": self.jobs.iter().map(|j| json!({
                "job": j.job,
                "classes": j.classes.iter().map(|c| c.name()).collect::<Vec<_>>(),
                "packages": j.packages,
                "dynamic": j.dynamic,
                "other_blocker": j.other_blocker,
            })).collect::<Vec<_>>(),
            "totals": {
                "jobs": self.jobs.len(),
                "store": self.in_group(Group::Store),
                "store_nothing_else": self.store_free(),
                "toolchain": self.in_group(Group::Toolchain),
                "native": self.in_group(Group::Native),
                "unknown": self.in_group(Group::Unknown),
            },
            "unknown_packages": self.unknown,
        })
    }
}

#[cfg(test)]
#[path = "apt_test.rs"]
mod tests;
