//! Which programs a `run:` script starts. It reads the script as a shell does, and runs
//! nothing: lines, `&&`, `||`, `;`, `|`, `$(...)`, backticks, here-documents, `if` and
//! `for` and `case`, and the words in front of a program (`FOO=1`, `env`, `sudo`, `xargs`).
//!
//! A program whose name is made up at run time (`$CMD`, `eval`) is `Kind::Dynamic`. It is
//! never taken for a known program.
//!
//! The quoting of a word for a shell, and the words of a command line with their quotes taken
//! off, are here too: `quote` and `unquote`.

use std::collections::HashMap;

/// Larger scripts are not read.
pub const LARGEST_SCRIPT: usize = 1 << 20;
/// More commands in one script are not listed: the list ends with one of [`Kind::Dynamic`] then.
const MOST_COMMANDS: usize = 20_000;
/// Command substitutions nested deeper are not read: one command of [`Kind::Dynamic`] stands for them.
const DEEPEST: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A program, or a script that is started by its path.
    Program,
    /// Part of the shell: `cd`, `echo`, `export`, `test`.
    Builtin,
    /// The name is made up when the script runs, or it is `eval`, or it stands for a part of a script that is not read.
    Dynamic,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Command {
    /// As written: `cargo`, `./scripts/check.sh`, `$CMD`.
    pub program: String,
    pub kind: Kind,
    /// The words after it, as written.
    pub args: Vec<String>,
    /// The assignments in front of it, as written: `RUSTFLAGS=-Dwarnings cargo build`, or
    /// after `env`.
    pub env: Vec<String>,
    /// The programs that start it, in front of it: `timeout 5 make` is `make` with `timeout`.
    pub wrappers: Vec<String>,
}

impl Command {
    /// Stands for the part of a script that is not read. A list without it says that all of the script was read.
    fn unread(why: &str) -> Command {
        Command { program: format!("<{why}>"), kind: Kind::Dynamic, args: Vec::new(), env: Vec::new(), wrappers: Vec::new() }
    }

    /// Why the program is not known before the script runs; `None`: it is.
    pub fn unknown(&self) -> Option<&'static str> {
        match self.kind {
            // a word of a script never has both of these signs with a space between them
            Kind::Dynamic if self.program.starts_with('<') && self.program.ends_with('>') && self.program.contains(' ') => Some("this part of the script is not read"),
            Kind::Dynamic => Some("the program is made up when the script runs"),
            Kind::Program | Kind::Builtin => None,
        }
    }

    /// The command as one line, words separated by one space.
    pub fn text(&self) -> String {
        let mut text = self.program.clone();
        for arg in &self.args {
            text.push(' ');
            text.push_str(arg);
        }
        text
    }

    /// What a shell reads that this command starts.
    pub fn script(&self) -> Script<'_> {
        let is_read_in = self.kind == Kind::Builtin && matches!(self.program.as_str(), "source" | ".");
        if !is_read_in && !(self.kind == Kind::Program && is_shell(&self.program)) {
            return Script::NoShell;
        }
        // `bash x.sh > log`, `bash < x.sh`
        let (mut raw, mut input) = (Vec::new(), None);
        let mut args = self.args.iter().map(String::as_str);
        while let Some(word) = args.next() {
            if !is_redirect(word) || word.starts_with("<(") {
                raw.push(word);
                continue;
            }
            let sign = word.trim_start_matches(|c: char| c.is_ascii_digit());
            let name = if REDIRECTS.contains(&sign) { args.next() } else { sign.strip_prefix('<') };
            if sign.starts_with('<') && !sign.starts_with("<<") && !sign.starts_with("<&") {
                input = name.map(unquote);
            }
        }
        let words: Vec<&str> = raw.iter().map(|word| unquote(word)).collect();
        let found = if is_read_in && !words.is_empty() { Reads::File(0) } else { reads(&words) };
        match found {
            // the output of a command as a file
            Reads::File(at) if words[at].starts_with("<(") => Script::Input,
            Reads::File(at) => Script::File(words[at]),
            Reads::Text(at) => Script::Text(as_given(raw[at])),
            Reads::Input => input.map_or(Script::Input, Script::File),
        }
    }
}

