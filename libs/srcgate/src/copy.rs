//! The words of a catalog read as copy: short labels, short buttons, no filler (`apps/DESLOP.md`).
//!
//! A catalog is a Fluent file (`resources/en.ftl`, `resources/de.ftl`). [`entries`] reads its
//! messages; [`check`] says what a value does that the rules of the apps' words forbid:
//!
//! - [`PHRASE`]: a phrase that says nothing ("Create New Account", "until you sign out",
//!   "simply", "Welcome to", "Please"), found as whole words in any case;
//! - [`LABEL_STOP`]: a full stop at the end of a label, by the key's last part (`-title`,
//!   `-label`, `-button`, `-tab`, `-placeholder`, `-heading`, `-menu`, `-tip`, `-tooltip`);
//! - [`SHORT_STOP`]: a full stop after at most three words, which is a label too ("Not found.");
//!   judged in the English value, the German value follows its English one;
//! - [`BUTTON_LENGTH`]: a button's text longer than [`button_max`] characters, for the keys the
//!   code hands to a button ([`button_keys`]).
//!
//! [`explainers`] counts the keys that name a line under a title or a button (`-note`, `-lead`,
//! `-intro`, `-subtitle`, `-hint`, `-help`, ...): a gate holds that count per catalog, so a new
//! one is seen.
//!
//! All of it reads text: a placeable (`{ $name }`) counts as one word and no characters, a
//! selector's variants are each a text of their own. `tests/copy_gate.rs` runs it over the tree.

use std::collections::BTreeSet;

/// A phrase that says nothing.
pub const PHRASE: &str = "phrase";
/// A full stop at the end of a label.
pub const LABEL_STOP: &str = "label-stop";
/// A full stop after at most three words.
pub const SHORT_STOP: &str = "short-stop";
/// A button's text that is too long.
pub const BUTTON_LENGTH: &str = "button-length";

/// Every rule [`check`] knows, by name.
pub static RULES: &[&str] = &[PHRASE, LABEL_STOP, SHORT_STOP, BUTTON_LENGTH];

/// The English phrases no text of an app says, in lower case.
static EN_PHRASES: &[&str] = &[
    "create new",
    "create a new",
    "add new",
    "add a new",
    "until you sign out",
    "simply",
    "easily",
    "welcome to",
    "welcome back",
    "don't worry",
    "please",
];

/// The German phrases no text of an app says, in lower case.
static DE_PHRASES: &[&str] = &[
    "neues konto erstellen",
    "bis sie sich abmelden",
    "einfach",
    "willkommen bei",
    "willkommen zurück",
    "keine sorge",
    "bitte",
];

/// The last part of a key that names a label.
static LABEL_ENDS: &[&str] = &[
    "title",
    "label",
    "button",
    "tab",
    "placeholder",
    "heading",
    "menu",
    "tip",
    "tooltip",
];

/// The last part of a key that names a line under a title or a button.
static EXPLAINER_ENDS: &[&str] = &[
    "note",
    "lead",
    "intro",
    "subtitle",
    "hint",
    "help",
    "tagline",
    "explain",
    "blurb",
    "desc",
    "description",
];

/// The calls that make a button from a key: the key is the first key in their first two arguments.
static BUTTON_CALLS: &[&str] = &[
    "Button::create",
    "Button::with_type",
    "primary",
    "idle_button",
    "danger",
    "button",
    "quiet_button",
    "small_button",
    "link_button",
    "action_button",
    "text_button",
];

/// How far behind a call's `(` its label is looked for, in characters.
const CALL_WINDOW: usize = 160;

/// The language of a catalog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    En,
    De,
}

/// One message of a catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The key (a term keeps its `-`).
    pub key: String,
    /// The value: its first line, and each further line as written, joined by `\n`.
    pub value: String,
    /// The line of the key (from 1).
    pub line: usize,
}

/// One thing a value does that the rules forbid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub key: String,
    /// The line of the key (from 1).
    pub line: usize,
    /// One of [`RULES`].
    pub rule: &'static str,
    /// What was found, for the message.
    pub detail: String,
}

