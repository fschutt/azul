//! The expressions of a GitHub workflow: `if: matrix.os == 'macos-15'` and `${{ ... }}`.
//!
//! The reader knows the matrix of a job and the platform it runs on, but not what a step
//! prints, what an input is, or how a run ends. A value that is not known before the run is
//! `Value::Unknown`, and the answer to a condition is then `Tri::Unknown`. Nothing is
//! guessed: `a && b` is false when one side is known to be false, whatever the other is.
//!
//! An expression that cannot be read, is too long or is nested too deep is unknown as well.
//!
//! While a job runs more is known: what the steps gave (`steps.x.outputs.y`), whether a step failed (`success()`), the files of the
//! folder (`hashFiles`). The same reader works that out ([`Context::set_status`], [`Context::set_folder`]). A secret is in a value by its
//! name only ([`secret_mark`]); what would need its text (a comparison, `startsWith`) is unknown.

use std::{
    collections::BTreeMap,
    path::Path,
};

use crate::{dircache::Digests, file_worker::Worker};

/// Longer expressions are not read.
const LONGEST: usize = 8192;
/// Nested parentheses and calls deeper than this are not read.
const DEEPEST: usize = 64;
/// More `${{ }}` in one text than this are not read.
const MOST_PARTS: usize = 256;
/// A text that a function puts together is not longer than this.
pub(crate) const LONGEST_MADE: usize = 4 << 20;

/// The marks around the name of a secret in a value. No YAML text holds these control characters.
pub const SECRET_OPEN: char = '\u{1}';
pub const SECRET_CLOSE: char = '\u{2}';

/// What stands in a value for the secret `name`: the program that starts the step puts the text in its place.
pub fn secret_mark(name: &str) -> String {
    format!("{SECRET_OPEN}{name}{SECRET_CLOSE}")
}

/// Whether a value holds a secret by its name.
pub fn holds_secret(text: &str) -> bool {
    text.contains(SECRET_OPEN)
}

/// The answer to a condition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tri {
    True,
    False,
    Unknown,
}

impl Tri {
    pub fn of(known: bool) -> Tri {
        if known {
            Tri::True
        } else {
            Tri::False
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Number(f64),
    Text(String),
    List(Vec<Value>),
    /// The names as written; a name is found without regard to case.
    Object(BTreeMap<String, Value>),
    /// Not known before the run. Whether it counts as true may be known anyway.
    Unknown(Option<bool>),
}

impl Value {
    pub fn unknown() -> Value {
        Value::Unknown(None)
    }

    /// The bytes it takes.
    pub(crate) fn size(&self) -> usize {
        let own = match self {
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::Unknown(_) => 0,
            Value::Text(text) => text.len(),
            Value::List(list) => list.iter().map(Value::size).sum(),
            Value::Object(map) => map.iter().map(|(name, value)| name.len() + value.size()).sum(),
        };
        own + size_of::<Value>()
    }

    /// A value from YAML. A mapping is not a value an expression can compare.
    pub fn from_yaml(yaml: &serde_yaml::Value) -> Value {
        Value::from_yaml_at(yaml, 0)
    }

    fn from_yaml_at(yaml: &serde_yaml::Value, depth: usize) -> Value {
        if depth > DEEPEST {
            return Value::unknown();
        }
        match yaml {
            serde_yaml::Value::Null => Value::Null,
            serde_yaml::Value::Bool(b) => Value::Bool(*b),
            serde_yaml::Value::Number(n) => Value::Number(n.as_f64().unwrap_or(f64::NAN)),
            serde_yaml::Value::String(s) => Value::Text(s.clone()),
            serde_yaml::Value::Sequence(items) => {
                Value::List(items.iter().map(|i| Value::from_yaml_at(i, depth + 1)).collect())
            }
            serde_yaml::Value::Mapping(_) => Value::Unknown(Some(true)),
            serde_yaml::Value::Tagged(_) => Value::unknown(),
        }
    }

    pub fn truthy(&self) -> Tri {
        match self {
            Value::Null => Tri::False,
            Value::Bool(b) => Tri::of(*b),
            Value::Number(n) => Tri::of(*n != 0.0 && !n.is_nan()),
            Value::Text(s) => Tri::of(!s.is_empty()),
            Value::List(_) | Value::Object(_) => Tri::True,
            Value::Unknown(Some(b)) => Tri::of(*b),
            Value::Unknown(None) => Tri::Unknown,
        }
    }

    /// As the text a `${{ }}` leaves in a string. `None` for what is not known.
    pub fn text(&self) -> Option<String> {
        match self {
            Value::Null => Some(String::new()),
            Value::Bool(b) => Some(b.to_string()),
            Value::Number(n) => Some(number_text(*n)),
            Value::Text(s) => Some(s.clone()),
            Value::List(_) | Value::Object(_) | Value::Unknown(_) => None,
        }
    }

    pub fn is_unknown(&self) -> bool {
        matches!(self, Value::Unknown(_))
    }

    pub fn from_json(json: &serde_json::Value) -> Value {
        from_json(json, 0)
    }

    /// As JSON; `None` when a part is not known.
    pub fn to_json(&self) -> Option<serde_json::Value> {
        Some(match self {
            Value::Null => serde_json::Value::Null,
            Value::Bool(b) => serde_json::Value::Bool(*b),
            Value::Number(n) if n.fract() == 0.0 && n.abs() < 1e15 => serde_json::Value::from(*n as i64),
            Value::Number(n) => serde_json::Number::from_f64(*n).map_or(serde_json::Value::Null, serde_json::Value::Number),
            Value::Text(s) => serde_json::Value::String(s.clone()),
            Value::List(items) => serde_json::Value::Array(items.iter().map(Value::to_json).collect::<Option<_>>()?),
            Value::Object(map) => {
                let pairs: Option<serde_json::Map<String, serde_json::Value>> = map.iter().map(|(name, value)| Some((name.clone(), value.to_json()?))).collect();
                serde_json::Value::Object(pairs?)
            }
            Value::Unknown(_) => return None,
        })
    }

    /// The part of a value under a name: what an object or a list does not have is null, and so is a part of a plain value.
    fn member(&self, name: &str) -> Value {
        match self {
            Value::Object(map) => map.iter().find(|(key, _)| key.eq_ignore_ascii_case(name)).map_or(Value::Null, |(_, value)| value.clone()),
            Value::List(items) => name.parse::<usize>().ok().and_then(|at| items.get(at)).cloned().unwrap_or(Value::Null),
            Value::Unknown(_) => Value::unknown(),
            _ => Value::Null,
        }
    }

    /// `value.*`: the values inside.
    fn all(&self) -> Value {
        match self {
            Value::Object(map) => Value::List(map.values().cloned().collect()),
            Value::List(_) => self.clone(),
            Value::Unknown(_) => Value::unknown(),
            _ => Value::List(Vec::new()),
        }
    }

    /// The value at the end of a path (`commits.*.message`). After a `*` every value of the list is asked, and one without the name is left
    /// out.
    fn walk<'a>(&self, mut parts: impl Iterator<Item = &'a str> + Clone) -> Value {
        let mut at = self.clone();
        while let Some(part) = parts.next() {
            if part != "*" {
                at = at.member(part);
                continue;
            }
            let Value::List(items) = at.all() else { return Value::unknown() };
            if parts.clone().next().is_none() {
                return Value::List(items);
            }
            let found = items.iter().map(|item| item.walk(parts.clone())).filter(|value| *value != Value::Null);
            return Value::List(found.flat_map(|value| if parts.clone().any(|p| p == "*") { flat(value) } else { vec![value] }).collect());
        }
        at
    }
}

fn flat(value: Value) -> Vec<Value> {
    match value {
        Value::List(items) => items,
        other => vec![other],
    }
}

/// How the steps before this one came out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RunStatus {
    pub failed: bool,
    pub cancelled: bool,
}

