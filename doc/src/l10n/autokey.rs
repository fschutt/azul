//! Keys for the text of a finished page that no generator keyed by hand.
//!
//! A generator that writes English straight into its HTML (a template that is locked, a page of the markdown guide, a table of the
//! API) needs no change: the pass reads the finished page, finds each text and each `alt`, `title`, `aria-label` and
//! `placeholder` that no marker covers (what [`super::tree::unmarked`] lists), and gives it the key `t-<hash of its English>`.
//! The English of the key is in `doc/l10n/en/pages-*.ftl`, which `azul-doc l10n sync-pages --site <folder>` writes from a built
//! site. A text that has no key in the catalog stays what it is, and a page that is offered refuses it: a new sentence in a
//! generator is a build error until `sync-pages` has written it down. A text that changes is a new key, so a translation is
//! never stale: it is missing.
//!
//! A unit is:
//!
//! - an element that holds words and inline elements (`a`, `code`, `em`, `strong`, `br`) and no other element: one message, the
//!   links named `a1`, `a2` and so on (the page keeps the address of each);
//! - an element that holds one text: that text, in place;
//! - a text next to other elements: the text in a `span` of its own;
//! - the first paragraph of a page with its drop cap (`class="has-dropcap"`, the first letter in `span.dropcap`): the letter and
//!   the words after it are one message, and the paragraph gets `data-i18n-dc` with the key, so that the script puts the
//!   initial of the translation in its place;
//! - the value of an attribute that holds words.
//!
//! The text is the English of the page with its spaces collapsed (the ASCII spaces only: a no-break space stays), its entities
//! read, and the names of the product written as the terms of `brands.ftl`. A short text (up to [`TEMPLATE_WORDS`] words) has its
//! whole numbers as variables. A new term in `brands.ftl` is a new spelling of every text that holds the word, and so a new key
//! for each of them: `sync-pages` writes the keys again, and the other languages carry their text over.
//!
//! The English of a key is the value in the file, and `unit` takes a key only when that value is the text of the page. The
//! catalog refuses a value of `pages-*.ftl` that does not hash to its key (see `Catalog::from_sources`).

use std::collections::{BTreeMap, BTreeSet};

use super::{
    catalog::Catalog,
    resolve::{apply, make_token},
    scan::{attr, scan, Attr, Ev},
    tree::{has_words, is_command, CODE_LIKE, WORD_ATTRS},
};

/// The longest text, in words, whose whole numbers are variables of its key. A longer text keeps its numbers.
pub const TEMPLATE_WORDS: usize = 16;

/// The elements a message may hold.
static INLINE: [&str; 5] = ["a", "code", "em", "strong", "br"];

/// The elements that stay in a line of text. A sentence with one of them that a message cannot hold (a `span` with a class) is cut.
static PHRASING: [&str; 21] = [
    "a", "code", "em", "strong", "br", "span", "b", "i", "small", "kbd", "abbr", "sup", "sub", "mark", "cite", "q", "time", "u", "s",
    "var", "samp",
];

/// What the keying of a page found.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Keyed {
    /// The page with a token in place of each text whose key the catalog has.
    pub html: String,
    /// The units whose key the catalog lacks: the key and the English as a value of a file.
    pub learned: BTreeMap<String, String>,
    /// The texts that cannot be a key (a `{` or a `<` that is no markup, an entity that is not known), as the page has them.
    pub refused: Vec<String>,
    /// How many sentences were cut in pieces because an element round a word has a class or another attribute.
    pub fragments: usize,
}

/// The key of a value: a letter, a dash and ten hex digits of the FNV-1a hash of the text.
pub fn key_of(source: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in source.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("t-{:010x}", hash >> 24)
}

