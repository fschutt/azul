//! The command bar's shell model, without azul types: what a `/sh` line is (a shell command or a `cd`), how the shell runs a line
//! (the user's login shell in the open folder, the pagers off, a terminal type the bar's screen understands) and which programs need a
//! whole terminal.
//!
//! The bar itself is the kit's (`azul_appkit::command_bar`): a line is a search, or a `/` command. `/sh <line>` hands the line to this
//! module. The history of the lines run is the kit's too ([`azul_appkit::command_bar_rules::History`]); `ui_command_bar` keeps it per
//! profile in the data tree.
//!
//! The bar runs one line at a time as `<shell> -l -c <line>`: the user's own shell with the user's rights and profile (a login shell
//! reads the PATH a GUI app does not get on macOS), nothing hidden and nothing elevated. A `cd` alone would change only that shell's
//! folder and end with it, so the bar takes it as a navigation of the folder view instead.

use std::path::{Component, Path, PathBuf};

use azul_storage::key::System;

/// What the text after `/sh` is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShellLine {
    /// `cd <folder>` alone: the folder view goes there (`~` for a bare `cd`).
    ChangeFolder(String),
    /// Anything else: the shell runs it.
    Run(String),
}

/// What the text after `/sh` asks for.
#[must_use]
pub fn shell_line(text: &str) -> ShellLine {
    let line = text.trim();
    if line == "cd" {
        return ShellLine::ChangeFolder(String::from("~"));
    }
    if let Some(arg) = line.strip_prefix("cd ") {
        if let Some(folder) = plain_argument(arg.trim()) {
            return ShellLine::ChangeFolder(folder);
        }
    }
    ShellLine::Run(line.to_string())
}

/// `arg` as ONE plain folder name: unquoted from matching quotes, `\ ` read as a space; `None`
/// for anything the shell itself would have to read (several words, variables, operators).
fn plain_argument(arg: &str) -> Option<String> {
    for quote in ['"', '\''] {
        if let Some(inner) = arg
            .strip_prefix(quote)
            .and_then(|rest| rest.strip_suffix(quote))
        {
            return (!inner.contains(quote) && !inner.is_empty()).then(|| inner.to_string());
        }
    }
    let unescaped = arg.replace("\\ ", "\u{0}");
    let special = |c: char| {
        c.is_whitespace()
            || matches!(
                c,
                '$' | '`' | '"' | '\'' | ';' | '&' | '|' | '<' | '>' | '(' | ')' | '*' | '?' | '\\'
            )
    };
    if unescaped.is_empty() || unescaped.chars().any(special) {
        return None;
    }
    Some(unescaped.replace('\u{0}', " "))
}

/// Where a `cd` goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CdTarget {
    /// A folder on this computer.
    Folder(PathBuf),
    /// `cd -`: the folder before (the view's Back).
    Back,
}

/// Where `cd <arg>` from `cwd` goes: `~` and `~/x` from `home`, an absolute path as it is,
/// anything else from `cwd`, with `.` and `..` resolved by name (as the shell's `cd` does).
/// `None` for `~` without a home folder.
#[must_use]
pub fn resolve_cd(cwd: &Path, arg: &str, home: Option<&Path>) -> Option<CdTarget> {
    if arg == "-" {
        return Some(CdTarget::Back);
    }
    let joined = if arg == "~" {
        home?.to_path_buf()
    } else if let Some(rest) = arg.strip_prefix("~/") {
        home?.join(rest)
    } else {
        cwd.join(arg)
    };
    let mut out = PathBuf::new();
    for part in joined.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                // Never above the root (`/..` is `/`).
                if out.parent().is_some() {
                    out.pop();
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    Some(CdTarget::Folder(out))
}

/// The system the shell runs on: how it is called differs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Unix,
    Windows,
}

impl Platform {
    /// The system this build runs on.
    #[must_use]
    pub const fn this() -> Platform {
        match System::here() {
            System::Windows => Platform::Windows,
            System::Macos | System::Linux => Platform::Unix,
        }
    }
}

/// How the shell runs one line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invocation {
    pub program: String,
    pub args: Vec<String>,
    /// The folder the view shows.
    pub cwd: PathBuf,
    /// Added to the user's environment (the pagers off, the terminal type).
    pub env: Vec<(String, String)>,
}

/// The variables a line runs with, beyond the user's: no pager waits for a key (the bar's
/// screen is not a terminal to page in), and programs colour for the bar's VT screen (an app
/// started from the Dock or Finder has no `TERM`).
const ENV: &[(&str, &str)] = &[
    ("GIT_PAGER", "cat"),
    ("PAGER", "cat"),
    ("TERM", "xterm-256color"),
    ("COLORTERM", "truecolor"),
    ("CLICOLOR", "1"),
    // For a git that the person types, over what the folder says: a repository without the name `.git` is none, and git starts no watcher and no hook.
    ("GIT_CONFIG_COUNT", "3"),
    ("GIT_CONFIG_KEY_0", "safe.bareRepository"),
    ("GIT_CONFIG_VALUE_0", "explicit"),
    ("GIT_CONFIG_KEY_1", "core.fsmonitor"),
    ("GIT_CONFIG_VALUE_1", "false"),
    ("GIT_CONFIG_KEY_2", "core.hooksPath"),
    ("GIT_CONFIG_VALUE_2", "/dev/null"),
];

