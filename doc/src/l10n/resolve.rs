//! Keys in the HTML of the generators, and what the build makes of them.
//!
//! A generator that says a word of the site asks for its key (`l10n::en("shell-skip-link")`) and gets a token back: the
//! key between two characters of the private use area, which no English text holds. The pages are built as before, with
//! the tokens in them. Then one pass over the finished page ([`resolve_page`]) takes every token out:
//!
//! - the token becomes the English text of the key, escaped for where it stands;
//! - the element it stands in gets the marker the script needs: `data-i18n="key"` when the token is all the element
//!   holds, `data-i18n-t="key"` when the element holds other elements besides it (the script then changes the first text
//!   only), and for an attribute `data-i18n-attr="aria-label:key"`. Values for `{ $var }` go in `data-i18n-args`.
//!
//! So the English page is what it was, plus attributes. A token in a script, in a URL, in a class, a text that holds a
//! token and other words, and two tokens in one element are errors: the generator must give every text slot one key.

use std::collections::{BTreeMap, BTreeSet};

use super::{
    catalog::Catalog,
    message::Part,
    scan::{scan, Ev},
};
use crate::docgen::example_block::{esc, escape_text};

/// The start of a token.
pub const OPEN: char = '\u{E000}';
/// The end of a token.
pub const CLOSE: char = '\u{E001}';
/// Before each field of a token.
pub const SEP: char = '\u{E002}';
/// Between the name and the value of a field.
pub const EQ: char = '\u{E003}';

/// Where a text stands: in the body of an element, in an attribute, or in the body of an element in a test, where an
/// anchor has no `data-n` (a test reads the page as it was before the keys).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ctx {
    Text,
    Attr,
    Bare,
}

/// What a token says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub key: String,
    /// The values of the variables of the message.
    pub vars: Vec<(String, String)>,
    /// The attributes of each anchor of a rich message, by its name: `href="/ui/"`.
    pub anchors: Vec<(String, String)>,
    /// The English text of a mirrored key, whose English is not in the files of `doc/l10n/en/`.
    pub english: Option<String>,
    /// The English went through a Markdown renderer as part of the text of a line, so it is carried as hex digits
    /// (`h` field), and it is escaped as that renderer escapes text: a double quote becomes `&quot;`.
    pub quoted: bool,
}

/// A value of a token as the scanner of the HTML may carry it: `%`, `<`, `>`, `"` and `'` are written as `%` and two hex digits, for
/// a `<` in the words of a text would open a tag for the scanner, and a quote in the words of an attribute would end it.
fn protect(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '%' | '<' | '>' | '"' | '\'' => out.push_str(&format!("%{:02X}", c as u32)),
            other => out.push(other),
        }
    }
    out
}

