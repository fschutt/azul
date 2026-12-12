//! The command lines AzCode starts: check, build, test, run, format, lint for Rust and Go.
//!
//! `command_for` is a pure function. It gives a program, its arguments and the parser format of its
//! output (`diag::Format`). AzCode spawns the program without a shell, in `cwd` (or in the project
//! folder when `cwd` is `None`), and feeds the output lines to `diag::LineParser`.
//!
//! The Rust commands:
//! - `check`, `build` and `lint` (clippy) get `--message-format=json`, format `CargoJson`; `test`,
//!   `bench` and `run` are read as `CargoTestText`.
//! - `doc`, `fmt` and `clean` are plain text.
//! - A cargo command gets the variable `CARGO_TERM_COLOR=never`.
//!
//! The Go commands: `check` and `vet` are `go vet`, `test` is `go test` (no `-v`, no `-json`,
//! format `GoTestText`), `lint` is `golangci-lint run --out-format json`.
//!
//! A combination that does not exist (`Vet` for Rust, `Example` for Go) is `Unsupported`.

use crate::diag::Format;

/// The language of the project a command runs in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ProjectKind {
    Rust,
    Go,
}

/// What to run. `Lint` is clippy for Rust and golangci-lint for Go. `Vet` is Go only.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CommandKind {
    Check,
    Build,
    Test,
    Run,
    Vet,
    Lint,
    Fmt,
    Doc,
    Bench,
    Clean,
}

/// Which cargo target a test belongs to. It decides the flag: `--lib`, `--bin NAME`,
/// `--example NAME`, `--test NAME` (an integration test file in `tests/`).
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum CargoTarget {
    /// No flag: all targets that have tests (for a build command: `--tests`).
    #[default]
    Any,
    Lib,
    Bin(String),
    Example(String),
    IntegrationTest(String),
}

/// One test, or the tests of one module.
///
/// Rust: `path` is the module path and `name` the function (`["tab", "tests"]` and `"adds"`). With an
/// empty `name` the filter is the module path with a trailing `::` (the tests of a file). With
/// `exact` the run gets `-- --exact` (only for a named function). `target` picks the cargo target.
///
/// Go: `package` is the package pattern (`./pkg`) and `name` the test function. A subtest is
/// `Name/sub`. `target`, `path` and `exact` are not used: the name is always anchored.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct TestTarget {
    pub package: Option<String>,
    pub target: CargoTarget,
    pub path: Vec<String>,
    pub name: String,
    pub exact: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Scope {
    Workspace,
    /// A cargo package (`-p name`), or a Go package pattern.
    Package(String),
    /// A file path. For `Fmt` the file itself. For Go `Test` the folder of the file. For the other
    /// Rust commands the whole workspace (cargo cannot take a file).
    File(String),
    Test(TestTarget),
    /// A Rust binary target by name (`--bin`).
    Bin(String),
    /// A Rust example by name (`--example`).
    Example(String),
}

/// A command line to start, without a shell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Command {
    pub program: String,
    pub args: Vec<String>,
    /// The folder to start in. `None` is the project folder. `command_for` leaves it `None`.
    pub cwd: Option<String>,
    pub env: Vec<(String, String)>,
    /// The parser for the output. `None` means plain text for the output pane.
    pub format: Option<Format>,
}

/// The command kind does not exist for this project, or not for this scope.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unsupported {
    pub kind: CommandKind,
    pub project: ProjectKind,
}

impl Command {
    /// The same command in another folder.
    pub fn with_cwd(mut self, cwd: &str) -> Command {
        self.cwd = Some(cwd.to_owned());
        self
    }

    /// The command as one line for display. An argument is quoted with single quotes when it has
    /// anything but letters, digits and `_@%+=:,./-`. A single quote inside is written `'\''`.
    pub fn shell_line(&self) -> String {
        let mut out = quote_arg(&self.program);
        for a in &self.args {
            out.push(' ');
            out.push_str(&quote_arg(a));
        }
        out
    }
}

