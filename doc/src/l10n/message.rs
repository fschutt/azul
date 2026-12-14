//! One message of the catalog, as parts.
//!
//! The files are Fluent (`fluent-syntax` reads them). The site uses a small part of the language, and
//! this module is where everything else is refused:
//!
//! | allowed | refused |
//! |---|---|
//! | text | attributes (`.title = ...`), message references |
//! | `{ $var }` | function calls, number literals as placeables |
//! | `{ -term }`, a name that is spelled out at build time | a term with attributes or arguments |
//! | a select on a variable, with one default | a select inside a select, a select on a text |
//! | inline markup in the text: `<a n="name">`, `<code>`, `<em>`, `<strong>`, `<br>` | any other tag (it is a letter `<`, and a value that looks like markup is refused) |
//!
//! A link target is not in a translation. The English page holds the anchor with its address, and the
//! script clones it by the name `n` and sets its text. A translator cannot change an address.

use std::collections::{BTreeMap, BTreeSet};

use fluent_syntax::ast::{Expression, InlineExpression, Pattern, PatternElement, VariantKey};

/// The inline elements a value may hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tag {
    /// `<a n="name">`: the anchor of that name of the English page.
    A,
    Code,
    Em,
    Strong,
}

impl Tag {
    /// The name of the element.
    pub fn name(self) -> &'static str {
        match self {
            Tag::A => "a",
            Tag::Code => "code",
            Tag::Em => "em",
            Tag::Strong => "strong",
        }
    }
}

/// A piece of a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Part {
    Text(String),
    /// `{ $name }`.
    Var(String),
    /// `{ $var -> [one] ... *[other] ... }`. The keys are plural categories or numbers.
    Select {
        var: String,
        cases: Vec<(String, Vec<Part>)>,
        default: String,
    },
    /// An inline element. `name` is the `n` of an anchor.
    Elem {
        tag: Tag,
        name: Option<String>,
        children: Vec<Part>,
    },
    Br,
}

/// The names that the files define as terms (`-azul = Azul`), with their text.
pub type Terms = BTreeMap<String, String>;

/// A piece of the flat reading of a pattern, before the tags are matched.
enum Ev {
    Text(String),
    Var(String),
    Select(Part),
    Open(Tag, Option<String>),
    Close(Tag),
    Br,
}

/// The tag at the start of `tail` (which starts with `<`) and its length in bytes.
fn inline_tag(tail: &str) -> Option<(Ev, usize)> {
    static SIMPLE: [(&str, Tag, bool); 6] = [
        ("<code>", Tag::Code, true),
        ("</code>", Tag::Code, false),
        ("<em>", Tag::Em, true),
        ("</em>", Tag::Em, false),
        ("<strong>", Tag::Strong, true),
        ("</strong>", Tag::Strong, false),
    ];
    if tail.starts_with("<br>") {
        return Some((Ev::Br, 4));
    }
    if tail.starts_with("</a>") {
        return Some((Ev::Close(Tag::A), 4));
    }
    for &(text, tag, open) in SIMPLE.iter() {
        if tail.starts_with(text) {
            let ev = if open { Ev::Open(tag, None) } else { Ev::Close(tag) };
            return Some((ev, text.len()));
        }
    }
    let rest = tail.strip_prefix("<a n=\"")?;
    let end = rest.find('"')?;
    let name = &rest[..end];
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') {
        return None;
    }
    if !rest[end..].starts_with("\">") {
        return None;
    }
    Some((Ev::Open(Tag::A, Some(name.to_string())), "<a n=\"".len() + end + 2))
}

/// Splits a text of the file into text, tags and breaks.
fn split_inline(text: &str, out: &mut Vec<Ev>) {
    let mut rest = text;
    let mut literal = String::new();
    while let Some(i) = rest.find('<') {
        literal.push_str(&rest[..i]);
        let tail = &rest[i..];
        match inline_tag(tail) {
            Some((ev, used)) => {
                if !literal.is_empty() {
                    out.push(Ev::Text(std::mem::take(&mut literal)));
                }
                out.push(ev);
                rest = &tail[used..];
            }
            None => {
                literal.push('<');
                rest = &tail[1..];
            }
        }
    }
    literal.push_str(rest);
    if !literal.is_empty() {
        out.push(Ev::Text(literal));
    }
}

/// The text of a string literal (`{ "{" }`): the escapes `\\`, `\"` and `\uXXXX`.
fn unescape(value: &str) -> String {
    let mut out = String::new();
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('u') => {
                let hex: String = chars.by_ref().take(4).collect();
                if let Some(ch) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                    out.push(ch);
                }
            }
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

