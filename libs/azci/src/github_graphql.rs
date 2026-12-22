//! The questions in GraphQL that `gh` asks about pull requests, issues and releases, answered from this machine (`github_api.rs`).
//!
//! A document is read whole and answered field by field from JSON objects of the kind that GitHub's schema names. A field that nobody has here is an
//! error with its name, as from a server whose schema does not have it: gh then says so and ends with an error. A field that GitHub would fill and
//! azci cannot is null, and the report says that more is known there.

use std::{
    borrow::Cow,
    collections::{BTreeMap, HashMap},
    ops::Range,
};

use serde_json::{json, Map, Value};

const MOST_TOKENS: usize = 20_000;
const DEEPEST: usize = 32;
/// The most fields of one answer: a fragment that names itself in many places does not fill the memory.
const MOST_FIELDS: usize = 200_000;
/// The most that the values of one question and its answer take, about.
const LARGEST_ANSWER: usize = 32 << 20;
/// The most fields at the top: each of them reads or writes the records of this machine.
const MOST_QUESTIONS: usize = 50;
/// The longest page of a list, as at GitHub.
const LONGEST_PAGE: usize = 100;

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Mark(char),
    /// `...`
    Spread,
    Name(String),
    Variable(String),
    Text(String),
    Number(String),
}

fn tokens(text: &str) -> Result<Vec<Token>, String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut at = 0;
    let word = |from: usize| (from..chars.len()).find(|at| !(chars[*at].is_ascii_alphanumeric() || chars[*at] == '_')).unwrap_or(chars.len());
    while at < chars.len() {
        if out.len() > MOST_TOKENS {
            return Err("the question is too long".to_string());
        }
        match chars[at] {
            c if c.is_whitespace() || c == ',' || c == '\u{feff}' => at += 1,
            '#' => at = (at..chars.len()).find(|at| chars[*at] == '\n').unwrap_or(chars.len()),
            '.' if chars[at..].starts_with(&['.', '.', '.']) => {
                out.push(Token::Spread);
                at += 3;
            }
            '"' if chars[at..].starts_with(&['"', '"', '"']) => {
                let end = (at + 3..chars.len()).find(|end| chars[*end..].starts_with(&['"', '"', '"'])).ok_or("a text has no end")?;
                out.push(Token::Text(chars[at + 3..end].iter().collect::<String>().trim().to_string()));
                at = end + 3;
            }
            '"' => {
                let mut end = at + 1;
                while end < chars.len() && chars[end] != '"' {
                    end += if chars[end] == '\\' { 2 } else { 1 };
                }
                let whole: String = chars.get(at..=end).ok_or("a text has no end")?.iter().collect();
                out.push(Token::Text(serde_json::from_str(&whole).map_err(|_| "a text cannot be read")?));
                at = end + 1;
            }
            '$' => {
                let end = word(at + 1);
                out.push(Token::Variable(chars[at + 1..end].iter().collect()));
                at = end;
            }
            c if c.is_ascii_alphabetic() || c == '_' => {
                let end = word(at);
                out.push(Token::Name(chars[at..end].iter().collect()));
                at = end;
            }
            c if c.is_ascii_digit() || c == '-' => {
                let end = (at + 1..chars.len()).find(|at| !(chars[*at].is_ascii_alphanumeric() || matches!(chars[*at], '.' | '+' | '-'))).unwrap_or(chars.len());
                out.push(Token::Number(chars[at..end].iter().collect()));
                at = end;
            }
            c if "{}()[]:!=@|&".contains(c) => {
                out.push(Token::Mark(c));
                at += 1;
            }
            _ => return Err("a character of the question has no place there".to_string()),
        }
    }
    Ok(out)
}

/// A field with its name in the answer, or a group of fields that counts for one type only.
#[derive(Clone, Debug)]
enum Part {
    Field { alias: String, name: String, args: Vec<(String, Arg)>, parts: Vec<Part> },
    On(Option<String>, Vec<Part>),
    Named(String),
}

#[derive(Clone, Debug)]
enum Arg {
    Value(Value),
    Variable(String),
    List(Vec<Arg>),
    Object(Vec<(String, Arg)>),
}

struct Reader {
    tokens: Vec<Token>,
    at: usize,
}

#[derive(Default)]
struct Document {
    mutation: bool,
    parts: Vec<Part>,
    defaults: Vec<(String, Arg)>,
    fragments: BTreeMap<String, Vec<Part>>,
}

impl Reader {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn next(&mut self) -> Result<Token, String> {
        self.at += 1;
        self.tokens.get(self.at - 1).cloned().ok_or_else(|| "the question ends early".to_string())
    }

    fn takes(&mut self, mark: char) -> bool {
        let is = self.peek() == Some(&Token::Mark(mark));
        self.at += usize::from(is);
        is
    }

