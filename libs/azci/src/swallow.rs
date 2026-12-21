//! Whether a script lets the failure of a command pass on purpose.
//!
//! A step whose exit status is 0 while its output says "test result: FAILED" is one of two things: the script says that this failure may pass
//! (`cargo test || true`), or a program, a shell or a wrapper lost the status. The script tells which. It is read into its lists, `if`s, loops
//! and groups, and the status of every command is followed: through `||`, `!`, a condition, `set +e`, a function, `bash -c`, `$( )` and the
//! scripts of the checkout that it starts.
//!
//! A failure that the script would report is not one that it lets pass: `x || exit 1`, `x || failed=1` with `exit "$failed"` further down and
//! `if ! x; then exit 1; fi` end with another status when `x` fails, so a 0 after them says that `x` itself ended with 0. A script that
//! cannot be read lets nothing pass.

use std::collections::{BTreeMap, BTreeSet};

use crate::shell::{program_base, Shell};

/// Larger scripts are not read.
const LARGEST: usize = 1 << 20;
/// Lists, functions and scripts nested deeper are not read.
const DEEPEST: usize = 40;
/// More scripts of the checkout are not read for one step.
const MOST_SCRIPTS: usize = 64;
/// More commands are not followed.
const MOST_COMMANDS: usize = 20_000;
/// Functions of a library that a script sources: each ends the script with a status that is not 0.
static ENDERS: [&str; 7] = ["die", "fail", "fatal", "abort", "bail", "err_exit", "error_exit"];
/// The rounds in which the variables that a script judges are found.
const MOST_ROUNDS: usize = 8;
/// Commands of the shell, which print no result of a test.
static SHELL_OWN: [&str; 36] = [
    "cd", "echo", "export", "set", "unset", "test", "[", "[[", "true", "false", "exit", "return", "read", "printf", "pwd", "shift", "trap", "wait",
    "local", "declare", "readonly", ":", "let", "break", "continue", "source", ".", "eval", "mapfile", "shopt", "type", "hash", "command", "umask",
    "ulimit", "pushd",
];

// ---------------------------------------------------------------------------------------------------------------
// the words

