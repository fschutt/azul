//! The version of a program that a workflow asks for (`actions/setup-node`, `-python`, `-go`, `ruby/setup-ruby`) against the one that azci has.
//!
//! azci has one version of each program. The same major version builds the project, and the first lines of the run say which one it was. Another
//! major version refuses the job before it starts. A project that states no version gets the one of azci, and the run says that too.

use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use serde_json::Value;

use crate::workflow::{Job, What};

/// The most bytes of a file that says a version.
const MOST_FILE_BYTES: u64 = 4 << 20;

/// A program whose version a workflow can name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Program {
    Node,
    Python,
    Ruby,
    Go,
}

impl Program {
    /// The program that an action sets up.
    pub fn of_action(action: &str) -> Option<Program> {
        match action {
            "actions/setup-node" => Some(Program::Node),
            "actions/setup-python" => Some(Program::Python),
            "ruby/setup-ruby" | "actions/setup-ruby" => Some(Program::Ruby),
            "actions/setup-go" => Some(Program::Go),
            _ => None,
        }
    }

    /// The name of the tool in the store.
    pub fn tool(self) -> &'static str {
        match self {
            Program::Node => "node",
            Program::Python => "python",
            Program::Ruby => "ruby",
            Program::Go => "go",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Program::Node => "Node",
            Program::Python => "Python",
            Program::Ruby => "Ruby",
            Program::Go => "Go",
        }
    }

    /// The input of the action that names the version.
    pub fn input(self) -> &'static str {
        match self {
            Program::Node => "node-version",
            Program::Python => "python-version",
            Program::Ruby => "ruby-version",
            Program::Go => "go-version",
        }
    }
}

/// The packages of the store that stand in for Node and have a version of their own, with what they answer to `process.version`. The package is
/// `wasmer/edgejs`, and its numbers say nothing about Node.
static NODE_OF_PACKAGE: [(&str, &str); 1] = [("0.2.5", "24.13.2")];
/// The first major version that is Node itself: the numbers of edgejs begin with 0.
const FIRST_NODE: u64 = 4;

/// The version of the program that azci has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ours {
    Known(String),
    /// The tool is there, and its package has numbers of its own that this build does not know: nothing is refused, and the run says it.
    NotKnown { package: String },
}

impl Ours {
    /// From the version that the store gives the tool.
    pub fn of_tool(program: Program, version: &str) -> Ours {
        let known = match program {
            Program::Node => match NODE_OF_PACKAGE.iter().find(|(package, _)| *package == version) {
                Some((_, node)) => Some(*node),
                None => Some(version).filter(|text| Parts::of(text).and_then(|parts| parts.major()).is_some_and(|major| major >= FIRST_NODE)),
            },
            Program::Python | Program::Ruby | Program::Go => Some(version).filter(|text| Parts::of(text).is_some_and(|parts| parts.major().is_some())),
        };
        known.map_or_else(|| Ours::NotKnown { package: version.to_string() }, |text| Ours::Known(text.to_string()))
    }

    /// The name and the version, for a sentence.
    pub fn text(&self, program: Program) -> String {
        match self {
            Ours::Known(version) => format!("{} {version}", program.name()),
            Ours::NotKnown { package } => format!("the {} of the package {package}", program.name()),
        }
    }
}

/// What a step asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Asked {
    NotStated,
    /// One or more versions; every one of them is wanted.
    Stated(Vec<String>),
    /// An expression that has its value when the job runs.
    InTheRun(String),
    /// A file of the project says it, and it was not read; why.
    FileNotRead { file: String, why: String },
}

/// How the version of azci fits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fit {
    /// It is the one that is asked for.
    Same,
    /// The same major version: azci builds with its own.
    Instead { asked: String },
    /// The project states none: azci builds with its own.
    NotStated,
    /// Another major version, or another program of that name (`jruby`): refused.
    Other { asked: String },
    /// What is asked for is known only when the job runs.
    InTheRun { asked: String },
    FileNotRead { file: String, why: String },
    /// Which version azci has is not known, so nothing can be compared.
    OursNotKnown { asked: String },
}

