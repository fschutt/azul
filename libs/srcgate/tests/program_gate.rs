//! Gate: one crate starts other programs, `libs/run-program`.
//!
//! Many places of this tree called `std::process::Command` by themselves, and each forgot something else: the time limit (a `git` that asks for a
//! password never ends), the second output (a program that fills its error output waits forever while we read the first one), or what the program had
//! started (it goes on after the end). `azlin_run_program::Run` does all of this, and asks each caller for the environment and the time limit.
//!
//! `program_starts.txt` beside this file is the register of the places that are left: one line for each file, with the number of its starts. The number
//! only falls. A start more than the register says is an error that names the line. A start less is one too, until the lower number is written down:
//!
//! ```text
//! cargo test -p azlin-srcgate --test program_gate -- --ignored
//! ```
//!
//! A line with a reason behind `|` is a file that keeps its starts, for example the one that becomes the other program by `exec`.
//!
//! What counts as a start: `Command::new` where `Command` is that of the standard library, also under another name, and the functions of the system
//! that start a program (`execv`, `posix_spawn`, `CreateProcessW`, `ShellExecuteW`). Tests are not read.

use std::{collections::BTreeMap, path::Path};

use azul_srcgate::{calls, files, hits, self_test, workspace, Hit, Located, Orphans, Root, Rule, Tok};

static REGISTER: &str = "libs/srcgate/tests/program_starts.txt";

static ROOTS: &[Root] = &[
    Root { dir: "apps", min_files: 500 },
    Root { dir: "core", min_files: 20 },
    Root { dir: "css", min_files: 5 },
    Root { dir: "dll", min_files: 100 },
    Root { dir: "doc", min_files: 20 },
    Root { dir: "doc/aztest", min_files: 1 },
    Root { dir: "iso/azworker", min_files: 2 },
    Root { dir: "iso/crates", min_files: 50 },
    Root { dir: "layout", min_files: 50 },
    Root { dir: "libs", min_files: 500 },
    Root { dir: "libs/azci-tools", min_files: 1 },
    Root { dir: "scripts/ci/ssh_phone_proof", min_files: 1 },
    Root { dir: "webrender/api", min_files: 5 },
    Root { dir: "webrender/build", min_files: 1 },
    Root { dir: "webrender/core", min_files: 40 },
    Root { dir: "webrender/glyph", min_files: 1 },
];

/// Packages that no gate reads for starts, by the beginning of their folder.
static LEFT_OUT: &[(&str, &str)] = &[
    ("css/tests/", "what the generator writes, compared as text"),
    ("examples/rust", "each file is a small program of its own that shows the API"),
    ("libs/azci-tools/experiments/", "measurements that a person starts by hand"),
    ("libs/azci-tools/patches-wasix-rustc/", "patches for the code of others"),
    ("libs/azci/regress/", "repositories that tests build"),
    ("libs/localai/bench", "a measurement that a person starts by hand"),
    ("scripts/site_screens/samples/", "text that a picture shows"),
    ("tests", "tests only"),
    ("webrender/swgl", "a draft that is not built: some of its modules have no file"),
];

/// The functions of the system that start a program or become it.
static OF_THE_SYSTEM: &[&str] = &[
    "execl", "execle", "execlp", "execv", "execve", "execvp", "execvpe", "fexecve", "popen", "posix_spawn", "posix_spawnp", "vfork", "CreateProcessA",
    "CreateProcessAsUserW", "CreateProcessW", "CreateProcessWithLogonW", "CreateProcessWithTokenW", "ShellExecuteA", "ShellExecuteExW", "ShellExecuteW",
    "WinExec",
];

/// The word that stands `back` tokens before `at`.
fn word(t: &[Located], at: usize, back: usize) -> Option<&str> {
    t.get(at.checked_sub(back)?)?.tok.ident()
}

fn mark(t: &[Located], at: usize, back: usize, mark: char) -> bool {
    at.checked_sub(back).and_then(|k| t.get(k)).is_some_and(|x| x.tok.is_punct(mark))
}