/// What [`protect`] wrote, as it was.
fn unprotect(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(at) = rest.find('%') {
        out.push_str(&rest[..at]);
        let code = rest.get(at + 1..at + 3).and_then(|hex| u8::from_str_radix(hex, 16).ok()).filter(u8::is_ascii);
        match code {
            Some(byte) => {
                out.push(char::from(byte));
                rest = &rest[at + 3..];
            }
            None => {
                out.push('%');
                rest = &rest[at + 1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// The text of a token. A value must not hold a character of the private use area that the token uses. A character that the scanner
/// of the HTML would read as markup is written as `%` and two hex digits ([`protect`]).
pub fn make_token(key: &str, vars: &[(&str, &str)], anchors: &[(&str, &str)], english: Option<&str>) -> String {
    let mut out = String::new();
    out.push(OPEN);
    out.push_str(key);
    for (name, value) in vars {
        out.extend([SEP, 'v']);
        out.push_str(name);
        out.push(EQ);
        out.push_str(&protect(value));
    }
    for (name, attrs) in anchors {
        out.extend([SEP, 'a']);
        out.push_str(name);
        out.push(EQ);
        out.push_str(&protect(attrs));
    }
    if let Some(english) = english {
        out.extend([SEP, 'e', EQ]);
        out.push_str(&protect(english));
    }
    out.push(CLOSE);
    out
}

/// The token of a mirrored key whose English passes through a Markdown renderer: the generator puts the token in the
/// Markdown line in place of the words, and the renderer cannot change what it cannot read, so the English is hex.
pub fn make_token_md(key: &str, english: &str) -> String {
    let mut out = String::new();
    out.push(OPEN);
    out.push_str(key);
    out.extend([SEP, 'h', EQ]);
    for byte in english.bytes() {
        out.push_str(&format!("{byte:02x}"));
    }
    out.push(CLOSE);
    out
}

fn from_hex(hex: &str) -> Option<String> {
    if hex.len() % 2 != 0 || !hex.is_ascii() {
        return None;
    }
    let bytes: Option<Vec<u8>> = (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).ok()).collect();
    String::from_utf8(bytes?).ok()
}

/// What a token says when it stands alone in a paragraph and the paragraph is to get a drop cap: the key, the English as plain
/// text, and whether the English was escaped by a Markdown renderer. `None` for a token with variables or links, a key that is
/// not defined, or a message that is more than words: the drop cap then follows the rules of a paragraph that opens with a
/// token, which has none.
pub fn lone_token(body: &str) -> Option<(String, String, bool)> {
    let token = parse_token(body).ok()?;
    if !token.vars.is_empty() || !token.anchors.is_empty() {
        return None;
    }
    if let Some(english) = token.english {
        return Some((token.key, english, token.quoted));
    }
    let message = super::catalog::lookup_english(&token.key)?;
    if !message.parts.iter().all(|part| matches!(part, Part::Text(_))) {
        return None;
    }
    Some((token.key, super::message::plain_text(&message.parts), false))
}

/// The token whose text between the two ends is `body`.
pub fn parse_token(body: &str) -> Result<Token, String> {
    let mut fields = body.split(SEP);
    let key = fields.next().unwrap_or("").to_string();
    if !super::catalog::is_key(&key) {
        return Err(format!("`{key}` is not a key"));
    }
    let mut token = Token {
        key,
        vars: Vec::new(),
        anchors: Vec::new(),
        english: None,
        quoted: false,
    };
    for field in fields {
        let mut chars = field.chars();
        let kind = chars.next().ok_or_else(|| "an empty field in a token".to_string())?;
        let rest = chars.as_str();
        let (name, value) = rest
            .split_once(EQ)
            .ok_or_else(|| format!("a field of {} has no value", token.key))?;
        match kind {
            'v' => token.vars.push((name.to_string(), unprotect(value))),
            'a' => token.anchors.push((name.to_string(), unprotect(value))),
            'e' => token.english = Some(unprotect(value)),
            'h' => {
                token.english = Some(from_hex(value).ok_or_else(|| format!("the hex English of {} is not text", token.key))?);
                token.quoted = true;
            }
            other => return Err(format!("a field `{other}` of {} is unknown", token.key)),
        }
    }
    Ok(token)
}

/// The text escaped for the place where it stands.
pub fn escape(text: &str, ctx: Ctx) -> String {
    match ctx {
        Ctx::Text | Ctx::Bare => escape_text(text),
        Ctx::Attr => esc(text),
    }
}

fn value<'a>(vars: &'a [(String, String)], name: &str) -> Option<&'a str> {
    vars.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
}

/// The plural category of a whole number in English.
pub fn plural_en(number: &str) -> &'static str {
    if number.trim() == "1" {
        "one"
    } else {
        "other"
    }
}

/// Writes the parts as English HTML. An anchor has the attributes the generator gave for its name, after `data-n`.
pub fn render(
    parts: &[Part],
    vars: &[(String, String)],
    anchors: &[(String, String)],
    ctx: Ctx,
    out: &mut String,
) -> Result<(), String> {
    for part in parts {
        match part {
            Part::Text(text) => out.push_str(&escape(text, ctx)),
            Part::Var(name) => {
                let text = value(vars, name).ok_or_else(|| format!("the variable {name} is not given"))?;
                out.push_str(&escape(text, ctx));
            }
            Part::Select { var, cases, default } => {
                let text = value(vars, var).ok_or_else(|| format!("the variable {var} is not given"))?;
                let chosen = cases
                    .iter()
                    .find(|(k, _)| k == text.trim())
                    .or_else(|| cases.iter().find(|(k, _)| k == plural_en(text)))
                    .or_else(|| cases.iter().find(|(k, _)| k == default))
                    .ok_or_else(|| format!("no variant for {var}"))?;
                render(&chosen.1, vars, anchors, ctx, out)?;
            }
            Part::Elem { tag, name, children } => {
                if ctx == Ctx::Attr {
                    return Err("markup in an attribute".to_string());
                }
                match name {
                    Some(name) => {
                        let attrs = anchors
                            .iter()
                            .find(|(n, _)| n == name)
                            .map(|(_, a)| a.as_str())
                            .ok_or_else(|| format!("the anchor `{name}` is not given"))?;
                        let sep = if attrs.is_empty() { "" } else { " " };
                        let named = if ctx == Ctx::Bare { String::new() } else { format!(" data-n=\"{name}\"") };
                        out.push_str(&format!("<{}{named}{sep}{attrs}>", tag.name()));
                    }
                    None => out.push_str(&format!("<{}>", tag.name())),
                }
                render(children, vars, anchors, ctx, out)?;
                out.push_str(&format!("</{}>", tag.name()));
            }
            Part::Br => {
                if ctx == Ctx::Attr {
                    return Err("a break in an attribute".to_string());
                }
                out.push_str("<br>");
            }
        }
    }
    Ok(())
}

/// The text of a token for a place: the English, or on a page that is written in another language (`catalog` is of that language) the
/// text of the language. A mirrored key carries its English, and the language gives its own text when it has one.
pub fn token_html(token: &Token, catalog: &Catalog, ctx: Ctx) -> Result<String, String> {
    let translated = catalog.lang != "en" && catalog.message(&token.key).is_some();
    if let Some(english) = token.english.as_ref().filter(|_| !translated) {
        return Ok(match (token.quoted, ctx) {
            (true, Ctx::Text) => esc(english),
            _ => escape(english, ctx),
        });
    }
    let message = catalog
        .message(&token.key)
        .ok_or_else(|| format!("the key `{}` is not defined in doc/l10n/en/", token.key))?;
    let mut out = String::new();
    render(&message.parts, &token.vars, &token.anchors, ctx, &mut out)?;
    Ok(out)
}

/// What a page uses.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Use {
    /// The keys of `doc/l10n/en/`.
    pub keys: BTreeSet<String>,
    /// The mirrored keys with their English.
    pub mirrors: BTreeMap<String, String>,
}

