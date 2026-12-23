//! What the output of a step says about failures, whatever the exit status is.
//!
//! In a guest the exit status can lie: a tool of the store may answer 0 after a failed test, and a shell may lose a status. The lines that the
//! usual test runners and build tools print at the end of a failed run are in the log all the same. This reads the log of a step and gives the
//! first such line of each runner, and the first program that a shell or another program did not find. A line counts in the exact form of its
//! runner only: `FAILED` in a sentence is no failure.
//!
//! What a finding means is decided where the script of the step is known (`job_run.rs`, with `swallow.rs`).

use std::{
    fs::File,
    io::{self, BufRead, BufReader, Read, Seek},
    path::Path,
};

use crate::job::Printed;

/// A line is looked at up to here.
const LINE_BYTES: u64 = 16 << 10;
/// The most characters of a line that are quoted.
const QUOTED: usize = 200;

/// A line that a runner prints when something failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    /// `cargo`, `pytest`, `make`.
    pub runner: &'static str,
    /// The programs that print it, by the names a script calls them; none for a line that any program may print.
    pub programs: &'static [&'static str],
    /// As printed, without colours.
    pub line: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Said {
    /// The first line of each runner, in the order of the log.
    pub failures: Vec<Failure>,
    /// The first program that was not found.
    pub missing: Option<String>,
    /// The first greeting of an interpreter that took the script on its input for a person: it prints an error, goes on with the next line
    /// and ends with 0, so its status says nothing.
    pub interactive: Option<String>,
}

/// What came of reading the log of a step.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Heard {
    /// The log was read to its end.
    Whole(Said),
    /// The log is not there, or reading it broke off, and why: a failure can stand in it that nobody saw.
    Unread(String),
}

struct Runner {
    name: &'static str,
    programs: &'static [&'static str],
    /// The line without colours, and the one before it.
    says: fn(&str, &str) -> bool,
}

static RUNNERS: [Runner; 19] = [
    Runner { name: "cargo", programs: &["cargo", "cross", "cargo-nextest"], says: cargo },
    Runner { name: "go", programs: &["go", "gotestsum"], says: go },
    Runner { name: "pytest", programs: &["pytest", "py.test", "python", "python3", "tox", "nox", "uv", "poetry"], says: pytest },
    Runner { name: "unittest", programs: &["python", "python3", "tox", "nox", "uv", "poetry"], says: unittest },
    Runner { name: "jest", programs: NODE, says: jest },
    Runner { name: "vitest", programs: NODE, says: vitest },
    Runner { name: "mocha", programs: NODE, says: mocha },
    Runner { name: "node --test", programs: NODE, says: node_test },
    Runner { name: "npm", programs: NODE, says: npm },
    Runner { name: "TAP", programs: &[], says: tap },
    Runner { name: "phpunit", programs: &["phpunit", "php", "composer", "pest"], says: phpunit },
    Runner { name: "make", programs: &["make", "gmake", "cmake"], says: make },
    Runner { name: "ninja", programs: &["ninja", "cmake", "meson"], says: ninja },
    Runner { name: "ctest", programs: &["ctest", "cmake", "make", "ninja"], says: ctest },
    Runner { name: "rspec or minitest", programs: &["ruby", "rake", "bundle", "rspec", "rails"], says: ruby },
    Runner { name: "gradle or maven", programs: &["gradle", "gradlew", "mvn", "mvnw", "java"], says: java },
    Runner { name: "dotnet", programs: &["dotnet"], says: dotnet },
    Runner { name: "a wasm trap", programs: &[], says: trap },
    Runner { name: "a panic of the engine", programs: &[], says: engine_panic },
];
static NODE: &[&str] = &["node", "npm", "npx", "yarn", "pnpm", "bun", "deno", "jest", "vitest", "mocha", "tap", "corepack"];

/// Whether `text` has a number other than 0 in front of one of the `words`, as in `3 failed`.
fn counted(text: &str, words: &[&str]) -> bool {
    let mut before = "";
    for word in text.split(|c: char| c.is_whitespace() || ",;()|=".contains(c)).filter(|word| !word.is_empty()) {
        if words.contains(&word) && before.bytes().any(|b| b != b'0') && before.bytes().all(|b| b.is_ascii_digit()) {
            return true;
        }
        before = word;
    }
    false
}