fn number_text(n: f64) -> String {
    if n.is_nan() {
        "NaN".to_string()
    } else if n.fract() == 0.0 && n.abs() < 1e15 {
        format!("{}", n as i64)
    } else {
        format!("{n}")
    }
}

/// The variable that azci sets in every run, and its value. A job with `if: vars.CI_HOME == 'azci'` runs on one's own machines only: GitHub has no
/// such variable, takes it for an empty text, and hands a job whose `if` is false to no runner.
pub static CI_HOME: (&str, &str) = ("vars.ci_home", "azci");

/// What is known: names such as `matrix.os`, `env.CI` or `github.event_name`.
#[derive(Clone, Debug, Default)]
pub struct Context {
    /// In lower case, with dots.
    names: BTreeMap<String, Value>,
    /// The matrix of the job is known. A name under it that is not there is null.
    matrix: bool,
    /// Axes of the matrix that are made up when the workflow runs, in lower case.
    unknown_axes: Vec<String>,
    /// Prefixes whose names are all known: one that is not set is null (`github.event.inputs` of a run
    /// without an event input), in lower case.
    null_under: Vec<String>,
    /// Prefixes whose names are known only when they are set, also below a prefix of `null_under`, in lower case.
    unknown_under: Vec<String>,
    /// Known while the job runs: `success()` and its like.
    status: Option<RunStatus>,
    /// What `hashFiles` says of the folder of the job while it runs.
    digests: Option<Digests>,
}

impl Context {
    pub fn new() -> Context {
        Context::default()
    }

    /// The bytes that its names and values take.
    pub(crate) fn size(&self) -> usize {
        self.names.iter().map(|(name, value)| name.len() + value.size()).sum()
    }

    pub fn set(&mut self, name: &str, value: Value) {
        self.names.insert(name.to_ascii_lowercase(), value);
    }

    /// Every name under `prefix` that is not set is null, not unknown.
    pub fn set_null_under(&mut self, prefix: &str) {
        self.null_under.push(prefix.to_ascii_lowercase());
    }

    /// A name under `prefix` that is not set is not known, whatever is said of a longer or shorter prefix.
    pub fn set_unknown_under(&mut self, prefix: &str) {
        self.unknown_under.push(prefix.to_ascii_lowercase());
    }

    /// How the steps before the one that is asked about came out.
    pub fn set_status(&mut self, status: RunStatus) {
        self.status = Some(status);
    }

    /// The folder whose files `hashFiles` reads, and who opens them. The files are as they are now: the next step sets it again.
    pub fn set_folder(&mut self, folder: &Path, worker: &Result<Worker, String>) {
        self.digests = Some(Digests::of(folder, worker));
    }

    /// What `hashFiles` was asked for so far.
    pub fn digests(&self) -> Option<&Digests> {
        self.digests.as_ref()
    }