/// The key and the first value line of `line` when it opens a message (`key = value`) or a term
/// (`-term = value`).
fn head(line: &str) -> Option<(&str, &str)> {
    let name = line.strip_prefix('-').unwrap_or(line);
    let len = name
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
        .unwrap_or(name.len());
    if len == 0 || !name.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return None;
    }
    let key_len = line.len() - name.len() + len;
    let rest = line[key_len..]
        .trim_start_matches([' ', '\t'])
        .strip_prefix('=')?;
    Some((&line[..key_len], rest.strip_prefix(' ').unwrap_or(rest)))
}

/// The messages of a Fluent text. A line that starts with `#` is a comment and ends a message; an
/// indented line belongs to the message above it; an empty line does not end one.
#[must_use]
pub fn entries(text: &str) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    let mut open = false;
    for (n, line) in text.lines().enumerate() {
        if line.starts_with('#') {
            open = false;
            continue;
        }
        let indented = line.chars().next().is_none_or(char::is_whitespace);
        if !indented {
            open = false;
            if let Some((key, value)) = head(line) {
                out.push(Entry {
                    key: key.to_string(),
                    value: value.to_string(),
                    line: n + 1,
                });
                open = true;
            }
        } else if open && !line.trim().is_empty() {
            if let Some(last) = out.last_mut() {
                last.value.push('\n');
                last.value.push_str(line);
            }
        }
    }
    out
}

/// Whether `low` (lower case) says `phrase` as whole words.
fn says(low: &str, phrase: &str) -> bool {
    let mut from = 0;
    while let Some(at) = low[from..].find(phrase) {
        let start = from + at;
        let end = start + phrase.len();
        let before = low[..start].chars().next_back();
        let after = low[end..].chars().next();
        if !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric) {
            return true;
        }
        from = start + low[start..].chars().next().map_or(1, char::len_utf8);
    }
    false
}

/// The first phrase of `lang` that `value` says and no text of an app should.
#[must_use]
pub fn banned_phrase(value: &str, lang: Lang) -> Option<&'static str> {
    let low = value.to_lowercase();
    let list = match lang {
        Lang::En => EN_PHRASES,
        Lang::De => DE_PHRASES,
    };
    list.iter().copied().find(|p| says(&low, p))
}

/// The last part of a key (`azmail-send-button`: `button`).
fn last_part(key: &str) -> &str {
    key.rsplit('-').next().unwrap_or(key)
}

/// Whether the key names a label: a title, a button, a tab, a placeholder, a tip.
#[must_use]
pub fn is_label_key(key: &str) -> bool {
    LABEL_ENDS.contains(&last_part(key))
}

/// Whether the key names a line under a title or a button.
#[must_use]
pub fn is_explainer_key(key: &str) -> bool {
    EXPLAINER_ENDS.contains(&last_part(key))
}

/// How many keys of `entries` name a line under a title or a button.
#[must_use]
pub fn explainers(entries: &[Entry]) -> usize {
    entries.iter().filter(|e| is_explainer_key(&e.key)).count()
}