/// Whether `text` has a number other than 0 behind `label`, as in `Failures: 2`.
fn labelled(text: &str, label: &str) -> bool {
    let Some((_, rest)) = text.split_once(label) else { return false };
    let number: String = rest.trim_start().chars().take_while(char::is_ascii_digit).collect();
    number.bytes().any(|b| b != b'0')
}

fn cargo(line: &str, _: &str) -> bool {
    let Some(rest) = line.strip_prefix("error: ") else { return line.starts_with("test result: FAILED. ") };
    let targets = rest.split_once(' ').is_some_and(|(count, rest)| count.bytes().all(|b| b.is_ascii_digit()) && (rest.starts_with("target failed:") || rest.starts_with("targets failed:")));
    targets
        || ["test failed, to rerun", "doctest failed, to rerun", "bench failed, to rerun", "test run failed", "could not compile `"].iter().any(|start| rest.starts_with(start))
}

fn go(line: &str, before: &str) -> bool {
    // `# package` and then `./a.go:5:2: ...`: what `go build` and `go vet` found
    let place = |line: &str| {
        let mut parts = line.strip_prefix("vet: ").unwrap_or(line).splitn(4, ':');
        let (file, row, column) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""), parts.next().unwrap_or(""));
        let number = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
        file.ends_with(".go") && !file.contains(' ') && number(row) && number(column)
    };
    line.trim_start().starts_with("--- FAIL: ")
        || line.starts_with("FAIL\t")
        || line == "FAIL"
        || (line.starts_with('{') && line.contains("\"Action\":\"fail\"") && line.contains("\"Package\":"))
        || (before.starts_with("# ") && place(line))
}

fn pytest(line: &str, _: &str) -> bool {
    let line = line.trim_matches(|c| c == '=' || c == ' ');
    let node = |rest: &str| rest.split_whitespace().next().is_some_and(|name| name.contains(".py::") || name.ends_with(".py"));
    if line.strip_prefix("FAILED ").or_else(|| line.strip_prefix("ERROR ")).is_some_and(node) {
        return true;
    }
    // `1 failed, 3 passed in 0.12s`, `2 errors in 1.00s (0:00:01)`
    let Some((counts, time)) = line.rsplit_once(" in ") else { return false };
    let seconds = time.split(' ').next().and_then(|time| time.strip_suffix('s')).is_some_and(|time| time.parse::<f64>().is_ok());
    let begins = counts.bytes().next().is_some_and(|b| b.is_ascii_digit());
    seconds && begins && counted(counts, &["failed", "error", "errors"])
}

fn unittest(line: &str, _: &str) -> bool {
    line.strip_prefix("FAILED (").is_some_and(|rest| rest.ends_with(')') && rest.contains('='))
}

fn jest(line: &str, _: &str) -> bool {
    let line = line.trim_start();
    (line.starts_with("Tests:") || line.starts_with("Test Suites:")) && counted(line, &["failed"])
}

fn vitest(line: &str, _: &str) -> bool {
    let line = line.trim_start();
    (line.starts_with("Tests  ") || line.starts_with("Test Files  ")) && counted(line, &["failed"])
}

fn mocha(line: &str, _: &str) -> bool {
    line.starts_with("  ") && line.trim().strip_suffix(" failing").is_some_and(|count| count.bytes().all(|b| b.is_ascii_digit()) && count != "0")
}

fn node_test(line: &str, _: &str) -> bool {
    line.strip_prefix("# fail ").or_else(|| line.strip_prefix("\u{2139} fail ")).is_some_and(|count| count.bytes().all(|b| b.is_ascii_digit()) && count != "0" && !count.is_empty())
}

fn npm(line: &str, _: &str) -> bool {
    line.starts_with("npm ERR! ")
        || line == "npm ERR!"
        || line.starts_with("npm error ")
        || (line.trim_start().starts_with("ELIFECYCLE") && line.contains("Command failed"))
        || line.starts_with("error Command failed with exit code ")
}

fn tap(line: &str, _: &str) -> bool {
    let Some(rest) = line.trim_start().strip_prefix("not ok") else { return false };
    let upper = rest.to_ascii_uppercase();
    (rest.is_empty() || rest.starts_with(' ')) && !upper.contains("# TODO") && !upper.contains("# SKIP")
}