    /// The cell of a matrix: `os` and its value, `family.key` and its value.
    pub fn set_matrix(&mut self, cell: &[(String, serde_yaml::Value)]) {
        self.matrix = true;
        for (key, value) in cell {
            self.set_flat(&format!("matrix.{key}"), value, 0);
        }
    }

    /// An axis of the matrix whose values are made up when the workflow runs: `matrix.<axis>`
    /// and what is under it are not known.
    pub fn set_matrix_unknown(&mut self, axis: &str) {
        self.unknown_axes.push(axis.to_ascii_lowercase());
    }

    fn set_flat(&mut self, name: &str, value: &serde_yaml::Value, depth: usize) {
        if let serde_yaml::Value::Mapping(map) = value {
            self.set(name, Value::Unknown(Some(true)));
            if depth < 16 {
                for (key, inner) in map {
                    if let Some(key) = key.as_str() {
                        self.set_flat(&format!("{name}.{key}"), inner, depth + 1);
                    }
                }
            }
        } else {
            self.set(name, Value::from_yaml(value));
        }
    }

    pub fn get(&self, path: &str) -> Value {
        let path = path.to_ascii_lowercase();
        let under_unknown = self.unknown_axes.iter().any(|axis| {
            path.strip_prefix("matrix.")
                .is_some_and(|rest| rest == axis || rest.strip_prefix(axis.as_str()).is_some_and(|more| more.starts_with('.')))
        });
        if under_unknown {
            return Value::unknown();
        }
        let known = self.names.get(&path).cloned();
        if path.starts_with("matrix.") || path == "matrix" {
            // the matrix of a cell has all its names: any other is null
            return match (self.matrix, known) {
                (true, Some(value)) => value,
                (true, None) => Value::Null,
                (false, _) => Value::unknown(),
            };
        }
        if known.is_none() && self.unknown_under.iter().any(|prefix| path == *prefix || path.strip_prefix(prefix.as_str()).is_some_and(|rest| rest.starts_with('.'))) {
            return Value::unknown();
        }
        if known.is_none() {
            // the payload of an event is one value: the longest name in front of the path that holds one is asked for the rest
            let cuts: Vec<usize> = path.match_indices('.').map(|(at, _)| at).collect();
            for at in cuts.into_iter().rev() {
                if let Some(whole @ (Value::Object(_) | Value::List(_))) = self.names.get(&path[..at]) {
                    return whole.walk(path[at + 1..].split('.'));
                }
            }
        }
        if known.is_none() && path == CI_HOME.0 {
            return Value::Text(CI_HOME.1.to_string());
        }
        if known.is_none() && self.null_under.iter().any(|prefix| path.strip_prefix(prefix.as_str()).is_some_and(|rest| rest.starts_with('.'))) {
            return Value::Null;
        }
        known.unwrap_or_else(Value::unknown)
    }

    /// The names that are set under `prefix` (`github.event.inputs`), each without the prefix, in lower case.
    pub fn under(&self, prefix: &str) -> Vec<(String, Value)> {
        let under = format!("{}.", prefix.to_ascii_lowercase());
        self.names
            .iter()
            .filter_map(|(name, value)| name.strip_prefix(under.as_str()).map(|rest| (rest.to_string(), value.clone())))
            .collect()
    }

    /// A copy that knows nothing under `prefix`: not its names, and not that the rest of them are null.
    pub fn without(&self, prefix: &str) -> Context {
        let prefix = prefix.to_ascii_lowercase();
        let under = format!("{prefix}.");
        let mut out = self.clone();
        out.names.retain(|name, _| *name != prefix && !name.starts_with(under.as_str()));
        out.null_under.retain(|name| *name != prefix && !name.starts_with(under.as_str()));
        out
    }

    /// Everything under a name as one object, when all of it is known: `toJSON(steps)`, `toJSON(matrix)`.
    fn whole(&self, prefix: &str) -> Value {
        let prefix = prefix.to_ascii_lowercase();
        let open = self.unknown_under.iter().any(|name| *name == prefix || name.strip_prefix(prefix.as_str()).is_some_and(|rest| rest.starts_with('.')));
        if open {
            return Value::unknown();
        }
        let complete = self.null_under.contains(&prefix) || (prefix == "matrix" && self.matrix && self.unknown_axes.is_empty());
        if !complete {
            return Value::unknown();
        }
        let mut out = BTreeMap::new();
        for (name, value) in self.under(&prefix) {
            // the name of a mapping stands beside its parts
            if value == Value::Unknown(Some(true)) {
                continue;
            }
            let mut at = &mut out;
            let mut parts = name.split('.').peekable();
            while let Some(part) = parts.next() {
                if parts.peek().is_none() {
                    at.insert(part.to_string(), value.clone());
                    break;
                }
                let inner = at.entry(part.to_string()).or_insert_with(|| Value::Object(BTreeMap::new()));
                let Value::Object(map) = inner else { break };
                at = map;
            }
        }
        Value::Object(out)
    }
}

#[derive(Debug, PartialEq)]
enum Token {
    Text(String),
    Number(f64),
    Name(String),
    Open,
    Close,
    OpenIndex,
    CloseIndex,
    Comma,
    Not,
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    And,
    Or,
    /// `.name` behind a bracket: `fromJSON(x).name`.
    Member(String),
}