/// The kinds of file `pages-<group>.ftl` that hold the keys: the group of a page address. The pages of `/ui` are the
/// documentation, so the group is the part after it.
pub fn group_of(address: &str) -> String {
    let mut parts = address.trim_matches('/').split('/').filter(|p| !p.is_empty());
    let mut first = parts.next().unwrap_or("");
    if first == "ui" {
        first = parts.next().unwrap_or("");
    }
    if first.is_empty() {
        return "landing".to_string();
    }
    let clean: String = first
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' })
        .collect();
    clean.trim_matches('-').to_string()
}

/// The text of `raw` as the page shows it: entities read, spaces collapsed. `None` for an entity that is not known.
pub fn decode(raw: &str) -> Option<String> {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let tail = &rest[i + 1..];
        let end = tail.find(';').filter(|e| *e <= 10)?;
        let name = &tail[..end];
        let ch = match name {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            "nbsp" => '\u{a0}',
            "rarr" => '\u{2192}',
            "larr" => '\u{2190}',
            "uarr" => '\u{2191}',
            "darr" => '\u{2193}',
            "mdash" => '\u{2014}',
            "ndash" => '\u{2013}',
            "hellip" => '\u{2026}',
            "copy" => '\u{a9}',
            "middot" => '\u{b7}',
            "times" => '\u{d7}',
            "bull" => '\u{2022}',
            "laquo" => '\u{ab}',
            "raquo" => '\u{bb}',
            "lsquo" => '\u{2018}',
            "rsquo" => '\u{2019}',
            "ldquo" => '\u{201c}',
            "rdquo" => '\u{201d}',
            "check" => '\u{2713}',
            _ => {
                let number = name.strip_prefix('#')?;
                let code = match number.strip_prefix(['x', 'X']) {
                    Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                    None => number.parse().ok()?,
                };
                char::from_u32(code)?
            }
        };
        out.push(ch);
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    Some(out)
}

/// The spaces of a text collapsed to one, as a browser sets it. Only the ASCII spaces: a no-break space is a letter of the text.
pub(super) fn collapse(text: &str) -> String {
    text.split(|c: char| c.is_ascii_whitespace()).filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" ")
}

/// A short text (see [`TEMPLATE_WORDS`]) with its whole numbers as variables: `10 fields` is `{ $n1 } fields` and `n1` is 10, so the many counts of a
/// page are one key. A number that is part of something (`0.2.0`, `v2`, `2026-12-01`) stays in the text.
fn templated(source: &str) -> (String, Vec<(String, String)>) {
    if source.split_whitespace().count() > TEMPLATE_WORDS || source.contains('<') {
        return (source.to_string(), Vec::new());
    }
    let chars: Vec<char> = source.chars().collect();
    let mut out = String::with_capacity(source.len());
    let mut vars: Vec<(String, String)> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if !chars[i].is_ascii_digit() {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        let start = i;
        while i < chars.len() && chars[i].is_ascii_digit() {
            i += 1;
        }
        let prev = start.checked_sub(1).map(|p| chars[p]);
        let next = chars.get(i).copied();
        let after = chars.get(i + 1).copied();
        let opens = prev.is_none_or(|c| c.is_whitespace() || matches!(c, '(' | '"' | '\''));
        let decimal = matches!(next, Some('.' | ',')) && after.is_some_and(|c| c.is_ascii_digit());
        let closes = !decimal && next.is_none_or(|c| c.is_whitespace() || matches!(c, ')' | '"' | '\'' | ',' | '.' | ';' | ':' | '!' | '?'));
        if opens && closes && i - start <= 9 && vars.len() < 4 {
            let name = format!("n{}", vars.len() + 1);
            out.push_str(&format!("{{ ${name} }}"));
            vars.push((name, chars[start..i].iter().collect()));
        } else {
            out.extend(&chars[start..i]);
        }
    }
    (out, vars)
}

/// Whether `text` holds the word `name` as a word of its own.
fn word_at(text: &str, from: usize, name: &str) -> Option<usize> {
    let mut at = from;
    while let Some(i) = text[at..].find(name) {
        let start = at + i;
        let before = text[..start].chars().next_back();
        let after = text[start + name.len()..].chars().next();
        let edge = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
        if edge(before) && edge(after) {
            return Some(start);
        }
        at = start + name.len();
    }
    None
}