/// What a shell reads that a command starts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Script<'a> {
    /// The command starts no shell.
    NoShell,
    /// `bash -euo pipefail x.sh`, `. x.sh`, `bash < x.sh`: the file as it is written, without its quotes.
    File(&'a str),
    /// `bash -c TEXT`: the text that the shell gets.
    Text(String),
    /// What another program writes (`curl ... | sh`). A shell that reads nothing is here too (`bash --version`).
    Input,
}

/// The signs of a redirection whose file is the next word.
static REDIRECTS: [&str; 11] = ["<", ">", ">>", "<<", "<<-", "<<<", "<>", "&>", "&>>", ">&", "<&"];

/// The programs that are a shell.
static SHELLS: [&str; 5] = ["bash", "sh", "dash", "zsh", "ksh"];

/// Whether a program is a shell of the system: `bash`, `/bin/sh`. A file `tools/sh` of the checkout is none.
fn is_shell(program: &str) -> bool {
    SHELLS.contains(&program_base(program)) && (program.starts_with('/') || !program.contains('/'))
}

/// Which of the words behind the name of a shell its script is. The number is also how many words of options stand in front.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reads {
    /// `-euo pipefail x.sh`: a file.
    File(usize),
    /// `-eo pipefail -c TEXT`: a text.
    Text(usize),
    /// None of them.
    Input,
}

/// The long options of bash that take a word.
static LONG_WITH_WORD: [&str; 2] = ["rcfile", "init-file"];
/// The others. Bash takes them with one `-` too, and then they look like a row of short ones: `bash -login x.sh`.
static LONG: [&str; 12] =
    ["debugger", "dump-po-strings", "dump-strings", "help", "login", "noediting", "noprofile", "norc", "posix", "restricted", "verbose", "version"];

/// Finds the script behind the options of a shell. `words` have no quotes any more, and no redirection is among them.
pub fn reads(words: &[&str]) -> Reads {
    let (mut at, mut is_text, mut is_input) = (0, false, false);
    while let Some(word) = words.get(at) {
        let Some(letters) = word.strip_prefix(['-', '+']) else { break };
        at += 1;
        // `-` and `--` end the options
        if matches!(letters, "" | "-") {
            break;
        }
        let long = letters.strip_prefix('-');
        if LONG_WITH_WORD.contains(&long.unwrap_or(letters)) {
            at += 1;
        } else if long.is_none() && !LONG.contains(&letters) {
            is_text |= word.starts_with('-') && letters.contains('c');
            is_input |= word.starts_with('-') && letters.contains('s');
            // `-o pipefail`, `-O globstar`: each of these letters takes a word, also in `-euo pipefail`
            at += letters.chars().filter(|letter| matches!(letter, 'o' | 'O')).count();
        }
    }
    if at >= words.len() {
        Reads::Input
    } else if is_text {
        Reads::Text(at)
    } else if is_input {
        Reads::Input
    } else {
        Reads::File(at)
    }
}

/// A word as a program gets it: without its quotes. What the shell fills in (`$x`, `$(...)`) stays as it is written.
fn as_given(raw: &str) -> String {
    let mut text = String::with_capacity(raw.len());
    let mut open: Option<char> = None;
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        match (open, c) {
            (Some(quote), c) if c == quote => open = None,
            (None, '\'' | '"') => open = Some(c),
            (Some('"') | None, '\\') => match chars.next() {
                Some('\n') | None => {}
                Some(next) => {
                    // between two `"` it stands for itself in front of every other sign
                    if open.is_some() && !"$`\"\\".contains(next) {
                        text.push('\\');
                    }
                    text.push(next);
                }
            },
            (_, c) => text.push(c),
        }
    }
    text
}

/// The shell of a step.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Shell {
    Bash,
    /// PowerShell: a line starts with a program, a cmdlet or a variable.
    Pwsh,
    /// The script is for another interpreter: only that is known.
    Interpreter(&'static str),
}

impl Shell {
    /// From the `shell:` of a step, else the default of the platform.
    pub fn of(named: Option<&str>, windows: bool) -> Shell {
        let word = named.and_then(|n| n.split_whitespace().next());
        match word.unwrap_or(if windows { "pwsh" } else { "bash" }) {
            "bash" | "sh" => Shell::Bash,
            "pwsh" | "powershell" => Shell::Pwsh,
            "cmd" => Shell::Interpreter("cmd"),
            "python" | "python3" => Shell::Interpreter("python"),
            _ => Shell::Bash,
        }
    }
}