const GIT: &str = "git";

/// On Windows `cmd.exe` looks for a program in the open folder first: with `git.bat` of another member in a synced folder, `git status` ran
/// that file (S0027). With this variable a program of the folder needs its folder, `.\build.bat`, as in every other shell.
const WINDOWS_ENV: &[(&str, &str)] = &[("NoDefaultCurrentDirectoryInExePath", "1")];

/// What a shell in the open folder gets besides the person's own variables, whether AzDrive shows it or opens a terminal.
#[must_use]
pub fn env_of(platform: Platform) -> &'static [(&'static str, &'static str)] {
    match platform {
        Platform::Unix => &[],
        Platform::Windows => WINDOWS_ENV,
    }
}

/// A program of Windows with its folder, `C:\Windows\System32\cmd.exe`. By its name alone Windows takes one that lies beside AzDrive first,
/// and AzDrive can lie in the Downloads folder.
#[must_use]
pub fn windows_program(below_system32: &str) -> String {
    let root = std::env::var("SystemRoot").ok().filter(|root| Path::new(root).is_absolute());
    format!("{}\\System32\\{below_system32}", root.as_deref().unwrap_or("C:\\Windows"))
}

/// How `shell` (the user's: `$SHELL`, `%COMSPEC%`; `None` or empty for the system's) runs
/// `line` in `cwd` on `platform`: `<shell> -l -c <line>` (csh and tcsh take `-l` only alone, so
/// they get `-c`), `C:\Windows\System32\cmd.exe /C <line>` on Windows.
#[must_use]
pub fn invocation(line: &str, cwd: &Path, shell: Option<&str>, platform: Platform) -> Invocation {
    let shell = shell.map(str::trim).filter(|s| !s.is_empty());
    let (program, args) = match platform {
        Platform::Unix => {
            let program = shell.unwrap_or("/bin/sh").to_string();
            let name = Path::new(&program)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default()
                .to_string();
            let args = if matches!(name.as_str(), "csh" | "tcsh") {
                vec![String::from("-c"), line.to_string()]
            } else {
                vec![String::from("-l"), String::from("-c"), line.to_string()]
            };
            (program, args)
        }
        Platform::Windows => (
            shell.map_or_else(|| windows_program("cmd.exe"), String::from),
            vec![String::from("/C"), line.to_string()],
        ),
    };
    Invocation {
        program,
        args,
        cwd: cwd.to_path_buf(),
        env: ENV
            .iter()
            .chain(env_of(platform))
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect(),
    }
}

/// `word` as ONE argument of the shell `platform` runs: in single quotes on Unix (a quote
/// inside written `'\''`), in double quotes for cmd.exe (a double quote doubled). A word of
/// plain characters (letters, digits, `-_./+@%=:,`) stays as it is.
#[must_use]
pub fn shell_quote(word: &str, platform: Platform) -> String {
    let plain = !word.is_empty()
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./+@%=:,".contains(c));
    if plain {
        return word.to_string();
    }
    match platform {
        Platform::Unix => format!("'{}'", word.replace('\'', "'\\''")),
        Platform::Windows => format!("\"{}\"", word.replace('"', "\"\"")),
    }
}

/// Programs that take the whole terminal (an editor, a pager, a monitor, a multiplexer, a file
/// manager): the bar's one-line screen cannot host them.
const FULL_SCREEN: &[&str] = &[
    "vi", "vim", "nvim", "view", "vimdiff", "nano", "pico", "micro", "emacs", "less", "more",
    "most", "man", "top", "htop", "btop", "atop", "tmux", "screen", "mc", "ranger", "nnn", "lf",
    "vifm", "tig", "lazygit", "watch", "ncdu", "k9s",
];

/// Words that start another program after them (`sudo vim`), with their options that take a
/// value (`sudo -u root vim`): the program is what follows.
const LAUNCHERS: &[(&str, &str)] = &[
    ("sudo", "ugCDhprtU"),
    ("doas", "uC"),
    ("env", "uCS"),
    ("nice", "n"),
    ("command", ""),
    ("exec", ""),
    ("nohup", ""),
    ("time", ""),
];

/// ssh's options that take a value (`-p 22`): its value is no host.
const SSH_VALUE_OPTIONS: &str = "BbcDEeFIiJLlmOopQRSWw";

/// The program of `line` that needs a whole terminal, as the bar names it (`vim`, `git
/// commit`, `ssh`), or `None` when every program of the line is fine in the bar. Every command
/// of a pipeline or a list (`|`, `&&`, `||`, `;`) is looked at.
#[must_use]
pub fn needs_terminal(line: &str) -> Option<String> {
    line.split(['|', ';', '&'])
        .find_map(|part| command_needing_terminal(part.split_whitespace().collect()))
}