impl Use {
    fn note(&mut self, token: &Token) {
        match &token.english {
            Some(english) => {
                self.mirrors.insert(token.key.clone(), english.clone());
            }
            None => {
                self.keys.insert(token.key.clone());
            }
        }
    }
}

/// A page after the pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    pub html: String,
    pub used: Use,
    /// What is wrong with the page, one sentence each. The html is still written, for a look at it.
    pub problems: Vec<String>,
}

struct Slot {
    key: String,
    vars: Vec<(String, String)>,
    rich: bool,
}

struct OpenTag {
    name: String,
    /// Where one more attribute goes.
    ins: usize,
    text: Option<Slot>,
    attr_marks: Vec<(String, String)>,
    args: Vec<(String, Vec<(String, String)>)>,
    elem_child: bool,
    loose_text: bool,
}

/// The attributes that carry words a reader sees or hears.
fn attr_allowed(tag: &str, name: &str) -> bool {
    matches!(
        name,
        "alt" | "aria-label" | "title" | "placeholder" | "aria-description" | "aria-valuetext" | "label"
    ) || name.starts_with("data-msg-")
        || (tag == "meta" && name == "content")
}

fn json_string(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_else(|_| "\"\"".to_string())
}

/// The value of `data-i18n-args`: an object from the slot (`""` for the text, else the attribute) to the variables,
/// written for a value in single quotes.
fn args_json(args: &[(String, Vec<(String, String)>)]) -> String {
    let mut out = String::from("{");
    for (i, (slot, vars)) in args.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&json_string(slot));
        out.push_str(":{");
        for (j, (name, text)) in vars.iter().enumerate() {
            if j > 0 {
                out.push(',');
            }
            out.push_str(&json_string(name));
            out.push(':');
            out.push_str(&json_string(text));
        }
        out.push('}');
    }
    out.push('}');
    out.replace('&', "&amp;").replace('\'', "&#39;").replace('<', "&lt;")
}