fn quote_arg(arg: &str) -> String {
    let plain = !arg.is_empty()
        && arg
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '@' | '%' | '+' | '=' | ':' | ',' | '.' | '/' | '-'));
    if plain {
        return arg.to_owned();
    }
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('\'');
    for c in arg.chars() {
        if c == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(c);
        }
    }
    out.push('\'');
    out
}

/// The command line for a kind, a project and a scope. A combination that does not exist gives
/// `Unsupported`.
pub fn command_for(kind: CommandKind, project: ProjectKind, scope: Scope) -> Result<Command, Unsupported> {
    let found = match project {
        ProjectKind::Rust => rust_command(kind, &scope),
        ProjectKind::Go => go_command(kind, &scope),
    };
    found.ok_or(Unsupported { kind, project })
}

fn strings(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|s| (*s).to_owned()).collect()
}

fn cargo(args: Vec<String>, format: Option<Format>) -> Option<Command> {
    Some(Command {
        program: "cargo".to_owned(),
        args,
        cwd: None,
        env: vec![("CARGO_TERM_COLOR".to_owned(), "never".to_owned())],
        format,
    })
}

fn external_command(program: &str, args: Vec<String>, format: Option<Format>) -> Option<Command> {
    Some(Command { program: program.to_owned(), args, cwd: None, env: Vec::new(), format })
}

fn push_package(args: &mut Vec<String>, package: &Option<String>) {
    if let Some(p) = package {
        args.push("-p".to_owned());
        args.push(p.clone());
    }
}

/// The target flag of a test: `--lib`, `--bin NAME`, `--example NAME`, `--test NAME`.
fn push_target(args: &mut Vec<String>, target: &CargoTarget) {
    match target {
        CargoTarget::Any => {}
        CargoTarget::Lib => args.push("--lib".to_owned()),
        CargoTarget::Bin(n) => {
            args.push("--bin".to_owned());
            args.push(n.clone());
        }
        CargoTarget::Example(n) => {
            args.push("--example".to_owned());
            args.push(n.clone());
        }
        CargoTarget::IntegrationTest(n) => {
            args.push("--test".to_owned());
            args.push(n.clone());
        }
    }
}

/// The scope part of a cargo build-like command (`check`, `build`, `clippy`).
fn rust_build_scope(args: &mut Vec<String>, scope: &Scope) {
    match scope {
        Scope::Workspace | Scope::File(_) => args.push("--workspace".to_owned()),
        Scope::Package(p) => {
            args.push("-p".to_owned());
            args.push(p.clone());
        }
        Scope::Bin(n) => {
            args.push("--bin".to_owned());
            args.push(n.clone());
        }
        Scope::Example(n) => {
            args.push("--example".to_owned());
            args.push(n.clone());
        }
        Scope::Test(t) => {
            if t.package.is_none() {
                args.push("--workspace".to_owned());
            }
            push_package(args, &t.package);
            if t.target == CargoTarget::Any {
                args.push("--tests".to_owned());
            } else {
                push_target(args, &t.target);
            }
        }
    }
}

/// The filter of `cargo test`: the module path and the function.
fn rust_test_filter(t: &TestTarget) -> Option<String> {
    let mut filter = t.path.join("::");
    if !t.name.is_empty() {
        if !filter.is_empty() {
            filter.push_str("::");
        }
        filter.push_str(&t.name);
    } else if !filter.is_empty() {
        filter.push_str("::");
    }
    if filter.is_empty() {
        None
    } else {
        Some(filter)
    }
}

