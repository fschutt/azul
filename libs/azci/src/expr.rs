//! The expressions of a GitHub workflow: `if: matrix.os == 'macos-15'` and `${{ ... }}`.
//!
//! The reader knows the matrix of a job and the platform it runs on, but not what a step
//! prints, what an input is, or how a run ends. A value that is not known before the run is
//! `Value::Unknown`, and the answer to a condition is then `Tri::Unknown`. Nothing is
//! guessed: `a && b` is false when one side is known to be false, whatever the other is.
//!
//! An expression that cannot be read, is too long or is nested too deep is unknown as well.

use std::collections::BTreeMap;

/// Longer expressions are not read.
const LONGEST: usize = 8192;
/// Nested parentheses and calls deeper than this are not read.
const DEEPEST: usize = 64;
/// More `${{ }}` in one text than this are not read.
const MOST_PARTS: usize = 256;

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
    /// Not known before the run. Whether it counts as true may be known anyway.
    Unknown(Option<bool>),
}

impl Value {
    pub fn unknown() -> Value {
        Value::Unknown(None)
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
            Value::List(_) => Tri::True,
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
            Value::List(_) | Value::Unknown(_) => None,
        }
    }

    pub fn is_unknown(&self) -> bool {
        matches!(self, Value::Unknown(_))
    }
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
}

impl Context {
    pub fn new() -> Context {
        Context::default()
    }

    pub fn set(&mut self, name: &str, value: Value) {
        self.names.insert(name.to_ascii_lowercase(), value);
    }

    /// Every name under `prefix` that is not set is null, not unknown.
    pub fn set_null_under(&mut self, prefix: &str) {
        self.null_under.push(prefix.to_ascii_lowercase());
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
                self.take(Token::Close).then_some(inner)
            }
            Token::Name(name) => {
                let name = name.clone();
                self.at += 1;
                if self.take(Token::Open) {
                    return self.call(name);
                }
                match name.to_ascii_lowercase().as_str() {
                    "true" => return Some(Ast::Literal(Value::Bool(true))),
                    "false" => return Some(Ast::Literal(Value::Bool(false))),
                    "null" => return Some(Ast::Literal(Value::Null)),
                    "nan" => return Some(Ast::Literal(Value::Number(f64::NAN))),
                    _ => {}
                }
                self.indexed(name)
            }
            _ => None,
        }
    }

    /// `name['key']` is `name.key`. Another index is not known.
    fn indexed(&mut self, mut path: String) -> Option<Ast> {
        let mut dynamic = false;
        while self.take(Token::OpenIndex) {
            match (self.tokens.get(self.at), self.tokens.get(self.at + 1)) {
                (Some(Token::Text(key)), Some(Token::CloseIndex)) => {
                    path = format!("{path}.{key}");
                    self.at += 2;
                }
                (Some(Token::Number(n)), Some(Token::CloseIndex)) => {
                    path = format!("{path}.{}", number_text(*n));
                    self.at += 2;
                }
                _ => {
                    self.or()?;
                    if !self.take(Token::CloseIndex) {
                        return None;
                    }
                    dynamic = true;
                }
            }
        }
        if dynamic {
            Some(Ast::Literal(Value::unknown()))
        } else {
            Some(Ast::Path(path))
        }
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
        Value::Text(s) if s.trim().is_empty() => Some(0.0),
        Value::Text(s) => Some(s.trim().parse().unwrap_or(f64::NAN)),
        Value::List(_) | Value::Unknown(_) => None,
    }
}

/// `==` as GitHub does it: the same kind of value is compared as it is, text without regard
/// to case, anything else as numbers. `None` when a side is not known.
fn loose_equal(a: &Value, b: &Value) -> Option<bool> {
    match (a, b) {
        (Value::Unknown(_), _) | (_, Value::Unknown(_)) => None,
        (Value::List(_), _) | (_, Value::List(_)) => None,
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
        serde_json::Value::String(s) => Value::Text(s.clone()),
        serde_json::Value::Array(items) => {
            Value::List(items.iter().map(|i| from_json(i, depth + 1)).collect())
        }
        serde_json::Value::Object(_) => Value::Unknown(Some(true)),
    }
}