fn tokens(source: &str) -> Option<Vec<Token>> {
    let chars: Vec<char> = source.chars().collect();
    let mut out = Vec::new();
    let mut at = 0;
    while at < chars.len() {
        let c = chars[at];
        let next = chars.get(at + 1).copied();
        match c {
            c if c.is_whitespace() => at += 1,
            '\'' => {
                let mut text = String::new();
                at += 1;
                loop {
                    match (chars.get(at), chars.get(at + 1)) {
                        (Some('\''), Some('\'')) => {
                            text.push('\'');
                            at += 2;
                        }
                        (Some('\''), _) => {
                            at += 1;
                            break;
                        }
                        (Some(c), _) => {
                            text.push(*c);
                            at += 1;
                        }
                        (None, _) => return None,
                    }
                }
                out.push(Token::Text(text));
            }
            '(' => {
                out.push(Token::Open);
                at += 1;
            }
            ')' => {
                out.push(Token::Close);
                at += 1;
            }
            '[' => {
                out.push(Token::OpenIndex);
                at += 1;
            }
            ']' => {
                out.push(Token::CloseIndex);
                at += 1;
            }
            ',' => {
                out.push(Token::Comma);
                at += 1;
            }
            '!' if next == Some('=') => {
                out.push(Token::NotEqual);
                at += 2;
            }
            '!' => {
                out.push(Token::Not);
                at += 1;
            }
            '=' if next == Some('=') => {
                out.push(Token::Equal);
                at += 2;
            }
            '<' if next == Some('=') => {
                out.push(Token::LessEqual);
                at += 2;
            }
            '<' => {
                out.push(Token::Less);
                at += 1;
            }
            '>' if next == Some('=') => {
                out.push(Token::GreaterEqual);
                at += 2;
            }
            '>' => {
                out.push(Token::Greater);
                at += 1;
            }
            '&' if next == Some('&') => {
                out.push(Token::And);
                at += 2;
            }
            '|' if next == Some('|') => {
                out.push(Token::Or);
                at += 2;
            }
            c if c.is_ascii_digit() || (c == '-' && next.is_some_and(|n| n.is_ascii_digit())) => {
                let start = at;
                at += 1;
                while at < chars.len()
                    && (chars[at].is_ascii_alphanumeric() || chars[at] == '.' || chars[at] == '-')
                {
                    at += 1;
                }
                let word: String = chars[start..at].iter().collect();
                out.push(Token::Number(word.parse().ok()?));
            }
            '.' if matches!(out.last(), Some(Token::Close | Token::CloseIndex)) => {
                let start = at + 1;
                at = start;
                while at < chars.len() && (chars[at].is_ascii_alphanumeric() || "_-.*".contains(chars[at])) {
                    at += 1;
                }
                let names: String = chars[start..at].iter().collect();
                if names.split('.').any(str::is_empty) {
                    return None;
                }
                out.extend(names.split('.').map(|name| Token::Member(name.to_string())));
            }
            c if c.is_ascii_alphabetic() || c == '_' => {
                let start = at;
                while at < chars.len()
                    && (chars[at].is_ascii_alphanumeric() || "_-.*".contains(chars[at]))
                {
                    at += 1;
                }
                out.push(Token::Name(chars[start..at].iter().collect()));
            }
            _ => return None,
        }
    }
    Some(out)
}

enum Ast {
    Literal(Value),
    Path(String),
    /// A value and what is asked of it: a name, an index worked out, or `*`.
    Member(Box<Ast>, Box<Ast>),
    Star(Box<Ast>),
    /// The name asked of every value of a list, behind a `*`.
    Each(Box<Ast>, String),
    Call(String, Vec<Ast>),
    Not(Box<Ast>),
    Binary(Operator, Box<Ast>, Box<Ast>),
}

#[derive(Clone, Copy)]
enum Operator {
    Or,
    And,
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
}