static BUILTINS: [&str; 56] = [
    "cd", "echo", "export", "set", "unset", "test", "[", "[[", "true", "false", "exit", "return",
    "read", "printf", "pwd", "shift", "trap", "wait", "ulimit", "umask", "alias", ":", "let",
    "local", "declare", "typeset", "type", "hash", "break", "continue", "readonly", "getopts",
    "pushd", "popd", "dirs", "enable", "builtin", "command", "source", ".", "bind", "mapfile",
    "readarray", "times", "jobs", "compgen", "shopt", "complete",
    "kill", "bg", "fg", "disown", "caller", "help", "suspend", "logout",
];

/// Words that start a command and are not one.
static KEYWORDS: [&str; 12] =
    ["if", "then", "elif", "else", "do", "while", "until", "time", "!", "{", "}", "coproc"];

/// Words that end a block, or are one alone.
static CLOSERS: [&str; 5] = ["fi", "done", "esac", "}", "in"];

/// A program that starts another program, with the options that take a value.
struct Wrapper {
    name: &'static str,
    with_value: &'static [&'static str],
}

static WRAPPERS: [Wrapper; 13] = [
    Wrapper { name: "env", with_value: &["-u", "-C", "-S"] },
    Wrapper { name: "sudo", with_value: &["-u", "-g", "-h", "-p", "-C", "-D", "-R", "-T", "-U"] },
    Wrapper { name: "doas", with_value: &["-u", "-C"] },
    Wrapper { name: "time", with_value: &["-f", "-o"] },
    Wrapper { name: "nohup", with_value: &[] },
    Wrapper { name: "exec", with_value: &["-a"] },
    Wrapper { name: "nice", with_value: &["-n"] },
    Wrapper { name: "ionice", with_value: &["-c", "-n", "-p"] },
    Wrapper { name: "stdbuf", with_value: &["-i", "-o", "-e"] },
    Wrapper { name: "setsid", with_value: &[] },
    Wrapper { name: "timeout", with_value: &["-s", "-k"] },
    Wrapper { name: "gtimeout", with_value: &["-s", "-k"] },
    Wrapper { name: "xargs", with_value: &["-I", "-n", "-P", "-d", "-L", "-s", "-E", "-a", "-J"] },
];

/// A word of a command.
#[derive(Clone, Debug)]
struct Word {
    /// As written, quotes included.
    raw: String,
    /// With the quotes taken off.
    text: String,
    /// It has a `$` outside single quotes, a backtick or a `${{ }}`.
    dynamic: bool,
}

struct Scanner<'a> {
    chars: Vec<char>,
    at: usize,
    found: &'a mut Vec<Command>,
    depth: usize,
    /// Here-documents whose bodies start after the next newline: delimiter and tab-stripping.
    pending: Vec<(String, bool)>,
}

/// The name of a program, the last part of its path: `/usr/bin/cargo` is `cargo`.
pub fn program_base(program: &str) -> &str {
    program.rsplit('/').next().unwrap_or(program)
}

/// `'text'` for a shell, whatever the text holds.
pub fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// A word of a command line with the single or double quotes around it taken off.
pub fn unquote(word: &str) -> &str {
    word.trim_matches(['"', '\''])
}

/// The commands of a script, in the order they stand.
pub fn commands(script: &str, shell: Shell) -> Vec<Command> {
    if script.len() > LARGEST_SCRIPT {
        return vec![Command::unread("script too large")];
    }
    let mut found = match shell {
        Shell::Interpreter(name) => vec![Command {
            program: name.to_string(),
            kind: Kind::Program,
            args: Vec::new(),
            env: Vec::new(),
            wrappers: Vec::new(),
        }],
        Shell::Pwsh => powershell(script),
        Shell::Bash => {
            let mut found = Vec::new();
            scan(script, &mut found, 0);
            // a call of a function the script defines is part of the script, not a program of the machine
            let functions = defined_functions(script);
            // a line of the step cache (`azci cache step restore ...`) is a step of AzCI itself, planned and run by the job
            let step_cache = crate::cache_step::recognize(script).is_some();
            for command in &mut found {
                let own = step_cache && command.program == "azci";
                if command.kind == Kind::Program && (own || functions.contains(command.program.as_str())) {
                    command.kind = Kind::Builtin;
                }
            }
            found
        }
    };
    if found.len() > MOST_COMMANDS {
        found.truncate(MOST_COMMANDS);
        found.push(Command::unread(&format!("more than {MOST_COMMANDS} commands")));
    }
    found
}