/// `value` without its placeables (`{ $name }`, `{ -term }`).
#[must_use]
pub fn outside_placeables(value: &str) -> String {
    let mut out = String::new();
    let mut depth = 0usize;
    for c in value.chars() {
        match c {
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out
}

/// Whether a value of one line ends in one full stop (the dots of an ellipsis are none).
#[must_use]
pub fn ends_in_stop(value: &str) -> bool {
    !value.contains('\n') && value.ends_with('.') && !value.ends_with("..")
}

/// Whether `value` is at most three words closed by a full stop: one clause with a letter in it. A
/// placeable is one word.
#[must_use]
pub fn is_short_with_stop(value: &str) -> bool {
    if !ends_in_stop(value) {
        return false;
    }
    let body = outside_placeables(&value[..value.len() - 1]);
    let words = body.split_whitespace().count() + value.matches('{').count();
    words <= 3
        && body.chars().any(char::is_alphabetic)
        && !body.chars().any(|c| ".!?:;".contains(c))
}

/// The texts a value can show, placeables left out: its one line, or each variant of a selector.
#[must_use]
pub fn shown(value: &str) -> Vec<String> {
    if !value.contains('\n') {
        return vec![outside_placeables(value).trim().to_string()];
    }
    let mut out = Vec::new();
    for line in value.lines() {
        let t = line.trim();
        let t = t.strip_prefix('*').unwrap_or(t);
        if !t.starts_with('[') {
            continue;
        }
        if let Some(close) = t.find(']') {
            out.push(outside_placeables(&t[close + 1..]).trim().to_string());
        }
    }
    out
}

/// The length of the longest text a value can show, in characters.
#[must_use]
pub fn shown_len(value: &str) -> usize {
    shown(value)
        .iter()
        .map(|s| s.chars().count())
        .max()
        .unwrap_or(0)
}

/// The most characters a button's text has.
#[must_use]
pub const fn button_max(lang: Lang) -> usize {
    match lang {
        Lang::En => 24,
        Lang::De => 36,
    }
}

/// Whether `text` is a key of the resources: lowercase words and digits joined by dashes.
#[must_use]
pub fn is_key(text: &str) -> bool {
    let part = |p: &str| {
        !p.is_empty()
            && p.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
    };
    let mut parts = text.split('-');
    let first = parts.next().unwrap_or("");
    let rest: Vec<&str> = parts.collect();
    first.starts_with(|c: char| c.is_ascii_lowercase())
        && part(first)
        && !rest.is_empty()
        && rest.iter().all(|p| part(p))
}

/// The key that names the label of a call whose arguments start at `args`: the first key written
/// as a string in the first two arguments, before the call or its statement ends.
fn label_key(args: &str) -> Option<String> {
    let window: Vec<char> = args
        .chars()
        .take(CALL_WINDOW)
        .take_while(|c| *c != ';')
        .collect();
    let mut depth = 0usize;
    let mut commas = 0usize;
    let mut i = 0;
    while i < window.len() {
        match window[i] {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                if depth == 0 {
                    return None;
                }
                depth -= 1;
            }
            ',' if depth == 0 => {
                commas += 1;
                if commas > 1 {
                    return None;
                }
            }
            '"' => {
                let close = window[i + 1..].iter().position(|c| *c == '"')?;
                let text: String = window[i + 1..i + 1 + close].iter().collect();
                if is_key(&text) {
                    return Some(text);
                }
                i += close + 1;
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// The keys that `source` (Rust text) hands to a button: `Button::create(label("azmail-send"))`,
/// `primary(app, "azmail-send", id, act)`. A method (`x.button(..)`) and a definition
/// (`fn button(..)`) are no such call.
#[must_use]
pub fn button_keys(source: &str) -> Vec<String> {
    let mut keys = Vec::new();
    for call in BUTTON_CALLS {
        let pat = format!("{call}(");
        let mut from = 0;
        while let Some(at) = source[from..].find(&pat) {
            let start = from + at;
            let args = start + pat.len();
            from = args;
            let before = source[..start].chars().next_back();
            let longer_name = before.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '.');
            if longer_name || source[..start].ends_with("fn ") {
                continue;
            }
            if let Some(key) = label_key(&source[args..]) {
                keys.push(key);
            }
        }
    }
    keys
}

/// What the values of `entries` do that the rules forbid. `buttons` holds the keys the code hands
/// to a button.
#[must_use]
pub fn check(entries: &[Entry], lang: Lang, buttons: &BTreeSet<String>) -> Vec<Finding> {
    let mut found = Vec::new();
    for e in entries {
        let mut add = |rule: &'static str, detail: String| {
            found.push(Finding {
                key: e.key.clone(),
                line: e.line,
                rule,
                detail,
            });
        };
        if let Some(phrase) = banned_phrase(&e.value, lang) {
            add(PHRASE, format!("says \"{phrase}\""));
        }
        if is_label_key(&e.key) && ends_in_stop(&e.value) {
            add(LABEL_STOP, "a label ends in a full stop".to_string());
        } else if lang == Lang::En && is_short_with_stop(&e.value) {
            add(
                SHORT_STOP,
                "at most three words end in a full stop".to_string(),
            );
        }
        if buttons.contains(&e.key) {
            let len = shown_len(&e.value);
            let max = button_max(lang);
            if len > max {
                add(
                    BUTTON_LENGTH,
                    format!("a button of {len} characters, at most {max}"),
                );
            }
        }
    }
    found
}

#[cfg(test)]
#[path = "copy_test.rs"]
mod tests;
