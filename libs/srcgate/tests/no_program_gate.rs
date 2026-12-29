//! Gate: `core/` and `layout/` start no program.
//!
//! These two crates are the part of azul that also runs in a browser, in a sandbox and in a test without a screen. A program that they
//! start would run there too, with whatever a document or a file name puts into its arguments. So they ask through a function that the
//! shell in `dll/` hands them (`azul_core::opener::install`, `native_dialog::install`, `telemetry::install_panic_hook`), and `dll/` has
//! the start with its time limit.
//!
//! The list of exceptions is empty and stays empty. Tests are not read: they may start a program to measure it.

use azul_srcgate::{calls, idents, strings, Budget, Gate, Located, Orphans, Root, Rule};

const ROOTS: &[Root] = &[
    Root {
        dir: "core/src",
        min_files: 40,
    },
    Root {
        dir: "layout/src",
        min_files: 200,
    },
];

/// The functions of the systems that start a program or hand a target to one, under the names that they have in every binding.
const STARTERS: &[&str] = &[
    "fork",
    "vfork",
    "execv",
    "execve",
    "execvp",
    "execvpe",
    "execl",
    "execlp",
    "execle",
    "fexecve",
    "popen",
    "posix_spawn",
    "posix_spawnp",
    "CreateProcessW",
    "CreateProcessA",
    "ShellExecuteW",
    "ShellExecuteExW",
    "WinExec",
    "NSTask",
    "LSOpenCFURLRef",
];

/// Each place that names the `Command` of `std::process`: the path itself, a list of imports, a glob, and another name for the module.
fn std_command(t: &[Located]) -> Vec<usize> {
    let is = |at: usize, name: &str| t.get(at).is_some_and(|x| x.tok.is_ident(name));
    let punct = |at: usize, c: char| t.get(at).is_some_and(|x| x.tok.is_punct(c));
    (0..t.len())
        .filter(|&i| is(i, "process"))
        .filter(|&i| {
            if is(i + 1, "as") {
                return true;
            }
            if !(punct(i + 1, ':') && punct(i + 2, ':')) {
                return false;
            }
            let listed = punct(i + 3, '{') && (i + 4..t.len()).take_while(|&at| !punct(at, '}')).any(|at| is(at, "Command"));
            is(i + 3, "Command") || punct(i + 3, '*') || listed
        })
        .map(|i| t[i].line)
        .collect()
}

fn starters(t: &[Located]) -> Vec<usize> {
    let mut lines: Vec<usize> = STARTERS.iter().flat_map(|name| idents(t, name)).collect();
    lines.extend(strings(t, |text| STARTERS.contains(&text.trim_end_matches('\0'))));
    lines.extend(calls(t, "libc::system"));
    lines
}

fn rules() -> Vec<Rule> {
    vec![
        Rule::new(
            "std-command",
            std_command,
            &[
                "let out = std::process::Command::new(\"dpkg\").output();",
                "use std::process::{Child, Command};",
                "use std::process::*;",
                "use std::process as p;",
                "process::Command::new(exe).spawn();",
            ],
            &[
                "std::process::exit(1);",
                "let id = std::process::id();",
                "use std::process::{exit, id};",
                "let kind = RibbonFileMenuEventKind::Command;",
                "let process = Command { id: 1 };",
            ],
        ),
        Rule::new(
            "start-function",
            starters,
            &[
                "unsafe { libc::fork() };",
                "unsafe { libc::system(c.as_ptr()) };",
                "let start = lib.get(\"ShellExecuteW\");",
                "posix_spawnp(&mut pid, name, null, null, argv, envp);",
            ],
            &[
                "let system = system(style);",
                "let style = libc::uname(&mut name);",
                "let text = \"a fork in the road\";",
            ],
        ),
    ]
}

#[test]
fn core_and_layout_start_no_program() {
    Gate {
        name: "core and layout start no program",
        roots: ROOTS,
        rules: rules(),
        budget: Budget(&[]),
        orphans: Orphans::Ignore,
    }
    .run();
}