struct Parser {
    tokens: Vec<Token>,
    at: usize,
    depth: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn take(&mut self, token: Token) -> bool {
        if self.peek() == Some(&token) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    fn enter(&mut self) -> Option<()> {
        self.depth += 1;
        (self.depth <= DEEPEST).then_some(())
    }

    fn or(&mut self) -> Option<Ast> {
        self.enter()?;
        let mut left = self.and()?;
        while self.take(Token::Or) {
            let right = self.and()?;
            left = Ast::Binary(Operator::Or, Box::new(left), Box::new(right));
        }
        self.depth -= 1;
        Some(left)
    }

    fn and(&mut self) -> Option<Ast> {
        let mut left = self.compare()?;
        while self.take(Token::And) {
            let right = self.compare()?;
            left = Ast::Binary(Operator::And, Box::new(left), Box::new(right));
        }
        Some(left)
    }

    fn compare(&mut self) -> Option<Ast> {
        let mut left = self.unary()?;
        loop {
            let operator = match self.peek() {
                Some(Token::Equal) => Operator::Equal,
                Some(Token::NotEqual) => Operator::NotEqual,
                Some(Token::Less) => Operator::Less,
                Some(Token::LessEqual) => Operator::LessEqual,
                Some(Token::Greater) => Operator::Greater,
                Some(Token::GreaterEqual) => Operator::GreaterEqual,
                _ => return Some(left),
            };
            self.at += 1;
            let right = self.unary()?;
            left = Ast::Binary(operator, Box::new(left), Box::new(right));
        }
    }

    fn unary(&mut self) -> Option<Ast> {
        if self.take(Token::Not) {
            self.enter()?;
            let inner = self.unary()?;
            self.depth -= 1;
            return Some(Ast::Not(Box::new(inner)));
        }
        self.primary()
    }

    fn primary(&mut self) -> Option<Ast> {
        let token = self.tokens.get(self.at)?;
        match token {
            Token::Number(n) => {
                let n = *n;
                self.at += 1;
                Some(Ast::Literal(Value::Number(n)))
            }
            Token::Text(s) => {
                let s = s.clone();
                self.at += 1;
                Some(Ast::Literal(Value::Text(s)))
            }
            Token::Open => {
                self.at += 1;
                let inner = self.or()?;
                if !self.take(Token::Close) {
                    return None;
                }
                self.indexed(inner)
            }
            Token::Name(name) => {
                let name = name.clone();
                self.at += 1;
                if self.take(Token::Open) {
                    let call = self.call(name)?;
                    return self.indexed(call);
                }
                match name.to_ascii_lowercase().as_str() {
                    "true" => return Some(Ast::Literal(Value::Bool(true))),
                    "false" => return Some(Ast::Literal(Value::Bool(false))),
                    "null" => return Some(Ast::Literal(Value::Null)),
                    "nan" => return Some(Ast::Literal(Value::Number(f64::NAN))),
                    _ => {}
                }
                self.indexed(Ast::Path(name))
            }
            _ => None,
        }
    }

    /// What stands behind a name or a call: `name['key']` is `name.key`; `[...]` and `.name` ask the value.
    fn indexed(&mut self, mut ast: Ast) -> Option<Ast> {
        let text = |text: String| Box::new(Ast::Literal(Value::Text(text)));
        for _ in 0..DEEPEST {
            if let Some(Token::Member(name)) = self.peek() {
                let name = name.clone();
                self.at += 1;
                ast = match ast {
                    Ast::Path(path) => Ast::Path(format!("{path}.{name}")),
                    other if name == "*" => Ast::Star(Box::new(other)),
                    list @ (Ast::Star(_) | Ast::Each(..)) => Ast::Each(Box::new(list), name),
                    other => Ast::Member(Box::new(other), text(name)),
                };
                continue;
            }
            if !self.take(Token::OpenIndex) {
                return Some(ast);
            }
            let index = self.or()?;
            if !self.take(Token::CloseIndex) {
                return None;
            }
            ast = match (ast, index) {
                // a name with a dot in it stays one name
                (Ast::Path(path), Ast::Literal(Value::Text(key))) if !key.contains('.') => Ast::Path(format!("{path}.{key}")),
                (Ast::Path(path), Ast::Literal(Value::Number(n))) => Ast::Path(format!("{path}.{}", number_text(n))),
                (other, index) => Ast::Member(Box::new(other), Box::new(index)),
            };
        }
        None
    }

    fn call(&mut self, name: String) -> Option<Ast> {
        let mut args = Vec::new();
        if !self.take(Token::Close) {
            loop {
                args.push(self.or()?);
                if self.take(Token::Close) {
                    break;
                }
                if !self.take(Token::Comma) {
                    return None;
                }
                if args.len() > 64 {
                    return None;
                }
            }
        }
        Some(Ast::Call(name.to_ascii_lowercase(), args))
    }
}

fn parse(source: &str) -> Option<Ast> {
    if source.len() > LONGEST {
        return None;
    }
    let mut parser = Parser { tokens: tokens(source)?, at: 0, depth: 0 };
    let ast = parser.or()?;
    (parser.at == parser.tokens.len()).then_some(ast)
}

fn number_of(value: &Value) -> Option<f64> {
    match value {
        Value::Null => Some(0.0),
        Value::Bool(b) => Some(f64::from(u8::from(*b))),
        Value::Number(n) => Some(*n),
        Value::Text(s) if holds_secret(s) => None,
        Value::Text(s) if s.trim().is_empty() => Some(0.0),
        Value::Text(s) => Some(s.trim().parse().unwrap_or(f64::NAN)),
        Value::List(_) | Value::Object(_) | Value::Unknown(_) => None,
    }
}

/// `==` as GitHub does it: the same kind of value is compared as it is, text without regard
/// to case, anything else as numbers. `None` when a side is not known.
fn loose_equal(a: &Value, b: &Value) -> Option<bool> {
    match (a, b) {
        (Value::Unknown(_), _) | (_, Value::Unknown(_)) => None,
        (Value::List(_) | Value::Object(_), _) | (_, Value::List(_) | Value::Object(_)) => None,
        // the text of a secret is not here: that it is given is all that is known, and a secret that is given is not empty
        (Value::Text(x), Value::Text(y)) if holds_secret(x) || holds_secret(y) => (x.is_empty() || y.is_empty()).then_some(false),
        (Value::Null, Value::Text(x)) | (Value::Text(x), Value::Null) if holds_secret(x) => Some(false),
        (Value::Null, Value::Null) => Some(true),
        (Value::Text(x), Value::Text(y)) => Some(x.eq_ignore_ascii_case(y)),
        (Value::Bool(x), Value::Bool(y)) => Some(x == y),
        _ => Some(number_of(a)? == number_of(b)?),
    }
}

fn ordered(a: &Value, b: &Value) -> Option<std::cmp::Ordering> {
    if let (Value::Text(x), Value::Text(y)) = (a, b) {
        return Some(x.to_ascii_lowercase().cmp(&y.to_ascii_lowercase()));
    }
    number_of(a)?.partial_cmp(&number_of(b)?)
}

fn answer(known: Option<bool>) -> Value {
    known.map_or_else(Value::unknown, Value::Bool)
}

fn eval(ast: &Ast, context: &Context) -> Value {
    match ast {
        Ast::Literal(value) => value.clone(),
        Ast::Path(path) => context.get(path),
        Ast::Star(inner) => eval(inner, context).all(),
        Ast::Each(inner, name) => match eval(inner, context) {
            Value::List(items) => Value::List(items.iter().map(|item| item.member(name)).filter(|value| *value != Value::Null).collect()),
            _ => Value::unknown(),
        },
        Ast::Member(inner, index) => {
            let index = eval(index, context);
            let Some(name) = index.text().filter(|name| !holds_secret(name)) else { return Value::unknown() };
            match inner.as_ref() {
                Ast::Path(path) if !name.contains('.') => context.get(&format!("{path}.{name}")),
                Ast::Path(path) => match context.get(path) {
                    Value::Unknown(_) => Value::unknown(),
                    whole => whole.member(&name),
                },
                other => eval(other, context).member(&name),
            }
        }
        Ast::Not(inner) => match eval(inner, context).truthy() {
            Tri::True => Value::Bool(false),
            Tri::False => Value::Bool(true),
            Tri::Unknown => Value::unknown(),
        },
        Ast::Binary(Operator::And, left, right) => {
            let left = eval(left, context);
            match left.truthy() {
                Tri::False => left,
                Tri::True => eval(right, context),
                Tri::Unknown => {
                    let right = eval(right, context);
                    // false whichever way the left side goes
                    if right.truthy() == Tri::False {
                        Value::Bool(false)
                    } else {
                        Value::unknown()
                    }
                }
            }
        }
        Ast::Binary(Operator::Or, left, right) => {
            let left = eval(left, context);
            match left.truthy() {
                Tri::True => left,
                Tri::False => eval(right, context),
                Tri::Unknown => {
                    let right = eval(right, context);
                    if right.truthy() == Tri::True {
                        Value::Unknown(Some(true))
                    } else {
                        Value::unknown()
                    }
                }
            }
        }
        Ast::Binary(operator, left, right) => {
            let (a, b) = (eval(left, context), eval(right, context));
            match operator {
                Operator::Equal => answer(loose_equal(&a, &b)),
                Operator::NotEqual => answer(loose_equal(&a, &b).map(|same| !same)),
                _ => {
                    if a.is_unknown() || b.is_unknown() {
                        return Value::unknown();
                    }
                    if [&a, &b].iter().any(|side| matches!(side, Value::Text(text) if holds_secret(text))) {
                        return Value::unknown();
                    }
                    // comparing with NaN is false
                    match ordered(&a, &b) {
                        Some(o) => Value::Bool(match operator {
                            Operator::Less => o.is_lt(),
                            Operator::LessEqual => o.is_le(),
                            Operator::Greater => o.is_gt(),
                            _ => o.is_ge(),
                        }),
                        None => Value::Bool(false),
                    }
                }
            }
        }
        Ast::Call(name, args) => call(name, args, context),
    }
}

fn from_json(json: &serde_json::Value, depth: usize) -> Value {
    if depth > DEEPEST {
        return Value::unknown();
    }
    match json {
        serde_json::Value::Null => Value::Null,
        serde_json::Value::Bool(b) => Value::Bool(*b),
        serde_json::Value::Number(n) => Value::Number(n.as_f64().unwrap_or(f64::NAN)),
        // a JSON text can hold the mark of a secret as an escape
        serde_json::Value::String(s) => Value::Text(crate::ci_secrets::foreign(s)),
        serde_json::Value::Array(items) => {
            Value::List(items.iter().map(|i| from_json(i, depth + 1)).collect())
        }
        serde_json::Value::Object(map) => Value::Object(map.iter().map(|(name, value)| (name.clone(), from_json(value, depth + 1))).collect()),
    }
}

fn call(name: &str, args: &[Ast], context: &Context) -> Value {
    let values: Vec<Value> = args.iter().map(|a| eval(a, context)).collect();
    match (name, values.as_slice()) {
        // true whatever happened before
        ("always", []) => Value::Bool(true),
        ("success" | "failure" | "cancelled", []) => match (context.status, name) {
            (None, _) => Value::unknown(),
            (Some(status), "success") => Value::Bool(!status.failed && !status.cancelled),
            (Some(status), "failure") => Value::Bool(status.failed),
            (Some(status), _) => Value::Bool(status.cancelled),
        },
        ("contains" | "startswith" | "endswith", [text, part]) if [text, part].iter().any(|v| matches!(v, Value::Text(t) if holds_secret(t))) => Value::unknown(),
        ("contains", [search, item]) => match search {
            Value::List(items) => {
                let mut unsure = false;
                for each in items {
                    match loose_equal(each, item) {
                        Some(true) => return Value::Bool(true),
                        Some(false) => {}
                        None => unsure = true,
                    }
                }
                if unsure || item.is_unknown() {
                    Value::unknown()
                } else {
                    Value::Bool(false)
                }
            }
            Value::Unknown(_) => Value::unknown(),
            other => match (other.text(), item.text()) {
                (Some(a), Some(b)) => {
                    Value::Bool(a.to_ascii_lowercase().contains(&b.to_ascii_lowercase()))
                }
                _ => Value::unknown(),
            },
        },
        ("startswith", [text, prefix]) => match (text.text(), prefix.text()) {
            (Some(a), Some(b)) => {
                Value::Bool(a.to_ascii_lowercase().starts_with(&b.to_ascii_lowercase()))
            }
            _ => Value::unknown(),
        },
        ("endswith", [text, suffix]) => match (text.text(), suffix.text()) {
            (Some(a), Some(b)) => {
                Value::Bool(a.to_ascii_lowercase().ends_with(&b.to_ascii_lowercase()))
            }
            _ => Value::unknown(),
        },
        ("fromjson", [Value::Text(text)]) if text.len() <= LONGEST_MADE && !holds_secret(text) => {
            serde_json::from_str::<serde_json::Value>(text)
                .map_or_else(|_| Value::unknown(), |json| from_json(&json, 0))
        }
        ("tojson", [value]) => {
            let value = match (&args[0], value) {
                (Ast::Path(path), Value::Unknown(_)) => context.whole(path),
                _ => value.clone(),
            };
            let text = value.to_json().and_then(|json| serde_json::to_string_pretty(&json).ok());
            // the marks of a secret would be written as an escape
            text.filter(|text| !text.contains("\\u0001")).map_or_else(Value::unknown, Value::Text)
        }
        ("format", [Value::Text(pattern), rest @ ..]) => formatted(pattern, rest).map_or_else(Value::unknown, Value::Text),
        ("join", [list, rest @ ..]) if rest.len() <= 1 => {
            let separator = match rest.first() {
                None => Some(",".to_string()),
                Some(value) => value.text(),
            };
            let texts: Option<Vec<String>> = match list {
                Value::List(items) => items.iter().map(Value::text).collect(),
                other => other.text().map(|text| vec![text]),
            };
            match (texts, separator) {
                (Some(texts), Some(separator)) => Value::Text(texts.join(&separator)),
                _ => Value::unknown(),
            }
        }
        ("hashfiles", patterns) if !patterns.is_empty() => match (&context.digests, patterns.iter().map(Value::text).collect::<Option<Vec<String>>>()) {
            // `no_digest_in` says why there is none
            (Some(digests), Some(patterns)) => digests.hash(&patterns).map_or_else(|_| Value::unknown(), Value::Text),
            _ => Value::unknown(),
        },
        // any other function is not one of GitHub's
        _ => Value::unknown(),
    }
}

/// `format('{0}-{1}', a, b)`: `{{` and `}}` are the brackets themselves.
fn formatted(pattern: &str, values: &[Value]) -> Option<String> {
    let mut out = String::new();
    let mut chars = pattern.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '{' if chars.peek() == Some(&'{') => {
                chars.next();
                out.push('{');
            }
            '}' if chars.peek() == Some(&'}') => {
                chars.next();
                out.push('}');
            }
            '{' => {
                let mut number = String::new();
                loop {
                    match chars.next()? {
                        '}' => break,
                        digit if digit.is_ascii_digit() && number.len() < 4 => number.push(digit),
                        _ => return None,
                    }
                }
                out.push_str(&values.get(number.parse::<usize>().ok()?)?.text()?);
            }
            '}' => return None,
            other => out.push(other),
        }
        if out.len() > LONGEST_MADE {
            return None;
        }
    }
    Some(out)
}