    fn wants(&mut self, mark: char) -> Result<(), String> {
        if self.takes(mark) { Ok(()) } else { Err(format!("a {mark} is missing in the question")) }
    }

    fn name(&mut self) -> Result<String, String> {
        match self.next()? {
            Token::Name(name) => Ok(name),
            _ => Err("a name is missing in the question".to_string()),
        }
    }

    fn arg(&mut self, depth: usize) -> Result<Arg, String> {
        if depth > DEEPEST {
            return Err("the question is too deep".to_string());
        }
        Ok(match self.next()? {
            Token::Variable(name) => Arg::Variable(name),
            Token::Text(text) => Arg::Value(json!(text)),
            Token::Number(text) => Arg::Value(serde_json::from_str(&text).map_err(|_| "a number cannot be read")?),
            Token::Name(name) => Arg::Value(match name.as_str() {
                "true" => json!(true),
                "false" => json!(false),
                "null" => Value::Null,
                other => json!(other),
            }),
            Token::Mark('[') => {
                let mut list = Vec::new();
                while !self.takes(']') {
                    list.push(self.arg(depth + 1)?);
                }
                Arg::List(list)
            }
            Token::Mark('{') => {
                let mut list = Vec::new();
                while !self.takes('}') {
                    let name = self.name()?;
                    self.wants(':')?;
                    list.push((name, self.arg(depth + 1)?));
                }
                Arg::Object(list)
            }
            _ => return Err("a value is missing in the question".to_string()),
        })
    }

    fn args(&mut self) -> Result<Vec<(String, Arg)>, String> {
        let mut out = Vec::new();
        if self.takes('(') {
            while !self.takes(')') {
                let name = self.name()?;
                self.wants(':')?;
                out.push((name, self.arg(0)?));
            }
        }
        Ok(out)
    }

    /// `{ a b: c(d: 1) { e } ... on T { f } ...g }`
    fn parts(&mut self, depth: usize) -> Result<Vec<Part>, String> {
        if depth > DEEPEST {
            return Err("the question is too deep".to_string());
        }
        self.wants('{')?;
        let mut out = Vec::new();
        while !self.takes('}') {
            if self.peek() == Some(&Token::Mark('@')) {
                return Err("a directive (@) is not known here".to_string());
            }
            if self.peek() == Some(&Token::Spread) {
                self.at += 1;
                match self.peek() {
                    Some(Token::Name(word)) if word == "on" => {
                        self.at += 1;
                        let kind = self.name()?;
                        out.push(Part::On(Some(kind), self.parts(depth + 1)?));
                    }
                    Some(Token::Mark('{')) => out.push(Part::On(None, self.parts(depth + 1)?)),
                    _ => out.push(Part::Named(self.name()?)),
                }
                continue;
            }
            let first = self.name()?;
            let (alias, name) = if self.takes(':') { (first, self.name()?) } else { (first.clone(), first) };
            let args = self.args()?;
            let parts = if self.peek() == Some(&Token::Mark('{')) { self.parts(depth + 1)? } else { Vec::new() };
            out.push(Part::Field { alias, name, args, parts });
        }
        Ok(out)
    }

    fn document(&mut self) -> Result<Document, String> {
        let mut out = Document::default();
        let mut seen = false;
        while self.peek().is_some() {
            if self.peek() == Some(&Token::Mark('{')) {
                (out.parts, seen) = (self.parts(0)?, true);
                continue;
            }
            match self.name()?.as_str() {
                "fragment" => {
                    let name = self.name()?;
                    if self.name()? != "on" {
                        return Err("a fragment has no type".to_string());
                    }
                    let kind = self.name()?;
                    let parts = self.parts(0)?;
                    out.fragments.insert(name, vec![Part::On(Some(kind), parts)]);
                }
                word @ ("query" | "mutation") => {
                    if seen {
                        return Err("there are two questions in one".to_string());
                    }
                    seen = true;
                    out.mutation = word == "mutation";
                    if matches!(self.peek(), Some(Token::Name(_))) {
                        self.at += 1;
                    }
                    if self.takes('(') {
                        while !self.takes(')') {
                            let Token::Variable(name) = self.next()? else { return Err("a variable is missing in the question".to_string()) };
                            self.wants(':')?;
                            // the type: names, brackets and !
                            while matches!(self.peek(), Some(Token::Name(_) | Token::Mark('[' | ']' | '!'))) {
                                self.at += 1;
                            }
                            if self.takes('=') {
                                let value = self.arg(0)?;
                                out.defaults.push((name, value));
                            }
                        }
                    }
                    out.parts = self.parts(0)?;
                }
                other => return Err(format!("{other} is no question that is known here")),
            }
        }
        if seen { Ok(out) } else { Err("there is no question".to_string()) }
    }
}