/// The scope part of `cargo test` and `cargo bench`.
fn rust_test_scope(args: &mut Vec<String>, scope: &Scope) {
    match scope {
        Scope::Workspace | Scope::File(_) => args.push("--workspace".to_owned()),
        Scope::Package(p) => {
            args.push("-p".to_owned());
            args.push(p.clone());
        }
        Scope::Bin(n) => {
            args.push("--bin".to_owned());
            args.push(n.clone());
        }
        Scope::Example(n) => {
            args.push("--example".to_owned());
            args.push(n.clone());
        }
        Scope::Test(t) => {
            push_package(args, &t.package);
            push_target(args, &t.target);
            if let Some(f) = rust_test_filter(t) {
                args.push(f);
                if t.exact && !t.name.is_empty() {
                    args.push("--".to_owned());
                    args.push("--exact".to_owned());
                }
            }
        }
    }
}

fn rust_command(kind: CommandKind, scope: &Scope) -> Option<Command> {
    match kind {
        CommandKind::Check | CommandKind::Build | CommandKind::Lint => {
            let sub = match kind {
                CommandKind::Check => "check",
                CommandKind::Build => "build",
                _ => "clippy",
            };
            let mut args = strings(&[sub, "--message-format=json"]);
            rust_build_scope(&mut args, scope);
            cargo(args, Some(Format::CargoJson))
        }
        CommandKind::Test | CommandKind::Bench => {
            let mut args = vec![if kind == CommandKind::Test { "test" } else { "bench" }.to_owned()];
            rust_test_scope(&mut args, scope);
            cargo(args, Some(Format::CargoTestText))
        }
        CommandKind::Run => match scope {
            Scope::Workspace | Scope::File(_) => cargo(strings(&["run"]), Some(Format::CargoTestText)),
            Scope::Package(p) => cargo(strings(&["run", "-p", p]), Some(Format::CargoTestText)),
            Scope::Bin(n) => cargo(strings(&["run", "--bin", n]), Some(Format::CargoTestText)),
            Scope::Example(n) => cargo(strings(&["run", "--example", n]), Some(Format::CargoTestText)),
            Scope::Test(_) => None,
        },
        CommandKind::Fmt => match scope {
            Scope::Workspace => cargo(strings(&["fmt"]), None),
            Scope::Package(p) => cargo(strings(&["fmt", "-p", p]), None),
            Scope::File(path) => external_command("rustfmt", strings(&[path]), None),
            Scope::Test(_) | Scope::Bin(_) | Scope::Example(_) => None,
        },
        CommandKind::Doc => match scope {
            Scope::Workspace | Scope::File(_) => cargo(strings(&["doc", "--no-deps", "--workspace"]), None),
            Scope::Package(p) => cargo(strings(&["doc", "--no-deps", "-p", p]), None),
            Scope::Test(_) | Scope::Bin(_) | Scope::Example(_) => None,
        },
        CommandKind::Clean => match scope {
            Scope::Package(p) => cargo(strings(&["clean", "-p", p]), None),
            _ => cargo(strings(&["clean"]), None),
        },
        CommandKind::Vet => None,
    }
}

