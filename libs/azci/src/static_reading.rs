//! What the steps of a job will read and write, from their scripts alone: no guest, no trace. It reads the words of each command
//! the way a person would, so it is rough: a `cd` is not followed, a variable is not filled, a program it does not know is
//! `opaque`, which means the step may write anything and is not run early. It stands on its own (it takes text and a folder and
//! gives sets of paths), so that a hint about steps that could run together can use it with earlier timings and no run.
//! `trace static` sets it against the trace of the same steps.

use std::{collections::BTreeSet, path::Path};

use crate::shell::{self, program_base, Command, Kind, Script, Shell};

/// How deep a script that starts a script is read.
const DEEPEST: usize = 3;
/// A script larger than this is not read.
const LARGEST: u64 = 256 * 1024;
/// More paths than this of one step are not kept.
const MOST_PATHS: usize = 10_000;

/// What a step reads and writes, as paths relative to the checkout.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Effects {
    pub reads: BTreeSet<String>,
    pub writes: BTreeSet<String>,
    /// Programs whose effects are not known: the step may write anything.
    pub opaque: BTreeSet<String>,
}

/// Programs whose effects are those of their path arguments, and nothing else.
const READERS: [&str; 30] = [
    "cat", "head", "tail", "wc", "sort", "uniq", "grep", "egrep", "fgrep", "sed", "awk", "diff", "cmp", "find", "ls", "stat", "file", "du", "sha256sum", "md5sum", "cut", "tr",
    "jq", "yq", "test", "[", "readlink", "realpath", "dirname", "basename",
];
/// Programs that write all their path arguments.
const WRITERS: [&str; 7] = ["mkdir", "touch", "tee", "rm", "rmdir", "chmod", "chown"];
/// Programs that copy: the last path is written, the others read.
const COPIERS: [&str; 5] = ["cp", "mv", "ln", "install", "rsync"];
/// Programs that do nothing to the files, whatever they are given.
const QUIET: [&str; 14] = ["true", "false", "sleep", "date", "which", "env", "id", "uname", "nproc", "pwd", "echo", "printf", "command", "type"];
const INTERPRETERS: [&str; 5] = ["python", "python3", "node", "ruby", "perl"];

/// The path a word names, if it is one of the checkout: no variable, no option, not absolute, not outside.
fn path_of(word: &str, strict: bool) -> Option<String> {
    let w = crate::shell::unquote(word);
    if w.is_empty() || w.starts_with(['-', '/', '~', '+']) || w.contains(['$', '`', '=', '*', '?', '{', '(', ')', '<', '>', '|', ';', '&', ' ']) {
        return None;
    }
    let w = w.trim_start_matches("./").trim_end_matches('/');
    if w.is_empty() || w.split('/').any(|p| p == "..") {
        return None;
    }
    // a name with no slash and no dot is a word as often as a file: only a program that writes its words takes it
    (!strict || w.contains('/') || w.contains('.')).then(|| w.to_string())
}

fn folder_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(folder, _)| folder)
}

impl Effects {
    fn read(&mut self, path: String) {
        if self.reads.len() < MOST_PATHS {
            self.reads.insert(path);
        }
    }

    fn write(&mut self, path: String) {
        if self.writes.len() < MOST_PATHS {
            self.writes.insert(path);
        }
    }

    fn merge(&mut self, other: Effects) {
        for p in other.reads {
            self.read(p);
        }
        for p in other.writes {
            self.write(p);
        }
        self.opaque.extend(other.opaque);
    }
}

/// The effects of a script, with the scripts it starts from `root` read in turn.
pub fn reading(script: &str, kind: Shell, root: &Path) -> Effects {
    read_script(script, kind, root, 0)
}

fn read_script(script: &str, kind: Shell, root: &Path, depth: usize) -> Effects {
    let mut effects = Effects::default();
    for command in shell::commands(script, kind) {
        one(&command, root, depth, &mut effects);
    }
    effects
}

fn script_text(root: &Path, path: &str) -> Option<String> {
    crate::step_read::text_inside(root, path, LARGEST)
}