/// A path in the checkout by one spelling: `x//s.sh` and `./x/./s.sh` are `x/s.sh`.
pub fn one_spelling(path: &str) -> String {
    let is_plain = |part: &&str| !part.is_empty() && *part != ".";
    if path.starts_with('/') { path.to_string() } else { path.split('/').filter(is_plain).collect::<Vec<_>>().join("/") }
}

/// How a script of the checkout was read: its file, how many scripts started it, and the shell it is for. What is found in it is the same each time, so it is
/// read once: a script of 20,000 lines can start another one in each of them, and that one a third.
pub type Reading = (String, usize, Shell);

/// Whether a command of a script, or of a script that it starts, is what `is` looks for. `read` gives the text of a file of the checkout. Below `deepest`
/// scripts that start each other no more are read. `known` keeps the answer for each file, also for the next script that is looked through for the same `is`.
pub fn any_command(script: &str, shell: Shell, deepest: usize, read: &dyn Fn(&str) -> Option<String>, is: &dyn Fn(&Command) -> bool, known: &mut HashMap<Reading, bool>) -> bool {
    any_at(script, shell, (0, deepest), read, is, known)
}

fn any_at(script: &str, shell: Shell, (depth, deepest): (usize, usize), read: &dyn Fn(&str) -> Option<String>, is: &dyn Fn(&Command) -> bool, known: &mut HashMap<Reading, bool>) -> bool {
    commands(script, shell).iter().any(|command| {
        if is(command) {
            return true;
        }
        if depth >= deepest {
            return false;
        }
        let (file, shell) = match command.script() {
            Script::Text(text) => return any_at(&text, Shell::Bash, (depth + 1, deepest), read, is, known),
            Script::File(file) => (file, Shell::Bash),
            Script::NoShell if command.kind == Kind::Program && command.program.contains('/') => (command.program.as_str(), shell),
            Script::NoShell | Script::Input => return false,
        };
        let reading = (one_spelling(file), depth, shell);
        if let Some(found) = known.get(&reading) {
            return *found;
        }
        let found = read(file).is_some_and(|text| any_at(&text, shell, (depth + 1, deepest), read, is, known));
        known.insert(reading, found);
        found
    })
}

/// The names a script defines as functions: `name() {`, `name () {`, `function name {`.
fn defined_functions(script: &str) -> std::collections::BTreeSet<String> {
    let name_char = |c: char| c.is_ascii_alphanumeric() || "_-.:".contains(c);
    let mut names = std::collections::BTreeSet::new();
    for line in script.lines() {
        let line = line.trim();
        let (keyword, rest) = match line.strip_prefix("function") {
            Some(after) if after.starts_with(char::is_whitespace) => (true, after.trim_start()),
            _ => (false, line),
        };
        let end = rest.find(|c: char| !name_char(c)).unwrap_or(rest.len());
        let (name, after) = rest.split_at(end);
        let after = after.trim_start();
        // the keyword form needs no parentheses; the other form needs them
        let defines = if keyword { after.is_empty() || after.starts_with(['{', '(']) } else { after.starts_with("()") };
        if defines && !name.is_empty() && !name.starts_with(['-', '.', ':']) {
            names.insert(name.to_string());
        }
    }
    names
}

fn scan(script: &str, found: &mut Vec<Command>, depth: usize) {
    let mut scanner = Scanner {
        chars: script.chars().collect(),
        at: 0,
        found,
        depth,
        pending: Vec::new(),
    };
    scanner.run();
}

fn is_name(text: &str) -> bool {
    !text.is_empty()
        && !text.starts_with('-')
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_./+:@~-%,".contains(c))
}

fn is_assignment(text: &str) -> bool {
    match text.split_once('=') {
        Some((name, _)) => {
            let name = name.strip_suffix('+').unwrap_or(name);
            !name.is_empty()
                && !name.starts_with(|c: char| c.is_ascii_digit())
                && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        }
        None => false,
    }
}

/// Whether the words so far are inside a `[[ ... ]]` that is not closed.
fn in_test(words: &[Word]) -> bool {
    match words.iter().rposition(|w| w.text == "[[") {
        Some(open) => !words[open + 1..].iter().any(|w| w.text == "]]"),
        None => false,
    }
}

fn is_redirect(text: &str) -> bool {
    let rest = text.trim_start_matches(|c: char| c.is_ascii_digit());
    rest.starts_with('>') || rest.starts_with('<') || rest.starts_with("&>")
}