// ---------------------------------------------------------------------------------------------------------------
// what is asked for

/// What the inputs of the action name. `root` is the checkout, for an input that names a file.
pub fn asked(program: Program, with: &BTreeMap<String, String>, root: Option<&Path>) -> Asked {
    let input = |name: &str| with.get(name).map(|text| text.trim()).filter(|text| !text.is_empty());
    // the input of Ruby takes the name of a file as well, and without it the action looks for one
    let file = input(&format!("{}-file", program.input())).or_else(|| input(program.input()).filter(|text| program == Program::Ruby && (text.starts_with('.') || *text == "Gemfile")));
    match (input(program.input()).filter(|text| Some(*text) != file), file) {
        (Some(text), _) if text.contains("${{") => Asked::InTheRun(text.to_string()),
        (Some(text), _) => Asked::Stated(text.lines().map(str::trim).filter(|line| !line.is_empty()).map(str::to_string).collect()),
        (None, Some(file)) if file.contains("${{") => Asked::InTheRun(file.to_string()),
        (None, Some(file)) => in_file(program, file, root),
        (None, None) => by_itself(program, root),
    }
}

/// The file that an action looks for when no input names a version.
fn by_itself(program: Program, root: Option<&Path>) -> Asked {
    let files: &[&str] = match program {
        Program::Python => &[".python-version"],
        Program::Ruby => &[".ruby-version", ".tool-versions"],
        Program::Node | Program::Go => &[],
    };
    match files.iter().find(|file| root.is_some_and(|root| root.join(file).is_file())) {
        Some(file) => in_file(program, file, root),
        None => Asked::NotStated,
    }
}

fn in_file(program: Program, file: &str, root: Option<&Path>) -> Asked {
    let not_read = |why: &str| Asked::FileNotRead { file: file.to_string(), why: why.to_string() };
    let Some(root) = root else { return not_read("the checkout is not here") };
    if file.starts_with('/') || file.contains('\\') || file.split('/').any(|part| part == "..") {
        return not_read("it is no file of the checkout");
    }
    let text = match crate::fsio::read_text_capped_as(&root.join(file), file, MOST_FILE_BYTES) {
        Ok(text) => text,
        Err(why) => return not_read(why.strip_prefix(&format!("{file}: ")).unwrap_or(&why)),
    };
    let line = |start: &str| text.lines().find_map(|line| line.trim().strip_prefix(start)?.strip_prefix([' ', '\t']).map(|rest| rest.split_whitespace().next().unwrap_or_default().to_string()));
    let found = match file.rsplit('/').next().unwrap_or(file) {
        "package.json" => {
            let json: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
            json["volta"]["node"].as_str().or_else(|| json["engines"]["node"].as_str()).map(str::to_string)
        }
        "go.mod" | "go.work" => line("toolchain").map(|name| name.trim_start_matches("go").to_string()).or_else(|| line("go")),
        ".tool-versions" => line(if program == Program::Node { "nodejs" } else { program.tool() }),
        "Gemfile" => line("ruby").map(|word| word.trim_matches(['"', '\'', ',']).to_string()),
        "pyproject.toml" => return not_read("azci does not read this file for a version"),
        _ => text.lines().map(|line| line.split_once('#').map_or(line, |(before, _)| before).trim()).find(|line| !line.is_empty()).map(str::to_string),
    };
    found.filter(|text| !text.is_empty()).map_or(Asked::NotStated, |text| Asked::Stated(vec![text]))
}

// ---------------------------------------------------------------------------------------------------------------
// how it fits

/// A version or the beginning of one: `22`, `22.9`, `22.9.1`; an `x` ends it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Parts(Vec<u64>);