/// The word before the `::` that `at` stands behind: `process` for `Command` in `process::Command`, and also in `process::{Child, Command}`.
fn module_of(t: &[Located], at: usize) -> Option<&str> {
    if mark(t, at, 1, ':') && mark(t, at, 2, ':') {
        return word(t, at, 3);
    }
    let mut depth = 0;
    for k in (0..at).rev() {
        match t[k].tok {
            Tok::Punct(';') => return None,
            Tok::Punct('}') => depth += 1,
            Tok::Punct('{') if depth > 0 => depth -= 1,
            Tok::Punct('{') => return if mark(t, k, 1, ':') && mark(t, k, 2, ':') { word(t, k, 3) } else { None },
            Tok::Punct(_) | Tok::Ident(_) | Tok::Str(_) => {}
        }
    }
    None
}

/// The names under which this file knows the `Command` of the standard library, or could know it.
///
/// `Command` alone counts unless the file says that it is another one, with `use clap::Command` or `enum Command`: a file can also get it from the
/// module above, by `use super::*`.
fn names(t: &[Located]) -> Vec<&str> {
    let (mut names, mut is_the_one, mut is_another) = (Vec::new(), false, false);
    for at in 0..t.len() {
        if !t[at].tok.is_ident("Command") {
            continue;
        }
        let module = module_of(t, at);
        let new_name = if t.get(at + 1).is_some_and(|x| x.tok.is_ident("as")) { t.get(at + 2).and_then(|x| x.tok.ident()) } else { None };
        let is_made_here = ["enum", "struct", "type"].into_iter().any(|kind| word(t, at, 1) == Some(kind));
        let is_a_path = t.get(at + 1).is_some_and(|x| x.tok.is_punct(':'));
        match (module, new_name) {
            (Some("process"), Some(name)) => names.push(name),
            (Some("process"), None) => is_the_one |= !is_a_path,
            (Some(_), None) => is_another |= !is_a_path,
            (Some(_), Some(_)) => {}
            (None, _) => is_another |= is_made_here,
        }
    }
    if is_the_one || !is_another {
        names.push("Command");
    }
    names
}

fn starts(t: &[Located]) -> Vec<usize> {
    let names = names(t);
    let mut found: Vec<usize> = OF_THE_SYSTEM.iter().flat_map(|name| calls(t, name).into_iter().chain(calls(t, &format!("libc::{name}")))).collect();
    for at in 0..t.len() {
        if !t[at].tok.is_ident("new") || !mark(t, at, 1, ':') || !mark(t, at, 2, ':') {
            continue;
        }
        let Some(name) = word(t, at, 3) else { continue };
        let is_one = match module_of(t, at - 3).filter(|_| mark(t, at, 4, ':')) {
            Some(module) => name == "Command" && module == "process",
            None => names.contains(&name),
        };
        if is_one {
            found.push(t[at].line);
        }
    }
    found.sort_unstable();
    found
}

fn rules() -> Vec<Rule> {
    vec![Rule::new(
        "starts a program",
        starts,
        &[
            "std::process::Command::new(\"git\").output()",
            "use std::process::{Child, Command}; Command::new(\"git\")",
            "Command::new(program)",
            "use std::process::Command as Process; Process::new(\"git\")",
            "use std::{io, process::{Command as Process, Stdio}}; Process::new(\"git\")",
            "names.map(Command::new)",
            "use tokio::process::Command; Command::new(\"git\")",
            "use crate::keys::Command as Key; use std::process::Command as Process; Process::new(\"git\")",
            "use std::process::Command; fn on(key: crate::keys::Command) {} Command::new(\"git\")",
            "unsafe { libc::execv(path, words) }",
            "unsafe { CreateProcessW(name) }",
        ],
        &[
            "use clap::Command; Command::new(\"azctl\")",
            "use clap::{Arg, Command}; Command::new(\"azctl\")",
            "clap::Command::new(\"azctl\")",
            "enum Command { New } Command::new()",
            "use crate::command_bar::{Args, Command as Row}; Row::new(\"Save\")",
            "Run::new(Program::on_path(\"git\"), words, env, time)",
            "let popen = 1; let text = \"execv(\";",
        ],
    )]
}

/// One line of the register.
#[derive(Debug, PartialEq, Eq)]
struct Row {
    file: String,
    count: usize,
    /// Why the file keeps its starts. `None`: they move to `libs/run-program`.
    stays: Option<String>,
}