impl Scanner<'_> {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    fn peek_at(&self, ahead: usize) -> Option<char> {
        self.chars.get(self.at + ahead).copied()
    }

    fn run(&mut self) {
        // the words of the command being read
        let mut words: Vec<Word> = Vec::new();
        // after `case ... in` and `;;` the words up to `)` are a pattern, not a command
        let mut cases: Vec<bool> = Vec::new();
        while self.at < self.chars.len() && self.found.len() <= MOST_COMMANDS {
            let Some(c) = self.peek() else { break };
            match c {
                ' ' | '\t' | '\r' => self.at += 1,
                '\\' if self.peek_at(1) == Some('\n') => self.at += 2,
                '\n' => {
                    self.at += 1;
                    self.finish(&mut words, &mut cases);
                    self.skip_here_documents();
                }
                '#' => {
                    while self.peek().is_some_and(|c| c != '\n') {
                        self.at += 1;
                    }
                }
                ';' => {
                    let double = self.peek_at(1) == Some(';') || self.peek_at(1) == Some('&');
                    self.at += if double { 2 } else { 1 };
                    self.finish(&mut words, &mut cases);
                    if double {
                        if let Some(top) = cases.last_mut() {
                            *top = true;
                        }
                    }
                }
                // inside `[[ ... ]]` the `&&`, `||` and parentheses belong to the test
                '&' | '|' | '(' | ')' if in_test(&words) => self.at += 1,
                // `NAME=( a b c )`: the words of an array are data, not commands
                '(' if words.last().is_some_and(|w| w.text.ends_with('=') && is_assignment(&w.text)) => {
                    self.skip_array(&mut words);
                }
                '&' if self.peek_at(1) == Some('&') => {
                    self.at += 2;
                    self.finish(&mut words, &mut cases);
                }
                '|' => {
                    self.at += if self.peek_at(1) == Some('|') || self.peek_at(1) == Some('&') {
                        2
                    } else {
                        1
                    };
                    self.finish(&mut words, &mut cases);
                }
                // a redirection such as `&>file` or `>&2` is read as a word
                '&' if matches!(self.peek_at(1), Some('>')) => self.word(&mut words),
                '&' => {
                    self.at += 1;
                    self.finish(&mut words, &mut cases);
                }
                '(' if self.peek_at(1) == Some('(')
                    && (words.iter().all(|w| KEYWORDS.contains(&w.text.as_str()))
                        || (words.len() == 1 && words[0].text == "for")) =>
                {
                    // `(( i++ ))` and `for (( i = 0; i < n; i++ ))` are arithmetic, not commands
                    self.at += 2;
                    let mut depth = 0usize;
                    while let Some(inner) = self.peek() {
                        if inner == '(' {
                            depth += 1;
                        } else if inner == ')' {
                            if depth == 0 {
                                self.at += if self.peek_at(1) == Some(')') { 2 } else { 1 };
                                break;
                            }
                            depth -= 1;
                        }
                        self.at += 1;
                    }
                }
                '(' | ')' => {
                    self.at += 1;
                    let one_line_case = words.first().is_some_and(|w| w.text == "case")
                        && words.iter().any(|w| w.text == "in");
                    if one_line_case {
                        // `case x in a)`: the first pattern ends here
                        words.clear();
                        cases.push(false);
                    } else if c == ')' && cases.last() == Some(&true) {
                        // the pattern of a case ends here
                        words.clear();
                        if let Some(top) = cases.last_mut() {
                            *top = false;
                        }
                    } else {
                        self.finish(&mut words, &mut cases);
                    }
                }
                _ => self.word(&mut words),
            }
        }
        self.finish(&mut words, &mut cases);
    }

    /// Reads an array literal, from its `(` to the `)` that closes it. The words in it are not
    /// commands. The assignment keeps a `(..)` after its name.
    fn skip_array(&mut self, words: &mut [Word]) {
        self.at += 1;
        let mut depth = 0usize;
        let mut quote: Option<char> = None;
        while let Some(c) = self.peek() {
            self.at += 1;
            match (quote, c) {
                (Some(open), ch) if ch == open => quote = None,
                (Some('"'), '\\') => self.at += 1,
                (Some(_), _) => {}
                (None, '\\') => self.at += 1,
                (None, '\'' | '"') => quote = Some(c),
                (None, '(') => depth += 1,
                (None, ')') => {
                    if depth == 0 {
                        break;
                    }
                    depth -= 1;
                }
                (None, '#') if self.at < 2 || self.chars[self.at - 2].is_whitespace() => {
                    while self.peek().is_some_and(|ch| ch != '\n') {
                        self.at += 1;
                    }
                }
                _ => {}
            }
        }
        if let Some(last) = words.last_mut() {
            last.text.push_str("(..)");
            last.raw.push_str("(..)");
        }
    }

    /// Ends the command being read: its words become a `Command`, if they are one.
    fn finish(&mut self, words: &mut Vec<Word>, cases: &mut Vec<bool>) {
        let taken = std::mem::take(words);
        if taken.is_empty() {
            return;
        }
        let first = taken[0].text.as_str();
        // `case WORD in`: what follows are patterns
        if first == "case" && taken.iter().any(|w| w.text == "in") {
            cases.push(true);
            return;
        }
        if first == "esac" {
            cases.pop();
            return;
        }
        // inside a case, before the `)` that ends a pattern, there is no command
        if cases.last() == Some(&true) {
            return;
        }
        if let Some(command) = command_of(&taken) {
            self.found.push(command);
        }
    }

    /// Reads one word: quotes, substitutions and escapes included.
    fn word(&mut self, words: &mut Vec<Word>) {
        let start = self.at;
        let mut text = String::new();
        let mut dynamic = false;
        while let Some(c) = self.peek() {
            match c {
                ' ' | '\t' | '\n' | '\r' | ';' | '|' | ')' => break,
                '&' if self.peek_at(1) != Some('>') && !text.ends_with(['>', '<']) => break,
                '(' if !text.ends_with(['<', '>']) => break,
                '\\' => {
                    if self.peek_at(1) == Some('\n') {
                        self.at += 2;
                    } else {
                        if let Some(next) = self.peek_at(1) {
                            text.push(next);
                        }
                        self.at += 2;
                    }
                }
                '\'' => {
                    self.at += 1;
                    while let Some(inner) = self.peek() {
                        self.at += 1;
                        if inner == '\'' {
                            break;
                        }
                        text.push(inner);
                    }
                }
                '"' => {
                    self.at += 1;
                    while let Some(inner) = self.peek() {
                        if inner == '"' {
                            self.at += 1;
                            break;
                        }
                        if inner == '\\' {
                            if let Some(next) = self.peek_at(1) {
                                if next != '\n' {
                                    text.push(next);
                                }
                            }
                            self.at += 2;
                        } else if inner == '$' || inner == '`' {
                            dynamic = true;
                            self.expansion(&mut text);
                        } else {
                            text.push(inner);
                            self.at += 1;
                        }
                    }
                }
                '$' | '`' => {
                    dynamic = true;
                    self.expansion(&mut text);
                }
                '<' | '>' if self.peek_at(1) == Some('(') => {
                    // process substitution: the commands inside count
                    text.push(c);
                    self.at += 1;
                    self.substitution(&mut text);
                }
                _ => {
                    text.push(c);
                    self.at += 1;
                }
            }
        }
        // an escape or an expansion at the end of the text may have stepped past it
        self.at = self.at.min(self.chars.len());
        let raw: String = self.chars[start..self.at].iter().collect();
        if raw.starts_with("<<") && !raw.starts_with("<<<") {
            self.here_document(&raw, words);
        }
        // a `${{ }}` of the workflow is made up before the shell sees it
        dynamic = dynamic || raw.contains("${{");
        words.push(Word { raw, text, dynamic });
    }

    /// `<<EOF`, `<<-EOF`, `<<'EOF'`, or `<<` followed by a word.
    fn here_document(&mut self, raw: &str, _words: &mut [Word]) {
        let body = raw.trim_start_matches('<');
        let strip = raw.starts_with("<<-");
        let body = body.trim_start_matches('-');
        let delimiter = if body.is_empty() {
            // `<< EOF`: the delimiter is the next word
            let mut at = self.at;
            while self.chars.get(at).is_some_and(|c| *c == ' ' || *c == '\t') {
                at += 1;
            }
            let start = at;
            while self.chars.get(at).is_some_and(|c| !c.is_whitespace() && !";|&()".contains(*c)) {
                at += 1;
            }
            let word: String = self.chars[start..at].iter().collect();
            unquote(&word).to_string()
        } else {
            unquote(&body).to_string()
        };
        if !delimiter.is_empty() {
            self.pending.push((delimiter, strip));
        }
    }

    /// At a newline: the bodies of the here-documents of the line before are skipped.
    fn skip_here_documents(&mut self) {
        let pending = std::mem::take(&mut self.pending);
        for (delimiter, strip) in pending {
            loop {
                if self.at >= self.chars.len() {
                    return;
                }
                let start = self.at;
                while self.peek().is_some_and(|c| c != '\n') {
                    self.at += 1;
                }
                let line: String = self.chars[start..self.at].iter().collect();
                self.at = (self.at + 1).min(self.chars.len());
                let line = if strip { line.trim_start_matches('\t') } else { line.as_str() };
                if line == delimiter {
                    break;
                }
            }
        }
    }

    /// At `$` or a backtick: `$(...)` and backticks are scanned for commands, `${...}` and
    /// `$name` are kept as written.
    fn expansion(&mut self, text: &mut String) {
        match (self.peek(), self.peek_at(1)) {
            (Some('$'), Some('(')) if self.peek_at(2) == Some('(') => {
                // arithmetic: `$(( ... ))`
                text.push('$');
                self.at += 1;
                self.skip_group(text);
            }
            (Some('$'), Some('(')) => {
                text.push('$');
                self.at += 1;
                self.substitution(text);
            }
            (Some('$'), Some('{')) => {
                text.push('$');
                self.at += 1;
                self.skip_braces(text);
            }
            (Some('`'), _) => {
                self.at += 1;
                let start = self.at;
                while let Some(c) = self.peek() {
                    if c == '\\' {
                        self.at += 2;
                        continue;
                    }
                    if c == '`' {
                        break;
                    }
                    self.at += 1;
                }
                let inner: String = self.chars[start..self.at.min(self.chars.len())].iter().collect();
                self.at = (self.at + 1).min(self.chars.len());
                text.push('`');
                self.inside(&inner);
            }
            _ => {
                text.push('$');
                self.at += 1;
            }
        }
    }

    /// At `(`: reads to the matching `)` and scans what is inside for commands.
    fn substitution(&mut self, text: &mut String) {
        let start = self.at + 1;
        let end = self.matching(self.at);
        let inner: String = self.chars[start.min(self.chars.len())..end].iter().collect();
        self.at = (end + 1).min(self.chars.len());
        text.push_str("(...)");
        self.inside(&inner);
    }

    /// Scans the commands of a substitution.
    fn inside(&mut self, script: &str) {
        if self.depth < DEEPEST {
            scan(script, self.found, self.depth + 1);
        } else if !script.trim().is_empty() {
            self.found.push(Command::unread("commands nested too deep"));
        }
    }

    /// At `(`: skips a group without reading it.
    fn skip_group(&mut self, text: &mut String) {
        let end = self.matching(self.at);
        self.at = (end + 1).min(self.chars.len());
        text.push_str("((...))");
    }

    fn skip_braces(&mut self, text: &mut String) {
        let mut depth = 0usize;
        while let Some(c) = self.peek() {
            self.at += 1;
            match c {
                '{' => depth += 1,
                '}' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        break;
                    }
                }
                _ => {}
            }
        }
        text.push_str("{...}");
    }

    /// The index of the `)` that closes the `(` at `open`, or the end of the script.
    fn matching(&self, open: usize) -> usize {
        let mut depth = 0usize;
        let mut at = open;
        while at < self.chars.len() {
            match self.chars[at] {
                '\\' => at += 1,
                '\'' => {
                    at += 1;
                    while at < self.chars.len() && self.chars[at] != '\'' {
                        at += 1;
                    }
                }
                '"' => {
                    at += 1;
                    while at < self.chars.len() && self.chars[at] != '"' {
                        if self.chars[at] == '\\' {
                            at += 1;
                        }
                        at += 1;
                    }
                }
                '(' => depth += 1,
                ')' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return at;
                    }
                }
                _ => {}
            }
            at += 1;
        }
        self.chars.len()
    }
}