#[derive(Clone, Debug, PartialEq, Eq)]
struct Word {
    /// As written.
    raw: String,
    /// With the quotes taken off.
    text: String,
    /// The texts of `$( )` and backticks.
    inner: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Token {
    Word(Word),
    /// `(( ... ))`
    Sum(String),
    Op(&'static str),
}

struct Words {
    chars: Vec<char>,
    at: usize,
    /// Here-documents that begin after the line: the word that ends one, and whether tabs in front of it are taken off.
    documents: Vec<(String, bool)>,
}

impl Words {
    fn peek(&self, ahead: usize) -> Option<char> {
        self.chars.get(self.at + ahead).copied()
    }

    fn skip_documents(&mut self) {
        for (end, tabs) in std::mem::take(&mut self.documents) {
            while self.at < self.chars.len() {
                let line_end = self.chars[self.at..].iter().position(|c| *c == '\n').map_or(self.chars.len(), |n| self.at + n);
                let line: String = self.chars[self.at..line_end].iter().collect();
                self.at = (line_end + 1).min(self.chars.len());
                let line = if tabs { line.trim_start_matches('\t') } else { &line };
                if line == end {
                    break;
                }
            }
        }
    }

    /// The text up to the `)` that closes a `$(` whose first character is next, quotes respected.
    fn closed(&mut self) -> Option<String> {
        let (begin, mut depth) = (self.at, 0usize);
        while let Some(c) = self.peek(0) {
            match c {
                '\\' => self.at += 1,
                // a comment may hold a quote or a bracket
                '#' if self.at == begin || self.chars[self.at - 1].is_whitespace() => {
                    while self.peek(0).is_some_and(|c| c != '\n') {
                        self.at += 1;
                    }
                    continue;
                }
                '\'' => {
                    self.at += 1;
                    while self.peek(0)? != '\'' {
                        self.at += 1;
                    }
                }
                '"' => {
                    self.at += 1;
                    while self.peek(0)? != '"' {
                        if self.peek(0) == Some('\\') {
                            self.at += 1;
                        } else if self.peek(0) == Some('$') && self.peek(1) == Some('(') {
                            self.at += 2;
                            self.closed()?;
                            continue;
                        }
                        self.at += 1;
                    }
                }
                '(' => depth += 1,
                ')' if depth == 0 => {
                    let text = self.chars[begin..self.at].iter().collect();
                    self.at += 1;
                    return Some(text);
                }
                ')' => depth -= 1,
                _ => {}
            }
            self.at += 1;
        }
        None
    }

    /// `$...` or a backtick, whose first character is next: the text of a command in it goes to `word`.
    fn substitution(&mut self, word: &mut Word) -> Option<()> {
        let begin = self.at;
        if self.peek(0) == Some('`') {
            self.at += 1;
            let from = self.at;
            while self.peek(0)? != '`' {
                self.at += if self.peek(0) == Some('\\') { 2 } else { 1 };
            }
            word.inner.push(self.chars[from..self.at].iter().collect());
            self.at += 1;
        } else if self.peek(1) == Some('(') {
            self.at += 2;
            let text = self.closed()?;
            // `$(( ))` is a sum
            if !text.starts_with('(') {
                word.inner.push(text);
            }
        } else if self.peek(1) == Some('{') {
            self.at += 2;
            let mut depth = 0usize;
            loop {
                match self.peek(0)? {
                    '\\' => self.at += 1,
                    '{' => depth += 1,
                    '}' if depth == 0 => break,
                    '}' => depth -= 1,
                    '$' if self.peek(1) == Some('(') => {
                        self.substitution(word)?;
                        continue;
                    }
                    _ => {}
                }
                self.at += 1;
            }
            self.at += 1;
        } else {
            self.at += 1;
        }
        let text: String = self.chars[begin..self.at.min(self.chars.len())].iter().collect();
        word.text.push_str(&text);
        Some(())
    }

    fn word(&mut self) -> Option<Word> {
        let begin = self.at;
        let mut word = Word { raw: String::new(), text: String::new(), inner: Vec::new() };
        while let Some(c) = self.peek(0) {
            match c {
                ' ' | '\t' | '\n' | '\r' | ';' | '|' | ')' => break,
                '&' if self.peek(1) != Some('>') && !word.text.ends_with(['>', '<']) => break,
                // `NAME=( ... )`, `>( ... )` and `<( ... )`
                '(' if word.text.ends_with(['=', '>', '<']) => {
                    self.at += 1;
                    let text = self.closed()?;
                    if !word.text.ends_with('=') {
                        word.inner.push(text);
                    }
                    word.text.push_str("()");
                }
                '(' => break,
                '\\' => {
                    if let Some(next) = self.peek(1).filter(|next| *next != '\n') {
                        word.text.push(next);
                    }
                    self.at += 2;
                }
                '\'' => {
                    self.at += 1;
                    while self.peek(0)? != '\'' {
                        word.text.push(self.peek(0)?);
                        self.at += 1;
                    }
                    self.at += 1;
                }
                '"' => {
                    self.at += 1;
                    loop {
                        match self.peek(0)? {
                            '"' => break,
                            '\\' => {
                                word.text.push(self.peek(1)?);
                                self.at += 2;
                            }
                            '$' | '`' => self.substitution(&mut word)?,
                            c => {
                                word.text.push(c);
                                self.at += 1;
                            }
                        }
                    }
                    self.at += 1;
                }
                '$' | '`' => self.substitution(&mut word)?,
                c => {
                    word.text.push(c);
                    self.at += 1;
                }
            }
        }
        self.at = self.at.min(self.chars.len());
        word.raw = self.chars[begin..self.at].iter().collect();
        Some(word)
    }

    /// `[[ ... ]]` as one word: its `&&`, `||` and parentheses are its own.
    fn test(&mut self) -> Option<Word> {
        let begin = self.at;
        let mut whole = Word { raw: String::new(), text: "[[".to_string(), inner: Vec::new() };
        self.at += 2;
        loop {
            match self.peek(0)? {
                c if c.is_whitespace() || "&|()<>!".contains(c) => self.at += 1,
                _ => {
                    let before = self.at;
                    let word = self.word()?;
                    whole.inner.extend(word.inner);
                    if word.raw == "]]" {
                        break;
                    }
                    // a character that ends a word and stands alone, `;`
                    if self.at == before {
                        self.at += 1;
                    }
                }
            }
        }
        whole.raw = self.chars[begin..self.at].iter().collect();
        Some(whole)
    }

    fn all(mut self) -> Option<Vec<Token>> {
        let mut out: Vec<Token> = Vec::new();
        while let Some(c) = self.peek(0) {
            let op = match (c, self.peek(1)) {
                (' ' | '\t' | '\r', _) => {
                    self.at += 1;
                    continue;
                }
                ('\\', Some('\n')) => {
                    self.at += 2;
                    continue;
                }
                ('#', _) => {
                    while self.peek(0).is_some_and(|c| c != '\n') {
                        self.at += 1;
                    }
                    continue;
                }
                ('\n', _) => {
                    self.at += 1;
                    self.skip_documents();
                    out.push(Token::Op(";"));
                    continue;
                }
                ('(', Some('(')) => {
                    let begin = self.at;
                    self.at += 2;
                    match self.closed() {
                        // `(( ... ))`
                        Some(text) if self.peek(0) == Some(')') => {
                            self.at += 1;
                            out.push(Token::Sum(text));
                        }
                        // `( (a); b )`
                        _ => {
                            self.at = begin + 1;
                            out.push(Token::Op("("));
                        }
                    }
                    continue;
                }
                ('&', Some('&')) => "&&",
                ('|', Some('|')) => "||",
                ('|', Some('&')) => "|&",
                (';', Some(';')) => ";;",
                (';', Some('&')) => ";&",
                ('|', _) => "|",
                (';', _) => ";",
                ('(', _) => "(",
                (')', _) => ")",
                ('&', Some('>')) => "",
                ('&', _) => "&",
                _ => "",
            };
            if !op.is_empty() {
                self.at += op.len();
                if op == ";;" && self.peek(0) == Some('&') {
                    self.at += 1;
                }
                out.push(Token::Op(if op == "|&" { "|" } else if op == ";&" { ";;" } else { op }));
                continue;
            }
            if c == '[' && self.peek(1) == Some('[') && self.peek(2).is_some_and(char::is_whitespace) {
                out.push(Token::Word(self.test()?));
                continue;
            }
            let begin = self.at;
            let word = self.word()?;
            if self.at == begin {
                return None;
            }
            // `<<END`, `<<-END`, `<< 'END'`; `<<<` is a text
            let redirect = word.raw.trim_start_matches(|c: char| c.is_ascii_digit());
            if let Some(rest) = redirect.strip_prefix("<<").filter(|rest| !rest.starts_with('<')) {
                let tabs = rest.starts_with('-');
                let mut end = word.text[word.text.find("<<")? + 2..].trim_start_matches('-').to_string();
                if end.is_empty() {
                    while matches!(self.peek(0), Some(' ' | '\t')) {
                        self.at += 1;
                    }
                    end = self.word()?.text;
                }
                self.documents.push((end, tabs));
                continue;
            }
            out.push(Token::Word(word));
        }
        Some(out)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the commands

type List = Vec<Chain>;

/// `a && b || c`
#[derive(Clone, Debug, Default)]
struct Chain {
    /// Each pipeline with whether `||` stands in front of it.
    links: Vec<(bool, Pipeline)>,
}

#[derive(Clone, Debug, Default)]
struct Pipeline {
    negated: bool,
    stages: Vec<Node>,
}

#[derive(Clone, Debug)]
enum Node {
    Simple(Vec<Word>),
    Sum(String),
    /// The conditions with their bodies, and the `else`.
    If(Vec<(List, List)>, List),
    /// `while` and `until`, with a condition; `for` and `select`, without one.
    Loop(List, List),
    Case(Word, Vec<List>),
    Group(List),
    Subshell(List),
    Function(String, List),
}

struct Parser {
    tokens: Vec<Token>,
    at: usize,
}

impl Parser {
    fn raw(&self) -> Option<&str> {
        match self.tokens.get(self.at) {
            Some(Token::Word(word)) => Some(word.raw.as_str()),
            _ => None,
        }
    }

    fn is_op(&self, op: &str) -> bool {
        matches!(self.tokens.get(self.at), Some(Token::Op(found)) if *found == op)
    }

    fn take(&mut self, raw: &str) -> Option<()> {
        (self.raw() == Some(raw)).then(|| self.at += 1)
    }

    fn take_op(&mut self, op: &str) -> Option<()> {
        self.is_op(op).then(|| self.at += 1)
    }

    fn skip_ends(&mut self) {
        while self.is_op(";") {
            self.at += 1;
        }
    }

    /// The commands up to a word that ends a block, a `)`, a `;;` or the end.
    fn list(&mut self, depth: usize) -> Option<List> {
        if depth > DEEPEST {
            return None;
        }
        let mut out = List::new();
        loop {
            while self.is_op(";") || self.is_op("&") {
                self.at += 1;
            }
            let ends = match self.tokens.get(self.at) {
                None => true,
                Some(Token::Op(op)) => matches!(*op, ")" | ";;"),
                Some(Token::Word(word)) => matches!(word.raw.as_str(), "then" | "elif" | "else" | "fi" | "do" | "done" | "esac" | "}"),
                Some(Token::Sum(_)) => false,
            };
            if ends {
                return Some(out);
            }
            let mut chain = Chain { links: vec![(false, self.pipeline(depth)?)] };
            loop {
                let or = self.is_op("||");
                if !or && !self.is_op("&&") {
                    break;
                }
                self.at += 1;
                self.skip_ends();
                chain.links.push((or, self.pipeline(depth)?));
            }
            out.push(chain);
        }
    }

    fn pipeline(&mut self, depth: usize) -> Option<Pipeline> {
        let mut out = Pipeline::default();
        while let Some(word @ ("!" | "time")) = self.raw() {
            out.negated ^= word == "!";
            self.at += 1;
        }
        out.stages.push(self.command(depth + 1)?);
        while self.is_op("|") {
            self.at += 1;
            self.skip_ends();
            out.stages.push(self.command(depth + 1)?);
        }
        Some(out)
    }

    fn command(&mut self, depth: usize) -> Option<Node> {
        let node = match self.tokens.get(self.at)? {
            Token::Sum(text) => {
                let text = text.clone();
                self.at += 1;
                Node::Sum(text)
            }
            Token::Op("(") => {
                self.at += 1;
                let list = self.list(depth)?;
                self.take_op(")")?;
                Node::Subshell(list)
            }
            Token::Op(_) => return None,
            Token::Word(word) => match word.raw.as_str() {
                "{" => {
                    self.at += 1;
                    let list = self.list(depth)?;
                    self.take("}")?;
                    Node::Group(list)
                }
                "if" => {
                    let (mut arms, mut other) = (Vec::new(), List::new());
                    loop {
                        // `if` or `elif`
                        self.at += 1;
                        let condition = self.list(depth)?;
                        self.take("then")?;
                        arms.push((condition, self.list(depth)?));
                        if self.raw() != Some("elif") {
                            break;
                        }
                    }
                    if self.take("else").is_some() {
                        other = self.list(depth)?;
                    }
                    self.take("fi")?;
                    Node::If(arms, other)
                }
                "while" | "until" => {
                    self.at += 1;
                    let condition = self.list(depth)?;
                    self.take("do")?;
                    let body = self.list(depth)?;
                    self.take("done")?;
                    Node::Loop(condition, body)
                }
                "for" | "select" => {
                    self.at += 1;
                    while self.raw().is_some_and(|raw| raw != "do") || matches!(self.tokens.get(self.at), Some(Token::Sum(_) | Token::Op(";"))) {
                        self.at += 1;
                    }
                    self.take("do")?;
                    let body = self.list(depth)?;
                    self.take("done")?;
                    Node::Loop(List::new(), body)
                }
                "case" => {
                    self.at += 1;
                    let Some(Token::Word(subject)) = self.tokens.get(self.at).cloned() else { return None };
                    self.at += 1;
                    self.skip_ends();
                    self.take("in")?;
                    let mut bodies = Vec::new();
                    loop {
                        self.skip_ends();
                        if self.take("esac").is_some() {
                            break;
                        }
                        let _ = self.take_op("(");
                        while !self.is_op(")") {
                            if !self.is_op("|") && self.raw().is_none() {
                                return None;
                            }
                            self.at += 1;
                        }
                        self.at += 1;
                        bodies.push(self.list(depth)?);
                        let _ = self.take_op(";;");
                    }
                    Node::Case(subject, bodies)
                }
                "function" => {
                    self.at += 1;
                    let name = self.raw()?.to_string();
                    self.at += 1;
                    if self.take_op("(").is_some() {
                        self.take_op(")")?;
                    }
                    return self.function(name, depth);
                }
                _ => {
                    let word = word.clone();
                    if matches!(self.tokens.get(self.at + 1), Some(Token::Op("("))) && matches!(self.tokens.get(self.at + 2), Some(Token::Op(")"))) {
                        self.at += 3;
                        return self.function(word.raw, depth);
                    }
                    let mut words = Vec::new();
                    while let Some(Token::Word(word)) = self.tokens.get(self.at) {
                        words.push(word.clone());
                        self.at += 1;
                    }
                    return Some(Node::Simple(words));
                }
            },
        };
        // the redirections of a block: `done < <(command)` runs a command too
        let begin = self.at;
        while self.raw().is_some_and(|raw| raw.trim_start_matches(|c: char| c.is_ascii_digit() || c == '&').starts_with(['<', '>'])) {
            let whole = self.raw().is_some_and(|raw| !raw.ends_with(['<', '>']));
            self.at += if whole { 1 } else { 2 };
        }
        let inner = self.tokens.get(begin..self.at)?.iter().filter_map(|token| match token {
            Token::Word(word) if !word.inner.is_empty() => Some(Word { raw: ":".to_string(), text: ":".to_string(), inner: word.inner.clone() }),
            _ => None,
        });
        let words: Vec<Word> = inner.collect();
        if words.is_empty() {
            return Some(node);
        }
        let alone = |node: Node| Chain { links: vec![(false, Pipeline { negated: false, stages: vec![node] })] };
        Some(Node::Group(vec![alone(Node::Simple(words)), alone(node)]))
    }

    fn function(&mut self, name: String, depth: usize) -> Option<Node> {
        self.skip_ends();
        let body = self.command(depth + 1)?;
        let link = Pipeline { negated: false, stages: vec![body] };
        Some(Node::Function(name, vec![Chain { links: vec![(false, link)] }]))
    }
}

fn parse(script: &str) -> Option<List> {
    if script.len() > LARGEST {
        return None;
    }
    let tokens = Words { chars: script.chars().collect(), at: 0, documents: Vec::new() }.all()?;
    let mut parser = Parser { tokens, at: 0 };
    let list = parser.list(0)?;
    (parser.at == parser.tokens.len()).then_some(list)
}

// ---------------------------------------------------------------------------------------------------------------
// what becomes of a status

/// The name that `NAME=value`, `NAME+=value` or `NAME[1]=value` gives a value to.
fn assigned(word: &Word) -> Option<&str> {
    let name = word.raw.split_once('=')?.0;
    let name = name.strip_suffix('+').unwrap_or(name);
    let name = name.split('[').next().unwrap_or(name);
    let fits = !name.is_empty() && !name.starts_with(|c: char| c.is_ascii_digit()) && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    fits.then_some(name)
}

/// The words of a command without the assignments in front of it.
fn called(words: &[Word]) -> &[Word] {
    let begin = words.iter().position(|word| assigned(word).is_none()).unwrap_or(words.len());
    &words[begin..]
}

/// The variables that a text reads: `$NAME`, `${NAME...}`, `${#NAME[@]}`.
fn variables(text: &str, out: &mut BTreeSet<String>) {
    let chars: Vec<char> = text.chars().collect();
    for (at, _) in chars.iter().enumerate().filter(|(_, c)| **c == '$') {
        let mut from = at + 1;
        while chars.get(from).is_some_and(|c| "{#!".contains(*c)) {
            from += 1;
        }
        let name: String = chars[from.min(chars.len())..].iter().take_while(|c| c.is_ascii_alphanumeric() || **c == '_').collect();
        if !name.is_empty() {
            out.insert(name);
        }
    }
}

fn reads_status(text: &str) -> bool {
    text.contains("$?") || text.contains("${?") || text.contains("PIPESTATUS")
}

/// Every chain of a list, with those of the blocks in it, and whether it stands in the condition of an `if` or a loop.
fn each<'a>(list: &'a [Chain], visit: &mut dyn FnMut(&'a Chain, bool)) {
    each_in(list, false, visit);
}

fn each_in<'a>(list: &'a [Chain], condition: bool, visit: &mut dyn FnMut(&'a Chain, bool)) {
    for chain in list {
        visit(chain, condition);
        for node in chain.links.iter().flat_map(|(_, link)| &link.stages) {
            match node {
                Node::Simple(_) | Node::Sum(_) => {}
                Node::If(arms, other) => {
                    for (condition, body) in arms {
                        each_in(condition, true, visit);
                        each(body, visit);
                    }
                    each(other, visit);
                }
                Node::Loop(condition, body) => {
                    each_in(condition, true, visit);
                    each(body, visit);
                }
                Node::Case(_, bodies) => bodies.iter().for_each(|body| each(body, visit)),
                Node::Group(body) | Node::Subshell(body) | Node::Function(_, body) => each(body, visit),
            }
        }
    }
}

/// What one script says about statuses: the functions it defines and the variables that end it with a status.
#[derive(Default)]
struct Facts<'a> {
    functions: BTreeMap<&'a str, &'a List>,
    judged: BTreeSet<String>,
}

/// The words of a chain that look at a value: a test, a sum, a command whose name is a value.
fn looked_at(chain: &Chain, out: &mut BTreeSet<String>) {
    for node in chain.links.iter().flat_map(|(_, link)| &link.stages) {
        match node {
            Node::Sum(text) => {
                variables(text, out);
                out.extend(text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).filter(|name| name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')).map(str::to_string));
            }
            Node::Simple(words) => {
                let called = called(words);
                match called.first().map(|word| word.text.as_str()) {
                    Some("[" | "[[" | "test" | "exit" | "return") => called.iter().for_each(|word| variables(&word.raw, out)),
                    Some(name) if name.starts_with('$') => variables(name, out),
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

impl<'a> Facts<'a> {
    fn of(list: &'a [Chain]) -> Facts<'a> {
        let mut facts = Facts::default();
        each(list, &mut |chain, _| {
            for node in chain.links.iter().flat_map(|(_, link)| &link.stages) {
                if let Node::Function(name, body) = node {
                    facts.functions.insert(name.as_str(), body);
                }
            }
        });
        // a variable is judged when a look at it ends the script: `exit $x`, `[ $x = 0 ]` on its own, a test in front of an `exit 1`, or one in
        // front of a note in another variable that is judged: each round adds the variables one step further away
        for _ in 0..MOST_ROUNDS {
            let mut judged = BTreeSet::new();
            each(list, &mut |chain, condition| {
                let alone = !condition && chain.links.len() == 1 && !chain.links[0].1.negated;
                if alone || chain.links.len() > 1 && facts.tells(std::slice::from_ref(chain)) {
                    looked_at(chain, &mut judged);
                }
                for node in chain.links.iter().flat_map(|(_, link)| &link.stages) {
                    match node {
                        Node::If(arms, other) if arms.iter().any(|(_, body)| facts.tells(body)) || facts.tells(other) => {
                            arms.iter().flat_map(|(condition, _)| condition).for_each(|chain| looked_at(chain, &mut judged));
                        }
                        Node::Case(subject, bodies) if bodies.iter().any(|body| facts.tells(body)) => variables(&subject.raw, &mut judged),
                        _ => {}
                    }
                }
            });
            // `[ $a = 0 ] && [ $b = 0 ]` as the last command is the status of the script
            if let Some(chain) = list.last().filter(|chain| chain.links.iter().all(|(or, link)| !or && !link.negated)) {
                looked_at(chain, &mut judged);
            }
            if judged.len() <= facts.judged.len() {
                break;
            }
            facts.judged = judged;
        }
        facts
    }

    fn list_ends(&self, list: &[Chain], depth: usize) -> bool {
        list.iter().any(|chain| chain.links.iter().any(|(_, link)| self.ends(link, depth)))
    }

    /// Whether the pipeline ends the script with a status that is not 0, or gives one.
    fn ends(&self, link: &Pipeline, depth: usize) -> bool {
        if depth > DEEPEST {
            return false;
        }
        link.stages.iter().any(|node| match node {
            Node::Simple(words) => {
                let called = called(words);
                let Some(name) = called.first().map(|word| word.text.as_str()) else { return false };
                match name {
                    "exit" | "return" => called.get(1).is_none_or(|word| word.text != "0"),
                    "false" => !link.negated,
                    _ => ENDERS.contains(&name) || self.functions.get(name).is_some_and(|body| self.list_ends(body, depth + 1)),
                }
            }
            Node::Sum(_) | Node::Function(..) => false,
            Node::If(arms, other) => arms.iter().any(|(_, body)| self.list_ends(body, depth + 1)) || self.list_ends(other, depth + 1),
            Node::Loop(_, body) | Node::Group(body) | Node::Subshell(body) => self.list_ends(body, depth + 1),
            Node::Case(_, bodies) => bodies.iter().any(|body| self.list_ends(body, depth + 1)),
        })
    }

    /// Whether what runs after a failure tells of it: it ends the script with a status, or notes it in a variable that is judged.
    fn tells(&self, list: &[Chain]) -> bool {
        if self.list_ends(list, 0) {
            return true;
        }
        let mut found = false;
        each(list, &mut |chain, _| {
            for node in chain.links.iter().flat_map(|(_, link)| &link.stages) {
                found |= match node {
                    Node::Simple(words) => words.iter().filter_map(assigned).any(|name| self.judged.contains(name)),
                    Node::Sum(text) => self.judged.iter().any(|name| text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).any(|word| word == name)),
                    _ => false,
                };
            }
        });
        found
    }
}

/// `break`, `exit 0` and `return 0`: what stands behind the success of a command.
fn leaves_well(node: &Node) -> bool {
    let Node::Simple(words) = node else { return false };
    let called = called(words);
    match called.first().map(|word| word.text.as_str()) {
        Some("break") => true,
        Some("exit" | "return") => called.get(1).is_none_or(|word| word.text == "0"),
        _ => false,
    }
}

/// What a failed command does to a script.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Errexit {
    /// It ends (`set -e`).
    On,
    /// Nobody asked for an end.
    Never,
    /// `set +e`: the script asked to go on.
    Off,
}

struct Reader<'a> {
    /// The programs whose failure is looked for; none means any.
    programs: &'a [&'a str],
    read: &'a dyn Fn(&str) -> Option<String>,
    seen: BTreeSet<String>,
    commands: usize,
    /// Whether a command of `programs` was found, and whether the failure of one of them passes on purpose.
    named: (bool, bool),
    /// The same for every command that is not the shell's own.
    any: (bool, bool),
}

fn note(seen: &mut (bool, bool), passes: bool) {
    seen.0 = true;
    seen.1 |= passes;
}

impl Reader<'_> {
    fn text(&mut self, script: &str, passes: bool, mut errexit: Errexit, depth: usize) -> Option<()> {
        if depth > DEEPEST {
            return None;
        }
        let list = parse(script)?;
        let facts = Facts::of(&list);
        self.list(&list, &facts, passes, &mut errexit, true, depth)
    }

    /// `last`: the status of the list is the one of its last command, and somebody sees it.
    fn list(&mut self, list: &List, facts: &Facts<'_>, passes: bool, errexit: &mut Errexit, last: bool, depth: usize) -> Option<()> {
        for (at, chain) in list.iter().enumerate() {
            let next = list.get(at + 1);
            let looks = next.map(|next| self.look(next, facts));
            let lost = match (*errexit, looks) {
                (Errexit::On, _) => false,
                // `x; code=$?`: a look at the status that nothing comes of
                (_, Some(Some(tells))) => !tells,
                (Errexit::Off, _) => next.is_some() || !last,
                (Errexit::Never, _) => false,
            };
            // the last command of a block gives the block its status, and that one is seen when it is not lost
            self.chain(chain, facts, passes || lost, errexit, !lost, depth)?;
        }
        Some(())
    }

    /// Whether the chain looks at the status of the command before it, and whether something comes of that.
    fn look(&self, chain: &Chain, facts: &Facts<'_>) -> Option<bool> {
        let mut out = None;
        for (_, link) in &chain.links {
            for node in &link.stages {
                let looks = match node {
                    Node::Simple(words) => words.iter().any(|word| reads_status(&word.raw)),
                    Node::Sum(text) => reads_status(text),
                    Node::If(arms, _) => arms.iter().flat_map(|(condition, _)| condition).any(|chain| self.look(chain, facts).is_some()),
                    Node::Case(subject, _) => reads_status(&subject.raw),
                    _ => false,
                };
                if looks {
                    let alone = chain.links.len() == 1 && matches!(node, Node::Simple(words) if called(words).first().is_some_and(|word| matches!(word.text.as_str(), "[" | "[[" | "test")));
                    out = Some(alone || facts.tells(std::slice::from_ref(chain)));
                }
            }
        }
        out
    }

    fn chain(&mut self, chain: &Chain, facts: &Facts<'_>, passes: bool, errexit: &mut Errexit, last: bool, depth: usize) -> Option<()> {
        for (at, (_, link)) in chain.links.iter().enumerate() {
            let after = &chain.links[at + 1..];
            let rescued = after.iter().any(|(or, link)| *or && !facts.tells(&[Chain { links: vec![(false, link.clone())] }]));
            // `x && break`, `x && exit 0`: the script goes on after a failure and tries again or something else
            let retried = after.iter().any(|(_, link)| link.stages.iter().any(leaves_well));
            for node in &link.stages {
                self.node(node, facts, passes || rescued || retried || link.negated, errexit, last && after.is_empty(), depth + 1)?;
            }
        }
        Some(())
    }

    fn node(&mut self, node: &Node, facts: &Facts<'_>, passes: bool, errexit: &mut Errexit, last: bool, depth: usize) -> Option<()> {
        if depth > DEEPEST {
            return None;
        }
        match node {
            Node::Simple(words) => self.simple(words, facts, passes, errexit, depth),
            // a function is read where it is called
            Node::Sum(_) | Node::Function(..) => Some(()),
            Node::If(arms, other) => {
                for (at, (condition, body)) in arms.iter().enumerate() {
                    let negated = condition.iter().any(|chain| chain.links.iter().any(|(_, link)| link.negated));
                    let told = if negated {
                        facts.tells(body)
                    } else {
                        facts.tells(other) || arms[at + 1..].iter().any(|(_, body)| facts.tells(body))
                    };
                    self.condition(condition, facts, passes || !told, depth)?;
                    self.list(body, facts, passes, errexit, last, depth)?;
                }
                self.list(other, facts, passes, errexit, last, depth)
            }
            Node::Loop(condition, body) => {
                self.condition(condition, facts, true, depth)?;
                self.list(body, facts, passes, errexit, false, depth)
            }
            Node::Case(_, bodies) => bodies.iter().try_for_each(|body| self.list(body, facts, passes, errexit, last, depth)),
            Node::Group(body) => self.list(body, facts, passes, errexit, last, depth),
            Node::Subshell(body) => {
                let mut own = *errexit;
                self.list(body, facts, passes, &mut own, last, depth)
            }
        }
    }

    /// The commands of a condition: the `!` of it is judged with its branches.
    fn condition(&mut self, list: &List, facts: &Facts<'_>, passes: bool, depth: usize) -> Option<()> {
        let mut errexit = Errexit::Never;
        for chain in list {
            for node in chain.links.iter().flat_map(|(_, link)| &link.stages) {
                self.node(node, facts, passes, &mut errexit, true, depth + 1)?;
            }
        }
        Some(())
    }

    fn simple(&mut self, words: &[Word], facts: &Facts<'_>, passes: bool, errexit: &mut Errexit, depth: usize) -> Option<()> {
        self.commands += 1;
        if self.commands > MOST_COMMANDS {
            return None;
        }
        for inner in words.iter().flat_map(|word| &word.inner) {
            self.inner(inner, facts, passes, *errexit, depth)?;
        }
        let called = called(words);
        let Some(first) = called.first() else { return Some(()) };
        let name = program_base(&first.text);
        if name == "set" {
            for (at, word) in called.iter().enumerate().skip(1) {
                let named = word.text.len() == 2 && called.get(at + 1).is_some_and(|word| word.text == "errexit");
                let short = word.text.len() > 1 && !word.text.starts_with("--") && word.text[1..].contains('e') && word.text[1..].chars().all(|c| c.is_ascii_alphabetic());
                if (named && word.text == "-o") || (short && word.text.starts_with('-')) {
                    *errexit = Errexit::On;
                } else if (named && word.text == "+o") || (short && word.text.starts_with('+')) {
                    *errexit = Errexit::Off;
                }
            }
            return Some(());
        }
        if let Some(body) = facts.functions.get(first.text.as_str()) {
            // a function that calls itself ends at the depth
            return if depth >= DEEPEST / 2 { Some(()) } else { self.list(body, facts, passes, errexit, true, depth + 1) };
        }
        let is_shell = |word: &Word| matches!(program_base(&word.text), "bash" | "sh" | "dash");
        if name == "eval" {
            let text = called[1..].iter().map(|word| word.text.as_str()).collect::<Vec<_>>().join(" ");
            return self.inner(&text, facts, passes, *errexit, depth);
        }
        // `bash -c 'text'`, `timeout 5 bash -c 'text'`
        if let Some(shell) = called.iter().position(is_shell) {
            let options = called[shell + 1..].iter().take_while(|word| word.text.starts_with(['-', '+']) || word.text == "pipefail").count();
            let given = &called[shell + 1..][..options];
            let on = given.iter().any(|word| word.text.starts_with('-') && !word.text.starts_with("--") && word.text.contains('e') || word.text == "errexit");
            let mode = if on { Errexit::On } else { Errexit::Never };
            let next = called.get(shell + 1 + options);
            if given.iter().any(|word| !word.text.starts_with("--") && word.text.starts_with('-') && word.text.ends_with('c')) {
                return next.map_or(Some(()), |text| self.text(&text.text, passes, mode, depth + 1));
            }
            if let Some(file) = next {
                return self.file(&file.text, passes, mode, depth);
            }
        }
        if matches!(name, "source" | ".") {
            return called.get(1).map_or(Some(()), |file| self.file(&file.text, passes, *errexit, depth));
        }
        if first.text.contains('/') || first.text.ends_with(".sh") {
            self.file(&first.text, passes, Errexit::Never, depth)?;
        }
        if !SHELL_OWN.contains(&name) {
            note(&mut self.any, passes);
        }
        // the program itself, or one that another program starts: `timeout 60 cargo test`, `npx jest`, `python3 -m pytest`
        if called.iter().take(12).any(|word| self.programs.contains(&program_base(&word.text))) {
            note(&mut self.named, passes);
        }
        Some(())
    }

    /// The text of `$( )`, backticks or `eval`: it knows the functions of the script around it.
    fn inner(&mut self, text: &str, facts: &Facts<'_>, passes: bool, mut errexit: Errexit, depth: usize) -> Option<()> {
        let list = parse(text)?;
        self.list(&list, facts, passes, &mut errexit, true, depth + 1)
    }

    fn file(&mut self, path: &str, passes: bool, mode: Errexit, depth: usize) -> Option<()> {
        let path = path.trim_start_matches("./");
        if path.contains('$') || self.seen.len() >= MOST_SCRIPTS || !self.seen.insert(path.to_string()) {
            return Some(());
        }
        let Some(text) = (self.read)(path) else { return Some(()) };
        let first = text.lines().next().unwrap_or("");
        if first.starts_with("#!") && !first.contains("sh") {
            note(&mut self.any, passes);
            return Some(());
        }
        let mode = if first.starts_with("#!") && first.split_whitespace().skip(1).any(|word| word.starts_with('-') && word.contains('e')) { Errexit::On } else { mode };
        // a script of the checkout that cannot be read lets nothing pass by itself
        let kept = (self.named, self.any);
        if self.text(&text, passes, mode, depth + 1).is_none() {
            (self.named, self.any) = kept;
            note(&mut self.any, passes);
        }
        Some(())
    }
}

/// Whether the script of a step (run with `-e`) lets a failure of one of `programs` pass on purpose; with no program named, or none of them in the
/// script, a failure of any command. `read` gives the text of a file of the folder of the step.
pub fn on_purpose(script: &str, kind: Shell, programs: &[&str], read: &dyn Fn(&str) -> Option<String>) -> bool {
    if kind != Shell::Bash {
        return false;
    }
    let mut reader = Reader { programs, read, seen: BTreeSet::new(), commands: 0, named: (false, false), any: (false, false) };
    if reader.text(script, false, Errexit::On, 0).is_none() {
        return false;
    }
    if reader.named.0 { reader.named.1 } else { reader.any.1 }
}

/// A reader of the files below `root` for [`on_purpose`]: a path that leaves it, one that goes over a link and a file that is no text give
/// nothing.
pub fn below(root: &std::path::Path) -> impl Fn(&str) -> Option<String> + '_ {
    move |path| {
        let stays = crate::job_run::plain_relative(path) && crate::job_run::link_on_the_way(root, path).is_none();
        stays.then(|| crate::fsio::read_text_capped(&root.join(path), LARGEST as u64).ok()).flatten()
    }
}

#[cfg(test)]
#[path = "swallow_test.rs"]
mod tests;