fn inline_expression(
    inline: &InlineExpression<&str>,
    terms: &Terms,
    used: &mut BTreeSet<String>,
    events: &mut Vec<Ev>,
) -> Result<(), String> {
    match inline {
        InlineExpression::VariableReference { id } => {
            events.push(Ev::Var(id.name.to_string()));
            Ok(())
        }
        InlineExpression::TermReference {
            id,
            attribute: None,
            arguments: None,
        } => {
            let text = terms
                .get(id.name)
                .ok_or_else(|| format!("the term -{} is not defined", id.name))?;
            used.insert(id.name.to_string());
            events.push(Ev::Text(text.clone()));
            Ok(())
        }
        InlineExpression::TermReference { id, .. } => Err(format!(
            "the term -{} has an attribute or arguments: a term is a name, nothing more",
            id.name
        )),
        InlineExpression::StringLiteral { value } => {
            events.push(Ev::Text(unescape(value)));
            Ok(())
        }
        InlineExpression::MessageReference { id, .. } => Err(format!(
            "a reference to the message {} is not allowed: write the words again or move them to common",
            id.name
        )),
        InlineExpression::FunctionReference { id, .. } => {
            Err(format!("the function {}() is not allowed", id.name))
        }
        InlineExpression::NumberLiteral { value } => {
            Err(format!("the number {{ {value} }} is not allowed as a placeable: write it as text"))
        }
        InlineExpression::Placeable { .. } => Err("a placeable inside a placeable is not allowed".to_string()),
    }
}

fn placeable(
    expression: &Expression<&str>,
    terms: &Terms,
    used: &mut BTreeSet<String>,
    in_select: bool,
    events: &mut Vec<Ev>,
) -> Result<(), String> {
    match expression {
        Expression::Inline(inline) => inline_expression(inline, terms, used, events),
        Expression::Select { selector, variants } => {
            if in_select {
                return Err("a select inside a select is not allowed".to_string());
            }
            let var = match selector {
                InlineExpression::VariableReference { id } => id.name.to_string(),
                _ => return Err("a select must choose on a variable, `{ $n -> ... }`".to_string()),
            };
            let mut cases = Vec::new();
            let mut default = None;
            for variant in variants {
                let key = match &variant.key {
                    VariantKey::Identifier { name } => name.to_string(),
                    VariantKey::NumberLiteral { value } => value.to_string(),
                };
                if variant.default {
                    default = Some(key.clone());
                }
                cases.push((key, parse_inner(&variant.value, terms, used, true)?));
            }
            let default = default.ok_or_else(|| "a select has no default variant (`*[other]`)".to_string())?;
            events.push(Ev::Select(Part::Select { var, cases, default }));
            Ok(())
        }
    }
}

/// The text a translator typed in a pattern, with no term spelled out: the text elements, also those of the
/// variants of a select, one per line. A name that stands in it is a name written by hand.
pub fn literal_text(pattern: &Pattern<&str>) -> String {
    let mut out = String::new();
    literal_into(pattern, &mut out);
    out
}

fn literal_into(pattern: &Pattern<&str>, out: &mut String) {
    for element in &pattern.elements {
        match element {
            PatternElement::TextElement { value } => {
                out.push_str(value);
                out.push('\n');
            }
            PatternElement::Placeable {
                expression: Expression::Select { variants, .. },
            } => {
                for variant in variants {
                    literal_into(&variant.value, out);
                }
            }
            PatternElement::Placeable { .. } => out.push('\n'),
        }
    }
}

/// The parts of a pattern. `terms` are the names of the files; the terms a pattern writes are added to `used`.
pub fn parse_pattern(
    pattern: &Pattern<&str>,
    terms: &Terms,
    used: &mut BTreeSet<String>,
) -> Result<Vec<Part>, String> {
    parse_inner(pattern, terms, used, false)
}

fn parse_inner(
    pattern: &Pattern<&str>,
    terms: &Terms,
    used: &mut BTreeSet<String>,
    in_select: bool,
) -> Result<Vec<Part>, String> {
    let mut events = Vec::new();
    for element in &pattern.elements {
        match element {
            PatternElement::TextElement { value } => split_inline(value, &mut events),
            PatternElement::Placeable { expression } => placeable(expression, terms, used, in_select, &mut events)?,
        }
    }
    let parts = build_tree(events)?;
    for part in &parts {
        loose_markup(part)?;
    }
    Ok(parts)
}

/// A text that holds `<` and a letter or a slash looks like a tag that is not on the list.
fn loose_markup(part: &Part) -> Result<(), String> {
    match part {
        Part::Text(text) => {
            let bytes = text.as_bytes();
            for (i, byte) in bytes.iter().enumerate() {
                if *byte == b'<' {
                    if let Some(next) = bytes.get(i + 1) {
                        if next.is_ascii_alphabetic() || *next == b'/' {
                            return Err(format!(
                                "`{}` looks like a tag that is not allowed (allowed: <a n=\"name\">, <code>, <em>, <strong>, <br>)",
                                text.chars().skip(text[..i].chars().count()).take(14).collect::<String>()
                            ));
                        }
                    }
                }
            }
            Ok(())
        }
        Part::Elem { children, .. } => children.iter().try_for_each(loose_markup),
        Part::Select { cases, .. } => cases.iter().flat_map(|(_, parts)| parts).try_for_each(loose_markup),
        Part::Var(_) | Part::Br => Ok(()),
    }
}