/// The command in a list of words, if it is one.
fn command_of(words: &[Word]) -> Option<Command> {
    let mut at = 0;
    let mut assigned: Vec<String> = Vec::new();
    let mut wrapped = false;
    let mut wrappers: Vec<String> = Vec::new();
    loop {
        // redirections and assignments in front
        while let Some(word) = words.get(at) {
            if is_redirect(&word.text) {
                // `> file`: the file is the next word
                let attached = word.text.trim_start_matches(|c: char| c.is_ascii_digit());
                at += if attached.chars().all(|c| "<>&-".contains(c)) { 2 } else { 1 };
            } else if is_assignment(&word.text) && !word.text.starts_with('=') {
                assigned.push(word.raw.clone());
                at += 1;
            } else if !wrapped && KEYWORDS.contains(&word.text.as_str()) {
                at += 1;
            } else {
                break;
            }
        }
        let word = words.get(at)?;
        let name = word.text.as_str();
        // `for x in ...`, `select`, `function`, `name() {` and the end of a block
        if !wrapped
            && (["for", "select", "function"].contains(&name)
                || CLOSERS.contains(&name)
                || name.ends_with("()")
                || name.starts_with("((")
                || name == "case")
        {
            return None;
        }
        if let Some(wrapper) = WRAPPERS.iter().find(|wrapper| wrapper.name == name) {
            // skip the wrapper, its options and (for some) a number, to the program
            at += 1;
            wrappers.push(name.to_string());
            let mut duration_seen = false;
            while let Some(next) = words.get(at) {
                let text = next.text.as_str();
                if wrapper.with_value.contains(&text) {
                    at += 2;
                } else if text.starts_with('-') && text.len() > 1 {
                    at += 1;
                } else if is_assignment(text) && name == "env" {
                    assigned.push(next.raw.clone());
                    at += 1;
                } else if (name == "timeout" || name == "gtimeout")
                    && !duration_seen
                    && text.chars().next().is_some_and(|c| c.is_ascii_digit() || c == '$')
                {
                    duration_seen = true;
                    at += 1;
                } else {
                    break;
                }
            }
            if words.get(at).is_none() {
                // `sudo` alone, or `xargs` with nothing after it
                return Some(Command {
                    program: name.to_string(),
                    kind: Kind::Program,
                    args: Vec::new(),
                    env: assigned,
                    wrappers: wrappers[..wrappers.len() - 1].to_vec(),
                });
            }
            wrapped = true;
            continue;
        }
        break;
    }
    let word = words.get(at)?;
    let args: Vec<String> = words[at + 1..].iter().map(|w| w.raw.clone()).collect();
    let name = word.text.as_str();
    let kind = if word.dynamic || name == "eval" {
        Kind::Dynamic
    } else if BUILTINS.contains(&name) {
        Kind::Builtin
    } else if is_name(name) {
        Kind::Program
    } else {
        // not a command: `i++`, `))`, a stray word
        return None;
    };
    let program = if word.dynamic { word.raw.clone() } else { word.text.clone() };
    Some(Command { program, kind, args, env: assigned, wrappers })
}