/// The ranges of the tokens in a text, `None` when a token is not closed.
fn token_ranges(text: &str) -> Option<Vec<(usize, usize)>> {
    let mut out = Vec::new();
    let mut start = None;
    for (i, c) in text.char_indices() {
        if c == OPEN {
            if start.is_some() {
                return None;
            }
            start = Some(i);
        } else if c == CLOSE {
            let s = start.take()?;
            out.push((s, i + c.len_utf8()));
        }
    }
    if start.is_some() {
        return None;
    }
    Some(out)
}

fn finish(open: OpenTag, edits: &mut Vec<(usize, usize, String)>, problems: &mut Vec<String>) {
    let mut add = String::new();
    let mut args = Vec::new();
    if let Some(slot) = &open.text {
        if open.loose_text {
            problems.push(format!("<{}> holds the key {} and other text", open.name, slot.key));
        }
        if open.elem_child {
            if slot.rich {
                problems.push(format!(
                    "<{}> holds the rich text {} and other elements: the rich text needs an element of its own",
                    open.name, slot.key
                ));
            }
            add.push_str(&format!(" data-i18n-t=\"{}\"", slot.key));
        } else {
            add.push_str(&format!(" data-i18n=\"{}\"", slot.key));
        }
        if !slot.vars.is_empty() {
            args.push((String::new(), slot.vars.clone()));
        }
    }
    if !open.attr_marks.is_empty() {
        let list: Vec<String> = open.attr_marks.iter().map(|(a, k)| format!("{a}:{k}")).collect();
        add.push_str(&format!(" data-i18n-attr=\"{}\"", list.join(",")));
    }
    args.extend(open.args);
    if !args.is_empty() {
        add.push_str(&format!(" data-i18n-args='{}'", args_json(&args)));
    }
    if !add.is_empty() {
        edits.push((open.ins, open.ins, add));
    }
}