/// A text with the characters that the files read as syntax written as string literals.
fn escape_into(text: &str, out: &mut String) {
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '{' | '}' => out.push_str(&format!("{{ \"{c}\" }}")),
            '<' if chars.peek().is_some_and(|n| n.is_ascii_alphabetic() || *n == '/') => out.push_str("{ \"<\" }"),
            _ => out.push(c),
        }
    }
}

/// The text as a part of a value of a file: a name of the product is its term, and a character that the file reads as its own
/// syntax is a string literal. `None` for a text with a control character.
fn fluent_text(text: &str, terms: &BTreeMap<String, String>) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    loop {
        let mut best: Option<(usize, &String, &String)> = None;
        for (term, name) in terms {
            if let Some(at) = word_at(rest, 0, name) {
                if best.is_none_or(|(b, _, _)| at < b) {
                    best = Some((at, term, name));
                }
            }
        }
        match best {
            Some((at, term, name)) => {
                escape_into(&rest[..at], &mut out);
                out.push_str(&format!("{{ -{term} }}"));
                rest = &rest[at + name.len()..];
            }
            None => {
                escape_into(rest, &mut out);
                break;
            }
        }
    }
    if out.chars().any(char::is_control) {
        return None;
    }
    Some(out)
}

struct Node {
    name: String,
    open_start: usize,
    ins: usize,
    attrs: Vec<Attr>,
    /// The end of the opening tag, and the start of the closing tag. `None` for a void element or one that is never closed.
    inner: Option<(usize, usize)>,
    children: Vec<Child>,
}

enum Child {
    Text(usize, usize),
    Elem(usize),
}

/// The elements of a page, in a list: the first is a root that holds the page.
fn build(html: &str) -> Vec<Node> {
    let mut nodes = vec![Node {
        name: String::new(),
        open_start: 0,
        ins: 0,
        attrs: Vec::new(),
        inner: Some((0, html.len())),
        children: Vec::new(),
    }];
    let mut stack: Vec<usize> = vec![0];
    let mut open_end: Vec<usize> = vec![0];
    for event in scan(html) {
        match event {
            Ev::Open { name, start, end, ins, attrs, void } => {
                let id = nodes.len();
                nodes.push(Node { name, open_start: start, ins, attrs, inner: None, children: Vec::new() });
                open_end.push(end);
                let parent = *stack.last().unwrap_or(&0);
                nodes[parent].children.push(Child::Elem(id));
                if !void {
                    stack.push(id);
                }
            }
            Ev::Close { name, start, .. } => {
                if let Some(at) = stack.iter().rposition(|id| *id != 0 && nodes[*id].name == name) {
                    let id = stack[at];
                    nodes[id].inner = Some((open_end[id], start));
                    stack.truncate(at);
                }
            }
            Ev::Text { start, end } => {
                let parent = *stack.last().unwrap_or(&0);
                nodes[parent].children.push(Child::Text(start, end));
            }
            Ev::Raw { .. } | Ev::Skip { .. } => {}
        }
    }
    nodes
}

struct Keyer<'a> {
    html: &'a str,
    nodes: Vec<Node>,
    english: &'a Catalog,
    brands: &'a BTreeSet<String>,
    edits: Vec<(usize, usize, String)>,
    out: Keyed,
}

