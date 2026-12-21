//! Which programs a `run:` script starts. It reads the script as a shell does, and runs
//! nothing: lines, `&&`, `||`, `;`, `|`, `$(...)`, backticks, here-documents, `if` and
//! `for` and `case`, and the words in front of a program (`FOO=1`, `env`, `sudo`, `xargs`).
//!
//! A program whose name is made up at run time (`$CMD`, `eval`) is `Kind::Dynamic`. It is
//! never taken for a known program.
//!
//! The quoting of a word for a shell, and the words of a command line with their quotes taken
//! off, are here too: `quote` and `unquote`.

/// Larger scripts are not read.
const LARGEST_SCRIPT: usize = 1 << 20;
/// More commands in one script are not listed.
const MOST_COMMANDS: usize = 20_000;
/// Command substitutions nested deeper are not read.
const DEEPEST: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A program, or a script that is started by its path.
    Program,
    /// Part of the shell: `cd`, `echo`, `export`, `test`.
    Builtin,
    /// The name is made up when the script runs, or it is `eval`.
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
    /// The command as one line, words separated by one space.
    pub fn text(&self) -> String {
        let mut text = self.program.clone();
        for arg in &self.args {
            text.push(' ');
            text.push_str(arg);
        }
        text
    }
}

/// The shell of a step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
    /// The pipes read so far that connect two commands.
    pipes: usize,
}

/// Whether an argument as written has a line break inside its quotes. A line break after a backslash joins the lines, and a line
/// break inside `$( )` or backticks belongs to a command that makes the text, so both are left out of the count.
fn has_line_break(arg: &str) -> bool {
    let chars: Vec<char> = arg.chars().collect();
    let (mut at, mut quote, mut depth) = (0usize, None::<char>, 0usize);
    while at < chars.len() {
        let c = chars[at];
        if depth > 0 {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                _ => {}
            }
        } else if quote == Some(c) {
            quote = None;
        } else if quote == Some('\'') {
            if c == '\n' {
                return true;
            }
        } else if c == '\\' {
            // the next character is escaped, a line break included
            at += 1;
        } else if c == '$' && chars.get(at + 1) == Some(&'(') {
            depth = 1;
            at += 1;
        } else if c == '`' {
            at += 1;
            while at < chars.len() && chars[at] != '`' {
                at += 1;
            }
        } else if quote.is_none() && (c == '\'' || c == '"') {
            quote = Some(c);
        } else if quote == Some('"') && c == '\n' {
            return true;
        }
        at += 1;
    }
    false
}

/// The first argument of a program that has a line break inside its quotes, as written. Bash in the guest of the WASM lane hands
/// the arguments of a program on separated by line breaks, so such an argument is cut at the first line: `python3 -c 'a` with a
/// second line runs the first line only. A builtin (`echo`, `printf`) is run by the shell itself and keeps its arguments whole.
pub fn broken_argument(command: &Command) -> Option<&str> {
    if command.kind != Kind::Program {
        return None;
    }
    command.args.iter().map(String::as_str).find(|arg| has_line_break(arg))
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
        return vec![Command {
            program: "<script too large>".to_string(),
            kind: Kind::Dynamic,
            args: Vec::new(),
            env: Vec::new(),
            wrappers: Vec::new(),
        }];
    }
    match shell {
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
            let _ = scan(script, &mut found, 0);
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
    }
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

/// How many `|` and `|&` of a script connect two commands: the ones of a `case` pattern, of a `[[ ]]`, of quoted text and of a comment are
/// not counted, the ones inside `$(...)` are.
pub fn pipelines(script: &str) -> usize {
    scan(script, &mut Vec::new(), 0)
}

/// Reads the commands of a script into `found`, and returns how many pipes connect them.
fn scan(script: &str, found: &mut Vec<Command>, depth: usize) -> usize {
    let mut scanner = Scanner {
        chars: script.chars().collect(),
        at: 0,
        found,
        depth,
        pending: Vec::new(),
        pipes: 0,
    };
    scanner.run();
    scanner.pipes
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
        while self.at < self.chars.len() && self.found.len() < MOST_COMMANDS {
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
                    let pattern = cases.last() == Some(&true) || (words.first().is_some_and(|w| w.text == "case") && words.iter().any(|w| w.text == "in"));
                    // `>|` writes over a file
                    let redirect = self.at > 0 && self.chars[self.at - 1] == '>';
                    if self.peek_at(1) != Some('|') && !pattern && !redirect {
                        self.pipes += 1;
                    }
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
                if self.depth < DEEPEST {
                    self.pipes += scan(&inner, self.found, self.depth + 1);
                }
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
        if self.depth < DEEPEST {
            self.pipes += scan(&inner, self.found, self.depth + 1);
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