fn one(command: &Command, root: &Path, depth: usize, fx: &mut Effects) {
    let started = command.script();
    if command.kind == Kind::Builtin && started == Script::NoShell && !matches!(command.program.as_str(), "test" | "[") {
        // `cd`, `export`, `echo`: nothing, but its redirections still write
        redirects(&command.args, fx);
        return;
    }
    if command.kind == Kind::Dynamic {
        fx.opaque.insert(command.program.clone());
        return;
    }
    let name = program_base(&command.program);
    let mut words: Vec<&str> = Vec::new();
    let mut it = command.args.iter();
    while let Some(arg) = it.next() {
        let arg = arg.as_str();
        if let Some(rest) = arg.strip_prefix("&>").or_else(|| arg.strip_prefix(">>")).or_else(|| arg.strip_prefix('>')) {
            let target = if rest.is_empty() { it.next().map(String::as_str) } else { Some(rest) };
            if let Some(path) = target.and_then(|t| path_of(t, false)) {
                fx.write(path);
            }
        } else if let Some(rest) = arg.strip_prefix('<') {
            let target = if rest.is_empty() { it.next().map(String::as_str) } else { Some(rest) };
            if let Some(path) = target.and_then(|t| path_of(t, true)) {
                fx.read(path);
            }
        } else {
            words.push(arg);
        }
    }
    let plain = |strict: bool| -> Vec<String> { words.iter().filter_map(|w| path_of(w, strict)).collect() };
    if command.program.contains('/') && path_of(&command.program, true).is_some() {
        // a script of the checkout, started by its path
        let path = path_of(&command.program, true).unwrap_or_default();
        script(&path, "", root, depth, fx);
        return;
    }
    if WRITERS.contains(&name) {
        // `chmod +x file`: the first word that is not an option is the mode
        let mut items: Vec<&str> = words.clone();
        if matches!(name, "chmod" | "chown") {
            if let Some(at) = items.iter().position(|w| !w.starts_with('-')) {
                items.remove(at);
            }
        }
        for p in items.iter().filter_map(|w| path_of(w, false)) {
            fx.write(p);
        }
    } else if COPIERS.contains(&name) {
        let paths = plain(false);
        if let Some((last, rest)) = paths.split_last() {
            for p in rest {
                fx.read(p.clone());
                if name == "mv" {
                    fx.write(p.clone());
                }
            }
            fx.write(last.clone());
        }
    } else if READERS.contains(&name) {
        for p in plain(true) {
            fx.read(p);
        }
    } else if started != Script::NoShell {
        let file = if let Script::File(file) = started { path_of(file, true) } else { None };
        match (file, started) {
            (Some(file), _) => script(&file, "sh", root, depth, fx),
            (None, Script::Text(text)) if depth < DEEPEST => fx.merge(read_script(&text, Shell::Bash, root, depth + 1)),
            // what it does is not seen here
            (None, Script::File(_) | Script::Text(_) | Script::Input | Script::NoShell) => {
                fx.opaque.insert(name.to_string());
            }
        }
    } else if INTERPRETERS.contains(&name) {
        // of `python -c '...'` nothing is said
        if let Some(file) = words.iter().find(|w| !w.starts_with('-')).and_then(|w| path_of(w, true)) {
            script(&file, name, root, depth, fx);
        }
    } else if name == "cargo" {
        let sub = words.iter().find(|w| !w.starts_with('-') && !w.starts_with('+')).copied().unwrap_or("");
        fx.read("Cargo.toml".to_string());
        fx.read("Cargo.lock".to_string());
        match sub {
            "build" | "b" | "test" | "t" | "check" | "c" | "clippy" | "doc" | "run" | "r" | "bench" | "rustc" => fx.write("target".to_string()),
            "fetch" | "update" | "vendor" | "generate-lockfile" => fx.write("Cargo.lock".to_string()),
            "fmt" | "metadata" | "tree" | "version" | "help" | "" => {}
            _ => {
                fx.opaque.insert(format!("cargo {sub}"));
            }
        }
    } else if matches!(name, "npm" | "yarn" | "pnpm") {
        let sub = words.first().copied().unwrap_or("");
        if matches!(sub, "install" | "i" | "ci" | "add") {
            fx.write("node_modules".to_string());
            fx.write("package-lock.json".to_string());
        } else {
            fx.read("package.json".to_string());
            fx.write("node_modules".to_string());
        }
    } else if name == "git" {
        let sub = words.iter().find(|w| !w.starts_with('-')).copied().unwrap_or("");
        fx.read(".git".to_string());
        if matches!(sub, "add" | "commit" | "checkout" | "switch" | "reset" | "merge" | "pull" | "fetch" | "stash" | "clean" | "rm" | "mv" | "init" | "clone" | "config" | "restore" | "rebase") {
            fx.write(".git".to_string());
        }
    } else if QUIET.contains(&name) {
    } else {
        // a program that is not known: its path arguments are read, and it may write anything
        for p in plain(true) {
            fx.read(p);
        }
        fx.opaque.insert(name.to_string());
    }
}

/// A script of the checkout started by `interpreter` (or by its path when empty).
fn script(path: &str, interpreter: &str, root: &Path, depth: usize, fx: &mut Effects) {
    fx.read(path.to_string());
    if interpreter.starts_with("python") || path.ends_with(".py") {
        // python looks for its bytecode next to the script and writes it there
        let cache = format!("{}/__pycache__", folder_of(path)).trim_start_matches('/').to_string();
        let cache = if cache.is_empty() { "__pycache__".to_string() } else { cache };
        fx.read(cache.clone());
        fx.write(cache);
        return;
    }
    if depth < DEEPEST && (matches!(interpreter, "bash" | "sh" | "") && !path.ends_with(".py")) {
        match script_text(root, path) {
            Some(text) => fx.merge(read_script(&text, Shell::Bash, root, depth + 1)),
            None => {
                fx.opaque.insert(path.to_string());
            }
        }
    }
}

fn redirects(args: &[String], fx: &mut Effects) {
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        if let Some(rest) = arg.strip_prefix("&>").or_else(|| arg.strip_prefix(">>")).or_else(|| arg.strip_prefix('>')) {
            let target = if rest.is_empty() { it.next().map(String::as_str) } else { Some(rest) };
            if let Some(path) = target.and_then(|t| path_of(t, false)) {
                fx.write(path);
            }
        }
    }
}

#[cfg(test)]
#[path = "static_reading_test.rs"]
mod tests;