fn phpunit(line: &str, _: &str) -> bool {
    line == "FAILURES!" || line == "ERRORS!" || (line.starts_with("Tests: ") && line.contains(", Assertions: ") && (labelled(line, "Failures: ") || labelled(line, "Errors: ")))
}

fn make(line: &str, _: &str) -> bool {
    let Some((head, _)) = line.split_once(": *** ") else { return false };
    let head = head.split('[').next().unwrap_or(head);
    // `Makefile:3: *** missing separator.  Stop.`
    let place = || head.rsplit_once(':').is_some_and(|(_, row)| !row.is_empty() && row.bytes().all(|b| b.is_ascii_digit())) && line.ends_with("Stop.");
    matches!(head.rsplit('/').next(), Some("make" | "gmake")) || place()
}

fn ninja(line: &str, _: &str) -> bool {
    ["ninja: build stopped: ", "ninja: error: ", "ninja: fatal: "].iter().any(|start| line.starts_with(start))
}

fn ctest(line: &str, _: &str) -> bool {
    line.split_once("% tests passed, ").is_some_and(|(_, rest)| rest.contains(" failed out of ") && !rest.starts_with("0 "))
}

fn ruby(line: &str, _: &str) -> bool {
    let words = ["failure", "failures", "failures,", "error", "errors"];
    let rspec = line.contains(" examples, ") || line.contains(" example, ");
    let minitest = (line.contains(" runs, ") || line.contains(" tests, ")) && line.contains(" assertions, ");
    line.bytes().next().is_some_and(|b| b.is_ascii_digit()) && (rspec || minitest) && counted(line, &words)
}

fn java(line: &str, _: &str) -> bool {
    line == "FAILURE: Build failed with an exception." || line.starts_with("BUILD FAILED in ") || line == "[INFO] BUILD FAILURE" || line == "[ERROR] BUILD FAILURE"
}

fn dotnet(line: &str, _: &str) -> bool {
    line.starts_with("Failed!  - Failed: ")
}

/// The traps of a guest, in the words of the engine. `RuntimeError: ` alone is a line of Python.
fn trap(line: &str, _: &str) -> bool {
    static TRAPS: [&str; 12] = [
        "unreachable", "out of bounds memory access", "out of bounds table access", "call stack exhausted", "stack overflow", "indirect call type mismatch",
        "indirect call to null", "uninitialized element", "undefined element", "integer divide by zero", "integer overflow", "invalid conversion to integer",
    ];
    // `RuntimeError: unreachable`, and `Thread 20 of process 3 failed with runtime error: RuntimeError: unreachable`
    let Some((head, rest)) = line.split_once("RuntimeError: ") else { return false };
    let engine = head.trim().is_empty() || head.trim() == "error:" || (head.starts_with("Thread ") && head.ends_with(" failed with runtime error: "));
    engine && TRAPS.iter().any(|trap| rest.strip_prefix(trap).is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', ':'])))
}

/// A panic in the code of the engine: the message of Rust with a place in the sources of Wasmer. A panic of a program of the step names its own.
fn engine_panic(line: &str, _: &str) -> bool {
    if line.starts_with("wasmer host panic [") {
        return true;
    }
    let place = line.strip_prefix("thread '").and_then(|rest| rest.split_once("panicked at ")).map(|(_, place)| place);
    place.is_some_and(|place| ["lib/wasix/", "lib/wasi/", "lib/vm/", "lib/api/", "lib/virtual-"].iter().any(|start| place.starts_with(start)) || place.contains("/wasmer-") || place.contains("/wasmer/"))
}

/// The greeting of an interactive interpreter: the line of Python and of Node with the hint for help, the ones of Lua and sqlite3.
fn greeting(line: &str) -> bool {
    line.starts_with("Type \"help\", \"copyright\", \"credits\"")
        || (line.starts_with("Welcome to Node.js v") && line.ends_with('.'))
        || (line.starts_with("Lua 5.") && line.contains("Copyright (C)") && line.contains("Lua.org"))
        || line == "Enter \".help\" for usage hints."
}

/// A name that can be the one of a program: no path, no space.
fn program(name: &str) -> Option<String> {
    let name = name.trim().trim_matches(['\'', '"', '`', '\u{2018}', '\u{2019}']);
    let fits = (1..=80).contains(&name.len()) && name.chars().all(|c| c.is_ascii_alphanumeric() || "_-+.[".contains(c));
    fits.then(|| name.to_string())
}

/// The program that this line says was not found, in the words of bash, dash, the programs that start others, and Python.
fn not_found(line: &str) -> Option<String> {
    static STARTERS: [&str; 6] = ["env: ", "xargs: ", "nice: ", "find: ", "timeout: failed to run command ", "nohup: failed to run command "];
    if let Some(head) = line.strip_suffix(": command not found") {
        // `x.sh: line 3: git: command not found`
        let (place, name) = head.rsplit_once(": ")?;
        let row = place.rsplit_once(": line ").map_or("", |(_, row)| row);
        return if !row.is_empty() && row.bytes().all(|b| b.is_ascii_digit()) { program(name) } else { None };
    }
    if let Some(head) = line.strip_suffix(": not found") {
        // `x.sh: 3: git: not found`
        let (place, name) = head.rsplit_once(": ")?;
        let row = place.rsplit_once(": ").map_or("", |(_, row)| row);
        return if !row.is_empty() && row.bytes().all(|b| b.is_ascii_digit()) { program(name) } else { None };
    }
    if let Some(head) = line.strip_suffix(": No such file or directory") {
        return STARTERS.iter().find_map(|start| head.strip_prefix(start)).and_then(program);
    }
    // the same words name a file that is not there: only a program that a tool of the store has counts
    let (_, name) = line.split_once("FileNotFoundError: [Errno ")?.1.split_once("] No such file or directory: ")?;
    program(name).filter(|name| crate::catalogue::Catalogue::name_for(name).is_some())
}

/// A line without colours and other marks of a terminal, and without its end.
fn plain(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            if !c.is_control() || c == '\t' {
                out.push(c);
            }
            continue;
        }
        // `ESC [ ... letter`, `ESC ] ... BEL`
        match chars.next() {
            Some('[') => while chars.next().is_some_and(|c| !('@'..='~').contains(&c)) {},
            Some(']') => while chars.next().is_some_and(|c| c != '\u{7}') {},
            _ => {}
        }
    }
    out.truncate(out.trim_end().len());
    out
}