/// Where the `}}` stands that ends an expression: one inside a text (`'{"a": {"b": 1}}'`) does not end it.
fn end_of(source: &str) -> Option<usize> {
    let mut quoted = false;
    for (at, c) in source.char_indices() {
        match c {
            '\'' => quoted = !quoted,
            '}' if !quoted && source[at..].starts_with("}}") => return Some(at),
            _ => {}
        }
    }
    None
}

/// The value of one expression, without `${{ }}` around it.
pub fn evaluate(source: &str, context: &Context) -> Value {
    match parse(source) {
        Some(ast) => eval(&ast, context),
        None => Value::unknown(),
    }
}

/// A text with `${{ }}` in it, as the text it becomes. Unknown when a part is, and when it would be longer than [`LONGEST_MADE`].
pub fn interpolate(template: &str, context: &Context) -> Value {
    let mut out = String::new();
    let mut rest = template;
    let mut parts = 0;
    while let Some(start) = rest.find("${{") {
        parts += 1;
        if parts > MOST_PARTS {
            return Value::unknown();
        }
        out.push_str(&rest[..start]);
        let after = &rest[start + 3..];
        let Some(end) = end_of(after) else {
            return Value::unknown();
        };
        match evaluate(&after[..end], context).text() {
            Some(text) if out.len() + text.len() <= LONGEST_MADE => out.push_str(&text),
            _ => return Value::unknown(),
        }
        rest = &after[end + 2..];
    }
    out.push_str(rest);
    Value::Text(out)
}