/// Where a finished part goes: the innermost open element, or the root.
fn target<'a>(
    stack: &'a mut Vec<(Tag, Option<String>, Vec<Part>)>,
    root: &'a mut Vec<Part>,
) -> &'a mut Vec<Part> {
    match stack.last_mut() {
        Some((_, _, children)) => children,
        None => root,
    }
}

fn push_part(into: &mut Vec<Part>, part: Part) {
    if let (Part::Text(add), Some(Part::Text(last))) = (&part, into.last_mut()) {
        last.push_str(add);
        return;
    }
    into.push(part);
}

fn build_tree(events: Vec<Ev>) -> Result<Vec<Part>, String> {
    let mut stack: Vec<(Tag, Option<String>, Vec<Part>)> = Vec::new();
    let mut root: Vec<Part> = Vec::new();
    for event in events {
        match event {
            Ev::Open(tag, name) => {
                if tag == Tag::A && stack.iter().any(|(t, _, _)| *t == Tag::A) {
                    return Err("an <a> inside an <a>".to_string());
                }
                stack.push((tag, name, Vec::new()));
            }
            Ev::Close(tag) => {
                let (open, name, children) = stack
                    .pop()
                    .ok_or_else(|| format!("</{}> with no opening tag", tag.name()))?;
                if open != tag {
                    return Err(format!("<{}> is closed by </{}>", open.name(), tag.name()));
                }
                push_part(target(&mut stack, &mut root), Part::Elem { tag: open, name, children });
            }
            Ev::Text(text) => push_part(target(&mut stack, &mut root), Part::Text(text)),
            Ev::Var(name) => push_part(target(&mut stack, &mut root), Part::Var(name)),
            Ev::Select(part) => push_part(target(&mut stack, &mut root), part),
            Ev::Br => push_part(target(&mut stack, &mut root), Part::Br),
        }
    }
    if let Some((tag, _, _)) = stack.last() {
        return Err(format!("<{}> is not closed", tag.name()));
    }
    Ok(root)
}

/// The variables a message names, in every variant.
pub fn variables(parts: &[Part]) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    collect_variables(parts, &mut out);
    out
}

fn collect_variables(parts: &[Part], out: &mut BTreeSet<String>) {
    for part in parts {
        match part {
            Part::Var(name) => {
                out.insert(name.clone());
            }
            Part::Select { var, cases, .. } => {
                out.insert(var.clone());
                for (_, case) in cases {
                    collect_variables(case, out);
                }
            }
            Part::Elem { children, .. } => collect_variables(children, out),
            Part::Text(_) | Part::Br => {}
        }
    }
}

/// The markup of a message as a list of lines of the form `a:name`, `code`, `em`, `strong`, `br`: outside a select as a
/// count, inside a select as a set. Two messages of one key (the English and a translation) must have the same.
pub fn markup(parts: &[Part]) -> (BTreeMap<String, usize>, BTreeSet<String>) {
    let mut outside = BTreeMap::new();
    let mut inside = BTreeSet::new();
    collect_markup(parts, false, &mut outside, &mut inside);
    (outside, inside)
}

fn collect_markup(
    parts: &[Part],
    in_select: bool,
    outside: &mut BTreeMap<String, usize>,
    inside: &mut BTreeSet<String>,
) {
    let mut note = |name: String, outside: &mut BTreeMap<String, usize>, inside: &mut BTreeSet<String>| {
        if in_select {
            inside.insert(name);
        } else {
            *outside.entry(name).or_insert(0) += 1;
        }
    };
    for part in parts {
        match part {
            Part::Elem { tag, name, children } => {
                let label = match name {
                    Some(n) => format!("{}:{n}", tag.name()),
                    None => tag.name().to_string(),
                };
                note(label, outside, inside);
                collect_markup(children, in_select, outside, inside);
            }
            Part::Br => note("br".to_string(), outside, inside),
            Part::Select { cases, .. } => {
                for (_, case) in cases {
                    collect_markup(case, true, outside, inside);
                }
            }
            Part::Text(_) | Part::Var(_) => {}
        }
    }
}

/// The text of a message with its markup and variables left out: what a reader sees as words. Used for the length
/// ratio and for the "identical to English" list.
pub fn plain_text(parts: &[Part]) -> String {
    let mut out = String::new();
    collect_plain(parts, &mut out);
    out
}

fn collect_plain(parts: &[Part], out: &mut String) {
    for part in parts {
        match part {
            Part::Text(text) => out.push_str(text),
            Part::Var(name) => out.push_str(&format!("{{{name}}}")),
            Part::Elem { children, .. } => collect_plain(children, out),
            Part::Select { cases, default, .. } => {
                if let Some((_, case)) = cases.iter().find(|(k, _)| k == default) {
                    collect_plain(case, out);
                }
            }
            Part::Br => out.push(' '),
        }
    }
}

#[cfg(test)]
#[path = "message_test.rs"]
mod message_test;