fn register(text: &str) -> Result<Vec<Row>, String> {
    let lines = text.lines().map(str::trim).filter(|line| !line.is_empty() && !line.starts_with('#'));
    let rows = lines.map(|line| {
        let (place, reason) = line.split_once('|').map_or((line, None), |(place, reason)| (place.trim(), Some(reason.trim().to_string())));
        let (count, file) = place.split_once(' ').ok_or_else(|| format!("no count and file: {line}"))?;
        let count = count.parse().ok().filter(|count| *count > 0).ok_or_else(|| format!("no count above 0: {line}"))?;
        if reason.as_ref().is_some_and(String::is_empty) {
            return Err(format!("no reason behind `|`: {line}"));
        }
        Ok(Row { file: file.trim().to_string(), count, stays: reason })
    });
    let rows = rows.collect::<Result<Vec<_>, String>>()?;
    match rows.windows(2).find(|two| two[0].file >= two[1].file) {
        Some(two) => Err(format!("the files stand in the order of the alphabet, each once: {} and {}", two[0].file, two[1].file)),
        None => Ok(rows),
    }
}

fn by_file(hits: &[Hit]) -> BTreeMap<&str, Vec<&Hit>> {
    let mut files: BTreeMap<&str, Vec<&Hit>> = BTreeMap::new();
    for hit in hits {
        files.entry(&hit.rel).or_default().push(hit);
    }
    files
}

/// The files with more starts than their line allows, each with its places.
fn too_many(rows: &[Row], hits: &[Hit]) -> Vec<String> {
    let allowed = |file: &str| rows.iter().find(|row| row.file == file).map_or(0, |row| row.count);
    let more = by_file(hits).into_iter().filter(|(file, hits)| hits.len() > allowed(file));
    more.map(|(file, hits)| {
        let places: String = hits.iter().map(|hit| format!("\n    line {}: {}", hit.line, hit.text)).collect();
        format!("{file}: it has {} starts of its own, and the register allows {}:{places}", hits.len(), allowed(file))
    })
    .collect()
}

/// The lines whose number is higher than what the file has.
fn too_high(rows: &[Row], hits: &[Hit]) -> Vec<String> {
    let files = by_file(hits);
    let lower = rows.iter().map(|row| (row, files.get(row.file.as_str()).map_or(0, Vec::len))).filter(|(row, count)| *count < row.count);
    lower.map(|(row, count)| format!("{}: the register says {}, and {count} are left", row.file, row.count)).collect()
}

static USE_THIS: &str = "Start it with `azlin_run_program::Run` (libs/run-program/src/lib.rs has an example at its top): it asks for the environment and a time \
                         limit, reads both outputs, and ends what the program started.";
static WRITE_IT: &str = "That is good. Write the lower number down: cargo test -p azlin-srcgate --test program_gate -- --ignored";

fn starts_of_the_workspace() -> Vec<Hit> {
    let base = workspace();
    let read = files(&base, ROOTS, Orphans::Ignore).unwrap_or_else(|wrong| panic!("{}", wrong.join("\n")));
    let mut unread = Vec::new();
    packages(&base, &base, &mut unread);
    unread.retain(|package| !LEFT_OUT.iter().any(|(folder, _)| package.starts_with(folder)) && !package.ends_with("/fuzz"));
    unread.retain(|package| !read.iter().any(|file| file.rel.starts_with(&format!("{package}/"))));
    assert!(unread.is_empty(), "packages that this gate does not read; add them to ROOTS: {unread:?}");
    hits(&read, &rules())
}

/// The folders with a package, from the top of the workspace.
fn packages(base: &Path, folder: &Path, out: &mut Vec<String>) {
    let entries = std::fs::read_dir(folder).unwrap_or_else(|e| panic!("{}: {e}", folder.display()));
    for entry in entries.map(|entry| entry.unwrap_or_else(|e| panic!("{}: {e}", folder.display()))) {
        let (path, name) = (entry.path(), entry.file_name());
        // a link can lead out of the tree
        let is_folder = entry.file_type().is_ok_and(|kind| kind.is_dir());
        if is_folder && name != "target" && name != "node_modules" && !name.to_string_lossy().starts_with('.') {
            packages(base, &path, out);
        } else if name == "Cargo.toml" && std::fs::read_to_string(&path).is_ok_and(|text| text.lines().any(|line| line.trim() == "[package]")) {
            let package = folder.strip_prefix(base).unwrap_or(folder).to_string_lossy().replace('\\', "/");
            if !package.is_empty() {
                out.push(package);
            }
        }
    }
}

