//! The programs that a Python script of the checkout starts, read from its text.
//!
//! `subprocess.run(["git", "ls-files"])` starts git, and a test that writes `["bash", "scripts/sign.sh"]` runs what that script
//! runs. The text is read, never run: a list whose first word is the name of a program, the first word of a call that starts a program
//! or asks for one (`run("git log")`, `shutil.which("curl")`), the modules next to the script that it imports and the scripts next to it
//! that it names. A name that is made up when the script runs is not found.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Component, Path, PathBuf},
    rc::Rc,
};

use crate::{
    job_scripts::Scripts,
    shell::{self, Kind, Shell},
    step_class::PathState,
};

/// More files than this are not read for one script.
const MOST_FILES: usize = 64;
/// More programs than this are not named for one script.
const MOST_PROGRAMS: usize = 1_000;
/// More scripts than this are not looked at.
pub const MOST_SCRIPTS: usize = 2_000;
/// The words in the name of a call that starts a program or looks for one.
static CALLS: [&str; 7] = ["run", "which", "popen", "check_output", "check_call", "call", "cmd"];

/// What one text names.
#[derive(Debug, Default, PartialEq, Eq)]
struct Named {
    programs: BTreeSet<String>,
    /// Files ending in `.py` and `.sh`, as written.
    files: BTreeSet<String>,
    modules: BTreeSet<String>,
}

fn is_program_name(word: &str) -> bool {
    (1..=40).contains(&word.len()) && word.starts_with(|c: char| c.is_ascii_alphanumeric()) && word.chars().all(|c| c.is_ascii_alphanumeric() || "_-+.".contains(c))
}

/// The word that ends right before `at`, letters, digits and `_` only.
fn word_before(chars: &[char], at: usize) -> String {
    let start = chars[..at].iter().rposition(|c| !(c.is_alphanumeric() || *c == '_')).map_or(0, |i| i + 1);
    chars[start..at].iter().collect()
}

/// What the text of a script names.
fn named(text: &str) -> Named {
    let mut out = Named::default();
    for line in text.lines().map(str::trim_start) {
        let rest = line.strip_prefix("import ").or_else(|| line.strip_prefix("from "));
        let Some(rest) = rest else { continue };
        let list = if line.starts_with("from ") { rest.split_whitespace().next().unwrap_or("") } else { rest };
        for name in list.split(',').filter_map(|part| part.split_whitespace().next()) {
            if name.chars().all(|c| c.is_alphanumeric() || c == '_') && !name.is_empty() {
                out.modules.insert(name.to_string());
            }
        }
    }
    let chars: Vec<char> = text.chars().collect();
    let mut at = 0;
    while at < chars.len() {
        let c = chars[at];
        if c == '#' {
            while at < chars.len() && chars[at] != '\n' {
                at += 1;
            }
            continue;
        }
        if c != '"' && c != '\'' {
            at += 1;
            continue;
        }
        // a literal: from its quote to the same quote, three of them for a long one
        let long = chars.get(at + 1) == Some(&c) && chars.get(at + 2) == Some(&c);
        let width = if long { 3 } else { 1 };
        let begin = at + width;
        let mut end = begin;
        while end < chars.len() {
            if chars[end] == '\\' {
                end += 2;
                continue;
            }
            if !long && chars[end] == '\n' {
                break;
            }
            if chars[end] == c && (!long || (chars.get(end + 1) == Some(&c) && chars.get(end + 2) == Some(&c))) {
                break;
            }
            end += 1;
        }
        let end = end.min(chars.len());
        let literal: String = chars[begin.min(end)..end].iter().collect();
        if (literal.ends_with(".py") || literal.ends_with(".sh")) && !literal.contains(char::is_whitespace) {
            out.files.insert(literal.clone());
        }
        // what stands in front of the literal: `[` of a list (and not of `x["key"]`), or `(` of a call that starts programs
        let before = chars[..at].iter().rposition(|c| !c.is_whitespace());
        let first_word = literal.split_whitespace().next().unwrap_or("");
        if let (Some(before), true) = (before, is_program_name(first_word)) {
            let starts = match chars[before] {
                '[' => {
                    let holder = chars[..before].iter().rposition(|c| !c.is_whitespace()).map(|i| chars[i]);
                    first_word == literal && !holder.is_some_and(|c| c.is_alphanumeric() || "_])".contains(c))
                }
                '(' => {
                    let call = word_before(&chars, before).to_lowercase();
                    CALLS.iter().any(|word| call.contains(word))
                }
                _ => false,
            };
            if starts {
                out.programs.insert(first_word.to_string());
            }
        }
        at = end + width;
    }
    out
}

/// The path below the checkout, or `None` for one that leaves it.
fn inside(path: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::Normal(name) => out.push(name),
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    return None;
                }
            }
            _ => return None,
        }
    }
    Some(out)
}

/// The programs that one script starts.
pub enum Programs {
    Known(Rc<BTreeSet<String>>),
    /// [`MOST_SCRIPTS`] others were looked at before.
    TooMany,
}

/// The Python scripts of a checkout: a text is taken apart once, whatever number of lines and scripts lead to it.
#[derive(Default)]
pub struct Python {
    named: BTreeMap<PathBuf, Rc<Named>>,
    programs: BTreeMap<String, Rc<BTreeSet<String>>>,
}

impl Python {
    /// The names of the programs that the script `path` of the checkout starts, with those of the modules and the scripts next to it that it names.
    pub fn programs(&mut self, files: &Scripts, path: &str) -> Programs {
        if let Some(known) = self.programs.get(path) {
            return Programs::Known(known.clone());
        }
        if self.programs.len() >= MOST_SCRIPTS {
            return Programs::TooMany;
        }
        let mut out = BTreeSet::new();
        let mut seen: BTreeSet<PathBuf> = BTreeSet::new();
        let mut open: Vec<PathBuf> = inside(Path::new(path)).into_iter().collect();
        while let Some(file) = open.pop() {
            if seen.len() >= MOST_FILES || out.len() >= MOST_PROGRAMS {
                break;
            }
            if !seen.insert(file.clone()) {
                continue;
            }
            let Some(found) = self.named_in(files, &file) else { continue };
            out.extend(found.programs.iter().take(MOST_PROGRAMS - out.len()).cloned());
            let folder = file.parent().unwrap_or(Path::new(""));
            let modules = found.modules.iter().map(|name| format!("{name}.py"));
            for name in modules.chain(found.files.iter().cloned()) {
                // a file is named from the top of the checkout or from the folder of the script
                let places = [inside(&folder.join(&name)), inside(Path::new(&name))];
                if let Some(there) = places.into_iter().flatten().find(|place| files.state(&place.to_string_lossy()) != PathState::Missing) {
                    open.push(there);
                }
            }
        }
        let out = Rc::new(out);
        self.programs.insert(path.to_string(), out.clone());
        Programs::Known(out)
    }

    fn named_in(&mut self, files: &Scripts, file: &Path) -> Option<Rc<Named>> {
        if let Some(known) = self.named.get(file) {
            return Some(known.clone());
        }
        let text = files.text(&file.to_string_lossy())?;
        let found = if file.extension().is_some_and(|e| e == "sh") {
            let programs = shell::commands(&text, Shell::Bash).into_iter().filter(|c| c.kind == Kind::Program).map(|c| shell::program_base(&c.program).to_string());
            Named { programs: programs.collect(), ..Named::default() }
        } else {
            named(&text)
        };
        let found = Rc::new(found);
        self.named.insert(file.to_path_buf(), found.clone());
        Some(found)
    }
}

#[cfg(test)]
#[path = "python_reads_test.rs"]
mod tests;
