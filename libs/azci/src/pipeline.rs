//! Pipelines in the WASM lane.
//!
//! The bash that every guest job starts from ([`FAULTY_BASH`], bash 5.1 built without job control) learns the exit status of the last
//! command of a pipeline only: `set -o pipefail` has no effect and `PIPESTATUS` is never set from a pipeline. `cargo test | tee log`
//! passes when the tests fail. A step runs with `pipefail`, so a step with a pipeline does not run in a guest: it goes to a native lane,
//! or it is refused with the reason. The guard reads the pin of the base: with another bash in [`tool_use::BASE`] it is off.
//!
//! What is read: the script of the step, the scripts of the checkout it starts, the text after `bash -c`, `eval` and a here-document of a
//! shell. A script that cannot be read is not judged. A text that is too large, or that cannot be told apart from a pipeline, counts as one.

use crate::{
    shell::{self, program_base, unquote, Command, Shell},
    tool_use,
};

/// The bash whose pipelines hide a failure.
pub const FAULTY_BASH: &str = "sha384:c25464c931e6557a1ecbcdb755076eb230029260a0c19faf6933b39036ffdce16ce02f6bdf2d427b2676651f1237b55a";
/// The words of a finding that say it is about a pipeline.
pub const MARK: &str = "hides a failure before its last command";
/// Scripts that start scripts are followed this deep.
const DEEPEST: usize = 8;
/// More scripts are not read for one step: what is left counts as a pipeline.
const MOST_SCRIPTS: usize = 64;
/// Larger scripts are not read.
pub const LARGEST_SCRIPT: u64 = 1 << 20;

/// Whether the bash that guest jobs start from hides the failures of a pipeline.
pub fn base_is_faulty() -> bool {
    tool_use::BASE.iter().any(|base| base.digest == FAULTY_BASH)
}

/// Where the first pipeline is: in the text itself, or in a script it starts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    Here,
    Script(String),
}

/// What is said of a pipeline in the WASM lane.
pub fn note(place: &Place) -> String {
    match place {
        Place::Here => format!("a pipeline {MARK} in the WASM lane"),
        Place::Script(path) => format!("a pipeline in {path} {MARK} in the WASM lane"),
    }
}

/// What to do about it.
pub fn fix() -> &'static str {
    "a native node runs the step as it stands; in the WASM lane, write the output of the first command to a file and read the file in the next one"
}

fn is_shell(word: &str) -> bool {
    matches!(program_base(unquote(word)), "sh" | "bash" | "dash")
}

/// The words of a command that a shell reads as a script: the word after `-c` (also `-lc`, `-ec`) of a shell, wherever the shell stands
/// (`xargs sh -c '...'`, `timeout 5 bash -c '...'`), and the words of `eval`.
fn inner_texts(command: &Command) -> Vec<String> {
    let words: Vec<&str> = std::iter::once(command.program.as_str()).chain(command.args.iter().map(String::as_str)).collect();
    let mut out = Vec::new();
    if command.program == "eval" {
        out.push(command.args.iter().map(|word| unquote(word)).collect::<Vec<_>>().join(" "));
    }
    for (at, _) in words.iter().enumerate().filter(|(_, word)| is_shell(word)) {
        let mut rest = words[at + 1..].iter();
        while let Some(word) = rest.next() {
            if !word.starts_with(['-', '+']) {
                break;
            }
            if word.starts_with('-') && !word.starts_with("--") && word.contains('c') {
                // an option with a value may stand between: every word up to the text is read
                out.extend(rest.map(|text| unquote(text).to_string()));
                break;
            }
            if word.ends_with('o') || word.ends_with('O') {
                rest.next();
            }
        }
    }
    out
}

/// The script file that a command starts, if it starts one.
fn script_of(command: &Command) -> Option<&str> {
    let first = || command.args.iter().map(|word| unquote(word)).find(|word| !word.starts_with(['-', '+']) && !matches!(*word, "pipefail" | "errexit" | "nounset" | "xtrace"));
    match command.program.as_str() {
        "source" | "." => first(),
        program if is_shell(program) => first(),
        program if program.contains('/') || program.ends_with(".sh") => Some(program),
        _ => None,
    }
}

struct Reader<'a> {
    read: &'a dyn Fn(&str) -> Option<String>,
    seen: Vec<String>,
    /// Whether a text with a pipeline counts.
    counts: &'a dyn Fn(&str) -> bool,
}

impl Reader<'_> {
    fn text(&mut self, script: &str, place: &Place, depth: usize) -> Option<Place> {
        let found = || Some(place.clone());
        if script.len() as u64 > LARGEST_SCRIPT {
            return found();
        }
        if shell::pipelines(script) > 0 && (self.counts)(script) {
            return found();
        }
        if depth >= DEEPEST {
            return None;
        }
        for command in shell::commands(script, Shell::Bash) {
            // `bash <<EOF`: the body is a script that `commands` leaves out
            if is_shell(&command.program) && command.args.iter().any(|word| word.starts_with("<<")) && script.contains('|') && (self.counts)(script) {
                return found();
            }
            for inner in inner_texts(&command) {
                if shell::pipelines(&inner) > 0 && ((self.counts)(&inner) || (self.counts)(script)) {
                    return found();
                }
                if let Some(at) = self.text(&inner, place, depth + 1) {
                    return Some(at);
                }
            }
            let Some(path) = script_of(&command).map(|path| path.trim_start_matches("./").to_string()) else { continue };
            if path.contains('$') || self.seen.contains(&path) {
                continue;
            }
            let Some(text) = (self.read)(&path) else { continue };
            let first = text.lines().next().unwrap_or("");
            if first.starts_with("#!") && !first.contains("sh") {
                continue;
            }
            if self.seen.len() >= MOST_SCRIPTS {
                return Some(Place::Script(path));
            }
            self.seen.push(path.clone());
            if let Some(at) = self.text(&text, &Place::Script(path), depth + 1) {
                return Some(at);
            }
        }
        None
    }
}

/// The first pipeline of the script of a step or of a script it starts. `read` gives the text of a file of the work folder.
pub fn find(script: &str, kind: Shell, read: &dyn Fn(&str) -> Option<String>) -> Option<Place> {
    if kind != Shell::Bash {
        return None;
    }
    Reader { read, seen: Vec::new(), counts: &|_| true }.text(script, &Place::Here, 0)
}

/// The first pipeline that a command of the user asks the whole status of: the text with the pipeline names `pipefail` (or `set -o` with it) or
/// `PIPESTATUS`. A command starts without `pipefail`, and the status of its pipeline is then the one of the last command, as in every shell.
pub fn asked_for(command: &str, read: &dyn Fn(&str) -> Option<String>) -> Option<Place> {
    Reader { read, seen: Vec::new(), counts: &|text| text.contains("pipefail") || text.contains("PIPESTATUS") }.text(command, &Place::Here, 0)
}

/// A reader of the files below `root`: a path that leaves it, a link out of it and a file that is no text give nothing.
pub fn below(root: &std::path::Path) -> impl Fn(&str) -> Option<String> + '_ {
    move |path| {
        let inside = std::path::Path::new(path).components().all(|c| matches!(c, std::path::Component::Normal(_)));
        if !inside || path.is_empty() {
            return None;
        }
        crate::fsio::read_text_capped(&root.join(path), LARGEST_SCRIPT).ok()
    }
}

#[cfg(test)]
#[path = "pipeline_test.rs"]
mod tests;