/// The words behind each `git` that `line` starts. Before it starts, [`crate::git_start::may_start`] looks at the folder.
#[must_use]
pub fn git_calls(line: &str) -> Vec<Vec<&str>> {
    let mut calls = Vec::new();
    for part in simple_commands(line) {
        let words: Vec<&str> = part.split_whitespace().collect();
        if let Some((program, rest)) = program_and_words(&words) {
            let program = program_name(program).to_ascii_lowercase();
            if program.strip_suffix(".exe").unwrap_or(&program) == GIT {
                calls.push(rest.to_vec());
            }
        }
    }
    calls
}

/// Whether `line` goes to another folder before its programs run (`cd part && git status`).
#[must_use]
pub fn leaves_the_folder(line: &str) -> bool {
    simple_commands(line).any(|part| {
        let words: Vec<&str> = part.split_whitespace().collect();
        program_and_words(&words).is_some_and(|(program, _)| matches!(program, "cd" | "chdir" | "pushd"))
    })
}

fn simple_commands(line: &str) -> impl Iterator<Item = &str> {
    line.split(['|', ';', '&', '(', ')', '{', '}', '`', '\n'])
}

/// The program of one simple command as it is typed, and the words after it. Variables set for the command (`EDITOR=x less file`) and launchers with
/// their options are left out.
fn program_and_words<'w, 'l>(mut rest: &'w [&'l str]) -> Option<(&'l str, &'w [&'l str])> {
    loop {
        let word = rest.first()?;
        if word.contains('=') && !word.starts_with('-') {
            rest = &rest[1..];
            continue;
        }
        let Some((_, takes_value)) = LAUNCHERS.iter().find(|(name, _)| *name == program_name(word))
        else {
            break;
        };
        rest = &rest[1..];
        while let Some(option) = rest.first().filter(|w| w.starts_with('-')) {
            rest = &rest[1..];
            // `-u root`: the value follows a one-letter option that takes one.
            let letter = option.strip_prefix('-').filter(|l| l.len() == 1);
            if letter.is_some_and(|l| takes_value.contains(l)) && !rest.is_empty() {
                rest = &rest[1..];
            }
        }
    }
    let (first, args) = rest.split_first()?;
    Some((*first, args))
}

/// [`needs_terminal`] of one simple command's words.
fn command_needing_terminal(words: Vec<&str>) -> Option<String> {
    let (first, args) = program_and_words(&words)?;
    let program = program_name(first);
    if FULL_SCREEN.contains(&program) {
        if program == "emacs" && args.iter().any(|a| *a == "--batch" || *a == "-batch") {
            return None;
        }
        return Some(program.to_string());
    }
    match program {
        GIT => git_needing_terminal(args),
        "ssh" => {
            let mut words = 0;
            let mut i = 0;
            while i < args.len() {
                let arg = args[i];
                if let Some(flags) = arg.strip_prefix('-') {
                    // `-p 22`: the value follows; `-p22` holds it.
                    if flags.len() == 1 && SSH_VALUE_OPTIONS.contains(flags) {
                        i += 1;
                    }
                } else {
                    words += 1;
                }
                i += 1;
            }
            // `ssh host` alone opens a shell on it; `ssh host cmd` runs one command.
            (words <= 1).then(|| String::from("ssh"))
        }
        _ => None,
    }
}

/// A git command that opens an editor or asks interactively.
fn git_needing_terminal(args: &[&str]) -> Option<String> {
    let (sub, rest) = git_command(args)?;
    let has = |options: &[&str]| {
        rest.iter().any(|a| {
            options
                .iter()
                .any(|o| a == o || (o.starts_with("--") && a.starts_with(&format!("{o}="))))
        })
    };
    match sub {
        "commit"
            if !has(&[
                "-m", "--message", "-F", "--file", "-C", "--reuse-message", "--no-edit",
            ]) && !rest.iter().any(|a| a.starts_with("-m") && a.len() > 2) =>
        {
            Some(String::from("git commit"))
        }
        "rebase" if has(&["-i", "--interactive"]) => Some(String::from("git rebase -i")),
        "add" if has(&["-p", "--patch"]) => Some(String::from("git add -p")),
        "add" if has(&["-i", "--interactive"]) => Some(String::from("git add -i")),
        "mergetool" | "difftool" => Some(format!("git {sub}")),
        _ => None,
    }
}

/// The command of git and its words, behind the options that stand before it (`-c core.fsmonitor=false`, `-C folder`, `--no-pager`).
fn git_command<'w, 'l>(mut args: &'w [&'l str]) -> Option<(&'l str, &'w [&'l str])> {
    loop {
        let (first, rest) = args.split_first()?;
        args = match *first {
            "-c" | "-C" => rest.get(1..)?,
            option if option.starts_with('-') => rest,
            command => return Some((command, rest)),
        };
    }
}

/// A program's name from how it is typed (`/usr/bin/top` is `top`).
#[must_use]
pub fn program_name(word: &str) -> &str {
    word.rsplit(['/', '\\']).next().unwrap_or(word)
}