/// Escapes the characters that mean something in a Go regular expression.
fn regex_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 4);
    for c in text.chars() {
        if matches!(c, '\\' | '.' | '+' | '*' | '?' | '(' | ')' | '|' | '[' | ']' | '{' | '}' | '^' | '$') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// The `-run` pattern of a Go test name: `Name/sub` gives `^Name$/^sub$`.
fn go_run_pattern(name: &str) -> String {
    name.split('/').map(|part| format!("^{}$", regex_escape(part))).collect::<Vec<_>>().join("/")
}

/// The package pattern of the folder of a file: `pkg/a_test.go` gives `./pkg`.
fn go_dir_pattern(path: &str) -> String {
    match path.rfind(['/', '\\']) {
        None => ".".to_owned(),
        Some(0) => "/".to_owned(),
        Some(i) => {
            let dir = path.get(..i).unwrap_or(".");
            let rooted = dir.starts_with('/')
                || dir.starts_with("./")
                || dir.starts_with("../")
                || dir == "."
                || dir == ".."
                || dir.get(1..2) == Some(":");
            if rooted {
                dir.to_owned()
            } else {
                format!("./{}", dir)
            }
        }
    }
}

/// The package argument of a Go command: `./...` for the workspace.
fn go_target(scope: &Scope) -> Option<String> {
    match scope {
        Scope::Workspace => Some("./...".to_owned()),
        Scope::Package(p) => Some(p.clone()),
        Scope::File(path) => Some(path.clone()),
        Scope::Test(t) => Some(t.package.clone().unwrap_or_else(|| "./...".to_owned())),
        Scope::Bin(_) | Scope::Example(_) => None,
    }
}

fn go_command(kind: CommandKind, scope: &Scope) -> Option<Command> {
    match kind {
        CommandKind::Check | CommandKind::Vet => {
            let target = go_target(scope)?;
            external_command("go", vec!["vet".to_owned(), target], Some(Format::GoText))
        }
        CommandKind::Build => {
            let target = go_target(scope)?;
            external_command("go", vec!["build".to_owned(), target], Some(Format::GoText))
        }
        CommandKind::Test => {
            let mut args = strings(&["test"]);
            match scope {
                Scope::Workspace => args.push("./...".to_owned()),
                Scope::Package(p) => args.push(p.clone()),
                Scope::File(path) => args.push(go_dir_pattern(path)),
                Scope::Test(t) => {
                    if !t.name.is_empty() {
                        args.push("-run".to_owned());
                        args.push(go_run_pattern(&t.name));
                    }
                    args.push(t.package.clone().unwrap_or_else(|| "./...".to_owned()));
                }
                Scope::Bin(_) | Scope::Example(_) => return None,
            }
            external_command("go", args, Some(Format::GoTestText))
        }
        CommandKind::Run => match scope {
            Scope::Workspace => external_command("go", strings(&["run", "."]), None),
            Scope::Package(p) => external_command("go", strings(&["run", p]), None),
            Scope::File(path) => external_command("go", strings(&["run", path]), None),
            Scope::Test(_) | Scope::Bin(_) | Scope::Example(_) => None,
        },
        CommandKind::Lint => {
            let target = go_target(scope)?;
            external_command(
                "golangci-lint",
                vec!["run".to_owned(), "--out-format".to_owned(), "json".to_owned(), target],
                Some(Format::GolangciJson),
            )
        }
        CommandKind::Fmt => match scope {
            Scope::Workspace => external_command("gofmt", strings(&["-l", "-w", "."]), None),
            Scope::Package(p) => external_command("gofmt", strings(&["-l", "-w", p]), None),
            Scope::File(path) => external_command("gofmt", strings(&["-l", "-w", path]), None),
            Scope::Test(_) | Scope::Bin(_) | Scope::Example(_) => None,
        },
        CommandKind::Doc => match scope {
            Scope::Workspace => external_command("go", strings(&["doc"]), None),
            Scope::Package(p) => external_command("go", strings(&["doc", p]), None),
            _ => None,
        },
        CommandKind::Bench => match scope {
            Scope::Workspace => external_command("go", strings(&["test", "-bench", ".", "./..."]), Some(Format::GoTestText)),
            Scope::Package(p) => external_command("go", strings(&["test", "-bench", ".", p]), Some(Format::GoTestText)),
            Scope::Test(t) => {
                let mut args = strings(&["test", "-run", "^$", "-bench"]);
                args.push(if t.name.is_empty() { ".".to_owned() } else { go_run_pattern(&t.name) });
                args.push(t.package.clone().unwrap_or_else(|| "./...".to_owned()));
                external_command("go", args, Some(Format::GoTestText))
            }
            Scope::File(_) | Scope::Bin(_) | Scope::Example(_) => None,
        },
        CommandKind::Clean => match scope {
            Scope::Package(p) => external_command("go", strings(&["clean", p]), None),
            _ => external_command("go", strings(&["clean"]), None),
        },
    }
}

#[cfg(test)]
#[path = "command_test.rs"]
mod tests;