fn call(name: &str, args: &[Ast], context: &Context) -> Value {
    let values: Vec<Value> = args.iter().map(|a| eval(a, context)).collect();
    match (name, values.as_slice()) {
        // true whatever happened before
        ("always", []) => Value::Bool(true),
        ("success" | "failure" | "cancelled", []) => Value::unknown(),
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
        ("fromjson", [Value::Text(text)]) if text.len() <= LONGEST => {
            serde_json::from_str::<serde_json::Value>(text)
                .map_or_else(|_| Value::unknown(), |json| from_json(&json, 0))
        }
        // format, join, toJSON, hashFiles and the rest: not worked out
        _ => Value::unknown(),
    }
}

/// The value of one expression, without `${{ }}` around it.
pub fn evaluate(source: &str, context: &Context) -> Value {
    match parse(source) {
        Some(ast) => eval(&ast, context),
        None => Value::unknown(),
    }
}

/// A text with `${{ }}` in it, as the text it becomes. Unknown when a part is.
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
        let Some(end) = after.find("}}") else {
            return Value::unknown();
        };
        match evaluate(&after[..end], context).text() {
            Some(text) => out.push_str(&text),
            None => return Value::unknown(),
        }
        rest = &after[end + 2..];
    }
    out.push_str(rest);
    Value::Text(out)
}

/// A text with the `${{ }}` that are known put in. A part that is not known stays as written.
pub fn fill(template: &str, context: &Context) -> String {
    let mut out = String::new();
    let mut rest = template;
    let mut parts = 0;
    while let Some(start) = rest.find("${{") {
        parts += 1;
        let after = &rest[start + 3..];
        let end = after.find("}}");
        let (Some(end), true) = (end, parts <= MOST_PARTS) else { break };
        out.push_str(&rest[..start]);
        match evaluate(&after[..end], context).text() {
            Some(text) => out.push_str(&text),
            None => out.push_str(&rest[start..start + 3 + end + 2]),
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
        let Some(end) = after.find("}}") else { break };
        if out.len() >= MOST_PARTS {
            break;
        }
        out.push(after[..end].to_string());
        rest = &after[end + 2..];
    }
    out
}

/// The expression of a text that is one `${{ }}` and nothing else.
fn alone(text: &str) -> Option<&str> {
    text.trim().strip_prefix("${{").and_then(|rest| rest.strip_suffix("}}")).filter(|inner| !inner.contains("${{") && !inner.contains("}}"))
}

/// The value of a text of the file: an expression that stands alone keeps its kind (`${{ inputs.flag }}` is true or false), any other text is
/// filled.
pub fn value_of(text: &str, context: &Context) -> Value {
    match alone(text) {
        Some(inner) => evaluate(inner, context),
        None => interpolate(text, context),
    }
}

/// The names read by every `${{ }}` of a text, once each, in the order they come.
pub fn references_in(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut rest = text;
    let mut parts = 0;
    while let Some(start) = rest.find("${{") {
        parts += 1;
        let after = &rest[start + 3..];
        let Some(end) = after.find("}}") else { break };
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

/// An `if:` of a job or a step. With `${{ }}` around all of it the expression is inside;
/// without, it is the whole text.
pub fn condition(source: &str, context: &Context) -> Tri {
    let source = source.trim();
    if source.is_empty() {
        return Tri::True;
    }
    let inner = source
        .strip_prefix("${{")
        .and_then(|rest| rest.strip_suffix("}}"))
        .filter(|inner| !inner.contains("${{") && !inner.contains("}}"));
    match inner {
        Some(inner) => evaluate(inner, context).truthy(),
        None if source.contains("${{") => interpolate(source, context).truthy(),
        None => evaluate(source, context).truthy(),
    }
}

#[cfg(test)]
#[path = "expr_test.rs"]
mod tests;