impl Said {
    fn line(&mut self, line: &str, before: &str) {
        if self.missing.is_none() {
            self.missing = not_found(line);
        }
        if self.interactive.is_none() && greeting(line) {
            self.interactive = Some(line.to_string());
        }
        for runner in &RUNNERS {
            if (runner.says)(line, before) && !self.failures.iter().any(|known| known.runner == runner.name) {
                let line = line.trim();
                let quoted = if line.chars().count() > QUOTED { format!("{}...", line.chars().take(QUOTED).collect::<String>()) } else { line.to_string() };
                self.failures.push(Failure { runner: runner.name, programs: runner.programs, line: quoted });
            }
        }
    }

    /// Reads the lines of `from` to the end. The first piece of a line that runs on is looked at, and a line that is written over (`\r`) in each
    /// state.
    fn take(&mut self, from: impl Read) -> io::Result<()> {
        let mut from = BufReader::new(from);
        let (mut piece, mut before, mut fresh) = (Vec::new(), String::new(), true);
        loop {
            piece.clear();
            if (&mut from).take(LINE_BYTES).read_until(b'\n', &mut piece)? == 0 {
                return Ok(());
            }
            if fresh {
                for state in String::from_utf8_lossy(&piece).trim_end_matches(['\n', '\r']).split('\r') {
                    let line = plain(state);
                    self.line(&line, &before);
                    before = line;
                }
            }
            fresh = piece.ends_with(b"\n");
        }
    }
}

/// What the whole log says.
pub fn read(log: &Path) -> Heard {
    read_in(log, &Printed::NotKnown)
}

/// What the program of a job says in its part of the log.
pub fn read_in(log: &Path, printed: &Printed) -> Heard {
    let mut said = Said::default();
    let part = || -> io::Result<io::Take<File>> {
        let mut file = File::open(log)?;
        let within = printed.within(file.metadata()?.len());
        file.seek(io::SeekFrom::Start(within.start))?;
        Ok(file.take(within.end - within.start))
    };
    match part().and_then(|part| said.take(part)) {
        Ok(()) => Heard::Whole(said),
        Err(why) => Heard::Unread(format!("the output cannot be read: {}", crate::fsio::io_error(log, &why))),
    }
}

#[cfg(test)]
#[path = "said_test.rs"]
mod tests;