impl Parts {
    /// `None` for what is no version. `*` and `x` alone have no part: they are every version.
    fn of(text: &str) -> Option<Parts> {
        let text = text.trim_start_matches(['v', '=']).trim();
        let mut parts = Vec::new();
        for (at, part) in text.split('.').enumerate() {
            if matches!(part, "x" | "X" | "*") {
                break;
            }
            // `3.14.0-rc.1` counts as 3.14.0
            let digits = part.split(['-', '+']).next().unwrap_or_default();
            parts.push(digits.parse().ok()?);
            if digits.len() < part.len() {
                break;
            }
            if at > 3 {
                return None;
            }
        }
        Some(Parts(parts))
    }

    fn major(&self) -> Option<u64> {
        self.0.first().copied()
    }

    /// `have` against this, as far as this says it.
    fn compare(&self, have: &Parts) -> Ordering {
        self.0.iter().zip(have.0.iter().chain(std::iter::repeat(&0))).map(|(wanted, have)| have.cmp(wanted)).find(|order| *order != Ordering::Equal).unwrap_or(Ordering::Equal)
    }
}

/// How far a condition holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Holds {
    No,
    /// For the major version alone.
    Major,
    Yes,
}

/// One condition of a range (`>=20`, `^22.1`, `3.12`). `None`: it is no condition.
fn holds(condition: &str, have: &Parts) -> Option<Holds> {
    let end = condition.find(|c: char| !matches!(c, '<' | '>' | '=' | '^' | '~' | '!')).unwrap_or(condition.len());
    let (sign, text) = condition.split_at(end);
    let wanted = Parts::of(text)?;
    let (Some(major), Some(ours)) = (wanted.major(), have.major()) else { return Some(Holds::Yes) };
    let order = wanted.compare(have);
    let same = |parts: usize| have.0.iter().zip(&wanted.0).take(parts).all(|(ours, asked)| ours == asked);
    let (exact, by_major) = match sign {
        "" | "=" | "==" | "===" => (order == Ordering::Equal, ours == major),
        ">=" => (order != Ordering::Less, ours >= major),
        ">" => (order == Ordering::Greater, ours >= major),
        "<=" => (order != Ordering::Greater, ours <= major),
        "<" => (order == Ordering::Less, ours < major || (ours == major && wanted.0.iter().skip(1).any(|part| *part > 0))),
        "^" => (order != Ordering::Less && ours == major, ours == major),
        // npm keeps the minor version of `~22.9`; Python and Ruby keep all but the last part that is written
        "~" => (order != Ordering::Less && same(2), ours == major),
        "~=" | "~>" => (order != Ordering::Less && same(wanted.0.len().saturating_sub(1).max(1)), ours == major),
        "!=" => (order != Ordering::Equal, true),
        _ => return None,
    };
    Some(if exact { Holds::Yes } else if by_major { Holds::Major } else { Holds::No })
}

/// A whole range: `20 || >=22 <25`, `>=3.10,<4`, `18 - 22`.
fn range(text: &str, have: &Parts) -> Option<Holds> {
    let mut best = Holds::No;
    for one in text.split("||") {
        let one = match one.split_once(" - ") {
            Some((from, to)) => format!(">={} <={}", from.trim(), to.trim()),
            None => one.replace(',', " "),
        };
        let mut worst = Holds::Yes;
        let mut sign = String::new();
        let mut any = false;
        for word in one.split_whitespace() {
            // the sign may stand apart: `>= 20`
            if word.chars().all(|c| "<>=^~!".contains(c)) {
                sign = word.to_string();
                continue;
            }
            worst = worst.min(holds(&format!("{}{word}", std::mem::take(&mut sign)), have)?);
            any = true;
        }
        if !any || !sign.is_empty() {
            return None;
        }
        best = best.max(worst);
    }
    Some(best)
}