/// A text with the `${{ }}` that are known put in. A part that is not known stays as written, and so does one that would make the text longer
/// than [`LONGEST_MADE`].
pub fn fill(template: &str, context: &Context) -> String {
    let mut out = String::new();
    let mut rest = template;
    let mut parts = 0;
    while let Some(start) = rest.find("${{") {
        parts += 1;
        let after = &rest[start + 3..];
        let end = end_of(after);
        let (Some(end), true) = (end, parts <= MOST_PARTS) else { break };
        out.push_str(&rest[..start]);
        match evaluate(&after[..end], context).text() {
            Some(text) if out.len() + text.len() <= LONGEST_MADE => out.push_str(&text),
            _ => out.push_str(&rest[start..start + 3 + end + 2]),
        }
        rest = &after[end + 2..];
    }
    out.push_str(rest);
    out
}

/// The names an expression reads, without `${{ }}` around it: `github.event.inputs.run_mode`, `secrets.TOKEN`. The name of a
/// function (`hashFiles`) and the words `true`, `false` and `null` are not names that are read.
pub fn references(source: &str) -> Vec<String> {
    let Some(tokens) = tokens(source) else { return Vec::new() };
    let mut out = Vec::new();
    for (at, token) in tokens.iter().enumerate() {
        let Token::Name(name) = token else { continue };
        if matches!(tokens.get(at + 1), Some(Token::Open)) {
            continue;
        }
        if matches!(name.as_str(), "true" | "false" | "null") {
            continue;
        }
        if !out.contains(name) {
            out.push(name.clone());
        }
    }
    out
}