/// PowerShell, roughly: the first word of each statement. A cmdlet (`Write-Host`) and a
/// variable are part of the shell.
fn powershell(script: &str) -> Vec<Command> {
    let mut found = Vec::new();
    let mut here_string = false;
    for line in script.lines() {
        let line = line.trim();
        if here_string {
            if line.starts_with("'@") || line.starts_with("\"@") {
                here_string = false;
            }
            continue;
        }
        if line.ends_with("@'") || line.ends_with("@\"") {
            here_string = true;
        }
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        for statement in line.split([';', '|']) {
            let mut words = statement.split_whitespace();
            let mut first = words.next().unwrap_or("");
            if first == "&" || first == "." {
                first = words.next().unwrap_or("");
            }
            let first = unquote(first);
            let keyword = [
                "if", "else", "elseif", "foreach", "for", "while", "switch", "try", "catch",
                "finally", "function", "param", "return", "exit", "}", "{", "}else", "do",
            ];
            if first.is_empty() || keyword.contains(&first.to_ascii_lowercase().as_str()) {
                continue;
            }
            let cmdlet = first
                .split_once('-')
                .is_some_and(|(verb, noun)| {
                    verb.starts_with(|c: char| c.is_ascii_uppercase())
                        && noun.starts_with(|c: char| c.is_ascii_uppercase())
                });
            let kind = if first.starts_with('$') || cmdlet {
                Kind::Builtin
            } else {
                Kind::Program
            };
            found.push(Command {
                program: first.to_string(),
                kind,
                args: words.map(str::to_string).collect(),
                env: Vec::new(),
                wrappers: Vec::new(),
            });
        }
    }
    found
}

#[cfg(test)]
#[path = "shell_test.rs"]
mod tests;