fn read_register() -> String {
    std::fs::read_to_string(workspace().join(REGISTER)).unwrap_or_else(|e| panic!("{REGISTER}: {e}"))
}

#[test]
fn no_place_starts_a_program_by_itself_that_did_not_do_so_before() {
    self_test(&rules());
    let rows = register(&read_register()).unwrap_or_else(|wrong| panic!("{REGISTER}: {wrong}"));
    let hits = starts_of_the_workspace();
    let (more, fewer) = (too_many(&rows, &hits), too_high(&rows, &hits));
    assert!(more.is_empty(), "\n{}\n{USE_THIS}", more.join("\n"));
    assert!(fewer.is_empty(), "\n{}\n{WRITE_IT}", fewer.join("\n"));
    let move_on = || rows.iter().filter(|row| row.stays.is_none());
    println!("{} starts in {} files are still to move to libs/run-program", move_on().map(|row| row.count).sum::<usize>(), move_on().count());
}

/// Writes lower numbers into the register, and takes out the lines of files that start no program any more. It never writes a higher number.
#[test]
#[cfg_attr(not(feature = "tests-by-hand"), ignore = "it changes program_starts.txt; start it by hand after a start has moved")]
fn write_the_lower_numbers() {
    let text = read_register();
    let rows = register(&text).unwrap_or_else(|wrong| panic!("{REGISTER}: {wrong}"));
    let hits = starts_of_the_workspace();
    let files = by_file(&hits);
    let kept = text.lines().filter_map(|line| {
        // a comment and an empty line hold no row
        let row = register(line).ok().and_then(|mut rows| rows.pop());
        let Some(row) = row else { return Some(line.to_string()) };
        let count = files.get(row.file.as_str()).map_or(0, Vec::len).min(row.count);
        let reason = row.stays.as_ref().map(|reason| format!(" | {reason}")).unwrap_or_default();
        (count > 0).then(|| format!("{count} {}{reason}", row.file))
    });
    let text: String = kept.map(|line| line + "\n").collect();
    std::fs::write(workspace().join(REGISTER), text).unwrap_or_else(|e| panic!("{REGISTER}: {e}"));
    let more = too_many(&rows, &hits);
    assert!(more.is_empty(), "\n{}\n{USE_THIS}", more.join("\n"));
}

#[test]
fn the_register_is_judged_in_both_directions() {
    let hit = |rel: &str, line| Hit { rel: rel.to_string(), line, rule: String::new(), text: String::from("Command::new(\"git\")") };
    let rows = register("# a comment\n2 a.rs\n1 b.rs | it becomes the other program\n").unwrap();
    assert_eq!(rows[1], Row { file: "b.rs".to_string(), count: 1, stays: Some("it becomes the other program".to_string()) });
    let as_written = [hit("a.rs", 1), hit("a.rs", 2), hit("b.rs", 3)];
    assert!(too_many(&rows, &as_written).is_empty() && too_high(&rows, &as_written).is_empty());
    let new_file = [&as_written[..], &[hit("c.rs", 9)]].concat();
    assert!(too_many(&rows, &new_file)[0].starts_with("c.rs: it has 1 starts of its own, and the register allows 0:\n    line 9"));
    let one_more = [&as_written[..], &[hit("b.rs", 7)]].concat();
    assert_eq!(too_many(&rows, &one_more).len(), 1);
    assert_eq!(too_high(&rows, &as_written[1..]), ["a.rs: the register says 2, and 1 are left"]);
}

#[test]
fn a_line_that_cannot_be_read_is_an_error() {
    for wrong in ["a.rs", "0 a.rs", "x a.rs", "1 a.rs |", "1 b.rs\n1 a.rs", "1 a.rs\n1 a.rs"] {
        assert!(register(wrong).is_err(), "{wrong}");
    }
}