/// The expressions inside the `${{ }}` of a text, in the order they come.
pub fn parts(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find("${{") {
        let after = &rest[start + 3..];
        let Some(end) = end_of(after) else { break };
        if out.len() >= MOST_PARTS {
            break;
        }
        out.push(after[..end].to_string());
        rest = &after[end + 2..];
    }
    out
}

/// The names read by every `${{ }}` of a text, once each, in the order they come.
pub fn references_in(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut rest = text;
    let mut parts = 0;
    while let Some(start) = rest.find("${{") {
        parts += 1;
        let after = &rest[start + 3..];
        let Some(end) = end_of(after) else { break };
        if parts > MOST_PARTS {
            break;
        }
        for name in references(&after[..end]) {
            if !out.contains(&name) {
                out.push(name);
            }
        }
        rest = &after[end + 2..];
    }
    out
}

/// The expression in a text that is one `${{ }}` and nothing else.
fn alone(source: &str) -> Option<&str> {
    let rest = source.trim().strip_prefix("${{")?;
    rest.strip_suffix("}}").filter(|inner| end_of(rest) == Some(inner.len()))
}

/// The value of a text of the file: an expression that stands alone keeps its kind (`${{ inputs.flag }}` is true or false), any other text is
/// filled.
pub fn value_of(text: &str, context: &Context) -> Value {
    match alone(text) {
        Some(inner) => evaluate(inner, context),
        None => interpolate(text, context),
    }
}

/// The names in the `${{ }}` of a text that have no value here, once each. An expression that is not worked out for another reason (a function
/// that is not known, a comparison with a secret) is named by its text. Empty when the text is known.
pub fn unknown_in(text: &str, context: &Context) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for part in parts(text) {
        unknown_names(&part, context, &mut out);
    }
    if out.is_empty() && text.contains("${{") && interpolate(text, context).is_unknown() {
        out.push(crate::textfmt::cut(text.trim(), 120));
    }
    out
}

/// [`unknown_in`] for an `if:`, which may stand without `${{ }}`.
pub fn unknown_in_condition(source: &str, context: &Context) -> Vec<String> {
    let mut out = Vec::new();
    if source.contains("${{") {
        return unknown_in(source, context);
    }
    unknown_names(source, context, &mut out);
    out
}

fn unknown_names(part: &str, context: &Context, out: &mut Vec<String>) {
    let value = evaluate(part, context);
    if !value.is_unknown() && value.text().is_some() {
        return;
    }
    let mut named = false;
    for name in references(part) {
        if context.get(&name).is_unknown() {
            named = true;
            if !out.contains(&name) {
                out.push(name);
            }
        }
    }
    if !named {
        let shown = format!("the expression {}", crate::textfmt::cut(part.trim(), 120));
        if !out.contains(&shown) {
            out.push(shown);
        }
    }
}

/// Why a `hashFiles` in a text that is not known has no answer, for example the folder that it could not read. The text is an `if:` where it has no `${{ }}`.
/// No file is read for this: only what was asked for before counts, and `false && hashFiles('x')` asks for nothing.
pub fn no_digest_in(text: &str, context: &Context) -> Option<String> {
    let digests = context.digests.as_ref()?;
    let sources = if text.contains("${{") { parts(text) } else { vec![text.to_string()] };
    sources.iter().filter_map(|source| parse(source)).find_map(|ast| no_digest(&ast, context, digests))
}

fn no_digest(ast: &Ast, context: &Context, digests: &Digests) -> Option<String> {
    let inner = |ast: &Ast| no_digest(ast, context, digests);
    match ast {
        Ast::Literal(_) | Ast::Path(_) => None,
        Ast::Star(one) | Ast::Each(one, _) | Ast::Not(one) => inner(one),
        Ast::Member(one, other) | Ast::Binary(_, one, other) => inner(one).or_else(|| inner(other)),
        Ast::Call(name, args) if name == "hashfiles" => {
            let patterns = args.iter().map(|arg| eval(arg, context).text()).collect::<Option<Vec<String>>>()?;
            digests.known(&patterns)?.err()
        }
        Ast::Call(_, args) => args.iter().find_map(inner),
    }
}

/// An `if:` of a job or a step. With `${{ }}` around all of it the expression is inside;
/// without, it is the whole text.
pub fn condition(source: &str, context: &Context) -> Tri {
    let source = source.trim();
    if source.is_empty() {
        return Tri::True;
    }
    match alone(source) {
        Some(inner) => evaluate(inner, context).truthy(),
        None if source.contains("${{") => interpolate(source, context).truthy(),
        None => evaluate(source, context).truthy(),
    }
}

#[cfg(test)]
#[path = "expr_test.rs"]
mod tests;