impl Keyer<'_> {
    fn is_island(&self, node: &Node) -> bool {
        node.attrs.iter().any(|a| a.name == "data-i18n-en")
            || attr(&node.attrs, "translate") == Some("no")
            || attr(&node.attrs, "lang").is_some_and(|l| !l.to_ascii_lowercase().starts_with("en"))
            || CODE_LIKE.contains(&node.name.as_str())
            || is_command(&node.attrs)
            || node.name == "textarea"
    }

    /// One unit: the key of the value, a token for it when the catalog has the key.
    fn unit(&mut self, source: &str) -> Option<String> {
        let key = key_of(source);
        match self.english.message(&key) {
            Some(message) if message.value == source => Some(key),
            Some(_) => {
                // the value was edited by hand, or two texts have one key: the page is not given English that is not its own
                self.out.refused.push(format!("the English of {key} is not the text of the page: {}", shorten(source)));
                None
            }
            None => {
                self.out.learned.insert(key.clone(), source.to_string());
                None
            }
        }
    }

    /// The token of a text that is no message with links: its numbers are variables of the key.
    fn plain_token(&mut self, source: &str) -> Option<String> {
        let (template, vars) = templated(source);
        let key = self.unit(&template)?;
        let pairs: Vec<(&str, &str)> = vars.iter().map(|(n, v)| (n.as_str(), v.as_str())).collect();
        Some(make_token(&key, &pairs, &[], None))
    }

    fn text_of(&self, start: usize, end: usize) -> Option<String> {
        decode(&self.html[start..end]).map(|t| collapse(&t))
    }

    /// The source of a value from the children of `id` when they are words and inline elements, with the attributes of the links.
    /// `None` when something else is in it.
    fn rich_source(&self, id: usize, anchors: &mut Vec<(String, String)>) -> Option<String> {
        let mut out = String::new();
        for child in &self.nodes[id].children {
            match child {
                Child::Text(s, e) => {
                    let text = self.text_of(*s, *e)?;
                    let raw = &self.html[*s..*e];
                    if raw.starts_with(|c: char| c.is_ascii_whitespace()) && !out.is_empty() && !out.ends_with(' ') {
                        out.push(' ');
                    }
                    let trimmed = text.trim_matches(|c: char| c.is_ascii_whitespace());
                    out.push_str(&fluent_text(trimmed, &self.english.terms)?);
                    if raw.ends_with(|c: char| c.is_ascii_whitespace()) && !trimmed.is_empty() {
                        out.push(' ');
                    }
                }
                Child::Elem(i) => {
                    let node = &self.nodes[*i];
                    if let Some(letter) = self.dropcap_letter(id, *i) {
                        out.push(letter);
                        continue;
                    }
                    if !INLINE.contains(&node.name.as_str()) || self.is_island_rich(node) {
                        return None;
                    }
                    match node.name.as_str() {
                        "br" => {
                            if !node.attrs.is_empty() {
                                return None;
                            }
                            out.push_str("<br>");
                        }
                        "a" => {
                            if node.inner.is_none()
                                || node.attrs.iter().any(|a| {
                                    a.name.starts_with("data-i18n")
                                        || a.name == "data-n"
                                        || (WORD_ATTRS.contains(&a.name.as_str())
                                            && a.value.as_deref().is_some_and(|v| has_words(v, self.brands)))
                                })
                            {
                                return None;
                            }
                            let name = format!("a{}", anchors.len() + 1);
                            let attrs = self.html[node.open_start + 1 + node.name.len()..node.ins].trim().to_string();
                            anchors.push((name.clone(), attrs));
                            let inner = self.rich_source(*i, anchors)?;
                            out.push_str(&format!("<a n=\"{name}\">{inner}</a>"));
                        }
                        tag => {
                            if node.inner.is_none() || !node.attrs.is_empty() {
                                return None;
                            }
                            let inner = if tag == "code" {
                                let (s, e) = node.inner?;
                                if node.children.iter().any(|c| matches!(c, Child::Elem(_))) {
                                    return None;
                                }
                                fluent_text(&collapse(&decode(&self.html[s..e])?), &self.english.terms)?
                            } else {
                                self.rich_source(*i, anchors)?
                            };
                            out.push_str(&format!("<{tag}>{inner}</{tag}>"));
                        }
                    }
                }
            }
        }
        Some(out.trim_end().to_string())
    }

    /// An inline element of a message that stays English by rule (`code` is a part of the message).
    fn is_island_rich(&self, node: &Node) -> bool {
        node.name != "code" && self.is_island(node)
    }

    /// The letter of the drop cap when `id` is the `span.dropcap` that starts the paragraph `parent` (`has-dropcap`).
    fn dropcap_letter(&self, parent: usize, id: usize) -> Option<char> {
        let has_class = |node: &Node, name: &str| attr(&node.attrs, "class").is_some_and(|c| c.split_whitespace().any(|t| t == name));
        let node = &self.nodes[id];
        if node.name != "span" || !has_class(node, "dropcap") || !has_class(&self.nodes[parent], "has-dropcap") {
            return None;
        }
        let (start, end) = node.inner?;
        let mut letters = self.html[start..end].chars();
        let letter = letters.next()?;
        (letters.next().is_none() && letter.is_ascii_uppercase()).then_some(letter)
    }

    /// The links below `id`, in the order of the page: the places of `a1`, `a2` and so on of a message.
    fn links_of(&self, id: usize) -> Vec<usize> {
        let mut out = Vec::new();
        for child in &self.nodes[id].children {
            if let Child::Elem(i) = child {
                if self.nodes[*i].name == "a" {
                    out.push(*i);
                }
                out.extend(self.links_of(*i));
            }
        }
        out
    }

    /// The words in the direct texts of the children of `id` (the texts in links and the like do not count).
    fn direct_words(&self, id: usize) -> bool {
        self.nodes[id].children.iter().any(|c| match c {
            Child::Text(s, e) => has_words(&self.html[*s..*e], self.brands),
            Child::Elem(_) => false,
        })
    }

    fn walk(&mut self, id: usize) {
        let node = &self.nodes[id];
        if id != 0 && self.is_island(node) {
            return;
        }
        let covers_all = node.attrs.iter().any(|a| a.name == "data-i18n" || a.name == "data-i18n-dc");
        let covers_first = node.attrs.iter().any(|a| a.name == "data-i18n-t");
        // the attributes that hold words: an element whose text a marker covers may still have a `title` or an `alt` of its own
        if id != 0 {
            let marked: Vec<String> = attr(&node.attrs, "data-i18n-attr")
                .map(|list| list.split(',').filter_map(|p| p.split(':').next()).map(str::to_string).collect())
                .unwrap_or_default();
            let mut candidates: Vec<(&str, usize, usize, String)> = Vec::new();
            for a in &node.attrs {
                let word_attr = WORD_ATTRS.contains(&a.name.as_str());
                let description = node.name == "meta" && attr(&node.attrs, "name") == Some("description") && a.name == "content";
                if (word_attr || description) && !marked.contains(&a.name) {
                    if let Some(value) = &a.value {
                        if has_words(value, self.brands) {
                            candidates.push((if word_attr { "attr" } else { "meta" }, a.vstart, a.vend, value.clone()));
                        }
                    }
                }
            }
            for (_, vstart, vend, value) in candidates {
                match decode(&value).map(|v| collapse(&v)).and_then(|v| fluent_text(&v, &self.english.terms)) {
                    Some(source) => {
                        if let Some(token) = self.plain_token(&source) {
                            self.edits.push((vstart, vend, token));
                        }
                    }
                    None => self.out.refused.push(shorten(&value)),
                }
            }
        }
        if covers_all {
            return;
        }
        let children: Vec<usize> = self.nodes[id]
            .children
            .iter()
            .filter_map(|c| if let Child::Elem(i) = c { Some(*i) } else { None })
            .collect();
        let has_elem = !children.is_empty();
        // the first paragraph of a page that has its drop cap and that no generator keyed: the letter and the words after it are
        // one message, and the paragraph says which key it is
        if id != 0 && children.first().is_some_and(|first| self.dropcap_letter(id, *first).is_some()) {
            let mut anchors = Vec::new();
            match self.rich_source(id, &mut anchors) {
                Some(source) => {
                    if let Some(key) = self.unit(&source) {
                        let at = self.nodes[id].ins;
                        self.edits.push((at, at, format!(" data-i18n-dc=\"{key}\"")));
                        for (n, link) in self.links_of(id).into_iter().enumerate() {
                            let at = self.nodes[link].ins;
                            self.edits.push((at, at, format!(" data-n=\"a{}\"", n + 1)));
                        }
                    }
                }
                None => self.out.refused.push(format!(
                    "a paragraph with a drop cap holds more than words and links (the element starts at byte {})",
                    self.nodes[id].open_start
                )),
            }
            return;
        }
        // one message for words and inline elements
        if id != 0 && has_elem && !covers_first && self.nodes[id].inner.is_some() && self.direct_words(id) {
            let mut anchors = Vec::new();
            if let Some(source) = self.rich_source(id, &mut anchors) {
                let (s, e) = self.nodes[id].inner.unwrap_or((0, 0));
                if let Some((start, end)) = self.trimmed(s, e) {
                    if let Some(key) = self.unit(&source) {
                        let named: Vec<(&str, &str)> = anchors.iter().map(|(n, a)| (n.as_str(), a.as_str())).collect();
                        self.edits.push((start, end, make_token(&key, &[], &named, None)));
                    }
                    return;
                }
            }
            if children.iter().all(|i| PHRASING.contains(&self.nodes[*i].name.as_str())) {
                self.out.fragments += 1;
            }
        }
        // the texts, one by one
        let only_text = !has_elem && self.nodes[id].children.len() == 1;
        let mut first_done = false;
        let kids: Vec<(bool, usize, usize)> = self.nodes[id]
            .children
            .iter()
            .map(|c| match c {
                Child::Text(s, e) => (true, *s, *e),
                Child::Elem(i) => (false, *i, 0),
            })
            .collect();
        for (is_text, a, b) in kids {
            if !is_text {
                self.walk(a);
                continue;
            }
            if covers_first && !first_done {
                first_done = true;
                continue;
            }
            let raw = &self.html[a..b];
            if raw.trim().is_empty() || !has_words(raw, self.brands) || id == 0 {
                continue;
            }
            let Some((start, end)) = self.trimmed(a, b) else { continue };
            let Some(source) = decode(&self.html[start..end])
                .map(|t| collapse(&t))
                .and_then(|t| fluent_text(&t, &self.english.terms))
            else {
                self.out.refused.push(shorten(&self.html[start..end]));
                continue;
            };
            if let Some(token) = self.plain_token(&source) {
                if only_text {
                    self.edits.push((start, end, token));
                } else {
                    self.edits.push((start, end, format!("<span>{token}</span>")));
                }
            }
        }
    }

    /// The range of `from..to` without the spaces at its ends.
    fn trimmed(&self, from: usize, to: usize) -> Option<(usize, usize)> {
        let text = &self.html[from..to];
        let lead = text.len() - text.trim_start_matches(|c: char| c.is_ascii_whitespace()).len();
        let end = text.trim_end_matches(|c: char| c.is_ascii_whitespace()).len();
        if end <= lead {
            None
        } else {
            Some((from + lead, from + end))
        }
    }
}

fn shorten(text: &str) -> String {
    collapse(text).chars().take(70).collect()
}

/// The page with a token for each of its texts that no marker covers and that the catalog has a key for, and the rest of the
/// texts by key. `brands` are the names of the files of the catalog (words that need no key).
pub fn key_page(html: &str, english: &Catalog, brands: &BTreeSet<String>) -> Keyed {
    let mut keyer = Keyer {
        html,
        nodes: build(html),
        english,
        brands,
        edits: Vec::new(),
        out: Keyed::default(),
    };
    keyer.walk(0);
    let edits = std::mem::take(&mut keyer.edits);
    let mut problems = Vec::new();
    let mut out = keyer.out;
    out.html = apply(html, edits, &mut problems);
    out.refused.extend(problems);
    out
}

#[cfg(test)]
#[path = "autokey_test.rs"]
mod autokey_test;