/// What a field of the question gives. `args` are its arguments with their values.
pub trait Root {
    /// A field at the top: `repository(owner: ..., name: ...)`, `addComment(input: ...)`.
    fn top(&mut self, mutation: bool, name: &str, args: &Map<String, Value>) -> Result<Value, String>;
    /// A field of an object that depends on its arguments; `None`: it is one of the object itself.
    fn field(&mut self, object: &Value, name: &str, args: &Map<String, Value>) -> Option<Result<Value, String>>;
}

/// A field with all that the question wants of it: a name that comes twice has the parts of both.
struct Field<'d> {
    alias: &'d str,
    name: &'d str,
    args: &'d [(String, Arg)],
    parts: Vec<&'d [Part]>,
}

#[derive(Default)]
struct Fields<'d> {
    list: Vec<Field<'d>>,
    at: HashMap<&'d str, usize>,
}

struct Run<'a, 'd> {
    root: &'a mut dyn Root,
    document: &'d Document,
    variables: Map<String, Value>,
    left: usize,
    bytes: usize,
    /// The names of the fields from the top to the one that is answered, for an error.
    path: Vec<&'d str>,
}

/// About so many bytes a value takes.
fn size_of(value: &Value) -> usize {
    32 + match value {
        Value::String(text) => text.len(),
        Value::Array(list) => list.iter().map(size_of).sum(),
        Value::Object(object) => object.iter().map(|(name, value)| name.len() + size_of(value)).sum(),
        _ => 0,
    }
}

impl<'d> Run<'_, 'd> {
    fn spend(&mut self, bytes: usize) -> Result<(), String> {
        self.bytes = self.bytes.checked_sub(bytes).ok_or("the answer is too large")?;
        Ok(())
    }

    fn value(&mut self, arg: &Arg) -> Result<Value, String> {
        Ok(match arg {
            Arg::Value(value) => {
                self.spend(size_of(value))?;
                value.clone()
            }
            Arg::Variable(name) => {
                self.spend(self.variables.get(name).map_or(0, size_of))?;
                self.variables.get(name).cloned().unwrap_or(Value::Null)
            }
            Arg::List(list) => Value::Array(list.iter().map(|one| self.value(one)).collect::<Result<_, _>>()?),
            Arg::Object(list) => {
                let mut out = Map::new();
                for (name, one) in list {
                    self.spend(name.len())?;
                    out.insert(name.clone(), self.value(one)?);
                }
                Value::Object(out)
            }
        })
    }

    fn values(&mut self, args: &[(String, Arg)]) -> Result<Map<String, Value>, String> {
        let mut out = Map::new();
        for (name, arg) in args {
            self.spend(name.len())?;
            out.insert(name.clone(), self.value(arg)?);
        }
        Ok(out)
    }

    /// The fields of a selection for an object of this type, with the fragments opened.
    fn flat(&mut self, parts: &'d [Part], kind: Option<&str>, depth: usize, out: &mut Fields<'d>) -> Result<(), String> {
        if depth > DEEPEST {
            return Err("the question is too deep".to_string());
        }
        for part in parts {
            self.left = self.left.checked_sub(1).ok_or("the question asks for too much")?;
            match part {
                Part::Field { alias, name, args, parts } => match out.at.get(alias.as_str()) {
                    Some(at) => out.list[*at].parts.push(parts),
                    None => {
                        out.at.insert(alias, out.list.len());
                        out.list.push(Field { alias, name, args, parts: vec![parts.as_slice()] });
                    }
                },
                Part::On(on, parts) => {
                    if on.is_none() || kind.is_none() || on.as_deref() == kind {
                        self.flat(parts, kind, depth + 1, out)?;
                    }
                }
                Part::Named(name) => {
                    let document = self.document;
                    let parts = document.fragments.get(name).ok_or_else(|| format!("the fragment {} is missing", crate::textfmt::cut(name, 60)))?;
                    self.flat(parts, kind, depth + 1, out)?;
                }
            }
        }
        Ok(())
    }

    /// The path to the field `name`, for an error.
    fn named(&self, name: &str) -> String {
        let path: Vec<String> = self.path.iter().copied().chain([name]).map(|name| crate::textfmt::cut(name, 60)).collect();
        path.join(".")
    }

    fn select(&mut self, value: &Value, parts: &[&'d [Part]], depth: usize) -> Result<Value, String> {
        if depth > DEEPEST {
            return Err("the question is too deep".to_string());
        }
        match value {
            Value::Array(list) => list.iter().map(|one| self.select(one, parts, depth + 1)).collect::<Result<Vec<_>, _>>().map(Value::Array),
            Value::Object(object) => {
                let mut fields = Fields::default();
                for some in parts {
                    self.flat(some, object.get("__typename").and_then(Value::as_str), 0, &mut fields)?;
                }
                if fields.list.is_empty() && parts.iter().all(|some| some.is_empty()) {
                    return Err(format!("the question does not say what it wants of {}", crate::textfmt::cut(&self.path.join("."), 200)));
                }
                let mut out = Map::new();
                for field in fields.list {
                    let args = self.values(field.args)?;
                    let found = match self.root.field(value, field.name, &args) {
                        Some(found) => Cow::Owned(found?),
                        // a list says its entries in two ways
                        None if field.name == "edges" && object.contains_key("nodes") => {
                            self.spend(size_of(&object["nodes"]))?;
                            Cow::Owned(object["nodes"].as_array().into_iter().flatten().map(|node| json!({"node": node, "cursor": ""})).collect())
                        }
                        None => Cow::Borrowed(object.get(field.name).ok_or_else(|| format!("the field {} is not known here", self.named(field.name)))?),
                    };
                    self.path.push(field.name);
                    let said = self.select(&found, &field.parts, depth + 1)?;
                    self.path.pop();
                    self.spend(field.alias.len())?;
                    out.insert(field.alias.to_string(), said);
                }
                Ok(Value::Object(out))
            }
            other => {
                self.spend(size_of(other))?;
                Ok(other.clone())
            }
        }
    }
}