/// How the version of azci fits what is asked for. Of several versions the one that fits least decides.
pub fn fit(program: Program, asked: &Asked, have: &Ours) -> Fit {
    let versions = match asked {
        Asked::NotStated => return Fit::NotStated,
        Asked::InTheRun(asked) => return Fit::InTheRun { asked: asked.clone() },
        Asked::FileNotRead { file, why } => return Fit::FileNotRead { file: file.clone(), why: why.clone() },
        Asked::Stated(versions) => versions,
    };
    let ours = match have {
        Ours::Known(version) => Parts::of(version),
        Ours::NotKnown { .. } => None,
    };
    let Some(ours) = ours else { return Fit::OursNotKnown { asked: versions.join(", ") } };
    let mut worst = Fit::Same;
    for text in versions {
        let plain = text.trim_start_matches(&format!("{}-", program.tool()));
        // names for the newest one, or for one with long support: any version of azci is one of them
        let any = matches!(plain, "latest" | "current" | "node" | "stable" | "oldstable" | "lts/*") || (plain == "default" && program == Program::Ruby);
        match if any { Some(Holds::Yes) } else { range(plain, &ours) } {
            Some(Holds::Yes) => {}
            Some(Holds::Major) if worst == Fit::Same => worst = Fit::Instead { asked: text.clone() },
            Some(Holds::Major) => {}
            Some(Holds::No) | None => return Fit::Other { asked: text.clone() },
        }
    }
    worst
}

// ---------------------------------------------------------------------------------------------------------------
// what the run says

/// The line about a version that is not the one of the project; `None` when there is nothing to say before the job runs.
fn line(program: Program, fit: &Fit, have: &Ours) -> Option<String> {
    let have = have.text(program);
    match fit {
        Fit::Same => None,
        Fit::Instead { asked } => Some(format!("{have} instead of {asked}")),
        Fit::NotStated => Some(format!("{have}: the project states no version")),
        Fit::Other { .. } => None,
        Fit::InTheRun { asked } => Some(format!("{have}: the version {asked} is known only when the job runs")),
        Fit::FileNotRead { file, why } => Some(format!("{have}: the version in {file} was not read: {why}")),
        Fit::OursNotKnown { asked } => Some(format!("{have}: {asked} is asked, and which version this is was not compared")),
    }
}

/// Why a job is refused before it starts.
pub fn refusal(program: Program, fit: &Fit, have: &Ours) -> Option<String> {
    match fit {
        Fit::Other { asked } => Some(format!("{} {asked} is asked, and azci has {}", program.input(), have.text(program))),
        Fit::Same | Fit::Instead { .. } | Fit::NotStated | Fit::InTheRun { .. } | Fit::FileNotRead { .. } | Fit::OursNotKnown { .. } => None,
    }
}

/// How the programs that the steps of a job set up fit. `have` gives the version of azci; a program without one is left out.
pub fn of_job(job: &Job, root: Option<&Path>, have: &dyn Fn(Program) -> Option<Ours>) -> Vec<(Program, Fit, Ours)> {
    let steps = job.steps.iter().filter_map(|step| match &step.what {
        What::Uses { action, with, .. } => Some((Program::of_action(action)?, with)),
        _ => None,
    });
    steps.filter_map(|(program, with)| have(program).map(|have| (program, fit(program, &asked(program, with, root), &have), have))).collect()
}

/// The lines for the start of a run, each once, with the jobs that it is about.
#[derive(Clone, Debug, Default)]
pub struct Told(BTreeMap<String, BTreeSet<String>>);

impl Told {
    pub fn add(&mut self, job: &str, found: &[(Program, Fit, Ours)]) {
        for text in found.iter().filter_map(|(program, fit, have)| line(*program, fit, have)) {
            self.0.entry(text).or_default().insert(job.to_string());
        }
    }

    pub fn lines(&self) -> impl Iterator<Item = String> + '_ {
        self.0.iter().map(|(text, jobs)| match jobs.first().filter(|_| jobs.len() == 1) {
            Some(job) => format!("{text} (job {job})"),
            None => format!("{text} ({} jobs)", jobs.len()),
        })
    }
}

#[cfg(test)]
#[path = "tool_version_test.rs"]
mod tests;