/// Takes the tokens out of a page and marks the elements.
pub fn resolve_page(src: &str, catalog: &Catalog) -> Resolved {
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    let mut problems: Vec<String> = Vec::new();
    let mut used = Use::default();
    let mut stack: Vec<OpenTag> = Vec::new();

    for event in scan(src) {
        match event {
            Ev::Open { name, ins, attrs, void, .. } => {
                if let Some(parent) = stack.last_mut() {
                    parent.elem_child = true;
                }
                let mut open = OpenTag {
                    name: name.clone(),
                    ins,
                    text: None,
                    attr_marks: Vec::new(),
                    args: Vec::new(),
                    elem_child: false,
                    loose_text: false,
                };
                for attr in &attrs {
                    let Some(text) = &attr.value else { continue };
                    if attr.name == "data-i18n-dc" {
                        // a key of a mirror whose line is not written yet is a mirror with no English at hand
                        if catalog.message(text).is_some() {
                            used.keys.insert(text.clone());
                        } else {
                            used.mirrors.insert(text.clone(), String::new());
                        }
                        continue;
                    }
                    if !text.contains(OPEN) {
                        continue;
                    }
                    let inner = text
                        .strip_prefix(OPEN)
                        .and_then(|t| t.strip_suffix(CLOSE))
                        .filter(|t| !t.contains(OPEN) && !t.contains(CLOSE));
                    let Some(inner) = inner else {
                        problems.push(format!("<{name} {}=...>: the value must be one key and nothing else", attr.name));
                        continue;
                    };
                    if !attr_allowed(&name, &attr.name) {
                        problems.push(format!("<{name} {}=...>: this attribute is not a text a reader sees", attr.name));
                        continue;
                    }
                    let token = match parse_token(inner) {
                        Ok(token) => token,
                        Err(why) => {
                            problems.push(format!("<{name} {}=...>: {why}", attr.name));
                            continue;
                        }
                    };
                    match token_html(&token, catalog, Ctx::Attr) {
                        Ok(english) => {
                            edits.push((attr.vstart, attr.vend, english));
                            open.attr_marks.push((attr.name.clone(), token.key.clone()));
                            if !token.vars.is_empty() {
                                open.args.push((attr.name.clone(), token.vars.clone()));
                            }
                            used.note(&token);
                        }
                        Err(why) => problems.push(format!("<{name} {}=...>: {why}", attr.name)),
                    }
                }
                if void {
                    finish(open, &mut edits, &mut problems);
                } else {
                    stack.push(open);
                }
            }
            Ev::Close { name, .. } => {
                if let Some(at) = stack.iter().rposition(|o| o.name == name) {
                    while stack.len() > at {
                        if let Some(open) = stack.pop() {
                            finish(open, &mut edits, &mut problems);
                        }
                    }
                }
            }
            Ev::Text { start, end } => {
                let run = &src[start..end];
                if !run.contains(OPEN) {
                    if !run.trim().is_empty() {
                        if let Some(top) = stack.last_mut() {
                            top.loose_text = true;
                        }
                    }
                    continue;
                }
                let Some(ranges) = token_ranges(run) else {
                    problems.push("a token that is not closed in a text".to_string());
                    continue;
                };
                let Some(top) = stack.last_mut() else {
                    problems.push("a token outside every element".to_string());
                    continue;
                };
                let mut rest = String::new();
                let mut at = 0;
                for (s, e) in &ranges {
                    rest.push_str(&run[at..*s]);
                    at = *e;
                }
                rest.push_str(&run[at..]);
                if ranges.len() != 1 || !rest.trim().is_empty() {
                    problems.push(format!(
                        "<{}> holds {} key(s) and other text: one key must be the whole text of its element",
                        top.name,
                        ranges.len()
                    ));
                    continue;
                }
                if top.text.is_some() {
                    problems.push(format!("<{}> holds two texts that are keys", top.name));
                    continue;
                }
                let (s, e) = ranges[0];
                let inner = &run[s + OPEN.len_utf8()..e - CLOSE.len_utf8()];
                let token = match parse_token(inner) {
                    Ok(token) => token,
                    Err(why) => {
                        problems.push(format!("<{}>: {why}", top.name));
                        continue;
                    }
                };
                match token_html(&token, catalog, Ctx::Text) {
                    Ok(english) => {
                        let rich = catalog.message(&token.key).is_some_and(|m| {
                            m.parts.iter().any(|p| matches!(p, Part::Elem { .. } | Part::Br))
                        });
                        edits.push((start + s, start + e, english));
                        top.text = Some(Slot {
                            key: token.key.clone(),
                            vars: token.vars.clone(),
                            rich,
                        });
                        used.note(&token);
                    }
                    Err(why) => problems.push(format!("<{}>: {why}", top.name)),
                }
            }
            Ev::Raw { name, start, end } => {
                if src[start..end].contains(OPEN) {
                    problems.push(format!("a token inside a <{name}>"));
                }
            }
            Ev::Skip { start, end } => {
                if src[start..end].contains(OPEN) {
                    problems.push("a token inside a comment or the doctype".to_string());
                }
            }
        }
    }
    while let Some(open) = stack.pop() {
        finish(open, &mut edits, &mut problems);
    }
    Resolved {
        html: apply(src, edits, &mut problems),
        used,
        problems,
    }
}

/// The text with the edits `(start, end, new text)` made. Edits must not overlap.
pub fn apply(src: &str, mut edits: Vec<(usize, usize, String)>, problems: &mut Vec<String>) -> String {
    edits.sort_by_key(|(s, e, _)| (*s, *e));
    let mut out = String::with_capacity(src.len() + 64);
    let mut at = 0;
    for (start, end, text) in edits {
        if start < at {
            problems.push(format!("two edits overlap at byte {start}"));
            continue;
        }
        out.push_str(&src[at..start]);
        out.push_str(&text);
        at = end;
    }
    out.push_str(&src[at..]);
    out
}

#[cfg(test)]
#[path = "resolve_test.rs"]
mod resolve_test;