/// The part of a list of `total` entries that the arguments ask for, and what GitHub says beside it about the rest.
pub fn page(total: usize, args: &Map<String, Value>) -> Result<(Range<usize>, Value), String> {
    let given = |name: &str| args.get(name).filter(|value| !value.is_null());
    if given("before").is_some() {
        return Err("the argument before is not known here".to_string());
    }
    let after = match given("after").map(|value| value.as_str().unwrap_or("?")) {
        None | Some("") => 0,
        Some(text) => text.parse::<usize>().map_err(|_| "the cursor is none of this machine")?.min(total),
    };
    let count = |name: &str| -> Result<Option<usize>, String> {
        let Some(value) = given(name) else { return Ok(None) };
        let many = value.as_u64().and_then(|many| usize::try_from(many).ok()).filter(|many| *many <= LONGEST_PAGE);
        many.map(Some).ok_or_else(|| format!("{name} is a number up to {LONGEST_PAGE}"))
    };
    let (from, to) = match (count("first")?, count("last")?) {
        (None, Some(last)) => (total.saturating_sub(last).max(after), total),
        (first, _) => (after, total.min(after + first.unwrap_or(LONGEST_PAGE))),
    };
    Ok((from..to, json!({"hasNextPage": to < total, "hasPreviousPage": from > 0, "endCursor": to.to_string(), "startCursor": from.to_string()})))
}

/// A list as GitHub gives one: the page that is asked for, and how many there are.
pub fn connection(mut nodes: Vec<Value>, args: &Map<String, Value>) -> Result<Value, String> {
    let total = nodes.len();
    let (some, info) = page(total, args)?;
    nodes.truncate(some.end);
    nodes.drain(..some.start);
    Ok(json!({"nodes": nodes, "totalCount": total, "pageInfo": info}))
}

/// A list without an entry.
pub fn nothing() -> Value {
    json!({"nodes": [], "totalCount": 0, "pageInfo": {"hasNextPage": false, "hasPreviousPage": false, "endCursor": "", "startCursor": ""}})
}

/// Answers a question: the part `data` of the answer.
pub fn answer(query: &str, variables: &Value, root: &mut dyn Root) -> Result<Value, String> {
    let document = Reader { tokens: tokens(query)?, at: 0 }.document()?;
    let mut run = Run { root, document: &document, variables: Map::new(), left: MOST_FIELDS, bytes: LARGEST_ANSWER, path: Vec::new() };
    let defaults = run.values(&document.defaults)?;
    run.variables.extend(defaults);
    run.variables.extend(variables.as_object().cloned().unwrap_or_default());
    let mut fields = Fields::default();
    run.flat(&document.parts, None, 0, &mut fields)?;
    if fields.list.len() > MOST_QUESTIONS {
        return Err(format!("more than {MOST_QUESTIONS} questions in one"));
    }
    let mut out = Map::new();
    for field in fields.list {
        let args = run.values(field.args)?;
        let found = run.root.top(document.mutation, field.name, &args)?;
        run.path = vec![field.name];
        let said = run.select(&found, &field.parts, 0)?;
        out.insert(field.alias.to_string(), said);
    }
    Ok(Value::Object(out))
}

#[cfg(test)]
#[path = "github_graphql_test.rs"]
mod tests;
